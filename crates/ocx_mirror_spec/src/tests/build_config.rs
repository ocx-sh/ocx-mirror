// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `build:` / `cargo:` / `type: cargo` parse shapes, the kind table and the
//! command, toolchain and runner resolvers (adr_build_legs.md BC1, L3, L4, L13;
//! adr_cargo_source_kind.md C1).

use super::super::*;

const HEAD: &str = "name: tool\ntarget:\n  registry: ocx.sh\n  repository: tool\n";

fn parse(body: &str) -> MirrorSpec {
    serde_yaml_ng::from_str(&format!("{HEAD}{body}")).unwrap()
}

fn parse_err(body: &str) -> String {
    serde_yaml_ng::from_str::<MirrorSpec>(&format!("{HEAD}{body}"))
        .unwrap_err()
        .to_string()
}

const GITHUB: &str = "source:\n  type: github_release\n  owner: o\n  repo: r\n  tag_pattern: \"^v(?P<version>\\\\d+\\\\.\\\\d+\\\\.\\\\d+)$\"\nassets:\n  linux/amd64:\n    - \"x\"\n";
const URL_INDEX: &str =
    "source:\n  type: url_index\n  url: \"https://example.com/v.json\"\nassets:\n  linux/amd64:\n    - \"x\"\n";

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

// ── parse shapes ────────────────────────────────────────────────────────────

#[test]
fn cargo_source_parses_with_defaults_absent() {
    let spec = parse("source:\n  type: cargo\n");
    match spec.source {
        Source::Cargo {
            crate_name,
            index,
            url_rewrite,
        } => {
            assert!(crate_name.is_none() && index.is_none() && url_rewrite.is_none());
        }
        other => panic!("expected cargo source, got {other:?}"),
    }
}

#[test]
fn cargo_source_parses_crate_and_index() {
    let spec = parse("source:\n  type: cargo\n  crate: ripgrep\n  index: \"sparse+https://idx.example.com/\"\n");
    match spec.source {
        Source::Cargo { crate_name, index, .. } => {
            assert_eq!(crate_name.as_deref(), Some("ripgrep"));
            assert_eq!(index.as_deref(), Some("sparse+https://idx.example.com/"));
        }
        other => panic!("expected cargo source, got {other:?}"),
    }
}

#[test]
fn cargo_block_parses_every_field() {
    let spec = parse(
        "source:\n  type: cargo\ncargo:\n  channel: \"1.89.0\"\n  toolchain_file: rust-toolchain.toml\n  features: [a, b]\n  no_default_features: true\n  bins: [rg]\n",
    );
    let cargo = spec.cargo.unwrap();
    assert_eq!(cargo.channel.as_deref(), Some("1.89.0"));
    assert_eq!(cargo.toolchain_file.as_deref(), Some("rust-toolchain.toml"));
    assert_eq!(cargo.features, strs(&["a", "b"]));
    assert!(cargo.no_default_features);
    assert_eq!(cargo.bins, Some(strs(&["rg"])));
}

#[test]
fn cargo_block_defaults() {
    let spec = parse("source:\n  type: cargo\ncargo: {}\n");
    let cargo = spec.cargo.unwrap();
    assert!(cargo.channel.is_none() && cargo.toolchain_file.is_none());
    assert!(cargo.features.is_empty());
    assert!(!cargo.no_default_features);
    assert!(cargo.bins.is_none());
}

#[test]
fn cargo_block_refuses_unknown_field() {
    assert!(parse_err("source:\n  type: cargo\ncargo:\n  profile: release\n").contains("profile"));
}

#[test]
fn build_block_timeout_defaults_to_3600() {
    let spec = parse(&format!("{GITHUB}build:\n  command: [\"./build.sh\"]\n"));
    assert_eq!(spec.build.unwrap().timeout_seconds, 3600);
}

#[test]
fn build_block_parses_every_field() {
    let spec = parse(&format!(
        "{GITHUB}build:\n  command: [\"./build.sh\", \"--fast\"]\n  runner: [self-hosted, linux]\n  timeout_seconds: 90\n  toolchain:\n    project: ocx.toml\n    groups: [build]\n"
    ));
    let build = spec.build.unwrap();
    assert_eq!(build.command, Some(strs(&["./build.sh", "--fast"])));
    assert_eq!(build.runner, Some(strs(&["self-hosted", "linux"])));
    assert_eq!(build.timeout_seconds, 90);
    let toolchain = build.toolchain.unwrap();
    assert_eq!(toolchain.project, "ocx.toml");
    assert_eq!(toolchain.groups, strs(&["build"]));
}

#[test]
fn build_runner_accepts_a_single_label() {
    let spec = parse(&format!("{GITHUB}build:\n  runner: big\n"));
    assert_eq!(spec.build.unwrap().runner, Some(strs(&["big"])));
}

#[test]
fn build_block_refuses_unknown_field() {
    assert!(parse_err(&format!("{GITHUB}build:\n  shell: bash\n")).contains("shell"));
}

#[test]
fn platform_build_override_parses() {
    let spec = parse(&format!(
        "{GITHUB}platforms:\n  linux/amd64:\n    runner: ubuntu-latest\n    build:\n      command: [\"./p.sh\"]\n      runner: [big]\n      toolchain:\n        project: p.toml\n"
    ));
    let over = spec.platforms.unwrap()["linux/amd64"].build.clone().unwrap();
    assert_eq!(over.command, Some(strs(&["./p.sh"])));
    assert_eq!(over.runner, Some(strs(&["big"])));
    assert_eq!(over.toolchain.unwrap().project, "p.toml");
}

