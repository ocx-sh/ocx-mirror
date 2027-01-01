// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Report tests (C-042, and the output half of C-043).
//!
//! `summary_line` / `has_failures` are pure and asserted directly. The two
//! renderings are asserted differently: JSON is an external contract that
//! something in CI parses, so those tests round-trip the actual
//! `serde_json::to_string_pretty` call `report_registry_sync`'s `Json` arm
//! makes and assert on the parsed structure — never on a hardcoded string,
//! which would pass for the wrong reasons the moment a field is added. Plain
//! rendering writes straight to the real stdout (`Printer` has no capture
//! seam and this crate has no stdout-capture dependency to add one), so it is
//! exercised for its one externally-observable failure mode: it must not
//! panic — an empty table, a zero-length source, or an unset `detail` must
//! all render, not index-panic or divide by zero.

use super::*;

// ── Fixtures ─────────────────────────────────────────────────────────────

fn package(name: &str, outcome: PackageOutcome, detail: Option<&str>) -> PackageReport {
    signed_package(name, outcome, detail, SignatureCounts::default())
}

/// The same row with the signature counters set — the only thing that varies
/// between the plain table and the JSON payload's `signatures` assertions.
fn signed_package(
    name: &str,
    outcome: PackageOutcome,
    detail: Option<&str>,
    signatures: SignatureCounts,
) -> PackageReport {
    PackageReport {
        name: name.to_string(),
        outcome,
        detail: detail.map(str::to_string),
        tags_skipped: 0,
        signatures,
        resign: Default::default(),
    }
}

fn source(as_name: &str, short_circuited: bool, packages: Vec<PackageReport>) -> SourceReport {
    SourceReport {
        as_name: as_name.to_string(),
        short_circuited,
        packages,
        index: Default::default(),
    }
}

/// Every package copied, across two sources.
fn all_success_report() -> RegistrySyncReport {
    RegistrySyncReport {
        sources: vec![
            source(
                "ocx.sh",
                false,
                vec![package("kitware/cmake", PackageOutcome::Copied, None)],
            ),
            source(
                "ghcr.io",
                false,
                vec![package("bazelbuild/buildifier", PackageOutcome::Copied, None)],
            ),
        ],
        counters: RunCounters {
            total: 2,
            copied: 2,
            skipped: 0,
            failed: 0,
            excluded: 0,
        },
        estimated_bytes: None,
        first_package_error: None,
    }
}

/// Every package fails, each carrying a detail message (S-009/S-011-shaped).
fn all_failure_report() -> RegistrySyncReport {
    RegistrySyncReport {
        sources: vec![source(
            "ocx.sh",
            false,
            vec![
                package("kitware/cmake", PackageOutcome::Failed, Some("digest mismatch")),
                package(
                    "bazelbuild/buildifier",
                    PackageOutcome::Failed,
                    Some("referrers detected"),
                ),
            ],
        )],
        counters: RunCounters {
            total: 2,
            copied: 0,
            skipped: 0,
            failed: 2,
            excluded: 0,
        },
        estimated_bytes: None,
        first_package_error: None,
    }
}

/// One of each outcome, split across sources — the shape a real multi-source
/// `continue` run produces.
fn mixed_report() -> RegistrySyncReport {
    RegistrySyncReport {
        sources: vec![
            source(
                "ocx.sh",
                false,
                vec![
                    package("kitware/cmake", PackageOutcome::Copied, None),
                    package("bazelbuild/buildifier", PackageOutcome::Skipped, None),
                ],
            ),
            source(
                "ghcr.io",
                false,
                vec![package(
                    "acme/widget",
                    PackageOutcome::Failed,
                    Some("source unreachable"),
                )],
            ),
        ],
        counters: RunCounters {
            total: 3,
            copied: 1,
            skipped: 1,
            failed: 1,
            excluded: 0,
        },
        estimated_bytes: None,
        first_package_error: None,
    }
}

/// A run that matched no packages at all — no sources, zero counters.
fn empty_report() -> RegistrySyncReport {
    RegistrySyncReport::default()
}

/// S-002's shape: sources present, every one short-circuited, so every
/// package list is empty even though the run touched real sources.
fn fully_short_circuited_report() -> RegistrySyncReport {
    RegistrySyncReport {
        sources: vec![source("ocx.sh", true, Vec::new()), source("ghcr.io", true, Vec::new())],
        counters: RunCounters::default(),
        estimated_bytes: None,
        first_package_error: None,
    }
}

