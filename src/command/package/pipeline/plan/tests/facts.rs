// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `sbom_command` (v4 prerequisite), the empty-tests refusal and the v5 build
//! facts (adr_build_legs.md C3 rules 8, L13, BC3, L4).

use serde_json::json;

use super::super::*;
use super::support::*;

const BASE: &str = r#"
name: t
target: {registry: ocx.sh, repository: t}
source: {type: github_release, owner: o, repo: r, tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"}
assets: {linux/amd64: ["x"]}
asset_type: {type: binary, name: t}
tests: [{name: v, command: t --version}]
platforms:
  linux/amd64:
    runner: ubuntu-latest
"#;

fn spec(extra: &str) -> MirrorSpec {
    serde_yaml_ng::from_str(&format!("{BASE}{extra}")).unwrap()
}

fn entries() -> Vec<PlanVersionEntry> {
    vec![
        entry("1.0.0", &["linux/amd64"], PlanVersionKind::New),
        entry("0.9.0", &["linux/amd64"], PlanVersionKind::MetadataDrift),
    ]
}

#[test]
fn c3_rule_8_sbom_command_on_non_drift_entries_only() {
    let s = spec("sbom:\n  command: [gen]\n  timeout_seconds: 900\n");
    let mut e = entries();
    stamp_entry_facts(&s, &mut e);
    assert_eq!(
        serde_json::to_value(&e[0].sbom_command).unwrap(),
        json!({"timeout_seconds": 900})
    );
    assert!(e[1].sbom_command.is_none());
}

#[test]
fn c3_rule_8_absent_without_sbom_command() {
    let s = spec("sbom:\n  assets: {default: [\"x.sbom\"]}\n");
    let mut e = entries();
    stamp_entry_facts(&s, &mut e);
    assert!(e.iter().all(|e| e.sbom_command.is_none()));
}

#[test]
fn empty_effective_tests_are_refused_with_65() {
    let mut s = spec("");
    s.tests = None;
    let err = refuse_empty_tests(&s).unwrap_err();
    assert_eq!(err.kind_exit_code() as u8, 65);
    let mut s = spec("");
    s.platforms.as_mut().unwrap().get_mut("linux/amd64").unwrap().tests = Some(vec![]);
    assert!(refuse_empty_tests(&s).is_err());
    assert!(refuse_empty_tests(&spec("")).is_ok());
}

#[test]
fn c3_archive_spec_has_no_build_anywhere() {
    let s = spec("");
    let mut e = entries();
    stamp_entry_facts(&s, &mut e);
    assert!(e.iter().all(|e| e.build.is_none()));
    assert!(build_legs(&s).values().all(|l| l.build.is_none()));
}

const COMMAND_BUILD: &str = "build:\n  command: [make]\n  timeout_seconds: 120\n";

#[test]
fn c3_command_kind_entries_get_build_never_drift() {
    let s = spec(COMMAND_BUILD);
    let mut e = entries();
    stamp_entry_facts(&s, &mut e);
    assert_eq!(
        serde_json::to_value(&e[0].build).unwrap(),
        json!({"timeout_seconds": 120})
    );
    assert!(e[1].build.is_none());
}

#[test]
fn c3_l13_leg_build_runner_written_even_when_equal() {
    let s = spec(COMMAND_BUILD);
    let leg = &build_legs(&s)["linux/amd64"];
    assert_eq!(leg.build.as_ref().unwrap().runner, vec!["ubuntu-latest"]);
    let s = spec("build:\n  command: [make]\n  runner: [big, linux]\n");
    let leg = &build_legs(&s)["linux/amd64"];
    assert_eq!(leg.runner, vec!["ubuntu-latest"]);
    assert_eq!(leg.build.as_ref().unwrap().runner, vec!["big", "linux"]);
}

#[test]
fn c3_bc3_l4_toolchain_requires_and_leg_toolchain() {
    let s = spec("build:\n  command: [make]\n  toolchain: {project: ocx.toml, groups: [build]}\n");
    let mut e = entries();
    stamp_entry_facts(&s, &mut e);
    assert_eq!(e[0].build.as_ref().unwrap().requires, vec!["toolchain"]);
    let tc = build_legs(&s)["linux/amd64"].build.clone().unwrap().toolchain.unwrap();
    assert_eq!(
        (tc.project.as_str(), tc.groups),
        ("ocx.toml", vec!["build".to_string()])
    );
    // No toolchain: no requires, no leg toolchain.
    let s = spec(COMMAND_BUILD);
    let mut e = entries();
    stamp_entry_facts(&s, &mut e);
    assert!(e[0].build.as_ref().unwrap().requires.is_empty());
    assert!(
        build_legs(&s)["linux/amd64"]
            .build
            .as_ref()
            .unwrap()
            .toolchain
            .is_none()
    );
}

#[test]
fn c3_native_container_carries_platform_toolchain() {
    let s: MirrorSpec = serde_yaml_ng::from_str(&BASE.replace(
        "    runner: ubuntu-latest",
        "    runner: ubuntu-latest\n    toolchain: {project: ocx.toml}",
    ))
    .unwrap();
    let tc = build_legs(&s)["linux/amd64"].containers[0].toolchain.clone().unwrap();
    assert_eq!(tc.project, "ocx.toml");
}

#[test]
fn d13_unknown_toolchain_fields_are_ignored() {
    let leg: PlanLegBuild = serde_json::from_value(json!({
        "runner": ["r"],
        "toolchain": {"project": "ocx.toml", "groups": ["g"], "future": 1}
    }))
    .unwrap();
    assert_eq!(leg.toolchain.unwrap().project, "ocx.toml");
    let c: PlanContainer = serde_json::from_value(json!({
        "id": "_native_", "shell": "bash", "toolchain": {"project": "p", "z": true}
    }))
    .unwrap();
    assert_eq!(c.toolchain.unwrap().project, "p");
}

const PYTHON_BLOCK: &str = r#"
target: {registry: ocx.sh, repository: t}
python: {version: "3.13.1", abi: cp313, interpreter_package: "ocx.sh/python/cpython:3.13.1"}
wheels: {linux/amd64: ~}
platforms: {linux/amd64: {runner: ubuntu-latest}}
"#;

fn env_spec(source_type: &str, extra: &str) -> MirrorSpec {
    let source = if source_type == "pylock" {
        "source: {type: pylock, path: pylock.toml}"
    } else {
        "source: {type: pypi}"
    };
    serde_yaml_ng::from_str(&format!("name: t\n{source}\n{PYTHON_BLOCK}{extra}")).unwrap()
}

fn cargo_spec(extra: &str) -> MirrorSpec {
    let yaml = format!(
        "name: t\ntarget: {{registry: ocx.sh, repository: t}}\nsource: {{type: cargo}}\ntests: [{{name: v, command: t --version}}]\nplatforms: {{linux/amd64: {{runner: ubuntu-latest}}}}\n{extra}"
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn env_source_entries_never_carry_a_build_marker() {
    for source_type in ["pylock", "pypi"] {
        let s = env_spec(source_type, "");
        let mut e = entries();
        stamp_entry_facts(&s, &mut e);
        assert!(e.iter().all(|e| e.build.is_none()), "{source_type}");
    }
}

#[test]
fn sbom_command_is_stamped_on_non_drift_entries_for_every_build_kind() {
    const SBOM: &str = "sbom:\n  command: [gen]\n  timeout_seconds: 900\n";
    let specs = [
        ("cargo", cargo_spec(SBOM)),
        ("command", spec(&format!("{COMMAND_BUILD}{SBOM}"))),
    ];
    for (kind, s) in specs {
        let mut e = entries();
        stamp_entry_facts(&s, &mut e);
        assert_eq!(
            serde_json::to_value(&e[0].sbom_command).unwrap(),
            json!({"timeout_seconds": 900}),
            "{kind}"
        );
        assert!(e[1].sbom_command.is_none(), "{kind}: drift entry");
    }
}

#[test]
fn sbom_command_is_absent_for_every_build_kind_without_sbom_command() {
    for (kind, s) in [("cargo", cargo_spec("")), ("command", spec(COMMAND_BUILD))] {
        let mut e = entries();
        stamp_entry_facts(&s, &mut e);
        assert!(e.iter().all(|e| e.sbom_command.is_none()), "{kind}");
    }
}
