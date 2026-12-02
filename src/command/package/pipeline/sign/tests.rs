// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use clap::Parser;

use super::*;
use crate::pipeline::sbom::attach::SbomSource;
use crate::pipeline::sbom::backfill::SbomRow;

fn parse(args: &[&str]) -> Result<Sign, clap::Error> {
    let mut argv = vec!["sign"];
    argv.extend_from_slice(args);
    Sign::try_parse_from(argv)
}

#[test]
fn the_flags_the_rendered_backfill_job_passes_parse() {
    let sign = parse(&[
        "mirror.yml",
        "--dry-run",
        "--tags",
        "1.0.0,2",
        "--sbom-dir",
        ".artifacts/sbom",
    ])
    .expect("the backfill job's argv parses");
    assert_eq!(sign.tags, ["1.0.0", "2"]);
    assert_eq!(sign.sbom_dir, Some(PathBuf::from(".artifacts/sbom")));
    assert!(sign.dry_run);
}

#[test]
fn without_the_new_flags_the_verb_parses_as_it_did() {
    let sign = parse(&[]).expect("no flags");
    assert!(sign.tags.is_empty() && sign.sbom_dir.is_none());
    assert_eq!(sign.spec, PathBuf::from("./mirror.yml"));
}

#[test]
fn tags_outside_the_oci_tag_grammar_are_refused_with_a_usage_error() {
    for bad in ["../x", "a/b", "", "-lead", "has space"] {
        let error = validate_tags(&["1.0.0".to_string(), bad.to_string()]).expect_err(bad);
        assert!(matches!(error, MirrorError::SpecUsageError(_)), "{bad}: {error:?}");
    }
    assert!(validate_tags(&["1.0.0".into(), "latest".into(), "slim-3.13.9".into()]).is_ok());
    assert!(validate_tags(&[]).is_ok());
}

#[tokio::test]
async fn a_bad_tag_is_refused_before_the_spec_is_read() {
    let sign = parse(&["/nonexistent/mirror.yml", "--tags", "../x"]).expect("flags parse");
    let printer = ocx_console::DataInterface::new(ocx_console::Printer::new(false, false));
    let error = sign.execute(&printer).await.expect_err("refused");
    assert!(matches!(error, MirrorError::SpecUsageError(_)), "{error:?}");
}

#[test]
fn a_spec_without_sbom_keeps_the_envelope_it_always_had() {
    let report = BatchReport::default();
    let rendered = render_json(&report, None).expect("renders");
    assert_eq!(
        rendered,
        serde_json::to_string_pretty(&report.envelope()).expect("renders"),
        "byte-identical without sbom:"
    );
    assert!(
        !rendered.contains("sboms_"),
        "no new field for a consumer of the old shape"
    );
}

#[test]
fn a_spec_with_sbom_adds_the_two_counters_and_keeps_the_existing_fields() {
    let report = BatchReport::default();
    let sboms = SbomBackfillReport {
        present: 3,
        rows: vec![
            SbomRow {
                tag: "1.0.0".into(),
                platform: "linux/amd64".into(),
                digest: "sha256:aa".into(),
                outcome: SbomOutcome::Attested(SbomSource::Generated),
            },
            SbomRow {
                tag: "1.0.0".into(),
                platform: "linux/arm64".into(),
                digest: "sha256:bb".into(),
                outcome: SbomOutcome::WouldAttest,
            },
        ],
    };
    let value: serde_json::Value =
        serde_json::from_str(&render_json(&report, Some(&sboms)).expect("renders")).expect("json");
    assert_eq!(value["sboms_attested"], 1, "a would-attest row is not an attestation");
    assert_eq!(value["sboms_present"], 3);
    let old: serde_json::Value = serde_json::to_value(report.envelope()).expect("json");
    assert_eq!(value["summary"], old["summary"]);
    assert_eq!(value["items"], old["items"]);
}

