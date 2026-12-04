// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The cargo grammars (adr_cargo_source_kind.md § C1). The argv-safety
//! property: no value carrying `-x`, `/`, whitespace, `;` or NUL is constructible.

use super::*;

/// Inputs no grammar may accept: they would be flags, paths or shell syntax in an argv.
const HOSTILE: &[&str] = &[
    "",
    "-x",
    "--version",
    "a/b",
    "a b",
    " a",
    "a ",
    "a\tb",
    "a\nb",
    "a;b",
    "a\0b",
    "a&b",
    "a|b",
    "$(x)",
    "../x",
    "a\\b",
];

const DEVICE_NAMES: &[&str] = &[
    "con", "CON", "Con", "prn", "aux", "nul", "NUL", "com1", "COM9", "lpt1", "lpt9",
];

fn long(n: usize) -> String {
    "a".repeat(n)
}

#[test]
fn crate_name_accepts_ordinary_names() {
    for ok in ["ripgrep", "cargo-nextest", "foo_bar", "a", "X1", &long(64)] {
        assert!(CrateName::try_from(ok).is_ok(), "{ok}");
    }
}

#[test]
fn crate_name_refuses_hostile_and_malformed() {
    for bad in HOSTILE.iter().copied().chain(["1abc", "_abc", "-abc", &long(65)]) {
        assert!(CrateName::try_from(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn crate_name_refuses_windows_device_names() {
    for bad in DEVICE_NAMES {
        assert!(CrateName::try_from(*bad).is_err(), "{bad}");
    }
}

#[test]
fn crate_name_allows_names_that_merely_start_like_a_device() {
    for ok in ["console", "com10", "com0", "lpt", "nullable", "auxiliary"] {
        assert!(CrateName::try_from(ok).is_ok(), "{ok}");
    }
}

#[test]
fn bin_name_accepts_ordinary_names() {
    for ok in ["rg", "cargo-nextest", "foo_bar", "_x", "9lives", &long(64)] {
        assert!(BinName::try_from(ok).is_ok(), "{ok}");
    }
}

#[test]
fn bin_name_refuses_hostile_and_malformed() {
    for bad in HOSTILE.iter().copied().chain(["-abc", &long(65)]) {
        assert!(BinName::try_from(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn bin_name_refuses_windows_device_names() {
    for bad in DEVICE_NAMES {
        assert!(BinName::try_from(*bad).is_err(), "{bad}");
    }
}

#[test]
fn cargo_feature_accepts_ordinary_and_qualified_features() {
    for ok in [
        "default",
        "serde/derive",
        "foo_bar",
        "a+b",
        "v1.2",
        "dep-name/feat-name",
        "_x",
        "1",
    ] {
        assert!(CargoFeature::try_from(ok).is_ok(), "{ok}");
    }
}

#[test]
fn cargo_feature_refuses_hostile_and_malformed() {
    let extra = ["-x", "a/", "/a", "a/b/c", "a//b", "+a", ".a", "dep:feat", "pkg?/feat"];
    for bad in HOSTILE.iter().copied().filter(|s| *s != "a/b").chain(extra) {
        assert!(CargoFeature::try_from(bad).is_err(), "{bad:?}");
    }
    assert!(CargoFeature::try_from(long(65).as_str()).is_err());
    assert!(CargoFeature::try_from(format!("{}/{}", long(64), long(65)).as_str()).is_err());
    assert!(CargoFeature::try_from(format!("{}/{}", long(64), long(64)).as_str()).is_ok());
}

#[test]
fn rust_channel_accepts_documented_forms() {
    for ok in ["stable", "beta", "nightly", "1.89.0", "1.89", "nightly-2025-01-01"] {
        assert!(RustChannel::try_from(ok).is_ok(), "{ok}");
    }
}

#[test]
fn rust_channel_refuses_hostile_and_host_qualified() {
    let extra = [
        "stable-x86_64-unknown-linux-gnu",
        "nightly-x86_64-unknown-linux-gnu",
        "1.89.0-x86_64-unknown-linux-gnu",
        "nightly-2025-1-1",
        "nightly-2025-01-01-x86_64-apple-darwin",
        "1",
        "1.2.3.4",
        "1..2",
        "Stable",
        "latest",
        "+stable",
        "/path/to/toolchain",
    ];
    for bad in HOSTILE.iter().copied().chain(extra) {
        assert!(RustChannel::try_from(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn display_and_as_str_round_trip_the_accepted_value() {
    let name = CrateName::try_from("ripgrep").unwrap();
    assert_eq!(name.as_str(), "ripgrep");
    assert_eq!(name.to_string(), "ripgrep");
    assert_eq!("1.89.0".parse::<RustChannel>().unwrap().to_string(), "1.89.0");
}

#[test]
fn deserialize_re_validates_the_grammar() {
    // The plan wire crossed an artifact store; a hostile value must not slip in via serde.
    assert!(serde_json::from_str::<CrateName>("\"-x\"").is_err());
    assert!(serde_json::from_str::<BinName>("\"a/b\"").is_err());
    assert!(serde_json::from_str::<CargoFeature>("\"a;b\"").is_err());
    assert!(serde_json::from_str::<RustChannel>("\"stable-x86_64-apple-darwin\"").is_err());
    assert_eq!(
        serde_json::from_str::<CrateName>("\"ripgrep\"").unwrap().as_str(),
        "ripgrep"
    );
}
