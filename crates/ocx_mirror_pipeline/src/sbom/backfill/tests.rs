// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! C-012: what the SBOM backfill attests, from which source, and what it
//! leaves alone. Pure: no registry, no `ocx` child, no network.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::sync::Mutex;

use ocx_mirror_spec::{KeylessConfig, Ref, SignConfig};
use serde_json::json;

use super::*;
use crate::ocx_cli::sign::resolve_sign;
use crate::sbom::attach::{dependencies_from_file, dependencies_of, platform_attest_args, prepare_sbom};
use crate::sbom::command::sbom_relative_path;

const TOKEN: &str = "sentinel-not-a-secret";
const REPO: &str = "ghcr.io/o/r/tool";

fn digest(seed: u8) -> Digest {
    ocx_oci::Algorithm::Sha256.hash([seed])
}

fn platform(text: &str) -> Platform {
    text.parse().expect("fixture platform")
}

fn tags(list: &[&str]) -> Vec<String> {
    list.iter().map(|tag| (*tag).to_string()).collect()
}

fn subject(tag_list: &[&str], platform_text: &str, seed: u8, existing: &[&str]) -> SbomSubject {
    SbomSubject {
        tags: tags(tag_list),
        scoped_tags: tags(tag_list),
        platform: platform(platform_text),
        digest: digest(seed),
        predicate_types: tags(existing),
    }
}

fn published(tag: &str, index_seed: u8, children: &[(&str, u8)]) -> PublishedTag {
    PublishedTag {
        tag: tag.to_string(),
        digest: digest(index_seed),
        children: children
            .iter()
            .map(|(text, seed)| (platform(text), digest(*seed)))
            .collect(),
    }
}

fn sbom_config(yaml: &str) -> SbomConfig {
    serde_yaml_ng::from_str(yaml).expect("fixture sbom block parses")
}

fn signer() -> ResolvedSign {
    let env: BTreeMap<&str, &str> = [("TOK", TOKEN)].into();
    let config = SignConfig {
        keyless: Some(KeylessConfig {
            fulcio: None,
            rekor: None,
            identity_token: Some(Ref::Env("TOK".into())),
        }),
        key: None,
    };
    resolve_sign(&config, &|name| env.get(name).map(OsString::from), &|_| {
        Err(std::io::Error::other("no files"))
    })
    .expect("fixture resolves")
}

/// Records the jobs it is handed; fails the ones named in `fail`.
#[derive(Default)]
struct Recorder {
    seen: Mutex<Vec<(String, String)>>,
    fail: Vec<u8>,
}

impl SbomAttester for Recorder {
    async fn attest(&self, job: &AttestJob<'_>) -> Result<SbomSource, MirrorError> {
        self.seen
            .lock()
            .expect("lock")
            .push((job.subject.dir_tag().to_string(), job.subject.platform.to_string()));
        if self.fail.iter().any(|seed| digest(*seed) == job.subject.digest) {
            return Err(MirrorError::SignFailed {
                target: "t".into(),
                code: 75,
            });
        }
        Ok(if job.upstream.is_some() {
            SbomSource::Upstream
        } else {
            SbomSource::Generated
        })
    }
}

impl Recorder {
    fn calls(&self) -> usize {
        self.seen.lock().expect("lock").len()
    }
}

// ── Which subjects are missing an SBOM ──────────────────────────────────────

#[test]
fn the_plan_attests_exactly_the_subjects_without_an_sbom() {
    let subjects = vec![
        subject(&["1.0.0"], "linux/amd64", 1, &[CYCLONEDX_PREDICATE]),
        subject(&["1.0.0"], "linux/arm64", 2, &[]),
        subject(&["1.0.0"], "darwin/arm64", 3, &[SPDX_PREDICATE]),
        // A signature or a provenance attestation is not an SBOM.
        subject(&["1.0.0"], "windows/amd64", 4, &["https://slsa.dev/provenance/v1"]),
    ];
    let plan = plan_sboms(&subjects, false);
    let planned: Vec<_> = plan.attest.iter().map(|s| s.platform.to_string()).collect();
    assert_eq!(planned, ["linux/arm64", "windows/amd64"]);
    assert_eq!(plan.present, 2);
}

