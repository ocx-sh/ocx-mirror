// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The upstream index check: did the source sign the `c/index.json` this run
//! fetched, and by whom.
//!
//! [`check_source`] is the one entry the run calls. It owns the effective
//! mode, the failures `enforce` turns the verdicts into, and the rollback
//! check against the recorded high-water mark, so a caller adds nothing around
//! it. [`probe_signature`] fetches the signature beside the catalog and decides
//! present, absent or unreachable from the HTTP answer alone; [`check_source`]
//! judges a present one with `ocx_sign::detached::judge_catalog`, the judgement
//! ocx's own client makes, and turns the outcome into a verdict or an error
//! per the source's mode.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use ocx_config::loader::{ConfigInputs, ConfigLoader};
use ocx_exit::ExitCode;
use ocx_index::{CatalogDocument, IndexStore};
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::{IndexCopy, IndexSignature, RegistrySource};
use ocx_package::requires_gate::OcxRequiresGate;
use ocx_sign::detached::{CatalogExpiry, CatalogJudgement, judge_catalog};
use ocx_sign::sign::state::SigningStatePaths;
use ocx_sign::verify::resolve_policy_trust_roots;
use ocx_trust::{CompiledPolicy, PolicyBackend, SigstoreAuthority, SigstoreInstances, parse_publishers};

use super::cache;
use crate::ocx_cli::push::push_retry_delay;

/// The signature's path beside the catalog: `ocx_index`'s `CATALOG_SIGNATURE_PATH`
/// (`external/ocx/crates/ocx_index/src/wire.rs`).
const SIGNATURE_PATH: &str = "c/index.json.sigstore.json";

/// The longest signature body read: `SIGNATURE_BYTES_CAP` in
/// `external/ocx/crates/ocx_index/src/ocx_index.rs` (line 581), also the bound
/// `judge_catalog` refuses a bundle over (`MAX_DETACHED_BUNDLE_BYTES`,
/// `external/ocx/crates/ocx_sign/src/verify/pipeline.rs:1561`, crate-private,
/// so it is copied here).
pub(super) const SIGNATURE_BYTES_CAP: usize = 256 * 1024;

/// Requests the probe makes before an answer that is not 200 or 404 is final
/// (C-104: the existing retry ladder, "three times").
const PROBE_ATTEMPTS: u32 = 3;

/// What the probe for `c/index.json.sigstore.json` found, decided from the
/// HTTP answer alone and never from the judgement: 404 is absent, 200 is
/// present, anything else after the retry ladder is unreachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureProbe {
    /// The source answered 404.
    Absent,
    /// The source answered 200; the signature body, as fetched.
    Present(Vec<u8>),
    /// Any other answer. Never read as absent.
    Unreachable,
}

/// Why a present signature did not verify. One kind per distinct outcome of
/// the judgement, so a refutation keeps its own slug and exit class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refutation {
    /// Bad bytes, wrong predicate or registry, malformed `expires`, over 400 days.
    Invalid,
    /// The verified `expires` is below the recorded high-water mark.
    RolledBack,
    /// The signer is not one of the source's listed publishers.
    SignerNotListed,
    /// The signature has expired.
    Expired,
    /// The signer list has no entry this build recognizes.
    Unrecognized,
}

impl Refutation {
    /// The failure this refutation is, with `message` for the operator.
    pub fn error(self, message: String) -> MirrorError {
        match self {
            Self::Invalid => MirrorError::UpstreamIndexInvalid(message),
            Self::RolledBack => MirrorError::UpstreamIndexRolledBack(message),
            Self::SignerNotListed => MirrorError::IndexSignerNotListed(message),
            Self::Expired => MirrorError::UpstreamIndexExpired(message),
            Self::Unrecognized => MirrorError::UpstreamIndexSignersUnrecognized(message),
        }
    }

