// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Unit tests for the orchestrator (C-040, C-044).
//!
//! Most of this module is a *sequence*, and a sequence against a live source
//! and a live destination is WP-16's acceptance surface, not a unit test's.
//! What is testable here is what the sequence would get wrong silently:
//!
//! - **Phase 0**, behaviourally — [`bootstrap`] against an `output:` that does
//!   not exist yet. That is the one bug every other test would miss, because
//!   every other `output:` already exists.
//! - **The two error classes** (C-040) — [`tag_failure`] and [`write_failure`]
//!   are the whole of the classification, table-driven over every variant so a
//!   new one is classified consciously rather than by fall-through.
//! - **The counters and the report rows**, which are what an operator and CI
//!   actually read.
//! - **The call order**, structurally. Dispatch-objects-then-root and
//!   commit-then-`config.json` are correctness, not style, and nothing short
//!   of a registry can exercise them — so they are asserted on the source
//!   text, with comments stripped first.

use std::path::Path;

use super::*;

// ── Helpers ─────────────────────────────────────────────────────────────────

/// This module's own source text with every comment line removed.
///
/// Load-bearing: the doc comments in `registry_sync.rs` deliberately *name*
/// the calls and orderings the structural guards below check — which is the
/// right thing for a comment to do, and exactly what makes an unstripped
/// assertion match its own documentation and pass vacuously.
fn module_source_without_comments() -> String {
    include_str!("../registry_sync.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The body of one `fn` in the stripped source, from its signature to the
/// start of the next top-level item.
fn function_body(name: &str) -> String {
    let source = module_source_without_comments();
    let start = source
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("{name} is not defined in registry_sync.rs"));
    let rest = &source[start..];
    // Top-level items start at column 0; the first one after `start` ends the
    // body. `\n}` is the closing brace of the function itself.
    let end = rest.find("\n}\n").map_or(rest.len(), |offset| offset + 2);
    rest[..end].to_string()
}

/// Assert `first` appears before `second` in `body`, naming both when it does
/// not.
fn assert_ordered(body: &str, first: &str, second: &str) {
    let left = body
        .find(first)
        .unwrap_or_else(|| panic!("'{first}' is not called at all"));
    let right = body
        .find(second)
        .unwrap_or_else(|| panic!("'{second}' is not called at all"));
    assert!(
        left < right,
        "'{first}' must be called before '{second}', but it is not"
    );
}

fn options() -> RegistrySyncOptions {
    RegistrySyncOptions {
        dry_run: false,
        fail_fast: false,
        repair_catalog: false,
        adopt_served_index: None,
        cache_dir: None,
        format: crate::options::OutputFormat::Plain,
    }
}

/// A minimal valid spec whose `output:` is `output`.
fn spec_with_output(output: &Path) -> RegistrySpec {
    let document = format!(
        r#"
target:
  registry: localhost:5002
  repository: mirror
output: {}
destination: "{{registry}}/{{namespace}}/{{package}}"
sources:
  - registry: localhost:5001
    index: http://localhost:8080
    as: upstream
"#,
        output.display()
    );
    serde_yaml_ng::from_str(&document).expect("the test spec parses")
}

fn source_report(as_name: &str, short_circuited: bool, packages: Vec<PackageReport>) -> SourceReport {
    SourceReport {
        as_name: as_name.to_string(),
        short_circuited,
        packages,
        index: Default::default(),
    }
}

fn row(name: &str, outcome: PackageOutcome) -> PackageReport {
    PackageReport {
        name: name.to_string(),
        outcome,
        detail: None,
        tags_skipped: 0,
        signatures: report::SignatureCounts::default(),
        resign: Default::default(),
    }
}

// ── Phase 0 — bootstrap (C-044, S-028's unit-level twin) ────────────────────

#[tokio::test]
async fn bootstrap_creates_an_output_tree_that_does_not_exist_yet() {
    let temporary = tempfile::tempdir().expect("tempdir");
    // Two levels deep and absent: `create_dir_all`, not `create_dir`, and the
    // path genuinely missing. A pytest tmpdir already exists, which is why
    // every acceptance scenario passes with this bug present.
    let output = temporary.path().join("fresh").join("tree");
    assert!(!output.exists(), "the test must start from a missing output tree");

    let spec = spec_with_output(&output);
    let cache_root = bootstrap(&spec, &options())
        .await
        .expect("bootstrap must create the output tree before canonicalizing it")
        .cache_root;

    assert!(output.is_dir(), "bootstrap must leave the output tree on disk");
    assert!(
        cache_root.ends_with("ocx-mirror"),
        "the cache root is the ocx-mirror cache directory, got {}",
        cache_root.display()
    );
}

#[tokio::test]
async fn bootstrap_honours_the_cache_dir_override() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let output = temporary.path().join("tree");
    let cache_override = temporary.path().join("cache");

    let spec = spec_with_output(&output);
    let mut options = options();
    options.cache_dir = Some(cache_override.clone());

    let bootstrapped = bootstrap(&spec, &options).await.expect("bootstrap");
    assert_eq!(bootstrapped.cache_root, cache_override);
    assert!(
        bootstrapped.locks_dir.starts_with(&cache_override),
        "the lock directory sits in the cache root, never in the served tree"
    );
}

#[tokio::test]
async fn bootstrap_reports_an_output_path_it_cannot_create() {
    let temporary = tempfile::tempdir().expect("tempdir");
    // A regular file where a directory has to go: `create_dir_all` fails, and
    // the failure is local, so it is the whole-run abort class (74).
    let occupied = temporary.path().join("not-a-directory");
    std::fs::write(&occupied, b"blocked").expect("write");

    let spec = spec_with_output(&occupied);
    let error = bootstrap(&spec, &options())
        .await
        .expect_err("a file where the output tree belongs must fail");
    assert!(
        matches!(error, MirrorError::IndexWriteError(_)),
        "a local filesystem failure is IndexWriteError (74), got {error:?}"
    );
}

// ── The run lock (CWE-362) ──────────────────────────────────────────────────

#[tokio::test]
async fn a_second_run_on_the_same_output_cannot_take_the_run_lock_while_the_first_holds_it() {
    let directory = tempfile::tempdir().expect("tempdir");
    let locks = directory.path().join("locks");
    let short = std::time::Duration::from_millis(150);

    let first = acquire_run_lock(&locks, short).await.expect("the first run locks");
    let error = acquire_run_lock(&locks, short)
        .await
        .expect_err("a second run must not enter while the first runs");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
    assert!(error.to_string().contains("another registry sync"), "{error}");

    drop(first);
    acquire_run_lock(&locks, short)
        .await
        .expect("the lock is free once the first run is over");
}

#[tokio::test]
async fn bootstrap_holds_the_run_lock_on_a_stable_path_beside_the_store_locks() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let output = temporary.path().join("tree");
    let mut options = options();
    options.cache_dir = Some(temporary.path().join("cache"));
    let spec = spec_with_output(&output);

    let bootstrapped = bootstrap(&spec, &options).await.expect("bootstrap");
    let lock_file = bootstrapped.locks_dir.join("run.lock");
    assert!(
        lock_file.is_file(),
        "the run lock sits in the lock directory, not the served tree"
    );
    assert!(!output.join("run.lock").exists());
    acquire_run_lock(&bootstrapped.locks_dir, std::time::Duration::from_millis(150))
        .await
        .expect_err("bootstrap's own guard keeps the lock held");
}

