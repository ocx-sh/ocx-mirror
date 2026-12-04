// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::super::*;
use super::support::*;
use tempfile::tempdir;

// ── §TestEntry union: CI render tests ──────────────────────────────────────

/// Build a `MirrorSpec` from inline YAML and call `build_matrix` on it.
fn build_matrix_from_yaml(yaml: &str) -> Vec<MatrixLeg> {
    let spec: crate::spec::MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    build_matrix(&spec)
}

#[test]
fn render_matrix_entries_emits_kind_command() {
    // A spec with `command:` must produce `kind: command` + `command: <value>` in matrix.
    let dir = tempdir().unwrap();
    let result = render_fixture("mirror-minimal.yml", dir.path());
    if let Ok(()) = result {
        let workflow = dir.path().join(".github/workflows/mirror.yml");
        let content = std::fs::read_to_string(&workflow).unwrap();
        assert!(
            content.contains("kind: command"),
            "matrix entry for command test must contain 'kind: command'; content:\n{content}"
        );
        assert!(
            content.contains("command: shfmt --version"),
            "matrix entry must contain 'command: shfmt --version'; content:\n{content}"
        );
    }
}

#[test]
fn render_matrix_entries_emits_kind_script() {
    // A spec with `script:` must produce `kind: script` + `script: <path>` in matrix.
    let dir = tempdir().unwrap();
    let result = render_fixture("mirror-all-test-kinds.yml", dir.path());
    if let Ok(()) = result {
        let workflow = dir.path().join(".github/workflows/mirror.yml");
        let content = std::fs::read_to_string(&workflow).unwrap();
        assert!(
            content.contains("kind: script"),
            "matrix entry for script test must contain 'kind: script'; content:\n{content}"
        );
        assert!(
            content.contains("script: tests/smoke.star"),
            "matrix entry must contain 'script: tests/smoke.star'; content:\n{content}"
        );
    }
}

#[test]
fn render_matrix_entries_emits_kind_script_inline() {
    // A spec with `script_inline:` must produce `kind: script_inline` with YAML
    // block scalar (`script_inline: |`) in the matrix entry.
    let dir = tempdir().unwrap();
    let result = render_fixture("mirror-all-test-kinds.yml", dir.path());
    if let Ok(()) = result {
        let workflow = dir.path().join(".github/workflows/mirror.yml");
        let content = std::fs::read_to_string(&workflow).unwrap();
        assert!(
            content.contains("kind: script_inline"),
            "matrix entry for inline test must contain 'kind: script_inline'; content:\n{content}"
        );
        assert!(
            content.contains("script_inline: |"),
            "inline test payload must use YAML block scalar ('script_inline: |'); content:\n{content}"
        );
    }
}

#[test]
fn render_all_three_kinds_in_single_spec() {
    // All three kinds must co-exist in the same matrix.
    let dir = tempdir().unwrap();
    let result = render_fixture("mirror-all-test-kinds.yml", dir.path());
    if let Ok(()) = result {
        let workflow = dir.path().join(".github/workflows/mirror.yml");
        let content = std::fs::read_to_string(&workflow).unwrap();
        assert!(content.contains("kind: command"), "command kind missing");
        assert!(content.contains("kind: script"), "script kind missing");
        assert!(content.contains("kind: script_inline"), "script_inline kind missing");
    }
}