    /// What the signature is, as a predicate for "the upstream index signature
    /// ...", so a refusal names the actual refutation and not only that
    /// verification failed.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Invalid => "does not verify",
            Self::RolledBack => "is rolled back below the expiry this output already served",
            Self::SignerNotListed => "was made by a signer the source does not list",
            Self::Expired => "has expired",
            Self::Unrecognized => "cannot be checked: the source's signer list has no entry this build recognizes",
        }
    }

    /// The exit class of [`Self::error`].
    pub fn code(self) -> ExitCode {
        self.error(String::new()).kind_exit_code()
    }

    /// The stable slug of [`Self::error`], [`MirrorError::slug`] being the one
    /// source of every slug.
    pub fn slug(self) -> &'static str {
        self.error(String::new()).slug().unwrap_or("refuted")
    }
}

/// The check's verdict on one source's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamIndex {
    /// A signature is present and verifies under the source's signer list.
    Verified {
        /// The verified `expires`; what the publish record keeps.
        expires: DateTime<Utc>,
        /// The signer that verified, for the report and the log.
        signer: String,
        /// The catalog's root entries, `<ns>/<pkg>` to the root's sha256
        /// digest, for the per-root check.
        root_index: BTreeMap<String, String>,
    },
    /// No signature, and the mode judged it (`warn`).
    Unsigned,
    /// No signature, and the mode did not judge it (`off`).
    UncheckedAbsent,
    /// A signature is present and the mode did not judge it (`off`).
    UncheckedPresent,
    /// A signature is present and does not verify (`warn`; `enforce` fails
    /// the source instead).
    Refuted(Refutation),
    /// The signature could not be fetched; placed by spec shape.
    Unreachable,
}

impl UpstreamIndex {
    /// Whether a signature is present at the upstream: the *signed upstream*
    /// input of the served-index rule.
    pub fn is_signed_upstream(&self) -> bool {
        matches!(self, Self::Verified { .. } | Self::Refuted(_) | Self::UncheckedPresent)
    }
}

/// Everything the check reads.
pub struct IndexCheckInput<'a> {
    pub source: &'a RegistrySource,
    /// The source's `as:` value, the key of its publish record.
    pub as_name: &'a str,
    /// `c/index.json` as fetched, the bytes the signature covers.
    pub catalog_bytes: &'a [u8],
    pub probe: &'a SignatureProbe,
    /// Where the publish record lives.
    pub cache_root: &'a Path,
    /// The spec's `output:`, the other half of the publish record's key.
    pub output: &'a Path,
    pub now: DateTime<Utc>,
}

/// Probe `c/index.json.sigstore.json` beside the fetched catalog.
///
/// A `GET` on the source's SSRF-guarded index client, made up to
/// [`PROBE_ATTEMPTS`] times while the source gives no final answer; the answer alone
/// decides: `404` is [`SignatureProbe::Absent`], `200` is
/// [`SignatureProbe::Present`], and any other status or a failed transfer is
/// [`SignatureProbe::Unreachable`]. A body over [`SIGNATURE_BYTES_CAP`] is
/// returned one byte past the cap and still counts as present: it is a bad
/// signature, which the judgement refuses as such, never an absent one. The
/// same ocx client reads an oversize body the same way (`ocx_index.rs` line
/// 1035). The URL is never written to a message, because the index base may
/// carry a capability path.
pub async fn probe_signature(client: &reqwest::Client, index_base: &str) -> SignatureProbe {
    let name = format!("{}/{SIGNATURE_PATH}", origin_of(index_base));
    let url = format!("{}/{SIGNATURE_PATH}", index_base.trim_end_matches('/'));
    let mut attempt = 1;
    loop {
        match probe_once(client, &url).await {
            Ok(probe) => return probe,
            Err(why) if attempt < PROBE_ATTEMPTS => {
                tracing::debug!(
                    "the signature probe for {name} did not answer ({why}); attempt {attempt} of {PROBE_ATTEMPTS}"
                );
                tokio::time::sleep(push_retry_delay(attempt)).await;
                attempt += 1;
            }
            Err(why) => {
                tracing::warn!("the signature probe for {name} did not answer: {why}");
                return SignatureProbe::Unreachable;
            }
        }
    }
}

