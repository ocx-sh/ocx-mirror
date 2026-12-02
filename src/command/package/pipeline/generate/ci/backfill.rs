// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The backfill dispatch mode: one workflow, one more way to start it.
//!
//! Rendered only for a spec with `sbom:`. A manual dispatch with
//! `mode: backfill` skips every mirror job and runs `backfill-pull` (the
//! registry credential, no fetched code), `backfill-sbom` (`sbom.command`, no
//! credential) then `backfill`, which signs and attests what an
//! already-mirrored tag lacks. A scheduled or push run has no `inputs`, so
//! `inputs.mode` is empty: every mirror job still runs and neither backfill
//! job is reached.
//!
//! Inputs reach a script only through `env:`, never interpolated into `run:`.

use crate::spec::MirrorSpec;

use super::matrix::{ocx_cli_version, upload_artifact_uses};
use super::permissions::{
    GHCR_REGISTRY, render_backfill_permissions, render_registry_auth_steps_via_env, render_sign_env,
};
use super::sbom::has_sbom_command;
use super::slot::SpecSlot;

/// Guard added to every mirror job.
const NOT_BACKFILL: &str = "inputs.mode != 'backfill'";

/// Condition shared by the backfill jobs.
const IS_BACKFILL: &str = "github.event_name == 'workflow_dispatch' && inputs.mode == 'backfill'";

fn has_backfill(spec: &MirrorSpec) -> bool {
    spec.sbom.is_some()
}

/// `(` before a job's own condition, or nothing.
pub fn mode_guard_open(spec: &MirrorSpec) -> &'static str {
    if has_backfill(spec) { "(" } else { "" }
}

/// `) && inputs.mode != 'backfill'` after it, or nothing. The parentheses keep
/// an `a || b` condition meaning what it meant.
pub fn mode_guard_close(spec: &MirrorSpec) -> String {
    if has_backfill(spec) {
        format!(") && {NOT_BACKFILL}")
    } else {
        String::new()
    }
}

/// The condition line of a job that had none (`discover`), with its newline
/// first, or nothing.
pub fn mode_guard_alone(spec: &MirrorSpec) -> String {
    if has_backfill(spec) {
        format!("\n    if: {NOT_BACKFILL}")
    } else {
        String::new()
    }
}

/// The `inputs:` block under `workflow_dispatch:`, with its newline first, or nothing.
pub fn render_dispatch_inputs(spec: &MirrorSpec) -> String {
    if !has_backfill(spec) {
        return String::new();
    }
    r#"
    inputs:
      mode:
        description: "mirror runs the mirror jobs; backfill signs and attests SBOMs for tags already mirrored"
        type: choice
        options: [mirror, backfill]
        default: mirror
      tags:
        description: "Backfill only: tags to process, comma separated (empty: every tag the target holds)"
        type: string
        default: ""
      dry_run:
        description: "Backfill only: report what would be signed or attested and write nothing"
        type: boolean
        default: true"#
        .to_string()
}

/// `OCX_AUTH_<slug>_` for the registry, the way ocx slugs a registry name.
fn auth_prefix(registry: &str) -> String {
    let slug: String = registry
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("OCX_AUTH_{slug}_")
}

/// The pull step of `backfill-pull`: the only step that holds a registry credential.
///
/// The credential travels in this step's `env:` as `OCX_AUTH_*`, which `ocx`
/// reads before any docker config; nothing is written to disk (no `docker
/// login`). A step-scoped `env:` does not isolate a secret inside a job, so the
/// job runs no fetched code at all: `backfill-sbom` does, in a job of its own.
fn pull_step(spec: &MirrorSpec, slot: &SpecSlot) -> String {
    let prefix = auth_prefix(&spec.target.registry);
    let (user, token, unset) = if spec.target.registry == GHCR_REGISTRY {
        ("${{ github.actor }}", "${{ secrets.GITHUB_TOKEN }}", String::new())
    } else {
        (
            "${{ secrets.OCX_MIRROR_REGISTRY_USER }}",
            "${{ secrets.OCX_MIRROR_REGISTRY_TOKEN }}",
            // An unset secret reads as an empty string; a public target is then pulled anonymously.
            format!("\n          [ -n \"${{{prefix}TOKEN}}\" ] || unset {prefix}USER {prefix}TOKEN"),
        )
    };
    format!(
        r#"      - name: Pull the packages
        env:
          TAGS: ${{{{ inputs.tags }}}}
          {prefix}USER: {user}
          {prefix}TOKEN: {token}
        run: |
          set -euo pipefail{unset}
          ARGS=()
          if [ -n "${{TAGS}}" ]; then ARGS+=(--tags "${{TAGS}}"); fi
          ocx-mirror package pipeline sbom{spec_arg} --pull-only "${{ARGS[@]}}" --content-dir content/
"#,
        spec_arg = slot.spec_arg(),
    )
}

/// GitHub's maximum job time: the jobs cover every tag the target holds and the
/// renderer cannot know how many, so the per-command `timeout_seconds` the
/// runner enforces is the real bound.
const BACKFILL_SBOM_TIMEOUT_MINUTES: u64 = 360;

/// Name of the artifact that carries the pulled packages between the two jobs.
const CONTENT_ARTIFACT: &str = "sbom-backfill-content";