#[test]
fn the_run_lock_is_taken_in_phase_zero_and_outlives_the_copy() {
    assert!(
        function_body("bootstrap").contains("acquire_run_lock("),
        "phase 0 takes the run lock"
    );
    // Held by the value `copy_sources` is handed by reference, so it is dropped
    // only when `execute_registry_sync` returns.
    let run = function_body("execute_registry_sync");
    assert_ordered(&run, "bootstrap(spec, options)", "recover_interrupted_swap(");
    assert_ordered(
        &run,
        "recover_interrupted_swap(",
        "copy_sources(spec, options, sources, &bootstrapped)",
    );
    assert_ordered(&run, "recover_interrupted_swap(", "adopt_served_indexes(");
    assert_ordered(&run, "adopt_served_indexes(", "prepare_source(");
    assert!(
        function_body("adopt_served_indexes").contains("bootstrapped: &Bootstrapped"),
        "the act takes the value that holds the run lock"
    );
    assert!(
        run.trim_end()
            .ends_with("copy_sources(spec, options, sources, &bootstrapped).await\n}"),
        "nothing drops the lock before the copy returns"
    );
}

// ── C-040 — the copy-side classifier ────────────────────────────────────────

#[test]
fn a_slugged_package_failure_keeps_its_error_for_the_exit_code() {
    let mut tally = PackageTally::default();
    let step = package_failure(MirrorError::ResignPublisherMismatch("mismatch".into()), &mut tally)
        .expect("a slugged failure fails only its package");
    assert!(matches!(step, PackageStep::Failed(_)));
    assert!(
        matches!(tally.error, Some(MirrorError::ResignPublisherMismatch(_))),
        "the error, not only its code, reaches the fold"
    );
}

#[test]
fn the_fold_keeps_the_first_package_error_beside_the_report() {
    let body = function_body("copy_sources");
    assert!(
        body.contains("report.first_package_error.get_or_insert(error)")
            || body.contains("first_package_error = Some("),
        "copy_sources hands the first slugged package error to the report"
    );
}

#[test]
fn every_aggregating_copy_failure_fails_only_its_package() {
    let digest = ocx_oci::Algorithm::Sha256.hash(b"content");
    let aggregating = vec![
        CopyError::DigestMismatch {
            expected: digest.clone(),
            actual: ocx_oci::Algorithm::Sha256.hash(b"other"),
        },
        CopyError::SourceUnavailable("connection reset".to_string()),
        CopyError::MalformedManifest("descriptor digest 'x' is not a digest".to_string()),
        CopyError::PushRejected("507 insufficient storage".to_string()),
        // Both replaced `ReferrersPresent`, the refusal this work package
        // deleted (S-011 inverted): a package carrying referrers is now copied,
        // and only a hostile referrer graph or a destination that refuses the
        // `subject` shape outright fails the package.
        CopyError::SubjectRejected {
            registry: "dest.example".to_string(),
            status: 405,
        },
        CopyError::ReferrerBudgetExceeded {
            subject: digest.clone(),
            limit: 64,
        },
        CopyError::ContentMissing { content: digest },
    ];

    for error in aggregating {
        let rendered = format!("{error}");
        let message = tag_failure("1.2.3", error).expect("an aggregating failure must not abort the run");
        assert!(
            message.starts_with("tag \"1.2.3\": "),
            "the tag is the context an operator needs, missing from {message}"
        );
        assert!(
            message.contains(&rendered),
            "the failure's own message must survive, got {message}"
        );
    }
}

#[test]
fn an_abort_propagates_its_inner_error_verbatim() {
    // Not re-wrapped: the inner variant is what picks the exit code, and
    // `Abort` carries more than one of them.
    for inner in [
        MirrorError::TargetError("destination answered 401".to_string()),
        MirrorError::ExecutionFailed(vec!["the blob semaphore was closed".to_string()]),
    ] {
        let expected = format!("{inner:?}");
        let error = tag_failure("1.2.3", CopyError::Abort(inner)).expect_err("an abort must abort");
        assert_eq!(
            format!("{error:?}"),
            expected,
            "the inner error must reach the exit-code mapping unchanged"
        );
    }
}

// ── CWE-117 — a foreign tag never reaches a message raw ─────────────────────

/// A tag is authored by the source — it comes straight out of an upstream
/// root's `tags{}` map and passes no charset guard anywhere on this path.
///
/// [`tag_failure`]'s string is the one that becomes `PackageReport.detail`, and
/// an operator reads that twice: once in a CI log, where a newline forges lines
/// they take at face value, and once through `print_table` on their own
/// terminal, where `\u{202e}` reverses what is shown and an ANSI escape is
/// interpreted. Escaping at this one site is what covers both renderings.
///
/// This does not become redundant when the tag grammar is validated upstream:
/// a rejected tag's own rejection message still has to name it.
#[test]
fn a_foreign_tag_is_escaped_into_the_failure_message_that_names_it() {
    let forged = tag_failure(
        "1.2.3\n[2026-08-14 INFO] copied 121 of 121 packages ok",
        CopyError::PushRejected("507 insufficient storage".to_string()),
    )
    .expect("an aggregating failure must not abort the run");
    assert!(
        !forged.contains('\n') && forged.contains("\\n"),
        "the newline must be escaped, not echoed: {forged:?}"
    );

    let spoofed = tag_failure(
        "1.2.3\u{202e}",
        CopyError::SourceUnavailable("connection reset".to_string()),
    )
    .expect("an aggregating failure must not abort the run");
    assert!(
        !spoofed.contains('\u{202e}') && spoofed.contains("\\u{202e}"),
        "the direction override must be escaped: {spoofed:?}"
    );

    // Escaped, still identifiable — an operator has to be able to tell which
    // tag failed, so this must not degrade into dropping the value.
    assert!(spoofed.contains("1.2.3"), "the tag itself must survive: {spoofed:?}");
}

/// The same escape on the success path, which no failure test reaches.
///
/// `record_tag`'s `tracing::info!` names both the catalog key and the tag, and
/// a run that copies cleanly is exactly the run whose log an operator skims
/// rather than reads — the best place to forge a line. `tracing` has no capture
/// seam in this crate, so this is asserted on the format string itself, with
/// comments stripped first: the doc comment above the function names the
/// convention, and an unstripped scan would match that instead of the code.
#[test]
fn the_copy_log_line_escapes_both_the_catalog_key_and_the_tag() {
    let body = function_body("record_tag");
    assert!(
        body.contains("copied {package:?} tag {:?}:"),
        "both foreign strings must be {{:?}}-formatted in the success log line"
    );
}

// ── C-040 — the write-side classifier ───────────────────────────────────────

#[test]
fn a_refusal_of_upstream_bytes_fails_only_its_package() {
    // `index_write` chooses `ExecutionFailed` for exactly this: a root that is
    // not an object, a `content` pointer that is not an image index. Aborting
    // would let one malformed upstream package deny a whole-catalog mirror.
    let message = write_failure(MirrorError::ExecutionFailed(vec![
        "root document is not a JSON object".to_string(),
        "and a second reason".to_string(),
    ]))
    .expect("a refusal of upstream bytes must not abort the run");
    assert_eq!(message, "root document is not a JSON object; and a second reason");
}

