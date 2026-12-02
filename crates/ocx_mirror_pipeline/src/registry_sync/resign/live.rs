// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The registry-backed [`Backend`]: `ocx_sign`'s verify pipeline for the checks,
//! `sign_backfill::sign_subjects` and an `ocx package attest` child for the
//! signatures. A satellite links only ecosystem crates, so none of this reaches
//! `ocx_package_manager` or `ocx_cli`; the shape of the verify context is the
//! one `ocx package verify` builds.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ocx_exit::{ClassifyExitCode as _, ExitCode};
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::Target;
use ocx_oci::client::OciTransport;
use ocx_oci::client::error::ClientError;
use ocx_oci::referrer::media_types::{
    ANNOTATION_BUNDLE_CONTENT, ANNOTATION_BUNDLE_PREDICATE_TYPE, BUNDLE_CONTENT_DSSE, SIGSTORE_BUNDLE_V03,
};
use ocx_oci::resolve_target::{ResolvedSubject, SignTarget as ResolveTarget};
use ocx_oci::ssrf::{DialPolicy, ProxyRules};
use ocx_oci::{ClientBuilder, Digest, OciIdentifier, PackageRef, native};
use ocx_sign::attest::COSIGN_SIGN_PREDICATE_TYPE;
use ocx_sign::sign::SigningStatePaths;
use ocx_sign::verify::trust_cache::cache_key_for_rekor;
use ocx_sign::verify::{
    AttestationScan, Transparency, TrustRoot, VerificationMode, VerifyContentMode, VerifyContext, VerifyError,
    VerifyErrorKind, VerifyPipeline, resolve_trust_root,
};
use ocx_trust::{CompiledPolicy, PolicyBackend};
use url::Url;

use super::{
    Backend, ResignRequest, SbomVerdict, Verdict, VerifiedSbom, platform_children, predicate_kind, within_limits,
};
use crate::ocx_cli::attest::attest_args;
use crate::ocx_cli::sign::{DEFAULT_REKOR_URL, ResolvedSign, SIGN_TIMEOUT, ocx_child_env, resolve_sign_from_env};
use crate::ocx_cli::{failure_detail, forward_ocx_env, resolve_ocx_binary};
use crate::registry_copy::{self, insecure_registries};
use crate::registry_sync::subset;
use crate::sign_backfill::{SignFilter, SignOptions, SignTarget, sign_subjects};

/// The mirror's own signing material and where it signs; present only for the
/// step after the copy.
struct Signing {
    registry: String,
    sign: ResolvedSign,
}

pub(super) struct Live<'a> {
    request: &'a ResignRequest<'a>,
    source: ocx_oci::Client,
    destination: ocx_oci::Client,
    signing: Option<Signing>,
    /// Where the verify pipeline caches its trust material; private to this
    /// backend and removed with it.
    state: tempfile::TempDir,
}

/// Which registry a check reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Source,
    Destination,
}

impl<'a> Live<'a> {
    /// The backend for the checks before the copy: it reads the source only.
    pub(super) fn verifying(request: &'a ResignRequest<'a>) -> Result<Self, MirrorError> {
        let state = private_state_dir().map_err(|error| {
            MirrorError::ExecutionFailed(vec![format!("cannot create the verify state directory: {error}")])
        })?;
        Ok(Self {
            request,
            // The source is foreign data's reach, so the same SSRF-guarded
            // client shape `sync_package`'s read seam uses.
            source: ClientBuilder::new()
                .plain_http_registries(insecure_registries())
                .ssrf_guard(request.source.trusted_hosts.clone())
                .extra_roots(ocx_mirror_http::extra_roots().clone())
                .build(),
            // The destination is the operator's own config (`build_destination_client`).
            destination: ClientBuilder::new()
                .plain_http_registries(insecure_registries())
                .extra_roots(ocx_mirror_http::extra_roots().clone())
                .build(),
            signing: None,
            state,
        })
    }

    /// The backend for the step after the copy: the mirror's signer, resolved
    /// from `resign.sign`, and the destination it signs on.
    pub(super) fn signing(request: &'a ResignRequest<'a>) -> Result<Self, MirrorError> {
        let sign = resolve_sign_from_env(Some(&request.resign.sign))?
            .ok_or_else(|| MirrorError::SpecUsageError("resign: has no sign: block".to_string()))?;
        let registry = request.destination_registry.to_string();
        Ok(Self {
            signing: Some(Signing { registry, sign }),
            ..Self::verifying(request)?
        })
    }