#[test]
fn platform_build_shell_is_refused_at_parse() {
    let err = parse_err(&format!(
        "{GITHUB}platforms:\n  linux/amd64:\n    runner: ubuntu-latest\n    build:\n      shell: bash\n"
    ));
    assert!(err.contains("shell"), "{err}");
}

#[test]
fn platform_build_override_has_no_timeout() {
    // timeout_seconds is top-level only.
    let err = parse_err(&format!(
        "{GITHUB}platforms:\n  linux/amd64:\n    runner: ubuntu-latest\n    build:\n      timeout_seconds: 5\n"
    ));
    assert!(err.contains("timeout_seconds"), "{err}");
}

// ── kind table ───────────────────────────────────────────────────────────

#[test]
fn kind_cargo_source_is_cargo() {
    assert_eq!(parse("source:\n  type: cargo\n").build_kind(), Some(BuildKind::Cargo));
}

#[test]
fn kind_github_release_with_top_level_command_is_command() {
    let spec = parse(&format!("{GITHUB}build:\n  command: [\"./b.sh\"]\n"));
    assert_eq!(spec.build_kind(), Some(BuildKind::Command));
}

#[test]
fn kind_url_index_with_only_platform_command_is_command() {
    let spec = parse(&format!(
        "{URL_INDEX}platforms:\n  linux/amd64:\n    runner: r\n    build:\n      command: [\"./b.sh\"]\n"
    ));
    assert_eq!(spec.build_kind(), Some(BuildKind::Command));
}

#[test]
fn kind_build_block_without_command_is_none() {
    let spec = parse(&format!("{GITHUB}build:\n  runner: big\n"));
    assert_eq!(spec.build_kind(), None);
}

#[test]
fn kind_no_build_is_none() {
    assert_eq!(parse(GITHUB).build_kind(), None);
    assert_eq!(parse(URL_INDEX).build_kind(), None);
}

// ── runner rungs ────────────────────────────────────────────────────────

fn runner_spec(top: Option<&str>, platform_build: Option<&str>) -> MirrorSpec {
    let top = top
        .map(|r| format!("build:\n  command: [\"b\"]\n  runner: {r}\n"))
        .unwrap_or_default();
    let pb = platform_build
        .map(|r| format!("    build:\n      runner: {r}\n"))
        .unwrap_or_default();
    parse(&format!(
        "{GITHUB}{top}platforms:\n  linux/amd64:\n    runner: [test, lane]\n{pb}"
    ))
}

#[test]
fn runner_rung1_platform_build_runner_wins() {
    let spec = runner_spec(Some("[top]"), Some("[plat, build]"));
    assert_eq!(
        spec.effective_build_runner("linux/amd64"),
        Some(&strs(&["plat", "build"])[..])
    );
}

#[test]
fn runner_rung2_top_level_build_runner() {
    let spec = runner_spec(Some("[top, lane]"), None);
    assert_eq!(
        spec.effective_build_runner("linux/amd64"),
        Some(&strs(&["top", "lane"])[..])
    );
}

#[test]
fn runner_rung3_platform_test_runner() {
    let spec = runner_spec(None, None);
    assert_eq!(
        spec.effective_build_runner("linux/amd64"),
        Some(&strs(&["test", "lane"])[..])
    );
}

#[test]
fn runner_label_sets_are_never_combined() {
    let spec = runner_spec(Some("[top]"), Some("[plat]"));
    assert_eq!(spec.effective_build_runner("linux/amd64"), Some(&strs(&["plat"])[..]));
}

#[test]
fn runner_unknown_platform_without_top_level_is_none() {
    let spec = runner_spec(None, None);
    assert_eq!(spec.effective_build_runner("darwin/arm64"), None);
}

// ── command / toolchain overrides ────────────────────────────────────────

fn override_spec() -> MirrorSpec {
    parse(&format!(
        "{GITHUB}build:\n  command: [\"top\", \"--a\"]\n  toolchain:\n    project: top.toml\n    groups: [g1, g2]\nplatforms:\n  linux/amd64:\n    runner: r\n    build:\n      command: [\"plat\"]\n      toolchain:\n        project: plat.toml\n  linux/arm64:\n    runner: r\n"
    ))
}

#[test]
fn command_override_replaces_top_level_whole() {
    let spec = override_spec();
    assert_eq!(spec.effective_build_command("linux/amd64"), Some(&strs(&["plat"])[..]));
}

#[test]
fn command_falls_back_to_top_level() {
    let spec = override_spec();
    assert_eq!(
        spec.effective_build_command("linux/arm64"),
        Some(&strs(&["top", "--a"])[..])
    );
    assert_eq!(
        spec.effective_build_command("darwin/arm64"),
        Some(&strs(&["top", "--a"])[..])
    );
}

#[test]
fn toolchain_override_is_not_merged_with_top_level() {
    let spec = override_spec();
    let tc = spec.effective_build_toolchain("linux/amd64").unwrap();
    assert_eq!(tc.project, "plat.toml");
    assert!(tc.groups.is_empty(), "groups must not be inherited from the top level");
}

#[test]
fn toolchain_falls_back_to_top_level() {
    let spec = override_spec();
    let tc = spec.effective_build_toolchain("linux/arm64").unwrap();
    assert_eq!(tc.project, "top.toml");
    assert_eq!(tc.groups, strs(&["g1", "g2"]));
}

#[test]
fn platform_override_without_command_keeps_top_level_command() {
    let spec = parse(&format!(
        "{GITHUB}build:\n  command: [\"top\"]\nplatforms:\n  linux/amd64:\n    runner: r\n    build:\n      runner: [x]\n"
    ));
    assert_eq!(spec.effective_build_command("linux/amd64"), Some(&strs(&["top"])[..]));
}
