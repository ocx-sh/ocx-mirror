// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The `sbom` job: the one place a spec's `sbom.command` runs in CI.
//!
//! The command is code fetched at run time (`uvx --from git+…`), so the job
//! holds nothing worth stealing: `contents: read` and nothing else, no
//! `env:` secret, no registry login, no `id-token`, a checkout that does not
//! persist its credential, and no cache a later job could be poisoned
//! through. Its only output is an artifact the push job treats as untrusted.
//!
//! A spec without `sbom.command` renders none of this, byte for byte.

use crate::spec::MirrorSpec;

use super::backfill::{mode_guard_close, mode_guard_open};
use super::build::{self, has_build};
use super::matrix::{ocx_cli_version, upload_artifact_uses};
use super::permissions::{
    GHCR_REGISTRY, SIGNING_PUSH_PERMISSIONS, render_discover_permissions, render_push_permissions,
};
use super::slot::SpecSlot;

/// Whether the spec names a generator command, the only thing that adds a job.
pub fn has_sbom_command(spec: &MirrorSpec) -> bool {
    spec.sbom.as_ref().is_some_and(|sbom| sbom.command.is_some())
}

/// Every way the mirror workflow of a spec with `sbom:` differs from one without,
/// in one place: least-privilege job permissions, no persisted checkout
/// credential, no `setup-ocx` cache on a job that runs fetched code or holds a
/// credential, and with `sbom.command` a push job that downloads bundles by name.
///
/// A spec without `sbom:` takes the empty branch of every method and renders
/// byte for byte what it always did (requirement 12: existing mirrors' goldens
/// and drift guards do not move). The same hardening for the jobs those specs
/// already have is the owner's call, reported separately, so it stays out of
/// the shared template arms.
pub struct SbomHardening<'a> {
    spec: &'a MirrorSpec,
    on: bool,
}

/// The `setup-ocx` line that turns the cache off, appended to its last input.
const CACHE_OFF: &str = "
          cache: false";

fn contents_read() -> &'static str {
    "    permissions:\n      contents: read\n"
}

impl<'a> SbomHardening<'a> {
    pub fn new(spec: &'a MirrorSpec) -> Self {
        Self {
            spec,
            on: spec.sbom.is_some() || has_build(spec),
        }
    }

    /// Fill the placeholders this type owns.
    ///
    /// A cache is skipped where code fetched at run time runs (`test`, and
    /// `discover`, whose `pipeline plan` runs a `generator:`) or where a
    /// credential is held (`push` for the package scope, `discover` for the
    /// forwarded `GITHUB_TOKEN`, `notify` for the webhook), so a poisoned entry
    /// cannot reach a privileged job and no such job saves one. `prepare` keeps
    /// it unless `sbom.command` fetches code: it holds `contents: read` only.
    pub fn apply(&self, workflow: String) -> String {
        let ghcr = self.spec.target.registry == GHCR_REGISTRY;
        let when = |text: &'static str| if self.on { text } else { "" };
        workflow
            .replace("{TOP_PERMISSIONS}", when("permissions: {}\n\n"))
            .replace(
                "{NO_PERSIST}\n",
                when("        with:\n          persist-credentials: false\n"),
            )
            .replace("{PREPARE_PERMISSIONS}", when(contents_read()))
            .replace(
                "{TEST_PERMISSIONS}",
                when("    permissions:\n      contents: read\n      actions: read\n"),
            )
            .replace("{NOTIFY_PERMISSIONS}", when(contents_read()))
            .replace("{DISCOVER_PERMISSIONS}", &self.discover_permissions(ghcr))
            .replace("{PUSH_PERMISSIONS}", &self.push_permissions())
            .replace("{PUSH_BUNDLES}", &self.push_bundles())
            .replace("{CACHE_DISCOVER}", when(CACHE_OFF))
            .replace(
                "{CACHE_PREPARE}",
                if has_sbom_command(self.spec) { CACHE_OFF } else { "" },
            )
            .replace("{CACHE_TEST}", when(CACHE_OFF))
            .replace("{CACHE_PUSH}", when(CACHE_OFF))
            .replace("{CACHE_NOTIFY}", when(CACHE_OFF))
    }

    fn discover_permissions(&self, ghcr: bool) -> String {
        if self.on && !ghcr {
            contents_read().to_string()
        } else {
            render_discover_permissions(self.spec).to_string()
        }
    }

