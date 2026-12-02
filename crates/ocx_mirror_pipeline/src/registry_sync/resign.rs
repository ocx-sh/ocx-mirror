// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Re-signing: verify an upstream package under its root's
//! `publishers`, copy it, sign the copy with the mirror's identity and append
//! the mirror's `publishers` entry.
//!
//! The call order `sync_package` follows is fixed: [`verify_before_copy`]
//! before any destination write, [`sign_after_copy`] after the digest-pinned
//! copy, [`append_publisher`] in the root write. Upstream signatures and
//! attestations are still copied verbatim; this adds the mirror's beside them.
//!
//! The decisions live in [`verify_all`] and [`sign_all`], generic over a
//! [`Backend`] so a unit test scripts the registry; [`live::Live`] is the
//! backend that talks to one.

use std::collections::BTreeMap;

use ocx_index::RootTag;
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::{RegistrySource, ResignConfig};
use ocx_oci::{Digest, Platform};
use ocx_trust::{CompiledPolicy, parse_publishers};

use super::index_check::UpstreamIndex;
use crate::ocx_cli::attest::PredicateKind;
use crate::registry_copy::{CopyContext, MANIFEST_FETCH_CEILING, PlatformFilter};

pub(super) mod live;

/// Charged signature candidates on one manifest from which a warning is logged:
/// ocx's verifier inspects at most eight (ocx-sh/ocx#403), so a manifest one
/// short of that is about to hide the next signature it is given.
const CROWDED_SIGNATURES: usize = 7;

/// Signature candidates ocx's verifier inspects on one manifest; a signature
/// ordered past them is never found (ocx-sh/ocx#403). Only bundle referrers whose
/// annotations name them a signature count toward it (`live::count_charged_referrers`).
const SIGNATURE_WINDOW: usize = 8;

/// Platform manifests one package may put under verification; a package past it
/// is refused rather than verified one child at a time without bound.
pub(super) const MAX_PLATFORM_MANIFESTS: usize = 64;

/// Everything the pre-copy verification reads for one package.
pub struct ResignRequest<'a> {
    pub resign: &'a ResignConfig,
    pub upstream: &'a UpstreamIndex,
    /// The upstream root document, authenticated by the index check.
    pub root_bytes: &'a [u8],
    /// The catalog key.
    pub package: &'a str,
    /// The source root's tags; the tags to copy are those of
    /// `registry_copy::tag_copy_plan(tags)` that `subset::is_selected` keeps.
    pub tags: &'a BTreeMap<String, RootTag>,
    pub source: &'a RegistrySource,
    pub source_registry: &'a str,
    pub source_repository: &'a str,
    pub destination_repository: &'a str,
    /// The registry the copy writes to, which the signer files under.
    pub destination_registry: &'a str,
    pub context: &'a CopyContext,
}

/// One SBOM attestation that verified upstream, ready to be attested again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSbom {
    pub kind: PredicateKind,
    /// The predicate document, the bytes the upstream signed.
    pub predicate: Vec<u8>,
}

/// One platform manifest whose upstream signature verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSubject {
    /// The digest verified upstream, which is the digest the copy pushes and
    /// the one the mirror signs.
    pub digest: Digest,
    /// Its SBOM attestations, every one of which verified.
    pub sboms: Vec<VerifiedSbom>,
}

/// A package whose upstream signatures and attestations verified: the proof
/// that signing its copy is allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResignPlan {
    /// The upstream root's `publishers`, the list the verification ran under.
    pub publishers: serde_json::Value,
    /// What the copy pushes and the mirror signs, in the order the tags list it.
    pub platforms: Vec<VerifiedSubject>,
}

/// What signing the copy did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResignOutcome {
    /// Platform manifests signed by the mirror.
    pub signed: usize,
}