/// Packages present but every one already up to date — `has_failures` must
/// not confuse "skipped" with "failed".
fn skipped_only_report() -> RegistrySyncReport {
    RegistrySyncReport {
        sources: vec![source(
            "ocx.sh",
            false,
            vec![
                package("kitware/cmake", PackageOutcome::Skipped, None),
                package("bazelbuild/buildifier", PackageOutcome::Skipped, None),
            ],
        )],
        counters: RunCounters {
            total: 2,
            copied: 0,
            skipped: 2,
            failed: 0,
            excluded: 0,
        },
        estimated_bytes: None,
        first_package_error: None,
    }
}

fn printer() -> DataInterface {
    DataInterface::new(ocx_console::Printer::new(false, false))
}

// ── C-042 — summary_line ────────────────────────────────────────────────

#[test]
fn summary_line_reports_all_success() {
    assert_eq!(
        all_success_report().summary_line(),
        "2 total, 2 copied, 0 skipped, 0 failed"
    );
}

#[test]
fn summary_line_reports_all_failure() {
    assert_eq!(
        all_failure_report().summary_line(),
        "2 total, 0 copied, 0 skipped, 2 failed"
    );
}

#[test]
fn summary_line_reports_mixed_outcomes() {
    assert_eq!(mixed_report().summary_line(), "3 total, 1 copied, 1 skipped, 1 failed");
}

/// The C-042 non-silence guarantee: a no-op run still prints the line, with
/// `0 copied` rather than nothing.
#[test]
fn summary_line_is_not_silent_for_an_empty_run() {
    assert_eq!(empty_report().summary_line(), "0 total, 0 copied, 0 skipped, 0 failed");
}

#[test]
fn summary_line_is_not_silent_when_every_source_short_circuits() {
    assert_eq!(
        fully_short_circuited_report().summary_line(),
        "0 total, 0 copied, 0 skipped, 0 failed"
    );
}

// ── has_failures ─────────────────────────────────────────────────────────

#[test]
fn has_failures_is_false_for_all_success() {
    assert!(!all_success_report().has_failures());
}

#[test]
fn has_failures_is_true_for_all_failure() {
    assert!(all_failure_report().has_failures());
}

#[test]
fn has_failures_is_true_for_mixed_outcomes() {
    assert!(mixed_report().has_failures());
}

#[test]
fn has_failures_is_false_for_an_empty_run() {
    assert!(!empty_report().has_failures());
}

/// `Skipped` is a success shape (already present upstream and downstream),
/// never a failure — this pins the boundary explicitly rather than trusting
/// the mixed-report test to exercise it.
#[test]
fn has_failures_is_false_when_every_package_was_only_skipped() {
    assert!(!skipped_only_report().has_failures());
}

// ── JSON rendering — external contract, round-tripped rather than
//    string-matched ────────────────────────────────────────────────────────

/// The literal call `report_registry_sync`'s `Json` arm makes. Testing it
/// directly (rather than capturing the function's `println!`, which this
/// crate has no seam for — `Printer` writes straight to real stdout) still
/// exercises the exact rendering: `report_registry_sync`'s JSON branch is
/// nothing but this call plus a `println!`.
fn rendered_json(report: &RegistrySyncReport) -> serde_json::Value {
    let text = serde_json::to_string_pretty(report).expect("RegistrySyncReport always serializes");
    serde_json::from_str(&text).expect("rendered JSON must parse")
}

#[test]
fn json_rendering_parses_and_carries_the_counters_for_a_mixed_report() {
    let value = rendered_json(&mixed_report());

    assert_eq!(value["counters"]["total"], 3);
    assert_eq!(value["counters"]["copied"], 1);
    assert_eq!(value["counters"]["skipped"], 1);
    assert_eq!(value["counters"]["failed"], 1);

    let sources = value["sources"].as_array().expect("sources is an array");
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0]["as_name"], "ocx.sh");
    assert_eq!(sources[0]["packages"][0]["name"], "kitware/cmake");
    assert_eq!(sources[0]["packages"][0]["outcome"], "copied");
    assert_eq!(sources[0]["packages"][1]["outcome"], "skipped");
    assert_eq!(sources[1]["packages"][0]["outcome"], "failed");
    assert_eq!(sources[1]["packages"][0]["detail"], "source unreachable");
}

