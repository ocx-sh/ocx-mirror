// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The build window's executor seam: what turns a [`BuildStep`] into
//! `<task>/content/` (adr_build_legs.md BC2, adr_cargo_source_kind.md C5).
//!
//! [`HostBuilds`] is the real one; tests inject a fake so no cargo runs.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;

use futures::future::BoxFuture;
use ocx_mirror_error::MirrorError;
use ocx_mirror_source::cargo::{self, TrustedHosts};

use crate::build::{BuildOutcome, BuildStep, CargoBuild};

/// Runs one task's build step inside the task directory.
pub trait BuildExecutor: Send + Sync {
    /// On success `<task_dir>/content/` holds the tree for `ocx package create`.
    fn execute<'a>(
        &'a self,
        build: &'a BuildStep,
        task_dir: &'a Path,
    ) -> BoxFuture<'a, Result<BuildOutcome, MirrorError>>;
}

/// Builds on this host with the operator's environment.
#[derive(Debug, Clone, Default)]
pub struct HostBuilds {
    /// The spec's `sign:` `env://` names, removed from every build child's environment.
    pub sign_env_names: BTreeSet<String>,
    /// Hosts besides the index that are operator-authored (the `url_rewrite` target).
    pub extra_trusted_hosts: Vec<String>,
}

impl BuildExecutor for HostBuilds {
    fn execute<'a>(
        &'a self,
        build: &'a BuildStep,
        task_dir: &'a Path,
    ) -> BoxFuture<'a, Result<BuildOutcome, MirrorError>> {
        Box::pin(async move {
            let task_dir = crate::build::resolve_task_dir(task_dir).await?;
            let task_dir = task_dir.as_path();
            match build {
                BuildStep::Cargo(cargo_build) => self.cargo(cargo_build, task_dir).await,
                BuildStep::Command(command_build) => {
                    // `prepare_task` already downloaded, verified and extracted
                    // the asset into `<task>/source/`.
                    let host_env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
                    crate::build::command::run(command_build, task_dir, &self.sign_env_names, &host_env).await
                }
            }
        })
    }
}

impl HostBuilds {
    /// Fetch the `.crate`, verify its digest, unpack it, build it.
    async fn cargo(&self, build: &CargoBuild, task_dir: &Path) -> Result<BuildOutcome, MirrorError> {
        let hosts: Vec<String> = build
            .index
            .host_str()
            .map(str::to_owned)
            .into_iter()
            .chain(self.extra_trusted_hosts.iter().cloned())
            .collect();
        let client = cargo::floored_client(&hosts).map_err(|e| ocx_mirror_error::cargo::classify_error(&e))?;
        let expected = build.digest.strip_prefix("sha256:").unwrap_or(&build.digest);
        let verified = cargo::fetch_crate_verified(&client, &build.crate_url, &TrustedHosts::new(hosts), expected)
            .await
            .map_err(|e| fetch_error(&e))?;

        unpack(verified, build, task_dir).await?;

        let host_env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        crate::build::cargo::run(build, task_dir, &self.sign_env_names, &host_env).await
    }
}

/// A digest mismatch is `ExecutionFailed`, as the verify path files it
/// (adr_cargo_source_kind.md C7); every other fetch failure follows
/// `classify_error`.
fn fetch_error(error: &cargo::CargoSourceError) -> MirrorError {
    match error {
        cargo::CargoSourceError::ChecksumMismatch(message) => MirrorError::ExecutionFailed(vec![message.clone()]),
        other => ocx_mirror_error::cargo::classify_error(other),
    }
}

/// Unpack the verified `.crate` bytes where the build runs, off the executor.
async fn unpack(crate_file: cargo::VerifiedCrate, build: &CargoBuild, task_dir: &Path) -> Result<(), MirrorError> {
    let version = semver::Version::parse(&build.version)
        .map_err(|e| MirrorError::CargoError(format!("crate version '{}': {e}", build.version)))?;
    let (name, dest) = (
        build.crate_name.clone(),
        crate::build::cargo::crate_source_dir(task_dir, build),
    );
    let report = tokio::task::spawn_blocking(move || {
        cargo::unpack_crate(&crate_file, &name, &version, &dest)
            .map_err(|e| ocx_mirror_error::cargo::classify_error(&e))
    })
    .await
    .map_err(|e| MirrorError::ExecutionFailed(vec![format!("crate unpack task failed: {e}")]))??;
    for skipped in &report.skipped {
        log::warn!(
            "{} {}: left '{skipped}' out of the build tree (the spec's `cargo:` block owns the toolchain)",
            build.crate_name,
            build.version
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "build_exec/tests.rs"]
mod tests;
