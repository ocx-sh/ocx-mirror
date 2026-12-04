// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `legs.<p>.containers[].toolchain` must equal the `ocx_project` / `ocx_groups`
//! the rendered matrix gives the same native leg (`build_matrix`), so a
//! non-GitHub renderer loads the project the GitHub one does.

use super::super::*;
use crate::command::package::pipeline::generate::ci::matrix::{build_matrix, render_matrix_entries};

const SPEC: &str = r#"
name: t
target: {registry: ocx.sh, repository: t}
source: {type: github_release, owner: o, repo: r, tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"}
assets: {linux/amd64: ["x"], darwin/arm64: ["y"]}
asset_type: {type: binary, name: t}
tests: [{name: v, command: t --version}]
platforms:
  linux/amd64:
    runner: ubuntu-latest
    toolchain: {project: ocx.toml, groups: [a, b]}
  darwin/arm64:
    runner: macos-latest
"#;

#[test]
fn native_container_toolchain_matches_the_rendered_matrix() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(SPEC).unwrap();
    let rendered: serde_yaml_ng::Value = serde_yaml_ng::from_str(&render_matrix_entries(&build_matrix(&spec))).unwrap();
    let rendered = rendered.as_sequence().expect("matrix entries").clone();
    let legs = build_legs(&spec);
    assert_eq!(rendered.len(), legs.len());
    for entry in rendered {
        let key = entry["platform"].as_str().unwrap();
        let plan = legs[key].containers[0].toolchain.as_ref();
        assert_eq!(
            entry["ocx_project"].as_str(),
            plan.map(|t| t.project.as_str()),
            "{key} project"
        );
        assert_eq!(
            entry["ocx_groups"].as_str().map(str::to_owned),
            plan.map(|t| t.groups_input()),
            "{key} groups"
        );
    }
    assert!(legs["linux/amd64"].containers[0].toolchain.is_some());
    assert!(legs["darwin/arm64"].containers[0].toolchain.is_none());
}
