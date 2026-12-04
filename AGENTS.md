# ocx-mirror — Agent Instructions

Guide AI coding agents (Claude Code, Codex, OpenCode) in this repo. `CLAUDE.md` is a one-line pointer here.

## What is ocx-mirror

Standalone Rust CLI (`ocx-mirror`) that mirrors upstream tool releases
(GitHub Releases, URL indexes) into OCI registries as
[OCX](https://github.com/ocx-sh/ocx) packages. Split out of the ocx mono-repo;
same authors, same conventions. Architecture rule:
[.claude/rules/subsystem-mirror.md](./.claude/rules/subsystem-mirror.md)
(module map, pipeline phases, spec format, error model).

## Product

Overview: [docs/index.md](./docs/index.md) — what it does, how it works.
Users: repo operators publishing tool mirrors; runs locally and in GitHub Actions.
Comparable tools: aqua registry, mise/asdf backends, ubi, `crane`/`oras` (raw OCI copy).
Research keywords: OCI artifacts, ORAS, GitHub Releases API, cascade tags, registry mirroring.

Principle: every ocx-mirror capability is reachable as **one command** an operator
can paste into any CI system; rendered pipelines are a GitHub-only convenience,
never the only path. Corporate users run GitLab, Jenkins, or a cron box, and
their runners, proxies, and auth are not ours to model — ship the command,
document the four-line job, let them own the pipeline.

Principle (hard rule, owner ruling 2026-12-03): **`plan.json` is declarative.** It states
*what* a run must do: versions, platforms, resolved sources, build and SBOM facts, the
runner and tool group a leg needs. It never states *how* a CI system does it: no jobs, no
job dependencies, no step lists, no CI-vendor vocabulary. Turning the plan into a pipeline
is a renderer's concern, and a renderer is replaceable, by an operator's own script too.
The built-in GitHub renderer is one renderer among others. A design that needs a job graph
in the plan, or a fact only the built-in renderer can see, is wrong: add a declarative
fact to the published contract (`docs/reference/plan-json.md`) instead. Known gap: the
built-in renderer still reads the spec directly, tracked in
[#129](https://github.com/ocx-sh/ocx-mirror/issues/129); new work must not widen it.

## Layout

| Path | Purpose |
|------|---------|
| `src/` | The root crate (binary `ocx-mirror`): CLI dispatch (`command/`), `main.rs`, the `lib.rs` façade; package manifest at repo root |
| `crates/ocx_mirror_*` | Cargo workspace members from the phase-1 crate split (`error`, `http`, `pipeline`, `report`, `source`, `spec`, `test_support`); each `Cargo.toml` inherits `[workspace.dependencies]` via `.workspace = true` |
| `crates/crate_map.toml` | Authority for which crate may depend on which; enforced by `tests/workspace_structure.rs` |
| `external/ocx` | **git submodule** — vendored ocx; its `ocx_*` crates are path deps into it |
| `tests/workspace_structure.rs` | Reads `cargo metadata`; fails naming the offender on any crate-map violation (upward edge, unlisted `ocx_*`, missing `[lints] workspace = true`, …) — the enforcement half of `crates/crate_map.toml` |
| `tests/source_scan.rs` | Cross-crate source scans that need the whole tree at once: the extra-roots self-scan (walks `src/` and every `crates/*/src/`) and the cross-crate `include_str!` factory scan |
| `tests/fixtures/` | Renderer/spec fixtures for unit tests |
| `MODULE.bazel` (+ `.lock`), `.bazelrc`, `.bazelversion` | Bazel module (Linux dev loop, CI's `Smoke (Linux)` job, and every release binary — `task bazel:build:release TARGET=<triple>`: all six triples (musl, darwin, windows-gnullvm) cross-built from Linux with rules_rs and the hermetic llvm toolchain, real provenance from `release/`; only non-Linux dev loops stay cargo). Remote cache `bazel-cache.ocx.sh/v1`, shared with ocx; CI writes on the `main` push only. Third-party crates come from `Cargo.lock` via rules_rs `crate.from_cargo` (`@crates//:<name>-<version>`); no Bazel-side lock file. `bazel/rules_rs_transitive_path_deps.patch` (3 files, a 171-line patch, applied by `single_version_override`) lets rules_rs resolve the transitive `ocx_*` path crates in `external/ocx` ([hermeticbuild/rules_rs#181](https://github.com/hermeticbuild/rules_rs/issues/181), [#273](https://github.com/hermeticbuild/rules_rs/issues/273)); drop it once #181 lands in a rules_rs release. `rules_ocx` is taken from its main commit by `git_override` (the released 0.5.1 bootstraps an ocx that refuses the root `ocx.lock`, a version 4 file); drop the override for a plain `bazel_dep` once a rules_ocx release carries the fix |
| `BUILD.bazel`, `crates/*/BUILD.bazel`, `test/BUILD.bazel` | Hand-written Bazel packages (root lib/bin + tests, the seven crates, the acceptance suite as one `sh_test`); `bazel:build:drift` keeps their edges equal to Cargo's |
| `crates/TEST_TARGET_MAP.toml` | Per-target Bazel test counts (rise only); no `[[excluded]]` rows — every nextest case runs under Bazel (`bazel:test:coverage`) |
| `scripts/` | Gate tooling: `accept_floor.py`, `bazel_test_floor.py`, `bazel_build_drift.py`, `bazel_cache_check.py`, `bep_to_otlp.py`, `bazel_scoped.py`, `bazel_execlog_keys.py`, `bazel_tag_guard.py`, `release_readiness_gate.py` (each has `--self-test`; `scripts/BUILD.bazel` runs all nine, `.github/actions/bazel-cache-rc/selftest.sh`, the telemetry pytest and the six release pytests (prune-select, SBOM, ocx identity, backfill, mirror publish, workflow guards) as cached `py_test`s — `task bazel:test:scripts`, which `task scripts:self-test` calls on Linux; `scripts/requirements.lock` pins pytest/PyYAML) |
| `scripts/publish_mirror_package.sh`, `release_prune_select.py`, `release_sbom.py`, `backfill_release.py` | Release tooling ported from ocx (package + push, tag pruning selection for dev, pull request, canary and candidate builds, per-triple CycloneDX SBOM, sign/attest backfill); each has a `scripts/test_*.py` pytest registered as a `py_test` in `scripts/BUILD.bazel` |
| `.github/actions/release-ocx/` + `scripts/release_ocx_identity.py` | Installs the pinned publishing `ocx` (`[group.release.tools]` of the root `ocx.toml`, with `git-cliff` and `cargo-cyclonedx`; reached with `ocx exec -g release --`) after verifying its locked digest against `ocx-identity.env`; the script lets only `mode=dev` accept an ocx signed from a branch. Release-scheme rule → [workflow-release.md](./.claude/rules/workflow-release.md) |
| `scripts/windows_local.sh` | Runs the acceptance suite against a Windows `ocx-mirror.exe` from WSL, staged on `C:` and run through `cmd.exe`; `task test:windows-local MODE=accept EXE=<path>` |
| `scripts/test_telemetry_names.py` | pytest (not `--self-test`) for the telemetry names + never-fail contract; `task telemetry:self-test` |
| `test/bazel_accept.sh` | The `//test:acceptance` `sh_test` runner: points the harness at the Bazel-built `ocx-mirror` and the pinned `ocx`, then `pytest -n auto`; the target starts its own zot (no fixed ports) |
| `.github/actions/test-telemetry/` | Composite action pushing a JUnit report's timings to otel.ocx.sh from CI (the `push` task's CI half) |
| `.github/actions/bazel-cache-rc/` | Verbatim ocx port: writes the CI-only Bazel cache credential rc under `$RUNNER_TEMP` (read on every lane, write on the `main` push only); `selftest.sh` runs under `task scripts:self-test` |
| `test/` | pytest acceptance harness. `src/zot.py` starts per-session zot registries on free ports (`OCX_TEST_<NAME>_PORT`; binary from `OCX_TEST_ZOT`, `PATH`, or `ocx exec zot --`). Docker is needed only for `legacy_registry` (registry:2) and Sigstore; `OCX_TEST_NO_DOCKER=1` skips both. `OCX_TEST_RELEASE_BINARY=1` marks a release binary (skips `requires_testing_build`); `requires_posix_shell` skips on Windows. `test/limits/<os>-release/` holds that lane's floors and `SKIPS.md`, checked by `scripts/accept_floor.py` |
| `docs/` + `mkdocs.yml` | mkdocs-material site → GitHub Pages; built by Bazel as `//docs:site` (`docs/BUILD.bazel`, hermetic + remote-cacheable) from the hashed `docs/requirements.lock` |
| `packaging/metadata.json` | OCX package metadata used by publish workflows |
| `CATALOG.md` + `assets/logo.svg` | Registry catalog description — pushed via `ocx package description push` in `release.yml`'s `publish` job (frontmatter = title/description/keywords) |
| `src/command/package/pipeline/generate/templates/` | Workflow templates baked into the binary (Renovate customManager bumps their action pins) |

## Dependency model (read before touching Cargo.toml)

- Ten `ocx_*` path rows into `external/ocx/crates/` — NOT published crates.
  They live in root `[workspace.dependencies]` once, and every member that
  needs one takes it `.workspace = true`. `ocx_python` (PEP 751 lock → OCX
  package translation) is one of them; its git-pinned `uv-*` rows live in
  ocx's `[workspace.dependencies]` and move with the pointer. Bumping ocx
  = bumping the submodule pointer (procedure in README.md); the row list
  changes only when the code names a new crate.
- **Only ecosystem- or interface-tier crates may get a row.** ocx's `task
  satellite:verify` (a `verify-deep.yml` job) asserts this workspace resolves
  no internal-tier crate: internal code carries no stability at all, so a link
  is a break waiting for the next rename. `ocx_shell` and `ocx_announce` were
  dropped for this reason ([ocx-sh/ocx#497](https://github.com/ocx-sh/ocx/issues/497));
  what each was doing is now `--ci-annotations` on the push argv and
  `crates/ocx_mirror_spec/src/forge.rs` respectively.
- **Never add a row for `ocx` itself** (`external/ocx/crates/ocx_cli`). It is an
  application, not a library with an interface, and linking it for two imports
  cost 160 packages — the whole Starlark host, an LSP/DAP/REPL stack and the gix
  family. The two things the mirror wanted from it are mirror-owned now:
  `src/tracing_init.rs` (a verbatim copy of ocx's, feature-tracked through the
  `tracing-subscriber` row) and `ocx_mirror_error::tls_exit_code` (a copy of ocx's
  `impl ClassifyExitCode for TlsError`, guarded by an exhaustive match and the
  `tls_error_codes_match_ocx` unit test). Both are deleted upstream-side only by
  the `ocx_tracing` extraction named in `src/tracing_init.rs`.
- `[patch.crates-io]` re-declares ocx's fork patches pointing into the
  **nested** submodules (`external/ocx/external/...`). Patches do not travel
  with path deps; dropping the table silently resolves unpatched crates.io
  releases. `task bazel:patch:check` (CI) asserts the fork binding in both
  graphs: Cargo.toml + Cargo.lock, and `Cargo.lock` is the only lock Bazel reads.
- Dependency feature lists for deps shared with ocx are copied
  exactly from ocx's `[workspace.dependencies]` — keep in sync on submodule
  bumps. `octocrab` is mirror-owned outright — no ocx equivalent exists to sync
  against. `url` **was** mirror-owned; **since v0.6.0** ocx declares it too
  (`url = { version = "2.5.8", features = ["serde"] }`), the mirror already
  matches it byte-for-byte, and it now belongs in the copy-exactly set.
  `rustls` is mirror-owned too: ocx only pulls it as a
  feature of its own `reqwest` dependency, never as a bare top-level
  dependency, so there is nothing to copy. **Since v0.5.8** `reqwest` is back
  in ocx's `[workspace.dependencies]` (`ocx_oci` depends on it directly), and
  ocx-mirror **tracks its major** — `0.13`, `rustls`, plus `json` which is
  mirror-owned. Keep them on one major: a split major linked two copies of the
  crate and made `ocx_oci`'s reqwest types unnameable here, which is how the
  mirror ended up with its own TLS-root handling and a corporate CA that no leg
  trusted. `crates/ocx_mirror_http/src/lib.rs` now calls `ocx_util::tls::seed_embedded_roots`
  directly. **Since v0.6.1** ocx adds `system-proxy` (its SSRF guard consults
  reqwest's own proxy matcher), so the mirror carries it too — copy-exactly.
- `vergen-gix` (root `[build-dependencies]`, the provenance `build.rs`) is
  copy-exactly from `ocx_cli`'s own row, `=` pin included.
- Clone/checkout always `--recurse-submodules`.

## Build & Development

Task runner [`task`](https://taskfile.dev). `task setup` (toolchain, grim client files, git hooks), `task` (fast check),
`task verify:scoped` (what the change reaches), `task rust:verify` (Rust-only loop gate),
`task verify` (full gate — CI runs it; **agents never run it locally**, 20–30 min),
`task test:parallel` (acceptance), `task docs:serve`. Toolchain via direnv +
`ocx direnv export` (`ocx.toml`). Always `cargo fmt` (`task
rust:format:apply`) before commit, `task verify:scoped` after implementation.
Verification levels → [workflow-git.md](./.claude/rules/workflow-git.md). The deep
tier (`verify-deep`: nightly, or the `run-deep` label) is not dispatched per PR.
On Linux and in CI, fmt, clippy and the `jsonschema` feature check are Bazel
lanes too — `bazel:lint:fmt`, `bazel:lint:clippy` (`.bazelrc` configs
`rustfmt`/`clippy`, first-party targets only, warnings denied),
`bazel:build:jsonschema` (the `*_jsonschema` variant rules); `task
rust:lint` dispatches, cargo stays the macOS/Windows arm.

Test builds carry the `__testing` feature (`task rust:build`, the harness
build): `build.rs` then bakes the placeholders of `testing_provenance.env`
instead of git/CI provenance, so the acceptance binary — and the Bazel cache
keyed on it — is stable across commits. The Bazel graph runs no build script
and reads the same file unless `--define=ocx_mirror_provenance=release`
(`task bazel:build:release`, `build-matrix.yml`) swaps in the real
provenance from `release/`; `ocx-mirror --json version` saying
`"channel": "test"` is a test build.

Single acceptance test (the task rebuilds and points the harness at the fresh
binary; a bare `uv run pytest` runs whatever stale `test/bin/ocx-mirror` holds):

```sh
cd test && task -- tests/test_mirror.py::<name> -v
```

**Bazel loop (Linux).** `task rust:test:unit` and `task rust:verify` run
`bazel:test:unit` on Linux (nextest elsewhere; CI runs `bazel:test:unit` and `bazel:test:accept`, and no cargo at all). Bazel runs
via `ocx exec bazel -- bazel`. `task bazel:bootstrap` first in a fresh
worktree (fails on a dirty `external/ocx`; nothing to repin);
`bazel:test:unit`, `bazel:test:accept` (acceptance, remote-cacheable: the
submodule's Sigstore stack as its own compose project, no knobs from the
shell), `bazel:tag:guard`, `bazel:test:scoped`
(rdeps of what changed vs `origin/main`), `bazel:cache:gc` (manual,
`MAX_GB=30`). Release builds are Linux-host cross-builds with the hermetic
BCR `llvm` toolchain: `task bazel:build:release TARGET=<triple>` for any of the
six triples; Windows ships as `x86_64`/`aarch64-pc-windows-gnullvm` (GNU ABI
via llvm-mingw, not msvc). RAM: `.bazelrc` caps the JVM at 2 GB and
actions at 30% of host RAM, tasks pass `--jobs=6` (`JOBS=` overrides); keep
one Bazel server per worktree and `bazel shutdown` when idle. Telemetry to
otel.ocx.sh is off unless `~/.config/ocx-telemetry/env` names an endpoint
(`taskfiles/telemetry.taskfile.yml` header).

## Registries

| Channel | Target | Trigger |
|---------|--------|---------|
| Canary | `ocx.sh/ocx/mirror:<ver>-canary_<TS>` + rolling `<ver>-canary` | `canary.yml` after a green `verify-basic` on main, or `release.yml` `mode=dev` dispatched on main |
| Pull request | `ghcr.io/ocx-sh/dev/mirror:<ver>-pr<N>_<TS>` + rolling `<ver>-pr<N>` | `release.yml` `mode=dev` dispatched from a branch with an open pull request |
| Dev | `ghcr.io/ocx-sh/dev/mirror:<ver>-dev_<TS>` + rolling `<ver>-dev` | `release.yml` `mode=dev` dispatched from any other branch |
| Candidate | `ocx.sh/ocx/mirror:<ver>-rcN_<TS>` + cascade | `release.yml` dispatched with `mode=candidate` |
| Release | `ocx.sh/ocx/mirror:<ver>_<TS>` + cascade | `release.yml` dispatched with `mode=release` |

## Workflow

Commits: [Conventional Commits](https://www.conventionalcommits.org/)
(`feat:`, `fix:`, `refactor:`, `ci:`, `chore:`). No `Co-Authored-By` trailers.
Work on branches, never `main`. **Never push** — human decides.
`task checkpoint` amends a rolling "Checkpoint" commit during work.

Releases: `task release:prepare` (needs no readiness run; prints the next
steps) → human reviews → commit + push → Release Readiness on that commit →
dispatch `release.yml`, which tags (see README.md).

Rules in `.claude/rules/` auto-load by path (`quality-core`, `quality-rust`,
`quality-rust-errors`, `quality-rust-exit_codes`, `quality-python`,
`python-packaging`, `subsystem-mirror`, `crate-placement`,
`security-threat-model`, `workflow-*` (incl. `workflow-release`), `meta-plan-status`, `meta-ai-config`,
and the `rust-quality`, `rust-cargo`, `python-quality`, `docs-quality`,
`bazel-quality` bundles). Design records live in
`.claude/artifacts/` (ADRs and design specs moved from the ocx mono-repo).

**Every security review reads
[security-threat-model.md](./.claude/rules/security-threat-model.md) first** — it
defines who this project defends against (outside attackers; the execution
environment is trusted, by owner ruling). A finding outside that boundary is not
a finding. This applies to human review, `/security-review`, any reviewer agent
in `security` focus, and any cross-model adversary pass.

## Skills & Workflow

Every task starts with
[workflow-intent.md](./.claude/rules/workflow-intent.md) — classify
(feature/bugfix/refactor), check GitHub for related issues/PRs, route to
`workflow-feature.md` / `workflow-bugfix.md` / `workflow-refactor.md`.

Skills in `.claude/skills/` (ported from ocx): `/architect`,
`/swarm-plan`, `/swarm-execute`, `/swarm-review`, `/commit`, `/finalize`.
Mirror-native: `/e2e-test` (tiered e2e: acceptance harness → local contrib
integration → dev channel), `/update-ocx` (bump the `external/ocx`
submodule and adopt what changed: drift gates, semantic review of the ten
linked crates, consolidation onto new shared API, upstream-issue cross-check),
`/ocx-upstream-pr` (author an ocx-sh/ocx PR from the `external/ocx` submodule;
landing is an owner action). Worker agents the swarm skills spawn live in
`.claude/agents/`.

`.claude/hooks/pre_tool_use_guard.py` is a `PreToolUse` guard (rules G1–G5)
blocking git/edits inside `external/ocx` on `main`/detached HEAD or without an
absolute `-C`, a root-level recursive `submodule update`, and writes to the
sibling `../ocx`; tested via `task claude:hooks:test`, part of `task verify`.

Planning flow: ADR → Design Spec → Plan → Implementation. Templates →
`.claude/templates/artifacts/`; durable artifacts → `.claude/artifacts/`;
executable plans + status tracking → `.claude/state/plans/`
([meta-plan-status.md](./.claude/rules/meta-plan-status.md)).

Dev cycle: `/commit` (working phase, rolling Checkpoints) →
`/finalize` (clean conventional commits, fast-forward onto main). Full
model → [workflow-git.md](./.claude/rules/workflow-git.md).

> The ported AI-config surface (skills, agents, most rules) is plain copies
> from ocx; mirror-native files (`subsystem-mirror.md`, `crate-placement.md`,
> `security-threat-model.md`, `meta-plan-status.md`, `meta-ai-config.md`,
> `skills/{e2e-test,update-ocx,ocx-upstream-pr}/`, `hooks/`,
> `.claude/artifacts/`) are owned here.
> [meta-ai-config.md](./.claude/rules/meta-ai-config.md) governs the port /
> re-sync protocol and the adaptation list — register any new port in this file
> the same commit it lands. Grimoire-package distribution of the ocx-ported
> surface is a planned follow-up; the lore bundles in `grimoire.toml` are
> already grimoire-managed.

## CI and baseline

This repo follows the [ocx-sh/conventions](https://github.com/ocx-sh/conventions) baseline (copier, `.copier-answers.yml`).
Template-owned files — `taskfiles/baseline.taskfile.yml`, `.pre-commit-config.yaml`, `cliff.toml`, `renovate.json`,
`CLAUDE.md`, `.gitleaks.toml`, `.github/zizmor.yml`, `.github/workflows/verify-{basic,deep}.yml`, `bazel/baseline.bazelrc` —
are never hand-edited: change ocx-sh/conventions, then `task copier:update`; `task baseline:check` fails on drift.
Repo-owned Renovate rules live in `.github/renovate-local.json` (renovate.json only extends the preset).

| Tier | Workflow | Runs |
|---|---|---|
| Basic (every PR, `basic-gate` is the one required check) | `verify-basic.yml` | `task ci:lint`, `ci:test`, `ci:build`, `ci:docs` (taskfile.yml), then `basic-repo.yml`: Conventional Commits, `Acceptance (Bazel)` (`//test:acceptance`, one cached sh_test), `Acceptance (sharded)` |
| Deep (nightly, `run-deep` label) | `verify-deep.yml` | `task ci:deep` on ubuntu (stub), then `deep-repo.yml`: the release build matrix with nothing published, then `acceptance-native` (the suite on macOS and Windows against those release binaries, no Docker) |
| Readiness (dispatch, or the `run-readiness` PR label) | `release-readiness.yml` | the six-triple build matrix, then the acceptance suite on linux musl (Docker), macOS arm64 and Windows gnullvm against `test/limits/<os>-release`; `verdict` is GO, NO-GO or GO by `bypass` + `reason`; nothing is published. An unrelated label starts a `readiness-ignored` run the gate refuses. Neither `task release:prepare` nor `task release:tag` asks for a run; `release.yml` does (`scripts/release_readiness_gate.py`) |
| Release (dispatch) | `release.yml` | `basic-repo.yml` as `verify` and `readiness-gate.yml` (the same gate script on the dispatched commit) for a release or candidate, then the build matrix and `publish`, the one job that signs; `publish` needs both. `mode=dev` skips both gates and picks its track from the ref (table above); `<ver>` is the `Cargo.toml` version |
| Canary (after `verify-basic` on main) | `canary.yml` | dispatches `release.yml --ref main -f mode=dev` while that commit is still the main tip |
| Prune (daily, or dispatch) | `prune.yml` | job `dev`: dev package builds by age and builds of closed pull requests (the only `--force`); job `canary`: keeps the newest 3 canary builds and refreshes the index. `release.yml` prunes only the candidates of a release; `backfill.yml` (dispatch, `limit`) is the second signing identity |

Sharded acceptance: `acceptance.yml` (reusable; `plan` → `binary` → `shard` matrix → `merge`). `shard-count` is the one knob
(set in `basic-repo.yml`, currently 1); modules are split by `scripts/accept_shard.py`, the merge job judges
`test/SUITE_FLOOR`, `SKIP_CEILING` and `XFAIL_CEILING` over all shards via `scripts/accept_floor.py`. Locally:
`task bazel:build:test-binary`, then `task test:accept:native SHARD_COUNT=2 SHARD_INDEX=0` and `task test:accept:floor JUNIT_DIR=…`.