#[tokio::test]
async fn the_signing_job_runs_a_url_index_generator_without_its_credentials() {
    let planted = [
        ("MIRROR_SIGNING_KEY", "sentinel-not-a-secret"),
        ("OCX_AUTH_x_TOKEN", "sentinel-not-a-secret"),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "sentinel-not-a-secret"),
    ];
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let _restore = ocx_mirror_test_support::EnvRestore::set(&planted.map(|(name, value)| (name, Some(value))));
    let dir = tempfile::tempdir().expect("tempdir");
    let spec: MirrorSpec = serde_yaml_ng::from_str(
        r#"
name: tool
target: { registry: ocx.sh, repository: tool }
source:
  type: url_index
  generator:
    command: ["sh", "-c", "env > seen.txt; echo '{\"versions\":{}}'"]
assets:
  linux/amd64: ["tool"]
asset_type: { type: binary, name: tool }
sbom: {}
"#,
    )
    .expect("spec");
    let spec_path = dir.path().join("mirror.yml");

    upstream_sboms(&spec, &spec_path).await.expect("the generator ran");

    let seen = std::fs::read_to_string(dir.path().join("seen.txt")).expect("the generator wrote its environment");
    assert!(seen.lines().any(|line| line.starts_with("PATH=")), "{seen}");
    for (name, _) in planted {
        assert!(!seen.contains(name), "{name} reached the generator:\n{seen}");
    }
    assert!(!seen.contains("sentinel-not-a-secret"), "{seen}");
}

/// Attests everything it is handed; the real one would generate a document.
struct AttestsAll(std::sync::Mutex<Vec<String>>);

impl crate::pipeline::sbom::backfill::SbomAttester for AttestsAll {
    async fn attest(&self, job: &crate::pipeline::sbom::backfill::AttestJob<'_>) -> Result<SbomSource, MirrorError> {
        self.0.lock().expect("lock").push(job.subject.dir_tag().to_string());
        Ok(SbomSource::Generated)
    }
}

#[tokio::test]
async fn a_backfill_row_whose_upstream_sbom_reference_is_refused_fails_and_is_not_attested() {
    let dir = tempfile::tempdir().expect("tempdir");
    let index = r#"{"versions":{
        "1.0.0":{"assets":{"tool":"https://x/tool-1"},"sbom":"https://user:pw@x/1.cdx.json"},
        "2.0.0":{"assets":{"tool":"https://x/tool-2"},"sbom":"https://x/2.cdx.json"}}}"#
        .replace(['\n', ' '], "")
        .replace('"', "\\\"");
    let spec: MirrorSpec = serde_yaml_ng::from_str(&format!(
        r#"
name: tool
target: {{ registry: ocx.sh, repository: tool }}
source:
  type: url_index
  generator:
    command: ["sh", "-c", "echo '{index}'"]
assets:
  linux/amd64: ["tool"]
asset_type: {{ type: binary, name: tool }}
build_timestamp: none
sbom: {{}}
"#
    ))
    .expect("spec");
    let upstream = upstream_sboms(&spec, &dir.path().join("mirror.yml"))
        .await
        .expect("the generator ran");

    let subject = |tag: &str, seed: u8| SbomSubject {
        tags: vec![tag.to_string()],
        scoped_tags: vec![tag.to_string()],
        platform: "linux/amd64".parse().expect("platform"),
        digest: ocx_oci::Algorithm::Sha256.hash([seed]),
        predicate_types: Vec::new(),
    };
    let subjects = [subject("1.0.0", 1), subject("2.0.0", 2)];
    let plan = plan_sboms(&subjects, false);
    let attester = AttestsAll(Default::default());
    let report = backfill_sboms(&plan, &upstream, false, &attester).await;

    assert_eq!(
        report.failure_codes(),
        [i32::from(
            MirrorError::SbomAmbiguous(String::new()).kind_exit_code() as u8
        )],
        "1.0.0 fails with the resolver's refusal: {report:?}"
    );
    assert_eq!(
        *attester.0.lock().expect("lock"),
        ["2.0.0"],
        "the refused version is never attested; the other is unaffected"
    );
}

// ── Keying under every build_timestamp setting ──────────────────────────────

const REFUSED: &str = "https://user:pw@x/refused.cdx.json";

fn doc(name: &str) -> String {
    format!("https://x/{name}.cdx.json")
}

/// Records (tag, upstream document) per attestation.
struct RecordsDocs(std::sync::Mutex<Vec<(String, Option<ocx_mirror_source::url_index::SbomRef>)>>);

impl crate::pipeline::sbom::backfill::SbomAttester for RecordsDocs {
    async fn attest(&self, job: &crate::pipeline::sbom::backfill::AttestJob<'_>) -> Result<SbomSource, MirrorError> {
        self.0
            .lock()
            .expect("lock")
            .push((job.subject.dir_tag().to_string(), job.upstream.clone()));
        Ok(SbomSource::Generated)
    }
}

