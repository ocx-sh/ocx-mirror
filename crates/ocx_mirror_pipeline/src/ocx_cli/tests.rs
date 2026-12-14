// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::*;

/// A parent's `--offline`, `--remote`, `--config` and `--index` travel as
/// `__OCX_ENV_STATE`, not as these variables, so forwarding them would only
/// re-export what the operator typed into a child that already inherits it.
#[test]
fn the_forwarded_names_exclude_every_flag_mirrored_variable() {
    for dead in ["OCX_OFFLINE", "OCX_REMOTE", "OCX_CONFIG", "OCX_INDEX"] {
        assert!(!FORWARDED_OCX_VARS.contains(&dead), "{dead} is no longer forwarded");
    }
}

/// Every forwarded name is one the ocx registry still declares.
#[test]
fn every_forwarded_name_is_declared_by_the_ocx_registry() {
    for name in FORWARDED_OCX_VARS {
        assert!(
            ocx_env::all().any(|var| var.name == *name),
            "{name} is not declared in ocx_env"
        );
    }
}

/// The mirror never clears a child's environment, so the execution state a
/// parent ocx handed down reaches the mirror's ocx children by inheritance.
#[cfg(unix)]
#[tokio::test]
async fn a_spawned_child_inherits_the_execution_state() {
    let state_key = ocx_env::__OCX_ENV_STATE.name;
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let _env = ocx_mirror_test_support::EnvRestore::set(&[(state_key, Some("ocx-state-sentinel"))]);

    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", "printf %s \"$__OCX_ENV_STATE\""]);
    forward_ocx_env(&mut cmd);
    let output = cmd.output().await.expect("spawn sh");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ocx-state-sentinel");
}

/// ocx 0.7 refuses a set `OCX_LOG` with exit 78, so a stale operator variable
/// would fail every child; the mirror drops it at the one spawn choke point.
#[cfg(unix)]
#[tokio::test]
async fn the_ocx_log_variable_never_reaches_a_child() {
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let _env = ocx_mirror_test_support::EnvRestore::set(&[("OCX_LOG", Some("debug"))]);

    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", "printf %s \"${OCX_LOG-unset}\""]);
    forward_ocx_env(&mut cmd);
    let output = cmd.output().await.expect("spawn sh");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "unset");
}

/// A failing sign child's message reaches the operator from whichever stream
/// carried it.
///
/// Under `--format json` ocx reports a failure in its stdout envelope, so a
/// sweep whose every tag failed arrives with an empty stderr — and logging
/// stderr alone left `ERROR signing … failed with exit code 79` as the entire
/// account of what went wrong.
#[test]
fn a_failing_sign_child_is_reported_from_whichever_stream_spoke() {
    let envelope = r#"{"exit_code":79,"data":{"tags":[{"tag":"3.8.0","status":"failed"}]}}"#;

    assert_eq!(
        failure_detail("", envelope),
        envelope,
        "stdout is used when stderr is silent"
    );
    assert_eq!(
        failure_detail("  \n ", envelope),
        envelope,
        "whitespace-only stderr is silent"
    );
    assert_eq!(
        failure_detail("no ambient credential provider\n", envelope),
        "no ambient credential provider",
        "stderr still wins when it has something to say",
    );
    assert_eq!(failure_detail("", ""), "", "both silent is not a panic");
}

/// An ocx >= 0.6.4 error document in stdout adds its kind and detail slug; with
/// silent stderr its message stands in for the text.
#[test]
fn an_error_document_adds_kind_and_detail() {
    let doc = r#"{"schema_version":1,"command":"package push","exit_code":80,"error":{"kind":"auth_error","detail":"oidc_token_rejected","message":"Fulcio rejected token","context":{}}}"#;

    assert_eq!(
        failure_detail("", doc),
        "Fulcio rejected token [auth_error: oidc_token_rejected]"
    );
    assert_eq!(
        failure_detail("boom\n", doc),
        "boom [auth_error: oidc_token_rejected]",
        "stderr text is kept"
    );
}

/// A document without `detail` still names its kind; one without a message and
/// with silent stderr is just the tag.
#[test]
fn an_error_document_without_detail_names_the_kind() {
    let doc = r#"{"error":{"kind":"not_found"}}"#;
    assert_eq!(failure_detail("", doc), "[not_found]");
    assert_eq!(failure_detail("gone", doc), "gone [not_found]");
}

/// Every report reader goes through [`decode_report`], so a version the mirror
/// has never read is refused by name instead of being half-parsed into
/// defaults.
#[test]
fn decode_report_refuses_an_unknown_schema_version() {
    #[derive(Debug, serde::Deserialize)]
    struct Anything {}

    let error = decode_report::<Anything>(r#"{"schema_version":99}"#, "package push", 3)
        .expect_err("version 99 is not readable")
        .to_string();

    assert!(error.contains("package push"), "{error}");
    assert!(error.contains("99"), "{error}");
    assert!(error.contains("[3]"), "{error}");
    assert!(error.contains("upgrade ocx-mirror"), "{error}");
}

#[test]
fn decode_report_refuses_a_document_without_a_schema_version() {
    #[derive(Debug, serde::Deserialize)]
    struct Anything {}

    let error = decode_report::<Anything>("{}", "package inspect", 2)
        .expect_err("an unversioned document is an older ocx")
        .to_string();

    assert!(error.contains("no schema_version"), "{error}");
    assert!(error.contains("upgrade ocx-mirror"), "{error}");
}

#[test]
fn decode_report_reads_the_expected_version_and_names_a_shape_mismatch() {
    #[derive(Debug, serde::Deserialize)]
    struct Row {
        name: String,
    }

    let row: Row = decode_report(r#"{"schema_version":2,"name":"x"}"#, "package pull", 2).expect("version 2 reads");
    assert_eq!(row.name, "x");

    let error = decode_report::<Row>(r#"{"schema_version":2}"#, "package pull", 2)
        .expect_err("a missing key is a shape error")
        .to_string();
    assert!(error.contains("package pull"), "{error}");
    assert!(error.contains("name"), "{error}");

    let error = decode_report::<Row>("not json", "package pull", 2)
        .expect_err("not JSON")
        .to_string();
    assert!(error.contains("package pull"), "{error}");
}
