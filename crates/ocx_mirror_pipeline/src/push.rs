// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use ocx_mirror_source::url_index::SbomRef;
use ocx_mirror_spec::SbomConfig;
use ocx_oci::LayerLayoutSpec;
use ocx_oci::LayerRef;
use ocx_oci::OciIdentifier;
use ocx_package::info::Info;
use ocx_package::metadata::Metadata;
use ocx_package::publisher::{PublishOptions, Publisher};
use ocx_package::version::Version;

use super::mirror_result::MirrorResult;
use super::mirror_task::VariantContext;
use super::ocx_cli::sign::{ResolvedSign, invoke_sign_reference};
use super::sbom::attach::{AttachRequest, attach_sbom, build_timestamp_of, dependencies_of};
use super::sbom::minimal::MinimalAsset;

/// Push a bundled package to the registry and optionally cascade to rolling tags.
///
/// `cascade_versions` is the set of build-tagged versions used to compute
/// cascade blockers. Rolling tags are excluded — build-tagged versions already
/// provide correct blocking semantics.
///
/// When `variant` indicates a default variant, the cascade push also writes
/// the unadorned alias tags (e.g., `3.12.5`, `3.12`, `3`, `latest`) pointing
/// to the same manifest as the variant-prefixed tags — `Publisher`'s own
/// `default` track, re-tagged through the index, no second upload.
///
/// `annotations` are the OCI annotations for this run (see [`ocx_mirror_spec::annotations`]),
/// written onto the image index of every tag the push touches.
///
/// `attest` carries the run's resolved `sign:` block. This leg publishes through
/// `ocx_package`'s [`Publisher`] rather than an `ocx package push` subprocess, so
/// there is no `--sign` to pass: the platform manifest is signed afterwards,
/// by `ocx package sign -p` (C-059). The enclosing index is signed once the
/// version's last platform has landed — by `orchestrator::execute_mirror`,
/// which is the only caller that knows where a version ends. Same division of
/// labour as `push --sign` plus the closing sweep on the subprocess legs (D2).
///
/// `attest.sbom` is the run's `sbom:` block; with it the platform's SBOM is attested
/// right after its signature, by `ocx package attest -p` (this leg has no
/// `ocx package push` to hand `--sbom` to, so a failed attestation leaves the
/// pushed platform in place and fails the leg). Without it nothing changes.
/// The run's signing and SBOM blocks, which every push leg takes together.
#[derive(Clone, Copy, Default)]
pub struct Attestation<'a> {
    pub sign: Option<&'a ResolvedSign>,
    pub sbom: Option<&'a SbomConfig>,
    /// The downloaded upstream asset the platform was built from, for the
    /// minimal SBOM's file component: its URL and the `sha256:<hex>` of the
    /// bytes the mirror downloaded. Without a hash the asset is left out, since
    /// the document must not name a hash nobody computed.
    pub asset_url: Option<&'a str>,
    pub asset_sha256: Option<&'a str>,
    /// The upstream SBOM the task resolved for this platform (C-003).
    pub upstream: Option<&'a SbomRef>,
    /// Where the in-process `sbom.command` left its document, when it ran.
    pub sbom_dir: Option<&'a Path>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "the push identity (publisher, info, bundle, cascade, versions, variant, annotations) plus the attestation block; grouping them would name a struct nothing else constructs"
)]
pub async fn push_and_cascade(
    publisher: &Publisher,
    target: &OciIdentifier,
    info: Info,
    bundle_path: &Path,
    cascade: bool,
    cascade_versions: &BTreeSet<Version>,
    variant: Option<&VariantContext>,
    annotations: &BTreeMap<String, String>,
    attest: Attestation<'_>,
) -> Result<MirrorResult> {
    let sign = attest.sign;
    let version_str = target.tag_or_latest().to_string();
    let platform = info.platform.clone();
    // Cloned only for a spec with `sbom:`: `info` moves into the push below.
    let info_metadata = attest.sbom.map(|_| info.metadata.clone());
    // `Display` on an `OciIdentifier` is `registry/repository:tag` — the exact
    // reference `ocx package sign` takes.
    let signed_ref = target.to_string();
    // ponytail: default layout (no strip/prefix) preserves pre-bump behavior
    // exactly. Archive/binary pushes never cross-repository mount — only the
    // pylock env-push path's wheel layers carry `mount_from`.
    let layers = [LayerRef::File {
        path: bundle_path.to_path_buf(),
        layout: LayerLayoutSpec::default(),
        mount_from: None,
    }];

    // `true` matches the `ocx package push` default, which is what the pipeline
    // push path (`command::package::pipeline::push`) already gets by shelling
    // out — both mirror publish paths write the digest-named safety-net tag.
    let canonical_tag = true;

    // Every push below discards its `PushOutcome` deliberately: this leg pushes
    // one self-contained bundle layer that can never be mounted, so
    // `layer_counts` carries nothing to report, and the sync path it serves
    // writes no run-summary. Layer reuse is reported only on the env-push leg
    // (`python_push`), whose layers do carry `:from=` mount tails.

    if cascade {
        // Default variant aliasing: `default` re-tags the pushed manifest onto
        // the bare track too — e.g. `pgo.lto-3.12.5_b1` also cascades `3.12.5`,
        // `3.12`, `3`, `latest`. A version carrying no variant writes no alias.
        // Nothing extra is signed for it: the bare alias is the same manifest
        // under a second tag (`test_default_variant_aliases_the_bare_tags_to_its_own_manifest`
        // asserts every bare tag resolves to the default variant's own digest,
        // and a non-default variant gets none). A signature is a referrer
        // against the subject digest, not the tag, so the one call below
        // covers the alias — a second would spend another candidate against
        // the verifier's cap.
        let default = variant.is_some_and(|ctx| ctx.is_default);
        publisher
            .push_cascade(
                target,
                vec![info],
                &layers,
                cascade_versions.clone(),
                None,
                canonical_tag,
                default,
                annotations,
                &PublishOptions::default(),
            )
            .await?;

        sign_platform(sign, &signed_ref, &platform.to_string()).await?;
        attach_platform_sbom(
            &attest,
            &info_metadata,
            annotations,
            &signed_ref,
            &version_str,
            &platform.to_string(),
        )
        .await?;
        return Ok(MirrorResult::Pushed {
            version: version_str,
            platform,
            digest: String::new(),
        });
    }

    publisher
        .push(
            target,
            vec![info],
            &layers,
            None,
            canonical_tag,
            false,
            annotations,
            &PublishOptions::default(),
        )
        .await?;

    sign_platform(sign, &signed_ref, &platform.to_string()).await?;
    attach_platform_sbom(
        &attest,
        &info_metadata,
        annotations,
        &signed_ref,
        &version_str,
        &platform.to_string(),
    )
    .await?;

    Ok(MirrorResult::Pushed {
        version: version_str,
        platform,
        digest: String::new(),
    })
}

