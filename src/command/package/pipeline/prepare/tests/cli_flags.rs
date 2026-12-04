// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `--platform`, `--bundles-dir` and the checks that run before any download.

use super::super::*;
use super::support::*;
use crate::command::package::pipeline::plan::{PlanVersionBuild, PlanVersionEntry, PlanVersionKind};
use crate::pipeline::orchestrator::{BundleEntry, VersionManifest};
use std::path::Path;
use tempfile::tempdir;

const FIXTURE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// Source unreachable by construction: a run that downloads or crawls fails
/// with a different error than the one these tests expect.
const UNREACHABLE_SPEC: &str = r#"
name: testtool
target:
  registry: ocx.sh
  repository: testtool
source:
  type: url_index
  url: "http://127.0.0.1:1/index.json"
assets:
  linux/amd64:
    - "tool-linux-amd64$"
asset_type:
  type: binary
  name: tool
build_timestamp: none
platforms:
  linux/amd64:
    runner: ubuntu-latest
"#;

fn prepare_for(spec: &Path, platform: &[&str]) -> Prepare {
    Prepare {
        spec: spec.to_path_buf(),
        version: "1.2.3".to_string(),
        work_dir: None,
        plan: None,
        platform: platform.iter().map(|key| key.to_string()).collect(),
        bundles_dir: None,
    }
}

fn load(spec_file: &str) -> MirrorSpec {
    let path = Path::new(FIXTURE_DIR).join(spec_file);
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(spec::load_spec(&path))
        .unwrap()
}

fn plan_entry(build: Option<PlanVersionBuild>) -> PlanVersionEntry {
    PlanVersionEntry {
        version: "1.2.3".to_string(),
        platforms: vec!["linux/amd64".to_string()],
        kind: PlanVersionKind::New,
        source_version: "1.2.3".to_string(),
        build,
        ..Default::default()
    }
}

fn plan_of(entry: PlanVersionEntry) -> PlanReport {
    PlanReport {
        schema_version: 5,
        has_new: true,
        has_drift: false,
        versions: vec![entry],
        target: "ocx.sh/testtool".to_string(),
        ocx_mirror_rev: None,
        legs: Default::default(),
        versions_resolved: Default::default(),
    }
}

fn build(requires: &[&str]) -> PlanVersionBuild {
    PlanVersionBuild {
        timeout_seconds: 60,
        requires: requires.iter().map(|r| r.to_string()).collect(),
    }
}

fn usage_message(result: Result<impl std::fmt::Debug, MirrorError>) -> String {
    match result {
        Err(MirrorError::SpecUsageError(message)) => message,
        other => panic!("expected SpecUsageError, got {other:?}"),
    }
}

// ── --platform ───────────────────────────────────────────────────────────

fn tasks_of_0_11_8() -> Vec<MirrorTask> {
    let spec: MirrorSpec = serde_yaml_ng::from_str(APPLICABILITY_SPEC).unwrap();
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(build_tasks_for_version(&spec, Path::new("."), "0.11.8"))
        .unwrap()
}

#[test]
fn platform_filter_keeps_only_listed_keys() {
    let (kept, missing) = filter_tasks_by_platform(tasks_of_0_11_8(), &["windows/arm64".to_string()]);
    assert_eq!(platforms_of(&kept), vec!["windows/arm64".to_string()]);
    assert!(missing.is_empty());
}

#[test]
fn platform_filter_without_keys_keeps_everything() {
    let (kept, missing) = filter_tasks_by_platform(tasks_of_0_11_8(), &[]);
    assert_eq!(kept.len(), 2);
    assert!(missing.is_empty());
}

#[test]
fn platform_filter_reports_a_listed_key_the_entry_lacks() {
    let keys = ["linux/amd64".to_string(), "darwin/arm64".to_string()];
    let (kept, missing) = filter_tasks_by_platform(tasks_of_0_11_8(), &keys);
    assert_eq!(platforms_of(&kept), vec!["linux/amd64".to_string()]);
    assert_eq!(missing, vec!["darwin/arm64".to_string()]);
}

#[test]
fn platform_filter_can_leave_nothing() {
    let (kept, missing) = filter_tasks_by_platform(tasks_of_0_11_8(), &["darwin/arm64".to_string()]);
    assert!(kept.is_empty());
    assert_eq!(missing.len(), 1);
}

