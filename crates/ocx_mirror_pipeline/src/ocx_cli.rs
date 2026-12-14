// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Driving the `ocx` binary as a subprocess.
//!
//! Both the archive push/describe legs (`command::package::pipeline`) and the
//! pylock env-push leg (`pipeline::python_push`) shell out to `ocx package …`.
//! The whole subprocess boundary lives here at the pipeline layer so every
//! caller shares one implementation: this module owns binary resolution and
//! `OCX_*` env forwarding, [`push`] owns the `ocx package push` invocation and
//! its retry ladder, [`create`] owns `ocx package create`, and [`announce`]
//! owns `ocx package announce`, and [`index_sign`] owns `ocx index sign`.
//!
//! It was previously split — the two helpers here, the invocations inside
//! `command::package::pipeline::push` — which made a command module the owner
//! of plumbing the layer below it needed, and `pipeline::python_push` had to
//! reach upward to get at it.

pub mod announce;
pub mod attest;
pub mod create;
pub mod index_sign;
pub mod inspect;
pub mod push;
pub mod sign;

use std::path::PathBuf;

/// Resolve the path to the `ocx` binary.
///
/// Preference order:
/// 1. `OCX_BINARY_PIN` env var (set by ocx itself when running under `ocx exec`).
/// 2. `"ocx"` on `PATH`.
pub fn resolve_ocx_binary() -> Result<PathBuf, String> {
    if let Ok(pin) = std::env::var("OCX_BINARY_PIN")
        && !pin.is_empty()
    {
        return Ok(PathBuf::from(pin));
    }

    Ok(PathBuf::from("ocx"))
}

/// The `OCX_*` inputs the mirror re-exports into its ocx children.
const FORWARDED_OCX_VARS: &[&str] = &[
    "OCX_HOME",
    "OCX_DEFAULT_REGISTRY",
    "OCX_INSECURE_REGISTRIES",
    "OCX_NO_CONFIG",
    "OCX_PROJECT",
    "OCX_NO_PROJECT",
    "OCX_BINARY_PIN",
    "OCX_NO_UPDATE_CHECK",
    "OCX_NO_MODIFY_PATH",
    // Deliberately NOT `OCX_IDENTITY_TOKEN` / `OCX_KEY_PASSWORD`
    // (adr_mirror_signing.md, C-054). This list is a *forwarding*
    // whitelist for names inherited from this process; the two signing
    // secrets are resolved from `sign:` refs by
    // [`sign::resolve_sign`] — which may name a variable this process
    // never had — and applied per child by [`sign::ocx_child_env`].
    // Adding them here would forward whatever the ambient environment
    // happens to hold under the ocx-owned names, silently overriding the
    // spec on a runner that already sets one.
];

/// Forward the [`FORWARDED_OCX_VARS`] set into a child command. Offline, frozen
/// and the other root-flag narrowings are not in it: they travel in
/// `__OCX_ENV_STATE`, which the child inherits because the mirror never clears
/// a child's environment.
///
/// `OCX_LOG` is the one inherited name removed: ocx 0.7 refuses a set `OCX_LOG`
/// with exit 78, so a stale operator variable would fail every child.
pub fn forward_ocx_env(cmd: &mut tokio::process::Command) {
    cmd.env_remove("OCX_LOG");
    for var in FORWARDED_OCX_VARS {
        if let Ok(val) = std::env::var(var) {
            cmd.env(var, val);
        }
    }
}

/// Why an `ocx --format json` report could not be read.
///
/// The text names the command and, for a version mismatch, both versions and
/// the way out, so an operator holding a newer or older `ocx` than this
/// mirror reads one line instead of a serde error about a missing key.
#[derive(Debug)]
pub struct ReportError(String);

impl std::fmt::Display for ReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReportError {}

/// Read one `ocx --format json` report: check its root `schema_version`
/// against the version this mirror reads, then decode the shape.
///
/// The one place a report's version is judged. A document of another version
/// is refused whole rather than decoded: a renamed key under `#[serde(default)]`
/// would otherwise read as an empty value and the run would carry on with it.
pub fn decode_report<T: serde::de::DeserializeOwned>(
    stdout: &str,
    command: &str,
    expected: u32,
) -> Result<T, ReportError> {
    let value: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| ReportError(format!("ocx '{command}' printed no readable JSON ({e})")))?;
    match value.get("schema_version").and_then(serde_json::Value::as_u64) {
        Some(found) if found == u64::from(expected) => {}
        Some(found) => {
            return Err(ReportError(format!(
                "ocx '{command}' printed schema_version {found}; this ocx-mirror reads [{expected}]. \
                 Install the ocx pinned in ocx.toml, or upgrade ocx-mirror."
            )));
        }
        None => {
            return Err(ReportError(format!(
                "ocx '{command}' printed no schema_version; this ocx-mirror reads [{expected}]. \
                 Install the ocx pinned in ocx.toml, or upgrade ocx-mirror."
            )));
        }
    }
    serde_json::from_value(value).map_err(|e| ReportError(format!("ocx '{command}' printed an unexpected shape: {e}")))
}

/// The `error` object of the document a failing `ocx --format json` prints on
/// stdout. Only the fields the operator needs; `kind` and `detail` are slugs,
/// never secrets.
#[derive(serde::Deserialize)]
struct ErrorBody {
    kind: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(serde::Deserialize)]
struct ErrorDocument {
    error: ErrorBody,
}

/// What to show the operator when an `ocx` child fails: its stderr, or its
/// stdout when stderr said nothing — plus `[kind: detail]` when stdout is an
/// ocx error document (`--format json` failures, ocx >= 0.6.4).
///
/// Older ocx prints no document, so stdout then parses as nothing and the
/// result is exactly the stderr-else-stdout text.
pub fn failure_detail(stderr: &str, stdout: &str) -> String {
    let doc = serde_json::from_str::<ErrorDocument>(stdout.trim())
        .ok()
        .map(|d| d.error);
    let text = match (stderr.trim(), &doc) {
        ("", Some(body)) => body.message.as_deref().unwrap_or("").trim(),
        ("", None) => stdout.trim(),
        (text, _) => text,
    };
    match &doc {
        Some(body) => {
            let tag = match &body.detail {
                Some(detail) => format!("{}: {detail}", body.kind),
                None => body.kind.clone(),
            };
            if text.is_empty() {
                format!("[{tag}]")
            } else {
                format!("{text} [{tag}]")
            }
        }
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests;