    fn signing_material(&self) -> Result<&Signing, MirrorError> {
        self.signing.as_ref().ok_or_else(|| {
            MirrorError::ExecutionFailed(vec![
                "re-signing reached the destination before its signer was resolved".into(),
            ])
        })
    }

    /// The location a check reads: client, registry, repository, the hosts the
    /// SSRF floor exempts and the transparency log a keyless signature is under.
    fn side(&self, side: Side) -> Result<Place<'_>, MirrorError> {
        Ok(match side {
            Side::Source => Place {
                client: &self.source,
                registry: self.request.source_registry,
                repository: self.request.source_repository,
                trusted_hosts: self.request.source.trusted_hosts.clone(),
                rekor: DEFAULT_REKOR_URL.to_string(),
                state: self.state.path(),
            },
            Side::Destination => {
                let signing = self.signing_material()?;
                Place {
                    client: &self.destination,
                    registry: &signing.registry,
                    repository: self.request.destination_repository,
                    // Operator-authored config, inside the trust boundary.
                    trusted_hosts: vec![ocx_oci::ssrf::split_host_port(&signing.registry).0.to_string()],
                    rekor: rekor_of(&signing.sign),
                    state: self.state.path(),
                }
            }
        })
    }

    async fn signature_verdict(
        &self,
        side: Side,
        subject: &Digest,
        policy: &CompiledPolicy,
    ) -> Result<Verdict, MirrorError> {
        let place = self.side(side)?;
        let run = Run::prepare(&place, subject, policy).await;
        let verified = match run {
            Ok(run) => VerifyPipeline::run(
                place.client,
                run.context(std::slice::from_ref(policy), VerifyContentMode::Signature),
            )
            .await
            .map(|_| ()),
            Err(kind) => Err(VerifyError::new(place.package(subject), kind)),
        };
        verdict_of(verified, side)
    }

    /// `ocx package attest` as a child of this process, secrets in its
    /// environment only.
    async fn run_attest(&self, subject: &Digest, sbom: &VerifiedSbom) -> Result<(), MirrorError> {
        let signing = self.signing_material()?;
        let target = format!("{}/{}@{subject}", signing.registry, self.request.destination_repository);
        let failed = |code: i32| MirrorError::SignFailed {
            target: target.clone(),
            code,
        };

        // 0600 by `NamedTempFile`; the predicate is not a secret but it is
        // upstream bytes, and nothing else on the host needs to read them.
        let mut file = tempfile::NamedTempFile::new().map_err(|error| {
            tracing::warn!("[attest] cannot create the predicate file: {error}");
            failed(ExitCode::IoError as i32)
        })?;
        file.write_all(&sbom.predicate)
            .and_then(|()| file.flush())
            .map_err(|error| {
                tracing::warn!("[attest] cannot write the predicate file: {error}");
                failed(ExitCode::IoError as i32)
            })?;

        let binary = resolve_ocx_binary().map_err(|error| {
            tracing::warn!("[attest] {error}");
            failed(ExitCode::Unavailable as i32)
        })?;
        let mut command = tokio::process::Command::new(binary);
        command.args(attest_args(&target, file.path(), sbom.kind, &signing.sign));
        forward_ocx_env(&mut command);
        ocx_child_env(&mut command, Some(&signing.sign));
        // Tokio leaves a child running when its future is dropped; on timeout
        // that would orphan an attest still pushing a referrer manifest.
        command.kill_on_drop(true);

        let output = match tokio::time::timeout(SIGN_TIMEOUT, command.output()).await {
            Err(_) => return Err(failed(ExitCode::TempFail as i32)),
            Ok(Err(error)) => {
                tracing::warn!("[attest] failed to spawn ocx: {error}");
                return Err(failed(ExitCode::Unavailable as i32));
            }
            Ok(Ok(output)) => output,
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr); // LOSSY-OK: display
            let stdout = String::from_utf8_lossy(&output.stdout); // LOSSY-OK: display
            tracing::warn!("[attest] {target}: {}", failure_detail(&stderr, &stdout));
            return Err(failed(output.status.code().unwrap_or(ExitCode::Failure as i32)));
        }
        Ok(())
    }
}

