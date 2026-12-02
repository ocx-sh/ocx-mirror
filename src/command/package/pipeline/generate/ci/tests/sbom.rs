// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `sbom.command` — the `sbom` job and the push job's side of it (C-010).
//!
//! The job runs code fetched at run time, so the assertions are about what it
//! must not hold: a secret, a token, a login, an `id-token`, a cache.

use super::super::*;
use super::support::*;

const COMMAND: &str = "sbom:\n  command: [\"generate-sbom\"]\n";

fn spec_yaml(sbom: &str) -> String {
    format!(
        r#"
name: shfmt
target:
  registry: ghcr.io
  repository: ocx-sh/shfmt
source:
  type: github_release
  owner: mvdan
  repo: sh
  tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"
assets:
  linux/amd64:
    - "shfmt_v.*_linux_amd64$"
asset_type:
  type: binary
  name: shfmt
tests:
  - name: version
    command: shfmt --version
platforms:
  linux/amd64:
    runner: ubuntu-latest
sign:
  keyless: {{}}
{sbom}"#
    )
}

fn render(sbom: &str) -> String {
    render_workflow(&spec_from_yaml(&spec_yaml(sbom)), &root_slot())
}

/// Text of the job named `job`, up to the next two-space-indented line (the
/// next job or the comment above it).
fn job_text(rendered: &str, job: &str) -> String {
    let header = format!("  {job}:");
    let mut lines = rendered
        .lines()
        .skip_while(|line| *line != "jobs:")
        .skip_while(|line| *line != header);
    let first = lines.next().unwrap_or_else(|| panic!("no `{job}` job in:\n{rendered}"));
    let body = lines.take_while(|line| line.is_empty() || line.starts_with("   "));
    std::iter::once(first).chain(body).collect::<Vec<_>>().join("\n")
}

/// The job text without comment lines, which may name what the job lacks.
fn code_of(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_command_renders_a_sbom_job_with_contents_read_and_nothing_else() {
    let rendered = render(COMMAND);
    let job = job_text(&rendered, "sbom");
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&rendered).unwrap();
    let job_yaml = &parsed["jobs"]["sbom"];
    assert_eq!(
        job_yaml["permissions"],
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>("contents: read").unwrap(),
        "job text:\n{job}"
    );
    assert_eq!(job_yaml["needs"][0], "discover");
    assert_eq!(job_yaml["needs"][1], "prepare");
    assert!(job_yaml.get("env").is_none(), "no job-level env");
    assert!(job_yaml.get("environment").is_none());
}

#[test]
fn the_sbom_job_holds_no_secret_token_login_or_cache() {
    let rendered = render(COMMAND);
    let code = code_of(&job_text(&rendered, "sbom"));
    for forbidden in [
        "secrets.",
        "id-token",
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "login",
        "actions/cache",
        "cache: true",
        "packages:",
    ] {
        assert!(
            !code.contains(forbidden),
            "the sbom job must not carry `{forbidden}`:\n{code}"
        );
    }
    assert!(code.contains("persist-credentials: false"), "{code}");
    assert!(code.contains("cache: false"), "{code}");
    assert!(code.contains("sbom-${{ matrix.version.version }}"), "{code}");
    assert!(code.contains("retention-days: 1"), "{code}");
}

#[test]
fn matrix_values_reach_the_sbom_script_only_through_env() {
    let rendered = render(COMMAND);
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&rendered).unwrap();
    for step in parsed["jobs"]["sbom"]["steps"].as_sequence().unwrap() {
        if let Some(run) = step.get("run").and_then(|run| run.as_str()) {
            assert!(!run.contains("${{"), "an expression reached a run script:\n{run}");
        }
    }
    assert!(rendered.contains("ocx-mirror package pipeline sbom"));
}

#[test]
fn push_waits_for_sbom() {
    let rendered = render(COMMAND);
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&rendered).unwrap();
    let needs: Vec<&str> = parsed["jobs"]["push"]["needs"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(|need| need.as_str())
        .collect();
    assert_eq!(needs, ["discover", "prepare", "test", "sbom"]);

    let push = code_of(&job_text(&rendered, "push"));
    assert!(push.contains("--sbom-dir .artifacts/sbom"), "{push}");
    assert!(!push.contains("pattern: sbom"), "{push}");
}

#[test]
fn the_sbom_placing_step_takes_versions_through_env_and_checks_the_name() {
    let rendered = render(COMMAND);
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&rendered).unwrap();
    let step = parsed["jobs"]["push"]["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["name"] == "Download and place the SBOMs")
        .expect("a placing step");
    assert!(step["env"]["VERSIONS"].is_string());
    assert!(step["env"]["RUN_ID"].is_string() && step["env"]["REPOSITORY"].is_string());
    let run = step["run"].as_str().unwrap();
    assert!(!run.contains("${{"), "{run}");
    assert!(run.contains("^[A-Za-z0-9_][A-Za-z0-9._-]*$"), "{run}");
}

#[test]
fn a_pypi_command_spec_downloads_the_plan_artifact_that_carries_the_locks() {
    let yaml = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mirror-pypi.yml")).unwrap();
    let yaml = format!("{yaml}\nsign:\n  keyless: {{}}\nsbom:\n  command: [\"generate-sbom\"]\n");
    let rendered = render_workflow(&spec_from_yaml(&yaml), &root_slot());
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&rendered).unwrap();
    let names = |job: &str| -> Vec<String> {
        parsed["jobs"][job]["steps"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|step| step["with"]["name"].as_str().map(str::to_string))
            .collect()
    };
    assert!(names("sbom").contains(&"plan".to_string()), "{rendered}");
    let upload = parsed["jobs"]["discover"]["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["with"]["name"] == "plan")
        .unwrap();
    assert!(upload["with"]["path"].as_str().unwrap().contains("locks/"));
}

#[test]
fn sbom_without_a_command_renders_no_sbom_job_and_no_flag() {
    for sbom in [
        "sbom: {}\n",
        "sbom:\n  assets:\n    default: [\"x\\\\.cdx\\\\.json\"]\n",
    ] {
        let rendered = render(sbom);
        assert!(!rendered.contains("\n  sbom:\n"), "{rendered}");
        assert!(!rendered.contains("--sbom-dir"), "{rendered}");
        assert!(!rendered.contains("sbom-"), "{rendered}");
    }
}

#[test]
fn no_sbom_block_renders_what_it_always_did() {
    let rendered = render_workflow(&spec_from_yaml(&spec_yaml("")), &root_slot());
    assert!(!rendered.contains("sbom"));
}

#[test]
fn a_directory_collision_skips_the_version_instead_of_aborting_the_step() {
    let rendered = render(COMMAND);
    let run = rendered
        .split("Download and place the SBOMs")
        .nth(1)
        .expect("placing step");
    let check = run
        .find(r#"if [ -e ".artifacts/sbom/${DIR}" ]"#)
        .expect("collision check");
    let mv = run.find("gh run download").expect("download");
    assert!(check < mv, "{run}");
    assert!(run[check..mv].contains("continue"), "{run}");
}
