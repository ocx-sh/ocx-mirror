// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The build-leg rendering: a `units` matrix driven by `plan.json` at run time.

use super::support::*;
use std::process::Command;
use tempfile::tempdir;

const COMMAND_BUILD_SPEC: &str = r#"
name: tool
target:
  registry: ocx.sh
  repository: tool
source:
  type: github_release
  owner: o
  repo: r
  tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"
assets:
  linux/amd64:
    - "^tool-.*\\.tar\\.gz$"
  darwin/arm64:
    - "^tool-.*\\.tar\\.gz$"
build:
  command: ["./build.sh"]
platforms:
  linux/amd64:
    runner: ubuntu-latest
  darwin/arm64:
    runner: macos-latest
tests:
  - name: version
    command: tool --version
"#;

/// A v5 plan whose build hosts differ from its test hosts; one drift entry is skipped.
const PLAN: &str = r#"{
  "schema_version": 5,
  "has_new": true,
  "versions": [
    {"version": "1.0.0", "kind": "new", "platforms": ["linux/amd64", "darwin/arm64"], "build": {"requires": ["toolchain"]}},
    {"version": "0.9.0", "kind": "metadata-drift", "platforms": ["linux/amd64"], "build": {}},
    {"version": "0.8.0", "kind": "new", "platforms": ["darwin/arm64"]}
  ],
  "target": "ocx.sh/tool",
  "legs": {
    "linux/amd64": {"runner": ["ubuntu-latest"], "platform_slug": "linux_amd64",
      "build": {"runner": ["self-hosted", "linux", "builder"], "toolchain": {"project": "build/ocx.toml", "groups": ["cmake", "default"]}}},
    "darwin/arm64": {"runner": ["macos-latest"], "platform_slug": "darwin_arm64",
      "build": {"runner": ["macos-14"]}}
  }
}"#;

fn rendered() -> serde_yaml_ng::Value {
    serde_yaml_ng::from_str(&workflow_of(COMMAND_BUILD_SPEC)).unwrap()
}

fn step_named<'a>(job: &'a serde_yaml_ng::Value, name: &str) -> &'a serde_yaml_ng::Value {
    job["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("no step named {name}"))
}