#[test]
fn platform_outside_the_spec_is_a_usage_error() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(UNREACHABLE_SPEC).unwrap();
    let message = usage_message(prepare_for(Path::new("m.yml"), &["freebsd/amd64"]).check_platform_flags(&spec));
    assert!(message.contains("freebsd/amd64"), "{message}");
}

#[test]
fn platform_in_the_spec_is_accepted() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(UNREACHABLE_SPEC).unwrap();
    prepare_for(Path::new("m.yml"), &["linux/amd64"])
        .check_platform_flags(&spec)
        .unwrap();
}

#[test]
fn platform_on_an_env_source_is_a_usage_error() {
    for fixture in ["mirror-pylock.yml", "mirror-pypi.yml"] {
        let spec = load(fixture);
        let key = spec
            .platforms
            .as_ref()
            .and_then(|map| map.keys().next().cloned())
            .unwrap_or_else(|| "linux/amd64".to_string());
        let message = usage_message(prepare_for(Path::new("m.yml"), &[&key]).check_platform_flags(&spec));
        assert!(message.contains("pylock/pypi"), "{fixture}: {message}");
    }
}

// ── a build names its platform ───────────────────────────────────────────

#[test]
fn plan_entry_with_build_and_no_platform_is_a_usage_error() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(UNREACHABLE_SPEC).unwrap();
    let plan = plan_of(plan_entry(Some(build(&["toolchain"]))));
    let message = usage_message(prepare_for(Path::new("m.yml"), &[]).check_build_names_platform(&spec, Some(&plan)));
    assert!(message.contains("versions[].build"), "{message}");
    assert!(message.contains("--platform"), "{message}");
}

#[test]
fn plan_entry_with_build_and_a_platform_is_a_build_run() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(UNREACHABLE_SPEC).unwrap();
    let plan = plan_of(plan_entry(Some(build(&[]))));
    let builds = prepare_for(Path::new("m.yml"), &["linux/amd64"])
        .check_build_names_platform(&spec, Some(&plan))
        .unwrap();
    assert!(builds);
}

#[test]
fn plan_entry_without_build_needs_no_platform() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(UNREACHABLE_SPEC).unwrap();
    let plan = plan_of(plan_entry(None));
    let builds = prepare_for(Path::new("m.yml"), &[])
        .check_build_names_platform(&spec, Some(&plan))
        .unwrap();
    assert!(!builds);
}

#[test]
fn build_spec_without_a_plan_and_without_platform_is_a_usage_error() {
    for fixture in ["mirror-cargo.yml", "mirror-build-command.yml"] {
        let spec = load(fixture);
        let message = usage_message(prepare_for(Path::new("m.yml"), &[]).check_build_names_platform(&spec, None));
        assert!(message.contains("versions[].build"), "{fixture}: {message}");
    }
}

// ── the consumer check runs before anything is fetched ───────────────────

#[test]
fn consumer_check_refuses_an_unknown_requires_before_any_download() {
    let dir = tempdir().unwrap();
    let spec_path = dir.path().join("mirror.yml");
    std::fs::write(&spec_path, UNREACHABLE_SPEC).unwrap();
    let plan_path = dir.path().join("plan.json");
    std::fs::write(
        &plan_path,
        serde_json::to_string(&plan_of(plan_entry(Some(build(&["x"]))))).unwrap(),
    )
    .unwrap();

    let mut command = prepare_for(&spec_path, &[]);
    command.plan = Some(plan_path);
    command.work_dir = Some(dir.path().join("work"));
    let printer = DataInterface::new(ocx_console::Printer::new(false, false));
    let result = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(command.execute(&printer));

    match result {
        Err(MirrorError::PlanError(message)) => assert!(message.contains("'x'"), "{message}"),
        other => panic!("expected PlanError, got {other:?}"),
    }
    assert!(!dir.path().join("work").exists(), "nothing may be fetched or created");
}

