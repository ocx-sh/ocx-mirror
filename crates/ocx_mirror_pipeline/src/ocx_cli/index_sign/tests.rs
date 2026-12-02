// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Unit tests for the `ocx index sign` argv, its child environment and the
//! failure mapping. Offline: `resolve_sign` takes its environment as a closure,
//! and the child is a shell stub on `OCX_BINARY_PIN`.

use std::io;
use std::path::PathBuf;

use ocx_exit::ExitCode;
use ocx_mirror_spec::{KeyConfig, KeyFullConfig, KeylessConfig, Ref, SignConfig};

use super::*;
use crate::ocx_cli::sign::resolve_sign;

const SECRET_TOKEN: &str = "eyJhbGciOi.THE-TOKEN.sig";
const SECRET_PASSPHRASE: &str = "hunter2-passphrase";

fn no_files(_: &Path) -> io::Result<Vec<u8>> {
    Err(io::Error::new(io::ErrorKind::NotFound, "no fixture"))
}

fn env(name: &str) -> Option<OsString> {
    match name {
        "CI_TOKEN" => Some(OsString::from(SECRET_TOKEN)),
        "PASS" => Some(OsString::from(SECRET_PASSPHRASE)),
        "MIRROR_SIGNING_KEY" => Some(OsString::from("key-pem")),
        _ => None,
    }
}

fn key_block(rekor: Option<Ref>) -> ResolvedSign {
    let config = SignConfig {
        keyless: None,
        key: Some(KeyConfig::Full(KeyFullConfig {
            reference: Ref::Env("MIRROR_SIGNING_KEY".into()),
            passphrase: Some(Ref::Env("PASS".into())),
            rekor,
        })),
    };
    resolve_sign(&config, &env, &no_files).expect("resolves")
}

fn keyless_block(fulcio: Option<Ref>, rekor: Option<Ref>) -> ResolvedSign {
    let config = SignConfig {
        keyless: Some(KeylessConfig {
            fulcio,
            rekor,
            identity_token: Some(Ref::Env("CI_TOKEN".into())),
        }),
        key: None,
    };
    resolve_sign(&config, &env, &no_files).expect("resolves")
}

fn words(args: &[OsString]) -> Vec<&str> {
    args.iter().map(|word| word.to_str().expect("utf-8 argv")).collect()
}

// ── argv ────────────────────────────────────────────────────────────────────

#[test]
fn key_mode_names_the_key_reference_as_given_and_refuses_the_rekor_upload() {
    let args = index_sign_args(Path::new("/out/.up.stage-x/up"), "ghcr.io", 45, &key_block(None));
    assert_eq!(
        words(&args),
        [
            "--format",
            "json",
            "index",
            "sign",
            "--key",
            "env://MIRROR_SIGNING_KEY",
            "--no-rekor-upload",
            "--registry",
            "ghcr.io",
            "--expires-in-days",
            "45",
            "/out/.up.stage-x/up",
        ]
    );
}

#[test]
fn key_mode_with_a_rekor_uploads_to_it() {
    let rekor = Some(Ref::Literal("https://rekor.example".into()));
    let args = index_sign_args(Path::new("d"), "ghcr.io", 30, &key_block(rekor));
    let words = words(&args);
    assert!(
        words
            .windows(3)
            .any(|w| w == ["--rekor-upload", "--rekor-url", "https://rekor.example"]),
        "{words:?}"
    );
    assert!(!words.contains(&"--no-rekor-upload"), "{words:?}");
}

#[test]
fn keyless_names_both_endpoints_and_no_token_flag() {
    let fulcio = Some(Ref::Literal("https://fulcio.example".into()));
    let args = index_sign_args(Path::new("d"), "ghcr.io", 30, &keyless_block(fulcio, None));
    let words = words(&args);
    assert!(
        words
            .windows(2)
            .any(|w| w == ["--fulcio-url", "https://fulcio.example"]),
        "{words:?}"
    );
    assert!(
        words
            .windows(2)
            .any(|w| w == ["--rekor-url", "https://rekor.sigstore.dev"]),
        "{words:?}"
    );
    assert!(!words.iter().any(|w| w.starts_with("--identity-token")), "{words:?}");
    assert_eq!(words.last(), Some(&"d"), "the directory is the last word");
}