#[test]
fn a_fully_attested_repository_plans_nothing() {
    let subjects = vec![
        subject(&["1.0.0"], "linux/amd64", 1, &[CYCLONEDX_PREDICATE]),
        subject(&["1.0.0"], "linux/arm64", 2, &[SPDX_PREDICATE]),
    ];
    let plan = plan_sboms(&subjects, false);
    assert!(plan.attest.is_empty(), "a re-run attests nothing new");
    assert_eq!(plan.present, 2);
}

#[test]
fn force_plans_every_subject_and_still_counts_what_was_present() {
    let subjects = vec![
        subject(&["1.0.0"], "linux/amd64", 1, &[CYCLONEDX_PREDICATE]),
        subject(&["1.0.0"], "linux/arm64", 2, &[]),
    ];
    let plan = plan_sboms(&subjects, true);
    assert_eq!(plan.attest.len(), 2);
    assert_eq!(plan.present, 1);
}

#[test]
fn only_the_predicate_annotation_of_a_referrer_is_read() {
    let descriptor = |annotations: serde_json::Value| -> Descriptor {
        serde_json::from_value(json!({
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "digest": format!("sha256:{}", "a".repeat(64)),
            "size": 1,
            "annotations": annotations,
        }))
        .expect("descriptor")
    };
    let bare: Descriptor = serde_json::from_value(json!({
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "digest": format!("sha256:{}", "b".repeat(64)),
        "size": 1,
    }))
    .expect("descriptor");
    let listed = [
        descriptor(json!({"dev.sigstore.bundle.predicateType": CYCLONEDX_PREDICATE})),
        descriptor(json!({"dev.sigstore.bundle.predicateType": "https://sigstore.dev/cosign/sign/v1"})),
        descriptor(json!({"org.opencontainers.image.created": "now"})),
        bare,
    ];
    assert_eq!(
        predicate_types_of(&listed),
        [CYCLONEDX_PREDICATE, "https://sigstore.dev/cosign/sign/v1"]
    );
}

// ── Which tags are in scope ─────────────────────────────────────────────────

fn cascade() -> Vec<PublishedTag> {
    vec![
        published("1.0.0", 10, &[("linux/amd64", 1), ("linux/arm64", 2)]),
        published("1.0", 10, &[("linux/amd64", 1), ("linux/arm64", 2)]),
        published("1", 10, &[("linux/amd64", 1), ("linux/arm64", 2)]),
        published("latest", 10, &[("linux/amd64", 1), ("linux/arm64", 2)]),
        published("0.9.0", 11, &[("linux/amd64", 3)]),
    ]
}

#[test]
fn a_cascade_collapses_to_one_subject_per_platform_manifest() {
    let subjects = sbom_subjects(&cascade(), &[]);
    assert_eq!(subjects.len(), 3, "two platforms of 1.0.0 plus the one of 0.9.0");
    let current = subjects.iter().find(|s| s.digest == digest(1)).expect("amd64");
    assert_eq!(current.tags, ["1", "1.0", "1.0.0", "latest"]);
    assert_eq!(current.dir_tag(), "1.0.0", "the full version names the files");
}

#[test]
fn tags_restricts_the_subjects_but_not_the_upstream_lookup() {
    let subjects = sbom_subjects(&cascade(), &tags(&["1.0"]));
    assert_eq!(subjects.len(), 2, "only the manifests under 1.0");
    for one in &subjects {
        assert_eq!(one.scoped_tags, ["1.0"]);
        assert_eq!(one.dir_tag(), "1.0", "the files exist under the requested tag only");
        assert!(
            one.tags.contains(&"1.0.0".to_string()),
            "discovery still sees the full version"
        );
    }
}

#[test]
fn a_bare_manifest_is_not_a_subject() {
    assert!(sbom_subjects(&[published("1.0.0", 10, &[])], &[]).is_empty());
}

// ── Where the document comes from ───────────────────────────────────────────

#[test]
fn the_upstream_is_looked_up_under_every_tag_of_the_subject() {
    let one = subject(&["1", "1.0", "1.0.0"], "linux/amd64", 1, &[]);
    let url = SbomRef::Url("https://example.com/up.cdx.json".into());
    let mut upstream = UpstreamSboms::new(&BuildTimestampFormat::None);
    assert_eq!(
        upstream_for(&one, &upstream),
        None,
        "version gone upstream: fall through"
    );
    upstream.insert(("1.0.0".into(), "linux/arm64".into()), url.clone());
    assert_eq!(upstream_for(&one, &upstream), None, "another platform's document");
    upstream.insert(("1.0.0".into(), "linux/amd64".into()), url.clone());
    assert_eq!(upstream_for(&one, &upstream), Some(url));
}