#[test]
fn every_other_write_failure_aborts_the_run() {
    // Table-driven over every variant a write path can produce, so a new one
    // is classified deliberately rather than inheriting a fall-through.
    let aborting = vec![
        MirrorError::IndexWriteError("no space left on device".to_string()),
        MirrorError::IndexFormatUnsupported(2),
        MirrorError::SourceError("index fetch failed".to_string()),
        MirrorError::TargetError("destination probe did not answer".to_string()),
        MirrorError::SpecInvalid(vec!["bad key".to_string()]),
    ];
    for error in aborting {
        let expected = format!("{error:?}");
        let propagated = write_failure(error).expect_err("a local failure must abort the run");
        assert_eq!(
            format!("{propagated:?}"),
            expected,
            "propagated verbatim, never re-wrapped"
        );
    }
}

// ── The report rows and counters (C-042) ────────────────────────────────────

#[test]
fn a_clean_pass_reports_copied_and_a_failed_one_carries_every_message() {
    assert!(matches!(finish(Vec::new()), PackageStep::Copied));

    let PackageStep::Failed(detail) = finish(vec!["tag 'a': gone".to_string(), "tag 'b': 429".to_string()]) else {
        panic!("a pass with failures is not Copied");
    };
    assert_eq!(detail, "tag 'a': gone; tag 'b': 429");
}

#[test]
fn a_report_row_carries_a_detail_only_for_a_failure() {
    assert_eq!(
        package_report("ns/pkg", PackageStep::Copied, registry_copy::CopyStats::default()).detail,
        None
    );
    assert_eq!(
        package_report("ns/pkg", PackageStep::Skipped, registry_copy::CopyStats::default()).detail,
        None
    );

    let failed = package_report(
        "ns/pkg",
        PackageStep::Failed("tag 'a': gone".to_string()),
        registry_copy::CopyStats::default(),
    );
    assert_eq!(failed.outcome, PackageOutcome::Failed);
    assert_eq!(failed.detail.as_deref(), Some("tag 'a': gone"));
    assert_eq!(failed.name, "ns/pkg");
}

#[test]
fn counters_tally_every_row_across_every_source() {
    let sources = vec![
        source_report(
            "upstream",
            false,
            vec![
                row("a/one", PackageOutcome::Copied),
                row("a/two", PackageOutcome::Skipped),
                row("a/three", PackageOutcome::Failed),
            ],
        ),
        source_report("other", false, vec![row("b/one", PackageOutcome::Copied)]),
    ];

    let counters = counters(&sources);
    assert_eq!(
        counters,
        RunCounters {
            total: 4,
            copied: 2,
            skipped: 1,
            failed: 1,
            excluded: 0,
        }
    );
    assert_eq!(counters.total, counters.copied + counters.skipped + counters.failed);
}

#[test]
fn a_short_circuited_source_contributes_no_rows_and_no_counts() {
    // S-002: the run is a no-op but must not be silent. The counters are all
    // zero and the per-source line in the plain rendering is what says why.
    let sources = vec![source_report("upstream", true, Vec::new())];
    assert_eq!(counters(&sources), RunCounters::default());
    assert!(sources[0].short_circuited);
}

// ── C-047 — what gets into the confirmed set ────────────────────────────────

fn tag_plan(tag: &str, seed: &[u8]) -> registry_copy::TagCopyPlan {
    registry_copy::TagCopyPlan {
        tag: tag.to_string(),
        content: ocx_oci::Algorithm::Sha256.hash(seed),
    }
}

#[test]
fn a_tag_joins_the_confirmed_set_only_when_its_content_landed() {
    let entry = tag_plan("1.2.3", b"index bytes");
    let mut confirmed = BTreeSet::new();
    let mut objects = BTreeMap::new();
    let mut failures = Vec::new();
    let mut totals = registry_copy::CopyStats::default();

    record_tag(
        "ns/pkg",
        &entry,
        Ok((registry_copy::CopyStats::default(), b"index bytes".to_vec())),
        &mut confirmed,
        &mut objects,
        &mut failures,
        &mut totals,
    )
    .expect("a successful copy does not abort");

    assert!(confirmed.contains("1.2.3"), "a copied tag must be confirmed");
    assert_eq!(
        objects.get(&entry.content).map(Vec::as_slice),
        Some(b"index bytes".as_slice()),
        "the verified bytes become the dispatch object, from the same fetch"
    );
    assert!(failures.is_empty());
}

#[test]
fn a_failed_tag_never_reaches_the_confirmed_set() {
    // The defect this guards: confirming a tag whose content copy failed
    // publishes a root pointing at content that is not at the destination, and
    // C-047's union then makes that pointer permanent.
    let entry = tag_plan("1.2.3", b"index bytes");

    for error in [
        CopyError::ContentMissing {
            content: entry.content.clone(),
        },
        CopyError::PushRejected("507 insufficient storage".to_string()),
        CopyError::DigestMismatch {
            expected: entry.content.clone(),
            actual: ocx_oci::Algorithm::Sha256.hash(b"tampered"),
        },
    ] {
        let mut confirmed = BTreeSet::new();
        let mut objects = BTreeMap::new();
        let mut failures = Vec::new();
        let mut totals = registry_copy::CopyStats::default();

        record_tag(
            "ns/pkg",
            &entry,
            Err(error),
            &mut confirmed,
            &mut objects,
            &mut failures,
            &mut totals,
        )
        .expect("an aggregating failure does not abort the run");

        assert!(confirmed.is_empty(), "a failed tag must not be confirmed");
        assert!(objects.is_empty(), "a failed tag contributes no dispatch object");
        assert_eq!(failures.len(), 1, "the failure is counted and reported");
        assert!(failures[0].starts_with("tag \"1.2.3\": "));
    }
}

#[test]
fn an_abort_during_a_tag_copy_stops_the_run_without_recording_anything() {
    let entry = tag_plan("1.2.3", b"index bytes");
    let mut confirmed = BTreeSet::new();
    let mut objects = BTreeMap::new();
    let mut failures = Vec::new();
    let mut totals = registry_copy::CopyStats::default();

    let error = record_tag(
        "ns/pkg",
        &entry,
        Err(CopyError::Abort(MirrorError::TargetError(
            "destination answered 401".to_string(),
        ))),
        &mut confirmed,
        &mut objects,
        &mut failures,
        &mut totals,
    )
    .expect_err("a non-authoritative destination read aborts the run");

    assert!(matches!(error, MirrorError::TargetError(_)));
    assert!(confirmed.is_empty() && objects.is_empty() && failures.is_empty());
}

#[test]
fn two_tags_sharing_a_dispatch_object_write_it_once() {
    let content = ocx_oci::Algorithm::Sha256.hash(b"shared index");
    let mut confirmed = BTreeSet::new();
    let mut objects = BTreeMap::new();
    let mut failures = Vec::new();
    let mut totals = registry_copy::CopyStats::default();

    for tag in ["1.2.3", "1.2"] {
        record_tag(
            "ns/pkg",
            &registry_copy::TagCopyPlan {
                tag: tag.to_string(),
                content: content.clone(),
            },
            Ok((registry_copy::CopyStats::default(), b"shared index".to_vec())),
            &mut confirmed,
            &mut objects,
            &mut failures,
            &mut totals,
        )
        .expect("no abort");
    }

    assert_eq!(confirmed.len(), 2, "a cascade tag is a tag like any other");
    assert_eq!(objects.len(), 1, "the dispatch object is keyed by digest");
}

// ── Structural guards: the call order IS the contract ───────────────────────