#[test]
fn no_secret_value_reaches_argv() {
    for sign in [key_block(None), keyless_block(None, None)] {
        let args = index_sign_args(Path::new("d"), "ghcr.io", 30, &sign);
        for word in words(&args) {
            assert!(
                !word.contains(SECRET_TOKEN) && !word.contains(SECRET_PASSPHRASE),
                "a secret reached argv: {word}"
            );
        }
    }
}

// ── the subprocess boundary ─────────────────────────────────────────────────

#[cfg(unix)]
fn stub_ocx(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("stub-ocx");
    std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("script writes");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

/// Run [`run_index_sign`] against a stub `ocx` with `body`.
#[cfg(unix)]
fn run_stub(body: &str, sign: &ResolvedSign, timeout: Duration) -> Result<(), MirrorError> {
    run_stub_with_ambient(body, sign, timeout, &[])
}

/// [`run_stub`] with `ambient` set in this process's environment for the run,
/// as a CI runner would hold them.
#[cfg(unix)]
fn run_stub_with_ambient(
    body: &str,
    sign: &ResolvedSign,
    timeout: Duration,
    ambient: &[(&str, &str)],
) -> Result<(), MirrorError> {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = stub_ocx(dir.path(), body);
    run_with_pin(&script, sign, timeout, ambient)
}

#[cfg(unix)]
fn run_with_pin(
    pin: &Path,
    sign: &ResolvedSign,
    timeout: Duration,
    ambient: &[(&str, &str)],
) -> Result<(), MirrorError> {
    let _env_lock = ocx_mirror_test_support::ocx_env_lock();
    // SAFETY: test-only env vars, serialized by `ocx_env_lock()`.
    unsafe { std::env::set_var("OCX_BINARY_PIN", pin) };
    for (name, value) in ambient {
        // SAFETY: same lock.
        unsafe { std::env::set_var(name, value) };
    }
    let result = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(run_index_sign(sign, Path::new("subtree"), "ghcr.io", 30, timeout));
    // SAFETY: same lock, same variables.
    unsafe { std::env::remove_var("OCX_BINARY_PIN") };
    for (name, _) in ambient {
        // SAFETY: same lock.
        unsafe { std::env::remove_var(name) };
    }
    result
}

/// A failed index signature fails its source and not the run: the error has a
/// slug, which is what the orchestrator's publish arm reads to keep going.
#[cfg(unix)]
#[test]
fn a_failing_child_is_a_slugged_source_failure_carrying_its_code_and_output() {
    let error = run_stub(
        "echo 'rekor unavailable' >&2\nexit 75",
        &keyless_block(None, None),
        Duration::from_secs(30),
    )
    .expect_err("exit 75 is a failed signature");
    assert!(matches!(error, MirrorError::IndexSignFailed(_)), "{error:?}");
    assert_eq!(error.slug(), Some("index_sign_failed"));
    assert_eq!(error.kind_exit_code(), ExitCode::Failure);
    let message = error.to_string();
    assert!(
        message.contains("ghcr.io index")
            && message.contains("exited with code 75")
            && message.contains("rekor unavailable"),
        "{message}"
    );
}

#[cfg(unix)]
#[test]
fn a_child_output_with_a_newline_cannot_forge_a_log_line() {
    let error = run_stub(
        "printf 'first\\n[ERROR] forged' >&2\nexit 1",
        &keyless_block(None, None),
        Duration::from_secs(30),
    )
    .expect_err("exit 1");
    assert!(!error.to_string().contains('\n'), "{error}");
}

#[cfg(unix)]
#[test]
fn a_wrong_passphrase_failure_names_the_specs_own_passphrase_reference() {
    let error = run_stub(
        "echo 'the password in OCX_KEY_PASSWORD is wrong' >&2\nexit 1",
        &key_block(None),
        Duration::from_secs(30),
    )
    .expect_err("exit 1");
    let message = error.to_string();
    // The child's own text stays; the spec's reference is added beside it.
    assert!(message.contains("OCX_KEY_PASSWORD is wrong"), "{message}");
    assert!(
        message.contains("index_sign.key.passphrase: env://PASS"),
        "the spec's reference is named: {message}"
    );
    assert!(!message.contains(SECRET_PASSPHRASE), "{message}");
}

#[cfg(unix)]
#[test]
fn a_child_that_cannot_be_spawned_is_told_apart_from_one_that_failed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let error = run_with_pin(
        &dir.path().join("no-such-ocx"),
        &keyless_block(None, None),
        Duration::from_secs(30),
        &[],
    )
    .expect_err("nothing to spawn");
    assert_eq!(error.slug(), Some("index_sign_failed"));
    assert!(error.to_string().contains("cannot spawn ocx"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_succeeding_child_is_ok() {
    run_stub("exit 0", &keyless_block(None, None), Duration::from_secs(30)).expect("exit 0 is a signed index");
}

#[cfg(unix)]
#[test]
fn the_child_gets_the_token_in_its_environment_and_nowhere_else() {
    let observed = tempfile::tempdir().expect("tempdir");
    let record = observed.path().join("observed");
    run_stub(
        &format!(
            "printf 'env=[%s] argv=[%s]' \"$OCX_IDENTITY_TOKEN\" \"$*\" > '{}'",
            record.display()
        ),
        &keyless_block(None, None),
        Duration::from_secs(30),
    )
    .expect("the stub exits 0");
    let seen = std::fs::read_to_string(&record).expect("the stub recorded what it saw");
    assert!(
        seen.contains(&format!("env=[{SECRET_TOKEN}]")),
        "no token in env: {seen}"
    );
    let argv = seen.split("argv=[").nth(1).expect("argv recorded");
    assert!(!argv.contains(SECRET_TOKEN), "the token reached argv: {seen}");
    assert!(argv.starts_with("--format json index sign "), "{argv}");
}

#[cfg(unix)]
#[test]
fn a_hung_child_is_killed_by_the_timeout() {
    let started = std::time::Instant::now();
    let error = run_stub("sleep 5", &keyless_block(None, None), Duration::from_millis(200))
        .expect_err("a hung signer must not hang the run");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "took {:?}",
        started.elapsed()
    );
    assert_eq!(error.slug(), Some("index_sign_failed"), "{error:?}");
    assert!(error.to_string().contains("timed out"), "{error}");
}

/// A key without a passphrase, so the spec resolves no `OCX_KEY_PASSWORD`.
fn key_block_without_passphrase() -> ResolvedSign {
    let config = SignConfig {
        keyless: None,
        key: Some(KeyConfig::Full(KeyFullConfig {
            reference: Ref::Env("MIRROR_SIGNING_KEY".into()),
            passphrase: None,
            rekor: None,
        })),
    };
    resolve_sign(&config, &env, &no_files).expect("resolves")
}

#[cfg(unix)]
#[test]
fn an_ambient_signing_secret_the_spec_did_not_resolve_never_reaches_the_child() {
    let observed = tempfile::tempdir().expect("tempdir");
    let record = observed.path().join("observed");
    run_stub_with_ambient(
        &format!(
            "printf 'token=[%s] password=[%s]' \"$OCX_IDENTITY_TOKEN\" \"$OCX_KEY_PASSWORD\" > '{}'",
            record.display()
        ),
        &key_block_without_passphrase(),
        Duration::from_secs(30),
        &[
            ("OCX_IDENTITY_TOKEN", "ambient-runner-token"),
            ("OCX_KEY_PASSWORD", "ambient-runner-password"),
        ],
    )
    .expect("the stub exits 0");
    assert_eq!(
        std::fs::read_to_string(&record).expect("the stub recorded what it saw"),
        "token=[] password=[]"
    );
}

#[cfg(unix)]
#[test]
fn the_secrets_the_spec_resolved_win_over_the_ambient_ones() {
    let observed = tempfile::tempdir().expect("tempdir");
    let record = observed.path().join("observed");
    run_stub_with_ambient(
        &format!(
            "printf 'token=[%s] password=[%s]' \"$OCX_IDENTITY_TOKEN\" \"$OCX_KEY_PASSWORD\" > '{}'",
            record.display()
        ),
        &keyless_block(None, None),
        Duration::from_secs(30),
        &[("OCX_IDENTITY_TOKEN", "ambient-runner-token")],
    )
    .expect("the stub exits 0");
    assert_eq!(
        std::fs::read_to_string(&record).expect("recorded"),
        format!("token=[{SECRET_TOKEN}] password=[]")
    );
}