#[test]
fn a_stamp_is_ignored_in_the_key_and_none_keys_exactly() {
    let url = SbomRef::Url("https://example.com/up.cdx.json".into());
    let published = subject(&["1.0.0_20200101000000"], "linux/amd64", 1, &[]);
    let key = ("1.0.0_20990101000000".to_string(), "linux/amd64".to_string());

    for stamp in [BuildTimestampFormat::Datetime, BuildTimestampFormat::Date] {
        let mut upstream = UpstreamSboms::new(&stamp);
        upstream.insert(key.clone(), url.clone());
        assert_eq!(upstream_for(&published, &upstream), Some(url.clone()), "{stamp:?}");
    }
    let mut upstream = UpstreamSboms::new(&BuildTimestampFormat::None);
    upstream.insert(key, url);
    assert_eq!(upstream_for(&published, &upstream), None, "none: exact tags only");
}

#[test]
fn a_variant_prefix_stays_in_the_stamped_key() {
    let url = SbomRef::Url("https://example.com/up.cdx.json".into());
    let mut upstream = UpstreamSboms::new(&BuildTimestampFormat::Datetime);
    upstream.insert(("slim-1.0.0_20990101".into(), "linux/amd64".into()), url.clone());
    let slim = subject(&["slim-1.0.0_20200101"], "linux/amd64", 1, &[]);
    let plain = subject(&["1.0.0_20200101"], "linux/amd64", 2, &[]);
    assert_eq!(upstream_for(&slim, &upstream), Some(url));
    assert_eq!(upstream_for(&plain, &upstream), None);
}

#[test]
fn a_refusal_follows_the_same_key_rule_and_beats_a_found_document() {
    let mut upstream = UpstreamSboms::new(&BuildTimestampFormat::Datetime);
    upstream.insert(
        ("1.0.0_20990101".into(), "linux/amd64".into()),
        SbomRef::Url("https://example.com/up.cdx.json".into()),
    );
    upstream.refuse("1.0.0_20990101".into(), "refused".into());
    let published = subject(&["1.0.0_20200101"], "linux/amd64", 1, &[]);
    assert!(matches!(
        refusal_for(&published, &upstream),
        Some(MirrorError::SbomAmbiguous(message)) if message == "refused"
    ));
}

#[test]
fn two_different_documents_on_one_key_fail_that_platform_only_and_name_no_url() {
    let mut upstream = UpstreamSboms::new(&BuildTimestampFormat::Datetime);
    let first = SbomRef::Url("https://example.com/first.cdx.json".into());
    let key = |platform: &str| ("1.0.0_20990101".to_string(), platform.to_string());
    upstream.insert(key("linux/amd64"), first.clone());
    upstream.insert(key("linux/amd64"), first.clone());
    upstream.insert(
        key("linux/amd64"),
        SbomRef::Url("https://example.com/second.cdx.json".into()),
    );
    upstream.insert(key("linux/arm64"), first);

    let amd64 = subject(&["1.0.0_20200101"], "linux/amd64", 1, &[]);
    let arm64 = subject(&["1.0.0_20200101"], "linux/arm64", 2, &[]);
    let Some(MirrorError::SbomAmbiguous(message)) = refusal_for(&amd64, &upstream) else {
        panic!("the conflicting key is refused");
    };
    assert!(!message.contains("example.com"), "{message}");
    assert!(
        refusal_for(&arm64, &upstream).is_none(),
        "another platform is unaffected"
    );
}

#[test]
fn the_request_targets_the_digest_and_carries_the_digest_and_upstream() {
    let config = sbom_config("{}");
    let sign = signer();
    let mut one = subject(&["1.0.0"], "linux/amd64", 1, &[]);
    one.scoped_tags = tags(&["1.0.0"]);
    let url = SbomRef::Url("https://example.com/up.cdx.json".into());
    let job = AttestJob {
        subject: &one,
        upstream: Some(url.clone()),
    };
    let target_ref = format!("{REPO}@{}", one.digest);
    let request = attach_request(
        &config,
        &sign,
        &target_ref,
        "linux/amd64",
        &job,
        None,
        Recorded::default(),
    );
    assert_eq!(
        request.target_ref,
        format!("{REPO}@{}", one.digest),
        "a digest, never a tag"
    );
    assert_eq!(
        request.manifest_digest.map(str::to_string),
        Some(one.digest.to_string())
    );
    assert_eq!(request.version, "1.0.0");
    assert_eq!(request.sbom, Some(url));
    assert!(request.dependencies.is_empty());
}