    /// The push job's bundle download. The fetched-code `sbom` job holds the
    /// runner's artifact token and could upload an extra `bundle-*` artifact
    /// that a pattern download would merge and the mirror would then sign, so
    /// with `sbom.command` each version's bundle is fetched by its exact name.
    /// A version whose `prepare` leg failed has none and is skipped, as the
    /// pattern download skipped it.
    fn push_bundles(&self) -> String {
        if has_build(self.spec) {
            return build::push_bundles();
        }
        if !has_sbom_command(self.spec) {
            return r#"      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c  # v8.0.1
        with:
          pattern: bundle-*
          path: .artifacts/bundles/
          merge-multiple: true
"#
            .to_string();
        }
        r#"      - name: Download the bundles
        env:
          VERSIONS: ${{ needs.discover.outputs.versions }}
          RUN_ID: ${{ github.run_id }}
          REPOSITORY: ${{ github.repository }}
          GH_TOKEN: ${{ github.token }}
        run: |
          set -euo pipefail
          mkdir -p .artifacts/bundles
          for VERSION in $(echo "${VERSIONS}" | jq -r '.[].version' | tr -d '\r'); do
            if ! gh run download "${RUN_ID}" --repo "${REPOSITORY}" --name "bundle-${VERSION}" --dir .artifacts/bundles; then
              echo "no bundle artifact for ${VERSION}"
            fi
          done
"#
        .to_string()
    }

    /// The push job's scopes, plus an explicit block where it used to run on
    /// the repository default token. `actions: read` is what both `gh api
    /// …/jobs` and `gh run download` need, and every arm already carries it.
    fn push_permissions(&self) -> String {
        let base = render_push_permissions(self.spec);
        if self.on && base.is_empty() {
            SIGNING_PUSH_PERMISSIONS.to_string()
        } else {
            base
        }
    }
}

/// Shell test shared by the `sbom` and push jobs: the directory name a version
/// maps to (`+` becomes `_`) must be one safe path component.
const SAFE_DIR_CHECK: &str = r#"[[ "${DIR}" =~ ^[A-Za-z0-9_][A-Za-z0-9._-]*$ ]]"#;

/// `timeout-minutes` of the `sbom` jobs: one command run per platform at
/// `sbom.timeout_seconds` each, rounded up, plus 15 minutes for checkout, setup and upload.
pub fn sbom_job_timeout_minutes(spec: &MirrorSpec) -> u64 {
    let seconds = spec.sbom.as_ref().map_or(0, |sbom| sbom.timeout_seconds);
    let platforms = spec.platforms.as_ref().map_or(1, |platforms| platforms.len().max(1)) as u64;
    (seconds * platforms).div_ceil(60) + 15
}

/// The `sbom` job block, ending in a blank line, or nothing.
pub fn render_sbom_job(spec: &MirrorSpec, slot: &SpecSlot) -> String {
    if !has_sbom_command(spec) {
        return String::new();
    }
    let upload = upload_artifact_uses();
    let built = has_build(spec);
    let (condition, permissions, bundles) = if built {
        (
            format!(
                "${{{{ !cancelled() && {}needs.discover.outputs.has_new == 'true'{} }}}}",
                mode_guard_open(spec),
                mode_guard_close(spec)
            ),
            "contents: read\n      actions: read",
            build::sbom_bundles(),
        )
    } else {
        (
            format!(
                "{}needs.discover.outputs.has_new == 'true'{}",
                mode_guard_open(spec),
                mode_guard_close(spec)
            ),
            "contents: read",
            r#"      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c  # v8.0.1
        with:
          name: bundle-${{ matrix.version.version }}
          path: bundles/
"#
            .to_string(),
        )
    };
    format!(
        r#"  # Runs the spec's `sbom.command` over each prepared bundle. The command is
  # fetched code, so this job has no secret, no token beyond `contents: read`,
  # no registry login, no persisted checkout credential and no cache.
  sbom:
    needs: [discover, prepare]
    if: {condition}
    runs-on: ubuntu-latest
    timeout-minutes: {timeout}
    permissions:
      {permissions}
    strategy:
      fail-fast: false
      matrix:
        version: ${{{{ fromJson(needs.discover.outputs.versions) }}}}
    steps:
      - uses: actions/checkout@de0fac2e4500dabe0009e67214ff5f5447ce83dd  # v6.0.2
        with:
          persist-credentials: false
      - uses: ocx-sh/setup-ocx@eaeb6788da6191868a1310cc2bba93233b586369  # v1.4.1
        with:
          version: "{cli_version}"
          groups: default
          cache: false
{bundles}      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c  # v8.0.1
        with:
          name: plan
      - id: generate
        name: Generate the SBOMs for ${{{{ matrix.version.version }}}}
        env:
          VERSION: ${{{{ matrix.version.version }}}}
        run: |
          set -euo pipefail
          DIR="${{VERSION//+/_}}"
          {safe_dir} || {{ echo "version '${{VERSION}}' is not one safe path component" >&2; exit 1; }}
          ocx-mirror package pipeline sbom{spec_arg} \
            --bundles-dir bundles \
            --out-dir sbom \
            --version "${{VERSION}}" \
            --plan plan.json
          echo "dir=${{DIR}}" >> "${{GITHUB_OUTPUT}}"
      # Only this version's directory travels, flat, so the push job can place
      # it under its own version and no leg can write another version's file.
      {upload}
        with:
          name: sbom-${{{{ matrix.version.version }}}}
          path: sbom/${{{{ steps.generate.outputs.dir }}}}/
          retention-days: 1
          if-no-files-found: ignore

"#,
        cli_version = ocx_cli_version(),
        timeout = sbom_job_timeout_minutes(spec),
        safe_dir = SAFE_DIR_CHECK,
        spec_arg = slot.spec_arg(),
    )
}

