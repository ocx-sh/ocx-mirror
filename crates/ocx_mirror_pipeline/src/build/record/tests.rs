// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `BuildRecord`, `request_digest` and `is_valid_rustc_line`
//! (adr_build_legs.md L8; adr_cargo_source_kind.md C5 steps 2 and 8).

use std::path::PathBuf;

use ocx_mirror_source::cargo::{BinName, CargoFeature, CrateName, RustChannel};
use url::Url;

use super::*;

fn hex_sha(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn toolchain(project: &str, groups: &[&str]) -> ToolchainConfig {
    ToolchainConfig {
        project: project.to_owned(),
        groups: groups.iter().map(|g| g.to_string()).collect(),
    }
}

fn cargo_build() -> CargoBuild {
    CargoBuild {
        crate_name: CrateName::try_from("ripgrep").unwrap(),
        version: "14.1.0".to_owned(),
        index: Url::parse("https://index.crates.io/").unwrap(),
        crate_url: Url::parse("https://static.crates.io/crates/ripgrep/ripgrep-14.1.0.crate").unwrap(),
        digest: format!("sha256:{}", "ab".repeat(32)),
        channel: RustChannel::try_from("1.89.0").unwrap(),
        features: vec![
            CargoFeature::try_from("pcre2").unwrap(),
            CargoFeature::try_from("simd").unwrap(),
        ],
        no_default_features: false,
        bins: vec![BinName::try_from("rg").unwrap()],
        triple: "x86_64-unknown-linux-gnu".to_owned(),
        timeout_seconds: 3600,
        sbom: false,
        toolchain: None,
    }
}

fn command_build() -> CommandBuild {
    CommandBuild {
        argv: vec!["./build.sh".to_owned(), "--release".to_owned()],
        spec_dir: PathBuf::from("/spec"),
        version: "1.2.3".to_owned(),
        platform: "linux/amd64+libc.musl".to_owned(),
        package: "ocx.sh/tool".to_owned(),
        digest: Some(format!("sha256:{}", "cd".repeat(32))),
        toolchain: None,
        timeout_seconds: 3600,
        sbom: false,
    }
}

// ── BuildRecord ─────────────────────────────────────────────────────────────

fn record() -> BuildRecord {
    BuildRecord {
        version: "1.2.3".to_owned(),
        platform: "linux/amd64".to_owned(),
        kind: BuildKind::Cargo,
        sha256: "a".repeat(64),
        request_sha256: "b".repeat(64),
        rustc: Some("rustc 1.89.0 (29483883e 2025-08-04)".to_owned()),
        sbom_sha256: Some("c".repeat(64)),
    }
}

#[test]
fn build_record_round_trips() {
    let full = record();
    let back: BuildRecord = serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
    assert_eq!(back, full);

    let minimal = BuildRecord {
        kind: BuildKind::Command,
        rustc: None,
        sbom_sha256: None,
        ..record()
    };
    let back: BuildRecord = serde_json::from_str(&serde_json::to_string(&minimal).unwrap()).unwrap();
    assert_eq!(back, minimal);
}

#[test]
fn build_record_omits_absent_optionals_and_spells_kind_lowercase() {
    let minimal = BuildRecord {
        kind: BuildKind::Command,
        rustc: None,
        sbom_sha256: None,
        ..record()
    };
    let value = serde_json::to_value(&minimal).unwrap();
    assert_eq!(value["kind"], "command");
    assert!(value.get("rustc").is_none());
    assert!(value.get("sbom_sha256").is_none());
}

#[test]
fn build_record_refuses_an_extra_field() {
    let mut value = serde_json::to_value(record()).unwrap();
    value["extra"] = serde_json::json!(1);
    let err = serde_json::from_value::<BuildRecord>(value).unwrap_err().to_string();
    assert!(err.contains("extra"), "{err}");
}

#[test]
fn build_record_requires_the_digests() {
    let mut value = serde_json::to_value(record()).unwrap();
    value.as_object_mut().unwrap().remove("request_sha256");
    assert!(serde_json::from_value::<BuildRecord>(value).is_err());
}

// ── is_valid_rustc_line ─────────────────────────────────────────────────────

#[test]
fn rustc_line_accepts_a_real_line() {
    assert!(is_valid_rustc_line("rustc 1.89.0 (29483883e 2025-08-04)"));
}

#[test]
fn rustc_line_refuses_control_characters() {
    assert!(!is_valid_rustc_line("rustc 1.89.0\u{7}"));
    assert!(!is_valid_rustc_line("x\u{7}"));
    assert!(!is_valid_rustc_line("rustc 1.89.0\n"));
}

#[test]
fn rustc_line_refuses_non_ascii() {
    assert!(!is_valid_rustc_line("rustc 1.89.0 \u{e9}"));
}

#[test]
fn rustc_line_refuses_a_missing_prefix() {
    assert!(!is_valid_rustc_line("cargo 1.89.0"));
    assert!(!is_valid_rustc_line("rustc"));
    assert!(!is_valid_rustc_line(""));
}

#[test]
fn rustc_line_length_cap_is_200() {
    let at_cap = format!("rustc {}", "x".repeat(194));
    assert_eq!(at_cap.len(), 200);
    assert!(is_valid_rustc_line(&at_cap));
    assert!(!is_valid_rustc_line(&format!("{at_cap}x")));
}

// ── request_digest: cargo ───────────────────────────────────────────────────

#[test]
fn cargo_digest_is_sha256_of_the_pinned_compact_preimage() {
    let build = cargo_build();
    let preimage = format!(
        r#"{{"kind":"cargo","crate":"ripgrep","version":"14.1.0","digest":"sha256:{}","channel":"1.89.0","features":["pcre2","simd"],"no_default_features":false,"bins":["rg"],"target":"x86_64-unknown-linux-gnu","toolchain":null}}"#,
        "ab".repeat(32)
    );
    assert_eq!(cargo_request_digest(&build).unwrap(), hex_sha(&preimage));
}

#[test]
fn cargo_digest_preimage_carries_the_toolchain_with_sorted_groups() {
    let mut build = cargo_build();
    build.toolchain = Some(toolchain("ocx.toml", &["z", "a"]));
    let preimage = format!(
        r#"{{"kind":"cargo","crate":"ripgrep","version":"14.1.0","digest":"sha256:{}","channel":"1.89.0","features":["pcre2","simd"],"no_default_features":false,"bins":["rg"],"target":"x86_64-unknown-linux-gnu","toolchain":{{"project":"ocx.toml","groups":["a","z"]}}}}"#,
        "ab".repeat(32)
    );
    assert_eq!(cargo_request_digest(&build).unwrap(), hex_sha(&preimage));
}

#[test]
fn cargo_digest_is_stable_under_feature_and_bin_order() {
    let a = cargo_build();
    let mut b = cargo_build();
    b.features.reverse();
    b.bins = vec![BinName::try_from("rg").unwrap()];
    assert_eq!(cargo_request_digest(&a).unwrap(), cargo_request_digest(&b).unwrap());

    let mut many_a = cargo_build();
    many_a.bins = ["a", "b", "c"].map(|n| BinName::try_from(n).unwrap()).to_vec();
    let mut many_b = cargo_build();
    many_b.bins = ["c", "a", "b"].map(|n| BinName::try_from(n).unwrap()).to_vec();
    assert_eq!(
        cargo_request_digest(&many_a).unwrap(),
        cargo_request_digest(&many_b).unwrap()
    );
}

#[test]
fn cargo_digest_is_stable_under_toolchain_group_order() {
    let mut a = cargo_build();
    a.toolchain = Some(toolchain("ocx.toml", &["a", "b"]));
    let mut b = cargo_build();
    b.toolchain = Some(toolchain("ocx.toml", &["b", "a"]));
    assert_eq!(cargo_request_digest(&a).unwrap(), cargo_request_digest(&b).unwrap());
}

#[test]
fn cargo_digest_changes_with_each_request_field() {
    let base = cargo_request_digest(&cargo_build()).unwrap();
    let variants: Vec<(&str, CargoBuild)> = vec![
        (
            "version",
            CargoBuild {
                version: "14.1.1".into(),
                ..cargo_build()
            },
        ),
        (
            "digest",
            CargoBuild {
                digest: format!("sha256:{}", "00".repeat(32)),
                ..cargo_build()
            },
        ),
        (
            "channel",
            CargoBuild {
                channel: RustChannel::try_from("1.90.0").unwrap(),
                ..cargo_build()
            },
        ),
        (
            "features",
            CargoBuild {
                features: vec![],
                ..cargo_build()
            },
        ),
        (
            "no_default_features",
            CargoBuild {
                no_default_features: true,
                ..cargo_build()
            },
        ),
        (
            "bins",
            CargoBuild {
                bins: vec![BinName::try_from("other").unwrap()],
                ..cargo_build()
            },
        ),
        (
            "target",
            CargoBuild {
                triple: "aarch64-apple-darwin".into(),
                ..cargo_build()
            },
        ),
        (
            "crate",
            CargoBuild {
                crate_name: CrateName::try_from("fd-find").unwrap(),
                ..cargo_build()
            },
        ),
        (
            "toolchain",
            CargoBuild {
                toolchain: Some(toolchain("ocx.toml", &[])),
                ..cargo_build()
            },
        ),
    ];
    for (field, build) in variants {
        assert_ne!(cargo_request_digest(&build).unwrap(), base, "{field}");
    }
}

#[test]
fn cargo_digest_ignores_index_url_timeout_and_sbom_flag() {
    let base = cargo_request_digest(&cargo_build()).unwrap();
    let other = CargoBuild {
        index: Url::parse("https://mirror.example.com/index/").unwrap(),
        crate_url: Url::parse("https://mirror.example.com/x.crate").unwrap(),
        timeout_seconds: 5,
        sbom: true,
        ..cargo_build()
    };
    assert_eq!(cargo_request_digest(&other).unwrap(), base);
}

// ── request_digest: command ─────────────────────────────────────────────────

#[test]
fn command_digest_is_sha256_of_the_pinned_compact_preimage() {
    let build = command_build();
    let preimage = format!(
        r#"{{"kind":"command","version":"1.2.3","digest":"sha256:{}","argv":["./build.sh","--release"],"toolchain":null,"platform":"linux/amd64+libc.musl"}}"#,
        "cd".repeat(32)
    );
    assert_eq!(command_request_digest(&build).unwrap(), hex_sha(&preimage));
}

#[test]
fn command_digest_preimage_has_null_digest_and_a_toolchain() {
    let mut build = command_build();
    build.digest = None;
    build.toolchain = Some(toolchain("t.toml", &["b", "a"]));
    let preimage = r#"{"kind":"command","version":"1.2.3","digest":null,"argv":["./build.sh","--release"],"toolchain":{"project":"t.toml","groups":["a","b"]},"platform":"linux/amd64+libc.musl"}"#;
    assert_eq!(command_request_digest(&build).unwrap(), hex_sha(preimage));
}

#[test]
fn command_digest_argv_order_matters() {
    let a = command_build();
    let mut b = command_build();
    b.argv.reverse();
    assert_ne!(command_request_digest(&a).unwrap(), command_request_digest(&b).unwrap());
}

#[test]
fn command_digest_changes_when_argv_toolchain_or_platform_change() {
    let base = command_request_digest(&command_build()).unwrap();
    let mut argv = command_build();
    argv.argv.push("--extra".into());
    let toolchain_changed = CommandBuild {
        toolchain: Some(toolchain("ocx.toml", &[])),
        ..command_build()
    };
    let platform = CommandBuild {
        platform: "linux/arm64".into(),
        ..command_build()
    };
    for (what, build) in [("argv", argv), ("toolchain", toolchain_changed), ("platform", platform)] {
        assert_ne!(command_request_digest(&build).unwrap(), base, "{what}");
    }
}

#[test]
fn command_digest_ignores_host_side_fields() {
    let base = command_request_digest(&command_build()).unwrap();
    let other = CommandBuild {
        spec_dir: PathBuf::from("/elsewhere"),
        package: "other.example/pkg".into(),
        timeout_seconds: 1,
        sbom: true,
        ..command_build()
    };
    assert_eq!(command_request_digest(&other).unwrap(), base);
}

// ── dispatcher ──────────────────────────────────────────────────────────────

#[test]
fn request_digest_dispatches_on_the_step_kind() {
    let cargo = cargo_build();
    let command = command_build();
    assert_eq!(
        request_digest(&BuildStep::Cargo(cargo.clone())).unwrap(),
        cargo_request_digest(&cargo).unwrap()
    );
    assert_eq!(
        request_digest(&BuildStep::Command(command.clone())).unwrap(),
        command_request_digest(&command).unwrap()
    );
}

#[test]
fn request_digest_is_64_lowercase_hex() {
    let d = request_digest(&BuildStep::Cargo(cargo_build())).unwrap();
    assert_eq!(d.len(), 64);
    assert!(d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
}
