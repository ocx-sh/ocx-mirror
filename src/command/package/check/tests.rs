// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use clap::Parser;

use super::Check;
use crate::error::MirrorError;

#[derive(Parser)]
struct Wrapper {
    #[clap(flatten)]
    check: Check,
}

const COMMAND_BUILD_SPEC: &str = r#"
name: tool
target: {registry: "127.0.0.1:1", repository: tool}
source: {type: github_release, owner: o, repo: r, tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"}
assets: {linux/amd64: ["^tool-.*\\.tar\\.gz$"]}
build: {command: [./b.sh]}
tests: [{name: v, command: tool --version}]
platforms:
  linux/amd64: {runner: ubuntu-24.04}
"#;

fn write_spec(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let spec = dir.path().join("mirror.yml");
    std::fs::write(&spec, COMMAND_BUILD_SPEC).unwrap();
    spec
}

fn printer() -> ocx_console::DataInterface {
    ocx_console::DataInterface::new(ocx_console::Printer::new(false, false))
}

/// A command build has no sync path, so `check` must plan it like a cargo
/// spec. The target registry is unreachable, so reaching the planner shows up
/// as the target-registry failure of the plan, never as the 64 usage refusal
/// `sync` would raise nor any other error.
#[tokio::test]
async fn check_plans_a_command_build_spec_instead_of_refusing_it() {
    let dir = tempfile::tempdir().unwrap();
    let spec = write_spec(&dir);
    let wrapper = Wrapper::parse_from(["check", spec.to_str().unwrap()]);

    let err = wrapper.check.execute(&printer()).await.unwrap_err();

    assert!(
        matches!(err, MirrorError::TargetError(_)),
        "planner not reached: {err:?}"
    );
}

/// The plan takes no version selection: `--version` / `--latest` on a build
/// spec are refused with 64 naming them, not silently ignored.
#[tokio::test]
async fn check_refuses_version_selection_on_a_build_spec() {
    let dir = tempfile::tempdir().unwrap();
    let spec = write_spec(&dir);
    for flag in [["--version", "1.0.0"], ["--latest", ""]] {
        let mut argv = vec!["check", spec.to_str().unwrap(), flag[0]];
        if !flag[1].is_empty() {
            argv.push(flag[1]);
        }
        let wrapper = Wrapper::parse_from(argv);

        let err = wrapper.check.execute(&printer()).await.unwrap_err();

        assert!(
            matches!(&err, MirrorError::SpecUsageError(m) if m.contains("--version")),
            "{flag:?}: {err:?}"
        );
    }
}