/// Sign one platform manifest of `reference`, or do nothing without `sign:`.
///
/// A failed signature fails the leg, exactly as a failed `push --sign` fails
/// the subprocess legs: a package that published and did not sign must never
/// read as a clean publish (S-050). The manifest is already in the registry by
/// then — the exit code is how that partial outcome reaches the operator.
async fn sign_platform(sign: Option<&ResolvedSign>, reference: &str, platform: &str) -> Result<()> {
    let Some(resolved) = sign else { return Ok(()) };
    Ok(invoke_sign_reference(resolved, reference, Some(platform)).await?)
}

/// Attest this platform's SBOM, or do nothing without `sbom:`.
async fn attach_platform_sbom(
    attest: &Attestation<'_>,
    metadata: &Option<Metadata>,
    annotations: &BTreeMap<String, String>,
    reference: &str,
    version: &str,
    platform: &str,
) -> Result<()> {
    let request = attach_request(attest, metadata, annotations, reference, version, platform);
    if let Some(source) = attach_sbom(&request).await? {
        log::info!("attested the {source:?} SBOM of {reference} ({platform})");
    }
    Ok(())
}

/// The attach request of one pushed platform: the task's upstream SBOM, the
/// command's document directory, the downloaded asset and the dependencies.
fn attach_request<'a>(
    attest: &Attestation<'a>,
    metadata: &Option<Metadata>,
    annotations: &BTreeMap<String, String>,
    reference: &'a str,
    version: &'a str,
    platform: &'a str,
) -> AttachRequest<'a> {
    let mut request = AttachRequest::new(attest.sbom, attest.sign, reference, version, platform);
    request.build_timestamp = build_timestamp_of(annotations);
    request.dependencies = metadata.as_ref().map(dependencies_of).unwrap_or_default();
    request.assets = asset_used(attest);
    request.sbom = attest.upstream.cloned();
    request.sbom_dir = attest.sbom_dir.map(Path::to_path_buf);
    request
}

fn asset_used(attest: &Attestation<'_>) -> Vec<MinimalAsset> {
    match (attest.asset_url, attest.asset_sha256) {
        (Some(url), Some(sha256)) => vec![MinimalAsset {
            url: url.to_string(),
            sha256: sha256.to_string(),
        }],
        _ => Vec::new(),
    }
}

/// [`attach_request`] with no metadata and no annotations, for the orchestrator's tests.
#[cfg(test)]
pub(crate) fn attach_request_for_test<'a>(
    attest: &Attestation<'a>,
    reference: &'a str,
    version: &'a str,
    platform: &'a str,
) -> AttachRequest<'a> {
    attach_request(attest, &None, &BTreeMap::new(), reference, version, platform)
}

#[cfg(test)]
#[path = "push/tests.rs"]
mod tests;