#[test]
fn the_stripped_source_really_drops_the_comments_that_name_these_calls() {
    // The guard on the guards. `registry_sync.rs`'s doc comments name
    // `read_root`, `from_env` and the ordering below; without stripping, every
    // assertion in this section matches its own documentation.
    let raw = include_str!("../registry_sync.rs");
    let stripped = module_source_without_comments();
    assert!(
        raw.contains("`read_root`"),
        "the doc comment naming the forbidden call has moved — re-point this guard"
    );
    assert!(
        !stripped.contains("`read_root`"),
        "comment stripping is what makes the denylists below mean anything"
    );
}

#[test]
fn phase_zero_creates_the_output_tree_before_deriving_any_cache_path() {
    let body = function_body("bootstrap");
    assert_ordered(&body, "create_dir_all", "cache::locks_dir");
    assert_ordered(&body, "create_dir_all", "build_index_store");
}

#[test]
fn collision_detection_runs_over_every_source_before_the_copy_phase() {
    // C-015 is a whole-run property. Folded into the per-source loop, source 1
    // is fully mirrored — hours, gigabytes, roots written — before source 2's
    // expansion reveals the clash.
    let body = function_body("execute_registry_sync");
    assert_ordered(&body, "prepare_source", "detect_collisions");
    assert_ordered(&body, "detect_collisions", "copy_sources");
}

#[test]
fn the_package_write_follows_c030s_order_exactly() {
    let body = function_body("write_package");
    // `root exists ⇒ its dispatch objects exist`. Reversed, a root that lands
    // while a dispatch write does not is skipped forever and `--repair-catalog`
    // cannot help, because `regenerate_catalog` only writes `c/index.json`.
    assert_ordered(&body, "write_dispatch_objects", "merge_root_tags");
    // The README/logo the root's `desc` names sit in the same slot: `root
    // exists ⇒ every object it names exists` covers them, or the mirrored root
    // is the dangling reference the catalog refuses (ocx-mirror#69).
    assert_ordered(&body, "write_dispatch_objects", "write_description_objects");
    assert_ordered(&body, "write_description_objects", "merge_root_tags");
    assert_ordered(&body, "merge_root_tags", "rewrite_root");
    assert_ordered(&body, "rewrite_root", "begin_catalog_transaction");
    // Qualified: `rewrite_root` *contains* `write_root`, so the bare needle
    // matches the line above and the assertion inverts itself.
    assert_ordered(&body, "begin_catalog_transaction", "index_write::write_root(");
    assert_ordered(&body, "index_write::write_root(", "transaction.commit");
    // After the commit, never before: `write_config_json` re-acquires the same
    // source lock rather than inheriting the transaction's, so the inverted
    // order self-deadlocks for the whole lock timeout.
    assert_ordered(&body, "transaction.commit", "write_config_json");
    // The prune is after the commit, never before it: at no point may a
    // published root name an object the prune has already removed
    // (ocx-mirror#71).
    assert_ordered(&body, "transaction.commit", "prune_description_objects");
}

#[test]
fn the_description_objects_are_fetched_before_a_blob_moves_and_only_a_refusal_fails_the_package() {
    let body = function_body("sync_package");
    // Before the tag loop: a root naming an object the source tree does not
    // serve fails its package for a few KB, not after a multi-gigabyte copy
    // it would then refuse to publish. Ahead of the `--dry-run` split too, so
    // a dry run reports the failure a real run would hit.
    assert_ordered(&body, "fetch_description_objects", "tag_copy_plan");
    assert_ordered(&body, "fetch_description_objects", "options.dry_run");
    // C-040's two classes, told apart by variant exactly as `write_failure`
    // does: the source's own bytes refusing to validate fail one package,
    // and a read that did not answer aborts the run.
    let fetch = body
        .find("fetch_description_objects")
        .expect("the description objects are fetched");
    let arms = &body[fetch..];
    let refusal = arms
        .find("Err(MirrorError::ExecutionFailed(messages))")
        .expect("a refusal of upstream bytes is matched by variant");
    let abort = arms
        .find("Err(other) => return Err(other)")
        .expect("every other error propagates");
    assert!(refusal < abort, "the refusal arm must precede the catch-all abort arm");
    assert!(
        arms[..abort].contains("PackageStep::Failed"),
        "a refusal must fail the package, not the run"
    );
}

#[test]
fn the_merge_is_handed_the_confirmed_set_and_never_the_sources_tags() {
    // C-047, and the one defect every `index_write` unit test still passes
    // through: hand `source_root.tags` over instead of `confirmed` and a
    // partial run publishes tags whose content was never copied — while a
    // second run's merge then makes the wrong set permanent.
    let body = function_body("write_package");
    assert!(
        body.contains("merge_root_tags(&source_value, destination_root, confirmed)"),
        "the merge must be handed the confirmed set verbatim"
    );
    assert!(
        !function_body("sync_package").contains("merge_root_tags"),
        "the merge belongs to write_package, which only ever sees `confirmed`"
    );
}

#[test]
fn the_local_root_is_read_uncatalogued_and_a_read_error_is_not_an_absent_root() {
    let body = function_body("sync_package");
    assert!(
        body.contains("read_root_uncatalogued("),
        "the local root must be read uncatalogued"
    );
    assert!(
        !body.contains("store.read_root("),
        "`read_root` opens its own catalog transaction on a straddle and self-deadlocks against this function's"
    );
    // `Ok(None)` and `Err` must not collapse: mapping a failed read to `None`
    // truncates `tags{}` on a corrupt root, which is the deletion C-047 exists
    // to prevent.
    assert!(
        body.contains("Err(error) => {") && body.contains("cannot read the mirrored root document"),
        "a read error must fail its package, not degrade to a first publish"
    );
    assert!(
        !body.contains(".unwrap_or(None)") && !body.contains(".unwrap_or_default()"),
        "a read error must never be swallowed into an absent root"
    );
}

#[test]
fn the_source_read_seam_is_ssrf_guarded_and_never_mirror_rewritten() {
    let body = function_body("source_read_seam");
    assert!(
        body.contains(".ssrf_guard("),
        "the source registry is dialled at a host that came off a foreign index"
    );
    // ocx v0.6.0 deleted `ClientBuilder::from_env`, so the old needle here
    // could no longer match anything — a denylist that cannot fire reads as a
    // passing guard forever (TEST-11). The hazard moved call sites rather than
    // going away: the OCX_MIRRORS map now arrives through `registry_client`,
    // which installs it with `.mirrors(MirrorMap::new(…))`. Deny all three
    // spellings, because the realistic regression is additive — someone adds
    // `.mirrors(…)` beside the surviving `.ssrf_guard(…)`, and the positive
    // assertion above stays green.
    for forbidden in [".mirrors(", "MirrorMap", "registry_client"] {
        assert!(
            !body.contains(forbidden),
            "`{forbidden}` installs the OCX_MIRRORS map, which would dial a host validate_root_host never approved"
        );
    }
}

#[test]
fn the_cache_digest_is_recorded_only_on_a_fully_successful_non_dry_run() {
    // C-039: the recorded digest means "a fully successful run mirrored this
    // exact catalog". Recorded after a partial run, the next run short-circuits
    // past work that never landed.
    let body = function_body("copy_sources");
    assert!(
        body.contains("if !source_failed && !options.dry_run {"),
        "the publish must be guarded by both a clean source pass and a real run"
    );
    assert_ordered(&body, "if !source_failed && !options.dry_run {", "publish_source(");
    assert!(
        !body.contains("record_digest"),
        "the record is serve::publish_source's, once per source after its last write"
    );
}