fn render_backfill_pull_job(spec: &MirrorSpec, slot: &SpecSlot) -> String {
    let packages = if spec.target.registry == GHCR_REGISTRY {
        "\n      packages: read"
    } else {
        ""
    };
    format!(
        r#"  # Holds the registry credential and runs nothing fetched: it pulls the
  # packages and hands them to `backfill-sbom` as an artifact. Artifacts do not
  # keep links, empty directories or file modes; the content form reads files only.
  backfill-pull:
    if: {IS_BACKFILL}
    runs-on: ubuntu-latest
    timeout-minutes: {timeout}
    permissions:
      contents: read{packages}
    steps:
      - uses: actions/checkout@de0fac2e4500dabe0009e67214ff5f5447ce83dd  # v6.0.2
        with:
          persist-credentials: false
      - uses: ocx-sh/setup-ocx@eaeb6788da6191868a1310cc2bba93233b586369  # v1.4.1
        with:
          version: "{cli_version}"
          groups: default
          cache: false
{pull}      {upload}
        with:
          name: {CONTENT_ARTIFACT}
          path: content/
          retention-days: 1
          include-hidden-files: true
          if-no-files-found: ignore

"#,
        cli_version = ocx_cli_version(),
        timeout = BACKFILL_SBOM_TIMEOUT_MINUTES,
        pull = pull_step(spec, slot),
        upload = upload_artifact_uses(),
    )
}

fn render_backfill_sbom_job(slot: &SpecSlot) -> String {
    format!(
        r#"  # Runs the fetched `sbom.command` over the pulled content. No secret, no
  # token, no registry login: the credential lives in `backfill-pull`.
  backfill-sbom:
    needs: [backfill-pull]
    if: {IS_BACKFILL}
    runs-on: ubuntu-latest
    timeout-minutes: {timeout}
    permissions:
      contents: read
    steps:
      - uses: actions/checkout@de0fac2e4500dabe0009e67214ff5f5447ce83dd  # v6.0.2
        with:
          persist-credentials: false
      - uses: ocx-sh/setup-ocx@eaeb6788da6191868a1310cc2bba93233b586369  # v1.4.1
        with:
          version: "{cli_version}"
          groups: default
          cache: false
      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c  # v8.0.1
        with:
          name: {CONTENT_ARTIFACT}
          path: content/
      - name: Generate the SBOMs
        run: |
          set -euo pipefail
          ocx-mirror package pipeline sbom{spec_arg} --content-dir content/ --out-dir sbom/
      {upload}
        with:
          name: sbom-backfill
          path: sbom/
          retention-days: 1
          if-no-files-found: ignore

"#,
        cli_version = ocx_cli_version(),
        timeout = BACKFILL_SBOM_TIMEOUT_MINUTES,
        spec_arg = slot.spec_arg(),
        upload = upload_artifact_uses(),
    )
}

fn render_backfill_job(spec: &MirrorSpec, slot: &SpecSlot) -> String {
    let command = has_sbom_command(spec);
    let needs = if command { "\n    needs: [backfill-sbom]" } else { "" };
    let (download, sbom_dir) = if command {
        (
            r#"      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c  # v8.0.1
        with:
          name: sbom-backfill
          path: .artifacts/sbom
"#,
            " --sbom-dir .artifacts/sbom",
        )
    } else {
        ("", "")
    };
    format!(
        r#"  # Signs what an already-mirrored tag lacks and attests its SBOM. The
  # `backfill` environment lets an operator require a reviewer.
  backfill:{needs}
    if: {IS_BACKFILL}
    runs-on: ubuntu-latest
    environment: backfill
{permissions}    steps:
      - uses: actions/checkout@de0fac2e4500dabe0009e67214ff5f5447ce83dd  # v6.0.2
        with:
          persist-credentials: false
      - uses: ocx-sh/setup-ocx@eaeb6788da6191868a1310cc2bba93233b586369  # v1.4.1
        with:
          version: "{cli_version}"
          groups: default
          cache: false
{download}{auth}      - name: Backfill signatures and SBOMs
        if: ${{{{ steps.creds.outputs.have == 'true' }}}}
        env:
          TAGS: ${{{{ inputs.tags }}}}
          DRY_RUN: ${{{{ inputs.dry_run }}}}{sign_env}
        run: |
          set -euo pipefail
          ARGS=()
          if [ "${{DRY_RUN}}" = "true" ]; then ARGS+=(--dry-run); fi
          if [ -n "${{TAGS}}" ]; then ARGS+=(--tags "${{TAGS}}"); fi
          ocx-mirror package pipeline sign{spec_arg} "${{ARGS[@]}}"{sbom_dir}

"#,
        permissions = render_backfill_permissions(spec),
        cli_version = ocx_cli_version(),
        auth = render_registry_auth_steps_via_env(spec),
        sign_env = render_sign_env(spec),
        spec_arg = slot.spec_positional(),
    )
}

/// The backfill jobs, each ending in a blank line, or nothing.
pub fn render_backfill_jobs(spec: &MirrorSpec, slot: &SpecSlot) -> String {
    if !has_backfill(spec) {
        return String::new();
    }
    let mut jobs = String::new();
    if has_sbom_command(spec) {
        jobs.push_str(&render_backfill_pull_job(spec, slot));
        jobs.push_str(&render_backfill_sbom_job(slot));
    }
    jobs.push_str(&render_backfill_job(spec, slot));
    jobs
}
