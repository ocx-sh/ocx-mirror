// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Build records at push (adr_build_legs.md § Shared build-leg contract, C6
//! "Build records" and "SBOMs"; L8): each planned `(V, P)` of a build kind
//! must carry a `bundle-{V}-{slug}-build.json` that agrees with the plan, the
//! spec and the bundle bytes. The check guards against corruption, staleness
//! and omission; it is not a tamper barrier, as all three travel in one store.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ocx_package::publisher::Publisher;
use tokio::io::AsyncReadExt;

use super::super::plan::build_step::build_step as derive;
use super::super::plan::{PlanReport, PlanVersionKind};
use super::platform_to_slug;
use crate::error::MirrorError;
use crate::pipeline::build::BuildStep;
use crate::pipeline::build::record::{BuildRecord, is_valid_rustc_line, request_digest};
use crate::pipeline::sbom::upstream::MAX_SBOM_BYTES;
use crate::pipeline::target_registry;
use crate::run_summary::{REASON_BUILD_RECORD_MISMATCH, REASON_BUILD_RECORD_MISSING};
use crate::spec::{BuildKind, MirrorSpec, SbomConfig};

/// Upper bound on a `build.json` read; the record is a few hundred bytes.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// Why a `(V, P)` failed the record check.
#[derive(Debug)]
pub(super) enum RecordFault {
    /// No record, or one that does not parse.
    Missing(String),
    /// A record that disagrees with the plan, the spec or the files.
    Mismatch(String),
}

impl RecordFault {
    /// The `platforms_failed[].reason` string.
    pub(super) fn reason(&self) -> &'static str {
        match self {
            Self::Missing(_) => REASON_BUILD_RECORD_MISSING,
            Self::Mismatch(_) => REASON_BUILD_RECORD_MISMATCH,
        }
    }

    pub(super) fn detail(&self) -> &str {
        match self {
            Self::Missing(detail) | Self::Mismatch(detail) => detail,
        }
    }
}

fn mismatch<T>(detail: impl Into<String>) -> Result<T, RecordFault> {
    Err(RecordFault::Mismatch(detail.into()))
}

/// Everything the check reads besides the pair itself.
pub(super) struct RecordCheck<'a> {
    pub spec: &'a MirrorSpec,
    pub plan: &'a PlanReport,
    pub bundles_dir: &'a Path,
}

fn record_path(bundles_dir: &Path, version: &str, slug: &str) -> PathBuf {
    bundles_dir.join(format!("bundle-{version}-{slug}-build.json"))
}

fn leg_sbom_path(bundles_dir: &Path, version: &str, slug: &str) -> PathBuf {
    bundles_dir.join(format!("bundle-{version}-{slug}.cdx.json"))
}

/// The file at `path`, or `None` when it is longer than `cap` bytes; at most
/// `cap + 1` bytes are read.
async fn read_file_capped(path: &Path, cap: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await?
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .await?;
    Ok((bytes.len() as u64 <= cap).then_some(bytes))
}

async fn file_sha256(path: &Path) -> std::io::Result<String> {
    Ok(ocx_oci::Algorithm::Sha256.hash_file(path).await?.hex().to_string())
}

/// The build request `prepare` made for `(version, platform)`, rebuilt from the
/// plan and the spec by the derivation `prepare` itself calls.
/// The build host and timeouts are not part of the digest, so they are not read.
pub(super) fn build_step(
    spec: &MirrorSpec,
    plan: &PlanReport,
    version: &str,
    platform: &str,
) -> Result<BuildStep, String> {
    let entry = plan
        .versions
        .iter()
        .find(|e| e.version == version && !matches!(e.kind, PlanVersionKind::MetadataDrift))
        .ok_or_else(|| format!("the plan has no build entry for {version}"))?;
    derive(spec, entry, platform, Path::new(""))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "the spec is not a build spec".to_string())
}

/// What a verified `(version, platform)` hands the push.
pub(super) struct VerifiedLeg {
    /// The leg-generated SBOM bytes (already checked against `sbom_sha256`)
    /// when the SBOM is to come from the leg's `.cdx.json`.
    pub sbom: Option<Vec<u8>>,
    /// This leg's provenance claims (`sh.ocx.mirror.*`), merged across the
    /// version's legs by `provenance_overlay`.
    pub provenance: BTreeMap<String, String>,
}

/// This binary's revision: its version, plus the short commit when baked in.
fn mirror_rev() -> String {
    match crate::build_info::short_sha() {
        Some(sha) => format!("{}+{sha}", crate::build_info::version()),
        None => crate::build_info::version().to_string(),
    }
}

/// One leg's `sh.ocx.mirror.*` claims.
pub(super) fn leg_provenance(step: &BuildStep, rustc: Option<&str>) -> BTreeMap<String, String> {
    let mut claims = BTreeMap::from([("sh.ocx.mirror.rev".to_string(), mirror_rev())]);
    match step {
        BuildStep::Command(_) => {
            claims.insert("sh.ocx.mirror.build.kind".into(), "command".into());
        }
        BuildStep::Cargo(cargo) => {
            let features: Vec<&str> = cargo.features.iter().map(|f| f.as_str()).collect();
            let mut features = features;
            features.sort_unstable();
            for (key, value) in [
                ("build.kind", "cargo".to_string()),
                ("cargo.crate", cargo.crate_name.as_str().to_string()),
                ("cargo.version", cargo.version.clone()),
                ("cargo.cksum", cargo.digest.clone()),
                ("cargo.features", features.join(",")),
                ("cargo.no-default-features", cargo.no_default_features.to_string()),
                ("cargo.channel", cargo.channel.as_str().to_string()),
                ("cargo.rustc", rustc.unwrap_or_default().to_string()),
            ] {
                claims.insert(format!("sh.ocx.mirror.{key}"), value);
            }
        }
    }
    claims
}

