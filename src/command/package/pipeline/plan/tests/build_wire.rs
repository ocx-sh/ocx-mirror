// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! plan.json v5 build wire types: serde round-trip, additive evolution and
//! absence-on-the-wire (adr_build_legs.md BC3; adr_cargo_source_kind.md C3).

use serde_json::{Value, json};

use super::super::*;
use super::support::*;
use crate::spec::ToolchainConfig;

fn toolchain() -> ToolchainConfig {
    ToolchainConfig {
        project: "ocx.toml".to_string(),
        groups: vec!["build".to_string()],
    }
}

/// Serialise, parse back, serialise again: the two values must be identical.
/// The wire types carry no `PartialEq`, so the JSON value is the comparison.
fn round_trip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> Value {
    let first = serde_json::to_value(value).unwrap();
    let back: T = serde_json::from_value(first.clone()).unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), first);
    first
}

fn full_entry() -> PlanVersionEntry {
    PlanVersionEntry {
        build: Some(PlanVersionBuild {
            timeout_seconds: 3600,
            requires: vec!["toolchain".to_string()],
        }),
        cargo: Some(PlanCargo {
            crate_name: "ripgrep".to_string(),
            version: "14.1.0".to_string(),
            index: "https://index.crates.io/".to_string(),
            channel: "1.89.0".to_string(),
            channel_origin: "spec".to_string(),
            features: vec!["pcre2".to_string()],
            no_default_features: true,
            bins: vec!["rg".to_string()],
        }),
        sbom_command: Some(PlanSbomCommand { timeout_seconds: 120 }),
        ..entry("14.1.0", &["linux/amd64"], PlanVersionKind::New)
    }
}

fn full_leg() -> PlanLeg {
    PlanLeg {
        runner: vec!["ubuntu-latest".to_string()],
        platform_slug: "linux_amd64".to_string(),
        docker_platform: "linux/amd64".to_string(),
        containers: vec![PlanContainer {
            id: "_native_".to_string(),
            image: None,
            shell: "bash".to_string(),
            libc: None,
            setup: None,
            toolchain: Some(toolchain()),
        }],
        tests: vec![],
        build: Some(PlanLegBuild {
            runner: vec!["big".to_string(), "linux".to_string()],
            toolchain: Some(toolchain()),
        }),
    }
}

#[test]
fn plan_version_build_round_trips() {
    let v = round_trip(&PlanVersionBuild {
        timeout_seconds: 90,
        requires: vec!["toolchain".to_string()],
    });
    assert_eq!(v, json!({"timeout_seconds": 90, "requires": ["toolchain"]}));
}

#[test]
fn plan_version_build_omits_empty_requires() {
    let v = round_trip(&PlanVersionBuild {
        timeout_seconds: 90,
        requires: vec![],
    });
    assert_eq!(v, json!({"timeout_seconds": 90}));
}

#[test]
fn plan_cargo_round_trips_with_crate_key() {
    let v = round_trip(&full_entry().cargo.unwrap());
    assert_eq!(v["crate"], "ripgrep");
    assert!(v.get("crate_name").is_none());
    assert_eq!(v["channel_origin"], "spec");
    assert_eq!(v["no_default_features"], true);
}

#[test]
fn plan_sbom_command_round_trips() {
    assert_eq!(
        round_trip(&PlanSbomCommand { timeout_seconds: 7 }),
        json!({"timeout_seconds": 7})
    );
}

#[test]
fn plan_leg_build_round_trips_and_omits_absent_toolchain() {
    let v = round_trip(&PlanLegBuild {
        runner: vec!["r".to_string()],
        toolchain: None,
    });
    assert_eq!(v, json!({"runner": ["r"]}));
    let v = round_trip(&PlanLegBuild {
        runner: vec!["r".to_string()],
        toolchain: Some(toolchain()),
    });
    assert_eq!(v["toolchain"]["project"], "ocx.toml");
}

#[test]
fn version_entry_with_build_cargo_and_sbom_command_round_trips() {
    let v = round_trip(&full_entry());
    assert_eq!(v["build"]["timeout_seconds"], 3600);
    assert_eq!(v["cargo"]["crate"], "ripgrep");
    assert_eq!(v["sbom_command"]["timeout_seconds"], 120);
}

#[test]
fn leg_with_build_and_container_toolchain_round_trips() {
    let v = round_trip(&full_leg());
    assert_eq!(v["build"]["runner"], json!(["big", "linux"]));
    assert_eq!(v["containers"][0]["toolchain"]["groups"], json!(["build"]));
}

#[test]
fn plan_without_build_serialises_none_of_the_v5_keys() {
    let plain = serde_json::to_value(entry("1.0.0", &["linux/amd64"], PlanVersionKind::New)).unwrap();
    for key in ["build", "cargo", "sbom_command"] {
        assert!(plain.get(key).is_none(), "entry must omit {key}");
    }

    let leg = PlanLeg {
        build: None,
        containers: vec![PlanContainer {
            toolchain: None,
            ..full_leg().containers.remove(0)
        }],
        ..full_leg()
    };
    let leg = serde_json::to_value(leg).unwrap();
    assert!(leg.get("build").is_none());
    assert!(leg["containers"][0].get("toolchain").is_none());
}

#[test]
fn v4_plan_json_parses_and_reserialises_unchanged() {
    // A plan written before v5: no build keys anywhere.
    let v4 = json!({
        "version": "1.0.0",
        "platforms": ["linux/amd64"],
        "kind": "new",
        "source_version": "1.0.0",
        "assets": [],
    });
    let parsed: PlanVersionEntry = serde_json::from_value(v4).unwrap();
    assert!(parsed.build.is_none() && parsed.cargo.is_none() && parsed.sbom_command.is_none());
    let out = serde_json::to_value(&parsed).unwrap();
    for key in ["build", "cargo", "sbom_command"] {
        assert!(out.get(key).is_none(), "{key}");
    }
}

#[test]
fn unknown_fields_are_ignored_at_every_level() {
    let report = PlanReport {
        schema_version: PLAN_SCHEMA_VERSION,
        has_new: true,
        has_drift: false,
        versions: vec![full_entry()],
        target: "ocx.sh/x".to_string(),
        ocx_mirror_rev: None,
        legs: BTreeMap::from([("linux/amd64".to_string(), full_leg())]),
        versions_resolved: Default::default(),
    };
    let mut value = serde_json::to_value(&report).unwrap();
    let injected = json!("future");
    value["z_top"] = injected.clone();
    let v = &mut value["versions"][0];
    v["z_entry"] = injected.clone();
    v["build"]["z_build"] = injected.clone();
    v["cargo"]["z_cargo"] = injected.clone();
    v["sbom_command"]["z_sbom"] = injected.clone();
    let leg = &mut value["legs"]["linux/amd64"];
    leg["z_leg"] = injected.clone();
    leg["build"]["z_leg_build"] = injected.clone();
    leg["containers"][0]["z_container"] = injected;

    let parsed: PlanReport = serde_json::from_value(value).expect("unknown fields must be ignored");
    assert_eq!(
        serde_json::to_value(&parsed).unwrap(),
        serde_json::to_value(&report).unwrap()
    );
}
