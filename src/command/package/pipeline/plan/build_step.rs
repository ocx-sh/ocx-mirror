// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The one plan entry to [`BuildStep`] derivation (adr_build_legs.md L8).
//!
//! `prepare` records `request_sha256 = request_digest(step)` and `push`
//! recomputes it from the plan; both call [`build_step`], so the two digests
//! cannot drift apart and turn every push into `build_record_mismatch`.

use std::path::Path;

use ocx_mirror_source::cargo::{BinName, CargoFeature, CrateName, RustChannel};
use url::Url;

use super::PlanVersionEntry;
use crate::error::MirrorError;
use crate::pipeline::build::{BuildStep, CargoBuild, CommandBuild};
use crate::spec::{BuildKind, MirrorSpec, rust_target_triple};

fn bad(what: &str, error: impl std::fmt::Display) -> MirrorError {
    MirrorError::PlanError(format!("plan entry `{what}`: {error}"))
}

/// The build of `entry` on `platform`; `None` when the spec does not build.
///
/// `spec_dir` runs a command's relative argv[0]; it is not part of the request
/// digest.
///
/// # Errors
///
/// `PlanError` when the entry has no `build` block, a field no longer satisfies its grammar, the entry has no
/// asset for `platform` (or no digest for a cargo build), the spec has no build
/// command for `platform`, or `platform` has no rust target triple.
pub(crate) fn build_step(
    spec: &MirrorSpec,
    entry: &PlanVersionEntry,
    platform: &str,
    spec_dir: &Path,
) -> Result<Option<BuildStep>, MirrorError> {
    let Some(kind) = spec.build_kind() else {
        return Ok(None);
    };
    let version = &entry.version;
    let asset = entry.assets.iter().find(|a| a.platform == platform);
    let toolchain = spec.effective_build_toolchain(platform).cloned();
    let timeout_seconds = entry
        .build
        .as_ref()
        .map(|b| b.timeout_seconds)
        .ok_or_else(|| MirrorError::PlanError(format!("plan entry '{version}' has no `build` block")))?;
    let sbom = spec.sbom.as_ref().is_some_and(|s| s.command.is_none());

    match kind {
        BuildKind::Cargo => {
            let cargo = entry
                .cargo
                .as_ref()
                .ok_or_else(|| MirrorError::PlanError(format!("plan entry '{version}' has no `cargo` block")))?;
            let asset = asset
                .ok_or_else(|| MirrorError::PlanError(format!("plan entry '{version}' has no asset for {platform}")))?;
            let digest = asset.digest.clone().ok_or_else(|| {
                MirrorError::PlanError(format!(
                    "plan asset '{}' carries no digest, and a cargo build verifies its .crate",
                    asset.asset_name
                ))
            })?;
            let triple = rust_target_triple(platform)
                .ok_or_else(|| MirrorError::PlanError(format!("platform '{platform}' has no rust target triple")))?;
            Ok(Some(BuildStep::Cargo(CargoBuild {
                crate_name: CrateName::try_from(cargo.crate_name.as_str()).map_err(|e| bad("cargo.crate", e))?,
                version: cargo.version.clone(),
                index: Url::parse(&cargo.index).map_err(|e| bad("cargo.index", e))?,
                crate_url: asset.url.clone(),
                digest,
                channel: RustChannel::try_from(cargo.channel.as_str()).map_err(|e| bad("cargo.channel", e))?,
                features: cargo
                    .features
                    .iter()
                    .map(|f| CargoFeature::try_from(f.as_str()).map_err(|e| bad("cargo.features", e)))
                    .collect::<Result<_, _>>()?,
                no_default_features: cargo.no_default_features,
                bins: cargo
                    .bins
                    .iter()
                    .map(|b| BinName::try_from(b.as_str()).map_err(|e| bad("cargo.bins", e)))
                    .collect::<Result<_, _>>()?,
                triple: triple.to_owned(),
                timeout_seconds,
                sbom,
                toolchain,
            })))
        }
        BuildKind::Command => {
            let argv = spec
                .effective_build_command(platform)
                .ok_or_else(|| MirrorError::PlanError(format!("the spec has no build command for {platform}")))?;
            Ok(Some(BuildStep::Command(CommandBuild {
                argv: argv.to_vec(),
                spec_dir: spec_dir.to_path_buf(),
                version: entry.source_version.clone(),
                platform: platform.to_owned(),
                package: spec.target.repository.clone(),
                digest: asset.and_then(|a| a.digest.clone()),
                toolchain,
                timeout_seconds,
                sbom,
            })))
        }
    }
}
