// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `prepare --bundles-dir`: copy a finished prepare into the layout test,
//! `pipeline sbom --bundles-dir` and `push --bundles-dir` read.
//!
//! Runs only after the whole prepare succeeded. Each file is staged under a
//! dot-name in the target and renamed into place last, so a failed copy leaves
//! no half-written bundle where `push` would discover it.

use std::path::{Path, PathBuf};

use crate::error::MirrorError;
use crate::pipeline::orchestrator::VersionManifest;

/// `(file in the task dir, suffix after `bundle-{V}-{slug}`, required)`.
const TASK_FILES: [(&str, &str, bool); 5] = [
    ("bundle.tar.xz", ".tar.xz", true),
    ("metadata.json", "-metadata.json", true),
    ("build.json", "-build.json", false),
    ("bundle.asset-sha256.json", ".asset-sha256.json", false),
    ("bundle.cdx.json", ".cdx.json", false),
];

fn io_error(what: &str, path: &Path, error: std::io::Error) -> MirrorError {
    MirrorError::ExecutionFailed(vec![format!("{what} '{}': {error}", path.display())])
}

/// Archive and build kinds: `DIR/bundle-{V}-{slug}{suffix}` per prepared task.
///
/// The slug is the name of the task directory, which the orchestrator derives
/// with the same `platform_slug` push and the renderer use.
pub(super) async fn export_bundles(manifest: &VersionManifest, bundles_dir: &Path) -> Result<(), MirrorError> {
    let mut copies = Vec::new();
    for bundle in &manifest.bundles {
        let task_dir = bundle
            .bundle_path
            .parent()
            .ok_or_else(|| MirrorError::ExecutionFailed(vec!["bundle path has no parent directory".to_string()]))?;
        let slug = task_dir
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| MirrorError::ExecutionFailed(vec!["bundle directory has no usable name".to_string()]))?;
        for (file, suffix, required) in TASK_FILES {
            let source = task_dir.join(file);
            if !required && !tokio::fs::try_exists(&source).await.unwrap_or(false) {
                continue;
            }
            copies.push((
                source,
                bundles_dir.join(format!("bundle-{}-{slug}{suffix}", manifest.version)),
            ));
        }
    }
    commit_files(copies, bundles_dir).await
}

/// Env kinds: the version subtree as `DIR/{V}/…`. An existing `DIR/{V}` is
/// replaced whole; nothing else in `DIR` is touched.
pub(super) async fn export_env_version(version_dir: &Path, tag: &str, bundles_dir: &Path) -> Result<(), MirrorError> {
    tokio::fs::create_dir_all(bundles_dir)
        .await
        .map_err(|e| io_error("failed to create bundles dir", bundles_dir, e))?;
    let staging = bundles_dir.join(format!(".{tag}.staging"));
    let dest = bundles_dir.join(tag);
    let (from, to) = (version_dir.to_path_buf(), staging.clone());
    let copied = tokio::task::spawn_blocking(move || copy_tree(&from, &to))
        .await
        .map_err(|e| MirrorError::ExecutionFailed(vec![format!("bundle copy task failed: {e}")]))?;
    let placed = match copied {
        Ok(()) => place_dir(&staging, &dest).await,
        Err(e) => Err(io_error("failed to copy env version", version_dir, e)),
    };
    if placed.is_err() {
        // Best effort: the original error is the one worth reporting.
        let _ = tokio::fs::remove_dir_all(&staging).await;
    }
    placed
}

async fn place_dir(staging: &Path, dest: &Path) -> Result<(), MirrorError> {
    if tokio::fs::try_exists(dest).await.unwrap_or(false) {
        tokio::fs::remove_dir_all(dest)
            .await
            .map_err(|e| io_error("failed to replace", dest, e))?;
    }
    tokio::fs::rename(staging, dest)
        .await
        .map_err(|e| io_error("failed to move into place", dest, e))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Copy every file to a staging name, then rename them all into place.
async fn commit_files(copies: Vec<(PathBuf, PathBuf)>, dir: &Path) -> Result<(), MirrorError> {
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| io_error("failed to create bundles dir", dir, e))?;

    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(copies.len());
    let mut failure = None;
    for (source, dest) in copies {
        let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("bundle");
        let staging = dir.join(format!(".{name}.tmp"));
        match tokio::fs::copy(&source, &staging).await {
            Ok(_) => staged.push((staging, dest)),
            Err(e) => {
                failure = Some(io_error("failed to copy", &source, e));
                let _ = tokio::fs::remove_file(&staging).await;
                break;
            }
        }
    }
    if failure.is_none() {
        for (staging, dest) in &staged {
            if let Err(e) = tokio::fs::rename(staging, dest).await {
                failure = Some(io_error("failed to move into place", dest, e));
                break;
            }
        }
    }
    if let Some(error) = failure {
        for (staging, _) in &staged {
            let _ = tokio::fs::remove_file(staging).await;
        }
        return Err(error);
    }
    Ok(())
}