/// One request: a final answer, or why the source did not give one.
async fn probe_once(client: &reqwest::Client, url: &str) -> Result<SignatureProbe, String> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("{:#}", anyhow::Error::new(error.without_url())))?;
    match response.status() {
        reqwest::StatusCode::NOT_FOUND => return Ok(SignatureProbe::Absent),
        reqwest::StatusCode::OK => {}
        status => return Err(format!("status {status}")),
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                body.extend_from_slice(&chunk);
                if body.len() > SIGNATURE_BYTES_CAP {
                    body.truncate(SIGNATURE_BYTES_CAP + 1);
                    return Ok(SignatureProbe::Present(body));
                }
            }
            Ok(None) => return Ok(SignatureProbe::Present(body)),
            Err(error) => return Err(format!("{:#}", anyhow::Error::new(error.without_url()))),
        }
    }
}

/// `scheme://host[:port]` of the index base, or a generic name when it does
/// not parse: the origin names the source in a message, the path never does.
fn origin_of(index_base: &str) -> String {
    url::Url::parse(index_base).map_or_else(
        |_| "<source index>".to_string(),
        |url| url.origin().ascii_serialization(),
    )
}

/// The source's signer list in the `publishers` vocabulary: its
/// non-empty `index_publishers`, else the built-in list of its registry, else
/// none.
pub fn signer_list(source: &RegistrySource) -> Option<Cow<'_, serde_json::Value>> {
    // An empty list is no list, as at load: it never turns the check on by itself.
    match source.index_publishers.as_ref().filter(|list| !is_empty_list(list)) {
        Some(publishers) => Some(Cow::Borrowed(publishers)),
        None => ocx_trust::built_in_index_publishers(&source.registry).map(Cow::Owned),
    }
}

fn is_empty_list(list: &serde_json::Value) -> bool {
    list.as_array().is_some_and(Vec::is_empty)
}

/// The effective check mode of a source: the explicit `index_signature`, else
/// `warn` when a signer list exists and `off` when it does not.
pub fn effective_mode(source: &RegistrySource) -> IndexSignature {
    source.index_signature.unwrap_or(if signer_list(source).is_some() {
        IndexSignature::Warn
    } else {
        IndexSignature::Off
    })
}