#[test]
fn the_blob_pool_is_run_scoped_and_the_package_width_is_the_operators_knob() {
    // C-026's ceiling is `max_blobs × largest_blob`, and it holds because ONE
    // pool covers the whole run — which is also why packages may be copied
    // concurrently without moving it. What must not appear is a second pool
    // per source or per package.
    let body = function_body("copy_sources");
    assert!(
        body.contains("let blob_semaphore = Arc::new(Semaphore::new(spec.concurrency.max_blobs));"),
        "the pool is constructed once, outside every loop"
    );
    assert!(
        body.contains("blob_semaphore: Arc::clone(&blob_semaphore)"),
        "each source's context shares that one pool"
    );
    // The width is the operator's, and `fail_fast` overrides it: that flag
    // promises nothing after the first failure is copied, which only a
    // sequential path can keep.
    assert!(
        body.contains("let width = if fail_fast { 1 } else { spec.concurrency.max_packages };"),
        "fail_fast forces width 1"
    );
    // `buffer_unordered`, not `buffered`: a finished-but-unyielded skip must not
    // pin a head slot and collapse the effective width (the incremental-sweep
    // workload `max_packages` exists to speed up). The catalog order the report
    // depends on is restored by the sort, not by the stream combinator.
    assert!(
        body.contains(".buffer_unordered(width)"),
        "the concurrent path yields in completion order under buffer_unordered"
    );
    assert!(
        body.contains("outcomes.sort_by_key(|row| row.position);"),
        "completion order is re-sorted into catalog order before the report is built"
    );
    assert!(
        !body.contains("JoinSet") && !body.contains("tokio::spawn"),
        "the packages stay on one task: the copy's shared state is guarded for concurrent futures, not for a spawned one"
    );
}

#[test]
fn the_source_client_is_seeded_for_the_host_the_pointer_names() {
    // `build_source_client` can only seed the source's *logical* `registry:`
    // (`ocx.sh`); every request the source client makes goes to the physical
    // host the root's pointer names (`ghcr.io`), and the fork's token cache
    // keys on that host. A miss is silent — the request goes out with no
    // `Authorization` header at all, which GHCR answers 401, so before this
    // call the public index was uncopyable from the first referrer query on.
    let body = function_body("sync_package");
    assert!(
        body.contains("registry_copy::ensure_source_auth(context, &source_registry, &credentialed_hosts).await?;"),
        "the physical host's credential is seeded"
    );
    // The host seeded must be the one `OciIdentifier::parse_repository_pointer`
    // read off the root, not the source's logical `registry:` — rebinding it
    // to the latter is exactly the bug this fixed, and it would leave the
    // needle above matching, so pin the provenance too.
    assert_ordered(&body, "OciIdentifier::parse_repository_pointer", "ensure_source_auth");
    // The credential is resolved only for a host the operator named — the
    // source's `registry:` plus its `trusted_hosts` — so a lookalike physical
    // host from a hostile root cannot slug-collide onto a real credential.
    assert!(
        body.contains("source.registry.as_str()") && body.contains("source.trusted_hosts.iter()"),
        "the credentialed-host allow-list is the source's own registry and trusted_hosts"
    );
    assert_ordered(
        &body,
        "ensure_source_auth",
        "for entry in registry_copy::tag_copy_plan(&source_root.tags) {",
    );
}

// ── Behavioural cover for the structural guards above ───────────────────────
//
// `write_package` takes a store and byte slices and touches no network, so the
// whole publish sequence runs against a tempdir. The guards above assert on the
// source text because that is the only tool for a call a unit test cannot
// reach; this child asserts on the *outcome* of the calls that can be reached,
// which is what survives a reformat and what catches a merge handed the right
// set that still gets the union wrong.
#[path = "tests/publish.rs"]
mod publish;

// The repair phase is reachable the same way and for the same reason: it takes
// a spec, an options struct and a store, and touches no network — so what
// `--repair-catalog` writes, and the two cases where it must write nothing, are
// asserted against a real tree rather than against the source text.
#[path = "tests/repair.rs"]
mod repair;

// `--adopt-served-index` returns before any registry is contacted, so the
// whole act runs against a tempdir.
#[path = "tests/adopt.rs"]
mod adopt;

// ── The signing seams ───────────────────────────

#[test]
fn the_served_index_is_decided_before_a_package_is_copied_or_a_signature_removed() {
    // Rows 0, 2, 5, 6 and 7 need no copy, so a refusal must land before
    // the first `copy_one_package` and before anything is removed or staged.
    let body = function_body("copy_sources");
    assert_ordered(&body, "served_index::decide(&served_inputs)", "copy_one_package(");
    assert_ordered(&body, "served_index::decide(&served_inputs)", "remove_stale_signature");
    assert_ordered(&body, "remove_stale_signature", "copy_one_package(");
    assert_ordered(&body, "output_target(", "copy_one_package(");
}

#[test]
fn a_verbatim_run_that_copied_less_than_everything_is_decided_after_the_copy() {
    // Row 3's incomplete case is the one row that needs the copy's outcome.
    let body = function_body("copy_sources");
    assert_ordered(&body, "copy_one_package(", "with_incomplete(true)");
    assert_ordered(&body, "with_incomplete(true)", "publish_source(");
}

#[test]
fn the_staged_tree_is_swapped_in_only_on_a_clean_real_run() {
    let body = function_body("copy_sources");
    assert_ordered(&body, "if !source_failed && !options.dry_run {", "publish_source(");
    // The swap and the record are the writer's, never this loop's.
    assert!(
        !body.contains("stage::swap(") && !body.contains("record_digest"),
        "publish_source swaps and records; the loop must not do either itself"
    );
}

#[test]
fn the_served_index_is_decided_before_the_short_circuit_skips_the_source() {
    // A source whose catalog did not change is still refused when its spec or
    // its served tree would be, so the decision cannot hide behind the skip.
    let body = function_body("copy_sources");
    assert_ordered(
        &body,
        "served_index::decide(&served_inputs)",
        "if prepared.plan.short_circuited {",
    );
    assert_ordered(&body, "if prepared.plan.short_circuited {", "copy_one_package(");
}

#[test]
fn the_served_index_decision_is_fed_the_served_trees_own_signature_probe() {
    // Rows 2 and 7 (the downgrade guards) read `served_signed`. A constant there
    // lets an unsigned upstream replace a signed served tree without a refusal;
    // `decide` itself is a pure function, so only this wiring can lose it.
    let body = function_body("copy_sources");
    assert_ordered(
        &body,
        "let served_signed = stage::served_index_signed(&spec.output, as_name).await?;",
        "ServedIndexInputs::for_source(",
    );
    let inputs = slice_between(&body, "ServedIndexInputs::for_source(", ");");
    assert!(
        inputs.contains("served_signed,"),
        "the decision is handed the probe's answer: {inputs}"
    );
}

#[test]
fn the_upstream_check_runs_on_the_fetched_catalog_before_any_write() {
    let body = function_body("prepare_source<'spec>");
    assert_ordered(&body, "fetch_source_catalog", "probe_signature");
    assert_ordered(&body, "probe_signature", "check_source");
    assert_ordered(&body, "check_source", "plan_source");
}