/// Read the root's `publishers` and verify every platform
/// manifest's signatures and every SBOM attestation under them, before any
/// destination write. `None` when nothing is to be re-signed.
///
/// # Errors
///
/// [`MirrorError::ResignUnverified`] for a source whose upstream index did not
/// verify, [`MirrorError::NoUpstreamPublishers`],
/// [`MirrorError::PackageSignerNotListed`],
/// [`MirrorError::ResignCredentialRefused`] for a source host that would
/// receive an unnamed credential, [`MirrorError::ResignUpstreamTooLarge`] for
/// an image index over the ceiling or child cap, and
/// [`MirrorError::ResignPublisherMismatch`] when `resign.publisher` also
/// verifies an upstream signature; each fails the package. A registry that did
/// not answer, or `sign:` material that cannot be reached, is an error without
/// a slug, which aborts the run.
pub async fn verify_before_copy(request: &ResignRequest<'_>) -> Result<Option<ResignPlan>, MirrorError> {
    // Resolved only to fail here: a missing token or key is the operator's, and
    // finding it after the copy would leave every package half done.
    crate::ocx_cli::sign::resolve_sign_from_env(Some(&request.resign.sign))?;
    live::guard_source_credential(request).await?;
    let backend = live::Live::verifying(request)?;
    verify_all(
        &backend,
        request.upstream,
        request.root_bytes,
        request.package,
        &request.resign.publisher,
    )
    .await
}

/// Sign each destination platform manifest and re-attest each verified SBOM
/// predicate through the shared signing and attesting entry points, then
/// verify one new signature against `resign.publisher` alone.
///
/// # Errors
///
/// [`MirrorError::ResignDestinationCrowded`] when the mirror's signature would
/// fall outside the verifier's window; [`MirrorError::ResignPublisherMismatch`]
/// when the self-check fails; [`MirrorError::ResignSignFailed`] for a signature or attestation that could not be
/// filed.
pub async fn sign_after_copy(request: &ResignRequest<'_>, plan: &ResignPlan) -> Result<ResignOutcome, MirrorError> {
    let backend = live::Live::signing(request)?;
    sign_all(&backend, plan, &request.resign.publisher, request.package).await
}

/// The plan narrowed to the manifests the copy pushed: `pushed` is each manifest
/// body a confirmed tag put on the destination (the upstream's, or the
/// platform-subset index that replaced it). A subject no confirmed tag reaches
/// is dropped, so a tag the copy skipped or failed is never signed; a body that
/// is not a manifest reaches nothing.
pub fn retain_confirmed<'a>(
    mut plan: ResignPlan,
    pushed: impl IntoIterator<Item = (&'a Digest, &'a [u8])>,
    filter: &PlatformFilter,
) -> ResignPlan {
    let reached: std::collections::BTreeSet<Digest> = pushed
        .into_iter()
        .filter_map(|(digest, bytes)| {
            let manifest = serde_json::from_slice::<ocx_oci::Manifest>(bytes).ok()?;
            Some(platform_children(&manifest, digest, filter))
        })
        .flatten()
        .collect();
    plan.platforms.retain(|subject| reached.contains(&subject.digest));
    plan
}

/// Whether a published root already names `publisher`: the mark that a package
/// was re-signed, since the root gains the entry only after the signing step.
pub fn names_publisher(root_bytes: &[u8], publisher: &serde_json::Value) -> bool {
    serde_json::from_slice::<serde_json::Value>(root_bytes)
        .ok()
        .and_then(|root| {
            root.get("publishers")
                .and_then(serde_json::Value::as_array)
                .map(|list| list.contains(publisher))
        })
        .unwrap_or(false)
}

/// Append `publisher` to the root's `publishers`, skipping an
/// equal entry and keeping the upstream entries and their order. `None` leaves
/// the root as it is.
///
/// A root without a `publishers` array is left alone as well: re-signing only
/// ever reaches a root that declared one, and creating the array here would
/// make the mirror the only publisher a client could verify under.
pub fn append_publisher(root: &mut serde_json::Value, publisher: Option<&serde_json::Value>) {
    let Some(publisher) = publisher else { return };
    let Some(publishers) = root.get_mut("publishers").and_then(serde_json::Value::as_array_mut) else {
        return;
    };
    if !publishers.contains(publisher) {
        publishers.push(publisher.clone());
    }
}

