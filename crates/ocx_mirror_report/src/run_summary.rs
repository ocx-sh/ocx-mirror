// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `run-summary.json` schema — the inter-job message between `push` and `notify`.
//!
//! The summary is produced by `ocx-mirror package pipeline push` and consumed by
//! `ocx-mirror package pipeline notify`. It is also uploaded as a GHA workflow artifact
//! for post-run inspection.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Per-version status per D12 status table.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionStatus {
    /// All declared platforms pushed; `latest` written iff this is newest version in run.
    Published,
    /// Some pushed, some failed; `latest` NOT written even if newest.
    Partial,
    /// None pushed.
    Failed,
    /// All declared platforms already present in the registry.
    SkippedExisting,
    /// Phase-2 placeholder: no executor for declared platform.
    SkippedExecutor,
}

/// A test failure within a `(V, P)` pair.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestFailure {
    /// Version string.
    pub version: String,
    /// Platform slug (e.g. `linux/amd64`).
    pub platform: String,
    /// Container ID (e.g. `ubuntu_2404` or `_native_`).
    pub container: String,
    /// Test name from `mirror.yml tests[].name`.
    pub test: String,
    /// Failure message (last N lines of stderr or timeout reason).
    pub message: String,
}

/// `PlatformFailure::reason`: a planned build `(V, P)` has no readable `build.json`.
pub const REASON_BUILD_RECORD_MISSING: &str = "build_record_missing";
/// `PlatformFailure::reason`: the `build.json` disagrees with the plan, the spec or the files.
pub const REASON_BUILD_RECORD_MISMATCH: &str = "build_record_mismatch";

/// A platform that failed within a version's push attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformFailure {
    /// Platform slug (e.g. `darwin/amd64`).
    pub platform: String,
    /// Reason category (`test_failed`, `missing_junit`, `push_error`, `missing_bundle`,
    /// [`REASON_BUILD_RECORD_MISSING`], [`REASON_BUILD_RECORD_MISMATCH`]).
    pub reason: String,
    /// Individual test failures for this platform, if any.
    pub failed_tests: Vec<TestFailure>,
    /// URL of the GHA matrix job that produced this failure.
    ///
    /// Set when the reason originates from the per-`(version, platform, container)`
    /// test matrix (`test_failed`, `missing_junit`). Absent for failures detected
    /// in the push job itself (`push_error`, `missing_bundle`) — those are covered
    /// by the run-level `run_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_url: Option<String>,
    /// The exit code of the error that failed this platform, when it is not the
    /// generic push failure (an `Sbom*` error carries 65).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<u8>,
}

/// A platform deliberately excluded for a version via a `broken` exclude entry.
///
/// Surfaced as a 🔒 row in the Discord notification so a known-broken
/// `(version, platform)` hole is visible rather than silently absent. Only
/// `broken`-severity excludes are recorded; `skip` excludes stay silent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcludedPlatform {
    /// Platform slug (e.g. `windows/arm64`).
    pub platform: String,
    /// Optional reason from the spec's exclude entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Wheel-layer reuse counters for a version, aggregated across all pushed
/// platforms: how many layers were cross-repository mounted (reused without
/// re-upload) vs. freshly uploaded vs. already verified present.
///
/// Populated only for env-package (`source.type: pylock`/`pypi`) pushes, from
/// each leg's `ocx package push` JSON `layers` field
/// (`pipeline::python_push::EnvPushReport`). Archive mirrors have no
/// shared-layer concept and stay at the zero default.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct LayerReuse {
    pub mounted: usize,
    pub uploaded: usize,
    pub verified: usize,
}

/// Where an attested SBOM came from, in the order the push prefers
/// them: the upstream's own, the `sbom.command` output, the mirror's minimal
/// generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SbomSource {
    Upstream,
    Command,
    Generated,
}

