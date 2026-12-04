// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The build window: a task with `build` never resumes, drops its
//! previous outputs first, and removes its scratch directories afterwards.
//! A fake executor stands in for fetch + cargo.

use std::sync::atomic::{AtomicUsize, Ordering};

use futures::future::BoxFuture;
use ocx_mirror_source::cargo::{CrateName, RustChannel};

use super::super::*;
use super::support::*;
use crate::build::{BuildOutcome, BuildStep, CargoBuild};

/// Writes `content/bin/tool` plus the three other scratch dirs, as a real cargo build does.
struct FakeBuilds {
    calls: AtomicUsize,
    fail: bool,
}

impl FakeBuilds {
    fn new(fail: bool) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            fail,
        }
    }
}

impl BuildExecutor for FakeBuilds {
    fn execute<'a>(
        &'a self,
        _build: &'a BuildStep,
        task_dir: &'a Path,
    ) -> BoxFuture<'a, Result<BuildOutcome, MirrorError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            for dir in ["source", "work", "target"] {
                std::fs::create_dir_all(task_dir.join(dir)).expect("scratch dir");
            }
            if self.fail {
                return Err(MirrorError::BuildEnvironment("no rustup".to_owned()));
            }
            std::fs::create_dir_all(task_dir.join("content/bin")).expect("content dir");
            std::fs::write(task_dir.join("content/bin/tool"), b"built").expect("built tool");
            Ok(BuildOutcome::default())
        })
    }
}

fn cargo_step() -> BuildStep {
    BuildStep::Cargo(CargoBuild {
        crate_name: CrateName::try_from("tool").expect("crate name"),
        version: "1.0.0".to_owned(),
        index: "https://index.crates.io/".parse().expect("url"),
        crate_url: "https://static.crates.io/crates/tool/tool-1.0.0.crate"
            .parse()
            .expect("url"),
        digest: format!("sha256:{}", "0".repeat(64)),
        channel: RustChannel::try_from("stable").expect("channel"),
        features: Vec::new(),
        no_default_features: false,
        bins: Vec::new(),
        triple: "x86_64-unknown-linux-gnu".to_owned(),
        timeout_seconds: 60,
        sbom: false,
        toolchain: None,
    })
}

fn build_task(spec_dir: &Path) -> MirrorTask {
    let mut task = offline_task(spec_dir, BinScanMode::Off, true);
    task.build = Some(cargo_step());
    task
}

const SCRATCH: [&str; 4] = ["source", "work", "target", "content"];

/// A bundle and sidecar from an earlier run are deleted and rebuilt,
/// never adopted.
#[cfg(unix)]
#[tokio::test]
async fn c4_s22_a_build_never_resumes_a_bundle_on_disk() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("rebuild");
    // The earlier run: a download-kind bundle, which `bin/tool` holds as the staged asset's bytes.
    run_prepare(&offline_task(spec.path(), BinScanMode::Off, true), &task_dir)
        .await
        .expect("first run succeeds");
    assert!(task_dir.join("bundle.tar.xz").exists() && task_dir.join("metadata.json").exists());
    std::fs::write(task_dir.join("bundle.cdx.json"), b"stale").expect("stale sbom");
    let creates_before = create_invocations(&task_dir).len();

    let builds = FakeBuilds::new(false);
    prepare_full_env_with(&build_task(spec.path()), &task_dir, &[], &builds)
        .await
        .expect("build run succeeds");

    assert_eq!(builds.calls.load(Ordering::SeqCst), 1, "the build ran");
    assert_eq!(
        create_invocations(&task_dir).len(),
        creates_before + 1,
        "create ran again; the old bundle was not adopted"
    );
    let built = std::fs::read(task_dir.join("bundle.tar.xz.tree/bin/tool")).expect("tree create received");
    assert_eq!(built, b"built", "create read the built tree, not the old asset");
    assert!(!task_dir.join("bundle.cdx.json").exists(), "stale outputs are deleted");
}

/// The control for the row above: without `build`, the same directory resumes
/// and the executor is never reached.
#[cfg(unix)]
#[tokio::test]
async fn a_download_task_still_resumes_beside_a_build_executor() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("resume");
    let task = offline_task(spec.path(), BinScanMode::Off, true);
    run_prepare(&task, &task_dir).await.expect("first run succeeds");
    let creates_before = create_invocations(&task_dir).len();

    let builds = FakeBuilds::new(false);
    prepare_full_env_with(&task, &task_dir, &[], &builds)
        .await
        .expect("resume succeeds");

    assert_eq!(builds.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        create_invocations(&task_dir).len(),
        creates_before,
        "resumed, no create"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_finished_build_removes_its_four_directories() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("clean");

    prepare_full_env_with(&build_task(spec.path()), &task_dir, &[], &FakeBuilds::new(false))
        .await
        .expect("build run succeeds");

    assert!(task_dir.join("bundle.tar.xz").exists(), "the bundle stays");
    for dir in SCRATCH {
        assert!(!task_dir.join(dir).exists(), "{dir}/ must be gone");
    }
}

/// A failed build keeps its own error (exit 78 here) and leaves no scratch.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_build_removes_its_directories_and_keeps_its_error() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("failed");

    let error = prepare_full_env_with(&build_task(spec.path()), &task_dir, &[], &FakeBuilds::new(true))
        .await
        .err()
        .expect("the build fails");

    assert!(
        matches!(
            error.downcast_ref::<MirrorError>(),
            Some(MirrorError::BuildEnvironment(_))
        ),
        "{error:#}"
    );
    for dir in SCRATCH {
        assert!(!task_dir.join(dir).exists(), "{dir}/ must be gone");
    }
}

/// A create that refuses after a good build still cleans up.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_create_after_a_build_removes_the_directories() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("refused");
    std::fs::create_dir_all(&task_dir).expect("task dir");
    std::fs::write(task_dir.join("fake-create-stderr"), "refused").expect("stage refusal");

    prepare_full_env_with(&build_task(spec.path()), &task_dir, &[], &FakeBuilds::new(false))
        .await
        .err()
        .expect("create refuses");

    for dir in SCRATCH {
        assert!(!task_dir.join(dir).exists(), "{dir}/ must be gone");
    }
}

/// A leftover SBOM scratch file of an earlier attempt is never adopted by a
/// later build whose command wrote none.
#[cfg(unix)]
#[tokio::test]
async fn a_stale_sbom_scratch_file_is_removed_before_a_build() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("stale-sbom");
    std::fs::create_dir_all(&task_dir).expect("task dir");
    std::fs::write(task_dir.join("sbom.cdx.json"), "{}").expect("stage stale sbom");

    prepare_full_env_with(&build_task(spec.path()), &task_dir, &[], &FakeBuilds::new(false))
        .await
        .expect("build run succeeds");

    assert!(!task_dir.join("sbom.cdx.json").exists(), "the stale SBOM must be gone");
}