#[tokio::test]
async fn without_an_upstream_the_sbom_dir_file_is_read_before_the_minimal_generator() {
    let dir = tempfile::tempdir().expect("dir");
    let config = sbom_config("command: [gen]");
    let sign = signer();
    let one = subject(&["1.0.0"], "linux/amd64", 1, &[]);
    let job = AttestJob {
        subject: &one,
        upstream: None,
    };
    let target_ref = format!("{REPO}@{}", one.digest);
    let request = attach_request(
        &config,
        &sign,
        &target_ref,
        "linux/amd64",
        &job,
        Some(dir.path().into()),
        Recorded::default(),
    );

    // No file yet and a command promised: the job contract was broken, and
    // nothing falls through to the minimal generator.
    assert!(prepare_sbom(&request).await.is_err());

    let path = dir
        .path()
        .join(sbom_relative_path("1.0.0", &platform("linux/amd64")).expect("legal"));
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let document = json!({"bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1});
    std::fs::write(&path, serde_json::to_vec(&document).expect("json")).expect("write");
    let prepared = prepare_sbom(&request).await.expect("prepared").expect("some");
    assert_eq!(prepared.source, SbomSource::Command);
}

#[tokio::test]
async fn the_minimal_document_names_the_target_manifest_digest() {
    let config = sbom_config("{}");
    let sign = signer();
    let one = subject(&["1.0.0"], "linux/amd64", 1, &[]);
    let job = AttestJob {
        subject: &one,
        upstream: None,
    };
    let target_ref = format!("{REPO}@{}", one.digest);
    let request = attach_request(
        &config,
        &sign,
        &target_ref,
        "linux/amd64",
        &job,
        None,
        Recorded::default(),
    );
    let prepared = prepare_sbom(&request).await.expect("prepared").expect("some");
    assert_eq!(prepared.source, SbomSource::Generated);
    let text = String::from_utf8(prepared.document.bytes).expect("utf8");
    assert!(
        // The purl percent-encodes the colon of the digest.
        text.contains(&one.digest.to_string().replace(':', "%3A")),
        "purl carries the manifest digest"
    );
}

#[test]
fn the_attest_argv_targets_the_digest_without_a_platform_flag_or_a_secret() {
    let sign = signer();
    let one = digest(1);
    let target_ref = format!("{REPO}@{one}");
    let args = platform_attest_args(
        &target_ref,
        "linux/amd64",
        std::path::Path::new("/tmp/sbom.json"),
        crate::ocx_cli::attest::PredicateKind::CycloneDx,
        &sign,
    );
    let words: Vec<String> = args.iter().map(|word| word.to_string_lossy().into_owned()).collect();
    assert_eq!(words.last().map(String::as_str), Some(target_ref.as_str()));
    assert!(
        !words.iter().any(|word| word == "-p"),
        "a digest already names the platform manifest"
    );
    assert!(words.iter().all(|word| !word.contains(TOKEN)), "no secret in the argv");
}

// ── What runs ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_run_attests_the_missing_ones_and_reports_each() {
    let subjects = vec![
        subject(&["1.0.0"], "linux/amd64", 1, &[CYCLONEDX_PREDICATE]),
        subject(&["1.0.0"], "linux/arm64", 2, &[]),
    ];
    let plan = plan_sboms(&subjects, false);
    let recorder = Recorder::default();
    let report = backfill_sboms(
        &plan,
        &UpstreamSboms::new(&BuildTimestampFormat::None),
        false,
        &recorder,
    )
    .await;
    assert_eq!(recorder.calls(), 1);
    assert_eq!(report.attested(), 1);
    assert_eq!(report.present, 1);
    assert_eq!(report.rows[0].outcome, SbomOutcome::Attested(SbomSource::Generated));
    assert_eq!(report.rows[0].digest, digest(2).to_string());
}

#[tokio::test]
async fn a_dry_run_reports_the_plan_and_never_calls_the_attester() {
    let subjects = vec![subject(&["1.0.0"], "linux/arm64", 2, &[])];
    let plan = plan_sboms(&subjects, false);
    let recorder = Recorder::default();
    let report = backfill_sboms(&plan, &UpstreamSboms::new(&BuildTimestampFormat::None), true, &recorder).await;
    assert_eq!(recorder.calls(), 0, "dry-run attests nothing and writes nothing");
    assert_eq!(report.attested(), 0);
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].outcome, SbomOutcome::WouldAttest);
}

