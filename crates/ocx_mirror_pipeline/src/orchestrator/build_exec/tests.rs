// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The `.crate` handoff between the unpack and the cargo build
//! (adr_cargo_source_kind.md C5, C7), over a `.crate` made with the host `tar`.

#![cfg(unix)]

use ocx_mirror_source::cargo::{CrateName, RustChannel};

use super::*;

fn build(digest: String) -> CargoBuild {
    CargoBuild {
        crate_name: CrateName::try_from("tool").expect("crate name"),
        version: "1.0.0".to_owned(),
        index: "https://index.crates.io/".parse().expect("url"),
        crate_url: "https://static.crates.io/crates/tool/tool-1.0.0.crate"
            .parse()
            .expect("url"),
        digest,
        channel: RustChannel::try_from("stable").expect("channel"),
        features: Vec::new(),
        no_default_features: false,
        bins: Vec::new(),
        triple: "x86_64-unknown-linux-gnu".to_owned(),
        timeout_seconds: 60,
        sbom: false,
        toolchain: None,
    }
}

/// A `.crate` (gzip tar of `tool-1.0.0/`) with a manifest and one bin.
fn dot_crate(scratch: &Path) -> Vec<u8> {
    let tree = scratch.join("tree");
    std::fs::create_dir_all(tree.join("tool-1.0.0/src")).expect("tree");
    std::fs::write(
        tree.join("tool-1.0.0/Cargo.toml"),
        "[package]\nname = \"tool\"\nversion = \"1.0.0\"\n",
    )
    .expect("manifest");
    std::fs::write(tree.join("tool-1.0.0/src/main.rs"), "fn main() {}\n").expect("main");
    let archive = scratch.join("tool-1.0.0.crate");
    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&tree)
        .arg("tool-1.0.0")
        .status()
        .expect("tar runs");
    assert!(status.success());
    std::fs::read(&archive).expect("read crate")
}

#[tokio::test]
async fn the_unpacked_manifest_sits_where_cargo_is_told_to_look() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let bytes = dot_crate(scratch.path());
    let b = build("sha256:unused".to_owned());
    let task = scratch.path().join("task");

    let digest = ocx_oci::Algorithm::Sha256.hash(&bytes);
    let digest = digest.hex();
    let verified = cargo::VerifiedCrate::verify(bytes, digest).expect("verified");

    unpack(verified, &b, &task).await.expect("unpack");

    let manifest = crate::build::cargo::crate_source_dir(&task, &b).join("Cargo.toml");
    assert!(manifest.is_file(), "{} must exist", manifest.display());
}

#[test]
fn a_digest_mismatch_is_execution_failed() {
    let error = fetch_error(&cargo::CargoSourceError::ChecksumMismatch("cksum".to_owned()));
    assert!(matches!(error, MirrorError::ExecutionFailed(_)), "{error:?}");
    let other = fetch_error(&cargo::CargoSourceError::Malformed("bad".to_owned()));
    assert!(matches!(other, MirrorError::CargoError(_)), "{other:?}");
}