/// Backfill one subject per entry of `published` (tag, then its cascade) against
/// an upstream listing of `(version, sbom url)` under `build_timestamp`.
async fn backfill_against(
    build_timestamp: &str,
    upstream_versions: &[(&str, &str)],
    published: &[&str],
) -> (crate::pipeline::sbom::backfill::SbomBackfillReport, RecordsDocs) {
    let dir = tempfile::tempdir().expect("tempdir");
    let versions: serde_json::Map<String, serde_json::Value> = upstream_versions
        .iter()
        .map(|(version, sbom)| {
            (
                version.to_string(),
                serde_json::json!({"assets": {"tool": format!("https://x/tool-{version}")}, "sbom": sbom}),
            )
        })
        .collect();
    std::fs::write(
        dir.path().join("index.json"),
        serde_json::json!({ "versions": versions }).to_string(),
    )
    .expect("index");
    let spec: MirrorSpec = serde_yaml_ng::from_str(&format!(
        r#"
name: tool
target: {{ registry: ocx.sh, repository: tool }}
source:
  type: url_index
  generator:
    command: ["cat", "index.json"]
assets:
  linux/amd64: ["tool"]
asset_type: {{ type: binary, name: tool }}
build_timestamp: {build_timestamp}
sbom: {{}}
"#
    ))
    .expect("spec");
    let upstream = upstream_sboms(&spec, &dir.path().join("mirror.yml"))
        .await
        .expect("the generator ran");
    let subjects: Vec<SbomSubject> = published
        .iter()
        .enumerate()
        .map(|(seed, tag)| SbomSubject {
            tags: vec![tag.to_string()],
            scoped_tags: vec![tag.to_string()],
            platform: "linux/amd64".parse().expect("platform"),
            digest: ocx_oci::Algorithm::Sha256.hash([seed as u8]),
            predicate_types: Vec::new(),
        })
        .collect();
    let plan = plan_sboms(&subjects, false);
    let attester = RecordsDocs(Default::default());
    let report = backfill_sboms(&plan, &upstream, false, &attester).await;
    (report, attester)
}

fn ambiguous_code() -> i32 {
    i32::from(MirrorError::SbomAmbiguous(String::new()).kind_exit_code() as u8)
}

fn url(name: &str) -> Option<ocx_mirror_source::url_index::SbomRef> {
    Some(ocx_mirror_source::url_index::SbomRef::Url(doc(name)))
}

#[tokio::test]
async fn none_keeps_two_upstream_builds_of_one_version_apart() {
    let (report, attester) = backfill_against(
        "none",
        &[("1.0.0+a", &doc("a")), ("1.0.0+b", &doc("b"))],
        &["1.0.0_a", "1.0.0_b"],
    )
    .await;
    assert!(report.failure_codes().is_empty(), "{report:?}");
    let attested = attester.0.lock().expect("lock").clone();
    assert_eq!(
        attested,
        [("1.0.0_a".to_string(), url("a")), ("1.0.0_b".to_string(), url("b"))]
    );
}

#[tokio::test]
async fn datetime_finds_the_upstream_sbom_of_a_tag_stamped_at_an_earlier_push() {
    let (_, attester) = backfill_against("datetime", &[("1.0.0", &doc("one"))], &["1.0.0_20200101000000"]).await;
    let attested = attester.0.lock().expect("lock").clone();
    assert_eq!(attested, [("1.0.0_20200101000000".to_string(), url("one"))]);
}

#[tokio::test]
async fn date_finds_the_upstream_sbom_when_the_backfill_runs_on_a_later_day() {
    let (_, attester) = backfill_against("date", &[("1.0.0", &doc("one"))], &["1.0.0_20200101"]).await;
    let attested = attester.0.lock().expect("lock").clone();
    assert_eq!(attested, [("1.0.0_20200101".to_string(), url("one"))]);
}

#[tokio::test]
async fn datetime_fails_the_rows_of_a_refused_version_with_the_ambiguity_code() {
    let (report, attester) = backfill_against("datetime", &[("1.0.0", REFUSED)], &["1.0.0_20200101000000"]).await;
    assert_eq!(report.failure_codes(), [ambiguous_code()], "{report:?}");
    assert!(
        attester.0.lock().expect("lock").is_empty(),
        "a refused version is never attested"
    );
}

#[tokio::test]
async fn datetime_leaves_a_version_alone_when_only_its_build_listing_is_refused() {
    // `1.0.0+abc` already carries a build part: the publish path skips it, so it
    // contributes neither a document nor a refusal.
    let (report, attester) = backfill_against(
        "datetime",
        &[("1.0.0", &doc("one")), ("1.0.0+abc", REFUSED)],
        &["1.0.0_20200101000000"],
    )
    .await;
    assert!(report.failure_codes().is_empty(), "{report:?}");
    let attested = attester.0.lock().expect("lock").clone();
    assert_eq!(attested, [("1.0.0_20200101000000".to_string(), url("one"))]);
}