#[test]
fn a_package_is_verified_for_re_signing_before_a_blob_moves_and_signed_after_the_copy() {
    let body = function_body("sync_package");
    assert_ordered(&body, "verify_before_copy", "copy_manifest_tree(");
    assert_ordered(&body, "copy_manifest_tree(", "sign_after_copy");
    // The mirror's publisher reaches the root only through the root write.
    assert_ordered(&body, "sign_after_copy", "write_package(");
    assert!(
        function_body("write_package").contains("append_publisher"),
        "the publisher is appended in the root write, with the other root mutations"
    );
}

#[test]
fn the_tag_and_platform_subsets_are_applied_inside_the_copy_plan() {
    let body = function_body("sync_package");
    assert_ordered(&body, "is_selected(", "copy_manifest_tree(");
    assert_ordered(&body, "copy_manifest_tree(", "subset_platforms(");
    assert_ordered(&body, "subset_platforms(", "record_tag(");
    assert!(
        body.contains("subset::selected_root(source, &source_root)"),
        "should_skip compares the selected tag set"
    );
    assert_ordered(&body, "selected_root(", "should_skip(");
}

#[test]
fn a_refused_source_ends_the_run_under_fail_fast_and_is_reported_otherwise() {
    let body = function_body("copy_sources");
    let arm = slice_between(&body, "refusal.into_error(", "continue;");
    assert_ordered(arm, "refused_source_report(Some(", "if fail_fast {");
    assert!(
        body.contains("report.first_package_error.get_or_insert(error);\n                break 'sources;"),
        "fail-fast ends the run through the report, keeping the source's own error for the exit code"
    );
}

/// The slice of `text` from `from` to the first `to` after it.
fn slice_between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let start = text.find(from).unwrap_or_else(|| panic!("'{from}' is not in the text"));
    let rest = &text[start..];
    let end = rest
        .find(to)
        .unwrap_or_else(|| panic!("'{to}' does not follow '{from}'"));
    &rest[..end]
}

#[test]
fn a_failed_index_signature_fails_its_source_and_only_a_slugless_failure_aborts() {
    // The signer's failure has a slug, so this arm reports the source failed
    // and the next source still syncs; deleting the slug test, or aborting
    // unconditionally, turns it red.
    let body = function_body("copy_sources");
    let arm = slice_between(
        &body,
        "if let Err(error) = published {",
        "report.sources.push(source_report);",
    );
    assert!(
        arm.contains("if error.slug().is_none() {") && arm.contains("return Err(error);"),
        "only a slugless failure aborts before the report: {arm}"
    );
    assert!(
        arm.contains("ReportedFailure::of(&error)"),
        "a slugged failure is reported on the source"
    );
    // The two halves of that contract: the signer's error has a slug, and a
    // source carrying its failure makes the run exit non-zero.
    let error = MirrorError::IndexSignFailed("ghcr.io index: exited with code 75".into());
    let failure = ReportedFailure::of(&error).expect("a slug");
    let mut failed = source_report("a", false, vec![]);
    failed.index.failure = Some(failure);
    let report = RegistrySyncReport {
        sources: vec![
            failed,
            source_report("b", false, vec![row("ns/pkg", PackageOutcome::Copied)]),
        ],
        ..Default::default()
    };
    assert!(report.has_failures(), "a failed signature exits non-zero");
}

#[test]
fn the_short_circuit_record_is_the_plans_cache_record_never_the_bare_catalog_digest() {
    // `should_skip`'s next-run comparison reads this record, which carries the
    // signing fingerprint; a bare digest never matches it again.
    let body = function_body("copy_sources");
    assert!(
        body.contains("catalog_digest: &prepared.plan.cache_record,"),
        "publish_source records the plan's cache_record"
    );
}

#[test]
fn a_dry_run_creates_no_stage_and_recovers_nothing() {
    let body = function_body("copy_sources");
    // The in-place arm for a dry run comes first, so the staging call is the
    // other arm of the same choice.
    assert_ordered(&body, "OutputTarget::InPlace", "stage::output_target(");
    let run = function_body("execute_registry_sync");
    assert_ordered(&run, "if options.dry_run {", "recover_interrupted_swap(");
    assert_ordered(&run, "interrupted_swap_pending(", "recover_interrupted_swap(");
}

#[test]
fn a_staged_source_writes_through_its_own_store_and_every_abort_discards_the_stage() {
    let body = function_body("copy_sources");
    assert_ordered(&body, "output_target(", "build_index_store(");
    assert_ordered(&body, "build_index_store(", "copy_one_package(");
    // The copy section is one block: its `?` leave through the arm that
    // discards, so no abort after the stage exists can leave it behind. The
    // guard slices to that arm, because the failed-source discard further down
    // would keep a looser one green with this one deleted.
    let arm = slice_between(&body, "let (outcomes, mut stopped_early) = match copied {", "};");
    assert!(
        arm.contains("Err(error) => {") && arm.contains("discard_stage(&target, &spec.output, as_name).await;"),
        "a copy that aborts discards its stage: {arm}"
    );
    assert_ordered(arm, "discard_stage(", "return Err(error);");
    assert_ordered(
        &body,
        "copy_one_package(",
        "let (outcomes, mut stopped_early) = match copied {",
    );
    assert_ordered(&body, "discard_stage(", "publish_source(");
    // Nothing between the stage and that block can abort: the client is built first.
    assert_ordered(&body, "build_source_client(", "output_target(");
}

/// Re-signing is handed the confirmed contents, not the plan the verification built for every tag.
#[test]
fn re_signing_signs_only_what_a_confirmed_tag_pushed() {
    let body = function_body("sync_package");
    assert_ordered(
        &body,
        "resign::retain_confirmed(",
        "resign::sign_after_copy(request, &confirmed_plan)",
    );
}

/// CWE-367: the catalog and signature the check judged are the bytes a verbatim source serves,
/// each fetched once and handed on untouched.
#[test]
fn a_verbatim_source_serves_the_exact_bytes_the_check_judged() {
    let prepare = function_body("prepare_source<'spec>");
    assert_eq!(prepare.matches("fetch_source_catalog(").count(), 1, "one catalog fetch");
    assert_eq!(prepare.matches("probe_signature(").count(), 1, "one signature fetch");
    assert!(
        prepare.contains("catalog_bytes: &catalog_bytes,"),
        "the check judges the fetched bytes"
    );
    assert!(
        prepare.contains("probe: &probe,"),
        "the check judges the fetched signature"
    );
    assert!(
        prepare.contains("SignatureProbe::Present(bytes) => Some(bytes),"),
        "the probe's bytes are kept"
    );
    let copy = function_body("copy_sources");
    assert!(
        copy.contains("catalog: prepared.catalog_bytes.clone(),"),
        "served catalog is the judged one"
    );
    assert!(
        copy.contains("signature: prepared.signature.clone(),"),
        "served signature is the judged one"
    );
}

/// A signature or attestation the destination refused fails its package and the run goes on:
/// `package_failure` aborts only for an error without a slug.
#[test]
fn a_failed_re_signing_fails_the_package_and_not_the_run() {
    let error = MirrorError::ResignSignFailed {
        target: "localhost:5000/ns/pkg@sha256:0".into(),
        code: 75,
    };
    let mut tally = PackageTally::default();

    let step = package_failure(error, &mut tally).expect("a slugged failure does not abort the run");

    assert!(matches!(step, PackageStep::Failed(_)));
    assert_eq!(
        tally.resign.failure.map(|failure| (failure.code, failure.slug)),
        Some((75, "resign_sign_failed"))
    );
}

