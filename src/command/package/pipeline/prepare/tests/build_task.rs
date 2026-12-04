// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `MirrorTask.build` for a cargo spec: built from a plan entry, and
//! identical on the plan-less path, which derives the same entry.

use std::collections::BTreeMap;

use ocx_mirror_source::cargo::{BinName, CrateManifest, CrateVersion, ManifestBin};

use super::super::*;
use crate::command::package::pipeline::plan::cargo::{CargoParams, derive_entry};
use crate::pipeline::build::BuildStep;

const CKSUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const SPEC: &str = r#"
name: tool
target: {registry: ocx.sh, repository: tool}
source: {type: cargo}
build_timestamp: none
cargo: {features: [extra]}
build: {timeout_seconds: 900}
sbom: {}
metadata: {default: metadata.json}
tests: [{name: v, command: tool --version}]
platforms:
  linux/amd64: {runner: ubuntu-24.04}
  linux/arm64+libc.musl: {runner: ubuntu-24.04-arm}
"#;

fn spec() -> MirrorSpec {
    serde_yaml_ng::from_str(SPEC).expect("cargo spec parses")
}

fn crate_version() -> CrateVersion {
    CrateVersion {
        version: semver::Version::new(1, 2, 3),
        cksum: CKSUM.to_owned(),
        features: BTreeMap::from([("default".to_owned(), vec![]), ("extra".to_owned(), vec![])]),
        dl_url: url::Url::parse("https://static.crates.io/crates/tool/tool-1.2.3.crate").expect("url"),
    }
}

/// The entry both construction paths see: what `CargoSource::entry` returns
/// once the network half has fetched the crate.
fn entry(spec: &MirrorSpec) -> PlanVersionEntry {
    let params = futures::executor::block_on(CargoParams::from_spec(spec, std::path::Path::new("."))).expect("params");
    let manifest = CrateManifest {
        bins: vec![ManifestBin {
            name: BinName::try_from("tool").expect("bin"),
            required_features: Vec::new(),
        }],
        rust_version: None,
        has_lock: true,
        toolchain_channel: None,
    };
    derive_entry(
        &params,
        spec,
        &crate_version(),
        &manifest,
        "1.2.3".to_owned(),
        vec!["linux/amd64".to_owned(), "linux/arm64+libc.musl".to_owned()],
        PlanVersionKind::New,
    )
    .expect("entry derives")
}

fn plan_of(entry: &PlanVersionEntry) -> PlanReport {
    // Through JSON: the `--plan` path reads what `pipeline plan` wrote.
    serde_json::from_value(serde_json::json!({
        "schema_version": 5,
        "has_new": true,
        "has_drift": false,
        "versions": [serde_json::to_value(entry).expect("entry serializes")],
        "target": "ocx.sh/tool",
    }))
    .expect("plan parses")
}

fn steps(tasks: &[MirrorTask]) -> Vec<(String, BuildStep)> {
    tasks
        .iter()
        .map(|t| {
            (
                t.platform.to_string(),
                t.build.clone().expect("a cargo task carries build"),
            )
        })
        .collect()
}