impl Backend for Live<'_> {
    async fn platform_manifests(&self) -> Result<Vec<Digest>, MirrorError> {
        let request = self.request;
        let filter = subset::platform_filter(request.source)?;
        let mut contents = BTreeSet::new();
        let mut manifests: Vec<Digest> = Vec::new();
        for entry in registry_copy::tag_copy_plan(request.tags) {
            // Tags often share one index digest; one read answers them all.
            if !subset::is_selected(request.source, &entry.tag) || !contents.insert(entry.content.clone()) {
                continue;
            }
            let identifier = PackageRef::new_registry(request.source_repository, request.source_registry)
                .clone_with_digest(entry.content.clone());
            let fetched = request
                .context
                .source_index
                .fetch_manifest_raw_bytes(&identifier)
                .await
                .map_err(|error| MirrorError::SourceError(format!("{identifier}: {error}")))?;
            let Some((bytes, _, manifest)) = fetched else {
                return Err(MirrorError::SourceError(format!(
                    "{identifier}: the manifest is gone upstream"
                )));
            };
            // Post-hoc like the copy's own check: the fork exposes no pre-read
            // cap on a manifest fetch, so this bounds what is walked, not what
            // was read.
            within_limits(&identifier.to_string(), bytes.len(), 0)?;
            // The copy hashes the bytes it fetches against the same digest, so
            // the children verified here are the children it pushes.
            if entry.content.algorithm().hash(&bytes) != entry.content {
                return Err(MirrorError::SourceError(format!(
                    "{identifier}: the registry served bytes that do not hash to the digest"
                )));
            }
            for digest in platform_children(&manifest, &entry.content, &filter) {
                if !manifests.contains(&digest) {
                    manifests.push(digest);
                    within_limits(&identifier.to_string(), 0, manifests.len())?;
                }
            }
        }
        Ok(manifests)
    }

    async fn signature_referrers(&self, subject: &Digest) -> usize {
        let reference = native::Reference::with_digest(
            self.request.source_registry.to_string(),
            self.request.source_repository.to_string(),
            subject.to_string(),
        );
        match signature_referrer_count(self.source.transport(), &reference, subject).await {
            Ok(count) => count,
            Err(error) => {
                tracing::debug!("cannot count the signature referrers of {subject}: {error}");
                0
            }
        }
    }

    async fn verify_signature(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<Verdict, MirrorError> {
        self.signature_verdict(Side::Source, subject, policy).await
    }

    async fn verify_sboms(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<SbomVerdict, MirrorError> {
        let place = self.side(Side::Source)?;
        let content = VerifyContentMode::Attestation { predicate_type: None };
        let scan = match Run::prepare(&place, subject, policy).await {
            Ok(run) => {
                VerifyPipeline::run_attestations(place.client, run.context(std::slice::from_ref(policy), content)).await
            }
            Err(kind) => Err(VerifyError::new(place.package(subject), kind)),
        };
        let scan = match scan {
            Ok(scan) => scan,
            // Nothing attached is the usual package, not a refusal.
            Err(error) if matches!(error.kind, VerifyErrorKind::AttestationNotFound) => {
                return Ok(SbomVerdict::Verified(Vec::new()));
            }
            Err(error) => return refusal(&error, Side::Source).map(SbomVerdict::Refused),
        };
        // One candidate that failed is enough: the copy carries every referrer
        // verbatim, and the mirror signs only what it saw verify.
        if let Some(refused) = scan.refused.first() {
            return Ok(SbomVerdict::Refused(format!(
                "referrer {} was refused: {}",
                refused.referrer_digest, refused.reason
            )));
        }
        Ok(SbomVerdict::Verified(sbom_predicates(&scan)))
    }

    async fn destination_sboms(
        &self,
        subject: &Digest,
        policy: &CompiledPolicy,
    ) -> Result<Vec<VerifiedSbom>, MirrorError> {
        let place = self.side(Side::Destination)?;
        let content = VerifyContentMode::Attestation { predicate_type: None };
        let scan = match Run::prepare(&place, subject, policy).await {
            Ok(run) => {
                VerifyPipeline::run_attestations(place.client, run.context(std::slice::from_ref(policy), content)).await
            }
            Err(kind) => Err(VerifyError::new(place.package(subject), kind)),
        };
        match scan {
            // The upstream's attestations ride along and refuse under the mirror's own policy:
            // only the matches count.
            Ok(scan) => Ok(sbom_predicates(&scan)),
            Err(error) if matches!(error.kind, VerifyErrorKind::AttestationNotFound) => Ok(Vec::new()),
            Err(error) => refusal(&error, Side::Destination).map(|reason| {
                tracing::debug!("cannot read the destination SBOMs of {subject}: {reason}");
                Vec::new()
            }),
        }
    }

    async fn verify_destination(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<Verdict, MirrorError> {
        self.signature_verdict(Side::Destination, subject, policy).await
    }

    async fn destination_signature_referrers(&self, subject: &Digest) -> Result<usize, MirrorError> {
        let signing = self.signing_material()?;
        let reference = native::Reference::with_digest(
            signing.registry.clone(),
            self.request.destination_repository.to_string(),
            subject.to_string(),
        );
        signature_referrer_count(self.destination.transport(), &reference, subject)
            .await
            .map_err(|error| {
                MirrorError::TargetError(format!("{subject}: cannot list its signature referrers: {error}"))
            })
    }

    async fn sign(&self, subjects: &[Digest]) -> Result<(), MirrorError> {
        let signing = self.signing_material()?;
        let targets: Vec<SignTarget> = subjects
            .iter()
            .map(|subject| SignTarget {
                // `sign_subjects` signs `repo@digest` whatever a tag says.
                tag: String::new(),
                platform: None,
                subject: subject.clone(),
            })
            .collect();
        let target = Target {
            registry: signing.registry.clone(),
            repository: self.request.destination_repository.to_string(),
        };
        let options = SignOptions {
            target: &target,
            transport: self.destination.transport(),
            // Forced: the copy carried the upstream's signature over, and the
            // default filter reads any signature as "already signed". Which
            // manifests the mirror's own signature is still missing from was
            // decided by the caller.
            filter: SignFilter {
                force: true,
                identity: None,
                issuer: None,
            },
            dry_run: false,
            max_retries: self.request.context.max_retries,
        };
        let report = sign_subjects(&targets, &signing.sign, &options).await?;
        match report
            .items
            .iter()
            .find_map(|item| item.error.as_ref().map(|error| (item, error)))
        {
            Some((item, error)) => Err(MirrorError::SignFailed {
                target: format!("{}/{}@{}", target.registry, target.repository, item.subject),
                code: error.exit,
            }),
            None => Ok(()),
        }
    }

    async fn attest(&self, subject: &Digest, sbom: &VerifiedSbom) -> Result<(), MirrorError> {
        self.run_attest(subject, sbom).await
    }
}

/// How many referrers of `subject` ocx's verifier can charge against its
/// signature window before a signature of its own, from the raw listing.
///
/// Not `list_signature_candidates`, which stops at ocx's eight-candidate
/// window: the count has to say how far past it a manifest already is.
async fn signature_referrer_count(
    transport: &dyn OciTransport,
    image: &native::Reference,
    subject: &Digest,
) -> Result<usize, ClientError> {
    let listing = transport.list_referrers_with_fallback(image, subject, None).await?;
    Ok(count_charged_referrers(&listing.descriptors))
}

/// The referrers that positively announce themselves as signatures, so they take
/// one of the verifier's eight signature-candidate slots ahead of a new one.
///
/// Mirrors `ocx_sign::verify::pipeline::scan`, conservatively: only a Sigstore
/// bundle whose annotations name a DSSE envelope of the cosign signature
/// predicate counts. A bundle without those hints is advisory only: the verifier
/// charges a slot from what it reads, not from the listing, so a genuine
/// attestation listed bare spends none, and refusing on the listing would turn
/// such a destination away for good. The self-check after signing, with the real
/// verifier, is the gate for them. Cosign `.sig` sidecars go through the separate
/// simple-signing path and are not in this cap.
pub(super) fn count_charged_referrers(descriptors: &[ocx_oci::Descriptor]) -> usize {
    descriptors
        .iter()
        .filter(|descriptor| {
            matches!(descriptor.artifact_type.as_deref(), None | Some(SIGSTORE_BUNDLE_V03))
                && is_hinted_signature(descriptor)
        })
        .count()
}

fn is_hinted_signature(descriptor: &ocx_oci::Descriptor) -> bool {
    let Some(annotations) = descriptor.annotations.as_ref() else {
        return false;
    };
    annotations
        .get(ANNOTATION_BUNDLE_CONTENT)
        .is_some_and(|hint| hint == BUNDLE_CONTENT_DSSE)
        && annotations
            .get(ANNOTATION_BUNDLE_PREDICATE_TYPE)
            .is_some_and(|hint| hint == COSIGN_SIGN_PREDICATE_TYPE)
}

/// A registry location a check reads, with what the verify context needs of it.
struct Place<'a> {
    client: &'a ocx_oci::Client,
    registry: &'a str,
    repository: &'a str,
    trusted_hosts: Vec<String>,
    rekor: String,
    state: &'a Path,
}

impl Place<'_> {
    fn package(&self, subject: &Digest) -> PackageRef {
        PackageRef::new_registry(self.repository, self.registry).clone_with_digest(subject.clone())
    }
}

