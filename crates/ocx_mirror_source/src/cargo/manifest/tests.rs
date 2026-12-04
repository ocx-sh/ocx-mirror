// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Bins, closure and channel rows of the cargo design
//! test map, over `.crate`s crafted with the archive test helpers.

use super::super::archive::tests::{crate_of, file};
use super::super::{
    CargoFeature, ChannelOrigin, CrateName, ResolvedChannel, check_rust_version, expected_bins, resolve_channel,
    scan_crate,
};
use super::*;

fn name() -> CrateName {
    CrateName::try_from("foo").unwrap()
}

fn ver() -> semver::Version {
    semver::Version::new(1, 2, 3)
}

const PKG: &str = "[package]\nname = \"foo\"\nversion = \"1.2.3\"\n";

/// A crate with the given `Cargo.toml` body and extra `(path, data)` files.
fn scan_with(toml: &str, extra: &[(&str, &str)]) -> Result<CrateManifest, CargoSourceError> {
    let mut entries = vec![file("foo-1.2.3/Cargo.toml", toml.as_bytes())];
    for (path, data) in extra {
        entries.push(file(&format!("foo-1.2.3/{path}"), data.as_bytes()));
    }
    scan_crate(&crate::cargo::VerifiedCrate(crate_of(&entries)), &name(), &ver())
}

fn bin_names(m: &CrateManifest) -> Vec<&str> {
    m.bins.iter().map(|b| b.name.as_str()).collect()
}

fn feats(list: &[&str]) -> Vec<CargoFeature> {
    list.iter().map(|f| CargoFeature::try_from(*f).unwrap()).collect()
}

fn map(rows: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    rows.iter()
        .map(|(k, v)| ((*k).to_owned(), v.iter().map(|s| (*s).to_owned()).collect()))
        .collect()
}

