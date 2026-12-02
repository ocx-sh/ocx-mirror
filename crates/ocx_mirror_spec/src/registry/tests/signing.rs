// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The signing and subset keys. The rejection corpus is the fixtures
//! under `tests/fixtures/invalid_registry/`; this file holds what a fixture
//! cannot state: acceptance, defaults, the exit code, and the glob variants.

use ocx_exit::ExitCode;
use ocx_mirror_error::MirrorError;

use crate::{IndexCopy, IndexSignature};

use super::support::*;

const KEY: &str = "  key: env://MIRROR_SIGNING_KEY\n";
const PUBLISHER: &str =
    "  publisher:\n    kind: keyless\n    oidc_issuer: https://issuer.example\n    identity: ci@mirror.example\n";

fn with_source(extra: &str) -> String {
    format!("{VALID_BODY}{extra}")
}

#[test]
fn a_spec_without_the_new_keys_gets_the_old_defaults() {
    let spec = parse(VALID_BODY);
    let source = &spec.sources[0];
    assert!(source.tags.is_none() && source.platforms.is_none());
    assert!(source.index_signature.is_none() && source.index_publishers.is_none());
    assert_eq!(source.index_copy, IndexCopy::Unset);
    assert!(spec.resign.is_none() && spec.index_sign.is_none() && spec.unsigned_index.is_none());
    assert_eq!(spec.index_expires_in_days(), 30);
}

#[test]
fn every_new_key_parses_and_a_coherent_combination_validates() {
    let yaml = format!(
        "{VALID_BODY}    tags: [\"3.*\", \"latest\"]\n    platforms: [linux/amd64, darwin/arm64]\n    \
         index_signature: enforce\n    index_publishers:\n      - kind: keyless\n        \
         oidc_issuer: https://issuer.example\n        identity: up@example.com\n\
         index_sign:\n{KEY}index_expires_in_days: 366\nresign:\n  sign:\n  {KEY}{PUBLISHER}"
    );
    let spec = parse(&yaml);
    assert_eq!(spec.index_expires_in_days(), 366);
    assert_eq!(spec.sources[0].index_signature, Some(IndexSignature::Enforce));
    assert_eq!(validate(&yaml), Vec::<String>::new());
}

#[test]
fn verbatim_with_an_enforced_check_and_nothing_else_is_valid() {
    let yaml = with_source(&format!(
        "    index_copy: verbatim\n    index_signature: warn\n{PUBLISHERS_LIST}"
    ));
    assert_eq!(validate(&yaml), Vec::<String>::new());
}

const PUBLISHERS_LIST: &str = "    index_publishers:\n      - kind: keyless\n        identity: up@example.com\n";

/// A source whose registry has no built-in signer list and sets none.
#[test]
fn enforce_without_a_signer_list_is_refused_at_load() {
    let errors = validate(&with_source("    index_signature: enforce\n"));
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("sources[0].index_signature:") && e.contains("add `index_publishers`")),
        "{errors:?}"
    );
}

#[test]
fn an_empty_signer_list_is_no_signer_list_at_load() {
    for (setting, field) in [
        ("index_signature: enforce", "index_signature"),
        ("index_copy: verbatim", "index_copy"),
    ] {
        let errors = validate(&with_source(&format!("    {setting}\n    index_publishers: []\n")));
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with(&format!("sources[0].{field}:")) && e.contains("add `index_publishers`")),
            "{setting}: {errors:?}"
        );
    }
}

#[test]
fn verbatim_without_a_signer_list_is_refused_at_load() {
    let errors = validate(&with_source("    index_copy: verbatim\n"));
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("sources[0].index_copy:") && e.contains("add `index_publishers`")),
        "{errors:?}"
    );
}

#[test]
fn a_signer_list_or_a_built_in_one_satisfies_enforce_and_verbatim() {
    let listed = with_source(&format!("    index_signature: enforce\n{PUBLISHERS_LIST}"));
    assert_eq!(validate(&listed), Vec::<String>::new());
    let built_in = VALID_BODY.replace("localhost:5001", "ocx.sh");
    let yaml = format!("{built_in}    index_signature: enforce\n    index_copy: verbatim\n");
    assert_eq!(validate(&yaml), Vec::<String>::new());
}

/// An explicit `warn` asks for a check that cannot run without a list, as `enforce` does.
#[test]
fn warn_without_a_signer_list_is_refused_at_load() {
    let errors = validate(&with_source("    index_signature: warn\n"));
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("sources[0].index_signature: `warn`")
                && e.contains("add `index_publishers`, or set `index_signature: off`")),
        "{errors:?}"
    );
}