/// Per-version outcome in the run summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionSummary {
    /// Upstream version string.
    pub version: String,
    /// Aggregate status for this version.
    pub status: VersionStatus,
    /// Platform slugs that were pushed successfully.
    pub platforms_pushed: Vec<String>,
    /// Platforms that could not be pushed with failure details.
    pub platforms_failed: Vec<PlatformFailure>,
    /// Cascade tags written for this version (e.g. `["3.29.0", "3.29", "3", "latest"]`).
    pub cascade_tags_written: Vec<String>,
    /// All test failures across all platforms for this version.
    pub test_failures: Vec<TestFailure>,
    /// Declared platforms deliberately excluded (severity `broken`) for this
    /// version — surfaced as 🔒 rows. Defaulted for backward-compatible reads.
    #[serde(default)]
    pub platforms_excluded: Vec<ExcludedPlatform>,
    /// Cumulative wheel-layer reuse counters for this version (additive
    /// field; `#[serde(default)]` so a run-summary.json written before this
    /// field existed still parses). Zero for archive/binary mirrors.
    #[serde(default)]
    pub layer_reuse: LayerReuse,
    /// Source of the SBOM attested per pushed platform slug. Empty, and
    /// omitted from the JSON, for a spec without `sbom:`, so those summaries
    /// stay byte-identical.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sbom_sources: BTreeMap<String, SbomSource>,
}

/// Outcome of the single index announce a push run makes.
///
/// Absent from the summary only when the spec carries no `announce:` block.
/// Present otherwise, and every state is deliberately distinguishable: a run
/// that pushed and then skipped announcing must not read the same as one that
/// announced, and a configured mirror with nothing new must not read the same
/// as one that was never configured.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AnnounceOutcome {
    /// `ocx package announce` curated this run's tags — the index PR was
    /// opened or updated.
    ///
    /// Read off the announce's own `--format json` report, not its exit code:
    /// `ocx package announce` exits 0 on a no-op too, so an exit-status read
    /// cannot tell a run that curated tags from one that changed nothing. It
    /// did not, and a run that announced nothing was recorded here for weeks.
    Announced {
        /// Logical index package (`<namespace>/<package>`).
        package: String,
        /// Tags handed to `--tags-file`, in run order.
        tags: Vec<String>,
        /// The index pull request carrying them. `None` only when the announce
        /// reported neither — the claim is checkable or it is not made.
        #[serde(skip_serializing_if = "Option::is_none")]
        pull_request_url: Option<String>,
    },
    /// The announce ran and changed nothing: the rebuilt index root was
    /// byte-identical to the committed one and no pull request was pending.
    ///
    /// Distinct from [`Self::NothingToAnnounce`], which never made the call —
    /// here the index already carried every tag this run published, so the
    /// state is correct and needs no catch-up.
    AlreadyCurrent {
        /// Logical index package the call named.
        package: String,
    },
    /// `announce:` is configured but the run produced no new tag, so no call
    /// was made. Steady state for a mirror that is up to date — and the state
    /// an owner sees forever after adding `announce:` to an already-complete
    /// mirror, because nothing new will ever publish to trigger it. The
    /// catch-up is manual: `ocx package announce --package <p> --tags <set>`.
    NothingToAnnounce {
        /// Logical index package that would have been announced.
        package: String,
    },
    /// `announce:` is configured but `OCX_ANNOUNCE_TOKEN` was absent, so no
    /// call was made. A valid configuration (forks and test repos run this
    /// way) — the push results above still stand.
    SkippedNoCredential {
        /// Logical index package that would have been announced.
        package: String,
    },
    /// The announce call ran and failed. Fails the push job — the images are
    /// in the registry and the index does not know, and a green check on that
    /// lets an expired token drift the index arbitrarily far behind.
    Failed {
        /// Logical index package the call named.
        package: String,
        /// Subprocess failure detail.
        error: String,
    },
    /// Written to the summary *before* the announce runs and overwritten by
    /// whichever outcome above it reaches. Surviving in a published summary
    /// means the run died in between — a reclaimed runner, a cancelled
    /// backfill — with everything that pushed already live in the registry and
    /// the index state unknown.
    ///
    /// It exists because the alternative encoding for "announce not decided
    /// yet" is an absent key, and an absent key already means "this mirror
    /// has no `announce:` block". A killed run must not read as one that never
    /// opted in. The fix is the same manual catch-up as after a `failed`.
    Interrupted {
        /// Logical index package the interrupted call named.
        package: String,
    },
}