#[test]
fn json_rendering_parses_for_an_empty_report_with_zero_counters() {
    let value = rendered_json(&empty_report());

    assert_eq!(value["counters"]["total"], 0);
    assert_eq!(value["counters"]["copied"], 0);
    assert_eq!(value["counters"]["skipped"], 0);
    assert_eq!(value["counters"]["failed"], 0);
    assert_eq!(value["sources"].as_array().expect("sources is an array").len(), 0);
}

#[test]
fn json_rendering_carries_short_circuited_sources_with_empty_package_lists() {
    let value = rendered_json(&fully_short_circuited_report());

    let sources = value["sources"].as_array().expect("sources is an array");
    assert_eq!(sources.len(), 2);
    for entry in sources {
        assert_eq!(entry["short_circuited"], true);
        assert_eq!(entry["packages"].as_array().expect("packages is an array").len(), 0);
    }
}

#[test]
fn estimated_bytes_appears_in_json_only_under_dry_run() {
    let mut report = all_success_report();
    assert!(
        rendered_json(&report).get("estimated_bytes").is_none(),
        "a non-dry-run report must omit the field entirely, not serialize null"
    );

    report.estimated_bytes = Some(123_456);
    assert_eq!(rendered_json(&report)["estimated_bytes"], 123_456);
}

#[test]
fn package_detail_appears_in_json_only_for_failures() {
    let value = rendered_json(&all_success_report());
    assert!(
        value["sources"][0]["packages"][0].get("detail").is_none(),
        "a copied package has no failure detail to report"
    );

    let value = rendered_json(&all_failure_report());
    assert_eq!(value["sources"][0]["packages"][0]["detail"], "digest mismatch");
}

// ── C-064 — the signature counters, in both renderings ─────────────────────

/// The three counters are flat JSON keys, and they are **emitted at zero**.
///
/// `#[serde(flatten)]` plus no `skip_serializing_if` is what makes this true,
/// and both halves matter to a script: a flattened field keeps the payload's
/// shape stable, and a field that disappeared at zero would make "carried no
/// signatures" indistinguishable from "this mirror does not carry signatures".
#[test]
fn json_rendering_carries_the_signature_counters_flat_and_at_zero() {
    let carried = signed_package(
        "kitware/cmake",
        PackageOutcome::Copied,
        None,
        SignatureCounts {
            referrers_copied: 3,
            cosign_tags_copied: 2,
            cosign_tag_conflicts: 1,
        },
    );
    let none = package("sigstore/cosign", PackageOutcome::Copied, None);
    let report = RegistrySyncReport {
        sources: vec![source("ocx.sh", false, vec![carried, none])],
        counters: RunCounters {
            total: 2,
            copied: 2,
            skipped: 0,
            failed: 0,
            excluded: 0,
        },
        estimated_bytes: None,
        first_package_error: None,
    };

    let packages = rendered_json(&report)["sources"][0]["packages"].clone();

    assert_eq!(packages[0]["referrers_copied"], 3);
    assert_eq!(packages[0]["cosign_tags_copied"], 2);
    assert_eq!(packages[0]["cosign_tag_conflicts"], 1);
    assert!(
        packages[0].get("signatures").is_none(),
        "the counters are flattened into the row, not nested under a `signatures` object"
    );

    for field in ["referrers_copied", "cosign_tags_copied", "cosign_tag_conflicts"] {
        assert_eq!(
            packages[1][field], 0,
            "`{field}` must be present at zero — an omitted field reads as \
             'this mirror does not carry signatures'"
        );
    }
}

/// The plain table renders all three counters, one column each.
///
/// Structural, because `report_registry_sync` writes straight to real stdout
/// and this crate has no capture seam for it — the same constraint the JSON
/// `Err`-arm guard below is written under. Each counter is scanned for
/// individually rather than by comparing a header count against a column
/// count: one header dropped and one column added keeps any total identical.
#[test]
fn the_plain_table_renders_every_signature_counter() {
    let source: String = include_str!("../report.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    for (header, field) in [
        ("\"Referrers\".into()", "referrers_copied"),
        ("\"Cosign tags\".into()", "cosign_tags_copied"),
        ("\"Conflicts\".into()", "cosign_tag_conflicts"),
    ] {
        assert!(
            source.contains(header),
            "the plain table needs a {header} column header, or the counter has no column at all"
        );
        assert!(
            source.contains(&format!("package.signatures.{field}")),
            "`{field}` must reach the table body; a header with no matching push \
             renders a column of blanks"
        );
    }
}