// ── --bundles-dir ────────────────────────────────────────────────────────

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn manifest_for(work: &Path, slug: &str) -> VersionManifest {
    VersionManifest {
        version: "1.2.3".to_string(),
        bundles: vec![BundleEntry {
            platform_slug: slug.to_string(),
            bundle_path: work.join("1.2.3").join(slug).join("bundle.tar.xz"),
            size_bytes: 1,
            sha256: String::new(),
        }],
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn export(manifest: &VersionManifest, dir: &Path) -> Result<(), MirrorError> {
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(bundles_dir::export_bundles(manifest, dir))
}

#[test]
fn bundles_dir_gets_the_archive_layout() {
    let work = tempdir().unwrap();
    let task = work.path().join("1.2.3").join("linux_amd64");
    write(&task.join("bundle.tar.xz"), "archive");
    write(&task.join("metadata.json"), "{}");
    let out = tempdir().unwrap();

    export(&manifest_for(work.path(), "linux_amd64"), out.path()).unwrap();

    assert_eq!(
        names_in(out.path()),
        vec![
            "bundle-1.2.3-linux_amd64-metadata.json",
            "bundle-1.2.3-linux_amd64.tar.xz"
        ]
    );
    assert_eq!(
        std::fs::read_to_string(out.path().join("bundle-1.2.3-linux_amd64.tar.xz")).unwrap(),
        "archive"
    );
}

#[test]
fn bundles_dir_adds_the_build_and_sbom_sidecars_that_exist() {
    let work = tempdir().unwrap();
    let task = work.path().join("1.2.3").join("linux_amd64_glibc");
    for file in [
        "bundle.tar.xz",
        "metadata.json",
        "build.json",
        "bundle.asset-sha256.json",
        "bundle.cdx.json",
    ] {
        write(&task.join(file), file);
    }
    let out = tempdir().unwrap();

    export(&manifest_for(work.path(), "linux_amd64_glibc"), out.path()).unwrap();

    assert_eq!(
        names_in(out.path()),
        vec![
            "bundle-1.2.3-linux_amd64_glibc-build.json",
            "bundle-1.2.3-linux_amd64_glibc-metadata.json",
            "bundle-1.2.3-linux_amd64_glibc.asset-sha256.json",
            "bundle-1.2.3-linux_amd64_glibc.cdx.json",
            "bundle-1.2.3-linux_amd64_glibc.tar.xz",
        ]
    );
}

#[test]
fn bundles_dir_overwrites_same_names_and_leaves_other_files() {
    let work = tempdir().unwrap();
    let task = work.path().join("1.2.3").join("linux_amd64");
    write(&task.join("bundle.tar.xz"), "new");
    write(&task.join("metadata.json"), "{}");
    let out = tempdir().unwrap();
    write(&out.path().join("bundle-1.2.3-linux_amd64.tar.xz"), "old");
    write(&out.path().join("unrelated.txt"), "keep");

    export(&manifest_for(work.path(), "linux_amd64"), out.path()).unwrap();

    assert_eq!(
        std::fs::read_to_string(out.path().join("bundle-1.2.3-linux_amd64.tar.xz")).unwrap(),
        "new"
    );
    assert_eq!(
        std::fs::read_to_string(out.path().join("unrelated.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn bundles_dir_writes_nothing_when_a_required_file_is_missing() {
    let work = tempdir().unwrap();
    let task = work.path().join("1.2.3").join("linux_amd64");
    write(&task.join("bundle.tar.xz"), "archive");
    let out = tempdir().unwrap();

    let result = export(&manifest_for(work.path(), "linux_amd64"), out.path());

    assert!(matches!(result, Err(MirrorError::ExecutionFailed(_))), "{result:?}");
    assert!(
        names_in(out.path()).is_empty(),
        "a failed export must leave no file behind: {:?}",
        names_in(out.path())
    );
}

#[test]
fn bundles_dir_gets_the_env_version_subtree() {
    let work = tempdir().unwrap();
    let version_dir = work.path().join("1.2.3_20260101");
    write(&version_dir.join("env-manifest.json"), "{}");
    write(&version_dir.join("linux_amd64").join("metadata.json"), "{}");
    let out = tempdir().unwrap();
    write(&out.path().join("other.txt"), "keep");

    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(bundles_dir::export_env_version(
            &version_dir,
            "1.2.3_20260101",
            out.path(),
        ))
        .unwrap();

    let tree = out.path().join("1.2.3_20260101");
    assert!(tree.join("env-manifest.json").is_file());
    assert!(tree.join("linux_amd64").join("metadata.json").is_file());
    assert_eq!(names_in(out.path()), vec!["1.2.3_20260101", "other.txt"]);
}

#[test]
fn bundles_dir_env_export_of_a_missing_version_dir_writes_nothing() {
    let work = tempdir().unwrap();
    let out = tempdir().unwrap();

    let result = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(bundles_dir::export_env_version(
            &work.path().join("absent"),
            "1.2.3",
            out.path(),
        ));

    assert!(result.is_err());
    assert!(names_in(out.path()).is_empty());
}
