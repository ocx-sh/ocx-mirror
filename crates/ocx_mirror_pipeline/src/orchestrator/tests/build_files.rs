// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The shared half of the build window (`adr_build_legs.md` BC2, L8;
//! `adr_cargo_source_kind.md` C5 step 7): the command arm's source tree, the authoring metadata a cargo
//! build synthesizes, `build.json`, and the leg SBOM beside the bundle.

use std::sync::Mutex;

use futures::future::BoxFuture;
use ocx_mirror_source::cargo::{BinName, CrateName, RustChannel};

use super::super::*;
use super::support::*;
use crate::build::record::request_digest;
use crate::build::{BuildOutcome, BuildStep, CargoBuild, CommandBuild};
use crate::mirror_task::SbomTask;

const CDX: &str = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1}"#;

fn cargo_build(bins: &[&str]) -> CargoBuild {
    CargoBuild {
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
        bins: bins.iter().map(|b| BinName::try_from(*b).expect("bin")).collect(),
        triple: "x86_64-unknown-linux-gnu".to_owned(),
        timeout_seconds: 60,
        sbom: true,
        toolchain: None,
    }
}

fn command_build(spec_dir: &Path) -> CommandBuild {
    CommandBuild {
        argv: vec!["build.sh".to_owned()],
        spec_dir: spec_dir.to_path_buf(),
        version: "1.0.0".to_owned(),
        platform: "linux/amd64".to_owned(),
        package: "mirror/tool".to_owned(),
        digest: None,
        toolchain: None,
        timeout_seconds: 60,
        sbom: true,
    }
}

fn authoring(json: &str) -> AuthoringMetadata {
    serde_json::from_str(json).expect("authoring metadata parses")
}

fn claimed(metadata: &AuthoringMetadata) -> Vec<String> {
    let value = serde_json::to_value(metadata).expect("serializes");
    value["binaries"]
        .as_array()
        .map(|names| names.iter().map(|n| n.as_str().expect("name").to_owned()).collect())
        .unwrap_or_default()
}

#[test]
fn cargo_without_metadata_synthesizes_one_public_path_entry_and_the_bins() {
    let synthesized = build_files::cargo_authoring(None, &cargo_build(&["tool", "other"])).expect("synthesizes");
    let value = serde_json::to_value(&synthesized).expect("serializes");
    assert_eq!(value["env"].as_array().map(Vec::len), Some(1));
    assert_eq!(value["env"][0]["key"], "PATH");
    assert_eq!(value["env"][0]["value"], "${installPath}/bin");
    assert_eq!(value["env"][0]["visibility"], "public");
    assert_eq!(claimed(&synthesized), ["other", "tool"]);
}

#[test]
fn cargo_with_metadata_fills_absent_binaries_and_keeps_declared_ones() {
    let bare = authoring(r#"{"type":"bundle","version":1}"#);
    let filled = build_files::cargo_authoring(Some(bare), &cargo_build(&["tool"])).expect("fills");
    assert_eq!(claimed(&filled), ["tool"]);

    let declared = authoring(r#"{"type":"bundle","version":1,"binaries":["mine"]}"#);
    let kept = build_files::cargo_authoring(Some(declared), &cargo_build(&["tool"])).expect("keeps");
    assert_eq!(claimed(&kept), ["mine"]);
}

/// Stands in for the build step: records whether the extracted asset was in
/// `source/` when it ran, then leaves a tree, `rustc` and a leg SBOM like a real one.
struct ScriptedBuilds {
    rustc: Option<&'static str>,
    saw_source: Mutex<Option<bool>>,
}

impl BuildExecutor for ScriptedBuilds {
    fn execute<'a>(
        &'a self,
        _build: &'a BuildStep,
        task_dir: &'a Path,
    ) -> BoxFuture<'a, Result<BuildOutcome, MirrorError>> {
        Box::pin(async move {
            *self.saw_source.lock().expect("lock") = Some(task_dir.join("source/bin/tool").is_file());
            std::fs::create_dir_all(task_dir.join("content/bin")).expect("content dir");
            std::fs::write(task_dir.join("content/bin/tool"), b"built").expect("built tool");
            let sbom = task_dir.join("bundle.cdx.json");
            std::fs::write(&sbom, CDX).expect("leg sbom");
            Ok(BuildOutcome {
                rustc: self.rustc.map(str::to_owned),
                sbom_path: Some(sbom),
            })
        })
    }
}

fn sbom_task_of(task: &mut MirrorTask) {
    task.sbom = Some(SbomTask {
        config: serde_yaml_ng::from_str("{}").expect("sbom config"),
        upstream: None,
        run_command: false,
    });
}

/// No `metadata:`, a forced `--bin-scan` create, and the claim and
/// PATH entry of the synthesized file reach the sidecar create compiled.
#[cfg(unix)]
#[tokio::test]
async fn a_cargo_build_without_metadata_is_created_from_the_synthesized_file() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("cargo");
    let mut task = offline_task(spec.path(), BinScanMode::Verify, true);
    task.metadata_config = None;
    task.build = Some(BuildStep::Cargo(cargo_build(&["tool"])));
    let builds = ScriptedBuilds {
        rustc: Some("rustc 1.80.0 (abc 2024-07-01)"),
        saw_source: Mutex::new(None),
    };

    let prepared = prepare_full_env_with(&task, &task_dir, &[], &builds)
        .await
        .expect("cargo build prepares");

    assert_eq!(
        *builds.saw_source.lock().expect("lock"),
        Some(false),
        "a cargo build downloads nothing into source/"
    );
    assert!(create_invocations(&task_dir)[0].ends_with("--bin-scan"));
    let authoring: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(task_dir.join("authoring-metadata.json")).expect("file"))
            .expect("parses");
    assert_eq!(authoring["env"][0]["value"], "${installPath}/bin");
    assert_eq!(authoring["binaries"], serde_json::json!(["tool"]));
    assert!(prepared.built.is_some_and(|b| b.rustc.is_some()));
}

