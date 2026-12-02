// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Local `package sync` and the SBOM: the task carries the resolved upstream
//! SBOM, the command runs in-process over the extracted content, and the
//! minimal SBOM names the hash of the asset the mirror downloaded.

use sha2::Digest as _;

use super::super::*;
use super::support::*;
use crate::mirror_task::SbomTask;
use crate::sbom::attach::{AttachRequest, SbomSource, prepare_sbom, read_asset_sha256};
use ocx_mirror_source::url_index::SbomRef;

fn sbom_config(yaml: &str) -> SbomConfig {
    serde_yaml_ng::from_str(yaml).expect("fixture sbom block parses")
}

fn sbom_task(spec_dir: &Path, config: SbomConfig, upstream: Option<SbomRef>, run_command: bool) -> MirrorTask {
    let mut task = offline_task(spec_dir, BinScanMode::Off, false);
    task.sbom = Some(SbomTask {
        config,
        upstream,
        run_command,
    });
    task
}

fn sha256_of(path: &Path) -> String {
    hex::encode(sha2::Sha256::digest(std::fs::read(path).expect("read asset")))
}

const CDX: &str = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1}"#;

/// The command prints a file only the extracted content has, so the document
/// can only come from a run over that content.
fn command_script() -> String {
    format!(r#"test -f "$OCX_MIRROR_SBOM_CONTENT/bin/tool" || exit 9; printf '%s' '{CDX}' > "$OCX_MIRROR_SBOM_OUTPUT""#)
}

#[cfg(unix)]
#[tokio::test]
async fn a_task_carries_its_resolved_sbom_into_the_attach_request() {
    let dir = spec_dir_declaring("");
    let upstream = SbomRef::Verified {
        url: "https://example.invalid/tool.cdx.json".into(),
        sha256: "ab".repeat(32),
    };
    let task = sbom_task(dir.path(), sbom_config("{}"), Some(upstream.clone()), true);
    let prep = PreparedTask {
        task_dir: dir.path().join("t"),
        bundle_path: dir.path().join("t/bundle.tar.xz"),
        metadata: serde_json::from_str(r#"{"type":"bundle","version":1}"#).expect("metadata"),
        asset_sha256: Some("cd".repeat(32)),
        task,
    };
    let sbom_dir = prep.task_dir.join(SBOM_SUBDIR);
    let config = prep.task.sbom.as_ref().map(|s| &s.config);
    let attest = attestation_of(&prep, &sbom_dir, None, config);
    let request = push::attach_request_for_test(&attest, "reg/x:1.0.0", "1.0.0", "linux/amd64");
    assert_eq!(request.sbom, Some(upstream));
    assert_eq!(request.sbom_dir.as_deref(), Some(sbom_dir.as_path()));
    assert_eq!(request.assets.len(), 1);
    assert_eq!(request.assets[0].sha256, "cd".repeat(32));
}

#[cfg(unix)]
#[tokio::test]
async fn the_command_runs_over_the_content_and_its_document_is_the_attested_source() {
    let dir = spec_dir_declaring("");
    let task_dir = dir.path().join("task");
    let config = sbom_config(&format!(
        "command: [sh, -c, {}]",
        serde_json::to_string(&command_script()).expect("quote")
    ));
    let task = sbom_task(dir.path(), config.clone(), None, true);
    run_prepare_full(&task, &task_dir)
        .await
        .expect("prepare runs the command");

    let mut request = AttachRequest::new(Some(&config), None, "reg/mirror/tool:1.0.0", "1.0.0", "linux/amd64");
    request.sbom_dir = Some(task_dir.join("sbom"));
    let prepared = prepare_sbom(&request).await.expect("prepares").expect("sbom block");
    assert_eq!(prepared.source, SbomSource::Command);
}

#[cfg(unix)]
#[tokio::test]
async fn a_failing_command_fails_the_platform_with_no_minimal_fallback() {
    let dir = spec_dir_declaring("");
    let task_dir = dir.path().join("task");
    let config = sbom_config("command: [sh, -c, 'exit 3']");
    let task = sbom_task(dir.path(), config.clone(), None, true);
    let error = run_prepare_full(&task, &task_dir).await.err().expect("prepare fails");
    let mirror = error
        .downcast_ref::<MirrorError>()
        .unwrap_or_else(|| panic!("a MirrorError, got: {error:#}"));
    assert!(matches!(mirror, MirrorError::SbomCommandFailed(_)), "{mirror}");
    assert_eq!(mirror.kind_exit_code() as i32, 65);
    assert!(
        !sbom_document_path(&task, &task_dir).exists(),
        "no document for a fallback to find"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn the_command_is_skipped_for_a_platform_with_an_upstream_sbom_or_a_ci_prepare() {
    let dir = spec_dir_declaring("");
    let config = sbom_config("command: [sh, -c, 'exit 3']");
    let upstream = Some(SbomRef::Url("https://example.invalid/t.cdx.json".into()));
    let with_upstream = sbom_task(dir.path(), config.clone(), upstream, true);
    run_prepare_full(&with_upstream, &dir.path().join("a"))
        .await
        .expect("an upstream SBOM skips the command");
    let ci = sbom_task(dir.path(), config, None, false);
    run_prepare_full(&ci, &dir.path().join("b"))
        .await
        .expect("the CI prepare leg runs no command");
}

#[cfg(unix)]
#[tokio::test]
async fn prepare_records_the_downloaded_sha256_and_the_minimal_sbom_lists_it() {
    let dir = spec_dir_declaring("");
    let task_dir = dir.path().join("task");
    let task = sbom_task(dir.path(), sbom_config("{}"), None, true);
    assert!(task.asset_digest.is_none(), "no publisher-declared digest");
    let prepared = run_prepare_full(&task, &task_dir).await.expect("prepare");

    let expected = sha256_of(&task_dir.join("asset.tar.xz"));
    assert_eq!(prepared.asset_sha256.as_deref(), Some(expected.as_str()));
    let recorded = read_asset_sha256(&prepared.bundle_path).await.expect("readable");
    assert_eq!(
        recorded.as_deref(),
        Some(expected.as_str()),
        "the CI push reads this file"
    );

    let prep = PreparedTask {
        task_dir: task_dir.clone(),
        bundle_path: task_dir.join("bundle.tar.xz"),
        metadata: prepared.metadata,
        asset_sha256: prepared.asset_sha256,
        task,
    };
    let sbom_dir = prep.task_dir.join(SBOM_SUBDIR);
    let config = prep.task.sbom.as_ref().map(|s| &s.config);
    let attest = attestation_of(&prep, &sbom_dir, None, config);
    let request = push::attach_request_for_test(&attest, "reg/mirror/tool:1.0.0", "1.0.0", "linux/amd64");
    let document = prepare_sbom(&request).await.expect("prepares").expect("sbom block");
    assert_eq!(document.source, SbomSource::Generated);
    let text = String::from_utf8(document.document.bytes).expect("utf8");
    assert!(
        text.contains(&expected),
        "the minimal SBOM names the downloaded hash: {text}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_spec_without_sbom_records_no_asset_hash_file() {
    let dir = spec_dir_declaring("");
    let task_dir = dir.path().join("task");
    let task = offline_task(dir.path(), BinScanMode::Off, false);
    let prepared = run_prepare_full(&task, &task_dir).await.expect("prepare");
    assert!(prepared.asset_sha256.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn the_compiled_metadata_of_a_spec_with_sbom_equals_the_one_without() {
    let dir = spec_dir_declaring("");
    let plain = run_prepare_full(
        &offline_task(dir.path(), BinScanMode::Off, false),
        &dir.path().join("a"),
    )
    .await
    .expect("prepare without sbom");
    let with = run_prepare_full(
        &sbom_task(dir.path(), sbom_config("{}"), None, false),
        &dir.path().join("b"),
    )
    .await
    .expect("prepare with sbom");
    assert!(with.asset_sha256.is_some() && plain.asset_sha256.is_none());
    let sidecar = |task_dir: &str| std::fs::read(dir.path().join(task_dir).join("metadata.json")).expect("sidecar");
    assert_eq!(sidecar("a"), sidecar("b"), "metadata.json stays what create wrote");
}

#[cfg(unix)]
#[tokio::test]
async fn a_planted_credential_in_the_parent_environment_never_reaches_the_command() {
    let dir = spec_dir_declaring("");
    let seen = dir.path().join("seen-env");
    let script = format!(
        r#"env > '{}'; printf '%s' '{CDX}' > "$OCX_MIRROR_SBOM_OUTPUT""#,
        seen.display()
    );
    let config = sbom_config(&format!(
        "command: [sh, -c, {}]",
        serde_json::to_string(&script).expect("quote")
    ));
    let task = sbom_task(dir.path(), config, None, true);
    std::fs::create_dir_all(dir.path().join("task")).expect("task dir");
    staged_asset(&dir.path().join("task").join(&task.asset_name)).await;
    prepare_full_env(
        &task,
        &dir.path().join("task"),
        &[("OCX_AUTH_example_TOKEN", Some("sentinel-not-a-secret"))],
    )
    .await
    .expect("the command ran");
    let environment = std::fs::read_to_string(&seen).expect("the command dumped its environment");
    assert!(!environment.contains("sentinel-not-a-secret"), "{environment}");
    assert!(!environment.contains("OCX_AUTH"), "{environment}");
    assert!(
        environment
            .lines()
            .any(|l| l.starts_with("HOME=") && l.contains("sbom-scratch")),
        "HOME is the scratch home: {environment}"
    );
}
