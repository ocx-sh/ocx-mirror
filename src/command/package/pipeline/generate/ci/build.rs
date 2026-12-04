// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The build-leg rendering of a spec with a `build:` block or a `cargo` source.
//!
//! The one render-time fact is `MirrorSpec::build_kind()`. Everything per run
//! (which versions, which platforms, the build host, the toolchain) is read from
//! `plan.json` by the discover job's `jq`, so no map is baked into the workflow
//! and the plan stays the only carrier of build facts.

use crate::spec::MirrorSpec;

/// Whether the spec has a build, of either kind.
pub fn has_build(spec: &MirrorSpec) -> bool {
    spec.build_kind().is_some()
}

/// The `units` projection: every non-drift entry with `build`, once per platform.
///
/// `runner` is the build host, never the test host. `ocx_groups` is `default`
/// plus the declared groups so `ocx-mirror` stays on `PATH`.
const UNITS_FILTER: &str = r#". as $plan | [.versions[] | select(.kind != "metadata-drift" and .build != null) | . as $v | $v.platforms[] as $p | $plan.legs[$p] as $leg | {version: $v.version, platform: $p, platform_slug: $leg.platform_slug, runner: $leg.build.runner} + (if $leg.build.toolchain then {ocx_project: $leg.build.toolchain.project, ocx_groups: (["default"] + (($leg.build.toolchain.groups // []) | map(select(. != "default"))) | join(","))} else {} end)]"#;

/// Any `build.requires` value other than `toolchain`, comma-joined.
const UNKNOWN_REQUIRES_FILTER: &str = r#"[.versions[] | select(.kind != "metadata-drift") | (.build.requires // [])[] | select(. != "toolchain")] | unique | join(",")"#;

/// The `units` and `plan_sha256` job outputs, with their newline first, or nothing.
pub fn discover_outputs(spec: &MirrorSpec) -> &'static str {
    if !has_build(spec) {
        return "";
    }
    "\n      units: ${{ steps.plan.outputs.units }}\n      plan_sha256: ${{ steps.plan.outputs.plan_sha256 }}"
}

/// The discover script lines that compute `units` and `plan_sha256`, with their
/// newline first, or nothing.
pub fn discover_step(spec: &MirrorSpec) -> String {
    if !has_build(spec) {
        return String::new();
    }
    format!(
        r#"
          # Build legs: one unit per (entry with `build`, platform). The runner is the
          # build host of that platform, which may differ from its test host.
          # An unknown `requires` value means this workflow cannot honour a
          # constraint the plan states, so the run stops here, before any build.
          UNKNOWN_REQUIRES=$(jq -r '{unknown}' plan.json | tr -d '\r')
          if [ -n "${{UNKNOWN_REQUIRES}}" ]; then
            echo "::error::plan.json carries build.requires values this workflow does not implement: ${{UNKNOWN_REQUIRES}}" >&2
            exit 1
          fi
          UNITS=$(jq -c '{units}' plan.json | tr -d '\r')
          if [ "$(jq -r '.has_new' plan.json)" = "true" ] && [ "$(echo "${{UNITS}}" | jq 'length')" = "0" ]; then
            echo "::error::plan.json has new versions but no build unit" >&2
            exit 1
          fi
          echo "units=${{UNITS}}" >> "${{GITHUB_OUTPUT}}"
          echo "plan_sha256=$(sha256sum plan.json | cut -d' ' -f1)" >> "${{GITHUB_OUTPUT}}""#,
        unknown = UNKNOWN_REQUIRES_FILTER,
        units = UNITS_FILTER,
    )
}

/// The pieces of the `prepare` job that differ between the archive job (one per
/// version) and the build job (one per unit).
#[derive(Clone, Copy)]
pub struct PrepareJob {
    pub runs_on: &'static str,
    pub matrix: &'static str,
    pub ocx_inputs: &'static str,
    pub step_name: &'static str,
    pub step_settings: &'static str,
    pub artifact: &'static str,
}

/// The archive `prepare` job: one per version, on the default host.
pub const ARCHIVE_PREPARE: PrepareJob = PrepareJob {
    runs_on: "ubuntu-latest",
    matrix: "version: ${{ fromJson(needs.discover.outputs.versions) }}",
    ocx_inputs: "groups: default",
    step_name: "Prepare ${{ matrix.version.version }}",
    step_settings: "",
    artifact: "bundle-${{ matrix.version.version }}",
};

