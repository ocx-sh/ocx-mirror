// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `build:` validation that needs a passing case (`adr_build_legs.md` BC1, L2-L4,
//! "With a build"). The refusals live as fixtures under
//! `tests/fixtures/invalid/build_*.yml`.

use super::super::*;
use std::path::Path;

/// The zstd spec: a command build cross-built on one host, tested natively.
const ZSTD: &str = r#"name: zstd
target: { registry: ocx.sh, repository: zstd }
source:
  type: github_release
  owner: facebook
  repo: zstd
  tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"
assets:
  linux/amd64:   &src ['^zstd-[0-9.]+\.tar\.gz$']
  darwin/arm64:  *src
  windows/amd64: *src
asset_type: { type: archive, strip_components: 1 }
build:
  command: [uv, run, recipes/zstd.py]
  runner: ubuntu-24.04
  toolchain: { project: ocx.toml, groups: [build] }
  timeout_seconds: 1800
platforms:
  linux/amd64:   { runner: ubuntu-24.04 }
  darwin/arm64:  { runner: macos-15 }
  windows/amd64: { runner: windows-2025 }
tests: [{ name: version, command: zstd --version }]
"#;

fn errors(yaml: &str) -> Vec<String> {
    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    spec.validate(Path::new("mirror.yml"))
}

#[test]
fn the_zstd_command_build_spec_is_valid() {
    let errors = errors(ZSTD);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn timeout_bounds_are_inclusive() {
    for seconds in [60, 21600] {
        let yaml = ZSTD.replace("timeout_seconds: 1800", &format!("timeout_seconds: {seconds}"));
        assert!(errors(&yaml).is_empty(), "{seconds}");
    }
}

#[test]
fn a_per_platform_override_with_its_own_command_is_valid() {
    let yaml = ZSTD.replace(
        "windows/amd64: { runner: windows-2025 }",
        "windows/amd64: { runner: windows-2025, build: { command: [pwsh, build.ps1], runner: [windows-2025], toolchain: { project: win.toml } } }",
    );
    let errors = errors(&yaml);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_platform_command_alone_makes_a_command_build_so_platforms_rules_apply() {
    let yaml = ZSTD
        .replace("  command: [uv, run, recipes/zstd.py]\n", "")
        .replace("tests: [{ name: version, command: zstd --version }]\n", "")
        .replace(
            "linux/amd64:   { runner: ubuntu-24.04 }\n  darwin",
            "linux/amd64:   { runner: ubuntu-24.04, build: { command: [x] } }\n  darwin",
        );
    let errors = errors(&yaml);
    assert!(
        errors.iter().any(|e| e.contains("a build needs a non-empty test list")),
        "{errors:?}"
    );
}

#[test]
fn a_build_block_without_a_command_on_an_archive_source_fails_closed() {
    let yaml = ZSTD
        .replace("  command: [uv, run, recipes/zstd.py]\n", "")
        .replace("tests: [{ name: version, command: zstd --version }]\n", "");
    let errors = errors(&yaml);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("build.command: required for a build on an archive source")),
        "{errors:?}"
    );
}

#[test]
fn a_command_build_needs_a_command_on_every_platform_key() {
    let yaml = ZSTD.replace("  command: [uv, run, recipes/zstd.py]\n", "").replace(
        "linux/amd64:   { runner: ubuntu-24.04 }\n  darwin",
        "linux/amd64:   { runner: ubuntu-24.04, build: { command: [x] } }\n  darwin",
    );
    let errors = errors(&yaml);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("platforms.darwin/arm64.build.command")),
        "{errors:?}"
    );
}