// ── Plain rendering — must not panic on any shape ───────────────────────

/// `report_registry_sync` writes straight to real stdout; there is no
/// capture seam in this crate to assert on the printed bytes. What every one
/// of these fixtures *can* prove is that the function returns rather than
/// panics — which is exactly what a divide-by-zero on an empty counter set,
/// or an out-of-bounds index while zipping the table's columns, would not
/// do. Run both formats so a shape-specific bug in either arm is caught.
fn assert_renders_without_panicking(report: &RegistrySyncReport) {
    let printer = printer();
    report_registry_sync(report, OutputFormat::Plain, &printer);
    report_registry_sync(report, OutputFormat::Json, &printer);
}

#[test]
fn renders_without_panicking_for_all_success() {
    assert_renders_without_panicking(&all_success_report());
}

#[test]
fn renders_without_panicking_for_all_failure() {
    assert_renders_without_panicking(&all_failure_report());
}

#[test]
fn renders_without_panicking_for_mixed_outcomes() {
    assert_renders_without_panicking(&mixed_report());
}

#[test]
fn renders_without_panicking_for_an_empty_run() {
    assert_renders_without_panicking(&empty_report());
}

#[test]
fn renders_without_panicking_when_every_source_short_circuits() {
    assert_renders_without_panicking(&fully_short_circuited_report());
}

#[test]
fn renders_without_panicking_under_dry_run_with_an_estimated_byte_count() {
    let mut report = mixed_report();
    report.estimated_bytes = Some(221_000_000);
    assert_renders_without_panicking(&report);
}

#[test]
fn renders_without_panicking_under_dry_run_with_a_zero_byte_estimate() {
    // Dry run, nothing to transfer — `estimated_bytes` is `Some(0)`, not
    // `None`: the run still executed, it just found nothing missing.
    let mut report = empty_report();
    report.estimated_bytes = Some(0);
    assert_renders_without_panicking(&report);
}

// ── The JSON arm's failure branch ───────────────────────────────────────────

/// A serialization failure must be **reported**, never dropped.
///
/// Structural, and it has to be: every field of [`RegistrySyncReport`]
/// serializes infallibly, so no fixture in this file — or anywhere — can drive
/// `to_string_pretty` into its `Err`. That is precisely why the branch needs a
/// guard rather than a test: nothing else would ever notice it being written
/// back as a swallow, and the swallow's observable behaviour is
/// **no output at all** under `--format json`, which for a run with no failed
/// package also exits 0 — indistinguishable to a parser from a run that
/// produced nothing.
///
/// Comments are stripped first: the branch's own comment explains the shape it
/// replaced, and an unstripped scan would match that explanation instead of the
/// code.
#[test]
fn the_json_arm_reports_a_serialization_failure_instead_of_dropping_it() {
    let source: String = include_str!("../report.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        source.contains(r#"Err(error) => tracing::error!("cannot render the run report as JSON: {error}")"#),
        "the Err arm must log, and must carry the cause — a bare arm says only that something went wrong"
    );
    assert!(
        !source.contains("if let Ok(json) = serde_json::to_string_pretty"),
        "the `if let Ok` form has no Err arm at all, which is the swallow this guard exists to catch"
    );
}

// ── The index and re-signing fields ───────────────────────────────────

fn report_with(source: SourceReport) -> RegistrySyncReport {
    RegistrySyncReport {
        sources: vec![source],
        counters: RunCounters::default(),
        estimated_bytes: None,
        first_package_error: None,
    }
}

#[test]
fn a_run_that_sets_none_of_the_index_fields_serializes_as_it_always_did() {
    let value = rendered_json(&report_with(source(
        "up",
        false,
        vec![package("ns/pkg", PackageOutcome::Copied, None)],
    )));
    let source = value["sources"][0].as_object().expect("a source object");
    for key in ["upstream_index", "served_index", "failure", "failure_detail"] {
        assert!(!source.contains_key(key), "{key} must be absent: {source:?}");
    }
    let package = value["sources"][0]["packages"][0]
        .as_object()
        .expect("a package object");
    for key in ["resigned", "failure"] {
        assert!(!package.contains_key(key), "{key} must be absent: {package:?}");
    }
}