/// Everything one verify run borrows, owned so the context can lend it.
struct Run {
    package: PackageRef,
    subject: ResolvedSubject,
    trust_root: TrustRoot,
    transparency: Transparency,
    rekor_url: Url,
    rules: Arc<ProxyRules>,
    insecure_hosts: Vec<String>,
    trusted_hosts: Vec<String>,
    state: PathBuf,
}

impl Run {
    /// The subject addressed by digest, the trust root its policy needs and the
    /// state the pipeline caches in.
    async fn prepare(place: &Place<'_>, subject: &Digest, policy: &CompiledPolicy) -> Result<Self, VerifyErrorKind> {
        let rekor_url = Url::parse(&place.rekor).map_err(|error| VerifyErrorKind::Internal(Box::new(error)))?;
        let state = place.state.to_path_buf();
        let (trust_root, transparency) = if policy
            .backends
            .iter()
            .any(|backend| matches!(backend, PolicyBackend::Keyless(_)))
        {
            // The same ladder `ocx package verify` takes for a keyless signer:
            // the cache, then the public-good root over TUF.
            let root = resolve_trust_root(
                None,
                None,
                None,
                &SigningStatePaths::new(&state),
                &cache_key_for_rekor(&rekor_url),
                false,
            )
            .await?;
            (root, Transparency::Verify)
        } else {
            // A key needs no root; its log evidence is checked only where a root
            // can check it, as `ocx package verify` does for a key-only set.
            (TrustRoot::default(), Transparency::VerifyIfRootAvailable)
        };
        let package = place.package(subject);
        let physical = OciIdentifier::from_parts(place.repository, place.registry).clone_with_digest(subject.clone());
        Ok(Self {
            package,
            subject: ResolvedSubject {
                // A platform manifest by digest, so no enclosing index to resolve through.
                target: ResolveTarget {
                    subject_digest: subject.clone(),
                    enclosing_index: None,
                },
                index_members: Vec::new(),
                physical,
            },
            trust_root,
            transparency,
            rekor_url,
            rules: ocx_oci::ssrf::proxy_rules(),
            insecure_hosts: insecure_registries(),
            trusted_hosts: place.trusted_hosts.clone(),
            state,
        })
    }

