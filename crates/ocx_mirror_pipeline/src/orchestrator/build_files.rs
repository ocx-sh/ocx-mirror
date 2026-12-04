// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! What a build window adds beside the bundle: the authoring metadata a cargo
//! build may synthesize (adr_cargo_source_kind.md C5 step 7) and `build.json`
//! (adr_build_legs.md L8).

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::BuildKind;
use ocx_package::metadata::authoring::AuthoringMetadata;
use ocx_package::metadata::binary::{Binaries, BinaryName};

use super::{MirrorTask, compute_sha256};
use crate::build::record::{BuildRecord, request_digest};
use crate::build::{BuildOutcome, BuildStep, CargoBuild};

/// The authoring metadata of a cargo build. Without `metadata:` it is one
/// interface-visible `PATH` entry `${installPath}/bin` and `binaries` = the
/// plan's bins; with it, the operator's file, its absent `binaries` filled from
/// the plan's bins.
///
/// # Errors
///
/// A bin name `ocx` refuses as a binary claim.
pub(super) fn cargo_authoring(configured: Option<AuthoringMetadata>, build: &CargoBuild) -> Result<AuthoringMetadata> {
    let claim = || -> Result<Binaries> {
        build
            .bins
            .iter()
            .map(|bin| BinaryName::try_from(bin.as_str()))
            .collect::<Result<BTreeSet<_>, _>>()
            .and_then(Binaries::try_from)
            .context("the plan's bins are not valid binary names")
    };
    let authoring = match configured {
        Some(authoring) => authoring,
        None => {
            serde_json::from_str(SYNTHESIZED).context("cannot synthesize the authoring metadata of a cargo build")?
        }
    };
    if authoring.binaries().is_some() {
        return Ok(authoring);
    }
    Ok(authoring.with_binaries(claim()?))
}

/// The authoring metadata of a cargo build without `metadata:`, before `binaries`.
const SYNTHESIZED: &str = r#"{
    "type": "bundle",
    "version": 1,
    "env": [{"key": "PATH", "type": "path", "required": true, "value": "${installPath}/bin", "visibility": "public"}]
}"#;

/// Write `<task_dir>/build.json` once the bundle's digest is known.
///
/// # Errors
///
/// `ExecutionFailed` when the request cannot be digested or a file cannot be
/// read or written.
pub(super) async fn write_record(
    task_dir: &Path,
    task: &MirrorTask,
    step: &BuildStep,
    bundle_sha256: &str,
    outcome: &BuildOutcome,
) -> Result<(), MirrorError> {
    let sbom_sha256 = match &outcome.sbom_path {
        Some(path) => Some(compute_sha256(path).await?),
        None => None,
    };
    let record = BuildRecord {
        version: task.normalized_version.clone(),
        platform: task.platform.to_string(),
        kind: match step {
            BuildStep::Cargo(_) => BuildKind::Cargo,
            BuildStep::Command(_) => BuildKind::Command,
        },
        sha256: bundle_sha256.to_owned(),
        request_sha256: request_digest(step)?,
        rustc: outcome.rustc.clone(),
        sbom_sha256,
    };
    let path = task_dir.join("build.json");
    let bytes = serde_json::to_vec(&record)
        .map_err(|e| MirrorError::ExecutionFailed(vec![format!("cannot serialise {}: {e}", path.display())]))?;
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|e| MirrorError::ExecutionFailed(vec![format!("cannot write {}: {e}", path.display())]))
}
