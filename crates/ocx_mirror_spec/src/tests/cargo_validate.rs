// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `source.type: cargo` and `cargo:` validation that needs files on disk or a
//! passing case (`adr_cargo_source_kind.md` C1, C1 pass 6, C8). The one-file
//! refusals live as fixtures under `tests/fixtures/invalid/cargo_*.yml`.

use super::super::*;
use std::path::Path;

const VALID: &str = "name: tool\ntarget:\n  registry: ocx.sh\n  repository: tool\nsource:\n  type: cargo\nplatforms:\n  linux/amd64+libc.musl:\n    runner: ubuntu-24.04\n  darwin/arm64:\n    runner: macos-15\ntests:\n  - name: version\n    command: tool --version\n";

fn errors_in(dir: &Path, yaml: &str) -> Vec<String> {
    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    spec.validate(&dir.join("mirror.yml"))
}

fn with_toolchain_file(content: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("rust-toolchain.toml"), content).unwrap();
    errors_in(
        dir.path(),
        &format!("{VALID}cargo:\n  toolchain_file: rust-toolchain.toml\n"),
    )
}

fn assert_one(errors: &[String], needle: &str) {
    assert!(
        errors.iter().any(|e| e.contains(needle)),
        "expected an error containing {needle:?}, got {errors:?}"
    );
}

#[test]
fn a_complete_cargo_spec_is_valid() {
    let yaml = format!(
        "{VALID}cargo:\n  channel: \"1.89.0\"\n  features: [a, dep/feat]\n  bins: [tool]\nbuild:\n  runner: big\n  timeout_seconds: 60\n"
    );
    let errors = errors_in(Path::new("."), &yaml);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn the_cargo_block_is_optional() {
    assert!(errors_in(Path::new("."), VALID).is_empty());
}

#[test]
fn a_valid_toolchain_file_passes_and_other_fields_are_ignored() {
    let errors = with_toolchain_file(
        "[toolchain]\nchannel = \"nightly-2026-01-02\"\ntargets = [\"wasm32-unknown-unknown\"]\ncomponents = [\"clippy\"]\nprofile = \"minimal\"\n",
    );
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn toolchain_file_not_toml_is_refused() {
    assert_one(&with_toolchain_file("[toolchain\nchannel ="), "not valid TOML");
}

#[test]
fn toolchain_file_without_channel_is_refused() {
    assert_one(
        &with_toolchain_file("[toolchain]\nprofile = \"minimal\"\n"),
        "no [toolchain] channel",
    );
}

#[test]
fn toolchain_file_without_toolchain_table_is_refused() {
    assert_one(&with_toolchain_file("channel = \"stable\"\n"), "no [toolchain] table");
}

#[test]
fn toolchain_file_with_path_toolchain_is_refused() {
    assert_one(
        &with_toolchain_file("[toolchain]\nchannel = \"stable\"\npath = \"/opt/rust\"\n"),
        "[toolchain] path",
    );
}

#[test]
fn toolchain_file_with_host_qualified_channel_is_refused() {
    assert_one(
        &with_toolchain_file("[toolchain]\nchannel = \"stable-x86_64-unknown-linux-gnu\"\n"),
        "[toolchain] channel",
    );
}

#[test]
fn toolchain_file_absolute_path_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let errors = errors_in(
        dir.path(),
        &format!("{VALID}cargo:\n  toolchain_file: /etc/rust-toolchain.toml\n"),
    );
    assert_one(&errors, "inside the spec directory");
}

#[cfg(unix)]
#[test]
fn toolchain_file_symlink_out_of_the_spec_dir_is_refused() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("t.toml"), "[toolchain]\nchannel = \"stable\"\n").unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path().join("t.toml"), dir.path().join("link.toml")).unwrap();
    let errors = errors_in(dir.path(), &format!("{VALID}cargo:\n  toolchain_file: link.toml\n"));
    assert_one(&errors, "outside the spec directory");
}

#[test]
fn the_default_crate_name_is_checked_when_source_crate_is_absent() {
    let yaml = VALID.replacen("name: tool", "name: con", 1);
    assert_one(&errors_in(Path::new("."), &yaml), "default source.crate");
}

#[test]
fn an_explicit_crate_name_replaces_the_name_check() {
    let yaml = VALID.replacen("name: tool", "name: 1-not-a-crate", 1).replacen(
        "type: cargo\n",
        "type: cargo\n  crate: ripgrep\n",
        1,
    );
    assert!(errors_in(Path::new("."), &yaml).is_empty());
}

#[test]
fn url_rewrite_is_accepted_on_a_cargo_source() {
    let yaml = VALID.replacen(
        "type: cargo\n",
        "type: cargo\n  url_rewrite: { from: \"https://static.crates.io/\", to: \"https://mirror.example.com/\" }\n",
        1,
    );
    assert!(errors_in(Path::new("."), &yaml).is_empty());
}

#[test]
fn a_cargo_block_on_a_pypi_source_names_the_source_type() {
    let yaml = "name: t\ntarget:\n  registry: ocx.sh\n  repository: t\nsource:\n  type: pypi\ncargo: {}\n";
    assert_one(&errors_in(Path::new("."), yaml), "source.type is 'pypi'");
}

#[test]
fn every_triple_keyed_platform_of_the_table_is_accepted() {
    for key in [
        "linux/amd64",
        "linux/arm64+libc.glibc",
        "linux/arm64+libc.musl",
        "darwin/amd64",
        "windows/arm64",
    ] {
        let yaml = VALID
            .replacen("linux/amd64+libc.musl", key, 1)
            .replacen("tests:", "libc_lint: false\ntests:", 1);
        assert!(errors_in(Path::new("."), &yaml).is_empty(), "{key}");
    }
}

#[test]
fn a_bare_linux_key_with_the_libc_lint_on_is_refused() {
    let yaml = VALID.replacen("linux/amd64+libc.musl", "linux/amd64", 1);
    let errors = errors_in(Path::new("."), &yaml);
    assert_one(&errors, "'linux/amd64'");
    assert_one(&errors, "+libc.glibc");
    assert_one(&errors, "+libc.musl");
    assert_one(&errors, "libc_lint: false");
}

#[test]
fn a_bare_linux_key_is_accepted_with_the_libc_lint_off() {
    let yaml =
        VALID
            .replacen("linux/amd64+libc.musl", "linux/arm64", 1)
            .replacen("tests:", "libc_lint: false\ntests:", 1);
    assert!(errors_in(Path::new("."), &yaml).is_empty());
}

#[test]
fn libc_suffixed_linux_keys_pass_with_the_libc_lint_on() {
    for key in ["linux/amd64+libc.glibc", "linux/arm64+libc.musl"] {
        let yaml = VALID.replacen("linux/amd64+libc.musl", key, 1);
        assert!(errors_in(Path::new("."), &yaml).is_empty(), "{key}");
    }
}

#[test]
fn darwin_and_windows_keys_are_unaffected_by_the_libc_rule() {
    let yaml = VALID.replacen("linux/amd64+libc.musl", "windows/amd64", 1);
    assert!(errors_in(Path::new("."), &yaml).is_empty());
}