    fn context<'a>(&'a self, policies: &'a [CompiledPolicy], content: VerifyContentMode) -> VerifyContext<'a> {
        let resolved = self.subject.clone();
        VerifyContext {
            identifier: &self.package,
            platform: None,
            policies,
            no_cache: false,
            dial: DialPolicy {
                insecure_hosts: &self.insecure_hosts,
                trusted_hosts: &self.trusted_hosts,
                rules: &self.rules,
            },
            resolve: Box::new(move |_, _| {
                let resolved = resolved.clone();
                Box::pin(async move { Ok(resolved) })
            }),
            trust_root: &self.trust_root,
            rekor_url: &self.rekor_url,
            state: SigningStatePaths::new(&self.state),
            offline: false,
            content,
            verification: VerificationMode::Demand,
            signature_format: None,
            allow_unlogged_signature: false,
            report_all: false,
            transparency: self.transparency,
        }
    }
}

/// A directory only this backend can reach, for the verify pipeline's trust
/// material and referrer capability: a random name made `0700`, never one
/// another local user could create first and have the pipeline load from.
pub(crate) fn private_state_dir() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("ocx-mirror-verify-");
    // `tempdir` alone creates with the process umask, which is not private.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

/// Whether reading the source with the client's own resolver would hand the
/// operator's credential to a host the operator did not name.
///
/// The resolver keys `OCX_AUTH_<slug>_*` on a slug that collapses `.` and `-`,
/// so a host from the upstream root that merely looks like a credentialed one
/// resolves its credentials; `registry_copy::ensure_source_auth` seeds such a
/// host anonymous, and the verify client cannot be told to. `allowed` is the
/// source's `registry:` and its `trusted_hosts`, as for the copy.
pub(super) fn credential_leaks(registry: &str, allowed: &[&str], resolved: &native::Auth) -> bool {
    !allowed.contains(&registry) && !matches!(resolved, native::Auth::Anonymous)
}