/// `, sbom` appended to the push job's `needs`, or nothing.
pub fn sbom_push_needs(spec: &MirrorSpec) -> &'static str {
    if has_sbom_command(spec) { ", sbom" } else { "" }
}

/// The push job's steps for the SBOM, or nothing: the plan artifact the verb
/// reads each platform's upstream SBOM from, and with `sbom.command` one
/// download per version.
///
/// The push job loops over versions, so the artifact cannot be a static
/// `download-artifact` per version. `gh run download --name sbom-<version>`
/// takes one exact name, so no pattern another leg's artifact could satisfy
/// reaches the push job, and each version lands in its own directory. That call
/// needs `actions: read`, which the push job already holds. A version whose
/// `sbom` leg failed has no artifact; it is skipped and the push refuses that
/// version when its file is missing.
pub fn render_push_sbom_steps(spec: &MirrorSpec) -> String {
    if spec.sbom.is_none() && !has_build(spec) {
        return String::new();
    }
    let mut steps = String::from(
        r#"      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c  # v8.0.1
        with:
          name: plan
"#,
    );
    if has_sbom_command(spec) {
        steps.push_str(&format!(
            r#"      - name: Download and place the SBOMs
        env:
          VERSIONS: ${{{{ needs.discover.outputs.versions }}}}
          RUN_ID: ${{{{ github.run_id }}}}
          REPOSITORY: ${{{{ github.repository }}}}
          GH_TOKEN: ${{{{ github.token }}}}
        run: |
          set -euo pipefail
          mkdir -p .artifacts/sbom
          for VERSION in $(echo "${{VERSIONS}}" | jq -r '.[].version' | tr -d '\r'); do
            DIR="${{VERSION//+/_}}"
            {safe_dir} || {{ echo "skip unsafe version '${{VERSION}}'" >&2; continue; }}
            # `1.0+a` and `1.0_a` share a directory; the second one is left out
            # and fails at push like a missing file instead of aborting every version.
            if [ -e ".artifacts/sbom/${{DIR}}" ]; then
              echo "sbom directory collision for ${{VERSION}} (${{DIR}})" >&2
              continue
            fi
            if ! gh run download "${{RUN_ID}}" --repo "${{REPOSITORY}}" --name "sbom-${{VERSION}}" --dir ".artifacts/sbom/${{DIR}}"; then
              echo "no sbom artifact for ${{VERSION}}"
              rm -rf -- ".artifacts/sbom/${{DIR}}"
            fi
          done
"#,
            safe_dir = SAFE_DIR_CHECK,
        ));
    }
    steps
}

/// The push command line's SBOM flags, or nothing. `--plan` is required
/// whenever the spec has `sbom:`; `--sbom-dir` only when a command wrote files.
pub fn sbom_push_flags(spec: &MirrorSpec) -> &'static str {
    if has_build(spec) {
        return if has_sbom_command(spec) {
            " \\\n            --plan plan.json \\\n            --plan-sha256 \"${PLAN_SHA256}\" \\\n            --sbom-dir .artifacts/sbom"
        } else {
            " \\\n            --plan plan.json \\\n            --plan-sha256 \"${PLAN_SHA256}\""
        };
    }
    match (spec.sbom.is_some(), has_sbom_command(spec)) {
        (false, _) => "",
        (true, false) => " \\\n            --plan plan.json",
        (true, true) => " \\\n            --plan plan.json \\\n            --sbom-dir .artifacts/sbom",
    }
}
