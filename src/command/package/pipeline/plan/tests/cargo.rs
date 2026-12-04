// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Cargo plan entries (adr_cargo_source_kind.md C2, C3 rows).
//! The pure derivation runs on fixture inputs: no HTTP, no `.crate` bytes.

use std::collections::BTreeMap;

use ocx_mirror_source::cargo::{BinName, CrateManifest, CrateVersion, ManifestBin};
use serde_json::json;
use url::Url;

use super::super::cargo::{CargoParams, derive_entry};
use super::super::*;
use super::support::*;
use crate::command::package::sync::{list_upstream_versions, refuse_build_spec};

const CKSUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const SPEC: &str = r#"
name: tool
target: {registry: ocx.sh, repository: tool}
source: {type: cargo}
tests: [{name: v, command: tool --version}]
platforms:
  linux/amd64: {runner: ubuntu-24.04}
  linux/arm64: {runner: ubuntu-24.04-arm}
  darwin/arm64: {runner: macos-15}
"#;

fn spec(extra: &str) -> MirrorSpec {
    serde_yaml_ng::from_str(&format!("{SPEC}{extra}")).unwrap()
}

fn params(spec: &MirrorSpec) -> CargoParams {
    block_on(CargoParams::from_spec(spec, std::path::Path::new("."))).unwrap()
}

fn version() -> CrateVersion {
    CrateVersion {
        version: semver::Version::new(1, 2, 3),
        cksum: CKSUM.to_owned(),
        features: BTreeMap::from([("default".to_owned(), vec![]), ("extra".to_owned(), vec![])]),
        dl_url: Url::parse("https://static.crates.io/crates/tool/tool-1.2.3.crate").unwrap(),
    }
}

fn bin(name: &str, required: &[&str]) -> ManifestBin {
    ManifestBin {
        name: BinName::try_from(name).unwrap(),
        required_features: required.iter().map(ToString::to_string).collect(),
    }
}

fn manifest(bins: Vec<ManifestBin>) -> CrateManifest {
    CrateManifest {
        bins,
        rust_version: None,
        has_lock: true,
        toolchain_channel: None,
    }
}

fn derive(spec: &MirrorSpec, manifest: &CrateManifest, kind: PlanVersionKind) -> Result<PlanVersionEntry, MirrorError> {
    let platforms = vec!["linux/amd64".into(), "linux/arm64".into(), "darwin/arm64".into()];
    derive_entry(
        &params(spec),
        spec,
        &version(),
        manifest,
        "1.2.3_20261203".to_owned(),
        platforms,
        kind,
    )
}

#[test]
fn c3_cargo_spec_three_platforms_one_new_version() {
    let s = spec("");
    let e = derive(&s, &manifest(vec![bin("tool", &[])]), PlanVersionKind::New).unwrap();

    assert_eq!(
        serde_json::to_value(e.cargo.as_ref().unwrap()).unwrap(),
        json!({
            "crate": "tool", "version": "1.2.3", "index": "https://index.crates.io/",
            "channel": "stable", "channel_origin": "default",
            "features": [], "no_default_features": false, "bins": ["tool"],
        })
    );
    assert_eq!(e.build.as_ref().unwrap().timeout_seconds, 3600);
    assert_eq!(e.source_version, "1.2.3");
    assert_eq!(e.assets.len(), 3, "one .crate asset per platform");
    for asset in &e.assets {
        assert_eq!(asset.asset_name, "tool-1.2.3.crate");
        assert_eq!(asset.digest.as_deref(), Some(format!("sha256:{CKSUM}").as_str()));
        assert_eq!(
            asset.url.as_str(),
            "https://static.crates.io/crates/tool/tool-1.2.3.crate"
        );
    }

    let report = env_plan_report(&s, vec![e], &spec::ResolvedBounds::default());
    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["schema_version"], 5);
    for platform in ["linux/amd64", "linux/arm64", "darwin/arm64"] {
        assert!(value["legs"][platform]["build"]["runner"].is_array(), "{platform}");
    }
}

#[test]
fn c3_a_drift_entry_fed_to_the_pure_function_is_skipped() {
    let s = spec("");
    let e = derive(&s, &manifest(vec![bin("tool", &[])]), PlanVersionKind::MetadataDrift).unwrap();
    assert!(e.cargo.is_none() && e.build.is_none() && e.assets.is_empty());
}

#[test]
fn c2_channel_origin_follows_the_resolution_order() {
    let m = manifest(vec![bin("tool", &[])]);
    let spec_channel = derive(&spec("cargo: {channel: \"1.89.0\"}\n"), &m, PlanVersionKind::New).unwrap();
    let c = spec_channel.cargo.unwrap();
    assert_eq!((c.channel.as_str(), c.channel_origin.as_str()), ("1.89.0", "spec"));

    let mut from_source = manifest(vec![bin("tool", &[])]);
    from_source.toolchain_channel = Some(ocx_mirror_source::cargo::RustChannel::try_from("1.80.0").unwrap());
    let c = derive(&spec(""), &from_source, PlanVersionKind::New)
        .unwrap()
        .cargo
        .unwrap();
    assert_eq!((c.channel.as_str(), c.channel_origin.as_str()), ("1.80.0", "source"));
}