#[test]
fn c4_a_plan_entry_becomes_one_cargo_build_per_platform() {
    let spec = spec();
    let plan = plan_of(&entry(&spec));
    let tasks = build_tasks_from_plan(
        &spec,
        std::path::Path::new("."),
        std::path::Path::new("mirror.yml"),
        &plan,
        "1.2.3",
    )
    .expect("tasks build");

    assert_eq!(tasks.len(), 2);
    let BuildStep::Cargo(amd64) = tasks[0].build.clone().expect("build") else {
        panic!("a cargo spec builds a cargo step");
    };
    assert_eq!(amd64.crate_name.as_str(), "tool");
    assert_eq!(amd64.version, "1.2.3");
    assert_eq!(
        amd64.crate_url.as_str(),
        "https://static.crates.io/crates/tool/tool-1.2.3.crate"
    );
    assert_eq!(amd64.digest, format!("sha256:{CKSUM}"));
    assert_eq!(amd64.features.iter().map(|f| f.as_str()).collect::<Vec<_>>(), ["extra"]);
    assert_eq!(amd64.bins.iter().map(|b| b.as_str()).collect::<Vec<_>>(), ["tool"]);
    assert_eq!(amd64.triple, "x86_64-unknown-linux-gnu");
    assert_eq!(amd64.timeout_seconds, 900);
    assert!(
        amd64.sbom,
        "`sbom:` without a command makes the leg run cargo-cyclonedx"
    );

    let BuildStep::Cargo(musl) = tasks[1].build.clone().expect("build") else {
        panic!("cargo step");
    };
    assert_eq!(
        musl.triple, "aarch64-unknown-linux-musl",
        "the triple follows the platform"
    );
}

#[test]
fn c4_the_plan_less_path_builds_the_same_step_as_the_plan_path() {
    let spec = spec();
    let derived = entry(&spec);

    // Plan-less: the entry feeds the shared task builder directly.
    let plan_less = tasks_from_entry(&spec, std::path::Path::new("."), &derived).expect("plan-less tasks");
    // Plan: the same entry, written and read back.
    let from_plan = build_tasks_from_plan(
        &spec,
        std::path::Path::new("."),
        std::path::Path::new("mirror.yml"),
        &plan_of(&derived),
        "1.2.3",
    )
    .expect("plan tasks");

    assert_eq!(steps(&plan_less), steps(&from_plan));
}

#[test]
fn c4_a_cargo_entry_without_a_digest_is_refused() {
    let spec = spec();
    let mut derived = entry(&spec);
    derived.assets[0].digest = None;
    let error = tasks_from_entry(&spec, std::path::Path::new("."), &derived).expect_err("no digest");
    assert!(matches!(error, MirrorError::PlanError(_)), "{error}");
}

#[test]
fn a_download_entry_carries_no_build() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(
        "name: t\ntarget: {registry: ocx.sh, repository: t}\nsource: {type: url_index, url: \"http://127.0.0.1:1/i.json\"}\nassets:\n  linux/amd64: [\"t$\"]\nasset_type: {type: binary, name: t}\nbuild_timestamp: none\n",
    )
    .expect("spec");
    let mut plain = entry(&self::spec());
    plain.cargo = None;
    plain.build = None;
    let tasks = tasks_from_entry(&spec, std::path::Path::new("."), &plain).expect("tasks");
    assert!(tasks.iter().all(|t| t.build.is_none()));
}

const COMMAND_SPEC: &str = r#"
name: testtool
target: {registry: ocx.sh, repository: testtool}
source:
  type: url_index
  versions:
    "0.10.0":
      assets:
        tool-linux-amd64: "https://example.com/0.10.0/linux-amd64"
assets:
  linux/amd64: ["tool-linux-amd64$"]
asset_type: {type: binary, name: tool}
metadata: {default: metadata.json}
build_timestamp: none
build:
  command: [recipes/build.sh, --release]
  toolchain: {project: ocx.toml, groups: [build]}
  timeout_seconds: 1200
sbom: {}
platforms:
  linux/amd64: {runner: ubuntu-latest}
"#;

fn command_entry(digest: Option<&str>) -> PlanVersionEntry {
    use crate::command::package::pipeline::plan::{PlanAssetEntry, PlanVersionBuild};
    PlanVersionEntry {
        version: "0.10.0".to_owned(),
        source_version: "0.10.0".to_owned(),
        platforms: vec!["linux/amd64".to_owned()],
        assets: vec![PlanAssetEntry {
            platform: "linux/amd64".to_owned(),
            asset_name: "tool-linux-amd64".to_owned(),
            url: "https://example.com/0.10.0/linux-amd64".parse().expect("url"),
            digest: digest.map(str::to_owned),
            sbom: None,
        }],
        build: Some(PlanVersionBuild {
            timeout_seconds: 1200,
            requires: vec!["toolchain".to_owned()],
        }),
        ..Default::default()
    }
}

