// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Build steps: how a task produces its asset when the spec builds it
//! instead of downloading it (adr_build_legs.md BC2, adr_cargo_source_kind.md C5).
//!
//! [`BuildStep`] is the seam `MirrorTask` carries. Every field a build step
//! consumes lives on [`CargoBuild`] / [`CommandBuild`], so later work adds only
//! private fields. The shared pieces are [`scrub`] (child environment),
//! [`relay`] (child output) and [`record`] (`build.json` and the request digest).

pub(crate) mod cargo;
pub(crate) mod command;
pub mod record;
pub(crate) mod relay;
pub(crate) mod runner;
pub(crate) mod scrub;

use std::path::PathBuf;

use ocx_mirror_source::cargo::{BinName, CargoFeature, CrateName, RustChannel};
use ocx_mirror_spec::ToolchainConfig;
use url::Url;

/// Whether `path` is a regular file; a stat error counts as no.
pub(crate) async fn is_file(path: &std::path::Path) -> bool {
    tokio::fs::metadata(path).await.is_ok_and(|m| m.is_file())
}

/// The one spelling of a task dir every build step uses: unpack, the ancestor
/// check, the child processes and the output lookup. It is created if missing,
/// then resolved the way the operating system resolves it, so a `symlink/..`
/// work dir names the same tree for all of them as for the orchestrator that
/// reads `content/` afterwards. A lexical fold would name another tree.
/// Off Unix it is made absolute only: a canonical path there carries a `\\?\`
/// prefix that `cmd.exe` scripts do not accept.
pub(crate) async fn resolve_task_dir(task_dir: &std::path::Path) -> Result<PathBuf, ocx_mirror_error::MirrorError> {
    let fail = |e: std::io::Error| {
        ocx_mirror_error::MirrorError::ExecutionFailed(vec![format!("resolving {}: {e}", task_dir.display())])
    };
    tokio::fs::create_dir_all(task_dir).await.map_err(fail)?;
    #[cfg(unix)]
    return tokio::fs::canonicalize(task_dir).await.map_err(fail);
    #[cfg(not(unix))]
    return std::path::absolute(task_dir).map_err(fail);
}

/// How a task's asset is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildStep {
    Cargo(CargoBuild),
    Command(CommandBuild),
}

/// A `cargo build` step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoBuild {
    pub crate_name: CrateName,
    /// The crate version, equal to the task's `source_version`.
    pub version: String,
    /// The resolved sparse index base.
    pub index: Url,
    /// The `.crate` download URL.
    pub crate_url: Url,
    /// The `.crate` digest, `sha256:<64 hex>`.
    pub digest: String,
    pub channel: RustChannel,
    /// Sorted, deduped.
    pub features: Vec<CargoFeature>,
    pub no_default_features: bool,
    /// The expected bin set, sorted.
    pub bins: Vec<BinName>,
    /// The rust target triple of the platform.
    pub triple: String,
    pub timeout_seconds: u64,
    /// The spec has `sbom:` and no `sbom.command`: the step runs `cargo cyclonedx`.
    pub sbom: bool,
    /// The effective `build.toolchain`; part of the request digest.
    pub toolchain: Option<ToolchainConfig>,
}

/// A spec-declared build command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandBuild {
    /// The effective argv; element 0 with a path separator resolves against `spec_dir`.
    pub argv: Vec<String>,
    pub spec_dir: PathBuf,
    /// The upstream version (`source_version`).
    pub version: String,
    /// The full platform key, e.g. `linux/amd64+libc.musl`.
    pub platform: String,
    /// The target repository (`OCX_MIRROR_BUILD_PACKAGE`).
    pub package: String,
    /// The source asset digest, `sha256:<hex>`; absent when the source declares none.
    pub digest: Option<String>,
    pub toolchain: Option<ToolchainConfig>,
    pub timeout_seconds: u64,
    /// The spec has `sbom:` and no `sbom.command`: the command may write `OCX_MIRROR_BUILD_SBOM`.
    pub sbom: bool,
}

/// What a finished build step hands back to `prepare_task`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildOutcome {
    /// The `rustc -V` line (cargo only).
    pub rustc: Option<String>,
    /// A leg-generated SBOM the step moved to `<task>/bundle.cdx.json`.
    pub sbom_path: Option<PathBuf>,
}

#[cfg(test)]
mod tests;
