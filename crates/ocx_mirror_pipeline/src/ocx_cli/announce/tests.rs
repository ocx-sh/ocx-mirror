// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::time::Duration;

use ocx_mirror_spec::AnnounceConfig;

use super::{AnnounceReport, TagSource, invoke_announce};

/// A report from ocx 0.6.3 carries none of the branch fields: it must still
/// parse, and say nothing noteworthy.
#[test]
fn a_legacy_report_parses_and_has_no_branch_note() {
    let report: AnnounceReport = serde_json::from_str(r#"{"status":"updated","pull_request_url":"u"}"#).unwrap();
    assert_eq!(report.branch_note(), None);
}

/// The newer fields deserialize and the note names the noteworthy ones only.
#[test]
fn a_stale_rebuild_is_named() {
    let report: AnnounceReport = serde_json::from_str(
        r#"{"status":"updated","branch_state":"stale","base_sha":"abc","ref_update":"reset",
            "carried":["1.0","2.0"],"pull_request_number":7,"pull_request_author":"octocat",
            "removed":["0.1"],"durable_missing":["0.2","0.3"]}"#,
    )
    .unwrap();
    let note = report.branch_note().unwrap();
    for needle in [
        "stale announce branch rebuilt",
        "branch ref reset",
        "2 tag(s) carried",
        "opened by octocat",
        "1 gone tag(s) removed",
        "2 durable tag(s) missing",
    ] {
        assert!(note.contains(needle), "{needle} missing from: {note}");
    }
}

/// A live branch fast-forwarded is routine: no note.
#[test]
fn a_live_fast_forward_is_silent() {
    let report: AnnounceReport =
        serde_json::from_str(r#"{"status":"updated","branch_state":"live","ref_update":"fast_forward"}"#).unwrap();
    assert_eq!(report.branch_note(), None);
}

/// The child spawned here signs nothing, so the runner's ambient signing secrets stay out.
#[cfg(unix)]
#[test]
fn announce_never_hands_the_ambient_signing_secrets_to_its_child() {
    let _env_lock = ocx_mirror_test_support::ocx_env_lock();
    let dir = tempfile::tempdir().expect("tempdir");
    let script = ocx_mirror_test_support::fake_ocx_recording_secrets(dir.path());
    let _ambient = ocx_mirror_test_support::plant_ambient_signing_secrets();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let config = AnnounceConfig {
        package: "bazelbuild/buildifier".to_string(),
        fork: None,
        index_repo: "ocx-sh/index".to_string(),
        forge: None,
        transport: None,
        schedule: None,
    };
    let _ = rt.block_on(invoke_announce(
        &config,
        &TagSource::FromRegistry,
        None,
        &script,
        Duration::from_secs(5),
    ));
    assert_eq!(
        ocx_mirror_test_support::observed_signing_secrets(dir.path()).as_deref(),
        Some("token=[] password=[]"),
        "a child that signs nothing must not inherit the runner's signing secrets",
    );
}