#[test]
fn shell_loop_branches_on_test_kind() {
    // The generated shell loop must extract TEST_KIND and branch on its
    // value (command / script / script_inline). Native-only after the
    // setup-ocx migration — container path is exercised via the upstream
    // rejection test (`render_rejects_container_legs_with_usage_error`).
    let legs = build_matrix_from_yaml(
        r#"
name: shfmt
target:
  registry: ocx.sh
  repository: shfmt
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
  - name: smoke
    script: tests/smoke.star
  - name: inline
    script_inline: |
      ocx_assert(True)
platforms:
  linux/amd64:
    runner: ubuntu-latest
"#,
    );
    let shell_block = render_test_run_steps(&legs, false);

    // Must extract TEST_KIND.
    assert!(
        shell_block.contains("TEST_KIND=$(echo \"${TESTS_JSON}\" | jq -r \".[$i].kind\" | tr -d '\\r')"),
        "shell loop must extract TEST_KIND; block:\n{shell_block}"
    );
    // Must branch on command.
    assert!(
        shell_block.contains("if [ \"${TEST_KIND}\" = \"command\" ]"),
        "shell loop must have command branch; block:\n{shell_block}"
    );
    // Must branch on script.
    assert!(
        shell_block.contains("elif [ \"${TEST_KIND}\" = \"script\" ]"),
        "shell loop must have script branch; block:\n{shell_block}"
    );
    // Must handle script_inline via else branch (includes printf piped to --script -).
    assert!(
        shell_block.contains("--script -"),
        "shell loop must pipe script_inline to --script -; block:\n{shell_block}"
    );
    // Native script: uses --script $TEST_SCRIPT (not -c).
    assert!(
        shell_block.contains("--script \"${TEST_SCRIPT}\""),
        "native script branch must pass --script; block:\n{shell_block}"
    );
    // Every `ocx package test` invocation in the loop is called directly —
    // setup-ocx activates the project toolchain onto PATH for the step.
    assert!(
        shell_block.contains("ocx package test"),
        "every ocx package test invocation must be called directly (no `ocx exec --`); block:\n{shell_block}"
    );
    // Both spellings: `ocx run` is the pre-0.6 name, deleted in 0.7.
    for wrapper in ["ocx exec", "ocx run"] {
        assert!(
            !shell_block.contains(wrapper),
            "test loop must not wrap `ocx package test` in `{wrapper}`; block:\n{shell_block}"
        );
    }
    // No leftover docker injection from the previous container shape.
    assert!(
        !shell_block.contains("docker run"),
        "native-only renderer must not emit any `docker run` lines; block:\n{shell_block}"
    );
}

// Regression: native jq.exe on Windows runners emits CRLF, so without
// `tr -d '\r'` after each jq pipeline in the test job the captured
// `${VERSION}` carried a trailing CR and corrupted bundle paths
// (e.g. `bundles/bundle-3.10.0\r-windows_amd64.tar.xz`).
#[test]
fn workflow_template_strips_cr_after_jq_for_windows_runners() {
    let template = WORKFLOW_TEMPLATE;
    assert!(
        template.contains("jq -r '.[].version' | tr -d '\\r'"),
        "test job must strip CR from jq output to survive Git Bash + native jq.exe on Windows"
    );
    assert!(
        template.contains("head -n1 | tr -d '\\r' || true"),
        "CI_JOB_URL capture must strip CR before exporting the URL"
    );
}

// Regression (live W4 pypi pilot, mirror-pypi run 30874908824 job
// 91884431517): the env leg's `test_target_resolve_script` captured layer
// paths straight out of `jq -r`, and on windows-latest each captured value
// kept a trailing CR — Git Bash word-splits `$()` on LF only. `ocx package
// test` then received `…/<digest>.tar.zst\r` and died with os error 123
// ("The filename, directory name, or volume label syntax is incorrect"),
// reddening the leg's JUnit and withholding the windows index entry. The
// raw job log shows the CR verbatim, and the uploaded env-manifest.json is
// CR-free, so the CR is injected on the runner, not carried in the data.
//
// Asserted structurally rather than as a golden byte-diff: the invariant is
// "no jq capture in a Windows-reachable script escapes without `tr -d '\r'`",
// which must hold for jq pipelines added later too.
#[test]
fn every_jq_capture_in_the_test_job_scripts_strips_cr() {
    let legs = build_matrix_from_yaml(
        r#"
name: shfmt
target:
  registry: ocx.sh
  repository: shfmt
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
  - name: smoke
    script: tests/smoke.star
  - name: inline
    script_inline: |
      ocx_assert(True)
platforms:
  linux/amd64:
    runner: ubuntu-latest
"#,
    );

    // The version-matrix loop lives in the template itself; slice out its
    // step so the discover/summarize jobs (ubuntu-only, never Windows) do
    // not count.
    let version_matrix_loop = WORKFLOW_TEMPLATE
        .split_once("- name: Run tests for all versions")
        .map(|(_, rest)| rest.split("\n      - ").next().unwrap_or(rest))
        .expect("template carries the test job's version-matrix loop");

    // Every script the test job runs on a windows-latest leg: the
    // version-matrix loop, the shared per-test loop, and both
    // target-resolve variants (env and archive).
    let scripts = [
        ("version matrix loop", version_matrix_loop.to_string()),
        ("test run steps", render_test_run_steps(&legs, false)),
        ("env target resolve", test_target_resolve_script(true, true)),
        ("bare env target resolve", test_target_resolve_script(true, false)),
        ("archive target resolve", test_target_resolve_script(false, false)),
    ];

    let mut scanned = 0;
    for (label, script) in &scripts {
        // Fold shell continuations so a pipeline wrapped across lines is
        // scanned as the single logical line it runs as.
        let folded = script.replace("\\\n", " ");
        for line in folded.lines() {
            if !line.contains("jq ") {
                continue;
            }
            scanned += 1;
            assert!(
                line.contains("tr -d '\\r'"),
                "{label}: jq output is captured by the shell without stripping CR, \
                 which corrupts paths on windows-latest; line:\n{line}"
            );
        }
    }
    // Non-vacuity: 3 in the version-matrix loop, 6 in the per-test loop,
    // 3 in each of the two env resolve variants. A restructure that empties a slice must
    // fail here rather than pass by scanning nothing.
    assert_eq!(scanned, 15, "expected every known jq capture to be scanned");
}

