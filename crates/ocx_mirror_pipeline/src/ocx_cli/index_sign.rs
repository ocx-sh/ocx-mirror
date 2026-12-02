// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx index sign`: the child that stamps a derived index's catalog with an
//! expiry and writes its detached signature.
//!
//! The mirror derives the index itself; this is the one step it hands to ocx,
//! because the signed statement (subject, registry, expiry) is ocx's format.
//! The flags and secrets come from the same [`ResolvedSign`] the package-sign
//! legs use, so `index_sign:` and `sign:` resolve identically.
//!
//! The identity token travels in the child's environment as
//! `OCX_IDENTITY_TOKEN`, never on argv and never in a file: `ocx index sign`
//! falls back to that variable when it is given no `--identity-token-*` flag
//! (`resolve_override_token`), and [`ocx_child_env`] already applies it.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use futures::future::BoxFuture;
use ocx_mirror_error::MirrorError;

use super::sign::{ResolvedSign, SIGN_TIMEOUT, ocx_child_env};
use super::{failure_detail, forward_ocx_env, resolve_ocx_binary};

/// Signs a staged index subtree.
///
/// A seam so the served-index writers are testable without an `ocx` binary:
/// production is [`OcxIndexSigner`].
pub trait IndexSigner: Send + Sync {
    /// Stamp `<subtree>/c/index.json` with an expiry `expires_in_days` ahead and
    /// write `<subtree>/c/index.json.sigstore.json` for `registry`.
    ///
    /// # Errors
    ///
    /// [`MirrorError::IndexSignFailed`] when the signer fails; the subtree may
    /// then hold a rewritten catalog, which is why callers sign a staged copy.
    fn sign<'a>(
        &'a self,
        subtree: &'a Path,
        registry: &'a str,
        expires_in_days: u32,
    ) -> BoxFuture<'a, Result<(), MirrorError>>;
}

/// [`IndexSigner`] over the `ocx index sign` subprocess.
#[derive(Debug)]
pub struct OcxIndexSigner {
    sign: ResolvedSign,
}

impl OcxIndexSigner {
    pub fn new(sign: ResolvedSign) -> Self {
        Self { sign }
    }
}

impl IndexSigner for OcxIndexSigner {
    fn sign<'a>(
        &'a self,
        subtree: &'a Path,
        registry: &'a str,
        expires_in_days: u32,
    ) -> BoxFuture<'a, Result<(), MirrorError>> {
        Box::pin(run_index_sign(
            &self.sign,
            subtree,
            registry,
            expires_in_days,
            SIGN_TIMEOUT,
        ))
    }
}

/// The `ocx index sign` argv.
///
/// Pure, so the word list is pinned by a unit test. `--format json` makes a
/// failure carry ocx's error document, which [`failure_detail`] reads. The
/// `--fulcio-url`/`--rekor-url`/`--key`/`--rekor-upload` tail is
/// [`ResolvedSign::flags`] verbatim.
pub(crate) fn index_sign_args(dir: &Path, registry: &str, expires_in_days: u32, sign: &ResolvedSign) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--format", "json", "index", "sign"]
        .iter()
        .map(OsString::from)
        .collect();
    args.extend(sign.flags().iter().map(OsString::from));
    args.extend([
        OsString::from("--registry"),
        OsString::from(registry),
        OsString::from("--expires-in-days"),
        OsString::from(expires_in_days.to_string()),
    ]);
    args.push(dir.as_os_str().to_owned());
    args
}

/// The child's output kept in a failure message: bounded, and escaped so a
/// newline or an escape sequence in it cannot forge lines in a CI log (CWE-117).
fn bounded_detail(detail: &str) -> String {
    const LIMIT: usize = 1024;
    format!("{:?}", detail.chars().take(LIMIT).collect::<String>())
}

/// One `ocx index sign` child, bounded by `timeout` and killed on drop.
///
/// Nothing here logs a resolved secret: the argv carries none by construction
/// and the child's output is reproduced through [`failure_detail`] only. That
/// text is ocx's own stderr or error document, which never holds the identity
/// token (`OCX_IDENTITY_TOKEN` is declared a secret in `ocx_env`), and the
/// same text was already logged here before it entered the message.
///
/// The child inherits this process's environment, less the two signing secrets
/// ocx reads by name: only what the spec resolved reaches it, so an ambient
/// `OCX_IDENTITY_TOKEN` or `OCX_KEY_PASSWORD` on the runner never signs under
/// an identity the spec did not name.
///
/// # Errors
///
/// [`MirrorError::IndexSignFailed`] (a source failure, exit class 1) whose
/// message names the cause: the child's exit code and output, a timeout, or a
/// child that cannot be spawned.
pub(crate) async fn run_index_sign(
    sign: &ResolvedSign,
    dir: &Path,
    registry: &str,
    expires_in_days: u32,
    timeout: Duration,
) -> Result<(), MirrorError> {
    let failed = |reason: String| MirrorError::IndexSignFailed(format!("{registry} index: {reason}"));
    let ocx_binary = resolve_ocx_binary().map_err(|e| {
        log::warn!("[index sign] {e}");
        failed(format!("cannot find the ocx binary: {e}"))
    })?;

    let mut cmd = tokio::process::Command::new(&ocx_binary);
    cmd.args(index_sign_args(dir, registry, expires_in_days, sign));
    forward_ocx_env(&mut cmd);
    ocx_child_env(&mut cmd, Some(sign));
    // Tokio leaves a child running when its future is dropped; a timed-out sign
    // would otherwise go on writing into a staging tree the run has abandoned.
    cmd.kill_on_drop(true);

    let output = match tokio::time::timeout(timeout, cmd.output()).await {
        Err(_) => {
            log::warn!("[index sign] {registry} timed out after {}s", timeout.as_secs());
            return Err(failed(format!("ocx index sign timed out after {}s", timeout.as_secs())));
        }
        Ok(Err(e)) => {
            log::warn!("[index sign] failed to spawn ocx: {e}");
            return Err(failed(format!("cannot spawn ocx: {e}")));
        }
        Ok(Ok(output)) => output,
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr); // LOSSY-OK: display
        let stdout = String::from_utf8_lossy(&output.stdout); // LOSSY-OK: display
        let detail = failure_detail(&stderr, &stdout);
        log::warn!("[index sign] {registry}: {detail}");
        let exit = output.status.code().map_or_else(
            || "was stopped by a signal".to_owned(),
            |code| format!("exited with code {code}"),
        );
        // The child names its own variable, which the spec never mentions.
        let origin = match sign.passphrase_ref() {
            Some(reference) if detail.contains("OCX_KEY_PASSWORD") => {
                format!(" (the passphrase comes from index_sign.key.passphrase: {reference})")
            }
            _ => String::new(),
        };
        return Err(failed(format!(
            "ocx index sign {exit}: {}{origin}",
            bounded_detail(&detail)
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "index_sign/tests.rs"]
mod tests;