/// A package that was not re-signed is never skipped: the skip decision waits on the mirror's publisher.
#[test]
fn a_package_whose_re_signing_is_incomplete_is_not_skipped() {
    let body = function_body("sync_package");
    assert_ordered(&body, "resign::names_publisher(", "index_write::should_skip(");
    assert!(body.contains("resign_done &&"), "the skip is gated on the resign state");
}

/// Under `platforms:` the local root names the subset's digests, so no comparison against the
/// upstream's can decide a skip: such a source is never skipped on the root alone.
#[test]
fn a_platform_subset_source_is_never_skipped() {
    let body = function_body("sync_package");
    assert_ordered(&body, "source.platforms.is_none()", "index_write::should_skip(");
}

/// A package with nothing to re-sign never names the publisher, so the gate above would re-copy it
/// forever: once the plan comes back empty, an otherwise current package is skipped.
#[test]
fn a_current_package_with_nothing_to_re_sign_is_skipped() {
    let body = function_body("sync_package");
    assert_ordered(
        &body,
        "resign::verify_before_copy(",
        "current && resign_request.is_some() && resign_plan.is_none()",
    );
}

/// The root check is told the spec-level keys too: a source whose only new key is spec-level
/// must not only warn on a mismatch.
#[test]
fn the_root_check_is_given_the_whole_spec_shape() {
    let body = function_body("sync_package");
    assert_ordered(&body, "check_fetched_root(", "is_today_shape(spec, source)");
}

/// `Live::signing` reads the destination registry off the request; the live backend is only
/// reachable from `test_registry_sync_resign.py`, so the one place it is set is pinned here.
#[test]
fn the_resign_request_names_the_destination_registry() {
    let body = function_body("sync_package");
    assert!(
        body.contains("destination_registry: &spec.target.registry"),
        "sync_package must hand re-signing the mirror's registry"
    );
}

/// Every source pushed onto the report names the index it serves and the verdict on the
/// upstream's, whichever way it left the loop: failed check, refusal, short-circuit, copy.
#[test]
fn every_source_report_is_pushed_with_its_index_verdicts() {
    let body = function_body("copy_sources");
    let mut segments: Vec<&str> = body.split("report.sources.push(source_report)").collect();
    segments.pop();
    assert!(segments.len() >= 5, "found {} push sites", segments.len());
    for (at, segment) in segments.iter().enumerate() {
        assert!(
            segment.contains("served_index = Some(") || segment.contains("refused_source_report("),
            "push site {at} leaves served_index unset"
        );
    }
    // The upstream verdict is set on the way in, ahead of every push after the failed-check one.
    assert_ordered(
        &body,
        "failed_check_report(&error)",
        "index.upstream_index = Some(upstream_report(",
    );
    assert_ordered(
        &body,
        "index.upstream_index = Some(upstream_report(",
        "ServedIndexReport::Unchanged",
    );
}

#[test]
fn a_verbatim_source_carries_each_root_before_the_skip_decision() {
    let body = function_body("sync_package");
    assert_ordered(&body, "check_fetched_root(", "tally.root");
    assert_ordered(&body, "tally.root", "index_write::should_skip(");
}

#[test]
fn the_subset_checks_run_before_the_dry_run_split_and_the_copy() {
    let body = function_body("sync_package");
    assert_ordered(&body, "skip_before_copy(", "if options.dry_run {");
    assert_ordered(&body, "skip_before_copy(", "copy_manifest_tree(");
    assert!(
        body.contains("missing_descriptors_for(") && body.contains("&platform_filter"),
        "a dry run measures what the copy would walk"
    );
}

/// A package the subset leaves no tag writes nothing: the verdict precedes signing, the
/// description tag and the root, so a root an earlier run served stays as it is.
#[test]
fn a_package_with_no_tag_is_decided_before_anything_is_signed_or_written() {
    let body = function_body("sync_package");
    assert_ordered(&body, "if options.dry_run {", "subset::classify_empty(");
    assert_ordered(&body, "subset::classify_empty(", "sign_after_copy(");
    assert_ordered(&body, "subset::classify_empty(", "copy_description(");
    assert_ordered(&body, "subset::classify_empty(", "write_package(");
}

/// The source verdict is taken before the source's index is published or its stage swapped in.
#[test]
fn a_source_the_subset_empties_is_decided_before_it_publishes() {
    let body = function_body("copy_sources");
    assert_ordered(&body, "subset::source_selects_nothing(", "serve::publish_source(");
    assert_ordered(&body, "subset::source_selects_nothing(", "if source_failed {");
}

// ── The served-index report (C-111) ─────────────────────────────────────────

#[test]
fn every_served_mode_reports_what_the_source_serves() {
    use self::served_index::Refusal;
    for (served, reported) in [
        (ServedIndex::Verbatim, ServedIndexReport::Verbatim),
        (ServedIndex::MirrorSigned, ServedIndexReport::MirrorSigned),
        (ServedIndex::DerivedUnsigned, ServedIndexReport::DerivedUnsigned),
        (
            ServedIndex::DerivedUnsignedUnreachable,
            ServedIndexReport::DerivedUnsigned,
        ),
        (ServedIndex::VerbatimIncomplete, ServedIndexReport::Unchanged),
        (ServedIndex::Refused(Refusal::NamedBreak), ServedIndexReport::Refused),
    ] {
        assert_eq!(served_report(served), reported, "{served:?}");
    }
}

// ── Renewal, lazy signing material, the failed-check report ─────────────────

#[test]
fn a_served_tree_without_the_signature_it_must_carry_is_never_short_circuited_past() {
    use ServedIndex::{DerivedUnsigned, MirrorSigned, Verbatim};
    // (served mode, served tree signed, upstream signed) -> missing
    for (served, served_signed, upstream_signed, missing) in [
        (MirrorSigned, false, false, true),
        (MirrorSigned, false, true, true),
        (MirrorSigned, true, false, false),
        (Verbatim, false, true, true),
        (Verbatim, true, true, false),
        (Verbatim, false, false, false),
        (DerivedUnsigned, false, true, false),
    ] {
        assert_eq!(
            served_signature_missing(served, served_signed, upstream_signed),
            missing,
            "{served:?} served_signed={served_signed} upstream_signed={upstream_signed}"
        );
    }
}

#[test]
fn the_renewal_path_reports_the_source_as_not_short_circuited() {
    let body = function_body("copy_sources");
    let arm = slice_between(&body, "if prepared.plan.short_circuited {", "} else {");
    assert!(arm.contains("served_signature_missing("), "{arm}");
    assert!(arm.contains("renewal_due("), "{arm}");
    assert!(
        arm.contains("source_report.short_circuited = false;"),
        "a source that is signed again was not skipped: {arm}"
    );
}

#[test]
fn no_signing_material_is_read_for_a_run_that_serves_no_mirror_signed_index() {
    // Resolving needs the token the spec names, and that token is absent here.
    let temporary = tempfile::tempdir().expect("tempdir");
    let mut spec = spec_with_output(&temporary.path().join("tree"));
    spec.index_sign = serde_yaml_ng::from_str("keyless:\n  identity_token: env://OCX_MIRROR_TEST_ABSENT_TOKEN_VAR\n")
        .map(Some)
        .expect("the index_sign block parses");

    for served in [
        ServedIndex::DerivedUnsigned,
        ServedIndex::Verbatim,
        ServedIndex::VerbatimIncomplete,
    ] {
        let mut signer = None;
        resolve_index_signer(&spec, served, &mut signer).expect("no token is needed for this mode");
        assert!(signer.is_none(), "{served:?} resolves nothing");
    }
    let mut signer = None;
    let error = resolve_index_signer(&spec, ServedIndex::MirrorSigned, &mut signer)
        .expect_err("a mirror-signed index needs the token");
    assert!(matches!(error, MirrorError::SignMaterialMissing { .. }), "{error:?}");
}