/// The `prepare` job of a build spec.
pub const BUILD_PREPARE: PrepareJob = PrepareJob {
    runs_on: "${{ matrix.runner }}",
    matrix: "include: ${{ fromJson(needs.discover.outputs.units) }}",
    // An empty `project:` disables setup-ocx's project load, and `ocx-mirror` with it:
    // a unit without a build toolchain falls back to the `ocx.toml` every other job loads.
    ocx_inputs: "project: ${{ matrix.ocx_project || 'ocx.toml' }}\n          groups: ${{ matrix.ocx_groups || 'default' }}",
    step_name: "Prepare ${{ matrix.version }} (${{ matrix.platform }})",
    // Matrix values reach the shell only through `env:`.
    step_settings: "\n        shell: bash\n        env:\n          VERSION: ${{ matrix.version }}\n          PLATFORM: ${{ matrix.platform }}",
    artifact: "bundle-${{ matrix.version }}-${{ matrix.platform_slug }}",
};

/// The single `run:` command of a build unit.
pub const BUILD_PREPARE_RUN: &str = r#"ocx-mirror package pipeline prepare{SPEC_ARG} --plan plan.json --version "$VERSION" --platform "$PLATFORM" --work-dir "$RUNNER_TEMP/ocx-mirror" --bundles-dir bundles"#;

/// The push step's `env:` line for the plan digest, or nothing.
pub fn push_env(spec: &MirrorSpec) -> &'static str {
    if has_build(spec) {
        "\n          PLAN_SHA256: ${{ needs.discover.outputs.plan_sha256 }}"
    } else {
        ""
    }
}

/// The jq expression naming every unit artifact: `bundle-<version>-<slug>`.
const UNIT_NAMES: &str = r#""bundle-\(.version)-\(.platform_slug)""#;

/// The push job's bundle download for a build spec: each unit's artifact by exact
/// name, so no pattern can merge a foreign artifact into what push signs. A unit
/// whose `prepare` failed has none and is skipped; push records `missing_bundle`.
pub fn push_bundles() -> String {
    format!(
        r#"      - name: Download the bundles
        env:
          UNITS: ${{{{ needs.discover.outputs.units }}}}
          RUN_ID: ${{{{ github.run_id }}}}
          REPOSITORY: ${{{{ github.repository }}}}
          GH_TOKEN: ${{{{ github.token }}}}
        run: |
          set -euo pipefail
          mkdir -p .artifacts/bundles
          for NAME in $(echo "${{UNITS}}" | jq -r '.[] | {names}' | tr -d '\r'); do
            if ! gh run download "${{RUN_ID}}" --repo "${{REPOSITORY}}" --name "${{NAME}}" --dir .artifacts/bundles; then
              echo "no bundle artifact ${{NAME}}"
            fi
          done
"#,
        names = UNIT_NAMES,
    )
}

/// The `sbom` job's download of one version's unit artifacts, by exact name.
/// `actions: read` (granted to the job for a build spec) is what `gh run
/// download` needs; the token reaches only this step.
pub fn sbom_bundles() -> String {
    format!(
        r#"      - name: Download the bundles of ${{{{ matrix.version.version }}}}
        env:
          UNITS: ${{{{ needs.discover.outputs.units }}}}
          VERSION: ${{{{ matrix.version.version }}}}
          RUN_ID: ${{{{ github.run_id }}}}
          REPOSITORY: ${{{{ github.repository }}}}
          GH_TOKEN: ${{{{ github.token }}}}
        run: |
          set -euo pipefail
          mkdir -p bundles
          for NAME in $(echo "${{UNITS}}" | jq -r --arg v "${{VERSION}}" '.[] | select(.version == $v) | {names}' | tr -d '\r'); do
            if ! gh run download "${{RUN_ID}}" --repo "${{REPOSITORY}}" --name "${{NAME}}" --dir bundles; then
              echo "no bundle artifact ${{NAME}}"
            fi
          done
"#,
        names = UNIT_NAMES,
    )
}