/// Judge one source's fetched catalog against its signature, under the
/// source's effective mode.
///
/// Under `enforce` every verdict but a verified signature is an error: an
/// absent signature is [`MirrorError::UpstreamIndexSignatureAbsent`] (79), a
/// refutation is its own class (65, 77, 81 or 82) and a rollback against the
/// publish record is [`MirrorError::UpstreamIndexRolledBack`] (65). Under
/// `warn` the same outcomes are verdicts, and under `off` the signature is
/// never judged and nothing is read from the publish record. A verified
/// `expires` is checked with [`cache::check_rollback`] before the verdict is
/// returned, and in verbatim mode also against the served catalog's own
/// `expires`, so a runner without the cache still refuses a rollback. A mark
/// or served catalog that cannot be read refuses, as a rollback.
///
/// Expiry is always checked, and keyless entries are judged against the
/// Sigstore instances of the sync host's `config.toml`; a source with only key
/// entries reads no config. A list with no entry this build understands is
/// [`Refutation::Unrecognized`], as in ocx, and so is no signer list at all.
///
/// # Errors
///
/// The failures above; a source that fails here writes nothing.
pub async fn check_source(input: &IndexCheckInput<'_>) -> Result<UpstreamIndex, MirrorError> {
    let mode = effective_mode(input.source);
    let signature = match input.probe {
        SignatureProbe::Unreachable => return Ok(UpstreamIndex::Unreachable),
        SignatureProbe::Absent => {
            return match mode {
                IndexSignature::Enforce => Err(MirrorError::UpstreamIndexSignatureAbsent(format!(
                    "source '{}' serves no signature for its index and index_signature is enforce",
                    input.as_name
                ))),
                IndexSignature::Warn => Ok(UpstreamIndex::Unsigned),
                IndexSignature::Off => Ok(UpstreamIndex::UncheckedAbsent),
            };
        }
        SignatureProbe::Present(bytes) => bytes,
    };
    if mode == IndexSignature::Off {
        return Ok(UpstreamIndex::UncheckedPresent);
    }

    let refuse = |kind: Refutation, reason: String| {
        let message = refusal_message(input.as_name, &reason);
        match mode {
            IndexSignature::Enforce => Err(kind.error(message)),
            IndexSignature::Warn | IndexSignature::Off => {
                // Under `warn` a rollback refuses only a verbatim or mirror-signed source;
                // the other modes go on and serve the derived index unsigned.
                let message = if kind == Refutation::RolledBack {
                    format!(
                        "{message}; the upstream signature is not trusted, so a derived index is served unsigned \
                         (a verbatim or mirror-signed source is refused)"
                    )
                } else {
                    message
                };
                tracing::warn!("{message}");
                Ok(UpstreamIndex::Refuted(kind))
            }
        }
    };

    // Load refuses `warn` and `enforce` without a list; past it, no list is no recognized entry.
    let Some(list) = signer_list(input.source) else {
        return refuse(
            Refutation::Unrecognized,
            "it is signed, but the source has no signer list (index_publishers) to verify it with".into(),
        );
    };
    let signers: Vec<CompiledPolicy> = parse_publishers(&list).compile().into_iter().collect();
    let resolved = match resolve_trust_roots(&signers).await {
        Ok(resolved) => resolved,
        Err(reason) => return refuse(Refutation::Invalid, reason),
    };
    let roots: Vec<_> = resolved.into_iter().map(|resolved| resolved.root).collect();

    let judgement = judge_catalog(
        input.catalog_bytes,
        signature,
        &input.source.registry,
        &signers,
        &roots,
        CatalogExpiry::Check,
        input.now,
    )
    .await;
    match judgement {
        CatalogJudgement::Verified {
            expires: Some(expires),
            signer,
            ..
        } => {
            let document: CatalogDocument = match serde_json::from_slice(input.catalog_bytes) {
                Ok(document) => document,
                Err(error) => return refuse(Refutation::Invalid, format!("the catalog does not parse: {error}")),
            };
            if let Some(reason) = rollback_reason(input, expires).await {
                return refuse(Refutation::RolledBack, reason);
            }
            Ok(UpstreamIndex::Verified {
                expires,
                signer,
                root_index: document.packages,
            })
        }
        // Under `CatalogExpiry::Check` a verified catalog always names an `expires`.
        CatalogJudgement::Verified { expires: None, .. } => {
            refuse(Refutation::Invalid, "the signed catalog names no expires".into())
        }
        CatalogJudgement::Invalid { reason } => refuse(Refutation::Invalid, reason),
        CatalogJudgement::PublisherMismatch => refuse(
            Refutation::SignerNotListed,
            "the signature is genuine and its signer is not one of the source's listed signers".into(),
        ),
        CatalogJudgement::Expired { expires } => refuse(
            Refutation::Expired,
            match expires {
                Some(expires) => format!("the signature expired {expires}"),
                None => "the signed catalog names no expires".to_string(),
            },
        ),
        CatalogJudgement::Unrecognized => refuse(
            Refutation::Unrecognized,
            "the source's signer list has no entry this build recognizes".into(),
        ),
    }
}

/// The message of a refusal. `reason` can carry upstream-controlled text, so it is debug-quoted:
/// a newline or an escape sequence in it never reaches a log line raw (CWE-117).
fn refusal_message(as_name: &str, reason: &str) -> String {
    format!("upstream index of source '{as_name}': {reason:?}")
}