/// Only an explicit check needs a list: `off`, or no key at all, loads without one.
#[test]
fn off_or_no_index_signature_without_a_signer_list_is_valid() {
    assert_eq!(validate(VALID_BODY), Vec::<String>::new());
    assert_eq!(
        validate(&with_source("    index_signature: off\n")),
        Vec::<String>::new()
    );
}

#[test]
fn an_unknown_index_signature_value_does_not_parse() {
    parse_error(&with_source("    index_signature: strict\n"));
}

#[test]
fn the_expiry_bounds_are_one_and_366() {
    for days in [1, 366] {
        let yaml = format!("{VALID_BODY}index_sign:\n{KEY}index_expires_in_days: {days}\n");
        assert_eq!(validate(&yaml), Vec::<String>::new(), "{days} is in range");
    }
    let yaml = format!("{VALID_BODY}index_sign:\n{KEY}index_expires_in_days: 0\n");
    assert!(validate(&yaml).iter().any(|e| e.contains("out of range")));
}

#[test]
fn every_tags_glob_outside_the_grammar_is_refused() {
    for glob in ["3.**", "3.?", "{3,4}.*"] {
        let yaml = with_source(&format!("    tags: [\"{glob}\"]\n"));
        assert!(
            validate(&yaml).iter().any(|e| e.contains("sources[0].tags[0]")),
            "`{glob}` must be refused"
        );
    }
}

#[test]
fn an_empty_subset_is_refused_rather_than_selecting_nothing() {
    assert!(
        validate(&with_source("    tags: []\n"))
            .iter()
            .any(|e| e.contains("selects nothing"))
    );
}

#[test]
fn index_publishers_must_be_a_list_of_objects() {
    for (shape, offender) in [
        ("    index_publishers: keyless\n", "sources[0].index_publishers:"),
        (
            "    index_publishers: {kind: keyless}\n",
            "sources[0].index_publishers:",
        ),
        ("    index_publishers: [keyless]\n", "sources[0].index_publishers[0]:"),
        (
            "    index_publishers:\n      - kind: keyless\n      - 3\n",
            "sources[0].index_publishers[1]:",
        ),
    ] {
        let errors = validate(&with_source(shape));
        assert!(errors.iter().any(|e| e.starts_with(offender)), "{shape:?}: {errors:?}");
    }
    let listed = with_source("    index_publishers:\n      - kind: keyless\n        identity: up@example.com\n");
    assert_eq!(validate(&listed), Vec::<String>::new());
}

#[test]
fn a_sign_block_naming_no_mode_is_refused_in_a_new_position() {
    let yaml = format!("{VALID_BODY}index_sign: {{}}\n");
    assert!(validate(&yaml).iter().any(|e| e.starts_with("index_sign:")));
}

/// Load-time signing rejections ride the same path as every `registry.yml`
/// rule: `SpecInvalid`, exit 65. There is no 78 variant for them.
#[tokio::test]
async fn a_signing_rejection_exits_65_through_the_loader() {
    let dir = tempfile::tempdir().unwrap();
    let body = format!("{}index_expires_in_days: 7\n", valid_registry_yaml());
    let path = write_spec(dir.path(), "registry.yml", &body);

    let error = crate::load_registry_spec(&path).await.expect_err("the spec is invalid");
    assert!(matches!(error, MirrorError::SpecInvalid(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ExitCode::DataError);
}

#[test]
fn unset_and_null_are_refused_while_absent_and_spelled_out_values_parse() {
    assert!(parse_error(&with_source("    index_copy: unset\n")).contains("unset"));
    assert!(parse_error(&format!("{VALID_BODY}unsigned_index: null\n")).contains("bool"));

    assert_eq!(parse(VALID_BODY).sources[0].index_copy, IndexCopy::Unset);
    assert_eq!(parse(VALID_BODY).unsigned_index, None);
    assert_eq!(
        parse(&with_source("    index_copy: derived\n")).sources[0].index_copy,
        IndexCopy::Derived
    );
    assert_eq!(
        parse(&with_source("    index_copy: verbatim\n")).sources[0].index_copy,
        IndexCopy::Verbatim
    );
    assert_eq!(
        parse(&format!("{VALID_BODY}unsigned_index: true\n")).unsigned_index,
        Some(true)
    );
    assert_eq!(
        parse(&format!("{VALID_BODY}unsigned_index: false\n")).unsigned_index,
        Some(false)
    );
}
