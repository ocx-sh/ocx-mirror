// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The command build step (adr_build_legs.md BC2).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ocx_mirror_error::MirrorError;

use super::is_file;
use super::runner::{self, Relay, RunRequest};
use super::scrub::{ScrubProfile, get_var, scrub_env, set_var};
use super::{BuildOutcome, CommandBuild};
use crate::sbom::SbomFormat;
use crate::sbom::upstream::validate_document;

/// Run the spec's argv with the seven `OCX_MIRROR_BUILD_*` variables under the
/// shared scrub, relay and child runner, then check `content/` holds a regular
/// file. `task_dir` holds the extracted `source/`; `work/` and `content/` are
/// created empty here. `host_env` is the operator environment the child's is
/// derived from; its `PATH` resolves a bare argv[0]. Every failure is
/// `ExecutionFailed` (1).
pub async fn run(
    build: &CommandBuild,
    task_dir: &Path,
    sign_env_names: &BTreeSet<String>,
    host_env: &[(OsString, OsString)],
) -> Result<BuildOutcome, MirrorError> {
    let fail = |message: String| MirrorError::ExecutionFailed(vec![message]);
    let task_dir = super::resolve_task_dir(task_dir).await?;
    let (source, work, content) = (task_dir.join("source"), task_dir.join("work"), task_dir.join("content"));
    let sbom = task_dir.join("sbom.cdx.json");
    for dir in [&source, &work, &content] {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| fail(format!("creating {}: {e}", dir.display())))?;
    }

    let (first, rest) = build
        .argv
        .split_first()
        .ok_or_else(|| fail("the build command is empty".to_owned()))?;
    let program = resolve_program(first, &build.spec_dir, host_env).await;

    let mut env = scrub_env(host_env.to_vec(), sign_env_names, ScrubProfile::Strict);
    for (name, value) in [
        ("OCX_MIRROR_BUILD_SOURCE", source.into_os_string()),
        ("OCX_MIRROR_BUILD_WORK", work.into_os_string()),
        ("OCX_MIRROR_BUILD_OUTPUT", content.clone().into_os_string()),
        ("OCX_MIRROR_BUILD_VERSION", build.version.clone().into()),
        ("OCX_MIRROR_BUILD_PLATFORM", build.platform.clone().into()),
        ("OCX_MIRROR_BUILD_PACKAGE", build.package.clone().into()),
        ("OCX_MIRROR_BUILD_SBOM", sbom.clone().into_os_string()),
    ] {
        set_var(&mut env, name, value);
    }

    let relay = Relay {
        tool: "build",
        tail: Default::default(),
    };
    let program = program.to_string_lossy().into_owned();
    let result = runner::run_relayed(
        &RunRequest {
            program: &program,
            args: rest,
            current_dir: &build.spec_dir,
            env,
            timeout: Duration::from_secs(build.timeout_seconds),
        },
        Some(&relay),
    )
    .await;
    let tail = relay.tail.lock().unwrap_or_else(|e| e.into_inner()).render();
    result.map_err(|e| fail(format!("build command {first}: {e}\n{tail}")))?;

    if !has_regular_file(&content).await {
        return Err(fail(format!(
            "the build command left no file in OCX_MIRROR_BUILD_OUTPUT ({})\n{tail}",
            content.display()
        )));
    }

    let mut sbom_path = None;
    let sbom_written = build.sbom
        && tokio::fs::try_exists(&sbom)
            .await
            .map_err(|e| fail(format!("checking for OCX_MIRROR_BUILD_SBOM {}: {e}", sbom.display())))?;
    if sbom_written {
        let bytes = tokio::fs::read(&sbom)
            .await
            .map_err(|e| fail(format!("reading OCX_MIRROR_BUILD_SBOM: {e}")))?;
        let document =
            validate_document(bytes, "the build command's OCX_MIRROR_BUILD_SBOM").map_err(|e| fail(e.to_string()))?;
        if document.format != SbomFormat::CycloneDx {
            return Err(fail("OCX_MIRROR_BUILD_SBOM is not a CycloneDX document".to_owned()));
        }
        let target = task_dir.join("bundle.cdx.json");
        tokio::fs::rename(&sbom, &target)
            .await
            .map_err(|e| fail(format!("moving the SBOM to {}: {e}", target.display())))?;
        sbom_path = Some(target);
    }
    Ok(BuildOutcome { rustc: None, sbom_path })
}

/// A first element with a path separator resolves against the spec dir; a bare
/// name against `PATH` of `host_env` (kept bare when not found, so the spawn
/// error names it).
async fn resolve_program(first: &str, spec_dir: &Path, host_env: &[(OsString, OsString)]) -> PathBuf {
    if first.contains('/') || first.contains(std::path::MAIN_SEPARATOR) {
        return spec_dir.join(first);
    }
    if let Some(path) = get_var(host_env, "PATH") {
        for dir in std::env::split_paths(path) {
            let candidate = dir.join(first);
            if is_file(&candidate).await {
                return candidate;
            }
        }
    }
    PathBuf::from(first)
}

/// Whether `dir` holds a regular file at any depth.
async fn has_regular_file(dir: &Path) -> bool {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            match entry.file_type().await {
                Ok(t) if t.is_file() => return true,
                Ok(t) if t.is_dir() => pending.push(entry.path()),
                _ => {}
            }
        }
    }
    false
}

#[cfg(test)]
#[path = "command/tests.rs"]
mod tests;
