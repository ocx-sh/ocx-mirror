// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! What a workflow of a spec with `sbom:` holds back: no ambient token, no
//! cache shared with a privileged job, no persisted checkout credential, no
//! expression in a script, and an SBOM download that names its artifact.

use super::super::*;
use super::support::*;
use serde_yaml_ng::Value;
use std::collections::BTreeSet;

/// `(fixture, registry is ghcr, has sbom.command)`.
const FIXTURES: &[(&str, bool, bool)] = &[
    ("mirror-sbom-minimal.yml", false, false),
    ("mirror-sbom-upstream.yml", false, false),
    ("mirror-sbom-command.yml", false, true),
    ("mirror-sbom-command-keyless-ghcr.yml", true, true),
    ("mirror-sbom-pypi.yml", false, true),
    ("mirror-sbom-generator.yml", false, true),
];

fn fixture_yaml(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn render_yaml(yaml: &str) -> String {
    render_workflow(&spec_from_yaml(yaml), &root_slot())
}

fn parse(rendered: &str) -> Value {
    serde_yaml_ng::from_str(rendered).unwrap_or_else(|e| panic!("{e}:\n{rendered}"))
}

fn jobs(parsed: &Value) -> Vec<(String, &Value)> {
    parsed["jobs"]
        .as_mapping()
        .unwrap()
        .iter()
        .map(|(name, job)| (name.as_str().unwrap().to_string(), job))
        .collect()
}

fn steps(job: &Value) -> &Vec<Value> {
    job["steps"].as_sequence().unwrap()
}

fn uses(step: &Value, action: &str) -> bool {
    step["uses"].as_str().is_some_and(|uses| uses.starts_with(action))
}

#[test]
fn the_workflow_grants_nothing_by_default_and_every_job_names_its_own_scopes() {
    for (fixture, ..) in FIXTURES {
        let rendered = render_yaml(&fixture_yaml(fixture));
        let parsed = parse(&rendered);
        let top = parsed
            .get("permissions")
            .unwrap_or_else(|| panic!("{fixture}: no top-level permissions"));
        assert_eq!(top.as_mapping().map(|m| m.len()), Some(0), "{fixture}: {top:?}");
        for (name, job) in jobs(&parsed) {
            assert!(
                job.get("permissions").is_some(),
                "{fixture}: job `{name}` has no permissions"
            );
        }
    }
}

#[test]
fn the_non_command_jobs_carry_the_scopes_their_steps_use() {
    let rendered = render_yaml(&fixture_yaml("mirror-sbom-command.yml"));
    let parsed = parse(&rendered);
    let scopes = |job: &str| -> BTreeSet<String> {
        parsed["jobs"][job]["permissions"]
            .as_mapping()
            .unwrap()
            .iter()
            .map(|(k, v)| format!("{}: {}", k.as_str().unwrap(), v.as_str().unwrap()))
            .collect()
    };
    let set = |items: &[&str]| -> BTreeSet<String> { items.iter().map(|s| s.to_string()).collect() };
    assert_eq!(scopes("discover"), set(&["contents: read"]));
    assert_eq!(scopes("prepare"), set(&["contents: read"]));
    assert_eq!(scopes("test"), set(&["contents: read", "actions: read"]));
    assert_eq!(scopes("notify"), set(&["contents: read"]));
    assert_eq!(
        scopes("push"),
        set(&[
            "contents: read",
            "actions: read",
            "checks: write",
            "pull-requests: write"
        ])
    );
}

#[test]
fn only_the_unprivileged_jobs_that_neither_run_nor_follow_fetched_code_keep_the_setup_ocx_cache() {
    for (fixture, _, command) in FIXTURES {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        let mut cache_off: BTreeSet<String> = BTreeSet::new();
        for (name, job) in jobs(&parsed) {
            let setup = steps(job)
                .iter()
                .find(|step| uses(step, "ocx-sh/setup-ocx@"))
                .unwrap_or_else(|| panic!("{fixture}: `{name}` has no setup-ocx"));
            if setup["with"]["cache"] == Value::Bool(false) {
                cache_off.insert(name);
            }
        }
        // `discover` forwards `secrets.GITHUB_TOKEN` and, for a `generator:` source,
        // runs fetched code, so no sbom: spec lets it restore or save a cache.
        let mut expected: BTreeSet<&str> = ["discover", "test", "push", "notify", "backfill"].into();
        if *command {
            expected.extend(["sbom", "backfill-pull", "backfill-sbom", "prepare"]);
        }
        let got: BTreeSet<&str> = cache_off.iter().map(String::as_str).collect();
        assert_eq!(got, expected, "{fixture}");
    }
}

#[test]
fn no_checkout_persists_its_credential() {
    for (fixture, ..) in FIXTURES {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        for (name, job) in jobs(&parsed) {
            for step in steps(job).iter().filter(|step| uses(step, "actions/checkout@")) {
                assert_eq!(
                    step["with"]["persist-credentials"],
                    Value::Bool(false),
                    "{fixture}: `{name}` checkout keeps its credential"
                );
            }
        }
    }
}

#[test]
fn no_expression_reaches_a_script_of_the_sbom_and_backfill_jobs() {
    for (fixture, _, command) in FIXTURES {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        let mut checked = 0;
        for (name, job) in jobs(&parsed) {
            let all_steps = name == "sbom" || name == "backfill-sbom" || name == "backfill";
            for step in steps(job) {
                let sbom_step = name == "push"
                    && step["name"]
                        .as_str()
                        .is_some_and(|step_name| step_name.contains("SBOM"));
                if !(all_steps || sbom_step) {
                    continue;
                }
                if let Some(run) = step["run"].as_str() {
                    checked += 1;
                    assert!(
                        !run.contains("${{"),
                        "{fixture}: `{name}` script carries an expression:\n{run}"
                    );
                }
            }
        }
        // A walk that matched no step proves nothing.
        assert!(
            checked >= if *command { 5 } else { 3 },
            "{fixture}: only {checked} scripts walked"
        );
    }
}

#[test]
fn the_push_job_downloads_its_versions_sbom_by_exact_name() {
    for (fixture, ..) in FIXTURES.iter().filter(|(_, _, command)| *command) {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        let push = &parsed["jobs"]["push"];
        for step in steps(push) {
            let pattern = step["with"]["pattern"].as_str().unwrap_or_default();
            assert!(
                !pattern.contains("sbom"),
                "{fixture}: a pattern download of SBOMs: {pattern}"
            );
        }
        let place = steps(push)
            .iter()
            .find(|step| step["name"].as_str().is_some_and(|name| name.contains("SBOM")))
            .unwrap_or_else(|| panic!("{fixture}: no SBOM step in push"));
        let run = place["run"].as_str().unwrap();
        assert!(
            run.contains(r#"gh run download "${RUN_ID}" --repo "${REPOSITORY}" --name "sbom-${VERSION}" --dir ".artifacts/sbom/${DIR}""#),
            "{fixture}:\n{run}"
        );
        assert!(!run.contains("sbom-*") && !run.contains("--pattern"), "{run}");
        assert!(run.contains(r#"[ -e ".artifacts/sbom/${DIR}" ]"#), "{run}");
        assert_eq!(place["env"]["GH_TOKEN"], "${{ github.token }}");
    }
}

#[test]
fn the_push_job_holds_actions_read_and_the_scopes_it_had() {
    let with_sbom = |yaml: &str| parse(&render_yaml(yaml))["jobs"]["push"]["permissions"].clone();
    for (registry, signer) in [
        ("ghcr.io", "keyless: {}"),
        ("ghcr.io", "key: env://MIRROR_SIGNING_KEY"),
        ("ocx.sh", "keyless: {}"),
        ("ocx.sh", "key: env://MIRROR_SIGNING_KEY"),
    ] {
        let yaml = fixture_yaml("mirror-sbom-command.yml")
            .replace("registry: ocx.sh", &format!("registry: {registry}"))
            .replace("key: env://MIRROR_SIGNING_KEY", signer);
        let without = yaml.replace(&yaml[yaml.find("\nsbom:").unwrap()..], "\n");
        let (with, base) = (
            with_sbom(&yaml),
            parse(&render_yaml(&without))["jobs"]["push"]["permissions"].clone(),
        );
        assert_eq!(with["actions"], "read", "{registry} / {signer}");
        match base.as_mapping() {
            // The one case with no block: the default token, now named.
            None => assert_eq!(with["contents"], "read", "{registry} / {signer}"),
            Some(base) => {
                let mut expected = base.clone();
                expected.insert("actions".into(), "read".into());
                assert_eq!(with.as_mapping().unwrap(), &expected, "{registry} / {signer}");
            }
        }
        assert!(
            with.get("packages").is_some() == (registry == "ghcr.io"),
            "{registry} / {signer}"
        );
    }
}

#[test]
fn every_sbom_spec_pushes_with_the_plan() {
    for (fixture, _, command) in FIXTURES {
        let rendered = render_yaml(&fixture_yaml(fixture));
        let parsed = parse(&rendered);
        let push = &parsed["jobs"]["push"];
        let plan_download = steps(push)
            .iter()
            .any(|step| uses(step, "actions/download-artifact@") && step["with"]["name"] == "plan");
        assert!(plan_download, "{fixture}: push does not download the plan artifact");
        let push_run = steps(push)
            .iter()
            .find(|step| step["name"] == "Push")
            .and_then(|step| step["run"].as_str())
            .unwrap();
        assert!(push_run.contains("--plan plan.json"), "{fixture}:\n{push_run}");
        assert_eq!(push_run.contains("--sbom-dir .artifacts/sbom"), *command, "{fixture}");
    }
}

#[test]
fn an_sbom_spec_copies_each_platforms_hash_file_beside_its_bundle() {
    let with = render_yaml(&fixture_yaml("mirror-sbom-command.yml"));
    let copy = r#"cp "${platform_dir}bundle.asset-sha256.json" "bundles/bundle-${V}-${P_SLUG}.asset-sha256.json""#;
    assert!(with.contains(copy), "{with}");
    // `set -e` must not end the loop body on an absent file.
    assert!(
        with.contains(r#"if [ -f "${platform_dir}bundle.asset-sha256.json" ]; then"#),
        "{with}"
    );

    let without = render_yaml(&fixture_yaml("mirror-minimal.yml"));
    assert!(!without.contains("asset-sha256"), "{without}");
}

#[test]
fn backfill_sbom_gets_the_job_maximum_and_sbom_scales_with_the_platforms() {
    let parsed = parse(&render_yaml(&fixture_yaml("mirror-sbom-command.yml")));
    assert_eq!(parsed["jobs"]["backfill-sbom"]["timeout-minutes"], 360);
    // One platform at 900 s plus the fixed 15 minutes.
    assert_eq!(parsed["jobs"]["sbom"]["timeout-minutes"], 30);
}

#[test]
fn with_a_command_the_push_job_downloads_each_bundle_by_name_never_by_pattern() {
    for (fixture, ..) in FIXTURES.iter().filter(|(_, _, command)| *command) {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        let push = &parsed["jobs"]["push"];
        for step in steps(push) {
            assert!(
                step["with"]["pattern"] != "bundle-*",
                "{fixture}: a pattern download of bundles: {step:?}"
            );
        }
        let fetch = steps(push)
            .iter()
            .find(|step| {
                step["run"]
                    .as_str()
                    .is_some_and(|run| run.contains("bundle-${VERSION}"))
            })
            .unwrap_or_else(|| panic!("{fixture}: no per-version bundle download"));
        let run = fetch["run"].as_str().unwrap();
        assert!(
            run.contains(r#"gh run download "${RUN_ID}" --repo "${REPOSITORY}" --name "bundle-${VERSION}" --dir .artifacts/bundles"#),
            "{fixture}:\n{run}"
        );
        assert_eq!(fetch["env"]["VERSIONS"], "${{ needs.discover.outputs.versions }}");
        assert_eq!(fetch["env"]["GH_TOKEN"], "${{ github.token }}");
        assert!(!run.contains("${{"), "{run}");
    }
}

#[test]
fn with_a_command_every_job_restores_no_setup_ocx_cache() {
    for (fixture, ..) in FIXTURES.iter().filter(|(_, _, command)| *command) {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        for (name, job) in jobs(&parsed) {
            for step in steps(job).iter().filter(|step| uses(step, "ocx-sh/setup-ocx@")) {
                assert_eq!(step["with"]["cache"], false, "{fixture}: `{name}` restores a cache");
            }
        }
    }
}

#[test]
fn without_a_command_the_push_job_keeps_the_pattern_download_and_prepare_its_cache() {
    for (fixture, ..) in FIXTURES.iter().filter(|(_, _, command)| !*command) {
        let parsed = parse(&render_yaml(&fixture_yaml(fixture)));
        let download = steps(&parsed["jobs"]["push"])
            .iter()
            .find(|step| step["with"]["pattern"] == "bundle-*")
            .unwrap_or_else(|| panic!("{fixture}: lost the pattern download"));
        assert_eq!(download["with"]["merge-multiple"], true);
        let setup = steps(&parsed["jobs"]["prepare"])
            .iter()
            .find(|step| uses(step, "ocx-sh/setup-ocx@"))
            .unwrap();
        assert!(setup["with"].get("cache").is_none(), "{fixture}");
    }
}

/// A job that runs code fetched at run time: the generated `sbom` jobs, the
/// upstream binaries under `test`, and a `pipeline plan` over a `generator:`.
fn runs_fetched_code(name: &str, job: &Value, generator: bool) -> bool {
    let plans = generator && format!("{job:?}").contains("pipeline plan");
    matches!(name, "sbom" | "backfill-sbom" | "test") || plans
}

/// A job that holds a credential: a write scope on the package registry or
/// the OIDC token, or any `secrets.` reference.
fn holds_a_credential(job: &Value) -> bool {
    let write = |scope: &str| job["permissions"][scope] == "write";
    write("id-token") || write("packages") || format!("{job:?}").contains("secrets.")
}

/// Any `setup-ocx` step without `cache: false` restores and saves, so a job
/// that runs fetched code (it would save) or holds a credential (it would
/// restore a poisoned entry) must have it off on every such step.
#[test]
fn every_job_that_runs_fetched_code_or_holds_a_credential_has_the_setup_ocx_cache_off() {
    for (fixture, _, command) in FIXTURES {
        let yaml = fixture_yaml(fixture);
        let parsed = parse(&render_yaml(&yaml));
        let generator = yaml.contains("generator:");
        let (mut fetched, mut privileged) = (BTreeSet::new(), BTreeSet::new());
        for (name, job) in jobs(&parsed) {
            let (is_fetched, is_privileged) = (runs_fetched_code(&name, job, generator), holds_a_credential(job));
            if is_fetched {
                fetched.insert(name.clone());
            }
            if is_privileged {
                privileged.insert(name.clone());
            }
            if !(is_fetched || is_privileged) {
                continue;
            }
            for step in steps(job).iter().filter(|step| uses(step, "ocx-sh/setup-ocx@")) {
                assert_eq!(
                    step["with"]["cache"], false,
                    "{fixture}: `{name}` (fetched code: {is_fetched}, credential: {is_privileged}) leaves the cache on"
                );
            }
        }
        // A classifier that matched nothing proves nothing.
        for expected in ["test", "push", "discover"] {
            assert!(
                fetched.contains(expected) || privileged.contains(expected),
                "{fixture}: `{expected}` was not classified: {fetched:?} / {privileged:?}"
            );
        }
        assert_eq!(
            fetched.contains("sbom") && fetched.contains("backfill-sbom"),
            *command,
            "{fixture}: {fetched:?}"
        );
        assert!(
            privileged.contains("push") && privileged.contains("backfill"),
            "{fixture}: {privileged:?}"
        );
    }
}