#[test]
fn the_signing_material_is_resolved_inside_the_source_loop_and_a_dry_run_validates_it_too() {
    let body = function_body("copy_sources");
    assert_ordered(&body, "'sources: for", "resolve_index_signer(");
    assert_ordered(&body, "resolve_index_signer(", "build_source_client(");
    let at = body.find("resolve_index_signer(").expect("called");
    let before = &body[at.saturating_sub(120)..at];
    assert!(!before.contains("dry_run"), "a dry run resolves it too: {before}");
    assert!(
        !body.contains("resolve_sign_from_env("),
        "the loop resolves through resolve_index_signer only"
    );
}

#[test]
fn a_failed_upstream_check_reports_what_it_found_instead_of_nothing() {
    use report::UpstreamIndexReport as Report;
    for (error, expected) in [
        (
            MirrorError::UpstreamIndexInvalid("x".into()),
            Some(Report::Refuted(ReportedFailure {
                code: 65,
                slug: "upstream_index_invalid",
            })),
        ),
        (
            MirrorError::IndexSignerNotListed("x".into()),
            Some(Report::Refuted(ReportedFailure {
                code: 77,
                slug: "index_signer_not_listed",
            })),
        ),
        (
            MirrorError::UpstreamIndexExpired("x".into()),
            Some(Report::Refuted(ReportedFailure {
                code: 81,
                slug: "upstream_index_expired",
            })),
        ),
        (
            MirrorError::UpstreamIndexUnreachable("x".into()),
            Some(Report::Unreachable),
        ),
        (
            MirrorError::UpstreamIndexSignatureAbsent("x".into()),
            Some(Report::Unsigned),
        ),
        (MirrorError::IndexWriteError("x".into()), None),
    ] {
        assert_eq!(failed_check_report(&error), expected, "{error:?}");
    }
    assert_ordered(
        &function_body("copy_sources"),
        "if let Some(error) = check_failure {",
        "refused_source_report(failed_check_report(&error), &error)",
    );
}

// ── Reusing a tag's copied content ──────────────────────────────────────────

#[test]
fn a_second_tag_of_a_subset_content_reuses_the_replaced_index() {
    let upstream = ocx_oci::Algorithm::Sha256.hash(b"upstream index");
    let replaced = ocx_oci::Algorithm::Sha256.hash(b"subset index");
    let mut held = BTreeMap::new();
    let mut objects = BTreeMap::new();
    assert!(
        already_copied(&held, &objects, &upstream).is_none(),
        "nothing is copied yet"
    );

    // The first tag copied `upstream` and pushed `replaced` in its place.
    held.insert(upstream.clone(), replaced.clone());
    objects.insert(replaced.clone(), b"subset index".to_vec());

    let (digest, bytes) = already_copied(&held, &objects, &upstream).expect("the second tag finds it");
    assert_eq!(digest, &replaced, "the root points at the replaced digest");
    assert_eq!(bytes, b"subset index");
    assert!(
        already_copied(&held, &objects, &replaced).is_none(),
        "keyed by upstream content"
    );
}

// ── Discarding a stage ──────────────────────────────────────────────────────

#[tokio::test]
async fn a_discarded_stage_leaves_the_served_tree_alone() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    std::fs::create_dir_all(output.join("upstream/c")).expect("served");
    std::fs::write(output.join("upstream/c/index.json"), b"served").expect("catalog");
    let stage = output.join(".upstream.stage-abc");
    std::fs::create_dir_all(stage.join("upstream/c")).expect("stage");

    discard_stage(&OutputTarget::InPlace, output, "upstream").await;
    assert!(stage.is_dir(), "an in-place target has no stage to discard");

    discard_stage(&OutputTarget::Staging(stage.clone()), output, "upstream").await;
    assert!(!stage.exists(), "the stage is gone");
    assert_eq!(
        std::fs::read(output.join("upstream/c/index.json")).expect("served"),
        b"served"
    );

    // A directory that is not this source's stage is refused and reported, not removed.
    let other = output.join("not-a-stage");
    std::fs::create_dir_all(&other).expect("other");
    discard_stage(&OutputTarget::Staging(other.clone()), output, "upstream").await;
    assert!(other.is_dir());
}

#[test]
fn no_seam_is_reachable_into_unimplemented() {
    // A panic on a reachable path would turn every existing spec into a crash.
    for source in [
        include_str!("../registry_sync.rs"),
        include_str!("stage.rs"),
        include_str!("subset.rs"),
        include_str!("resign.rs"),
        include_str!("serve.rs"),
        include_str!("index_check.rs"),
    ] {
        let code: String = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains("unimplemented!") && !code.contains("todo!"),
            "a seam panics"
        );
    }
}

#[test]
fn a_mirror_signed_seed_is_judged_before_the_stage_is_written_and_a_dry_run_only_reads() {
    let body = function_body("copy_sources");
    // The guard is read from the record before the target is chosen, and the dry
    // run's arm is the read-only check, never `output_target`.
    assert_ordered(&body, "stage::seed_guard(", "if options.dry_run {");
    let dry = slice_between(
        &body,
        "if options.dry_run {\n            match &seed_guard {",
        "} else {",
    );
    assert!(
        dry.contains("stage::check_served_seed(") && !dry.contains("output_target("),
        "a dry run reads the served tree and stages nothing: {dry}"
    );
    assert_ordered(&body, "stage::check_served_seed(", "stage::output_target(");
}

#[test]
fn an_unrecognized_seed_fails_the_source_and_the_run_goes_on() {
    let body = function_body("copy_sources");
    let arm = slice_between(
        &body,
        "Err(error @ MirrorError::ServedIndexUnrecognized(_)) => {",
        "Err(error) => return Err(error),",
    );
    assert!(
        arm.contains("refused_source_report(")
            && arm.contains("report.sources.push(source_report);")
            && arm.contains("continue;")
            && arm.contains("break 'sources;"),
        "the source is reported refused and the loop moves on, or ends under fail-fast: {arm}"
    );
    // Any other staging failure aborts; fail-fast ends the run through the report.
    assert!(body.contains("Err(error) => return Err(error),"));
    // The report carries the slug and code, so the process exits non-zero.
    let error = MirrorError::ServedIndexUnrecognized("x".into());
    let mut failed = source_report("a", false, vec![]);
    failed.index = refused_source_report(None, &error);
    assert_eq!(
        failed.index.failure.map(|failure| failure.slug),
        Some("served_index_unrecognized")
    );
    let report = RegistrySyncReport {
        sources: vec![
            failed,
            source_report("b", false, vec![row("ns/pkg", PackageOutcome::Copied)]),
        ],
        ..Default::default()
    };
    assert!(report.has_failures(), "the run exits non-zero");
}

#[test]
fn the_seed_guard_reaches_the_staging_call() {
    // `stage::output_target` takes the guard as an `Option`, so passing `None`
    // compiles and keeps every behavioural test green while the served tree
    // is staged unchecked.
    let body = function_body("copy_sources");
    assert!(
        body.contains("stage::output_target(&served, &spec.output, as_name, seed_guard)"),
        "the staging call must carry the seed guard the served tree was judged by"
    );
}