/// Top-level `run-summary.json` schema (schema_version 1).
///
/// Produced by `ocx-mirror package pipeline push`, consumed by `ocx-mirror package pipeline notify`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunSummary {
    /// Schema version for forward-compat detection (currently `1`).
    pub schema_version: u32,
    /// Mirror name from `mirror.yml` (e.g. `cmake`).
    pub mirror: String,
    /// Full OCI repository identifier (e.g. `ocx.sh/cmake`).
    pub target: String,
    /// URL of the GHA workflow run that produced this summary.
    pub run_url: String,
    /// URL of the push job that wrote this summary.
    ///
    /// Sourced from the `OCX_MIRROR_JOB_URL` env var the workflow exports
    /// before invoking `pipeline push`. Used to render markdown links on green
    /// rows + push-tier failures (`push_error`, `missing_bundle`) in the
    /// Discord embed. Absent when invoked outside GitHub Actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_job_url: Option<String>,
    /// Upstream source homepage (e.g. `https://github.com/mvdan/sh`).
    ///
    /// Derived by `pipeline push` from `mirror.yml`'s `source:` block — for
    /// `github_release` sources this is `https://github.com/{owner}/{repo}`.
    /// Used by `pipeline notify` to render a clickable `author` link on the
    /// Discord embed so readers can jump to the upstream project page.
    /// Absent for `url_index` sources (no canonical homepage to infer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Public HTTPS URL of the mirror repo's `logo.png` pinned to the commit
    /// that produced this run. Built by `pipeline push` from `GITHUB_REPOSITORY`
    /// and `GITHUB_SHA`; absent outside GHA. `pipeline notify` renders it as
    /// the embed thumbnail. Commit-pinning avoids 404s when the convention
    /// file hasn't landed on `main` yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    /// Per-version outcomes, oldest first.
    pub versions: Vec<VersionSummary>,
    /// Outcome of this run's index announce. Absent only when the spec has no
    /// `announce:` block — a configured mirror with nothing new records
    /// `nothing_to_announce` rather than going quiet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announce: Option<AnnounceOutcome>,
    /// `true` when any version status is `failed` or `partial` with test failures.
    pub any_red: bool,
    /// `true` when at least one version was pushed (status `published` or `partial`).
    pub any_new_green: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── §3.7 S7: run-summary.json schema validation ────────────────────────

    fn make_all_green_summary() -> RunSummary {
        RunSummary {
            schema_version: 1,
            mirror: "cmake".to_string(),
            target: "ocx.sh/cmake".to_string(),
            run_url: "https://github.com/ocx-sh/mirror-cmake/actions/runs/12345".to_string(),
            push_job_url: None,
            source_url: None,
            logo_url: None,
            versions: vec![VersionSummary {
                version: "3.29.0".to_string(),
                status: VersionStatus::Published,
                platforms_pushed: vec![
                    "linux/amd64".to_string(),
                    "linux/arm64".to_string(),
                    "darwin/arm64".to_string(),
                ],
                platforms_failed: vec![],
                cascade_tags_written: vec![
                    "3.29.0".to_string(),
                    "3.29".to_string(),
                    "3".to_string(),
                    "latest".to_string(),
                ],
                test_failures: vec![],
                platforms_excluded: vec![],
                layer_reuse: LayerReuse::default(),
                sbom_sources: BTreeMap::new(),
            }],
            announce: None,
            any_red: false,
            any_new_green: true,
        }
    }

    fn make_partial_summary() -> RunSummary {
        RunSummary {
            schema_version: 1,
            mirror: "cmake".to_string(),
            target: "ocx.sh/cmake".to_string(),
            run_url: "https://github.com/ocx-sh/mirror-cmake/actions/runs/12345".to_string(),
            push_job_url: None,
            source_url: None,
            logo_url: None,
            versions: vec![VersionSummary {
                version: "3.28.5".to_string(),
                status: VersionStatus::Partial,
                platforms_pushed: vec!["linux/amd64".to_string()],
                platforms_failed: vec![PlatformFailure {
                    platform: "darwin/amd64".to_string(),
                    reason: "test_failed".to_string(),
                    failed_tests: vec![TestFailure {
                        version: "3.28.5".to_string(),
                        platform: "darwin/amd64".to_string(),
                        container: "_native_".to_string(),
                        test: "smoke".to_string(),
                        message: "arch -x86_64: binary not found".to_string(),
                    }],
                    job_url: None,
                    exit_code: None,
                }],
                cascade_tags_written: vec!["3.28.5".to_string()],
                test_failures: vec![TestFailure {
                    version: "3.28.5".to_string(),
                    platform: "darwin/amd64".to_string(),
                    container: "_native_".to_string(),
                    test: "smoke".to_string(),
                    message: "arch -x86_64: binary not found".to_string(),
                }],
                platforms_excluded: vec![],
                layer_reuse: LayerReuse::default(),
                sbom_sources: BTreeMap::new(),
            }],
            announce: None,
            any_red: true,
            any_new_green: true,
        }
    }

    #[test]
    fn run_summary_schema_version_is_1() {
        // §3.7: run-summary.json schema_version must be 1
        let summary = make_all_green_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        assert_eq!(value["schema_version"].as_u64().unwrap(), 1);
    }

    #[test]
    fn run_summary_published_status_serializes_as_snake_case() {
        // §3.7: D12 status table: "published" in JSON
        let summary = make_all_green_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        assert_eq!(value["versions"][0]["status"].as_str().unwrap(), "published");
    }

    #[test]
    fn run_summary_partial_status_serializes_as_snake_case() {
        // §3.7: D12 status table: "partial" in JSON
        let summary = make_partial_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        assert_eq!(value["versions"][0]["status"].as_str().unwrap(), "partial");
    }

    #[test]
    fn run_summary_version_status_failed_serializes() {
        // §3.7: D12 status table: "failed" in JSON
        let status = VersionStatus::Failed;
        let value: serde_json::Value = serde_json::to_value(&status).unwrap();
        assert_eq!(value.as_str().unwrap(), "failed");
    }

    #[test]
    fn run_summary_version_status_skipped_existing_serializes() {
        // §3.7: D12 status table: "skipped_existing" in JSON
        let status = VersionStatus::SkippedExisting;
        let value: serde_json::Value = serde_json::to_value(&status).unwrap();
        assert_eq!(value.as_str().unwrap(), "skipped_existing");
    }

    #[test]
    fn run_summary_version_status_skipped_executor_serializes() {
        // §3.7: D12 status table: "skipped_executor" in JSON (phase-2 placeholder)
        let status = VersionStatus::SkippedExecutor;
        let value: serde_json::Value = serde_json::to_value(&status).unwrap();
        assert_eq!(value.as_str().unwrap(), "skipped_executor");
    }

    #[test]
    fn run_summary_any_red_any_new_green_flags_correct_for_all_green() {
        // §3.7: All green → any_red: false, any_new_green: true
        let summary = make_all_green_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        assert!(!value["any_red"].as_bool().unwrap());
        assert!(value["any_new_green"].as_bool().unwrap());
    }

    #[test]
    fn run_summary_any_red_true_for_partial() {
        // §3.7: Partial push → any_red: true, any_new_green: true
        let summary = make_partial_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        assert!(value["any_red"].as_bool().unwrap());
        assert!(value["any_new_green"].as_bool().unwrap());
    }

    #[test]
    fn run_summary_cascade_tags_latest_present_for_fully_green() {
        // §3.7: status=published with all platforms → cascade_tags_written includes "latest"
        let summary = make_all_green_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        let tags = value["versions"][0]["cascade_tags_written"].as_array().unwrap();
        assert!(
            tags.iter().any(|t| t.as_str() == Some("latest")),
            "published version must include 'latest' in cascade_tags_written"
        );
    }

    #[test]
    fn run_summary_cascade_tags_no_latest_for_partial() {
        // §3.7: status=partial → "latest" NOT in cascade_tags_written
        let summary = make_partial_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        let tags = value["versions"][0]["cascade_tags_written"].as_array().unwrap();
        assert!(
            !tags.iter().any(|t| t.as_str() == Some("latest")),
            "partial push must NOT include 'latest' in cascade_tags_written"
        );
    }

    #[test]
    fn run_summary_all_required_fields_present() {
        // §3.7: run-summary.json schema validates all required top-level fields
        let summary = make_all_green_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();

        for field in &[
            "schema_version",
            "mirror",
            "target",
            "run_url",
            "versions",
            "any_red",
            "any_new_green",
        ] {
            assert!(
                value.get(field).is_some(),
                "run-summary.json missing required field: {field}"
            );
        }
    }

    #[test]
    fn platform_failure_serde_roundtrip_omits_job_url_when_none() {
        let pf = PlatformFailure {
            platform: "linux/amd64".to_string(),
            reason: "push_error".to_string(),
            failed_tests: vec![],
            job_url: None,
            exit_code: None,
        };
        let value: serde_json::Value = serde_json::to_value(&pf).unwrap();
        assert!(
            value.get("job_url").is_none(),
            "job_url must be omitted (not null) when None: {value}"
        );
    }

    #[test]
    fn platform_failure_serde_roundtrip_preserves_job_url() {
        let url = "https://github.com/ocx-sh/mirror-shfmt/actions/runs/9/job/22";
        let pf = PlatformFailure {
            platform: "linux/amd64".to_string(),
            reason: "test_failed".to_string(),
            failed_tests: vec![],
            job_url: Some(url.to_string()),
            exit_code: None,
        };
        let value: serde_json::Value = serde_json::to_value(&pf).unwrap();
        assert_eq!(value["job_url"].as_str(), Some(url));

        let parsed: PlatformFailure = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.job_url.as_deref(), Some(url));
    }

    #[test]
    fn platforms_excluded_defaults_to_empty_for_legacy_summaries() {
        // A run-summary.json written before this field existed must still parse;
        // `platforms_excluded` defaults to an empty vec.
        let legacy = r#"{
            "version": "3.7.0",
            "status": "published",
            "platforms_pushed": ["linux/amd64"],
            "platforms_failed": [],
            "cascade_tags_written": ["3.7.0"],
            "test_failures": []
        }"#;
        let parsed: VersionSummary = serde_json::from_str(legacy).unwrap();
        assert!(parsed.platforms_excluded.is_empty());
    }

    #[test]
    fn layer_reuse_defaults_to_zero_for_legacy_summaries() {
        // A run-summary.json written before shared wheel layers landed must
        // still parse; `layer_reuse` defaults to all-zero counts.
        let legacy = r#"{
            "version": "3.7.0",
            "status": "published",
            "platforms_pushed": ["linux/amd64"],
            "platforms_failed": [],
            "cascade_tags_written": ["3.7.0"],
            "test_failures": []
        }"#;
        let parsed: VersionSummary = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.layer_reuse.mounted, 0);
        assert_eq!(parsed.layer_reuse.uploaded, 0);
        assert_eq!(parsed.layer_reuse.verified, 0);
    }

    #[test]
    fn layer_reuse_roundtrips_nonzero_counts() {
        let reuse = LayerReuse {
            mounted: 4,
            uploaded: 1,
            verified: 2,
        };
        let value: serde_json::Value = serde_json::to_value(reuse).unwrap();
        assert_eq!(value["mounted"].as_u64(), Some(4));
        assert_eq!(value["uploaded"].as_u64(), Some(1));
        assert_eq!(value["verified"].as_u64(), Some(2));

        let back: LayerReuse = serde_json::from_value(value).unwrap();
        assert_eq!(back.mounted, 4);
        assert_eq!(back.uploaded, 1);
        assert_eq!(back.verified, 2);
    }

    #[test]
    fn excluded_platform_roundtrips_with_and_without_reason() {
        let with_reason = ExcludedPlatform {
            platform: "windows/arm64".to_string(),
            reason: Some("aarch64-windows build-exe segfault".to_string()),
        };
        let value: serde_json::Value = serde_json::to_value(&with_reason).unwrap();
        assert_eq!(value["platform"].as_str(), Some("windows/arm64"));
        assert_eq!(value["reason"].as_str(), Some("aarch64-windows build-exe segfault"));
        let back: ExcludedPlatform = serde_json::from_value(value).unwrap();
        assert_eq!(back.reason.as_deref(), Some("aarch64-windows build-exe segfault"));

        let no_reason = ExcludedPlatform {
            platform: "darwin/amd64".to_string(),
            reason: None,
        };
        let value: serde_json::Value = serde_json::to_value(&no_reason).unwrap();
        assert!(
            value.get("reason").is_none(),
            "reason must be omitted when None: {value}"
        );
    }

    #[test]
    fn version_summary_all_required_fields_present() {
        // §3.7: per-version entry validates all required fields from design spec §2.4
        let summary = make_all_green_summary();
        let value: serde_json::Value = serde_json::to_value(&summary).unwrap();
        let v = &value["versions"][0];

        for field in &[
            "version",
            "status",
            "platforms_pushed",
            "platforms_failed",
            "cascade_tags_written",
            "test_failures",
        ] {
            assert!(v.get(field).is_some(), "version entry missing required field: {field}");
        }
    }
}
