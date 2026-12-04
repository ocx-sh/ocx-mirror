// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `MirrorTask.build` from a plan entry (adr_build_legs.md C4/S4, adr_cargo_source_kind.md C5).
//!
//! One pure function serves both construction paths: `--plan` reads the entry
//! from `plan.json`, the plan-less path derives it with the plan's own entry
//! function, and both come through here, so the same version builds the same
//! [`BuildStep`]. The derivation itself is the plan's, shared with `push`.

use crate::command::package::pipeline::plan::build_step::build_step;
use crate::command::package::pipeline::plan::{PlanAssetEntry, PlanVersionBuild, PlanVersionEntry};
use crate::error::MirrorError;
use crate::pipeline::build::BuildStep;
use crate::spec::MirrorSpec;
use ocx_mirror_source::resolver::asset_resolution::ResolvedPlatformAsset;

/// The build of one platform asset of `entry`; `None` when the spec does not build.
///
/// # Errors
///
/// `PlanError` when the entry of a build spec lacks `build`, or as
/// [`build_step`] refuses.
pub(super) fn step_for(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    entry: &PlanVersionEntry,
    asset: &PlanAssetEntry,
) -> Result<Option<BuildStep>, MirrorError> {
    if spec.build_kind().is_some() && entry.build.is_none() {
        return Err(MirrorError::PlanError(format!(
            "plan entry '{}' of a build spec has no `build`",
            entry.version
        )));
    }
    build_step(spec, entry, &asset.platform, spec_dir)
}

/// The build of an asset the plan-less path just resolved: the entry `plan` would
/// have written is rebuilt around it, so the request digest is the plan's.
pub(super) fn step_for_crawled(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    tag: &str,
    source_version: &str,
    resolved: &ResolvedPlatformAsset,
) -> Result<Option<BuildStep>, MirrorError> {
    let platform = resolved.platform.to_string();
    let entry = PlanVersionEntry {
        version: tag.to_owned(),
        source_version: source_version.to_owned(),
        assets: vec![PlanAssetEntry {
            platform: platform.clone(),
            asset_name: resolved.asset_name.clone(),
            url: resolved.url.clone(),
            digest: resolved.digest.clone(),
            sbom: None,
        }],
        // The plan's default; `plan/legs.rs` writes the same one.
        build: Some(PlanVersionBuild {
            timeout_seconds: spec.build.as_ref().map_or(3600, |b| b.timeout_seconds),
            requires: Vec::new(),
        }),
        ..Default::default()
    };
    build_step(spec, &entry, &platform, spec_dir)
}
