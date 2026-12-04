// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Plan-gated completeness of `push` for build kinds (`adr_build_legs.md`,
//! C6 of the shared build-leg contract): a plan is required, pinned by sha256, and
//! decides which `(V, P)` pairs are owed.

use super::super::super::plan::PlanVersionKind;
use super::super::*;
use super::support::*;
use tempfile::{TempDir, tempdir};

const SPEC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mirror-build-command.yml");

struct Run {
    dir: TempDir,
    bundles: TempDir,
    junit: TempDir,
}

impl Run {
    fn new() -> Self {
        Self {
            dir: tempdir().unwrap(),
            bundles: tempdir().unwrap(),
            junit: tempdir().unwrap(),
        }
    }

    fn summary_path(&self) -> PathBuf {
        self.dir.path().join("run-summary.json")
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }

    /// A planned pair with a bundle file and a green JUnit.
    fn ready(&self, version: &str, platform: &str) {
        let slug = platform_to_slug(platform);
        std::fs::write(bundle_path_for(self.bundles.path(), version, &slug), b"bundle bytes").unwrap();
        super::build_record::write_record(
            self.bundles.path(),
            &super::build_record::good_record(version, platform, None),
        );
        write_junit(
            self.junit.path(),
            version,
            &slug,
            "_native_",
            &passing_junit(version, platform, "_native_"),
        );
    }

    fn write_plan(&self, entries: Vec<(&str, &[&str], PlanVersionKind)>) -> PathBuf {
        let mut versions: Vec<_> = entries
            .into_iter()
            .map(|(v, p, kind)| super::super::super::plan::PlanVersionEntry {
                version: v.to_string(),
                platforms: p.iter().map(|p| p.to_string()).collect(),
                kind,
                source_version: v.to_string(),
                ..Default::default()
            })
            .collect();
        let spec: MirrorSpec = serde_yaml_ng::from_str(&std::fs::read_to_string(SPEC).unwrap()).unwrap();
        super::super::super::plan::stamp_entry_facts(&spec, &mut versions);
        let plan = PlanReport {
            schema_version: 5,
            has_new: true,
            has_drift: false,
            versions,
            target: "ocx.sh/zstd".to_string(),
            ocx_mirror_rev: None,
            legs: super::super::super::plan::build_legs(&spec),
            versions_resolved: Default::default(),
        };
        let path = self.dir.path().join("plan.json");
        std::fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        path
    }

    #[cfg(unix)]
    fn push(&self, plan: Option<PathBuf>, sha: Option<&str>) -> Result<(), MirrorError> {
        let _env_lock = job_url_env_lock();
        let script = fake_ocx_logging_push(self.dir.path(), &self.dir.path().join("log"));
        // SAFETY: test-only process env, serialised by `job_url_env_lock`.
        unsafe { std::env::set_var("OCX_BINARY_PIN", &script) };
        let cmd = Push {
            spec: PathBuf::from(SPEC),
            bundles_dir: self.bundles.path().join("absent-or-not"),
            junit_dir: self.junit.path().to_path_buf(),
            write_summary: self.summary_path(),
            sbom_dir: None,
            plan,
            plan_sha256: sha.map(str::to_string),
        };
        let cmd = Push {
            bundles_dir: self.bundles.path().to_path_buf(),
            ..cmd
        };
        let printer = ocx_console::DataInterface::new(ocx_console::Printer::new(false, false));
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async { cmd.execute(&printer).await });
        // SAFETY: cleanup, same lock.
        unsafe { std::env::remove_var("OCX_BINARY_PIN") };
        result
    }
}

#[cfg(unix)]
#[test]
fn no_plan_is_a_usage_error() {
    let run = Run::new();
    assert!(matches!(run.push(None, None), Err(MirrorError::SpecUsageError(_))));
    assert!(run.log().is_empty());
}

#[cfg(unix)]
#[test]
fn wrong_sha_is_a_plan_error_and_pushes_nothing() {
    let run = Run::new();
    run.ready("1.0.0", "linux/amd64");
    let plan = run.write_plan(vec![("1.0.0", &["linux/amd64"], PlanVersionKind::New)]);
    for sha in ["0".repeat(64), "nothex".to_string()] {
        let result = run.push(Some(plan.clone()), Some(&sha));
        assert!(matches!(result, Err(MirrorError::PlanError(_))), "{sha}: {result:?}");
    }
    assert!(run.log().is_empty(), "nothing may be pushed: {}", run.log());
    assert!(!run.summary_path().exists());
}

#[cfg(unix)]
#[test]
fn right_sha_passes() {
    let run = Run::new();
    let plan = run.write_plan(vec![]);
    let sha = ocx_oci::Algorithm::Sha256
        .hash(std::fs::read(&plan).unwrap())
        .to_string()
        .trim_start_matches("sha256:")
        .to_string();
    run.push(Some(plan), Some(&sha)).unwrap();
}