#[test]
fn the_source_fields_use_the_plans_names() {
    let mut refused = source("up", false, Vec::new());
    refused.index = SourceIndexReport {
        upstream_index: Some(UpstreamIndexReport::Refuted(ReportedFailure {
            code: 77,
            slug: "index_signer_not_listed",
        })),
        served_index: Some(ServedIndexReport::Refused),
        failure: Some(ReportedFailure {
            code: 78,
            slug: "named_break",
        }),
        failure_detail: Some("source 'up' serves a signed index".into()),
        served_index_adoption: None,
    };
    let value = rendered_json(&report_with(refused));
    let source = &value["sources"][0];
    assert_eq!(
        source["upstream_index"],
        serde_json::json!({"refuted": {"code": 77, "slug": "index_signer_not_listed"}})
    );
    assert_eq!(source["served_index"], "refused");
    assert_eq!(
        source["failure"],
        serde_json::json!({"code": 78, "slug": "named_break"})
    );
}

#[test]
fn every_upstream_index_and_served_index_state_has_its_plan_spelling() {
    let upstream = [
        (UpstreamIndexReport::Verified, "verified"),
        (UpstreamIndexReport::Unsigned, "unsigned"),
        (UpstreamIndexReport::UncheckedPresent, "unchecked_present"),
        (UpstreamIndexReport::UncheckedAbsent, "unchecked_absent"),
        (UpstreamIndexReport::Unreachable, "unreachable"),
    ];
    for (state, spelling) in upstream {
        assert_eq!(serde_json::to_value(state).expect("serializes"), spelling);
    }
    let served = [
        (ServedIndexReport::Verbatim, "verbatim"),
        (ServedIndexReport::MirrorSigned, "mirror_signed"),
        (ServedIndexReport::DerivedUnsigned, "derived_unsigned"),
        (ServedIndexReport::Refused, "refused"),
        (ServedIndexReport::Unchanged, "unchanged"),
    ];
    for (state, spelling) in served {
        assert_eq!(serde_json::to_value(state).expect("serializes"), spelling);
        assert_eq!(state.label(), spelling, "the plain table and JSON agree");
    }
}

#[test]
fn a_refuted_upstream_index_serializes_with_its_code_and_slug() {
    let refuted = UpstreamIndexReport::Refuted(ReportedFailure {
        code: 77,
        slug: "index_signer_not_listed",
    });
    assert_eq!(
        serde_json::to_value(refuted).expect("serializes"),
        serde_json::json!({"refuted": {"code": 77, "slug": "index_signer_not_listed"}})
    );
    assert_eq!(refuted.label(), "refuted");
}

#[test]
fn the_served_index_maps_to_its_report_state() {
    use super::super::index_check::Refutation;
    use super::super::served_index::Refusal;
    let table = [
        (ServedIndex::MirrorSigned, ServedIndexReport::MirrorSigned),
        (ServedIndex::Verbatim, ServedIndexReport::Verbatim),
        (ServedIndex::VerbatimIncomplete, ServedIndexReport::Unchanged),
        (ServedIndex::DerivedUnsigned, ServedIndexReport::DerivedUnsigned),
        (
            ServedIndex::DerivedUnsignedUnreachable,
            ServedIndexReport::DerivedUnsigned,
        ),
        (ServedIndex::Refused(Refusal::NamedBreak), ServedIndexReport::Refused),
        (
            ServedIndex::Refused(Refusal::Refuted(Refutation::SignerNotListed)),
            ServedIndexReport::Refused,
        ),
    ];
    for (served, report) in table {
        assert_eq!(ServedIndexReport::from(&served), report, "{served:?}");
    }
}