/// Verify the record of one planned `(version, platform)`.
pub(super) async fn verify_build_record(
    check: &RecordCheck<'_>,
    version: &str,
    platform: &str,
    bundle_path: &Path,
) -> Result<VerifiedLeg, RecordFault> {
    let spec = check.spec;
    let Some(kind) = spec.build_kind() else {
        return mismatch("the spec is not a build spec");
    };
    let slug = platform_to_slug(platform);

    let path = record_path(check.bundles_dir, version, &slug);
    let missing = |detail: String| RecordFault::Missing(detail);
    let bytes = match read_file_capped(&path, MAX_RECORD_BYTES).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err(missing(format!(
                "{} is larger than {MAX_RECORD_BYTES} bytes",
                path.display()
            )));
        }
        Err(e) => return Err(missing(format!("{}: {e}", path.display()))),
    };
    let record: BuildRecord =
        serde_json::from_slice(&bytes).map_err(|e| missing(format!("{} does not parse: {e}", path.display())))?;

    if record.version != version {
        return mismatch(format!("record version '{}' is not '{version}'", record.version));
    }
    if record.platform != platform {
        return mismatch(format!("record platform '{}' is not '{platform}'", record.platform));
    }
    if record.kind != kind {
        return mismatch(format!("record kind {:?} is not {kind:?}", record.kind));
    }

    let step = build_step(spec, check.plan, version, platform).map_err(RecordFault::Mismatch)?;
    let expected = request_digest(&step).map_err(|e| RecordFault::Mismatch(e.to_string()))?;
    if record.request_sha256 != expected {
        return mismatch("request_sha256 does not match the build request the plan and spec describe");
    }

    let actual = file_sha256(bundle_path)
        .await
        .map_err(|e| RecordFault::Mismatch(format!("cannot hash {}: {e}", bundle_path.display())))?;
    if record.sha256 != actual {
        return mismatch(format!("record sha256 does not match the bundle (got {actual})"));
    }

    match (kind, record.rustc.as_deref()) {
        (BuildKind::Cargo, Some(line)) if is_valid_rustc_line(line) => {}
        (BuildKind::Cargo, _) => return mismatch("a cargo record needs a valid rustc line"),
        (BuildKind::Command, Some(_)) => return mismatch("a command record must not carry rustc"),
        (BuildKind::Command, None) => {}
    }

    Ok(VerifiedLeg {
        sbom: leg_sbom(check, &record, kind, version, &slug).await?,
        provenance: leg_provenance(&step, record.rustc.as_deref()),
    })
}

/// The SBOM source of a build spec without `sbom.command`: the leg's
/// `.cdx.json`, which must agree with the record's `sbom_sha256`.
async fn leg_sbom(
    check: &RecordCheck<'_>,
    record: &BuildRecord,
    kind: BuildKind,
    version: &str,
    slug: &str,
) -> Result<Option<Vec<u8>>, RecordFault> {
    let Some(SbomConfig { command: None, .. }) = check.spec.sbom else {
        return Ok(None);
    };
    let path = leg_sbom_path(check.bundles_dir, version, slug);
    let document = match read_file_capped(&path, MAX_SBOM_BYTES as u64).await {
        Ok(Some(bytes)) => Some(bytes),
        Ok(None) => return mismatch(format!("{} exceeds {MAX_SBOM_BYTES} bytes", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return mismatch(format!("{}: {e}", path.display())),
    };
    match (document, record.sbom_sha256.as_deref()) {
        (Some(bytes), Some(recorded)) if ocx_oci::Algorithm::Sha256.hash(&bytes).hex() == recorded => Ok(Some(bytes)),
        (Some(_), Some(_)) => mismatch("the leg SBOM does not match the record's sbom_sha256"),
        (Some(_), None) => mismatch("the leg wrote an SBOM the record does not name"),
        (None, Some(_)) => mismatch("the record names an SBOM the leg did not leave"),
        (None, None) if kind == BuildKind::Cargo => mismatch("a cargo build with sbom: left no SBOM"),
        (None, None) => {
            log::warn!(
                "{version}/{slug}: the build command wrote no SBOM; publishing the minimal document from the plan asset"
            );
            Ok(None)
        }
    }
}

/// Whether the plan classes `version` as `backfill-partial`.
fn plan_entry_is_backfill(plan: Option<&PlanReport>, version: &str) -> bool {
    plan.is_some_and(|plan| {
        plan.versions
            .iter()
            .any(|e| e.version == version && matches!(e.kind, PlanVersionKind::BackfillPartial))
    })
}

/// The annotations every push of `version` carries: the run's map, and for a
/// build kind the provenance claims of the legs about to be pushed. A
/// `backfill-partial` version also answers for the platforms an earlier run
/// left in the index, so the published index annotations are read and each
/// claim must agree with them too.
pub(super) async fn run_annotations(
    publisher: &Publisher,
    spec: &MirrorSpec,
    plan: Option<&PlanReport>,
    version: &str,
    base: &BTreeMap<String, String>,
    leg_provenance: &[BTreeMap<String, String>],
) -> Result<BTreeMap<String, String>, MirrorError> {
    if leg_provenance.is_empty() {
        return Ok(base.clone());
    }
    let retained = if plan_entry_is_backfill(plan, version) {
        let identifier = ocx_oci::OciIdentifier::from_parts(&spec.target.repository, &spec.target.registry)
            .clone_with_tag(version.to_string());
        Some(target_registry::fetch_index_annotations(publisher, &identifier).await?)
    } else {
        None
    };
    let mut merged = base.clone();
    merged.extend(crate::annotations::provenance_overlay(
        leg_provenance,
        retained.as_ref(),
    ));
    Ok(merged)
}