#[cfg(unix)]
#[test]
fn zero_bundles_with_an_empty_plan_is_not_an_error() {
    let run = Run::new();
    std::fs::remove_dir(run.bundles.path()).unwrap();
    let plan = run.write_plan(vec![("1.0.0", &["linux/amd64"], PlanVersionKind::MetadataDrift)]);
    run.push(Some(plan), None).unwrap();
    let summary: serde_json::Value = serde_json::from_slice(&std::fs::read(run.summary_path()).unwrap()).unwrap();
    assert_eq!(summary["versions"].as_array().unwrap().len(), 0);
}

#[cfg(unix)]
#[test]
fn an_unplanned_bundle_is_ignored() {
    let run = Run::new();
    run.ready("1.0.0", "linux/amd64");
    run.ready("9.9.9", "linux/amd64");
    let plan = run.write_plan(vec![("1.0.0", &["linux/amd64"], PlanVersionKind::New)]);
    // The one planned pair is whole; no registry is reached for the backfill
    // only because the fake reports every push as written.
    run.push(Some(plan), None).unwrap();
    assert!(run.log().contains(":1.0.0 "), "{}", run.log());
    assert!(!run.log().contains("9.9.9"), "{}", run.log());
}

#[test]
fn an_unplanned_bundle_is_dropped_and_named_for_the_warning() {
    let run = Run::new();
    let plan: PlanReport = serde_json::from_slice(
        &std::fs::read(run.write_plan(vec![("1.0.0", &["linux/amd64"], PlanVersionKind::New)])).unwrap(),
    )
    .unwrap();
    let mut bundles = HashMap::from([
        (
            "1.0.0".to_string(),
            vec!["linux_amd64".to_string(), "linux_arm64".to_string()],
        ),
        ("9.9.9".to_string(), vec!["linux_amd64".to_string()]),
    ]);

    let ignored = apply_plan_to_bundles(&plan, &mut bundles);

    assert_eq!(ignored, ["1.0.0/linux_arm64", "9.9.9/linux_amd64"]);
    assert_eq!(
        bundles,
        HashMap::from([("1.0.0".to_string(), vec!["linux_amd64".to_string()])])
    );
}

#[cfg(unix)]
#[test]
fn a_plan_with_no_bundles_dir_fails_every_planned_pair_and_still_writes_the_summary() {
    let run = Run::new();
    std::fs::remove_dir(run.bundles.path()).unwrap();
    let plan = run.write_plan(vec![
        ("1.0.0", &["linux/amd64", "linux/arm64"], PlanVersionKind::New),
        ("1.1.0", &["linux/amd64"], PlanVersionKind::New),
    ]);

    let result = run.push(Some(plan), None);

    assert!(result.is_err(), "no bundle for a planned pair fails the run");
    let summary: serde_json::Value = serde_json::from_slice(&std::fs::read(run.summary_path()).unwrap()).unwrap();
    let failed: Vec<(String, String, String)> = summary["versions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|v| {
            v["platforms_failed"].as_array().unwrap().iter().map(move |f| {
                (
                    v["version"].as_str().unwrap().to_string(),
                    f["platform"].as_str().unwrap().to_string(),
                    f["reason"].as_str().unwrap().to_string(),
                )
            })
        })
        .collect();
    let expected = [
        ("1.0.0", "linux/amd64"),
        ("1.0.0", "linux/arm64"),
        ("1.1.0", "linux/amd64"),
    ]
    .map(|(v, p)| (v.to_string(), p.to_string(), "missing_bundle".to_string()));
    assert_eq!(failed, expected);
    assert!(run.log().is_empty(), "nothing may be pushed: {}", run.log());
}

#[cfg(unix)]
#[test]
fn a_missing_planned_pair_withholds_the_cascade() {
    let run = Run::new();
    run.ready("1.0.0", "linux/amd64");
    let plan = run.write_plan(vec![("1.0.0", &["linux/amd64", "linux/arm64"], PlanVersionKind::New)]);
    let result = run.push(Some(plan), None);
    assert!(result.is_err(), "a missing bundle fails the run");
    let summary: serde_json::Value = serde_json::from_slice(&std::fs::read(run.summary_path()).unwrap()).unwrap();
    let version = &summary["versions"][0];
    assert_eq!(version["platforms_failed"][0]["platform"], "linux/arm64");
    assert_eq!(version["platforms_failed"][0]["reason"], "missing_bundle");
    assert!(!run.log().contains("--cascade"), "cascade withheld: {}", run.log());
}
