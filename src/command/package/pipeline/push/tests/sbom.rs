// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The push verb's SBOM seam, end to end against a stand-in `ocx`: the document
//! is produced before the push and rides `--sbom`, a broken job contract
//! publishes nothing, and a spec without `sbom:` pushes as it always did.

use super::super::*;
use super::support::*;
use tempfile::tempdir;

const VERSION: &str = "3.7.0";
const PLATFORM: &str = "linux/amd64";
const DEPENDENCY_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";

/// The keyless fixture, plus the `sbom:` block under test.
fn spec_with(dir: &Path, sbom_block: &str) -> PathBuf {
    let base = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/mirror-sign-keyless.yml"
    ))
    .expect("fixture");
    let path = dir.join("mirror.yml");
    std::fs::write(&path, format!("{base}{sbom_block}")).unwrap();
    path
}

/// A stand-in `ocx` that logs argv, copies the file named by `--sbom`, and
/// answers every call like a push.
#[cfg(unix)]
fn fake_ocx(dir: &Path, log: &Path, capture: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("fake-ocx-sbom");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\nprev=''\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"--sbom\" ]; then cp \"$a\" '{capture}'; fi\n  prev=\"$a\"\ndone\necho '{report}'\n",
            log = log.display(),
            capture = capture.display(),
            report = ocx_mirror_test_support::push_report_json(&[]),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

struct Staged {
    junit: tempfile::TempDir,
    bundles: tempfile::TempDir,
}

/// One green platform with its bundle and the compiled sidecar beside it,
/// which pins one OCX dependency by digest.
fn stage() -> Staged {
    let junit = tempdir().unwrap();
    let bundles = tempdir().unwrap();
    write_junit(
        junit.path(),
        VERSION,
        "linux_amd64",
        "_native_",
        &passing_junit(VERSION, PLATFORM, "_native_"),
    );
    std::fs::write(
        bundles.path().join(format!("bundle-{VERSION}-linux_amd64.tar.xz")),
        b"x",
    )
    .unwrap();
    std::fs::write(
        bundles.path().join(format!("bundle-{VERSION}-linux_amd64-metadata.json")),
        format!(
            r#"{{"type":"bundle","version":1,"dependencies":[{{"identifier":"ocx.sh/python:3.13@sha256:{DEPENDENCY_DIGEST}"}}]}}"#
        ),
    )
    .unwrap();
    Staged { junit, bundles }
}

/// A plan naming the platform's asset by URL and sha256, no upstream SBOM.
fn write_plan(dir: &Path) -> PathBuf {
    let plan = serde_json::json!({
        "schema_version": 4,
        "has_new": true,
        "target": "ocx.sh/shfmt",
        "ocx_mirror_rev": null,
        "versions": [{
            "version": VERSION,
            "platforms": [PLATFORM],
            "kind": "new",
            "source_version": VERSION,
            "assets": [{
                "platform": PLATFORM,
                "asset_name": "shfmt_v3.7.0_linux_amd64",
                "url": "https://example.com/shfmt_v3.7.0_linux_amd64",
                "digest": format!("sha256:{}", "ab".repeat(32)),
            }],
        }],
    });
    let path = dir.join("plan.json");
    std::fs::write(&path, plan.to_string()).unwrap();
    path
}

#[cfg(unix)]
fn run(
    spec: PathBuf,
    staged: &Staged,
    summary: &Path,
    script: &Path,
    sbom_dir: Option<PathBuf>,
    plan: Option<PathBuf>,
) -> Result<(), MirrorError> {
    // SAFETY: test-only process env, serialised by the caller's lock.
    unsafe { std::env::set_var("OCX_BINARY_PIN", script) };
    let printer = ocx_console::DataInterface::new(ocx_console::Printer::new(false, false));
    let cmd = Push {
        spec,
        bundles_dir: staged.bundles.path().to_path_buf(),
        junit_dir: staged.junit.path().to_path_buf(),
        write_summary: summary.to_path_buf(),
        sbom_dir,
        plan,
        plan_sha256: None,
    };
    let result = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(async { cmd.execute(&printer).await });
    // SAFETY: cleanup so neighbouring tests don't inherit the pin.
    unsafe { std::env::remove_var("OCX_BINARY_PIN") };
    result
}

fn summary_json(path: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn push_lines(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("package push"))
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
#[test]
fn a_minimal_sbom_rides_the_push_and_names_the_asset_and_the_dependency() {
    let _env_lock = job_url_env_lock();
    let dir = tempdir().unwrap();
    let (log, capture, summary) = (
        dir.path().join("log"),
        dir.path().join("captured.json"),
        dir.path().join("run-summary.json"),
    );
    let script = fake_ocx(dir.path(), &log, &capture);
    let staged = stage();
    let plan = write_plan(dir.path());

    run(
        spec_with(dir.path(), "sbom: {}\n"),
        &staged,
        &summary,
        &script,
        None,
        Some(plan),
    )
    .expect("the run is green");

    let pushes = push_lines(&log);
    assert_eq!(pushes.len(), 1, "{pushes:?}");
    assert!(
        pushes[0].contains(" --sign") && pushes[0].contains(" --sbom "),
        "{}",
        pushes[0]
    );
    let document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&capture).expect("--sbom file read")).unwrap();
    assert_eq!(document["bomFormat"], "CycloneDX");
    let text = document.to_string();
    assert!(
        text.contains(&"ab".repeat(32)),
        "the downloaded asset's sha256 is named: {text}"
    );
    assert!(
        text.contains("pkg:oci/python@sha256%3A"),
        "the pinned dependency is named: {text}"
    );
    let summary = summary_json(&summary);
    assert_eq!(
        summary["versions"][0]["sbom_sources"][PLATFORM], "generated",
        "{summary}"
    );
}

