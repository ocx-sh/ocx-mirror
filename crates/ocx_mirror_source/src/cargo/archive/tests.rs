// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Scan and unpack rows of the cargo design test map, over
//! `.crate`s crafted in-test.

use super::*;
use flate2::Compression;
use flate2::write::GzEncoder;
use std::io::Write;

const MANIFEST: &[u8] = b"[package]\nname = \"foo\"\nversion = \"1.2.3\"\n";

fn name() -> CrateName {
    CrateName::try_from("foo").unwrap()
}

fn ver() -> semver::Version {
    semver::Version::new(1, 2, 3)
}

/// One tar entry with a raw name, so `..` and absolute paths are writable.
fn entry(name: &str, kind: EntryType, data: &[u8]) -> Vec<u8> {
    let mut h = tar::Header::new_old();
    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    h.set_entry_type(kind);
    h.set_mode(0o644);
    h.set_size(data.len() as u64);
    h.set_cksum();
    let mut out = h.as_bytes().to_vec();
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
    out
}

pub(in crate::cargo) fn file(name: &str, data: &[u8]) -> Vec<u8> {
    entry(name, EntryType::Regular, data)
}

pub(in crate::cargo) fn crate_of(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut tar: Vec<u8> = entries.concat();
    tar.extend_from_slice(&[0; 1024]);
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

fn good() -> Vec<Vec<u8>> {
    vec![
        file("foo-1.2.3/Cargo.toml", MANIFEST),
        file("foo-1.2.3/src/main.rs", b"fn main(){}"),
    ]
}

fn scan_err(bytes: &[u8], limits: &Limits) -> CargoSourceError {
    scan(bytes, &name(), &ver(), limits).unwrap_err()
}

#[test]
fn scan_yields_the_raw_material() {
    let mut e = good();
    e.push(file("foo-1.2.3/Cargo.lock", b""));
    e.push(file(
        "foo-1.2.3/rust-toolchain.toml",
        b"[toolchain]\nchannel=\"1.80.0\"\n",
    ));
    e.push(file("foo-1.2.3/rust-toolchain", b"nightly\n"));
    let s = scan(&crate_of(&e), &name(), &ver(), &Limits::DEFAULT).unwrap();
    assert!(s.has_lock);
    assert!(s.cargo_toml.contains("name = \"foo\""));
    assert!(s.rust_toolchain_toml.unwrap().contains("1.80.0"));
    assert_eq!(s.rust_toolchain_legacy.as_deref(), Some("nightly\n"));
    assert!(s.entries.contains(&PathBuf::from("src/main.rs")));
}

#[test]
fn public_scan_crate_accepts_a_good_crate() {
    let m = crate::cargo::scan_crate(&crate::cargo::VerifiedCrate(crate_of(&good())), &name(), &ver()).unwrap();
    assert!(!m.has_lock);
}

#[test]
fn refuses_forbidden_entry_types() {
    for kind in [
        EntryType::Symlink,
        EntryType::Link,
        EntryType::Char,
        EntryType::Block,
        EntryType::Fifo,
        EntryType::XGlobalHeader,
        EntryType::GNUSparse,
    ] {
        let mut e = good();
        e.push(entry("foo-1.2.3/x", kind, b""));
        assert!(
            matches!(
                scan_err(&crate_of(&e), &Limits::DEFAULT),
                CargoSourceError::Malformed(_)
            ),
            "{kind:?}"
        );
    }
}

#[test]
fn refuses_escaping_and_foreign_paths() {
    for bad in [
        "foo-1.2.3/../x",
        "foo-1.2.3/a/../../x",
        "/etc/passwd",
        "bar-1.2.3/x",
        "foo-1.2.3-extra/x",
        "x",
    ] {
        let mut e = good();
        e.push(file(bad, b"x"));
        assert!(
            matches!(
                scan_err(&crate_of(&e), &Limits::DEFAULT),
                CargoSourceError::Malformed(_)
            ),
            "{bad}"
        );
    }
}

#[test]
fn refuses_missing_duplicate_oversize_and_invalid_manifest() {
    let none = crate_of(&[file("foo-1.2.3/src/main.rs", b"")]);
    let two = crate_of(&[
        file("foo-1.2.3/Cargo.toml", MANIFEST),
        file("foo-1.2.3/Cargo.toml", MANIFEST),
    ]);
    let big = crate_of(&[file("foo-1.2.3/Cargo.toml", &vec![b'#'; 1024 * 1024 + 1])]);
    let bad = crate_of(&[file("foo-1.2.3/Cargo.toml", b"[package\n")]);
    let nested = crate_of(&[file("foo-1.2.3/sub/Cargo.toml", MANIFEST)]);
    for (label, bytes) in [
        ("none", none),
        ("two", two),
        ("big", big),
        ("bad", bad),
        ("nested", nested),
    ] {
        assert!(
            matches!(scan_err(&bytes, &Limits::DEFAULT), CargoSourceError::Malformed(_)),
            "{label}"
        );
    }
}

#[test]
fn a_nested_cargo_toml_next_to_the_root_one_is_fine() {
    let mut e = good();
    e.push(file("foo-1.2.3/sub/Cargo.toml", MANIFEST));
    assert!(scan(&crate_of(&e), &name(), &ver(), &Limits::DEFAULT).is_ok());
}

/// The shipped bounds, pinned: every other bound test lowers them, so a change
/// to these two numbers would otherwise pass unnoticed.
#[test]
fn the_default_bounds_are_one_gibibyte_and_one_hundred_thousand_entries() {
    assert_eq!(Limits::DEFAULT.max_unpacked_bytes, 1024 * 1024 * 1024);
    assert_eq!(Limits::DEFAULT.max_entries, 100_000);
}

#[test]
fn refuses_entry_count_overflow_with_a_lowered_bound() {
    let limits = Limits {
        max_entries: 3,
        ..Limits::DEFAULT
    };
    let mut e = good();
    e.push(file("foo-1.2.3/a", b""));
    assert!(scan(&crate_of(&e), &name(), &ver(), &limits).is_ok());
    e.push(file("foo-1.2.3/b", b""));
    assert!(matches!(
        scan_err(&crate_of(&e), &limits),
        CargoSourceError::CrateTooLarge(_)
    ));
}

#[test]
fn refuses_a_decompression_bomb_with_a_lowered_bound() {
    let limits = Limits {
        max_unpacked_bytes: 64 * 1024,
        ..Limits::DEFAULT
    };
    let mut e = good();
    e.push(file("foo-1.2.3/zeros", &vec![0u8; 256 * 1024]));
    let bytes = crate_of(&e);
    assert!(bytes.len() < 4096, "the bomb compresses small");
    assert!(matches!(scan_err(&bytes, &limits), CargoSourceError::CrateTooLarge(_)));
    let dest = tempfile::tempdir().unwrap();
    let err = unpack(&bytes, &name(), &ver(), dest.path(), &limits).unwrap_err();
    assert!(matches!(err, CargoSourceError::CrateTooLarge(_)));
}

#[test]
fn garbage_is_malformed() {
    assert!(matches!(
        scan_err(b"not gzip", &Limits::DEFAULT),
        CargoSourceError::Malformed(_)
    ));
}

#[test]
fn unpack_writes_the_tree_and_skips_root_toolchain_and_cargo_dir() {
    let mut e = good();
    e.push(entry("foo-1.2.3/.cargo/", EntryType::Directory, b""));
    e.push(file("foo-1.2.3/.cargo/config.toml", b"[build]\n"));
    e.push(file(
        "foo-1.2.3/rust-toolchain.toml",
        b"[toolchain]\nchannel=\"1.80.0\"\n",
    ));
    e.push(file("foo-1.2.3/rust-toolchain", b"nightly\n"));
    e.push(file("foo-1.2.3/src/.cargo/x", b"deep"));
    e.push(file("foo-1.2.3/src/rust-toolchain", b"deep"));
    let dest = tempfile::tempdir().unwrap();
    let report = unpack(&crate_of(&e), &name(), &ver(), dest.path(), &Limits::DEFAULT).unwrap();
    assert_eq!(report.skipped, [".cargo", "rust-toolchain.toml", "rust-toolchain"]);
    let d = dest.path();
    assert!(d.join("Cargo.toml").is_file());
    assert!(d.join("src/main.rs").is_file());
    assert!(!d.join(".cargo").exists());
    assert!(!d.join("rust-toolchain.toml").exists());
    assert!(!d.join("rust-toolchain").exists());
    assert!(d.join("src/.cargo/x").is_file());
    assert!(d.join("src/rust-toolchain").is_file());
}

#[test]
fn unpack_drops_a_case_variant_cargo_dir() {
    let mut e = good();
    e.push(entry("foo-1.2.3/.Cargo/", EntryType::Directory, b""));
    e.push(file("foo-1.2.3/.Cargo/config.toml", b"[build]\n"));
    let dest = tempfile::tempdir().unwrap();
    let report = unpack(&crate_of(&e), &name(), &ver(), dest.path(), &Limits::DEFAULT).unwrap();
    assert_eq!(report.skipped, [".Cargo"]);
    assert!(!dest.path().join(".Cargo").exists());
}

#[test]
fn unpack_drops_case_and_unicode_folded_toolchain_files_at_the_root_only() {
    let mut e = good();
    for n in [
        "Rust-Toolchain.toml",
        "RUST-TOOLCHAIN",
        "ru\u{17f}t-toolchain",
        "rust-toolcha\u{131}n.toml",
    ] {
        e.push(file(&format!("foo-1.2.3/{n}"), b"x"));
    }
    e.push(file("foo-1.2.3/rust-toolchain.md", b"keep"));
    e.push(file("foo-1.2.3/sub/rust-toolchain.toml", b"keep"));
    let dest = tempfile::tempdir().unwrap();
    let report = unpack(&crate_of(&e), &name(), &ver(), dest.path(), &Limits::DEFAULT).unwrap();
    assert_eq!(report.skipped.len(), 4, "{:?}", report.skipped);
    assert!(dest.path().join("rust-toolchain.md").is_file());
    assert!(dest.path().join("sub/rust-toolchain.toml").is_file());
    for n in [
        "Rust-Toolchain.toml",
        "RUST-TOOLCHAIN",
        "ru\u{17f}t-toolchain",
        "rust-toolcha\u{131}n.toml",
    ] {
        assert!(!dest.path().join(n).exists(), "{n}");
    }
}

#[test]
fn a_case_variant_root_manifest_or_lock_is_malformed() {
    for bad in ["cargo.toml", "CARGO.TOML", "cargo.lock", "CARGO.LOCK"] {
        for with_exact in [false, true] {
            let mut e = if with_exact {
                good()
            } else {
                vec![file("foo-1.2.3/src/main.rs", b"")]
            };
            e.push(file(&format!("foo-1.2.3/{bad}"), MANIFEST));
            let err = scan_err(&crate_of(&e), &Limits::DEFAULT);
            assert!(
                matches!(&err, CargoSourceError::Malformed(m) if m.contains(bad)),
                "{bad} exact={with_exact}: {err:?}"
            );
        }
    }
}

/// Entries a Windows build leg would create under another name (trailing dot or
/// space, `:` stream syntax); scan and unpack must both refuse them.
#[test]
fn a_component_windows_resolves_to_another_name_is_malformed() {
    let dir = |n: &str| entry(&format!("foo-1.2.3/{n}"), EntryType::Directory, b"");
    let bad: [(&str, Vec<u8>); 8] = [
        (".cargo./config.toml", file("foo-1.2.3/.cargo./config.toml", b"x")),
        (r".cargo\config.toml", file(r"foo-1.2.3/.cargo\config.toml", b"x")),
        (".cargo /config.toml", file("foo-1.2.3/.cargo /config.toml", b"x")),
        (".cargo./ (dir entry)", dir(".cargo./")),
        ("rust-toolchain.toml.", file("foo-1.2.3/rust-toolchain.toml.", b"x")),
        (
            "rust-toolchain.toml::$DATA",
            file("foo-1.2.3/rust-toolchain.toml::$DATA", b"x"),
        ),
        ("src/a./b.rs", file("foo-1.2.3/src/a./b.rs", b"x")),
        ("src/x:y.rs", file("foo-1.2.3/src/x:y.rs", b"x")),
    ];
    for (label, e) in bad {
        let mut entries = good();
        entries.push(e);
        let bytes = crate_of(&entries);
        let err = scan_err(&bytes, &Limits::DEFAULT);
        assert!(
            matches!(&err, CargoSourceError::Malformed(m) if m.contains("another name")),
            "scan {label}: {err:?}"
        );
        let dest = tempfile::tempdir().unwrap();
        let err = unpack(&bytes, &name(), &ver(), dest.path(), &Limits::DEFAULT).unwrap_err();
        assert!(
            matches!(&err, CargoSourceError::Malformed(m) if m.contains("another name")),
            "unpack {label}: {err:?}"
        );
    }
}

#[test]
fn ordinary_dots_and_spaces_in_names_still_unpack() {
    let mut e = good();
    e.push(file("foo-1.2.3/src/my file.v2.rs", b"x"));
    e.push(file("foo-1.2.3/.github/workflows/ci.yml", b"x"));
    e.push(file("foo-1.2.3/.gitignore", b"x"));
    let dest = tempfile::tempdir().unwrap();
    unpack(&crate_of(&e), &name(), &ver(), dest.path(), &Limits::DEFAULT).unwrap();
    for p in ["src/my file.v2.rs", ".github/workflows/ci.yml", ".gitignore"] {
        assert!(dest.path().join(p).is_file(), "{p}");
    }
}

#[test]
fn unpack_refuses_the_same_violations_and_writes_nothing_outside_dest() {
    let outer = tempfile::tempdir().unwrap();
    let dest = outer.path().join("dest");
    let mut e = good();
    e.push(file("foo-1.2.3/../escape", b"x"));
    assert!(matches!(
        unpack(&crate_of(&e), &name(), &ver(), &dest, &Limits::DEFAULT).unwrap_err(),
        CargoSourceError::Malformed(_)
    ));
    assert!(!outer.path().join("escape").exists());
    let mut e = good();
    e.push(entry("foo-1.2.3/l", EntryType::Symlink, b""));
    assert!(matches!(
        unpack(&crate_of(&e), &name(), &ver(), &dest, &Limits::DEFAULT).unwrap_err(),
        CargoSourceError::Malformed(_)
    ));
}

#[cfg(unix)]
#[test]
fn unpack_does_not_follow_a_preexisting_symlink_in_dest() {
    let outer = tempfile::tempdir().unwrap();
    let elsewhere = outer.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let dest = outer.path().join("dest");
    std::fs::create_dir(&dest).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dest.join("src")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("target"), dest.join("Cargo.toml")).unwrap();
    assert!(unpack(&crate_of(&good()), &name(), &ver(), &dest, &Limits::DEFAULT).is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}