/// Why `expires` is a rollback, if it is: below the recorded mark or, for a
/// verbatim source, below the served catalog's own `expires`; `None` when it
/// is neither. A mark or a served catalog that cannot be read is a reason.
async fn rollback_reason(input: &IndexCheckInput<'_>, expires: DateTime<Utc>) -> Option<String> {
    if let Err(refused) = cache::check_rollback(input.cache_root, input.output, input.as_name, expires).await {
        return Some(refused.to_string());
    }
    if input.source.index_copy != IndexCopy::Verbatim {
        return None;
    }
    let served = IndexStore::new(input.output).source_catalog_path(input.as_name);
    let bytes = match tokio::fs::read(&served).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            return Some(format!(
                "the served catalog cannot be read ({error}), so a rollback could not be ruled out"
            ));
        }
    };
    let served: CatalogDocument = match serde_json::from_slice(&bytes) {
        Ok(document) => document,
        Err(error) => {
            return Some(format!(
                "the served catalog cannot be parsed ({error}), so a rollback could not be ruled out"
            ));
        }
    };
    // A served catalog without `expires` (a derived tree before the switch to verbatim) makes no claim to hold.
    served.expires.filter(|floor| expires < *floor).map(|floor| {
        format!(
            "upstream index expires {expires} is lower than the {floor} of the catalog this output serves: a rollback"
        )
    })
}

/// The private state directory of one trust-root resolution.
fn trust_state_dir() -> std::io::Result<tempfile::TempDir> {
    super::resign::live::private_state_dir()
}

/// One trust root per Sigstore instance a keyless entry names, as ocx's `IndexTrust` resolves them:
/// the instance's own table, its convention path, then TUF for the public one.
///
/// The state directory is private to this call: a fresh `0700` temporary directory, dropped when
/// the roots are resolved, so every check starts from ocx's embedded TUF root. Nothing under the
/// operator's cache root, which CI persists between runs, can plant a trusted root (CWE-349).
///
/// Only a list with a keyless entry reads the host's `config.toml`; key entries need no root.
///
/// # Errors
///
/// The reason, text only, a root or the config could not be had.
async fn resolve_trust_roots(
    signers: &[CompiledPolicy],
) -> Result<Vec<ocx_sign::verify::trust_resolve::ResolvedRoot>, String> {
    let keyless = signers
        .iter()
        .flat_map(|policy| &policy.backends)
        .any(|backend| matches!(backend, PolicyBackend::Keyless(_)));
    let instances = if keyless {
        // The vendored ocx_config at the lockstep workspace version parses a chain document, so that
        // version answers its `requires.ocx` exactly as `ocx` on the same host does.
        let requires_gate = OcxRequiresGate::linked_workspace();
        let inputs = ConfigInputs {
            explicit_path: None,
            explicit_project_path: None,
            cwd: None,
            received_config_list: None,
            requires_gate: &requires_gate,
        };
        ConfigLoader::load(inputs)
            .await
            .map_err(|error| format!("the sync host's config.toml cannot be read for the Sigstore instances: {error}"))?
            .sigstore
            .unwrap_or_default()
    } else {
        SigstoreInstances::default()
    };
    let rekor = instances
        .public()
        .rekor_url
        .unwrap_or_else(|| ocx_oci::endpoint::DEFAULT_REKOR_URL.to_owned());
    let rekor = ocx_oci::endpoint::validate_sigstore_url(&rekor, "[sigstore] rekor_url")
        .map_err(|error| format!("the configured Rekor URL is refused: {error}"))?;
    let rekor_cache_key = ocx_sign::verify::trust_cache::cache_key_for_rekor(&rekor);
    let directory = trust_state_dir()
        .map_err(|error| format!("a private state directory for the Sigstore trust roots cannot be made: {error}"))?;
    let state = SigningStatePaths::new(directory.path());
    resolve_policy_trust_roots(
        signers,
        Some(&instances),
        &|authority: &SigstoreAuthority| ConfigLoader::home_sigstore_trusted_root_path_for(authority),
        &state,
        &rekor_cache_key,
        false,
    )
    .await
    .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "index_check/tests.rs"]
mod tests;