/// The downloaded, verified asset is extracted into
/// `source/` for the command, and the leg's `.asset-sha256.json` is written.
#[cfg(unix)]
#[tokio::test]
async fn a_command_build_gets_the_extracted_asset_in_source_and_records_the_asset_hash() {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let task_dir = work.path().join("command");
    let mut task = offline_task(spec.path(), BinScanMode::Off, true);
    task.build = Some(BuildStep::Command(command_build(spec.path())));
    sbom_task_of(&mut task);
    let builds = ScriptedBuilds {
        rustc: None,
        saw_source: Mutex::new(None),
    };

    run_prepare_with(&task, &task_dir, &builds)
        .await
        .expect("command build prepares");

    assert_eq!(*builds.saw_source.lock().expect("lock"), Some(true));
    assert!(
        asset_sha256_path(&task_dir.join("bundle.tar.xz")).is_file(),
        "a command build with sbom: records the asset's hash"
    );
    assert_eq!(
        std::fs::read(create_tree_file(&task_dir, "bin/tool")).expect("tree"),
        b"built",
        "create reads the built content/, not the extracted source"
    );
}

#[cfg(unix)]
fn create_tree_file(task_dir: &Path, relative: &str) -> PathBuf {
    task_dir.join("bundle.tar.xz.tree").join(relative)
}

/// [`prepare_full_env_with`] on a task whose asset is staged first.
#[cfg(unix)]
async fn run_prepare_with(task: &MirrorTask, task_dir: &Path, builds: &dyn BuildExecutor) -> Result<PreparedBundle> {
    std::fs::create_dir_all(task_dir).expect("task dir");
    staged_asset(&task_dir.join(&task.asset_name)).await;
    prepare_full_env_with(task, task_dir, &[], builds).await
}

fn sha256_hex(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(std::fs::read(path).expect("read")))
}

/// `prepare_version` writes `build.json` once the bundle's digest is known.
/// Push accepts a record whose `sha256` is the bundle's, whose `request_sha256`
/// is `request_digest` of the same step, and whose `sbom_sha256` is the leg
/// SBOM's; those are the three fields checked here.
#[cfg(unix)]
async fn build_json_of(
    step: BuildStep,
    rustc: Option<&'static str>,
) -> (serde_json::Value, PathBuf, BuildStep, tempfile::TempDir) {
    let spec = spec_dir_declaring("");
    let work = tempfile::tempdir().expect("tempdir");
    let mut task = offline_task(spec.path(), BinScanMode::Off, true);
    task.build = Some(step.clone());
    let task_dir = task_dir(work.path(), &task.normalized_version, &task.platform);
    std::fs::create_dir_all(&task_dir).expect("task dir");
    staged_asset(&task_dir.join(&task.asset_name)).await;

    ocx_mirror_test_support::install_crypto_provider();
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let script = fake_ocx_create(&task_dir).display().to_string();
    let _pin = ocx_mirror_test_support::EnvRestore::set(&[("OCX_BINARY_PIN", Some(script.as_str()))]);
    let builds = std::sync::Arc::new(ScriptedBuilds {
        rustc,
        saw_source: Mutex::new(None),
    });
    let concurrency = ConcurrencyParams {
        max_downloads: 1,
        max_bundles: 1,
        compression_threads: 1,
    };
    prepare_version(&[task], work.path(), &reqwest::Client::new(), &concurrency, builds)
        .await
        .expect("prepare_version");

    let record = serde_json::from_slice(&std::fs::read(task_dir.join("build.json")).expect("build.json written"))
        .expect("build.json parses");
    (record, task_dir, step, work)
}

#[cfg(unix)]
#[tokio::test]
async fn build_json_of_a_cargo_build_carries_rustc_and_the_leg_sbom() {
    let step = BuildStep::Cargo(cargo_build(&["tool"]));
    let (record, task_dir, step, _work) = build_json_of(step, Some("rustc 1.80.0 (abc 2024-07-01)")).await;

    assert_eq!(record["version"], "1.0.0");
    assert_eq!(record["platform"], "linux/amd64");
    assert_eq!(record["kind"], "cargo");
    assert_eq!(record["sha256"], sha256_hex(&task_dir.join("bundle.tar.xz")));
    assert_eq!(record["request_sha256"], request_digest(&step).expect("digest"));
    assert_eq!(record["rustc"], "rustc 1.80.0 (abc 2024-07-01)");
    assert_eq!(record["sbom_sha256"], sha256_hex(&task_dir.join("bundle.cdx.json")));
}

#[cfg(unix)]
#[tokio::test]
async fn build_json_of_a_command_build_has_no_rustc() {
    let spec = tempfile::tempdir().expect("tempdir");
    let step = BuildStep::Command(command_build(spec.path()));
    let (record, task_dir, step, _work) = build_json_of(step, None).await;

    assert_eq!(record["kind"], "command");
    assert!(record.get("rustc").is_none(), "{record}");
    assert_eq!(record["sha256"], sha256_hex(&task_dir.join("bundle.tar.xz")));
    assert_eq!(record["request_sha256"], request_digest(&step).expect("digest"));
    assert_eq!(record["sbom_sha256"], sha256_hex(&task_dir.join("bundle.cdx.json")));
}