#[test]
fn c2_a_lib_only_crate_is_refused_with_65() {
    let err = derive(&spec(""), &manifest(vec![]), PlanVersionKind::New).unwrap_err();
    assert!(matches!(err, MirrorError::CargoError(_)), "{err}");
    assert_eq!(err.kind_exit_code() as u8, 65);
}

#[test]
fn c2_cargo_bins_outside_the_expected_set_is_refused_with_65() {
    // `extra-bin` needs a feature the spec does not select.
    let m = manifest(vec![bin("tool", &[]), bin("extra-bin", &["extra"])]);
    let err = derive(&spec("cargo: {bins: [extra-bin]}\n"), &m, PlanVersionKind::New).unwrap_err();
    assert_eq!(err.kind_exit_code() as u8, 65);
    assert!(err.to_string().contains("extra-bin"), "{err}");

    let ok = derive(
        &spec("cargo: {features: [extra], bins: [extra-bin]}\n"),
        &m,
        PlanVersionKind::New,
    )
    .unwrap();
    assert_eq!(ok.cargo.unwrap().bins, ["extra-bin"]);
}

#[test]
fn c2_a_rust_version_above_the_channel_is_refused_with_65() {
    let mut m = manifest(vec![bin("tool", &[])]);
    m.rust_version = Some("1.90".to_owned());
    let err = derive(&spec("cargo: {channel: \"1.80.0\"}\n"), &m, PlanVersionKind::New).unwrap_err();
    assert_eq!(err.kind_exit_code() as u8, 65);
}

#[test]
fn the_same_refusals_come_from_the_context_plan_and_check_share() {
    // `package check` calls `build_plan_report`, which builds this context first.
    let s = spec("cargo: {features: [\"bad feature\"]}\n");
    let err = block_on(CargoParams::from_spec(&s, std::path::Path::new("."))).unwrap_err();
    assert_eq!(err.kind_exit_code() as u8, 65);
}

#[test]
fn sync_and_patch_refuse_a_command_build_spec_with_64_naming_the_build() {
    let yaml = r#"
name: tool
target: {registry: ocx.sh, repository: tool}
source: {type: github_release, owner: o, repo: r, tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"}
assets: {linux/amd64: ["^tool-.*\\.tar\\.gz$"]}
build: {command: [./b.sh]}
tests: [{name: v, command: tool --version}]
platforms:
  linux/amd64: {runner: ubuntu-24.04}
"#;
    let s: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    for command in ["package sync", "pipeline patch"] {
        let err = refuse_build_spec(&s, command).unwrap_err();
        assert_eq!(err.kind_exit_code() as u8, 64, "{command}");
        assert!(
            err.to_string().contains("command build") && err.to_string().contains(command),
            "{err}"
        );
    }
}

#[test]
fn sync_and_patch_refuse_a_cargo_spec_with_64_naming_the_source_kind() {
    let s = spec("");
    for command in ["package sync", "pipeline patch"] {
        let err = refuse_build_spec(&s, command).unwrap_err();
        assert_eq!(err.kind_exit_code() as u8, 64, "{command}");
        assert!(
            err.to_string().contains("cargo") && err.to_string().contains(command),
            "{err}"
        );
    }
    let err = block_on(list_upstream_versions(&s, std::path::Path::new("."))).unwrap_err();
    assert_eq!(err.kind_exit_code() as u8, 64);
}

/// Properties of the named `$defs` entry of a generated schema.
#[cfg(feature = "jsonschema")]
fn def_properties<'a>(schema: &'a serde_json::Value, name: &str) -> &'a serde_json::Map<String, serde_json::Value> {
    schema["$defs"][name]["properties"]
        .as_object()
        .unwrap_or_else(|| panic!("schema has no `$defs.{name}.properties`"))
}

#[cfg(feature = "jsonschema")]
#[test]
fn the_v5_schema_declares_the_build_leg_fields_and_covers_a_cargo_plan() {
    let schema: serde_json::Value = serde_json::from_str(&crate::command::schema::generate_schema::<PlanReport>(
        "https://ocx.sh/schemas/plan/v5.json",
    ))
    .unwrap();
    assert_eq!(schema["$id"], "https://ocx.sh/schemas/plan/v5.json");

    let version_entry = def_properties(&schema, "PlanVersionEntry");
    for field in ["build", "cargo", "sbom_command"] {
        assert!(version_entry.contains_key(field), "versions[].{field}");
    }
    assert!(def_properties(&schema, "PlanLeg").contains_key("build"), "legs.*.build");
    assert!(
        def_properties(&schema, "PlanContainer").contains_key("toolchain"),
        "containers[].toolchain"
    );

    let s = spec("");
    let e = derive(&s, &manifest(vec![bin("tool", &[])]), PlanVersionKind::New).unwrap();
    let report = env_plan_report(&s, vec![e], &spec::ResolvedBounds::default());
    let value = serde_json::to_value(&report).unwrap();
    let declared = schema["properties"].as_object().unwrap();
    for key in value.as_object().unwrap().keys() {
        assert!(declared.contains_key(key), "plan key `{key}` is not in the schema");
    }
    let entry = value["versions"][0].as_object().unwrap();
    for key in entry.keys() {
        assert!(version_entry.contains_key(key), "versions[].{key} is not in the schema");
    }
}