/// Refuse the package when verifying against its source host would send a
/// credential the operator never named it for.
///
/// # Errors
///
/// [`MirrorError::ResignCredentialRefused`] for such a host; the package fails and the
/// run goes on.
pub(super) async fn guard_source_credential(request: &ResignRequest<'_>) -> Result<(), MirrorError> {
    let allowed: Vec<&str> = std::iter::once(request.source.registry.as_str())
        .chain(request.source.trusted_hosts.iter().map(String::as_str))
        .collect();
    let resolved = request
        .context
        .source_auth
        .get_or_fallback(request.source_registry)
        .await?;
    refuse_leaked_credential(request.package, request.source_registry, &allowed, &resolved)
}

/// The refusal [`guard_source_credential`] raises, split out so it is testable without a registry context.
pub(super) fn refuse_leaked_credential(
    package: &str,
    registry: &str,
    allowed: &[&str],
    resolved: &native::Auth,
) -> Result<(), MirrorError> {
    if credential_leaks(registry, allowed, resolved) {
        return Err(MirrorError::ResignCredentialRefused(format!(
            "{package:?}: re-signing refused to send credentials to {registry:?}, which is neither the source's registry nor one of its trusted_hosts. List it in trusted_hosts to verify against it"
        )));
    }
    Ok(())
}

/// The `--rekor-url` the mirror signs under, so the self-check reads the same
/// log; the public one when the signer names none.
fn rekor_of(sign: &ResolvedSign) -> String {
    rekor_flag(sign.flags()).unwrap_or(DEFAULT_REKOR_URL).to_string()
}

pub(super) fn rekor_flag(flags: &[String]) -> Option<&str> {
    flags
        .windows(2)
        .find(|pair| pair[0] == "--rekor-url")
        .map(|pair| pair[1].as_str())
}

/// The SBOM predicates among a scan's verified attestations; any other attestation type is not re-signed.
fn sbom_predicates(scan: &AttestationScan) -> Vec<VerifiedSbom> {
    scan.matches
        .iter()
        .filter_map(|found| {
            Some(VerifiedSbom {
                kind: predicate_kind(&found.attestation.predicate_type)?,
                predicate: found.attestation.predicate.get().as_bytes().to_vec(),
            })
        })
        .collect()
}

/// A verify outcome as the verdict the re-signing decides on. A budget stop is
/// `Truncated` only at the destination: upstream data that exhausts a budget is a
/// refusal of that data.
pub(super) fn verdict_of(verified: Result<(), VerifyError>, side: Side) -> Result<Verdict, MirrorError> {
    match verified {
        Ok(()) => Ok(Verdict::Verified),
        Err(error) if side == Side::Destination && is_truncation(&error.kind) => {
            Ok(Verdict::Truncated(error.kind.to_string()))
        }
        Err(error) => refusal(&error, side).map(Verdict::Refused),
    }
}

/// Whether the verifier gave up at one of its scan budgets, so the refusal is
/// about the destination's crowding, not about any signature.
pub(super) fn is_truncation(kind: &VerifyErrorKind) -> bool {
    matches!(
        kind,
        VerifyErrorKind::CandidateLimitExhausted { .. }
            | VerifyErrorKind::TooManyAttestations { .. }
            | VerifyErrorKind::AttestationBudgetExhausted { .. }
    )
}

/// A failed verification as the operator reads it: the reason, when the failure
/// says "this does not verify", and an error that aborts the run when it says
/// "I could not look".
pub(super) fn refusal(error: &VerifyError, side: Side) -> Result<String, MirrorError> {
    match error.kind.classify() {
        Some(ExitCode::NotFound | ExitCode::PermissionDenied | ExitCode::DataError) => Ok(error.kind.to_string()),
        _ => {
            let message = format!("{}: {}", error.identifier, error.kind);
            Err(match side {
                Side::Source => MirrorError::SourceError(message),
                Side::Destination => MirrorError::TargetError(message),
            })
        }
    }
}