/// Whether a signature check passed. A refusal carries why, for the message.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Verified,
    Refused(String),
    /// The verifier stopped at one of its budgets before reaching every
    /// candidate, so the refusal says nothing about the signature itself.
    Truncated(String),
}

/// What reading a manifest's SBOM attestations found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SbomVerdict {
    /// Every attestation verified; they may be none.
    Verified(Vec<VerifiedSbom>),
    /// One did not, or an SBOM is attached unsigned.
    Refused(String),
}

/// Refuse a manifest or a package past the bounds verification works within.
///
/// Bounded here and not only by the copy, which fetches the same manifest later:
/// the verification walks every child, so an index of thousands would otherwise
/// cost a registry round trip each before the copy could refuse it.
pub(super) fn within_limits(what: &str, manifest_bytes: usize, children: usize) -> Result<(), MirrorError> {
    if manifest_bytes > MANIFEST_FETCH_CEILING {
        return Err(MirrorError::ResignUpstreamTooLarge(format!(
            "{what}: the manifest is {manifest_bytes} bytes, past the {MANIFEST_FETCH_CEILING}-byte ceiling, so its children are not verified"
        )));
    }
    if children > MAX_PLATFORM_MANIFESTS {
        return Err(MirrorError::ResignUpstreamTooLarge(format!(
            "{what}: {children} platform manifests, past the {MAX_PLATFORM_MANIFESTS} that one package may have verified"
        )));
    }
    Ok(())
}

