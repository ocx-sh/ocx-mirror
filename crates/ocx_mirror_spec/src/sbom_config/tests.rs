// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::path::Path;

use crate::{MirrorSpec, load_spec};

const BASE: &str = r#"
name: test
target:
  registry: ocx.sh
  repository: test
source:
  type: github_release
  owner: test
  repo: test
  tag_pattern: "^v(?P<version>\\d+)$"
assets:
  linux/amd64:
    - "test\\.tar\\.gz"
"#;

const SIGN: &str = "sign:\n  keyless: {}\n";

fn errors_of(extra: &str) -> Vec<String> {
    let spec: MirrorSpec = serde_yaml_ng::from_str(&format!("{BASE}{extra}")).expect("parses");
    spec.validate(Path::new("mirror.yml"))
}

#[test]
fn spec_without_sbom_has_no_sbom_errors() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(BASE).unwrap();
    assert!(spec.sbom.is_none());
    assert!(spec.validate(Path::new("mirror.yml")).is_empty());
}

#[test]
fn empty_block_is_valid_with_defaults() {
    let spec: MirrorSpec = serde_yaml_ng::from_str(&format!("{BASE}{SIGN}sbom: {{}}\n")).unwrap();
    let sbom = spec.sbom.as_ref().expect("sbom present");
    assert_eq!(sbom.timeout_seconds, 600);
    assert!(sbom.assets.is_none() && sbom.command.is_none());
    assert_eq!(spec.validate(Path::new("mirror.yml")), Vec::<String>::new());
}

#[test]
fn full_block_is_valid() {
    let yaml = format!(
        "{SIGN}sbom:\n  assets:\n    default: [\"tool-.*\\\\.cdx\\\\.json\"]\n    platforms:\n      windows/amd64: [\"tool-.*-windows\\\\.spdx\\\\.json\"]\n  command: [uvx, tool]\n  timeout_seconds: 3600\n"
    );
    assert_eq!(errors_of(&yaml), Vec::<String>::new());
}

#[test]
fn unknown_key_is_refused() {
    let r = serde_yaml_ng::from_str::<MirrorSpec>(&format!("{BASE}{SIGN}sbom:\n  bogus: 1\n"));
    assert!(r.is_err());
}

#[test]
fn missing_sign_is_refused() {
    let errors = errors_of("sbom: {}\n");
    assert!(
        errors.iter().any(|e| e.starts_with("sbom: needs a sign: block")),
        "{errors:?}"
    );
}

#[test]
fn empty_command_is_refused() {
    let errors = errors_of(&format!("{SIGN}sbom:\n  command: []\n"));
    assert!(errors.iter().any(|e| e.starts_with("sbom.command")), "{errors:?}");
}

#[test]
fn bad_regex_is_refused_in_default_and_platform() {
    let errors = errors_of(&format!(
        "{SIGN}sbom:\n  assets:\n    default: [\"(\"]\n    platforms:\n      linux/amd64: [\"[\"]\n"
    ));
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("sbom.assets.default: invalid regex")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("sbom.assets.platforms.linux/amd64: invalid regex")),
        "{errors:?}"
    );
}

#[test]
fn unsupported_platform_key_is_refused() {
    let errors = errors_of(&format!(
        "{SIGN}sbom:\n  assets:\n    platforms:\n      totally/bogus: [\"x\"]\n"
    ));
    assert!(
        errors
            .iter()
            .any(|e| e.contains("'totally/bogus' is not a supported platform")),
        "{errors:?}"
    );
}

#[test]
fn timeout_bounds() {
    for bad in [0, 3601] {
        let errors = errors_of(&format!("{SIGN}sbom:\n  timeout_seconds: {bad}\n"));
        assert!(
            errors.iter().any(|e| e.starts_with("sbom.timeout_seconds")),
            "{bad}: {errors:?}"
        );
    }
    for ok in [1, 3600] {
        assert!(errors_of(&format!("{SIGN}sbom:\n  timeout_seconds: {ok}\n")).is_empty());
    }
}

#[tokio::test]
async fn extends_child_replaces_base_sbom_wholesale() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("base.yml"),
        format!("{BASE}{SIGN}sbom:\n  command: [base]\n  timeout_seconds: 10\n"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("mirror.yml"),
        "extends: base.yml\nsbom:\n  command: [child]\n",
    )
    .unwrap();
    let spec = load_spec(&dir.path().join("mirror.yml")).await.unwrap();
    let sbom = spec.sbom.unwrap();
    assert_eq!(sbom.command, Some(vec!["child".to_string()]));
    assert_eq!(
        sbom.timeout_seconds, 600,
        "shallow merge: base's timeout is not inherited"
    );
}

#[tokio::test]
async fn extends_inherits_base_sbom_when_child_is_silent() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("base.yml"), format!("{BASE}{SIGN}sbom: {{}}\n")).unwrap();
    std::fs::write(dir.path().join("mirror.yml"), "extends: base.yml\n").unwrap();
    assert!(load_spec(&dir.path().join("mirror.yml")).await.unwrap().sbom.is_some());
}

#[test]
fn an_sbom_pattern_literally_equal_to_an_assets_pattern_is_refused() {
    let extra = format!("{SIGN}sbom:\n  assets:\n    default: [\"test\\\\.tar\\\\.gz\"]\n");
    let errors = errors_of(&extra);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("sbom.assets.default:"), "{errors:?}");
    let extra = format!("{SIGN}sbom:\n  assets:\n    platforms:\n      linux/amd64: [\"test\\\\.tar\\\\.gz\"]\n");
    assert!(errors_of(&extra)[0].starts_with("sbom.assets.platforms.linux/amd64:"));
}

#[test]
fn a_distinct_sbom_pattern_is_accepted() {
    let extra = format!("{SIGN}sbom:\n  assets:\n    default: [\"test\\\\.cdx\\\\.json\"]\n");
    assert!(errors_of(&extra).is_empty());
}

#[tokio::test]
async fn a_null_sbom_is_refused_at_load_in_every_spelling() {
    for spelling in ["sbom: ~\n", "sbom: null\n", "sbom:\n"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mirror.yml"), format!("{BASE}{SIGN}{spelling}")).unwrap();
        let err = load_spec(&dir.path().join("mirror.yml")).await.unwrap_err();
        let ocx_mirror_error::MirrorError::SpecInvalid(errors) = err else {
            panic!("{spelling:?}: expected SpecInvalid, got {err:?}");
        };
        assert!(errors.iter().any(|e| e.starts_with("sbom: is empty")), "{errors:?}");
    }
}

#[tokio::test]
async fn a_child_null_sbom_over_a_base_sbom_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("base.yml"), format!("{BASE}{SIGN}sbom: {{}}\n")).unwrap();
    std::fs::write(dir.path().join("mirror.yml"), "extends: base.yml\nsbom: null\n").unwrap();
    assert!(load_spec(&dir.path().join("mirror.yml")).await.is_err());
}

#[test]
fn an_empty_or_blank_program_is_refused() {
    for program in ["\"\"", "\" \"", "\"\\t\""] {
        let errors = errors_of(&format!("{SIGN}sbom:\n  command: [{program}, arg]\n"));
        assert!(
            errors.iter().any(|e| e.starts_with("sbom.command")),
            "{program}: {errors:?}"
        );
    }
}