#[test]
fn a_package_reports_resigned_and_its_own_failure_flat() {
    let mut row = package(
        "ns/pkg",
        PackageOutcome::Failed,
        Some("no publishers declared upstream"),
    );
    row.resign = ResignReport {
        resigned: true,
        failure: Some(ReportedFailure {
            code: 77,
            slug: "no_upstream_publishers",
        }),
    };
    let value = rendered_json(&report_with(source("up", false, vec![row])));
    let package = &value["sources"][0]["packages"][0];
    assert_eq!(package["resigned"], true);
    assert_eq!(
        package["failure"],
        serde_json::json!({"code": 77, "slug": "no_upstream_publishers"})
    );
    // The signature counters stay flat beside them.
    assert_eq!(package["referrers_copied"], 0);
}

#[test]
fn a_source_failure_without_a_failed_package_still_fails_the_run() {
    let mut failed = source("up", false, Vec::new());
    failed.index.failure = Some(ReportedFailure {
        code: 78,
        slug: "named_break",
    });
    assert!(report_with(failed).has_failures());
    assert!(!report_with(source("up", false, Vec::new())).has_failures());
}

#[test]
fn a_reported_failure_takes_its_code_and_slug_from_the_error() {
    let error = ocx_mirror_error::MirrorError::NamedBreak("x".into());
    assert_eq!(
        ReportedFailure::of(&error),
        Some(ReportedFailure {
            code: 78,
            slug: "named_break"
        })
    );
    assert_eq!(
        ReportedFailure::of(&ocx_mirror_error::MirrorError::SourceError("x".into())),
        None
    );
}

#[test]
fn the_adoption_outcome_serializes_with_its_digest_and_omits_it_when_nothing_is_served() {
    let digest = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let cases = [
        (AdoptionOutcome::Adopted, Some(digest), "adopted"),
        (AdoptionOutcome::WouldAdopt, Some(digest), "would_adopt"),
        (AdoptionOutcome::AlreadyRecognized, Some(digest), "already_recognized"),
        (AdoptionOutcome::NotNamed, Some(digest), "not_named"),
        (AdoptionOutcome::NothingServed, None, "nothing_served"),
    ];
    for (outcome, digest, label) in cases {
        let mut adopted = source("up", false, Vec::new());
        adopted.index.served_index_adoption = Some(ServedIndexAdoption {
            outcome,
            digest: digest.map(str::to_owned),
        });
        let report = report_with(adopted);
        let value = rendered_json(&report);
        let mut expected = serde_json::json!({ "outcome": label });
        if let Some(digest) = digest {
            expected["digest"] = serde_json::json!(digest);
        }
        assert_eq!(value["sources"][0]["served_index_adoption"], expected);
        assert!(
            value["sources"][0].get("served_index").is_none(),
            "the act decides no served mode"
        );
        assert_renders_without_panicking(&report);
    }
}

// ── Excluded packages and skipped tags ──────────────────────────────────────

#[test]
fn the_summary_line_names_exclusions_only_when_there_are_some() {
    let mut report = mixed_report();
    assert_eq!(report.summary_line(), "3 total, 1 copied, 1 skipped, 1 failed");
    report.counters.excluded = 2;
    assert_eq!(
        report.summary_line(),
        "3 total, 1 copied, 1 skipped, 1 failed, 2 excluded"
    );
}

#[test]
fn excluded_counters_and_skipped_tags_serialize_only_when_non_zero() {
    let json = rendered_json(&mixed_report());
    assert!(json["counters"].get("excluded").is_none(), "{json}");
    assert!(
        json["sources"][0]["packages"][0].get("tags_skipped").is_none(),
        "{json}"
    );

    let mut report = mixed_report();
    report.counters.excluded = 1;
    report.sources[0].packages[0].tags_skipped = 2;
    report.sources[0].packages[0].outcome = PackageOutcome::Excluded;
    let json = rendered_json(&report);
    assert_eq!(json["counters"]["excluded"], 1);
    assert_eq!(json["sources"][0]["packages"][0]["tags_skipped"], 2);
    assert_eq!(json["sources"][0]["packages"][0]["outcome"], "excluded");
}

#[test]
fn an_excluded_package_is_labelled_excluded_and_is_no_failure() {
    assert_eq!(PackageOutcome::Excluded.label(), "excluded");
    let mut report = mixed_report();
    report.counters.failed = 0;
    report.sources[0]
        .packages
        .retain(|package| package.outcome != PackageOutcome::Failed);
    report.sources[0]
        .packages
        .push(package("a/x", PackageOutcome::Excluded, Some("why")));
    assert!(!report.has_failures());
}
