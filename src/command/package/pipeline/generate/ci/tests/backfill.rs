// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The backfill dispatch mode (C-011): rendered only for a spec with `sbom:`,
//! guarded so a schedule or push never reaches it and a dispatch in backfill
//! mode never reaches the mirror jobs.

use super::super::*;
use super::support::*;
use serde_yaml_ng::Value;

const COMMAND: &str = "sbom:\n  command: [\"generate-sbom\"]\n";
const MINIMAL: &str = "sbom: {}\n";
const GUARD: &str = "inputs.mode != 'backfill'";
const IS_BACKFILL: &str = "github.event_name == 'workflow_dispatch' && inputs.mode == 'backfill'";

fn spec_yaml(registry: &str, sbom: &str) -> String {
    format!(
        r#"
name: shfmt
target:
  registry: {registry}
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

fn render(registry: &str, sbom: &str) -> String {
    render_workflow(&spec_from_yaml(&spec_yaml(registry, sbom)), &root_slot())
}

fn parse(rendered: &str) -> Value {
    serde_yaml_ng::from_str(rendered).unwrap_or_else(|e| panic!("{e}:\n{rendered}"))
}

fn if_of(parsed: &Value, job: &str) -> String {
    parsed["jobs"][job]["if"]
        .as_str()
        .unwrap_or_else(|| panic!("`{job}` has no if"))
        .to_string()
}

#[test]
fn the_inputs_are_rendered_only_for_a_spec_with_sbom() {
    let with = parse(&render("ghcr.io", MINIMAL));
    let inputs = &with["on"]["workflow_dispatch"]["inputs"];
    assert_eq!(inputs["mode"]["type"], "choice");
    assert_eq!(inputs["mode"]["default"], "mirror");
    assert_eq!(inputs["mode"]["options"][1], "backfill");
    assert_eq!(inputs["tags"]["type"], "string");
    assert_eq!(inputs["tags"]["default"], "");
    assert_eq!(inputs["dry_run"]["type"], "boolean");
    assert_eq!(inputs["dry_run"]["default"], true);

    let without = render("ghcr.io", "");
    assert!(without.contains("  workflow_dispatch:\n  push:\n"), "{without}");
    assert!(!without.contains("inputs.mode"));
    assert!(parse(&without)["jobs"].get("backfill").is_none());
}

#[test]
fn every_mirror_job_condition_is_wrapped_and_parenthesised() {
    for sbom in [MINIMAL, COMMAND] {
        let parsed = parse(&render("ghcr.io", sbom));
        let wrapped = |own: &str| format!("({own}) && {GUARD}");
        let has_new = "needs.discover.outputs.has_new == 'true'";
        assert_eq!(if_of(&parsed, "discover"), GUARD);
        assert_eq!(if_of(&parsed, "prepare"), wrapped(has_new));
        assert_eq!(
            if_of(&parsed, "test"),
            format!("${{{{ !cancelled() && {} }}}}", wrapped(has_new))
        );
        assert_eq!(if_of(&parsed, "push"), wrapped(&format!("always() && {has_new}")));
        // The `||` expression keeps its own parentheses inside the wrapper.
        assert_eq!(
            if_of(&parsed, "notify"),
            wrapped(&format!(
                "always() && {has_new} && (needs.push.outputs.any_new_green == 'true' || needs.push.outputs.any_red == 'true')"
            ))
        );
    }
    let parsed = parse(&render("ghcr.io", COMMAND));
    assert_eq!(
        if_of(&parsed, "sbom"),
        format!("(needs.discover.outputs.has_new == 'true') && {GUARD}")
    );
}

#[test]
fn only_the_backfill_jobs_run_in_backfill_mode() {
    let parsed = parse(&render("ghcr.io", COMMAND));
    let jobs = parsed["jobs"].as_mapping().unwrap();
    for (name, job) in jobs {
        let name = name.as_str().unwrap();
        let condition = job["if"].as_str().unwrap();
        if name.starts_with("backfill") {
            assert_eq!(condition, IS_BACKFILL, "{name}");
        } else {
            if name == "test" {
                // Its condition starts with `!`, so it is a `${{ }}` expression.
                let inner = condition
                    .strip_prefix("${{ ")
                    .and_then(|c| c.strip_suffix(" }}"))
                    .unwrap_or_else(|| panic!("{name}: not a wrapped expression: {condition}"));
                assert!(inner.ends_with(GUARD), "{name}: {condition}");
            } else {
                assert!(!condition.contains("${{"), "{name}: must be the bare form: {condition}");
                assert!(condition.ends_with(GUARD), "{name}: {condition}");
            }
        }
    }
    assert!(IS_BACKFILL.starts_with("github.event_name == 'workflow_dispatch'"));
}

#[test]
fn backfill_jobs_follow_the_sbom_command() {
    let with = parse(&render("ghcr.io", COMMAND));
    assert_eq!(with["jobs"]["backfill"]["needs"][0], "backfill-sbom");
    assert_eq!(with["jobs"]["backfill-sbom"]["needs"][0], "backfill-pull");
    assert_eq!(with["jobs"]["backfill"]["environment"], "backfill");

    let minimal = render("ghcr.io", MINIMAL);
    let parsed = parse(&minimal);
    assert!(parsed["jobs"].get("backfill-sbom").is_none());
    assert!(parsed["jobs"].get("backfill-pull").is_none());
    assert!(parsed["jobs"]["backfill"].get("needs").is_none());
    assert_eq!(parsed["jobs"]["backfill"]["environment"], "backfill");
    assert!(!minimal.contains("--sbom-dir"), "no command, no sbom dir");
}

#[test]
fn backfill_permissions_are_exactly_what_signing_needs() {
    for (registry, signer, expected) in [
        (
            "ghcr.io",
            "keyless: {}",
            vec![("contents", "read"), ("id-token", "write"), ("packages", "write")],
        ),
        (
            "ghcr.io",
            "key: env://MIRROR_SIGNING_KEY",
            vec![("contents", "read"), ("packages", "write")],
        ),
        (
            "ocx.sh",
            "keyless: {}",
            vec![("contents", "read"), ("id-token", "write")],
        ),
        ("ocx.sh", "key: env://MIRROR_SIGNING_KEY", vec![("contents", "read")]),
    ] {
        let yaml = spec_yaml(registry, COMMAND).replace("keyless: {}", signer);
        let parsed = parse(&render_workflow(&spec_from_yaml(&yaml), &root_slot()));
        let mut actual: Vec<(String, String)> = parsed["jobs"]["backfill"]["permissions"]
            .as_mapping()
            .unwrap_or_else(|| panic!("{registry} / {signer}: no permissions block"))
            .iter()
            .map(|(k, v)| (k.as_str().unwrap().to_string(), v.as_str().unwrap().to_string()))
            .collect();
        actual.sort();
        let expected: Vec<(String, String)> = expected.into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        assert_eq!(actual, expected, "{registry} / {signer}");
    }
}

#[test]
fn backfill_has_the_signing_env() {
    let yaml = spec_yaml("ocx.sh", COMMAND).replace("keyless: {}", "key: env://MIRROR_SIGNING_KEY");
    let rendered = render_workflow(&spec_from_yaml(&yaml), &root_slot());
    let step = parse(&rendered)["jobs"]["backfill"]["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["name"] == "Backfill signatures and SBOMs")
        .cloned()
        .unwrap();
    assert_eq!(step["env"]["MIRROR_SIGNING_KEY"], "${{ secrets.MIRROR_SIGNING_KEY }}");
    assert_eq!(step["env"]["DRY_RUN"], "${{ inputs.dry_run }}");
    assert_eq!(step["env"]["TAGS"], "${{ inputs.tags }}");
    let run = step["run"].as_str().unwrap();
    assert!(
        run.contains(r#"ARGS+=(--dry-run)"#) && run.contains(r#"--tags "${TAGS}""#),
        "{run}"
    );
    assert!(
        run.contains(r#"pipeline sign "${ARGS[@]}" --sbom-dir .artifacts/sbom"#),
        "{run}"
    );
}

#[test]
fn backfill_downloads_the_sbom_artifact_into_the_sbom_dir() {
    let parsed = parse(&render("ghcr.io", COMMAND));
    let download = parsed["jobs"]["backfill"]["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["with"]["name"] == "sbom-backfill")
        .expect("a download step");
    assert_eq!(download["with"]["path"], ".artifacts/sbom");
}

#[test]
fn no_run_script_interpolates_an_expression() {
    for registry in ["ghcr.io", "ocx.sh"] {
        let parsed = parse(&render(registry, COMMAND));
        for (name, job) in parsed["jobs"].as_mapping().unwrap() {
            for step in job["steps"].as_sequence().into_iter().flatten() {
                if let Some(run) = step["run"].as_str() {
                    assert!(
                        !run.contains("${{ inputs.") && !run.contains("${{inputs."),
                        "{name:?} run script interpolates an input:\n{run}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_job_that_runs_the_command_holds_no_credential_and_the_pull_job_runs_no_command() {
    for (registry, prefix) in [("ghcr.io", "OCX_AUTH_ghcr_io_"), ("ocx.sh", "OCX_AUTH_ocx_sh_")] {
        let parsed = parse(&render(registry, COMMAND));
        let pull = &parsed["jobs"]["backfill-pull"];
        let sbom = &parsed["jobs"]["backfill-sbom"];

        // A step-scoped `env:` does not isolate a secret inside a job, so the
        // job that runs fetched code carries none of the credential's spellings.
        let sbom_text = serde_yaml_ng::to_string(sbom).unwrap();
        for needle in [
            "secrets.",
            "github.actor",
            "TOKEN",
            "OCX_AUTH_",
            "docker login",
            "actions/cache",
        ] {
            assert!(
                !sbom_text.contains(needle),
                "{registry}: `{needle}` in backfill-sbom:\n{sbom_text}"
            );
        }
        assert!(sbom_text.contains("persist-credentials: false") && sbom_text.contains("cache: false"));
        assert!(sbom.get("env").is_none());
        assert_eq!(sbom["needs"][0], "backfill-pull");

        // The pull job holds the credential and runs nothing fetched.
        let pull_text = serde_yaml_ng::to_string(pull).unwrap();
        assert!(pull_text.contains(&format!("{prefix}TOKEN")), "{registry}");
        assert!(!pull_text.contains("--out-dir") && !pull_text.contains("sbom.command"));
        assert!(!pull_text.contains("docker login") && !pull_text.contains("actions/cache"));
        assert!(pull_text.contains("persist-credentials: false") && pull_text.contains("cache: false"));
        assert!(pull.get("needs").is_none());
        for step in pull["steps"].as_sequence().unwrap() {
            if let Some(run) = step["run"].as_str() {
                assert!(!run.contains("--out-dir"), "{run}");
            }
        }
    }
}

#[test]
fn the_content_travels_between_the_two_jobs_as_one_named_one_day_artifact() {
    let parsed = parse(&render("ghcr.io", COMMAND));
    let with_of = |job: &str, action: &str| -> Value {
        parsed["jobs"][job]["steps"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|step| step["uses"].as_str().is_some_and(|uses| uses.starts_with(action)))
            .unwrap_or_else(|| panic!("{job} has no {action}"))["with"]
            .clone()
    };
    let upload = with_of("backfill-pull", "actions/upload-artifact@");
    assert_eq!(upload["name"], "sbom-backfill-content");
    assert_eq!(upload["path"], "content/");
    assert_eq!(upload["retention-days"], 1);
    // Package content may hold dotfiles, which an upload skips by default.
    assert_eq!(upload["include-hidden-files"], true);
    let download = with_of("backfill-sbom", "actions/download-artifact@");
    assert_eq!(download["name"], "sbom-backfill-content");
    assert_eq!(download["path"], "content/");
    assert!(download.get("pattern").is_none());

    let jobs = |name: &str| parsed["jobs"][name]["needs"].clone();
    assert_eq!(jobs("backfill-sbom")[0], "backfill-pull");
    assert_eq!(jobs("backfill")[0], "backfill-sbom");
}

#[test]
fn backfill_pull_permissions_are_read_only() {
    let ghcr = parse(&render("ghcr.io", COMMAND));
    let permissions = &ghcr["jobs"]["backfill-pull"]["permissions"];
    assert_eq!(permissions["contents"], "read");
    assert_eq!(permissions["packages"], "read");
    assert_eq!(permissions.as_mapping().unwrap().len(), 2);
    assert_eq!(
        ghcr["jobs"]["backfill-sbom"]["permissions"].as_mapping().unwrap().len(),
        1
    );

    let other = parse(&render("ocx.sh", COMMAND));
    let permissions = &other["jobs"]["backfill-pull"]["permissions"];
    assert_eq!(permissions.as_mapping().unwrap().len(), 1);
    let pull = other["jobs"]["backfill-pull"]["steps"][2]["run"].as_str().unwrap();
    assert!(
        pull.contains("unset OCX_AUTH_ocx_sh_USER OCX_AUTH_ocx_sh_TOKEN"),
        "{pull}"
    );
    assert!(
        pull.contains(r#"--pull-only "${ARGS[@]}" --content-dir content/"#),
        "{pull}"
    );
}

#[test]
fn a_nested_spec_names_itself_to_sign_positionally_and_to_sbom_by_flag() {
    let slot = slot_at("py3.13/mirror.yml");
    let rendered = render_workflow(&spec_from_yaml(&spec_yaml("ghcr.io", COMMAND)), &slot);
    assert!(
        rendered.contains("pipeline sign py3.13/mirror.yml \"${ARGS[@]}\""),
        "{rendered}"
    );
    assert!(rendered.contains("pipeline sbom --spec py3.13/mirror.yml --content-dir content/ --out-dir sbom/"));
}

#[test]
fn the_sbom_job_times_out_by_its_platforms_and_the_backfill_job_at_the_maximum() {
    // 600 s default x 1 platform = 10 min, plus 15; backfill covers every tag.
    let parsed = parse(&render("ghcr.io", COMMAND));
    assert_eq!(parsed["jobs"]["sbom"]["timeout-minutes"], 25);
    assert_eq!(parsed["jobs"]["backfill-sbom"]["timeout-minutes"], 360);
    assert_eq!(parsed["jobs"]["backfill-pull"]["timeout-minutes"], 360);
    let slow = "sbom:\n  command: [\"generate-sbom\"]\n  timeout_seconds: 1200\n";
    let parsed = parse(&render("ghcr.io", slow));
    assert_eq!(parsed["jobs"]["sbom"]["timeout-minutes"], 35);
    assert_eq!(parsed["jobs"]["backfill-sbom"]["timeout-minutes"], 360);
    assert_eq!(parsed["jobs"]["backfill-pull"]["timeout-minutes"], 360);
}