#[test]
fn prepare_is_a_units_matrix_on_the_build_host() {
    let prepare = &rendered()["jobs"]["prepare"];
    assert_eq!(prepare["runs-on"].as_str(), Some("${{ matrix.runner }}"));
    assert_eq!(prepare["strategy"]["fail-fast"].as_bool(), Some(false));
    assert_eq!(
        prepare["strategy"]["matrix"]["include"].as_str(),
        Some("${{ fromJson(needs.discover.outputs.units) }}")
    );
    assert_eq!(prepare["permissions"]["contents"].as_str(), Some("read"));
    let steps = prepare["steps"].as_sequence().unwrap();
    assert_eq!(steps[0]["with"]["persist-credentials"].as_bool(), Some(false));
    let setup = steps
        .iter()
        .find(|step| {
            step["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("ocx-sh/setup-ocx@"))
        })
        .unwrap();
    // An empty `project:` input disables setup-ocx's project load, and with it
    // `ocx-mirror` itself: a unit without a build toolchain must still load `ocx.toml`.
    assert_eq!(
        setup["with"]["project"].as_str(),
        Some("${{ matrix.ocx_project || 'ocx.toml' }}")
    );
    assert_eq!(
        setup["with"]["groups"].as_str(),
        Some("${{ matrix.ocx_groups || 'default' }}")
    );
}

/// setup-ocx pulls every group in `groups:` but puts only `default` on `PATH`,
/// so the build group needs its own `ocx env -g … --ci=github` before `prepare`.
#[test]
fn prepare_activates_the_build_toolchain_groups_before_the_build() {
    let prepare = &rendered()["jobs"]["prepare"];
    let steps = prepare["steps"].as_sequence().unwrap();
    let position = |name: &str| {
        steps
            .iter()
            .position(|step| step["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("no step named {name}"))
    };
    let activate_at = position("Activate the toolchain groups");
    let setup_at = steps
        .iter()
        .position(|step| {
            step["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("ocx-sh/setup-ocx@"))
        })
        .unwrap();
    assert!(setup_at < activate_at);
    assert!(activate_at < position("Prepare ${{ matrix.version }} (${{ matrix.platform }})"));

    let step = &steps[activate_at];
    assert_eq!(step["if"].as_str(), Some("matrix.ocx_groups"));
    assert_eq!(step["shell"].as_str(), Some("bash"));
    assert_eq!(
        step["env"]["TOOLCHAIN_PROJECT"].as_str(),
        Some("${{ matrix.ocx_project }}")
    );
    assert_eq!(
        step["env"]["TOOLCHAIN_GROUPS"].as_str(),
        Some("${{ matrix.ocx_groups }}")
    );
    assert_eq!(
        step["run"].as_str().map(str::trim),
        Some(r#"ocx --project "$TOOLCHAIN_PROJECT" env -g "$TOOLCHAIN_GROUPS" --ci=github"#)
    );
}

#[test]
fn prepare_passes_matrix_values_only_through_env() {
    let prepare = &rendered()["jobs"]["prepare"];
    let step = step_named(prepare, "Prepare ${{ matrix.version }} (${{ matrix.platform }})");
    assert_eq!(step["shell"].as_str(), Some("bash"));
    assert_eq!(step["env"]["VERSION"].as_str(), Some("${{ matrix.version }}"));
    assert_eq!(step["env"]["PLATFORM"].as_str(), Some("${{ matrix.platform }}"));
    let run = step["run"].as_str().unwrap();
    assert!(!run.contains("${{"), "inline expression in run:\n{run}");
    assert!(run.contains(
        r#"ocx-mirror package pipeline prepare --plan plan.json --version "$VERSION" --platform "$PLATFORM" --work-dir "$RUNNER_TEMP/ocx-mirror" --bundles-dir bundles"#
    ));
    assert!(
        !run.contains("flatten") && !run.contains("cp "),
        "no flatten script:\n{run}"
    );
    let upload = prepare["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|s| {
            s["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("actions/upload-artifact@"))
        })
        .unwrap();
    assert_eq!(
        upload["with"]["name"].as_str(),
        Some("bundle-${{ matrix.version }}-${{ matrix.platform_slug }}")
    );
}

#[test]
fn discover_exports_units_and_the_plan_digest_and_push_passes_the_plan() {
    let workflow = rendered();
    let outputs = &workflow["jobs"]["discover"]["outputs"];
    assert!(outputs["units"].is_string() && outputs["plan_sha256"].is_string());
    let push = &workflow["jobs"]["push"];
    let step = step_named(push, "Push");
    assert_eq!(
        step["env"]["PLAN_SHA256"].as_str(),
        Some("${{ needs.discover.outputs.plan_sha256 }}")
    );
    let run = step["run"].as_str().unwrap();
    assert!(run.contains("--plan plan.json") && run.contains(r#"--plan-sha256 "${PLAN_SHA256}""#));
    let download = step_named(push, "Download the bundles");
    assert!(
        download["run"].as_str().unwrap().contains("--name \"${NAME}\""),
        "push fetches unit artifacts by exact name"
    );
    assert!(
        !serde_yaml_ng::to_string(push).unwrap().contains("pattern: bundle-"),
        "no pattern download in push"
    );
}

#[test]
fn a_build_spec_always_renders_hardened() {
    let workflow = rendered();
    assert!(workflow["permissions"].as_mapping().is_some_and(|m| m.is_empty()));
    assert!(workflow["jobs"]["test"]["permissions"].is_mapping());
}

#[test]
fn the_sbom_job_downloads_unit_artifacts_by_exact_name_and_survives_a_failed_prepare() {
    let yaml = format!(
        "{COMMAND_BUILD_SPEC}sbom:\n  command: [\"uvx\", \"--from\", \"git+https://example.invalid/sdk@0123456789abcdef0123456789abcdef01234567\", \"gen\"]\n  timeout_seconds: 900\nsign:\n  key: env://MIRROR_SIGNING_KEY\n"
    );
    let workflow: serde_yaml_ng::Value = serde_yaml_ng::from_str(&workflow_of(&yaml)).unwrap();
    let sbom = &workflow["jobs"]["sbom"];
    assert!(sbom["if"].as_str().unwrap().contains("!cancelled()"));
    let text = serde_yaml_ng::to_string(sbom).unwrap();
    assert!(!text.contains("pattern:") && !text.contains("name: bundle-${{ matrix.version.version }}\n"));
    let download = step_named(sbom, "Download the bundles of ${{ matrix.version.version }}");
    assert!(download["run"].as_str().unwrap().contains("--name \"${NAME}\""));
}

#[test]
fn a_build_less_spec_keeps_its_archive_prepare() {
    let prepare = &serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&workflow_for("mirror-minimal.yml")).unwrap()["jobs"]
        ["prepare"];
    assert_eq!(prepare["runs-on"].as_str(), Some("ubuntu-latest"));
    assert!(prepare["strategy"]["matrix"]["version"].is_string());
}

// ── the discover script, run against a v5 plan ──

/// The discover script is `jq`; a test that cannot run it proves nothing, so
/// a missing `jq` fails the test instead of skipping it.
fn require_jq() {
    let found = Command::new("jq")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        found,
        "jq is not on PATH, and the discover script cannot run without it"
    );
}

struct DiscoverRun {
    success: bool,
    stderr: String,
    outputs: String,
    plan_file_sha256: String,
}

/// Run the rendered discover "Plan versions" script with a fake `ocx-mirror` that prints `plan`.
fn run_discover(plan: &str) -> DiscoverRun {
    let dir = tempdir().unwrap();
    let workflow = rendered();
    let script = step_named(&workflow["jobs"]["discover"], "Plan versions")["run"]
        .as_str()
        .unwrap()
        .to_string();
    std::fs::write(dir.path().join("fake-plan.json"), plan).unwrap();
    let fake = dir.path().join("ocx-mirror");
    std::fs::write(&fake, "#!/usr/bin/env bash\ncat \"$FAKE_PLAN\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(dir.path().join("step.sh"), script).unwrap();
    let output_file = dir.path().join("github_output");
    std::fs::write(&output_file, "").unwrap();
    let result = Command::new("bash")
        .arg("step.sh")
        .current_dir(dir.path())
        .env(
            "PATH",
            format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap()),
        )
        .env("FAKE_PLAN", dir.path().join("fake-plan.json"))
        .env("GITHUB_OUTPUT", &output_file)
        .output()
        .expect("bash runs the discover script");
    let digest = Command::new("sha256sum")
        .arg(dir.path().join("plan.json"))
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string()
        })
        .unwrap_or_default();
    DiscoverRun {
        success: result.status.success(),
        stderr: String::from_utf8_lossy(&result.stderr).into_owned(),
        outputs: std::fs::read_to_string(output_file).unwrap(),
        plan_file_sha256: digest,
    }
}

fn output_value<'a>(outputs: &'a str, key: &str) -> &'a str {
    outputs
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
        .unwrap_or_else(|| panic!("no {key} output in:\n{outputs}"))
}

#[test]
fn discover_projects_one_unit_per_build_entry_and_platform_on_the_build_host() {
    require_jq();
    let run = run_discover(PLAN);
    assert!(run.success, "discover failed: {}", run.stderr);
    let units: serde_json::Value = serde_json::from_str(output_value(&run.outputs, "units")).unwrap();
    let expected = serde_json::json!([
        {"version": "1.0.0", "platform": "linux/amd64", "platform_slug": "linux_amd64",
         "runner": ["self-hosted", "linux", "builder"],
         "ocx_project": "build/ocx.toml", "ocx_groups": "default,cmake"},
        {"version": "1.0.0", "platform": "darwin/arm64", "platform_slug": "darwin_arm64",
         "runner": ["macos-14"]}
    ]);
    assert_eq!(units, expected);
    let digest = output_value(&run.outputs, "plan_sha256");
    assert_eq!(digest.len(), 64);
    assert_eq!(digest, run.plan_file_sha256);
}

#[test]
fn discover_fails_on_a_requires_value_it_does_not_implement() {
    require_jq();
    let run = run_discover(&PLAN.replace(r#""requires": ["toolchain"]"#, r#""requires": ["x"]"#));
    assert!(!run.success, "an unknown requires value must stop the run");
    assert!(run.stderr.contains("requires"), "stderr: {}", run.stderr);
    assert!(!run.outputs.contains("units="), "no units may be exported");
}

#[test]
fn discover_fails_when_there_is_new_work_and_no_unit() {
    require_jq();
    let run = run_discover(
        r#"{"schema_version":5,"has_new":true,"target":"t","legs":{},"versions":[{"version":"1","kind":"new","platforms":["linux/amd64"]}]}"#,
    );
    assert!(!run.success, "has_new with no unit must stop the run");
    assert!(run.stderr.contains("no build unit"), "stderr: {}", run.stderr);
}
