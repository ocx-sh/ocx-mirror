// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! At unit level: a command build through `prepare_version` with the
//! real [`HostBuilds`] executor. The source `.tar.gz` is staged in the task
//! directory (the download seam), its digest declared; the recipe is a POSIX
//! script in the spec dir. Only `ocx package create` is faked.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use super::super::*;
use super::support::*;
use crate::build::record::{BuildRecord, request_digest};
use crate::build::{BuildStep, CommandBuild};

const INSTALL: &str = "mkdir -p \"$OCX_MIRROR_BUILD_OUTPUT/bin\"\n\
    cp \"$OCX_MIRROR_BUILD_SOURCE/upstream.txt\" \"$OCX_MIRROR_BUILD_OUTPUT/bin/tool\"\n\
    chmod 755 \"$OCX_MIRROR_BUILD_OUTPUT/bin/tool\"\n";
const SBOM: &str = "printf '%s' '{\"bomFormat\":\"CycloneDX\",\"specVersion\":\"1.5\"}' > \"$OCX_MIRROR_BUILD_SBOM\"\n";

fn concurrency() -> ConcurrencyParams {
    ConcurrencyParams {
        max_downloads: 1,
        max_bundles: 1,
        compression_threads: 1,
    }
}

/// A `.tar.gz` of one file, `upstream.txt`, built with the host `tar`.
fn source_archive(at: &Path) {
    let tree = at.parent().expect("parent").join("src-tree");
    std::fs::create_dir_all(&tree).expect("tree");
    std::fs::write(tree.join("upstream.txt"), b"upstream bytes").expect("file");
    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(at)
        .arg("-C")
        .arg(&tree)
        .arg("upstream.txt")
        .status()
        .expect("tar runs");
    assert!(status.success());
    std::fs::remove_dir_all(&tree).expect("drop tree");
}

fn recipe(spec_dir: &Path, body: &str) {
    let path = spec_dir.join("recipe.sh");
    std::fs::write(&path, format!("#!/bin/sh\nset -e\n{body}")).expect("recipe");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// The task and its work dir, asset staged, recipe written.
async fn staged(body: &str) -> (tempfile::TempDir, tempfile::TempDir, MirrorTask, PathBuf) {
    let spec = spec_dir_declaring("");
    recipe(spec.path(), body);
    let work = tempfile::tempdir().expect("work dir");
    let mut task = offline_task(spec.path(), BinScanMode::Off, false);
    task.asset_name = "asset.tar.gz".into();
    task.asset_type = ocx_mirror_spec::AssetType::Archive {
        strip_components: None,
        include: Vec::new(),
        exclude: Vec::new(),
    };
    let dir = task_dir(work.path(), &task.normalized_version, &task.platform);
    std::fs::create_dir_all(&dir).expect("task dir");
    source_archive(&dir.join("asset.tar.gz"));
    let sha = compute_sha256(&dir.join("asset.tar.gz")).await.expect("hash");
    task.asset_digest = Some(format!("sha256:{sha}"));
    task.build = Some(BuildStep::Command(CommandBuild {
        argv: vec!["./recipe.sh".into()],
        spec_dir: spec.path().to_path_buf(),
        version: "1.0.0".into(),
        platform: "linux/amd64".into(),
        package: "registry.test/mirror/tool".into(),
        digest: task.asset_digest.clone(),
        toolchain: None,
        timeout_seconds: 60,
        sbom: true,
    }));
    (spec, work, task, dir)
}

async fn run(task: &MirrorTask, work: &Path, dir: &Path) -> Result<VersionManifest, MirrorError> {
    ocx_mirror_test_support::install_crypto_provider();
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let script = fake_ocx_create(dir).display().to_string();
    let _pin = ocx_mirror_test_support::EnvRestore::set(&[("OCX_BINARY_PIN", Some(script.as_str()))]);
    prepare_version(
        std::slice::from_ref(task),
        work,
        &reqwest::Client::new(),
        &concurrency(),
        std::sync::Arc::new(HostBuilds::default()),
    )
    .await
}

fn assert_scratch_gone(dir: &Path) {
    for scratch in ["source", "work", "content", "target"] {
        assert!(!dir.join(scratch).exists(), "{scratch}/ must be gone");
    }
}

#[tokio::test]
async fn bc2_a_command_build_writes_bundle_and_build_json_with_sbom() {
    let (_spec, work, task, dir) = staged(&format!("{INSTALL}{SBOM}")).await;

    let manifest = run(&task, work.path(), &dir).await.expect("prepare succeeds");

    assert!(dir.join("bundle.tar.xz").exists() && dir.join("metadata.json").exists());
    let record: BuildRecord =
        serde_json::from_slice(&std::fs::read(dir.join("build.json")).expect("build.json")).expect("build.json parses");
    assert_eq!(record.kind, ocx_mirror_spec::BuildKind::Command);
    assert_eq!(record.sha256, manifest.bundles[0].sha256);
    assert_eq!(
        record.sha256,
        compute_sha256(&dir.join("bundle.tar.xz")).await.expect("hash")
    );
    assert_eq!(
        record.request_sha256,
        request_digest(task.build.as_ref().expect("step")).expect("digest")
    );
    assert!(dir.join("bundle.cdx.json").exists(), "the recipe's SBOM is kept");
    assert_eq!(
        record.sbom_sha256,
        Some(compute_sha256(&dir.join("bundle.cdx.json")).await.expect("hash"))
    );
    let built = std::fs::read(dir.join("bundle.tar.xz.tree/bin/tool")).expect("create received the tree");
    assert_eq!(built, b"upstream bytes", "the recipe read the extracted source");
    assert_scratch_gone(&dir);
}

#[tokio::test]
async fn bc2_a_recipe_without_an_sbom_records_none() {
    let (_spec, work, task, dir) = staged(INSTALL).await;

    run(&task, work.path(), &dir).await.expect("prepare succeeds");

    let record: BuildRecord =
        serde_json::from_slice(&std::fs::read(dir.join("build.json")).expect("build.json")).expect("build.json parses");
    assert_eq!(record.sbom_sha256, None);
    assert!(!dir.join("bundle.cdx.json").exists());
    assert_scratch_gone(&dir);
}

#[tokio::test]
async fn bc2_a_recipe_exiting_1_fails_with_exit_1_and_leaves_no_bundle() {
    let (_spec, work, task, dir) = staged("exit 1\n").await;

    let error = run(&task, work.path(), &dir).await.expect_err("the recipe fails");

    assert!(matches!(error, MirrorError::ExecutionFailed(_)), "{error}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::Failure);
    assert!(!dir.join("bundle.tar.xz").exists());
    assert!(!dir.join("build.json").exists());
    assert_scratch_gone(&dir);
}
