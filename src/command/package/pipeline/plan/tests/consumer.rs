// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `check_plan_for_consumer` (`adr_build_legs.md` C3 § Evolution; `adr_cargo_source_kind.md` C3).

use super::super::*;
use super::support::*;

const ARCHIVE: &str = r#"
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

const CARGO: &str = r#"
name: t
target: {registry: ocx.sh, repository: t}
source: {type: cargo}
tests: [{name: v, command: t --version}]
platforms:
  linux/amd64:
    runner: ubuntu-latest
"#;

const COMMAND: &str = r#"
name: t
target: {registry: ocx.sh, repository: t}
source: {type: github_release, owner: o, repo: r, tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"}
assets: {linux/amd64: ["x"]}
asset_type: {type: archive}
build: {command: [./b.sh]}
tests: [{name: v, command: t --version}]
platforms:
  linux/amd64:
    runner: ubuntu-latest
"#;

fn spec(yaml: &str) -> MirrorSpec {
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn plan(versions: Vec<PlanVersionEntry>) -> PlanReport {
    PlanReport {
        schema_version: PLAN_SCHEMA_VERSION,
        has_new: true,
        has_drift: false,
        versions,
        target: "ocx.sh/t".to_string(),
        ocx_mirror_rev: None,
        legs: BTreeMap::new(),
        versions_resolved: Default::default(),
    }
}

fn one() -> PlanVersionEntry {
    entry("1.0.0", &["linux/amd64"], PlanVersionKind::New)
}

fn with_requires(requires: &[&str]) -> PlanVersionEntry {
    PlanVersionEntry {
        build: Some(PlanVersionBuild {
            timeout_seconds: 60,
            requires: requires.iter().map(|r| r.to_string()).collect(),
        }),
        ..one()
    }
}

fn cargo() -> PlanCargo {
    PlanCargo {
        crate_name: "ripgrep".to_string(),
        version: "14.1.0".to_string(),
        index: "https://index.crates.io/".to_string(),
        channel: "1.89.0".to_string(),
        channel_origin: "spec".to_string(),
        features: vec![],
        no_default_features: false,
        bins: vec!["rg".to_string()],
    }
}

fn refused(r: Result<(), MirrorError>) -> String {
    match r {
        Err(e @ MirrorError::PlanError(_)) => e.to_string(),
        other => panic!("expected PlanError, got {other:?}"),
    }
}

#[test]
fn c3_unknown_requires_value_is_refused() {
    let msg = refused(check_plan_for_consumer(
        &plan(vec![with_requires(&["x"])]),
        &spec(ARCHIVE),
    ));
    assert!(msg.contains("'x'"), "{msg}");
}

#[test]
fn c3_requires_toolchain_is_accepted() {
    check_plan_for_consumer(&plan(vec![with_requires(&["toolchain"])]), &spec(ARCHIVE)).unwrap();
}

#[test]
fn c3_unknown_fields_are_ignored() {
    let mut v = serde_json::to_value(plan(vec![with_requires(&["toolchain"])])).unwrap();
    v["future"] = serde_json::json!(1);
    v["versions"][0]["future"] = serde_json::json!({"a": 1});
    v["versions"][0]["build"]["future"] = serde_json::json!(true);
    let parsed: PlanReport = serde_json::from_value(v).unwrap();
    check_plan_for_consumer(&parsed, &spec(ARCHIVE)).unwrap();
}

#[test]
fn c3_path_unsafe_version_is_refused() {
    for bad in ["../x", "", "-1", "a/b"] {
        let mut e = one();
        e.version = bad.to_string();
        refused(check_plan_for_consumer(&plan(vec![e]), &spec(ARCHIVE)));
    }
}

#[test]
fn c3_unknown_platform_is_refused() {
    let e = entry("1.0.0", &["linux/arm64"], PlanVersionKind::New);
    refused(check_plan_for_consumer(&plan(vec![e]), &spec(ARCHIVE)));
    let mut p = plan(vec![one()]);
    p.legs.insert("../evil".to_string(), PlanLeg::default());
    refused(check_plan_for_consumer(&p, &spec(ARCHIVE)));
}

#[test]
fn c3_v4_archive_plan_is_accepted() {
    let v4 = serde_json::json!({
        "schema_version": 4, "has_new": true, "target": "ocx.sh/t", "ocx_mirror_rev": null,
        "versions": [{"version": "1.0.0", "platforms": ["linux/amd64"], "kind": "new",
                      "source_version": "1.0.0", "assets": []}],
    });
    let parsed: PlanReport = serde_json::from_value(v4).unwrap();
    check_plan_for_consumer(&parsed, &spec(ARCHIVE)).unwrap();
}

#[test]
fn c3_cargo_spec_with_plan_missing_cargo_is_refused() {
    let msg = refused(check_plan_for_consumer(
        &plan(vec![with_requires(&["toolchain"])]),
        &spec(CARGO),
    ));
    assert!(msg.contains("regenerate: plan.json schema_version ≥ 5"), "{msg}");
}

#[test]
fn c3_cargo_spec_complete_entry_accepted_and_drift_exempt() {
    let full = PlanVersionEntry {
        cargo: Some(cargo()),
        ..with_requires(&["toolchain"])
    };
    let drift = entry("0.9.0", &["linux/amd64"], PlanVersionKind::MetadataDrift);
    let spec = spec(CARGO);
    let mut plan = plan(vec![full, drift]);
    plan.legs = build_legs(&spec);
    check_plan_for_consumer(&plan, &spec).unwrap();
}

#[test]
fn c3_bad_cargo_values_are_refused() {
    let mutations: [fn(&mut PlanCargo); 5] = [
        |c| c.crate_name = "../x".to_string(),
        |c| c.version = "not-semver".to_string(),
        |c| c.channel = "stable-x86_64-unknown-linux-gnu".to_string(),
        |c| c.bins = vec!["con".to_string()],
        |c| c.index = "http://index.example/".to_string(),
    ];
    for m in mutations {
        let mut c = cargo();
        m(&mut c);
        let e = PlanVersionEntry {
            cargo: Some(c),
            ..with_requires(&["toolchain"])
        };
        refused(check_plan_for_consumer(&plan(vec![e]), &spec(CARGO)));
    }
}

#[test]
fn c3_a_command_build_entry_without_build_is_refused() {
    let spec = spec(COMMAND);
    let mut plan = plan(vec![one()]);
    plan.legs = build_legs(&spec);
    let msg = refused(check_plan_for_consumer(&plan, &spec));
    assert!(msg.contains("regenerate: plan.json schema_version ≥ 5"), "{msg}");
}

#[test]
fn c3_a_build_plan_without_the_leg_build_host_is_refused() {
    for yaml in [COMMAND, CARGO] {
        let spec = spec(yaml);
        let entry = PlanVersionEntry {
            cargo: (yaml == CARGO).then(cargo),
            ..with_requires(&["toolchain"])
        };
        let mut plan = plan(vec![entry]);
        // The leg exists, but names no build host.
        plan.legs = build_legs(&spec);
        plan.legs.values_mut().for_each(|leg| leg.build = None);
        let msg = refused(check_plan_for_consumer(&plan, &spec));
        assert!(msg.contains("legs.linux/amd64.build"), "{msg}");
        // No leg at all.
        plan.legs.clear();
        refused(check_plan_for_consumer(&plan, &spec));
    }
}

#[test]
fn c3_a_complete_command_build_plan_is_accepted() {
    let spec = spec(COMMAND);
    let mut plan = plan(vec![with_requires(&["toolchain"])]);
    plan.legs = build_legs(&spec);
    check_plan_for_consumer(&plan, &spec).unwrap();
}