// ── Per-version platform-set filter in the test loop ──────────────────────

#[test]
fn workflow_test_loop_skips_versions_outside_platform_set() {
    // The test loop must skip versions whose declared platform set excludes
    // this matrix leg's platform — fixes the backfill-partial false-red and
    // never re-tests out-of-window / excluded `(V, P)` pairs.
    let template = WORKFLOW_TEMPLATE;
    assert!(
        template.contains("select(.version == $v) | .platforms | index($p)"),
        "test loop must membership-check matrix.platform against the version's platform set"
    );
    assert!(
        template.contains("if [ -z \"${IN_SET}\" ]; then"),
        "test loop must `continue` when the platform is not in the version's set"
    );
}

// ── Env resolve: native Linux leg vs. a `+libc.glibc` env entry ───────────

/// Run the env resolve snippet under bash with `matrix.*` substituted against
/// a fake `bundles/V/env-manifest.json`; returns the `METADATA` it resolved.
fn resolved_env_metadata(platform: &str, container_libc: &str, entries: &[(&str, &str)]) -> String {
    resolved_env_metadata_of(
        test_target_resolve_script(true, true),
        platform,
        container_libc,
        entries,
    )
}

/// [`resolved_env_metadata`] over an explicit snippet, so a test can render the
/// bare-wheels variant or mutate the lookup.
fn resolved_env_metadata_of(snippet: String, platform: &str, container_libc: &str, entries: &[(&str, &str)]) -> String {
    let dir = tempdir().unwrap();
    let version_dir = dir.path().join("bundles/1.0.0");
    std::fs::create_dir_all(&version_dir).unwrap();
    let envs: Vec<String> = entries
        .iter()
        .map(|(plat, meta)| format!(r#"{{"platform":"{plat}","metadata_path":"{meta}","layers":[]}}"#))
        .collect();
    std::fs::write(
        version_dir.join("env-manifest.json"),
        format!(r#"{{"envs":[{}]}}"#, envs.join(",")),
    )
    .unwrap();

    let snippet = snippet
        .replace("${{ matrix.platform }}", platform)
        .replace("${{ matrix.container_libc }}", container_libc);
    let script = format!("set -euo pipefail\nVERSION=1.0.0\n{snippet}\nprintf '%s' \"${{METADATA}}\"\n");
    let output = std::process::Command::new("bash")
        .arg("-c")
        .arg(script)
        .current_dir(dir.path())
        .output()
        .expect("the resolve snippet must run under bash");
    assert!(
        output.status.success(),
        "resolve snippet failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn native_linux_leg_resolves_the_glibc_env_entry() {
    // Regression (e2e run 46791080154): wheels keys `linux/amd64+libc.glibc`
    // make `prepare` write entries with that platform, while the native leg's
    // bare `linux/amd64` matched none — METADATA fell back to the version
    // directory and `ocx package test` died with "Is a directory".
    let metadata = resolved_env_metadata(
        "linux/amd64",
        "",
        &[
            ("linux/amd64+libc.musl", "musl.json"),
            ("linux/amd64+libc.glibc", "glibc.json"),
        ],
    );
    assert_eq!(metadata, "bundles/1.0.0/glibc.json");
}

#[test]
fn native_linux_leg_still_resolves_a_featureless_env_entry() {
    let metadata = resolved_env_metadata("linux/amd64", "", &[("linux/amd64", "plain.json")]);
    assert_eq!(metadata, "bundles/1.0.0/plain.json");
}

#[test]
fn native_non_linux_leg_stays_bare() {
    let metadata = resolved_env_metadata(
        "darwin/arm64",
        "",
        &[
            ("darwin/arm64+libc.glibc", "wrong.json"),
            ("darwin/arm64", "plain.json"),
        ],
    );
    assert_eq!(metadata, "bundles/1.0.0/plain.json");
}

#[test]
fn a_platform_key_with_its_own_feature_is_left_alone() {
    let metadata = resolved_env_metadata(
        "linux/amd64+libc.musl",
        "",
        &[
            ("linux/amd64+libc.glibc", "glibc.json"),
            ("linux/amd64+libc.musl", "musl.json"),
        ],
    );
    assert_eq!(metadata, "bundles/1.0.0/musl.json");
}

#[test]
fn native_linux_leg_of_a_libc_stamped_spec_resolves_a_bare_entry() {
    // Pure wheels (default filter) under a libc-stamped key still publish a
    // bare-platform entry; the `$p` half of the lookup must serve it.
    let metadata = resolved_env_metadata("linux/amd64", "", &[("linux/amd64", "plain.json")]);
    assert_eq!(metadata, "bundles/1.0.0/plain.json");
}

#[test]
fn exact_match_lookup_mutation_misses_the_bare_entry() {
    // Mutation check for the test above: with the `$p` half of the jq dropped,
    // the same bare-only manifest resolves nothing, so the test above is not
    // passing vacuously.
    let original = test_target_resolve_script(true, true);
    let mutated = original.replace(" + [.envs[] | select(.platform == $p)]", "");
    assert_ne!(mutated, original, "the mutation must change the snippet");
    let metadata = resolved_env_metadata_of(mutated, "linux/amd64", "", &[("linux/amd64", "plain.json")]);
    assert_eq!(metadata, "bundles/1.0.0/");
}

#[test]
fn bare_wheels_spec_keeps_the_native_linux_leg_bare() {
    let snippet = test_target_resolve_script(true, false);
    assert!(
        !snippet.contains("linux/*"),
        "no native-glibc branch without a libc key"
    );
    // A glibc-stamped entry is not looked up; the bare one is found.
    let metadata = resolved_env_metadata_of(
        snippet,
        "linux/amd64",
        "",
        &[("linux/amd64+libc.glibc", "wrong.json"), ("linux/amd64", "plain.json")],
    );
    assert_eq!(metadata, "bundles/1.0.0/plain.json");
}

// ── prerequisite: every version's JUnit is written, the job fails after ──

/// The rendered "Run tests for all versions" script with its `${{ }}`
/// expressions replaced by fixed values for a two-version, one-test leg.
fn rendered_test_loop_script() -> String {
    let workflow: serde_yaml_ng::Value = serde_yaml_ng::from_str(&workflow_for("mirror-minimal.yml")).unwrap();
    let steps = workflow["jobs"]["test"]["steps"].as_sequence().unwrap();
    let step = steps
        .iter()
        .find(|s| s["name"].as_str() == Some("Run tests for all versions"))
        .expect("the test job carries the version loop step");
    let mut script = step["run"].as_str().unwrap().to_string();
    let versions =
        r#"[{"version":"1.0.0","platforms":["linux/amd64"]},{"version":"2.0.0","platforms":["linux/amd64"]}]"#;
    let tests = r#"[{"name":"version","kind":"command","command":"x"}]"#;
    for (expr, value) in [
        ("${{ needs.discover.outputs.versions }}", versions),
        ("${{ toJson(matrix.tests) }}", tests),
        ("${{ matrix.platform }}", "linux/amd64"),
        ("${{ matrix.platform_slug }}", "linux_amd64"),
        ("${{ matrix.container_id }}", "_native_"),
        ("${{ matrix.shell }}", "bash"),
        ("${{ github.repository }}", "o/r"),
        ("${{ github.run_id }}", "1"),
    ] {
        script = script.replace(expr, value);
    }
    assert!(!script.contains("${{"), "unsubstituted expression in:\n{script}");
    script
}

#[test]
fn a_failing_version_does_not_stop_the_later_versions_and_fails_the_job_after_the_loop() {
    let dir = tempdir().unwrap();
    // `gh` answers nothing; `ocx` fails for version 1.0.0 only.
    for (name, body) in [
        ("gh", "#!/usr/bin/env bash\nexit 0\n"),
        (
            "ocx",
            "#!/usr/bin/env bash\ncase \"$*\" in *:1.0.0*) exit 3 ;; esac\nexit 0\n",
        ),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let script_path = dir.path().join("step.sh");
    std::fs::write(&script_path, rendered_test_loop_script()).unwrap();

    let output = std::process::Command::new("bash")
        .arg(&script_path)
        .current_dir(dir.path())
        .env(
            "PATH",
            format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap()),
        )
        .output()
        .expect("the test loop must run under bash");

    let first = std::fs::read_to_string(dir.path().join("junit/junit-1.0.0-linux_amd64-_native_.xml")).unwrap();
    let second = std::fs::read_to_string(dir.path().join("junit/junit-2.0.0-linux_amd64-_native_.xml")).unwrap();
    assert!(
        first.contains("failures=\"1\""),
        "first version must record its failure:\n{first}"
    );
    assert!(
        second.contains("failures=\"0\""),
        "second version must still run:\n{second}"
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "job must fail after the loop: {output:?}"
    );
}

#[test]
fn the_test_job_runs_after_a_failed_prepare_but_not_after_a_cancel() {
    let workflow: serde_yaml_ng::Value = serde_yaml_ng::from_str(&workflow_for("mirror-minimal.yml")).unwrap();
    let condition = workflow["jobs"]["test"]["if"].as_str().unwrap();
    assert!(condition.contains("!cancelled()"), "test.if: {condition}");
}

const TEST_TOOLCHAIN_SPEC: &str = r#"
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
platforms:
  linux/amd64:
    runner: ubuntu-latest
    toolchain: { project: ocx.toml, groups: [test] }
tests:
  - name: version
    command: tool --version
"#;

fn test_job_step_names(yaml: &str) -> Vec<String> {
    let workflow: serde_yaml_ng::Value = serde_yaml_ng::from_str(&workflow_of(yaml)).unwrap();
    workflow["jobs"]["test"]["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(|step| step["name"].as_str().map(str::to_string))
        .collect()
}

/// setup-ocx activates only the `default` group, so a test toolchain's own
/// groups reach `PATH` through the same activation step the build legs use.
#[test]
fn a_test_toolchain_activates_its_groups_in_the_test_job() {
    let workflow: serde_yaml_ng::Value = serde_yaml_ng::from_str(&workflow_of(TEST_TOOLCHAIN_SPEC)).unwrap();
    let steps = workflow["jobs"]["test"]["steps"].as_sequence().unwrap();
    let step = steps
        .iter()
        .find(|step| step["name"].as_str() == Some("Activate the toolchain groups"))
        .expect("test job must activate the toolchain groups");
    assert_eq!(step["if"].as_str(), Some("matrix.ocx_groups"));
    assert_eq!(
        step["env"]["TOOLCHAIN_GROUPS"].as_str(),
        Some("${{ matrix.ocx_groups }}")
    );
}

#[test]
fn a_spec_without_a_test_toolchain_renders_no_activation_step() {
    let spec = TEST_TOOLCHAIN_SPEC.replace("    toolchain: { project: ocx.toml, groups: [test] }\n", "");
    assert!(!spec.contains("toolchain"));
    assert!(
        !test_job_step_names(&spec)
            .iter()
            .any(|name| name == "Activate the toolchain groups")
    );
}