/// A plan entry of a command spec becomes one `BuildStep::Command`
/// per platform asset, carrying the spec's effective argv and toolchain.
#[test]
fn bc2_a_plan_entry_becomes_a_command_build() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(COMMAND_SPEC).expect("spec");
    let digest = format!("sha256:{}", "ab".repeat(32));
    let plan = plan_of(&command_entry(Some(&digest)));
    let tasks = build_tasks_from_plan(
        &spec,
        std::path::Path::new("specs/tool"),
        std::path::Path::new("mirror.yml"),
        &plan,
        "0.10.0",
    )
    .expect("tasks build");

    assert_eq!(tasks.len(), 1);
    let BuildStep::Command(command) = tasks[0].build.clone().expect("build") else {
        panic!("a command spec builds a command step");
    };
    assert_eq!(command.argv, ["recipes/build.sh", "--release"]);
    assert_eq!(command.spec_dir, std::path::Path::new("specs/tool"));
    assert_eq!(command.version, "0.10.0");
    assert_eq!(command.platform, "linux/amd64");
    assert_eq!(command.package, "testtool");
    assert_eq!(command.digest.as_deref(), Some(digest.as_str()));
    assert_eq!(command.timeout_seconds, 1200);
    assert!(command.sbom);
    assert_eq!(command.toolchain.expect("toolchain").groups, ["build"]);
    assert_eq!(
        tasks[0].bin_scan,
        spec::BinScanMode::Off,
        "only cargo is forced to verify"
    );
}

/// The plan-less path resolves the asset itself and builds the step `plan`
/// would have recorded for it: the same request digest.
#[tokio::test]
async fn bc2_the_plan_less_command_step_equals_the_plan_entrys() {
    use crate::pipeline::build::record::request_digest;
    let spec: MirrorSpec = serde_yaml_ng::from_str(COMMAND_SPEC).expect("spec");
    let tasks = build_tasks_for_version(&spec, std::path::Path::new("."), "0.10.0")
        .await
        .expect("plan-less tasks");
    assert_eq!(tasks.len(), 1);
    let crawled = tasks[0].build.clone().expect("a command spec builds");

    let from_entry = tasks_from_entry(&spec, std::path::Path::new("."), &command_entry(None)).expect("entry tasks");
    let planned = from_entry[0].build.clone().expect("build");
    assert_eq!(
        request_digest(&crawled).expect("digest"),
        request_digest(&planned).expect("digest")
    );
    let BuildStep::Command(command) = crawled else {
        panic!("command step");
    };
    assert_eq!(command.timeout_seconds, 1200);
}

#[test]
fn a_cargo_task_is_created_in_verify_mode() {
    let spec = spec();
    let tasks = tasks_from_entry(&spec, std::path::Path::new("."), &entry(&spec)).expect("tasks");
    assert!(tasks.iter().all(|t| t.bin_scan == spec::BinScanMode::Verify));
}

/// A bare `mirror.yml` has an empty parent; a build recipe resolved against it
/// and run with it as cwd needs a real directory.
#[test]
fn the_spec_dir_of_a_bare_spec_name_is_the_current_directory() {
    let dir = absolute_spec_dir(std::path::Path::new("mirror.yml")).expect("absolute");
    assert_eq!(dir, std::env::current_dir().expect("cwd"));
}

#[test]
fn the_spec_dir_of_a_nested_relative_spec_is_absolute() {
    let dir = absolute_spec_dir(std::path::Path::new("specs/tool/mirror.yml")).expect("absolute");
    assert!(dir.is_absolute(), "{}", dir.display());
    assert!(dir.ends_with("specs/tool"), "{}", dir.display());
}
