// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! [`check_fetched_root`]: a fetched root is held to its catalog entry.

use ocx_index::CatalogDocument;
use ocx_mirror_spec::{IndexSignature, RegistrySource};
use sha2::{Digest as _, Sha256};

use super::super::*;

const ROOT: &[u8] = br#"{"repository":"oci://localhost:5001/ns/pkg","tags":{}}"#;

fn source(extra: &str) -> RegistrySource {
    serde_yaml_ng::from_str(&format!(
        "registry: localhost:5001\nindex: https://index.example/\nas: upstream\n{extra}"
    ))
    .expect("the source parses")
}

/// A catalog whose entry for `ns/pkg` is the sha256 of something else.
fn catalog_with_other_root() -> CatalogDocument {
    let other = format!("sha256:{}", hex::encode(Sha256::digest(b"another root")));
    CatalogDocument::new([("ns/pkg".to_string(), other)].into())
}

fn check<'a>(catalog: &'a CatalogDocument, source: &RegistrySource, level: IndexSignature) -> RootCheck<'a> {
    RootCheck {
        catalog,
        level,
        package: "ns/pkg",
        root_bytes: ROOT,
        today_shape: !crate::registry_sync::served_index::source_has_new_key(source),
    }
}

/// A spec-level signing key (`index_sign`, `unsigned_index`) leaves the source
/// in today's shape, so the call site passes `today_shape: false` for it.
#[test]
fn a_mismatch_fails_when_only_a_spec_level_key_leaves_todays_shape() {
    let catalog = catalog_with_other_root();
    let source = source("");
    for level in [IndexSignature::Off, IndexSignature::Warn] {
        let error = check_fetched_root(&RootCheck {
            today_shape: false,
            ..check(&catalog, &source, level)
        })
        .expect_err("a spec-level key makes a mismatch fatal");
        assert_eq!(error.slug(), Some("root_catalog_mismatch"));
    }
}

/// A root that differs from its catalog entry fails the package for a source with a new key.
#[test]
fn a_root_differing_from_its_catalog_entry_fails_for_a_source_with_a_new_key() {
    let catalog = catalog_with_other_root();
    let source = source("tags: [\"1.*\"]\n");
    let error =
        check_fetched_root(&check(&catalog, &source, IndexSignature::Warn)).expect_err("a mismatched root is refused");
    assert!(matches!(error, MirrorError::RootCatalogMismatch(_)), "{error:?}");
    assert_eq!(error.slug(), Some("root_catalog_mismatch"));
    assert_eq!(error.kind_exit_code() as u8, 65);
}

#[test]
fn a_root_differing_from_its_catalog_entry_only_warns_for_todays_shape() {
    let catalog = catalog_with_other_root();
    let source = source("");
    check_fetched_root(&check(&catalog, &source, IndexSignature::Off))
        .expect("today's sync does not fail on a mismatch");
}

fn matching_catalog() -> CatalogDocument {
    CatalogDocument::new(
        [(
            "ns/pkg".to_string(),
            format!("sha256:{}", hex::encode(Sha256::digest(ROOT))),
        )]
        .into(),
    )
}

#[test]
fn a_root_matching_its_catalog_entry_passes_at_every_level() {
    let catalog = matching_catalog();
    for extra in ["", "tags: [\"1.*\"]\n"] {
        let source = source(extra);
        for level in [IndexSignature::Off, IndexSignature::Warn, IndexSignature::Enforce] {
            check_fetched_root(&check(&catalog, &source, level)).expect("a matching root passes");
        }
    }
}

#[test]
fn a_root_the_catalog_does_not_list_fails_under_enforce() {
    let catalog = CatalogDocument::new(Default::default());
    let source = source("");
    let error = check_fetched_root(&check(&catalog, &source, IndexSignature::Enforce))
        .expect_err("an unlisted root is refused under enforce");
    assert!(matches!(error, MirrorError::RootCatalogMismatch(_)), "{error:?}");
    assert_eq!(error.kind_exit_code() as u8, 65);
}

#[test]
fn a_mismatch_under_enforce_fails_even_for_a_source_in_todays_shape() {
    let catalog = catalog_with_other_root();
    let source = source("");
    let error =
        check_fetched_root(&check(&catalog, &source, IndexSignature::Enforce)).expect_err("enforce refuses a mismatch");
    assert_eq!(error.slug(), Some("root_catalog_mismatch"));
}

#[test]
fn a_mismatch_for_todays_shape_under_warn_or_off_is_ok() {
    let catalog = catalog_with_other_root();
    let source = source("");
    for level in [IndexSignature::Off, IndexSignature::Warn] {
        check_fetched_root(&check(&catalog, &source, level)).expect("today's sync does not fail on a mismatch");
    }
}