#[tokio::test]
async fn a_failure_fails_its_subject_with_its_code_and_the_rest_still_run() {
    let subjects = vec![
        subject(&["1.0.0"], "linux/amd64", 1, &[]),
        subject(&["1.0.0"], "linux/arm64", 2, &[]),
    ];
    let plan = plan_sboms(&subjects, false);
    let recorder = Recorder {
        fail: vec![1],
        ..Recorder::default()
    };
    let report = backfill_sboms(
        &plan,
        &UpstreamSboms::new(&BuildTimestampFormat::None),
        false,
        &recorder,
    )
    .await;
    assert_eq!(recorder.calls(), 2);
    assert_eq!(report.failure_codes(), [75]);
    assert_eq!(report.attested(), 1);
}

#[tokio::test]
async fn the_resolved_upstream_reaches_the_attester() {
    let subjects = vec![subject(&["1", "1.0.0"], "linux/amd64", 1, &[])];
    let plan = plan_sboms(&subjects, false);
    let mut upstream = UpstreamSboms::new(&BuildTimestampFormat::None);
    upstream.insert(
        ("1.0.0".into(), "linux/amd64".into()),
        SbomRef::Url("https://example.com/up.cdx.json".into()),
    );
    let report = backfill_sboms(&plan, &upstream, false, &Recorder::default()).await;
    assert_eq!(report.rows[0].outcome, SbomOutcome::Attested(SbomSource::Upstream));
}

const DEPENDENCY_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";

#[tokio::test]
async fn a_backfilled_minimal_sbom_equals_the_push_time_one_for_a_package_with_a_dependency() {
    let metadata = format!(
        r#"{{"type":"bundle","version":1,"dependencies":[{{"identifier":"ocx.sh/python:3.13@sha256:{DEPENDENCY_DIGEST}"}}]}}"#
    );
    let timestamp = "2026-01-02T03:04:05Z".to_string();
    let config = sbom_config("{}");
    let sign = signer();
    let one = subject(&["1.0.0"], "linux/amd64", 1, &[]);
    let target_ref = format!("{REPO}@{}", one.digest);

    // Push time: the compiled sidecar file, read by `dependencies_from_file`.
    let dir = tempfile::tempdir().expect("dir");
    let sidecar = dir.path().join("metadata.json");
    std::fs::write(&sidecar, &metadata).expect("write");
    let mut pushed = AttachRequest::new(Some(&config), Some(&sign), &target_ref, "1.0.0", "linux/amd64");
    pushed.dependencies = dependencies_from_file(&sidecar).await.expect("sidecar parses");
    pushed.build_timestamp = Some(timestamp.clone());
    pushed.manifest_digest = Some(&target_ref[target_ref.find('@').expect("digest ref") + 1..]);

    // Backfill: the manifest's config blob, parsed as the registry read does.
    let published: ocx_package::metadata::Metadata = serde_json::from_str(&metadata).expect("blob parses");
    let job = AttestJob {
        subject: &one,
        upstream: None,
    };
    let backfilled = attach_request(
        &config,
        &sign,
        &target_ref,
        "linux/amd64",
        &job,
        None,
        Recorded {
            dependencies: dependencies_of(&published),
            build_timestamp: Some(timestamp),
        },
    );

    let pushed = prepare_sbom(&pushed).await.expect("prepared").expect("some");
    let backfilled = prepare_sbom(&backfilled).await.expect("prepared").expect("some");
    let text = String::from_utf8(backfilled.document.bytes.clone()).expect("utf8");
    assert!(
        text.contains("pkg:oci/python@sha256%3A1111"),
        "the dependency is listed: {text}"
    );
    assert_eq!(backfilled.document.bytes, pushed.document.bytes, "byte for byte");
}