fn bin(name: &str, req: &[&str]) -> ManifestBin {
    ManifestBin {
        name: BinName::try_from(name).unwrap(),
        required_features: req.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn manifest(bins: Vec<ManifestBin>) -> CrateManifest {
    CrateManifest {
        bins,
        rust_version: None,
        has_lock: true,
        toolchain_channel: None,
    }
}

fn names(v: &[BinName]) -> Vec<&str> {
    v.iter().map(BinName::as_str).collect()
}

// --- bins ---------------------------------------------------------------

#[test]
fn implicit_and_explicit_bins_are_found() {
    let toml = format!("{PKG}[[bin]]\nname = \"extra\"\npath = \"tools/extra.rs\"\nrequired-features = [\"cli\"]\n");
    let m = scan_with(
        &toml,
        &[
            ("src/main.rs", ""),
            ("src/bin/x.rs", ""),
            ("src/bin/y/main.rs", ""),
            ("Cargo.lock", ""),
        ],
    )
    .unwrap();
    assert_eq!(bin_names(&m), ["extra", "foo", "x", "y"]);
    assert_eq!(m.bins[0].required_features, ["cli"]);
    assert!(m.has_lock);
}

#[test]
fn autobins_false_hides_implicit_bins() {
    let toml = "[package]\nname = \"foo\"\nversion = \"1.2.3\"\nautobins = false\n";
    let m = scan_with(toml, &[("src/main.rs", ""), ("src/bin/x.rs", "")]).unwrap();
    assert!(m.bins.is_empty());
}

#[test]
fn lib_only_crate_has_no_bins_and_is_refused_by_expected_bins() {
    let m = scan_with(PKG, &[("src/lib.rs", ""), ("Cargo.lock", "")]).unwrap();
    assert!(m.bins.is_empty());
    assert!(matches!(
        expected_bins(&m, &BTreeMap::new(), &[], false),
        Err(CargoSourceError::Malformed(_))
    ));
}

#[test]
fn bins_all_gated_by_an_unrequested_feature_are_refused() {
    let m = manifest(vec![bin("a", &["gui"]), bin("b", &["gui"])]);
    let idx = map(&[("gui", &[])]);
    assert!(matches!(
        expected_bins(&m, &idx, &[], false),
        Err(CargoSourceError::Malformed(_))
    ));
}

#[test]
fn missing_cargo_lock_is_refused() {
    let mut m = manifest(vec![bin("x", &[])]);
    m.has_lock = false;
    assert!(matches!(
        expected_bins(&m, &BTreeMap::new(), &[], false),
        Err(CargoSourceError::Malformed(_))
    ));
}

#[test]
fn implicit_src_bin_is_expected() {
    let m = scan_with(PKG, &[("src/bin/x.rs", ""), ("Cargo.lock", "")]).unwrap();
    assert_eq!(names(&expected_bins(&m, &BTreeMap::new(), &[], false).unwrap()), ["x"]);
}

#[test]
fn bad_bin_name_manifest_is_refused() {
    let toml = format!("{PKG}[[bin]]\nname = \"a b\"\npath = \"src/a.rs\"\n");
    assert!(matches!(scan_with(&toml, &[]), Err(CargoSourceError::Malformed(_))));
}

#[test]
fn manifest_without_package_or_not_toml_is_refused() {
    assert!(scan_with("[workspace]\nmembers = []\n", &[]).is_err());
    assert!(scan_with("not = [toml", &[]).is_err());
}

#[test]
fn rust_version_is_read_verbatim() {
    let toml = format!("{PKG}rust-version = \"1.90\"\n");
    assert_eq!(scan_with(&toml, &[]).unwrap().rust_version.as_deref(), Some("1.90"));
}

#[test]
fn rust_version_above_a_version_channel_is_refused() {
    let mut m = manifest(vec![bin("x", &[])]);
    m.rust_version = Some("1.90".into());
    let ch = |c: &str| ResolvedChannel {
        channel: RustChannel::try_from(c).unwrap(),
        origin: ChannelOrigin::Spec,
    };
    assert!(check_rust_version(&m, &ch("1.89.0")).is_err());
    assert!(check_rust_version(&m, &ch("1.90.0")).is_ok());
    assert!(check_rust_version(&m, &ch("1.91")).is_ok());
    // Not a version: nothing to compare.
    assert!(check_rust_version(&m, &ch("stable")).is_ok());
    assert!(check_rust_version(&m, &ch("nightly-2025-01-01")).is_ok());
    // A patch-level requirement is met by the same `N.N` channel.
    m.rust_version = Some("1.89.1".into());
    assert!(check_rust_version(&m, &ch("1.89")).is_ok());
}

// --- closure --------------------------------------------------------------

fn closure_manifest() -> CrateManifest {
    manifest(vec![
        bin("plain", &[]),
        bin("by-default", &["d"]),
        bin("by-cli", &["cli"]),
        bin("by-dep", &["serde"]),
        bin("by-qualified", &["serde/derive"]),
        bin("by-gui", &["gui"]),
    ])
}

fn closure_index() -> BTreeMap<String, Vec<String>> {
    map(&[
        ("default", &["d"]),
        ("d", &[]),
        ("cli", &["dep:clap", "serde/derive"]),
        ("gui", &[]),
        ("serde", &["dep:serde"]),
    ])
}

fn expected(features: &[&str], no_default: bool) -> Vec<String> {
    let got = expected_bins(&closure_manifest(), &closure_index(), &feats(features), no_default).unwrap();
    got.iter().map(|b| b.as_str().to_owned()).collect()
}

#[test]
fn closure_starts_from_default() {
    assert_eq!(expected(&[], false), ["plain", "by-default"]);
}

#[test]
fn no_default_features_drops_the_default_closure() {
    assert_eq!(expected(&[], true), ["plain"]);
}

#[test]
fn requested_feature_pulls_its_closure_and_x_slash_y_counts_as_x() {
    // cli -> serde/derive: enables `serde/derive` and `serde`; `dep:clap` enables nothing.
    assert_eq!(
        expected(&["cli"], false),
        ["plain", "by-default", "by-cli", "by-dep", "by-qualified"]
    );
}

#[test]
fn dep_syntax_enables_no_feature_by_itself() {
    // `dep:clap` is a member of `cli`; a bin requiring `clap` stays gated.
    let m = manifest(vec![bin("needs-clap", &["clap"]), bin("p", &[])]);
    let got = expected_bins(&m, &closure_index(), &feats(&["cli"]), false).unwrap();
    assert_eq!(names(&got), ["p"]);
}

#[test]
fn requested_qualified_feature_is_accepted_without_a_map_entry() {
    let got = expected_bins(&closure_manifest(), &closure_index(), &feats(&["other/feat"]), true).unwrap();
    assert_eq!(names(&got), ["plain"]);
}

#[test]
fn unknown_requested_feature_is_refused() {
    assert!(matches!(
        expected_bins(&closure_manifest(), &closure_index(), &feats(&["nope"]), false),
        Err(CargoSourceError::Malformed(_))
    ));
}

// --- channel -------------------------------------------------------

fn ch(s: &str) -> RustChannel {
    RustChannel::try_from(s).unwrap()
}

fn with_source(c: Option<&str>) -> CrateManifest {
    let mut m = manifest(vec![bin("x", &[])]);
    m.toolchain_channel = c.map(ch);
    m
}

#[test]
fn channel_rungs_resolve_in_order_with_their_origin() {
    let (spec, file_c, src) = (ch("1.80.0"), ch("1.81.0"), with_source(Some("1.82.0")));
    let r = resolve_channel(Some(&spec), Some(&file_c), &src);
    assert_eq!((r.channel.as_str(), r.origin), ("1.80.0", ChannelOrigin::Spec));
    let r = resolve_channel(None, Some(&file_c), &src);
    assert_eq!((r.channel.as_str(), r.origin), ("1.81.0", ChannelOrigin::ToolchainFile));
    let r = resolve_channel(None, None, &src);
    assert_eq!((r.channel.as_str(), r.origin), ("1.82.0", ChannelOrigin::Source));
    let r = resolve_channel(None, None, &with_source(None));
    assert_eq!((r.channel.as_str(), r.origin), ("stable", ChannelOrigin::Default));
    assert_eq!(ChannelOrigin::Default.as_str(), "default");
}

#[test]
fn source_toolchain_file_channel_is_scanned_and_other_keys_ignored() {
    let tc = "[toolchain]\nchannel = \"1.85.0\"\ntargets = [\"wasm32-unknown-unknown\"]\ncomponents = [\"clippy\"]\nprofile = \"minimal\"\n";
    let m = scan_with(PKG, &[("rust-toolchain.toml", tc)]).unwrap();
    assert_eq!(m.toolchain_channel, Some(ch("1.85.0")));
}

#[test]
fn legacy_toolchain_file_takes_a_bare_line_or_toml() {
    let m = scan_with(PKG, &[("rust-toolchain", "nightly-2025-01-01\n")]).unwrap();
    assert_eq!(m.toolchain_channel, Some(ch("nightly-2025-01-01")));
    let m = scan_with(PKG, &[("rust-toolchain", "[toolchain]\nchannel = \"beta\"\n")]).unwrap();
    assert_eq!(m.toolchain_channel, Some(ch("beta")));
}

#[test]
fn bad_source_toolchain_files_are_refused() {
    for (file_name, body) in [
        ("rust-toolchain.toml", "[toolchain]\npath = \"/opt/rust\"\n"),
        (
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"stable-x86_64-unknown-linux-gnu\"\n",
        ),
        ("rust-toolchain.toml", "[toolchain]\ncomponents = [\"clippy\"]\n"),
        ("rust-toolchain.toml", "not [toml"),
        ("rust-toolchain", "stable\nbeta\n"),
        ("rust-toolchain", "latest"),
    ] {
        assert!(
            matches!(
                scan_with(PKG, &[(file_name, body)]),
                Err(CargoSourceError::Malformed(_))
            ),
            "{file_name}: {body:?}"
        );
    }
}

#[test]
fn both_toolchain_files_legacy_wins() {
    // rustup warns "both ... exist" and reads the legacy `rust-toolchain`.
    let m = scan_with(
        PKG,
        &[
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.70.0\"\n"),
            ("rust-toolchain", "1.71.0"),
        ],
    )
    .unwrap();
    assert_eq!(m.toolchain_channel, Some(ch("1.71.0")));
}
