// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use ocx_exit::ExitCode;
use ocx_mirror_spec::{IndexSignature, RegistrySource};

use super::*;

fn source(index_signature: Option<IndexSignature>) -> RegistrySource {
    source_on("localhost:5001", index_signature)
}

fn source_on(registry: &str, index_signature: Option<IndexSignature>) -> RegistrySource {
    let level = match index_signature {
        Some(IndexSignature::Off) => "index_signature: off\n",
        Some(IndexSignature::Warn) => "index_signature: warn\n",
        Some(IndexSignature::Enforce) => "index_signature: enforce\n",
        None => "",
    };
    serde_yaml_ng::from_str(&format!(
        "registry: {registry}\nindex: https://index.example/\nas: upstream\n{level}"
    ))
    .expect("the source parses")
}

#[test]
fn the_effective_mode_defaults_to_warn_with_a_signer_list_and_off_without() {
    assert_eq!(effective_mode(&source(None)), IndexSignature::Off);
    for level in [IndexSignature::Off, IndexSignature::Warn, IndexSignature::Enforce] {
        assert_eq!(effective_mode(&source(Some(level))), level);
    }
}

#[test]
fn a_built_in_or_explicit_signer_list_makes_warn_the_default() {
    let built_in = source_on(ocx_trust::OCX_SH_REGISTRY, None);
    assert!(signer_list(&built_in).is_some(), "ocx.sh has a built-in list");
    assert_eq!(effective_mode(&built_in), IndexSignature::Warn);

    let mut listed = source(None);
    assert_eq!(effective_mode(&listed), IndexSignature::Off);
    listed.index_publishers = Some(serde_json::json!([{ "kind": "key" }]));
    assert_eq!(effective_mode(&listed), IndexSignature::Warn);
    assert_eq!(
        signer_list(&listed).as_deref(),
        listed.index_publishers.as_ref(),
        "an explicit list wins over the built-in one"
    );
}

#[test]
fn an_empty_signer_list_is_no_signer_list_at_runtime_too() {
    let mut empty = source(None);
    empty.index_publishers = Some(serde_json::json!([]));
    assert!(signer_list(&empty).is_none());
    assert_eq!(effective_mode(&empty), IndexSignature::Off);

    // A registry with a built-in list keeps it under an empty explicit one, as the load check reads it.
    let mut built_in = source_on(ocx_trust::OCX_SH_REGISTRY, None);
    built_in.index_publishers = Some(serde_json::json!([]));
    assert_eq!(
        signer_list(&built_in).as_deref(),
        ocx_trust::built_in_index_publishers(ocx_trust::OCX_SH_REGISTRY).as_ref()
    );
}

#[test]
fn a_signature_is_present_for_verified_refuted_and_unchecked_present_only() {
    assert!(UpstreamIndex::UncheckedPresent.is_signed_upstream());
    assert!(UpstreamIndex::Refuted(Refutation::Invalid).is_signed_upstream());
    for index in [
        UpstreamIndex::Unsigned,
        UpstreamIndex::UncheckedAbsent,
        UpstreamIndex::Unreachable,
    ] {
        assert!(!index.is_signed_upstream(), "{index:?}");
    }
}

#[test]
fn every_refutation_has_its_own_slug_and_exit_class() {
    let table = [
        (Refutation::Invalid, "upstream_index_invalid", ExitCode::DataError),
        (
            Refutation::RolledBack,
            "upstream_index_rolled_back",
            ExitCode::DataError,
        ),
        (
            Refutation::SignerNotListed,
            "index_signer_not_listed",
            ExitCode::PermissionDenied,
        ),
        (Refutation::Expired, "upstream_index_expired", ExitCode::PolicyBlocked),
        (
            Refutation::Unrecognized,
            "upstream_index_signers_unrecognized",
            ExitCode::Unsupported,
        ),
    ];
    for (kind, slug, code) in table {
        assert_eq!((kind.slug(), kind.code()), (slug, code), "{kind:?}");
    }
}

// ── `check_source` under `enforce` ───────────────────────────────────────
//
// The two outcomes a probe alone decides are driven end to end here. Every
// refutation, with a catalog signed at test time by a throwaway key, is driven
// in `judgement`; the signature probe itself is in `probe`.

fn enforce_input<'a>(
    source: &'a RegistrySource,
    probe: &'a SignatureProbe,
    directory: &'a std::path::Path,
) -> IndexCheckInput<'a> {
    IndexCheckInput {
        source,
        as_name: "upstream",
        catalog_bytes: br#"{"format_version":1,"packages":{}}"#,
        probe,
        cache_root: directory,
        output: directory,
        now: chrono::Utc::now(),
    }
}

#[tokio::test]
async fn enforce_refuses_an_absent_signature_with_exit_79() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = source(Some(IndexSignature::Enforce));
    let error = check_source(&enforce_input(&source, &SignatureProbe::Absent, directory.path()))
        .await
        .expect_err("enforce never accepts an absent signature");
    assert!(
        matches!(error, MirrorError::UpstreamIndexSignatureAbsent(_)),
        "{error:?}"
    );
    assert_eq!(error.kind_exit_code() as u8, 79);
}

#[tokio::test]
async fn enforce_refuses_a_signature_that_is_not_one_with_upstream_index_invalid() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut source = source(Some(IndexSignature::Enforce));
    source.index_publishers = Some(fixture::Key::generate().publishers());
    let probe = SignatureProbe::Present(b"not a bundle".to_vec());
    let error = check_source(&enforce_input(&source, &probe, directory.path()))
        .await
        .expect_err("garbage is not a verified signature");
    assert_eq!(error.slug(), Some("upstream_index_invalid"));
    assert_eq!(error.kind_exit_code(), ExitCode::DataError);
}

#[test]
fn the_refutations_enforce_fails_with_keep_their_exit_codes() {
    let table = [
        (Refutation::RolledBack, "upstream_index_rolled_back", 65_u8),
        (Refutation::SignerNotListed, "index_signer_not_listed", 77),
        (Refutation::Expired, "upstream_index_expired", 81),
        (Refutation::Unrecognized, "upstream_index_signers_unrecognized", 82),
    ];
    for (kind, slug, code) in table {
        let error = kind.error("x".into());
        assert_eq!(error.slug(), Some(slug), "{kind:?}");
        assert_eq!(error.kind_exit_code() as u8, code, "{kind:?}");
    }
}

#[path = "tests/fixture.rs"]
mod fixture;
#[path = "tests/judgement.rs"]
mod judgement;
#[path = "tests/probe.rs"]
mod probe;

#[test]
fn an_upstream_controlled_reason_is_never_emitted_raw() {
    let message = refusal_message("upstream", "line\nforged \u{1b}[31mred");
    assert!(!message.contains('\n') && !message.contains('\u{1b}'), "{message:?}");
    assert!(message.contains("forged"), "the text stays readable: {message}");
}

#[test]
fn trust_roots_never_read_the_cache_root() {
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/registry_sync/index_check.rs"))
        .expect("source");
    let production = source.split("#[cfg(test)]").next().expect("production part");
    assert!(
        !production.contains("sigstore-state"),
        "trust-root state must not live under the cache root"
    );
}

#[cfg(unix)]
#[test]
fn the_trust_root_state_directory_is_private() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = trust_state_dir().expect("a state dir");
    let mode = std::fs::metadata(directory.path())
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700, "{mode:o}");
}
