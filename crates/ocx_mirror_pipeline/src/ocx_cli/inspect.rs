// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The `ocx package inspect` subprocess: the platform-leaf candidates behind a
//! tag.
//!
//! How a registry name reaches its packages is `ocx`'s configuration, not the
//! mirror's: `ocx.sh` is not an OCI registry host but a published index that
//! redirects each repository, and the index's signature policy applies while
//! it is read. Driving `ocx` resolves the name exactly as a client will, where
//! an in-process registry client asked `ocx.sh/v2/…` and got the website.

use std::time::Duration;

use ocx_oci::{PackageRef, Platform};

use super::{decode_report, failure_detail, forward_ocx_env, resolve_ocx_binary, sign::ocx_child_env};

/// How long one `ocx package inspect` may run before it is killed: a
/// backstop against a stalled registry connection, not a throughput bound.
const INSPECT_TIMEOUT: Duration = Duration::from_secs(120);

/// The `package inspect` report version this mirror reads.
const INSPECT_REPORT_VERSION: u32 = 2;

#[derive(serde::Deserialize)]
struct InspectReport {
    packages: Vec<InspectedPackage>,
}

#[derive(serde::Deserialize)]
struct InspectedPackage {
    /// Absent when the reference is a single manifest, not an image index.
    #[serde(default)]
    candidates: Vec<Candidate>,
}

#[derive(serde::Deserialize)]
struct Candidate {
    /// The identifier as written, plus the leaf's `@sha256:` digest.
    #[serde(rename = "pinned_identifier")]
    pinned: String,
    platform: Platform,
}

/// The `(leaf identifier, platform)` pairs behind `identifier`'s tag, empty
/// when the reference is not an image index.
///
/// # Errors
///
/// A descriptive string when `ocx` fails to spawn, times out, exits non-zero
/// or prints a document that does not parse.
pub async fn inspect_candidates(identifier: &str) -> Result<Vec<(PackageRef, Platform)>, String> {
    let requested =
        PackageRef::parse(identifier).map_err(|e| format!("invalid package reference '{identifier}': {e}"))?;
    let mut cmd = tokio::process::Command::new(resolve_ocx_binary()?);
    // `--` so a spec-supplied value can never be read as a flag.
    cmd.args(["--format", "json", "package", "inspect", "--", identifier]);
    forward_ocx_env(&mut cmd);
    ocx_child_env(&mut cmd, None);
    cmd.kill_on_drop(true);

    let output = tokio::time::timeout(INSPECT_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("ocx package inspect timed out after {}s", INSPECT_TIMEOUT.as_secs()))?
        .map_err(|e| format!("failed to spawn ocx: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ocx package inspect exited {}: {}",
            output.status,
            failure_detail(&stderr, &stdout)
        ));
    }
    // ocx's own warnings (e.g. a warn-mode index trust notice) reach the log.
    for line in String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(STDERR_WARN_LINES)
    {
        tracing::warn!(
            "ocx package inspect: {}",
            line.chars().take(STDERR_WARN_CHARS).collect::<String>()
        );
    }
    parse_candidates(&stdout, &requested)
}

/// Bounds on the stderr forwarded to the log after a successful inspect.
const STDERR_WARN_LINES: usize = 20;
const STDERR_WARN_CHARS: usize = 500;

fn parse_candidates(stdout: &str, requested: &PackageRef) -> Result<Vec<(PackageRef, Platform)>, String> {
    let report: InspectReport = decode_report(stdout, "package inspect", INSPECT_REPORT_VERSION)
        .map_err(|e| format!("failed to parse ocx package inspect JSON output: {e}"))?;
    let package = report
        .packages
        .into_iter()
        .next()
        .ok_or_else(|| "ocx package inspect output lists no package".to_string())?;
    package
        .candidates
        .into_iter()
        .map(|c| {
            let leaf = PackageRef::parse(&c.pinned).map_err(|e| {
                format!(
                    "ocx package inspect printed an unparseable identifier '{}': {e}",
                    c.pinned
                )
            })?;
            // The document is untrusted input: a leaf must be the requested
            // package, pinned, not a name that points somewhere else.
            let same_package = leaf.registry() == requested.registry()
                && leaf.repository() == requested.repository()
                && (requested.tag().is_none() || leaf.tag() == requested.tag());
            if !same_package || leaf.digest().is_none() {
                return Err(format!(
                    "ocx package inspect printed '{}' for '{requested}': not a digest-pinned leaf of the requested package",
                    c.pinned
                ));
            }
            Ok((leaf, c.platform))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAF: &str = "sha256:15310ba3e25cb5bd9b45ec084839cb2fbac6276f2728db2bcef67ab6fdf618df";

    #[test]
    fn candidates_keep_the_written_identifier_and_pin_the_leaf() {
        let doc = format!(
            r#"{{"schema_version":2,"packages":[{{"candidates":[{{"digest":"{LEAF}",
            "pinned_identifier":"ocx.sh/astral-sh/python-build-standalone:3.14.9@{LEAF}",
            "platform":{{"architecture":"arm64","os":"linux","os.features":["libc.glibc"]}}}}]}}]}}"#
        );
        let parsed = parse_candidates(&doc, &requested()).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0.registry(), "ocx.sh");
        assert_eq!(parsed[0].0.digest().unwrap().to_string(), LEAF);
    }

    #[test]
    fn a_single_manifest_reference_has_no_candidates() {
        let doc = r#"{"schema_version":2,"packages":[{"layers":[]}]}"#;
        assert!(parse_candidates(doc, &requested()).unwrap().is_empty());
    }

    fn requested() -> PackageRef {
        PackageRef::parse("ocx.sh/astral-sh/python-build-standalone:3.14.9").unwrap()
    }

    fn doc_naming(pinned: &str) -> String {
        format!(
            r#"{{"schema_version":2,"packages":[{{"candidates":[{{"pinned_identifier":"{pinned}",
            "platform":{{"architecture":"arm64","os":"linux"}}}}]}}]}}"#
        )
    }

    #[test]
    fn a_leaf_naming_another_repository_registry_or_tag_is_refused() {
        for pinned in [
            format!("ocx.sh/evil/python:3.14.9@{LEAF}"),
            format!("evil.example/astral-sh/python-build-standalone:3.14.9@{LEAF}"),
            format!("ocx.sh/astral-sh/python-build-standalone:3.13.0@{LEAF}"),
            "ocx.sh/astral-sh/python-build-standalone:3.14.9".to_string(),
        ] {
            let error = parse_candidates(&doc_naming(&pinned), &requested()).expect_err(&pinned);
            assert!(error.contains("not a digest-pinned leaf"), "{error}");
        }
    }
}