/// The registry-facing steps of re-signing. An `Err` is a registry or tool that
/// did not answer and aborts the run; a refusal is a [`Verdict`], which fails
/// one package.
trait Backend {
    /// The platform manifests the copy pushes, by digest.
    async fn platform_manifests(&self) -> Result<Vec<Digest>, MirrorError>;
    /// How many signature referrers the source holds for `subject`; a listing
    /// that fails counts as none, since the warning it feeds is only advice.
    async fn signature_referrers(&self, subject: &Digest) -> usize;
    /// Whether a signature of `subject` at the source verifies under `policy`.
    async fn verify_signature(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<Verdict, MirrorError>;
    /// The SBOM attestations of `subject` at the source, verified under `policy`.
    async fn verify_sboms(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<SbomVerdict, MirrorError>;
    /// The SBOM attestations of `subject` at the destination that verify under `policy`; ones that
    /// do not (the upstream's, copied verbatim) are not an error here.
    async fn destination_sboms(
        &self,
        subject: &Digest,
        policy: &CompiledPolicy,
    ) -> Result<Vec<VerifiedSbom>, MirrorError>;
    /// Whether a signature of `subject` at the destination verifies under `policy`.
    async fn verify_destination(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<Verdict, MirrorError>;
    /// How many referrers of `subject` the destination holds that ocx's verifier
    /// charges against its signature window, counted from the raw listing; a listing that fails is an error, since the count
    /// gates a write.
    async fn destination_signature_referrers(&self, subject: &Digest) -> Result<usize, MirrorError>;
    /// Sign each destination manifest, by digest.
    async fn sign(&self, subjects: &[Digest]) -> Result<(), MirrorError>;
    /// Attest `sbom` on the destination manifest `subject`, by digest.
    async fn attest(&self, subject: &Digest, sbom: &VerifiedSbom) -> Result<(), MirrorError>;
}

fn is_crowded(signature_referrers: usize) -> bool {
    signature_referrers >= CROWDED_SIGNATURES
}

/// The upstream root's `publishers` as written, or the refusal for a root that
/// declares none.
fn upstream_publishers(root_bytes: &[u8], package: &str) -> Result<serde_json::Value, MirrorError> {
    let declared = serde_json::from_slice::<serde_json::Value>(root_bytes)
        .ok()
        .and_then(|root| root.get("publishers").cloned())
        .filter(|publishers| publishers.as_array().is_none_or(|list| !list.is_empty()));
    declared.ok_or_else(|| {
        MirrorError::NoUpstreamPublishers(format!(
            "{package:?}: no publishers declared upstream; re-signing verifies before it signs"
        ))
    })
}

/// `publishers` as one ANY-of policy, or why no entry is one this build can
/// verify under (unrecognised kind, malformed entry).
fn compile_publishers(publishers: &serde_json::Value) -> Result<CompiledPolicy, String> {
    parse_publishers(publishers).compile().map_err(|refusal| match refusal {
        ocx_trust::PublishersRefusal::Unrecognised { reasons } | ocx_trust::PublishersRefusal::Invalid { reasons } => {
            reasons.join("; ")
        }
    })
}

/// `resign.publisher` as a policy of its own, never beside the upstream's: the
/// self-check has to find the signature this run filed, not one the copy carried
/// over.
fn own_policy(publisher: &serde_json::Value, package: &str) -> Result<CompiledPolicy, MirrorError> {
    compile_publishers(&serde_json::Value::Array(vec![publisher.clone()])).map_err(|reasons| {
        MirrorError::ResignPublisherMismatch(format!(
            "{package:?}: resign.publisher does not match the identity that signed: it names no signer this build can verify under: {reasons}"
        ))
    })
}

/// The pre-copy half: every platform manifest the copy pushes, and every SBOM
/// attestation on it, verified under the upstream root's `publishers`.
async fn verify_all<B: Backend>(
    backend: &B,
    upstream: &UpstreamIndex,
    root_bytes: &[u8],
    package: &str,
    publisher: &serde_json::Value,
) -> Result<Option<ResignPlan>, MirrorError> {
    // `served_index::decide` refuses this at source level; the root's
    // `publishers` are only as good as the catalog that vouched for the root.
    if !matches!(upstream, UpstreamIndex::Verified { .. }) {
        return Err(MirrorError::ResignUnverified(format!(
            "{package:?}: re-signing needs a verified upstream index, and the publishers of an unverified root are not trusted"
        )));
    }
    let publishers = upstream_publishers(root_bytes, package)?;
    let policy = compile_publishers(&publishers).map_err(|reasons| {
        MirrorError::NoUpstreamPublishers(format!(
            "{package:?}: the upstream publishers name no signer this build can verify under: {reasons:?}"
        ))
    })?;

    let own = own_policy(publisher, package)?;

    let mut platforms = Vec::new();
    for digest in backend.platform_manifests().await? {
        let referrers = backend.signature_referrers(&digest).await;
        if is_crowded(referrers) {
            tracing::warn!(
                "{package:?}: {digest} already carries {referrers} signature candidates upstream; ocx verifies at most {SIGNATURE_WINDOW}, so a further signature may not be found"
            );
        }
        // A scan that ended at a budget found no matching signature either, so it is no pass.
        if let Verdict::Refused(reason) | Verdict::Truncated(reason) =
            backend.verify_signature(&digest, &policy).await?
        {
            return Err(MirrorError::PackageSignerNotListed(format!(
                "{package:?}: no signature of {digest} verifies under the upstream publishers: {reason:?}"
            )));
        }
        // The self-check reads the destination, which holds the upstream's
        // signatures verbatim: a publisher that verifies one of them would let
        // the check pass without the mirror's own signature ever being filed.
        if backend.verify_signature(&digest, &own).await? == Verdict::Verified {
            return Err(MirrorError::ResignPublisherMismatch(format!(
                "{package:?}: resign.publisher also matches an upstream signer of {digest}, so the mirror's own signature could not be told apart from it; name an identity the upstream does not sign as"
            )));
        }
        let sboms = match backend.verify_sboms(&digest, &policy).await? {
            SbomVerdict::Verified(sboms) => sboms,
            SbomVerdict::Refused(reason) => {
                return Err(MirrorError::PackageSignerNotListed(format!(
                    "{package:?}: an SBOM attestation of {digest} does not verify under the upstream publishers: {reason:?}"
                )));
            }
        };
        platforms.push(VerifiedSubject { digest, sboms });
    }
    Ok((!platforms.is_empty()).then_some(ResignPlan { publishers, platforms }))
}

/// A child's failed signature or attestation as the package's own failure: the
/// shared [`MirrorError::SignFailed`] has no slug, so it would end the run.
///
/// Only a verdict is the package's. The runner reports a missing binary, a spawn
/// failure, a timeout and a temp-file error as the sysexits codes below, so those
/// stay run-ending: the tool did not answer, and the next run may.
fn resign_failure(error: MirrorError) -> MirrorError {
    use ocx_exit::ExitCode;
    const NO_ANSWER: [i32; 3] = [
        ExitCode::Unavailable as i32,
        ExitCode::IoError as i32,
        ExitCode::TempFail as i32,
    ];
    match error {
        MirrorError::SignFailed { target, code } if !NO_ANSWER.contains(&code) => {
            MirrorError::ResignSignFailed { target, code }
        }
        other => other,
    }
}

/// Whether two SBOMs are the same document of the same kind, whatever their byte layout.
fn same_predicate(left: &VerifiedSbom, right: &VerifiedSbom) -> bool {
    left.kind == right.kind
        && match (
            serde_json::from_slice::<serde_json::Value>(&left.predicate),
            serde_json::from_slice::<serde_json::Value>(&right.predicate),
        ) {
            (Ok(left), Ok(right)) => left == right,
            _ => left.predicate == right.predicate,
        }
}

/// The post-copy half: attest, sign, then prove the signature verifies as the
/// publisher the root is about to name.
async fn sign_all<B: Backend>(
    backend: &B,
    plan: &ResignPlan,
    publisher: &serde_json::Value,
    package: &str,
) -> Result<ResignOutcome, MirrorError> {
    let own = own_policy(publisher, package)?;

    // A manifest the mirror already signed is finished: signing again would
    // spend one of the eight candidates ocx's verifier inspects on a duplicate.
    let mut pending = Vec::new();
    for subject in &plan.platforms {
        match backend.verify_destination(&subject.digest, &own).await? {
            Verdict::Verified => {}
            Verdict::Refused(_) => pending.push(subject),
            // The scan ended at the verifier's budget before the mirror's signature:
            // signing again adds one more signature every run and is never found.
            Verdict::Truncated(reason) => {
                return Err(MirrorError::ResignDestinationCrowded(format!(
                    "{package:?}: ocx's verifier ended the scan of {} before it reached a signature of the mirror's ({reason}); the destination holds too many signatures, so a new one would fall outside the scan; remove old signature referrers from the destination package, then run again",
                    subject.digest
                )));
            }
        }
    }

    // A retry after a partial failure finds the SBOMs it already attested. Keyless bundles differ
    // every time, so attesting again would pile referrers up until the destination is crowded.
    let mut to_attest = Vec::new();
    for subject in &pending {
        let held = backend.destination_sboms(&subject.digest, &own).await?;
        let missing: Vec<&VerifiedSbom> = subject
            .sboms
            .iter()
            .filter(|sbom| !held.iter().any(|have| same_predicate(have, sbom)))
            .collect();
        to_attest.push((*subject, missing));
    }

    // The destination holds the upstream's signatures too. From eight on, ocx's
    // verifier never reaches a signature added after them, so signing again
    // would push one every run without it ever being found (ocx-sh/ocx#403).
    // Only referrers hinted as signatures count: the SBOM attestations this run
    // adds carry the in-toto predicate hint (`attest/pipeline.rs`
    // `bundle_annotations`), so they are ordered behind every signature and never
    // take a slot, and a bundle listed without hints is left to the self-check below.
    for (subject, _) in &to_attest {
        let charged = backend.destination_signature_referrers(&subject.digest).await?;
        if charged + 1 > SIGNATURE_WINDOW {
            return Err(MirrorError::ResignDestinationCrowded(format!(
                "{package:?}: {} already carries {charged} signature candidates; ocx's verifier inspects {SIGNATURE_WINDOW} per manifest, so the mirror's signature would fall outside that window and could not be verified; remove old signature referrers from the destination package, then run again",
                subject.digest
            )));
        }
    }

    // The signature goes last. It is what marks a manifest finished, so a run
    // that stopped between the two attests again and never skips an attestation.
    for (subject, missing) in &to_attest {
        for sbom in missing {
            backend.attest(&subject.digest, sbom).await.map_err(resign_failure)?;
        }
    }
    if !pending.is_empty() {
        let digests: Vec<Digest> = pending.iter().map(|subject| subject.digest.clone()).collect();
        backend.sign(&digests).await.map_err(resign_failure)?;
    }

    // Every manifest signed this run: each has its own referrers, so one
    // verifying says nothing about the next. Never one that was already finished.
    for subject in &pending {
        match backend.verify_destination(&subject.digest, &own).await? {
            Verdict::Verified => {}
            Verdict::Refused(reason) => {
                return Err(MirrorError::ResignPublisherMismatch(format!(
                    "{package:?}: resign.publisher does not match the identity that signed {}: {reason:?}",
                    subject.digest
                )));
            }
            Verdict::Truncated(reason) => {
                return Err(MirrorError::ResignDestinationCrowded(format!(
                    "{package:?}: ocx's verifier ended the scan of {} without a matching signature ({reason}): either the destination holds too many signatures for it to reach the mirror's, or the mirror's signature does not match resign.publisher; check the signer, remove old signature referrers from the destination package if it is crowded, then run again",
                    subject.digest
                )));
            }
        }
    }
    Ok(ResignOutcome { signed: pending.len() })
}

/// The platform manifests one tag's content puts on the destination: each
/// platform child of an image index that `filter` keeps, or the manifest itself.
///
/// Under [`PlatformFilter::All`] the copy pushes every `manifests[]` child, so a
/// child with no platform, or an `unknown` one, is pushed and neither verified
/// nor re-signed here, as `Index::fetch_candidates` skips it; nothing unverified
/// is signed. Under [`PlatformFilter::Only`] the copy drops such a child. A subset keeps a child any listed platform is compatible with, which
/// can only verify more than a platform-filtered copy needs and never less.
fn platform_children(manifest: &ocx_oci::Manifest, content: &Digest, filter: &PlatformFilter) -> Vec<Digest> {
    let ocx_oci::Manifest::ImageIndex(index) = manifest else {
        return vec![content.clone()];
    };
    index
        .manifests
        .iter()
        .filter_map(|entry| {
            let offered = Platform::candidate_from_descriptor(entry)?;
            let kept = match filter {
                PlatformFilter::All => true,
                PlatformFilter::Only(wanted) => wanted.iter().any(|wanted| ocx_oci::is_compatible(wanted, &offered)),
            };
            kept.then(|| Digest::try_from(entry.digest.clone()).ok()).flatten()
        })
        .collect()
}

/// The `ocx package attest --type` an SBOM predicate type stands for; `None`
/// for any other attestation, which the copy carries and this does not re-sign.
fn predicate_kind(predicate_type: &str) -> Option<PredicateKind> {
    use ocx_sign::attest::predicate::PredicateType;
    match predicate_type {
        uri if uri == PredicateType::CycloneDx.uri() => Some(PredicateKind::CycloneDx),
        uri if uri == PredicateType::Spdx.uri() => Some(PredicateKind::Spdx),
        _ => None,
    }
}

#[cfg(test)]
#[path = "resign/tests.rs"]
mod tests;