#[cfg(unix)]
#[test]
fn a_command_spec_without_its_document_publishes_nothing_and_fails_65() {
    let _env_lock = job_url_env_lock();
    let dir = tempdir().unwrap();
    let (log, capture, summary) = (
        dir.path().join("log"),
        dir.path().join("captured.json"),
        dir.path().join("run-summary.json"),
    );
    let script = fake_ocx(dir.path(), &log, &capture);
    let staged = stage();
    let plan = write_plan(dir.path());
    let empty_sbom_dir = tempdir().unwrap();

    let result = run(
        spec_with(dir.path(), "sbom:\n  command: [\"gen\"]\n"),
        &staged,
        &summary,
        &script,
        Some(empty_sbom_dir.path().to_path_buf()),
        Some(plan),
    );

    assert!(result.is_err(), "a broken job contract fails the run");
    assert!(
        push_lines(&log).is_empty(),
        "no push, so no tag: {:?}",
        push_lines(&log)
    );
    let summary = summary_json(&summary);
    let failure = &summary["versions"][0]["platforms_failed"][0];
    assert_eq!(failure["reason"], "sbom_command_failed", "{summary}");
    assert_eq!(failure["exit_code"], 65);
}

#[cfg(unix)]
#[test]
fn the_command_document_is_stamped_by_the_push_before_it_rides_sbom() {
    let _env_lock = job_url_env_lock();
    let dir = tempdir().unwrap();
    let (log, capture, summary) = (
        dir.path().join("log"),
        dir.path().join("captured.json"),
        dir.path().join("run-summary.json"),
    );
    let script = fake_ocx(dir.path(), &log, &capture);
    let staged = stage();
    let plan = write_plan(dir.path());
    let sbom_dir = tempdir().unwrap();
    let file = sbom_dir.path().join(VERSION).join("linux-amd64.cdx.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"metadata":{"properties":[{"name":"ocx-mirror:sbom-source","value":"upstream"}]}}"#,
    )
    .unwrap();

    run(
        spec_with(dir.path(), "sbom:\n  command: [\"gen\"]\n"),
        &staged,
        &summary,
        &script,
        Some(sbom_dir.path().to_path_buf()),
        Some(plan),
    )
    .expect("the run is green");

    let captured: serde_json::Value = serde_json::from_slice(&std::fs::read(&capture).unwrap()).unwrap();
    assert_eq!(
        captured["metadata"]["properties"],
        serde_json::json!([{"name": "ocx-mirror:sbom-source", "value": "command"}])
    );
    assert_eq!(
        summary_json(&summary)["versions"][0]["sbom_sources"][PLATFORM],
        "command"
    );
}

#[cfg(unix)]
#[test]
fn a_spec_with_sbom_and_no_plan_is_refused_instead_of_skipping_the_upstream() {
    let _env_lock = job_url_env_lock();
    let dir = tempdir().unwrap();
    let script = fake_ocx(dir.path(), &dir.path().join("log"), &dir.path().join("captured.json"));
    let staged = stage();

    let error = run(
        spec_with(dir.path(), "sbom: {}\n"),
        &staged,
        &dir.path().join("run-summary.json"),
        &script,
        None,
        None,
    )
    .expect_err("refused");
    assert!(matches!(error, MirrorError::SpecUsageError(_)), "{error}");
    assert!(push_lines(&dir.path().join("log")).is_empty());
}

#[cfg(unix)]
#[test]
fn a_spec_without_sbom_pushes_without_the_flag_and_records_no_source() {
    let _env_lock = job_url_env_lock();
    let dir = tempdir().unwrap();
    let (log, capture, summary) = (
        dir.path().join("log"),
        dir.path().join("captured.json"),
        dir.path().join("run-summary.json"),
    );
    let script = fake_ocx(dir.path(), &log, &capture);
    let staged = stage();

    run(spec_with(dir.path(), ""), &staged, &summary, &script, None, None).expect("the run is green");

    let pushes = push_lines(&log);
    assert_eq!(pushes.len(), 1);
    assert!(!pushes[0].contains("--sbom"), "{}", pushes[0]);
    assert!(!capture.exists());
    assert!(summary_json(&summary)["versions"][0].get("sbom_sources").is_none());
}
