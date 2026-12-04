# System Design: build legs and `source.type: cargo` — per-platform crate builds in the mirror pipeline

**Companion to:** [`adr_cargo_source_kind.md`](./adr_cargo_source_kind.md) (the cargo build kind) and its
parent [`adr_build_legs.md`](./adr_build_legs.md) (the shared build-leg contract)
**Owner:** Architect → `/swarm-plan` → Builder
**Status:** Proposed
**Date:** 2026-09-17 (revised 2026-11-08, 2026-12-03)

> **Revision 2026-12-03, revised against ADR pass 6 (still Proposed, never implemented).** The
> spec now follows passes 3–6 of the cargo record and the parent record.
>
> - **Scope.** This spec designs the shared build-leg contract plus the cargo kind, which together
>   are the v1 increment. The `build.command` kind is v1.1. It appears here only where a shared
>   piece is designed, and in one pointer section (§ 7).
> - **Pass 3.** A fourth job, `sbom` (`pipeline sbom`), sits between prepare and push with
>   credential class `none`. The plan marker `versions[].sbom_command` carries rendering rule 8.
>   `sbom.assets` is refused for cargo. Build children run in their own process group through one
>   child runner shared with the SBOM command (S24). The scrub list adds `ocx_env::credential_keys()`
>   and the targets of `OCX_AUTH_*` `env://` references. Anchors are refreshed from the ADRs.
> - **Pass 4.** `MirrorTask.build` is `Option<BuildStep>`, with `BuildStep::{Cargo, Command}` and the
>   module `ocx_mirror_pipeline::build`. The shared `build:` block holds `timeout_seconds`, `toolchain`
>   and `runner`. `cargo.timeout_seconds` no longer exists. A build leg activates an ocx project group
>   (`legs.<p>.build.toolchain`, `versions[].build.requires: ["toolchain"]`). `build.json` gains
>   `kind`, the index gains `sh.ocx.mirror.build.kind`, and the request digest covers the toolchain.
> - **Pass 5.** A cargo spec with `sbom:` and no command generates a dependency SBOM with
>   `cargo cyclonedx` on the build leg (`bundle-{V}-{slug}.cdx.json`, `sbom_sha256`).
> - **Pass 6.** The build host resolves per platform (`platforms.<p>.build.runner` → `build.runner`
>   → `platforms.<p>.runner`) and is written as `legs.<p>.build.runner`. Tests stay on
>   `platforms.<p>.runner`. The Rust channel resolves `cargo.channel` → `cargo.toolchain_file` →
>   the crate's toolchain file → `stable`, recorded with `channel_origin`. OQ1–OQ3 are ruled: a read
>   credential on a build leg is allowed, `plan.json` stays declarative, and the channel honours the
>   toolchain file. The GitLab end-to-end run is dropped: § 5.1 is unexecuted documentation, and
>   § 5.2 is the only executed proof of renderer neutrality.
>
> **Revision 2026-11-08 (still Proposed, never implemented).** Rewritten together with the ADR's
> two 2026-11-08 passes.
>
> **Pass 1:**
> - Paths point at the post-split crates, and `plan.json` is v4 → v5.
> - The `.crate` is a planned asset that the mirror fetches and verifies, then builds with
>   `cargo install --path` (no `--index`).
> - `prepare` provisions `rustup` and writes the hand-off layout.
> - Non-GitHub renders are first-class.
>
> **Pass 2 (Round 1 review):**
> - Build work is marked by `versions[].build`; the `prepare[]` units are withdrawn.
> - The `MirrorTask` seam is `build: Option<CargoBuild>`.
> - The read credential reaches `cargo fetch` only, and the build runs `--offline`.
> - Package-root `.cargo/` is skipped, and an ancestor cargo project is refused.
> - Fetch and unpack are bounded and type-checked.
> - The installed bins are checked against the plan, and a `request_sha256` binds `build.json`.
> - Annotations use uniform-or-`mixed` semantics.
> - Build kinds never resume.
> - `containers[].toolchain` is added to the plan.
> - The single-host isolation requirement is stated, and the cron reference keeps going after a
>   failed unit.

This spec defines the v1 component contracts at C4 levels 1–3, plus the code level where an ADR
names a seam. Contract IDs are homed as follows. S2, S3, S4, S6, S7, S8, S9, S12, S15, S17, S20–S24,
C3, C4, C6, C9, Decision 2 and the shared parts of C5 (scrub list, log relay, `build.json` record)
are in the parent record's § Shared build-leg contract. S1, S5, S10, S11, S13, S14, S16, S18, S19,
C1, C2, C5 (the cargo build step), C7, C8, C10 and Decisions 1, 3 and 4 are the cargo record's.
B1–B5, L1–L13 and BC1–BC6 are the parent record's, and its § Ownership table says which record owns
a rule. This spec says where
each rule lives, how the jobs connect, and how each rule is tested (§ 6). It does not assign work
packages; that is `/swarm-plan`'s job.

**Anchors.** A file:line anchor that the ADRs also carry is copied from them, so it is against
`origin/main` `e8657d2` and ocx `fdeaac62`. Every other anchor is still against ocx-mirror @
`7524f91` and is marked "anchor not re-checked in this revision". The worktree this revision was
written in holds no `pipeline sbom` source (`src/command/**` has no `sbom` match), so every SBOM flag
and file name below is taken from the ADRs and is unverified against code.

---

## L1 — Context

```
                 sparse index (source.index)            dl host (config.json "dl" template)
                 config.json, <prefix>/<crate>           <crate>-<vers>.crate
                     ▲ plan: versions, cksum,               ▲ plan + prepare: cargo::fetch_crate
                     │       features (no redirects)        │ (≤ 50 MiB, host-gated creds, re-validated redirects)
 operator ─edits─► mirror.yml ─► ocx-mirror ───────────────┴──────────────────► target OCI registry
 (trusted)         type: cargo   plan → prepare × (V×P) → sbom × V → test → push  <repo>:<V>_<TS>
                   cargo: {…}      any CI (GitHub, GitLab, Jenkins) or cron     + cascade
                   build: {…}           │                                       + sh.ocx.mirror.* (value | mixed)
                                        │ build legs, on legs.<p>.build.runner:  + SBOM attestation
                                        │   [ocx project group activated] → rustup
                                        │   → cargo fetch (read cred) → [cargo cyclonedx]
                                        │   → cargo install --offline --target <triple> (no cred)
                                        ▼ deps via the operator's $CARGO_HOME (replace-with, proxy, CA)
                       dependency registry: crates.io or a corporate remote (Artifactory, Nexus)

 ocx package registry ── build group tools (zig, cargo-cyclonedx, …) ──► build legs (ocx.lock-pinned)
 ocx clients ◄── ocx package install ── target registry   ("built by ocx-mirror", never "mirrored")
```

| Actor / system | Trust (per `security-threat-model.md`) | What reaches us |
|---|---|---|
| Operator, `mirror.yml`, CI runner or cron host, `$CARGO_HOME`, rustup install | trusted execution environment | config and environment, never modelled |
| Sparse index + `dl` host, and any redirect target | **in-scope attacker** (compromised or MITM'd index) | `config.json`, index lines, `.crate` bytes, `Location` headers |
| Crate author and transitive dependencies | **in-scope attacker** | `build.rs`, proc-macros, and the built binary, which execute on build and test legs; package-local `.cargo/` and `rust-toolchain*`. Since pass 6 a packaged toolchain file may choose the channel when the spec names none, through the `RustChannel` grammar only (C2) |
| Dependency registry / corporate remote | trusted config; foreign bytes | dependency `.crate`s, which `cargo fetch` checks against the packaged `Cargo.lock` |
| Rust dist server (`RUSTUP_DIST_SERVER`) | operator-chosen trust root | toolchain components, sha256-checked against the channel manifest over TLS |
| Registry serving the build group's ocx packages | **in-scope attacker** | tool packages (a cross toolchain, `cargo-cyclonedx`); ocx pins their digests in `ocx.lock`, and a stale or absent lock stops the leg (parent § Security) |
| Target registry | trusted output | read at plan (tags) and at push (existing annotations for backfill); written at push |

---

## L2 — Containers (jobs)

Each container is one `ocx-mirror` invocation. A renderer (GitHub, GitLab, Jenkins, a script) only
schedules them; the edges below are the whole ordering contract.

```
┌ discover ──────────────────┐  plan.json ─────────────────────────────┐ (artifact store)
│ pipeline plan               │  plan_sha256 ───────────────┐           │ (forge-trusted channel:
│ class: source-read          │                              │           │  a job output, a literal in
│ no upstream code runs        │                              │           │  the generated child config,
└──────────────┬──────────────┘                              │           │  or the push user's shell)
               │ versions[]: without build → fetch leg       │           ▼
               │             with build    → build leg × p   │  ┌ prepare: build leg (V, p) ─────────┐
     ┌─────────┴────────────────────────┐                     │  │ runs on legs[p].build.runner       │
     ▼                                  ▼                     │  │ + legs[p].build.toolchain (rule 9) │
┌ prepare: fetch leg (V) ───┐                                 │  │ rustup → rustc -V                  │
│ any host                   │                                 │  │ → cargo fetch   [source-read here] │
│ class: ≤ source-read       │                                 │  │ → cargo cyclonedx (sbom:, no cmd)  │
└────────────┬──────────────┘                                 │  │ → cargo install --offline [none]   │
             │                                                │  │ UPSTREAM CODE RUNS (build.rs)      │
             │                                                │  └───────────────┬──────────────────┘
             └─────────────── bundles/ ◄──────────────────────│─────────────────────┘
       bundle-{V}-{slug}.tar.xz · -metadata.json · -build.json · .cdx.json (build kinds)
                │                         │                   │ plan_sha256
                ▼                         ▼                   │ (outside the store)
 ┌ sbom (V), rule 8 ───────────┐  ┌ test (P, C) ─────────────┐ │
 │ only with sbom_command      │  │ legs[P].runner (never    │ │
 │ any host, class: none       │  │ the build host)          │ │
 │ after every prepare of V,   │  │ containers[]             │ │
 │ failed ones included        │  │ (+ their toolchain)      │ │
 │ operator command over the   │  │ every version's JUnit,   │ │
 │ bundles that exist          │  │ then fail if any failed  │ │
 │                             │  │ UPSTREAM CODE RUNS       │ │
 └──────────────┬──────────────┘  └────────────┬─────────────┘ │
                ▼ sbom/                        ▼ junit/        ▼
                ┌ push ───────────────────────────────────────────────┐
                │ pipeline push --plan plan.json --plan-sha256 HEX      │
                │   [--sbom-dir sbom]                                   │
                │ class: registry-write (the ONLY holder, S21)          │
                │ planned-only · completeness · build records · mixed   │
                │ SBOM attestation before any tag                       │
                └──────────────┬──────────────────────────────────────┘
                               ▼ run-summary.json
                ┌ notify (webhook secret) ┐
```

| Job | One command (C3 rules) | Runs on | Upstream code? | Class (S20) | Reads | Writes |
|---|---|---|---|---|---|---|
| discover | `pipeline plan --format json > plan.json` | any host | no (the scan parses in-process) | `source-read` | spec, index, `.crate`, target tags | `plan.json` (+ `locks/` for pypi) |
| prepare, fetch leg | `pipeline prepare --plan plan.json --version V --bundles-dir bundles` | any host (rule 1) | no | ≤ `source-read` | `plan.json`, assets | `bundles/` |
| prepare, build leg | the same, plus `--platform p`, with `legs.<p>.build.toolchain` activated when present (rule 9) | `legs.<p>.build.runner` (rule 1, L13) | **yes** | `source-read`, allowed on the leg (owner, 2026-12-03); it reaches `cargo fetch` only | `plan.json`, `.crate`, deps | `bundles/` incl. `-build.json` and, for `sbom:` without a command, `.cdx.json` |
| sbom (V) | `pipeline sbom --plan plan.json --version V --bundles-dir bundles --out-dir sbom`, only for an entry with `sbom_command` (rule 8) | any host | no (an operator command over the built tree) | `none` | `plan.json`, `bundles/` | `sbom/` |
| test (P, C) | rendered, per `plan-json.md` § Rendering (`pipeline test` is § Deferred to owner) | `legs.<p>.runner` (rule 2) | **yes** | ≤ `source-read` | `bundles/` | `junit/` |
| push | `pipeline push --plan plan.json [--plan-sha256 HEX] [--sbom-dir sbom] --bundles-dir … --junit-dir … --write-summary …` | any host | no | `registry-write` | everything above, plus existing index annotations | registry, `run-summary.json` |
| notify | `pipeline notify` (unchanged) | any host | no | webhook secret | `run-summary.json` | Discord |

The job graph above is the renderer's mapping, not part of `plan.json`. The plan declares facts
(`versions[].build`, `versions[].sbom_command`, `legs.<p>.build`), and each renderer maps them to
jobs (owner ruling of 2026-12-03, Decision 2 in the parent record's § Shared build-leg contract).

**Trust boundaries.** Upstream code runs in exactly two job types, build-leg prepare and test, and
both hold at most `source-read`. The SBOM job runs an operator command with class `none`. Push
consumes their outputs through a store any of them can write. Three controls cover that:
- **The build record.** It binds bundle, `build.json` and plan, which catches corruption, staleness
  and omission.
- **The planned-only publish rule.** An unplanned bundle is never pushed.
- **`--plan-sha256`.** It travels outside the store, so a rewritten plan cannot change what push
  publishes.

A sibling overwriting a planned bundle is the accepted residual (cargo record § Security). So is
upstream code on a build leg reading the leg's own `source-read` credential from same-user state
(owner ruling of 2026-12-03, the former OQ1). On one machine, every boundary in this diagram exists
only if the operator builds it (S21, § 5.2).

---

## L3 — Components

| Component | Path | Status | Responsibility | Contract |
|---|---|---|---|---|
| `Source::Cargo` | `crates/ocx_mirror_spec/src/source.rs` | changed | new `cargo` arm `CargoSource {crate, index, url_rewrite}`, `deny_unknown_fields` | C1 |
| `CargoConfig` | `crates/ocx_mirror_spec/src/cargo_config.rs` | **new** | the `cargo:` block (`channel` or `toolchain_file`, `features`, `no_default_features`, `bins`), `deny_unknown_fields` | C1 |
| `BuildConfig` | `crates/ocx_mirror_spec/src/build_config.rs` (file name proposed) | **new** | the shared `build:` block (`runner`, `toolchain`, `timeout_seconds`; `command` joins in v1.1) and `platforms.<p>.build` (`runner`, `toolchain`); `effective_build_runner(p)` implements L13, `effective_build_toolchain(p)` implements L4 | parent BC1, L2, L4, L13 |
| `PlatformConfig.build` | `crates/ocx_mirror_spec/src/platforms_config.rs` | changed | the per-platform override field; `runner` keeps its one-label-or-list visitor (`platforms_config.rs:119-129`) | parent L4 |
| validation | `crates/ocx_mirror_spec/src/validate.rs` | changed | C1 rules; parent BC1 rules (`build` refused for `pypi`/`pylock`, `sbom.assets` refused with a build, `platforms` required, non-empty effective tests at load); the `cargo.toolchain_file` checks; the `sh.ocx.mirror.` reservation (every kind) | C1, parent BC1 |
| `sign:` env-name walk | moves from `src/command/package/pipeline/generate/ci/permissions.rs` (`render_sign_env`) into `ocx_mirror_spec` | moved | one walk over the `sign:` `Ref::Env` names, shared by the renderer and the scrub (a Two-Hats move) | C5 scrub |
| `rust_target_triple` | `crates/ocx_mirror_spec/src/platform_keys.rs` (beside `platform_key_slug`, `:118`) | **new fn** | total over the C8 keys, `None` otherwise | C8 |
| `ocx_mirror_source::cargo` | `crates/ocx_mirror_source/src/cargo.rs` | **new** | discovery (fail-closed lines); `fetch_crate` (one function for plan and prepare); `scan_crate`/`unpack_crate` (one bounded reader; `scan_crate` also reads a package-root toolchain file for the channel); `cargo_toml` manifest completion; feature closure; grammar newtypes; local `CargoSourceError` (E1) | C2 |
| SSRF-floored client | `crates/ocx_mirror_http/src/lib.rs` | moved | the guarded builder from `crates/ocx_mirror_pipeline/src/registry_sync/catalog.rs:166-198`, plus a per-hop re-validating redirect policy for the `.crate`; `read_capped` is already there (`lib.rs:178`) | C2 |
| `CargoError`, `BuildEnvironment` | `crates/ocx_mirror_error/src/{lib.rs,cargo.rs}` | **new** | 65 / 78 (`rustup` or, under S23, `cargo-cyclonedx` missing; the work-dir check); `classify_error` maps `CargoSourceError` → 65/69 | C7 |
| `MirrorTask.build` | `crates/ocx_mirror_pipeline/src/mirror_task.rs:47-79` | changed | `build: Option<BuildStep>`, `None` at every existing construction site (a Two-Hats refactor) | S2, parent L1 |
| `build` (shared) | `crates/ocx_mirror_pipeline/src/build.rs` + children (layout two-way) | **new** | `BuildStep`; the child runner (S24); the scrub list; the log relay with its control-character filter; `request_digest`; the `build.json` writer and reader type | parent L1, S24, C5 |
| child runner | `ocx_mirror_pipeline::build`'s child-runner module, extracted from `crates/ocx_mirror_pipeline/src/sbom/command.rs` (`process_group(0)`, `kill_group`) | **extracted** | own process group, group kill on timeout, after exit and on SIGINT/SIGTERM; timeout; line sink; 40-line tail. Off Unix: `kill_on_drop` on the direct child. `sbom/command.rs` keeps its unfiltered forward through the same helper | S24 |
| `build::cargo` | `crates/ocx_mirror_pipeline/src/build/cargo.rs` | **new** | rustup, rustc -V, fetch, `cargo cyclonedx` (S23), offline install, child envs, static CRT, deployment target, bins check, receipts | C5 |
| `build::command` | `crates/ocx_mirror_pipeline/src/build/command.rs` | **v1.1** | the `Command` arm (§ 7) | parent BC2 |
| window | `crates/ocx_mirror_pipeline/src/orchestrator.rs` (`prepare_version`, `:340`, anchor not re-checked in this revision; `prepare_task` window `:784`) | changed | build kinds: clean previous outputs, no resume, fetch/verify/unpack, build, metadata synthesis instead of the `:803-805` bail, `build.json` | C4, C5 |
| authoring metadata | `crates/ocx_mirror_pipeline/src/package.rs` | changed | synthesized sidecar for cargo without `metadata:` | C5 step 7 |
| plan document | `src/command/package/pipeline/plan.rs` | changed | `PLAN_SCHEMA_VERSION = 5` (`:67`); `versions[].build`, `versions[].cargo` (with `channel_origin`), `versions[].sbom_command` (a v4-additive prerequisite); schema `$id` v5 | C3 |
| cargo entry | `src/command/package/pipeline/plan/cargo.rs` | **new** | `cargo_entry()`: discovery + fetch + scan + channel resolution + refusals → `PlanCargoEntry` + assets + `build`. One function, three callers: `plan`, plan-less `prepare`, `check` | C2, C3 |
| legs | `src/command/package/pipeline/plan/legs.rs` (`PlanLeg`/`PlanContainer`, `:18-54`) | changed | `legs.<p>.build {runner, toolchain?}` on every platform of a spec with a build, from `BuildConfig`'s L13/L4 helpers; `toolchain` on the `_native_` container, derived through the same helper `matrix.rs:187` uses; parity test extended | C3, parent BC3 |
| drift | `src/command/package/pipeline/plan/drift.rs` | changed | skips cargo (the env precedent, `plan.rs:354-365`) | S9 |
| `prepare` | `src/command/package/pipeline/prepare.rs` | changed | `--platform` (archive + build; env → 64), `--bundles-dir` (all kinds), `requires` (accepts `toolchain`) and path checks, the work-dir check, cargo task construction, the plan-less cargo path | C4 |
| `push` | `src/command/package/pipeline/push.rs`, `push/bundles.rs` | changed | `--plan` mandatory for build kinds, a missing dir = zero bundles, the planned-only rule, `--plan-sha256`, build records (`kind` included), the leg SBOM and its `sbom_sha256` check, the `mixed` overlay, reasons | C6 |
| `pipeline sbom` | the shipped `pipeline sbom` command (source absent from this revision's worktree, unverified) | unchanged in v1 | runs over the bundles that exist; no new flag is named by the ADRs | S23, C3 rule 8 |
| `check` / `sync` / `patch` | `src/command/package/check.rs`, `sync.rs`, `pipeline/patch.rs` | changed | `check` calls `cargo_entry`; `sync` and `patch` refuse cargo (64) | S9 |
| renderer | `src/command/package/pipeline/generate/ci.rs`, `ci/matrix.rs`, `ci/sbom.rs` (`SbomHardening`), `templates/workflow.yml` (+ `templates/prepare_cargo.yml`) | changed | prerequisite fixes for every kind (`!cancelled()`, test loop), then the branch "the spec has a build": `units` on `legs.<p>.build.runner`, build-toolchain activation, `SbomHardening`, exact-name artifact downloads in `sbom` and `push` | C9, parent BC4 |
| docs | `docs/reference/{mirror-yml,plan-json,cli}.md`, `docs/corporate-cargo.md` (**new**), `docs/getting-started.md` | changed | C10, plus the v1 part of parent BC6 (`## build` with `runner`, `toolchain`, `timeout_seconds`; `legs.<p>.build`; rules 1 and 9) | C10, BC6 |

Every edge above is allowed by `crates/crate_map.toml`: spec→source, source→http, pipeline→source/spec/http,
root→all. No `ocx_*` row is added. New direct dependencies:
- `tar` and `flate2`, copied exactly from `external/ocx/Cargo.toml:215-216`;
- `semver` and `cargo_toml`, mirror-owned (cargo record violation 10, § Existing crates considered).

They go into root `[workspace.dependencies]` and need no `BUILD.bazel` edit: rules_rs reads
`Cargo.lock`, and there is no Bazel-side lock (cargo record § Migration).

### Data flow (one cargo version V, platforms P1…Pn)

1. **`plan`.** `cargo_entry()` reads `config.json` and the index file (no redirects), renders `dl`,
   fetches and scans the `.crate`, resolves the channel (C2 § Channel resolution), closes features,
   and computes the expected bins. It emits `versions[V]` with n `assets` (each the same `.crate`
   URL and `digest`), `build: {timeout_seconds, requires?}` (`requires: ["toolchain"]` when any
   platform of V has an effective build toolchain), `cargo` (with `channel` and `channel_origin`),
   and `sbom_command` when the spec sets `sbom.command`. Every platform's leg carries
   `build: {runner, toolchain?}`, with the runner resolved by L13.
2. **The renderer** projects `(V, p)` for `p ∈ versions[V].platforms`, and schedules each pair on a
   runner carrying every label of `legs[p].build.runner`, with `legs[p].build.toolchain` activated
   when present (rules 1 and 9).
3. **`prepare --plan plan.json --version V --platform Pi --bundles-dir bundles`.** The checks
   (`requires`, path safety, `--platform`) run first. The filter leaves one `MirrorTask` with
   `build: Some(BuildStep::Cargo(..))`. The task then:
   1. cleans the previous outputs;
   2. runs `cargo::fetch_crate`, then `verify` (digest required), then `cargo::unpack_crate` into
      `source/`;
   3. runs the work-dir check;
   4. builds via `build::cargo` (rustup, rustc, fetch, `cargo cyclonedx` when S23 needs it,
      offline install with `--target <triple>`, bins check, receipts), every child through the
      shared child runner;
   5. runs the unchanged window.

   It writes `bundle-{V}-{slug_i}.{tar.xz,-metadata.json,-build.json}` into `bundles/`, plus
   `bundle-{V}-{slug_i}.cdx.json` for `sbom:` without a command.
4. **`sbom (V)`**, only for an entry with `sbom_command`. It runs after every prepare of V, failed
   ones included, over the bundles that exist, and writes into `sbom/` (rule 8).
5. **`test (Pi, C)`.** On `legs[Pi].runner`, never the build host. Unchanged otherwise, apart from
   the prerequisite loop fix.
6. **`push --plan`.** Checks run first: sha, `requires`, path safety, and cargo re-validation. Then
   push:
   1. treats a missing bundles dir as empty, and ignores unplanned bundles;
   2. records `missing_bundle` for every planned `(V, Pi)` with no bundle;
   3. checks every build record, and the leg SBOM against `sbom_sha256`;
   4. computes V's overlay over the resulting index (value or `mixed`);
   5. pushes greens oldest-first, each with its SBOM (the `--sbom-dir` file when the spec has a
      command, else the leg's `.cdx.json`), attested before any tag;
   6. cascades V only when no `(V, Pi)` is red or missing.

### Prepare-window mapping (fetch kinds vs build kinds)

| Window step | Archive kinds (today) | Build kinds (cargo v1) |
|---|---|---|
| Task source | `versions[].assets[]` per platform | the same: the `.crate` is that platform's asset |
| Metadata config | `metadata:` required (`orchestrator.rs:803-805` bails) | optional: synthesized when absent (C5 step 7) |
| Resume | bundle + sidecar + byte-equal `authoring-metadata.json` + archive digest (`:777-812`, anchor not re-checked in this revision) | **none** (S22): previous outputs are deleted, and every invocation rebuilds |
| Fetch | `download` (`download.rs`, uncapped, `download.rs:25-26`, per-URL auth) | `cargo::fetch_crate`: floored client, 50 MiB cap, host-gated auth, re-validated redirects |
| Verify | `verify` per `DigestPolicy` | the same `verify`, with the digest **always required** |
| Extract | generic archive extractor → `content/`, then `include:`/`exclude:` (`package::filter_members`, `package.rs:62`) | `cargo::unpack_crate` → `source/`: 1 GiB / 100 000 entries, prefix, regular files and dirs only, package-root `.cargo/` and `rust-toolchain*` skipped |
| Work-dir check | — | ancestor `Cargo.toml` / `.cargo/config{,.toml}` → 78 |
| Build | — | `build::cargo` under the CPU permit (`orchestrator.rs:925-1013`), every child through the S24 child runner |
| Dependency SBOM | — | `cargo cyclonedx` after `cargo fetch`, when the spec has `sbom:` and no `sbom.command` → `<task>/bundle.cdx.json` (S23) |
| Bins check | — | `content/bin/` == plan `bins` |
| Receipts | — | delete `content/.crates.toml` and `content/.crates2.json` |
| chmod declared | before create, keyed on `binaries` (`:945-963`) | skipped: `bin_scan` is forced to `verify`, and cargo sets the mode bits |
| Authoring sidecar → `ocx package create` | `:965-967`, `:968-986` | the same; `--bin-scan` (ocx's verify mode) |
| `reject_empty_scan` → sidecar rename | `:988-992`, `:993-1001` | the same |
| Drop trees | `content/` (`:1010`) | `content/`, `source/`, `target/` |
| Tier 2 post-process seam | between extract and chmod; archive `include:`/`exclude:` is the one op today (tier-2 ADR generalises it) | between receipts and chmod (tier-2 ADR) |

---

## Code level (seams only)

Types and signatures are the contract. Bodies are `/hex-plan`'s.

```rust
// crates/ocx_mirror_pipeline/src/mirror_task.rs
pub struct MirrorTask { /* existing fields unchanged */ pub build: Option<BuildStep> }

// crates/ocx_mirror_pipeline/src/build.rs — a closed set of two is an enum (parent L1)
pub enum BuildStep {
    Cargo(CargoBuild),
    Command(CommandBuild),                // v1.1; parent BC2. Not constructed in v1
}

pub struct CargoBuild {
    pub krate: CrateName,                 // ocx_mirror_source::cargo newtypes: constructed only
    pub version: semver::Version,         // through the C1/C2 grammars, so no argv token is
    pub channel: RustChannel,             // ever an unvalidated string. channel = the resolved one
    pub features: Vec<CargoFeature>,      // sorted, deduped
    pub no_default_features: bool,
    pub bins: Vec<BinName>,               // the expected set from the plan, sorted
    pub triple: &'static str,             // rust_target_triple(platform key); passed on every host
    pub dependency_sbom: DependencySbom,  // Skip | CycloneDx: CycloneDx iff `sbom:` and no command (S23)
    pub toolchain: Option<ToolchainConfig>, // effective build toolchain of p; request digest input only
    pub timeout: std::time::Duration,     // versions[].build.timeout_seconds (the shared `build:` block)
    pub scrub_extra: Vec<String>,         // the spec's sign: env://NAME names (lifted walk, C5)
}

/// The shared scrub (C5, parent B4): exact names, `OCX_AUTH_*`/`COSIGN_*`, the
/// `_TOKEN`/`_PASSWORD`/`_SECRET` suffixes, `ocx_env::credential_keys()`, the targets of
/// `OCX_AUTH_*` `env://` references, and `scrub_extra`. Built once per prepare process.
pub struct ScrubList { /* body is /swarm-plan's */ }

/// Written by prepare_version, parsed by push with deny_unknown_fields (C5 step 8, parent L8).
pub struct BuildRecord {
    pub version: String, pub platform: String,
    pub kind: BuildKind,                  // "cargo" | "command"
    pub sha256: String, pub request_sha256: String,
    pub rustc: Option<String>,            // cargo only; omitted for command
    pub sbom_sha256: Option<String>,      // present iff the leg generated an SBOM (S23)
}

/// sha256 over the canonical request, compact JSON, sorted arrays, no trailing newline.
/// Cargo field order: kind, crate, version, digest, channel, features, no_default_features,
/// bins, target, toolchain (null when unset). Command: kind, version, asset digest, argv,
/// toolchain, platform key (parent L8; order fixed by the v1.1 change). The build host and
/// `channel_origin` are never inputs. Called by prepare_version and by push.
pub fn request_digest(step: &BuildStep, asset_digest: &str) -> String;
```

The child runner (S24) is extracted from `sbom/command.rs` first, output-identical. Its contract,
not its signature, is fixed here: it spawns the child in its own process group; it kills the whole
group on timeout, after the child exits, and on SIGINT or SIGTERM; it hands every stdout and stderr
line to a caller sink; and it keeps the last 40 lines for the error. Off Unix it falls back to
`kill_on_drop` on the direct child, and orphaned grandchildren there are a named gap. The
control-character filter and the `<tool>| ` prefix live in the `build` module's sink, not in the
helper, so the extraction stays behaviour-preserving for `sbom/command.rs`.

```rust
// src/command/package/pipeline/plan.rs
pub const PLAN_SCHEMA_VERSION: u32 = 5;

pub struct PlanVersionEntry {
    /* existing fields unchanged */
    #[serde(default, skip_serializing_if = "Option::is_none")] pub build: Option<PlanBuild>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub cargo: Option<PlanCargoEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub sbom_command: Option<PlanSbomCommand>,
}
pub struct PlanBuild {
    pub timeout_seconds: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub requires: Vec<String>,
}
pub struct PlanCargoEntry {
    #[serde(rename = "crate")] pub krate: String,
    pub version: String, pub index: url::Url,
    pub channel: String,                  // resolved (C2); re-validated as RustChannel on read
    pub channel_origin: ChannelOrigin,    // spec | toolchain_file | source | default
    pub features: Vec<String>, pub no_default_features: bool, pub bins: Vec<String>,
}
pub struct PlanSbomCommand { pub timeout_seconds: u64 }   // C3 names no other field

// src/command/package/pipeline/plan/legs.rs
//   PlanLeg gains:       #[serde(default, skip_serializing_if = "Option::is_none")] pub build: Option<PlanLegBuild>,
//   PlanContainer gains: #[serde(default, skip_serializing_if = "Option::is_none")] pub toolchain: Option<PlanToolchain>,
pub struct PlanLegBuild {
    pub runner: Vec<String>,              // resolved build host (L13); always written, also when equal to PlanLeg.runner
    #[serde(default, skip_serializing_if = "Option::is_none")] pub toolchain: Option<PlanToolchain>,
}
pub struct PlanToolchain { pub project: String, pub groups: Vec<String> }   // groups effective: ["default"] when none
```

- `requires` is `Vec<String>`, not an enum, so a *future* value reaches an *old* reader as an
  unknown it must refuse. v5 emits one value, `toolchain`, on an entry when any of its platforms has
  an effective build toolchain (parent BC3, rule 9). The mirror's own readers (`prepare`, `push`)
  accept `toolchain`, because they cannot observe activation, and refuse every other value (65).
- `build` is set on every non-drift entry of a spec with a build (cargo in v1; `build.command` in
  v1.1) and on nothing else. `legs.<p>.build` is set on every platform of such a spec and on
  nothing else. `sbom_command` is set on every non-drift entry of a spec with `sbom.command`, for
  every kind. Each is a pure function of spec and entry kind, tested as a table.
- `plan.json` carries no job list and no build-host `requires` value. The build host is plain data
  that rule 1 names (parent BC3).

```rust
// crates/ocx_mirror_spec/src/platform_keys.rs
pub fn rust_target_triple(key: &str) -> Option<&'static str>;   // C8 table; None → SpecInvalid at validate
```

**`build.json`** follows the C5 shape exactly: `{version, platform, kind, sha256, request_sha256,
rustc}`, plus `sbom_sha256` when the leg generated an SBOM. `rustc` is cargo-only (parent L8).
`prepare_version` writes it last, once the bundle digest is known (`orchestrator.rs:416`), beside
the `manifest.json` write (`orchestrator.rs:427-444`). `--bundles-dir` copies it as
`bundle-{V}-{slug}-build.json`. Push parses it with `deny_unknown_fields`, so a field added later
needs prepare and push from the same release. The renderers ship them together, and a skewed pair
reads as `build_record_missing`, which is loud.

**Order inside one cargo build task.**
1. Delete the previous outputs (C4 list, `bundle.cdx.json` included).
2. Fetch, verify and unpack.
3. Run the work-dir check.
4. Run rustup and rustc, then `cargo fetch`.
5. Run `cargo cyclonedx` when the task's `dependency_sbom` is `CycloneDx`, then move its file to
   `<task>/bundle.cdx.json`.
6. Run `cargo install --offline`.
7. Run the bins check, then delete the receipts.
8. Run the window: sidecar, create, scan, rename.
9. Write `build.json`.

Every child of steps 4–6 runs through the S24 child runner. A failure at any step leaves no
`build.json` for this run, so push reads `build_record_missing` or `missing_bundle`, never a stale
record.

---

## § 1 Spec additions

C1 (cargo) and the parent's BC1 (`build:`) are the authority for every field rule. This section
gives only the shape:

```rust
// ocx_mirror_spec::source — #[serde(tag = "type")] arm "cargo", deny_unknown_fields
pub struct CargoSource {
    #[serde(rename = "crate", default)] pub krate: Option<String>,  // default: spec.name
    #[serde(default)] pub index: Option<url::Url>,                   // default: https://index.crates.io
    #[serde(default)] pub url_rewrite: Option<UrlRewrite>,           // existing shape; .crate host only
}
// ocx_mirror_spec::cargo_config — deny_unknown_fields; MirrorSpec gains `cargo: Option<CargoConfig>`
pub struct CargoConfig {
    #[serde(default)] pub channel: Option<String>,          // RustChannel; exclusive with toolchain_file
    #[serde(default)] pub toolchain_file: Option<PathBuf>,  // spec-dir relative rust-toolchain.toml; only `channel` read
    #[serde(default)] pub features: Vec<String>,            // CargoFeature
    #[serde(default)] pub no_default_features: bool,
    #[serde(default)] pub bins: Option<Vec<String>>,        // BinName
}
// ocx_mirror_spec::build_config — deny_unknown_fields; MirrorSpec gains `build: Option<BuildConfig>`
pub struct BuildConfig {
    #[serde(default)] pub runner: Option<Vec<String>>,          // build host; the platforms.<p>.runner visitor
    #[serde(default)] pub toolchain: Option<ToolchainConfig>,   // existing type ({project, groups})
    #[serde(default)] pub timeout_seconds: Option<u64>,         // default 3600, 60..=21600
    // `command` joins in v1.1 (parent BC1); until then deny_unknown_fields refuses it (65)
}
// PlatformConfig gains `build: Option<PlatformBuildConfig>`, deny_unknown_fields
pub struct PlatformBuildConfig {
    #[serde(default)] pub runner: Option<Vec<String>>,
    #[serde(default)] pub toolchain: Option<ToolchainConfig>,
    // `command` joins in v1.1
}
```

- **Effective values.** Build host of `p`: `platforms.<p>.build.runner`, else `build.runner`, else
  `platforms.<p>.runner` (L13). A level replaces the level below it whole; label sets are never
  combined. Build toolchain of `p`: `platforms.<p>.build.toolchain`, else `build.toolchain` (L4).
  The test leg keeps `platforms.<p>.runner` and `platforms.<p>.toolchain`; build and test
  toolchains are two declarations of one type (L5).
- **Rust channel of a version.** `cargo.channel` (origin `spec`), else `cargo.toolchain_file`
  (`toolchain_file`), else a toolchain file in the fetched `.crate` (`source`), else `stable`
  (`default`). Resolved at plan time by `cargo_entry()` (C2). When the `.crate` holds both
  `rust-toolchain.toml` and `rust-toolchain`, the mirror follows rustup's precedence, which is
  unverified and pinned by a test at implementation.
- **Owner shape preference.** Every v1 field is a literal. A field that ever has to be computed
  widens to `ValueSource` (`ocx_mirror_spec::value_source`). It never gains a `_from` sibling or a
  flag. There is no `cargo.env` in v1.
- **No environment model.** There is no field for a proxy, a CA, a registry mirror, a build image or
  a single tool package (S14, S16). A build leg's environment is its label set (the resolved build
  host) plus an optional ocx project group (`build.toolchain`, parent B3). The mirror ships no
  cross toolchain: `--target` is always passed, and a foreign target's linker and C compiler come
  from the build group or the runner image (S18).
- **Reused unchanged:** `platforms` (`exclude`, `min_version`, `max_version`, `containers`, `shell`,
  and `toolchain` for the test leg), `tests`, `metadata`, `libc_lint`, `versions`, `cascade`,
  `sign`, `announce`, `notify`, `catalog`, `build_timestamp`, `concurrency`, and `sbom` without
  `assets` (S23).

---

## § 2 CLI surface

| Command | Flags (new **bold**) | New exits |
|---|---|---|
| `pipeline plan` | unchanged | 65 for every C2 refusal (`CargoError`), a refused source toolchain file included; 69 when the index or `dl` is unavailable or redirects |
| `pipeline prepare` | `--version V`, `--plan`, `--work-dir`, `--spec`, **`--platform KEY`…** (repeatable; archive + build kinds), **`--bundles-dir DIR`** (all kinds) | 64: an entry with `build` and no `--platform`; a value outside `spec.platforms`; `--platform` on an env kind. 65: a plan without `versions[].cargo`/`build`, a `requires` value other than `toolchain`, a path-unsafe version, a 404 or oversize `.crate`. 69: `.crate` host unavailable. 78: `rustup` missing, `cargo-cyclonedx` missing when S23 needs it, or an ancestor cargo project. 1: a build failure, a bins mismatch, a digest mismatch, a failed `cargo cyclonedx` |
| `pipeline sbom` | unchanged (`--plan`, `--version`, `--bundles-dir`, `--out-dir`; spelling from C3 rule 8, unverified against code) | — |
| `pipeline push` | existing, including `--plan` (shipped, required for `sbom:` specs) and `--sbom-dir`, plus **`--plan` required for build kinds** and **`--plan-sha256 HEX`** | 64: a build kind without `--plan`. 65: a sha mismatch, a plan without `versions[].cargo`, a `requires` value other than `toolchain`, a path-unsafe version. 69: an existing-index read failure on backfill |
| `package check` | unchanged | the same refusals as `plan` |
| `package sync`, `pipeline patch` | unchanged | 64 on cargo |
| `pipeline generate ci` | unchanged | — |
| `schema plan` | unchanged | emits v5, `$id` `https://ocx.sh/schemas/plan/v5.json` |

---

## § 3 Inter-job artifacts and the hand-off layout

```
plan.json                          discover → every job      sha256 = plan_sha256
locks/                             discover → prepare        pypi only, unchanged
bundles/                           prepare → sbom, test, push  = prepare --bundles-dir / sbom and push --bundles-dir
  bundle-{V}-{slug}.tar.xz
  bundle-{V}-{slug}-metadata.json
  bundle-{V}-{slug}-build.json     build kinds only; inert to every other reader (push/bundles.rs:108-110 matches .tar.xz)
  bundle-{V}-{slug}.cdx.json       a build with `sbom:` and no `sbom.command` (S23, L10); bound by build.json sbom_sha256
  bundle-{V}-{slug}.asset-sha256.json  `sbom:` on an archive-sourced bundle (today's flatten copies it; command builds in v1.1)
  {V}/…                            env kinds only: today's flattened subtree
sbom/                              sbom → push               = pipeline sbom --out-dir / push --sbom-dir; only with sbom_command
junit/                             test → push               naming unchanged (plan-json.md § legs)
run-summary.json                   push → notify             + reasons build_record_missing, build_record_mismatch
```

- `{V}` is `versions[].version` verbatim. It is path-checked on read (C3), and `{slug}` is
  `platform_key_slug(key)`.
- Several prepare jobs write into one `bundles/`, merged by the renderer's artifact transport. Their
  names are disjoint, because each `(V, slug)` belongs to exactly one job.
- `--bundles-dir` overwrites same-named files, touches nothing else, and writes nothing on failure.
- A cargo build with `sbom.command` set writes neither SBOM file: the command wins, runs in the
  `sbom` job, and the leg generates nothing (S23).
- This layout, `build.json` and the SBOM files are documented in `plan-json.md`, which makes them
  one-way.

Work dir (per prepare process):

```
{work_dir}/{V_SLUG}/
  manifest.json                    lists this invocation's bundles (no production reader)
  {slug}/
    source/  target/  content/     cargo; removed once the bundle exists
    authoring-metadata.json  bundle.tar.xz  metadata.json
    bundle.cdx.json                cargo with `sbom:` and no command
    bundle.asset-sha256.json       `sbom:` on an archive-sourced bundle
    build.json                     build kinds; written last
```

For cargo, the `.crate` is held in memory (≤ 50 MiB) between fetch, verify and unpack. Nothing in
the task dir survives into the next invocation (S22): the C4 deletion list covers every file above
plus `source/`, `target/` and `content/`. A command build (v1.1) uses `source/`, `work/` and
`content/` instead (parent BC2).

---

## § 4 GitHub render

This section shows the shape, not the golden. Three goldens pin the bytes:
`tests/golden/mirror-cargo.txt`, `mirror-cargo-sbom-command.txt` and `mirror-cargo-build-runner.txt`
(C9). The command kind adds `mirror-build-command.txt` in v1.1 (parent BC4).

**Prerequisites for every kind.** These are separate `fix:` commits that regenerate every golden:
- `test.if: ${{ !cancelled() && needs.discover.outputs.has_new == 'true' }}` (`workflow.yml:100`).
- The test body (`generate/ci/matrix.rs:483-533`) writes each version's JUnit. It records failures
  in a counter, and exits 1 after the version loop instead of at `:530-531`.

Two more prerequisites are not render changes: `pipeline plan` refuses an empty effective test
list, and `plan.json` gains `versions[].sbom_command` (additive in v4) with rendering rule 8 in
`plan-json.md` (cargo record Implementation Plan, step 0).

After those commits, the build branch ("the spec has a build", parent BC4) fills template slots
whose non-build fill is the then-current text, so other renders stay byte-identical. The new
fragment `templates/prepare_cargo.yml` matches Renovate's existing `templates/[^/]+\.yml` manager
(`.github/renovate-local.json:72`, anchor not re-checked in this revision).

**Workflow level.** A spec with a build always renders with `SbomHardening`
(`generate/ci/sbom.rs`), the hardening a spec with `sbom:` already gets: top-level
`permissions: {}`, explicit per-job permissions, and `persist-credentials: false`. Push keeps its
job-level grant (C9 item 3).

**discover**, appended to the plan step:

```sh
jq -e '[.versions[] | select(((.build.requires // []) - ["toolchain"]) | length > 0)] | length == 0' plan.json >/dev/null \
  || { echo "::error::plan.json carries build.requires values this workflow does not implement — regenerate the workflow"; exit 1; }
echo "units=$(jq -c '. as $doc | [$doc.versions[] | select(.build) | . as $e | $e.platforms[] as $k | $doc.legs[$k] as $l
  | {version: $e.version, platform: $k, platform_slug: $l.platform_slug, runner: $l.build.runner,
     ocx_groups: (["default"] + (($l.build.toolchain.groups // []) - ["default"]) | join(","))}
  + (if $l.build.toolchain then {ocx_project: $l.build.toolchain.project} else {} end)]' plan.json)" >> "$GITHUB_OUTPUT"
echo "plan_sha256=$(sha256sum plan.json | cut -d' ' -f1)" >> "$GITHUB_OUTPUT"
```

- `runner` comes from `legs[p].build.runner`, the resolved build host (rule 1, pass 6). The `test`
  job keeps its own runner from the authoring-time matrix.
- `ocx_project` and `ocx_groups` are the matrix names the test leg already uses
  (`generate/ci/matrix.rs:253-257`; the test leg renders `ocx_groups` as one comma-joined string).
  `ocx_groups` is `default` plus the declared groups, so `ocx-mirror` stays on `PATH` (parent BC4).
- The step also fails when `has_new == 'true'` and `units` is `[]`, because an empty `fromJson`
  matrix fails the job with an unhelpful error. `versions` stays, because the test loop reads it.

**prepare** (`templates/prepare_cargo.yml`):

```yaml
  prepare:
    needs: discover
    if: needs.discover.outputs.has_new == 'true'
    runs-on: ${{ matrix.runner }}
    permissions: { contents: read }
    strategy:
      fail-fast: false
      matrix:
        include: ${{ fromJson(needs.discover.outputs.units) }}
    steps:
      - uses: actions/checkout@<pin>
        with: { persist-credentials: false }
      - uses: ocx-sh/setup-ocx@<pin>
        with:
          version: "{OCX_CLI_VERSION}"
          # Absent matrix key evaluates empty: no project is loaded unless the platform has a build toolchain.
          project: ${{ matrix.ocx_project }}
          groups: ${{ matrix.ocx_groups }}
      - uses: actions/download-artifact@<pin>
        with: { name: plan }
      - name: Build ${{ matrix.version }} for ${{ matrix.platform }}
        shell: bash
        env: { VERSION: "${{ matrix.version }}", PLATFORM: "${{ matrix.platform }}" }
        run: |
          set -euo pipefail
          ocx-mirror package pipeline prepare{SPEC_ARG} --plan plan.json --version "$VERSION" --platform "$PLATFORM" \
            --work-dir "$RUNNER_TEMP/ocx-mirror" --bundles-dir bundles
      - uses: actions/upload-artifact@<pin>
        with: { name: "bundle-${{ matrix.version }}-${{ matrix.platform_slug }}", path: bundles/, retention-days: 1 }
```

- The job has no `secrets.*`. Matrix values reach the shell only through `env:`. `shell: bash` is
  Git Bash on Windows.
- `--work-dir "$RUNNER_TEMP/…"` keeps the build outside the checkout, so the C4 ancestor check never
  sees the mirror repository.
- A corporate cargo read token is the operator's to add, as `env:` on this one step. Docs say so; the
  render never does it. The owner allowed that credential on a build leg on 2026-12-03.
- The repo's `default` ocx group must resolve on every build host, darwin and windows included when
  the spec builds there (cargo record violation 5).
- For `sbom:` without a command, `cargo-cyclonedx` must be on the leg's `PATH`. The render adds no
  step for it: the operator lists it in the build group (`build.toolchain`), and a leg without it
  exits 78 (S23).
- The render adds no cross toolchain. A build host that differs from the target gets its linker and
  C compiler from the build group or the runner image (S18).
- No `timeout-minutes` is rendered: the 360-minute default is the hosted maximum.
- `rustup` on `ubuntu-24.04-arm` and `windows-11-arm` hosted images is unverified (research gap). If
  an image lacks it, the fix is a renderer setup step on those runners. It is never part of the
  prepare command contract.

**sbom** (only with `sbom.command`; pinned by `mirror-cargo-sbom-command.txt`). It keeps its shipped
per-version matrix and gains `!cancelled()`, so it runs after failed build legs too. It downloads
V's unit artifacts by the exact names in `units` (`bundle-<version>-<platform_slug>`), never by
pattern. Today's render assumes one `bundle-<version>` artifact per version
(`tests/golden/sbom-command-keyless-ghcr.txt`), which per-unit uploads break (C9 item 5). How one
step fetches a runtime list of exact names (several `download-artifact` steps, or `gh run download`
with one `-n` per name) is unverified and left to `/swarm-plan`.

**test.** Unchanged beyond the prerequisites, and still on `platforms.<p>.runner`. Its
`pattern: bundle-*` with `merge-multiple: true` (`workflow.yml:113-117`, anchor not re-checked in
this revision) already merges per-platform artifacts.

**push.** It downloads `plan` beside the bundles, downloads unit artifacts by the same exact names
as `sbom`, and adds `--plan plan.json --plan-sha256 "$PLAN_SHA256"`, with
`PLAN_SHA256: ${{ needs.discover.outputs.plan_sha256 }}` in `env:`. With `sbom.command` it also
`needs: sbom` and passes `--sbom-dir`, as the shipped render does.
- A job output cannot be rewritten by a later job.
- The `plan` artifact can be replaced by any job holding the runtime token, and upstream code on a
  hosted runner can obtain that token.

**`mirror-cargo-build-runner.txt`** pins a spec whose `build.runner` differs from its test runners:
`prepare` takes `runs-on` from `units` (the build host) and `test` keeps `platforms.<p>.runner`.

---

## § 5 Non-GitHub renders (acceptance bar)

The mirror renders none of these (owner, 2026-11-08). They are the documented shape that
`plan.json` plus `plan-json.md` must suffice for.

- **§ 5.2 is the only executed proof of renderer neutrality (G2).** The acceptance harness runs it
  verbatim, on Linux, in tier 0 (parent § End-to-end).
- **§ 5.1 and § 5.3 are unexecuted documentation.** The owner dropped the dispatched GitLab child
  pipeline from the acceptance bar on 2026-12-03. No GitLab or Jenkins run backs either section,
  and a real forge other than GitHub is unproven until an operator runs one.

### 5.1 GitLab: parent plan job + generated child pipeline (documentation, unexecuted)

```yaml
# .gitlab-ci.yml (operator-owned, static)
plan:
  stage: plan
  script:
    - ocx-mirror package pipeline plan --format json > plan.json
    - ./ci/render-child.sh plan.json > child.yml      # operator-owned jq generator, ~40 lines
  artifacts: { paths: [plan.json, child.yml], expire_in: 1 day }
run:
  stage: run
  needs: [plan]
  trigger:
    include: [{ artifact: child.yml, job: plan }]
    strategy: depend
  variables: { PARENT_PIPELINE_ID: $CI_PIPELINE_ID }
```

The generator emits one child config. JSON is valid YAML, so `child.yml` may hold `jq` output
directly. The config contains:

| Child job | From `plan.json` | Key fields |
|---|---|---|
| `prepare:<version>` per entry without `build` | `versions[]` | the operator's default tags; rule-1 command |
| `prepare:<version>:<slug>` per (entry with `build`, p) | `versions[].platforms`, `legs[p].build.runner` → `tags:`, `legs[p].build.toolchain` | `needs: [{pipeline: $PARENT_PIPELINE_ID, job: plan}]`; rule-1 command with `--platform p` and a `--work-dir` under `$CI_BUILDS_DIR/../tmp` or similar outside the checkout, wrapped as `ocx --project <project> exec -g default,<groups> -- …` when the leg has a build toolchain (rule 9, parent B3); `artifacts: {paths: [bundles/]}`; `timeout:` ≥ `build.timeout_seconds` + setup (GitLab's default is 60 min); the cargo read token as a masked variable on these jobs only |
| `sbom:<version>` per entry with `sbom_command` | `versions[].sbom_command` | the operator's default tags; `needs:` every prepare job of that version with `artifacts: true`; `when: always`, so it runs after failed legs; rule-8 command; `artifacts: {paths: [sbom/]}`; no credential (class `none`) |
| `test:<slug>:<container>` per (P, C) | `legs[P].runner` → `tags:`, `legs[P].containers`, `legs[P].tests`, `containers[].toolchain` | `needs:` every prepare job producing P. JUnit names follow `plan-json.md`. Until `pipeline test` lands, the body is the operator's script over `ocx package test`, recording every version and failing after the loop |
| `push` | — | `needs:` every prepare, sbom and test job with `artifacts: true`, plus the parent `plan`; `when: always`; `--plan plan.json --plan-sha256 <literal baked by the generator>`, plus `--sbom-dir sbom` when any entry has `sbom_command`; the registry credential lives in an `environment:` only this job declares |

- **Fail loud.** The generator exits non-zero when any entry carries a `build.requires` value it
  does not implement (rule 5; `toolchain` is implemented by the wrapper above), or when a build
  plan's `schema_version` is below 5.
- **Build host.** A build job's tags come from `legs[p].build.runner` and a test job's from
  `legs[p].runner`. They differ when the spec cross-builds (L13).
- **`ocx exec` strips `OCX_AUTH_*`** from its child (parent B3). Under the wrapper, prepare's own
  `.crate` fetch from a private index therefore cannot use `OCX_AUTH_<slug>_*`; the netrc rung
  (`$NETRC`) is the remaining host-gated credential. Whether `ocx exec` passes `NETRC` through is
  unverified.
- **Trusted channel.** The sha literal sits in `child.yml`, the parent job's artifact. No child job
  can rewrite it.
- **Forge residual.** GitLab gives every job a `CI_JOB_TOKEN`, and by default that token can push to
  the project's own container registry. The scrub hides it from the children only. If `target` is
  that registry, the operator restricts the job token's registry scope, or runs the pipeline from a
  project whose token cannot write the target. Refusing to run is § Deferred to owner.
- **Limits.**
  - Everything stays in **one** child.
  - Two points are unverified (research gap): the tier of `needs:pipeline:job` from child to parent,
    and the default limit of 50 jobs per `needs` list.
  - Push's `needs` count is `new_per_run × (|platforms| + 1) + Σ test jobs` (the `+ 1` is the sbom
    job, when present), about 22 at `new_per_run: 2` with six platforms.
- **Self-managed runners.** They have no hosted macOS or Windows runners. Since pass 6 a Linux
  build host can build for them, given a cross toolchain in the build group, but the test still
  needs a native runner. An operator without one omits that platform from `platforms:`.

### 5.2 Cron, or one host (reference script, run by the acceptance harness)

One host runs every job, so it must carry every label the plan names: each planned platform's
build host (`legs.<p>.build.runner`, rule 1) and test host (`legs.<p>.runner`, rule 2). The spec
declares only platforms this host can build and test natively, or build with a cross toolchain from
the build group and still test natively, which on one host means a same-OS cross such as
`+libc.musl` (S18). The script checks the labels against `HOST_LABELS` before any unit runs. S21
applies: units run as a separate user with a fresh `HOME`, `CARGO_HOME` and `RUSTUP_HOME` each, and
only the push step sees registry credentials.

```bash
#!/usr/bin/env bash
# Runs as the publishing user. as_build runs one unit as BUILD_USER with a fresh HOME (S21).
# The acceptance harness sets BUILD_USER="" (same user, no sudo) and HOST_LABELS to its fixture labels.
set -uo pipefail
HOST_LABELS=${HOST_LABELS:?set to this host runner labels, space-separated}
BUILD_USER=${BUILD_USER-ocx-build}
BUILD_PATH=${BUILD_PATH-/usr/local/bin:/usr/bin:/bin}  # must hold ocx, ocx-mirror, jq, rustup and its proxies
BUILD_ENV=()  # operator-owned NAME=VALUE pairs: proxy, CA, RUSTUP_DIST_SERVER, the cargo read token
as_build() {
  [ -z "$BUILD_USER" ] && { "$@"; return; }
  local home rc=0
  home=$(sudo -u "$BUILD_USER" mktemp -d) || return 1
  [ -z "${CARGO_SEED-}" ] || sudo -u "$BUILD_USER" cp -R "$CARGO_SEED" "$home/.cargo" || return 1
  sudo -u "$BUILD_USER" env -i PATH="$BUILD_PATH" HOME="$home" CARGO_HOME="$home/.cargo" \
    RUSTUP_HOME="$home/.rustup" ${BUILD_ENV[@]+"${BUILD_ENV[@]}"} "$@" || rc=$?
  sudo -u "$BUILD_USER" rm -rf "$home"
  return "$rc"
}

rm -f plan.json   # the previous run left it read-only
ocx-mirror package pipeline plan --format json > plan.json || exit $?
has_new=$(jq -r .has_new plan.json) || exit 65   # a failed jq is not "nothing new"
case $has_new in true) ;; false) exit 0 ;; *) exit 65 ;; esac
# Rule 5: refuse a requires value this script does not implement. It implements `toolchain` (rule 9).
jq -e '[.versions[] | select(((.build.requires // []) - ["toolchain"]) | length > 0)] | length == 0' \
  plan.json >/dev/null || exit 65
# Rules 1 and 2: this host must carry every build-host and test-host label of every planned platform.
missing=$(jq -r --arg have "$HOST_LABELS" '. as $doc | ($have | split(" ")) as $h
  | [$doc.versions[] | select(.kind != "metadata-drift") | .platforms[]] | unique[] as $p
  | ($doc.legs[$p].runner + ($doc.legs[$p].build.runner // []))[] | select(IN($h[]) | not)
  | "\($p) needs runner label \(.)"' plan.json) || exit 65
[ -z "$missing" ] || { printf '%s\n' "$missing" >&2; exit 64; }
PLAN_SHA256=$(sha256sum plan.json) || exit 1; PLAN_SHA256=${PLAN_SHA256%% *}
[[ $PLAN_SHA256 =~ ^[0-9a-f]{64}$ ]] || exit 1; chmod 0444 plan.json   # taken before any unit (S21)
# Units write under OUT. The build user owns OUT and has no write access to this directory, which holds plan.json.
# A failed prepare writes nothing, so a bundle left by an earlier run would otherwise be pushed.
if [ -z "$BUILD_USER" ]; then OUT=$PWD
else OUT=$(as_build sh -c 'd=$(mktemp -d) && chmod 755 "$d" && printf %s "$d"') || exit 1; fi
as_build sh -c 'cd "$1" && rm -rf work/* bundles/* sbom/* junit/* && mkdir -p work bundles sbom junit' _ "$OUT" \
  || exit 1

rc=0
units=$(jq -r '. as $doc | $doc.versions[] | select(.kind != "metadata-drift") | . as $e
  | if .build then (.platforms[] as $p | $doc.legs[$p].build.toolchain as $t
      | [$e.version, $p, ($t.project // ""),
         (if $t then (["default"] + ($t.groups - ["default"]) | join(",")) else "" end)])
    else [$e.version, "", "", ""] end | @tsv' plan.json) || exit 65   # a failed jq must not skip every unit
# Rule 1: one prepare per fetch entry, one per (entry with build, platform). Empty fields only trail.
while IFS=$'\t' read -r v p project groups; do
  [ -n "$v" ] || continue
  set -- ocx-mirror package pipeline prepare --plan plan.json --version "$v" ${p:+--platform "$p"} \
    --work-dir "$OUT/work" --bundles-dir "$OUT/bundles"
  [ -z "$project" ] || set -- ocx --project "$project" exec -g "$groups" -- "$@"   # rule 9
  as_build "$@" || rc=1                         # keep going: push reports what is missing
done <<<"$units"
# Rule 8: one SBOM run per entry with sbom_command, after every prepare of V, failed ones included.
sbom_versions=$(jq -r '.versions[] | select(.sbom_command) | .version' plan.json) || exit 65
sbom_args=()
for v in $sbom_versions; do
  as_build ocx-mirror package pipeline sbom --plan plan.json --version "$v" \
    --bundles-dir "$OUT/bundles" --out-dir "$OUT/sbom" || rc=1
  sbom_args=(--sbom-dir "$OUT/sbom")
done
as_build ./run-tests.sh plan.json "$OUT/bundles" "$OUT/junit" || rc=1   # operator-owned until `pipeline test`
# Rule 3: push runs after every prepare, sbom and test run, failed ones included.
ocx-mirror package pipeline push --plan plan.json --plan-sha256 "$PLAN_SHA256" \
  --bundles-dir "$OUT/bundles" --junit-dir "$OUT/junit" ${sbom_args[@]+"${sbom_args[@]}"} \
  --write-summary run-summary.json
push_rc=$?
[ "$OUT" = "$PWD" ] || as_build rm -rf "$OUT"
exit $(( push_rc != 0 ? push_rc : rc ))
```

- **Keeps going.** A failed unit, SBOM run or test never skips push. Push owns the verdict
  (`missing_bundle`, `Partial`, `SbomCommandFailed`), and the script returns push's code or else
  the aggregate unit failure.
- **Starts clean.** `--bundles-dir` touches only the files it writes, and a failed prepare writes
  none, so the unit output dirs are emptied before the first unit.
- **The isolation is the operator's.** The `ocx-build` user owns `work/`, `bundles/`, `sbom/` and
  `junit/`. It cannot write `plan.json`, the directory holding it, the publishing user's `HOME`, or
  the `ocx`/`ocx-mirror` binaries. Every unit gets a fresh `HOME`, `CARGO_HOME` and `RUSTUP_HOME`;
  `CARGO_SEED` names a directory holding the operator's cargo `config.toml` (`replace-with`,
  proxy, CA) that seeds each one. A fresh `RUSTUP_HOME` reinstalls the channel per unit
  (0.5–1.5 min). A per-unit `podman run --rm` is the equivalent with a container.
- **`rustup` must live outside the fresh `CARGO_HOME`.** `BUILD_PATH` must reach a system `rustup`
  and its `cargo`/`rustc` proxies, because the per-unit `CARGO_HOME/bin` is empty. Whether a given
  distribution's `rustup` package installs those proxies is unverified.
- **The cargo read token is the build user's environment.** It belongs in `BUILD_ENV`, never in a
  `credentials.toml` (Decision 3 (iv)). The scrub keeps it from the install child.
- **A build toolchain is activated by `ocx exec`** (rule 9, parent B3). `ocx exec` resolves the
  command only on the composed `PATH`, so the named project's `default` group must provide
  `ocx-mirror`. It also strips `OCX_AUTH_*`, so under the wrapper the `.crate` fetch from a private
  index needs a netrc credential instead (§ 5.1). At the submodule pointer, `--project PATH` is a
  root flag taking a file or a directory, and `-g` after the subcommand means `--group` (before it,
  `--global`): `external/ocx/crates/ocx_cli/src/app/context_options.rs:27-47`. This composition
  has not been run.
- **Drift entries are skipped.** Rule 6 maps them to `pipeline patch --metadata-only`, which is
  human-dispatched, as in the GitHub render.
- **Exit codes.** 65 for an unimplemented `requires` value, 64 for a missing host label, else push's
  code, else 1 when any unit failed. These are the script's own; only push's are the mirror's.

### 5.3 Jenkins (documentation, unexecuted)

A scripted pipeline runs `parallel` over the same `(version, platform)` projection. Each build
branch runs on `node(legs[p].build.runner.join(' && '))`, wrapped in `ocx exec` when the leg has a
build toolchain (rule 9), with `catchError(buildResult: 'FAILURE')`, so a failed branch never skips
push. Each branch stashes `bundles/`. Test branches are grouped by (P, C) in the same way and run on
`node(legs[p].runner.join(' && '))`. For an entry with `sbom_command`, an SBOM stage per version
runs after its build branches, failed ones included, and stashes `sbom/`. The push stage unstashes
everything, binds the registry credential with `withCredentials` in that stage only, and passes
`--plan-sha256` from the plan stage. Push needs its own agent, or S21's user split on a shared one.

---

## § 6 Testability (every rule observable without reading code)

**Seams.** "Acceptance" means `test/tests/test_mirror_cargo.py` in the acceptance harness, with a
fixture crate with one dependency served from a local sparse index plus a `dl` dir, and real
`cargo` and `rustup` on linux/amd64. Those modules need a host Rust toolchain, so they carry the
`requires_rust_toolchain` marker, stay out of the remote-cached `//test:acceptance` target, and run
in the sharded native lane. Lane floors, `SKIP_CEILING` and `SKIPS.md` rows move in the same commit
(cargo record § Migration). Tier 0 on Windows runs the same modules against a cross-built
`ocx-mirror.exe` through `scripts/windows_local.sh` (parent § End-to-end). The security review
reads `security-threat-model.md` and the ruling paragraphs of both records first; that is a review
step, not a row.

**v1: the shared contract and cargo.**

| Contract | Input | Expected observable outcome | Seam |
|---|---|---|---|
| C1 | each `tests/fixtures/invalid/cargo_*.yml` (incl. `bins: [con]`) | `validate` exits 65; stderr names the field, never a secret value | `tests/spec_validation.rs` |
| C1 | an archive spec with `annotations: {sh.ocx.mirror.x: y}` | exit 65 | same |
| C1 | a cargo spec whose `platforms.<p>.tests: []` and has no top-level `tests` | exit 65 at `validate` | same |
| C1 / S23 | a cargo spec with `sbom.assets` | exit 65 naming `sbom.assets` | same |
| C1 (pass 6) | `cargo.channel` with `cargo.toolchain_file`; a `toolchain_file` outside the spec dir; missing; not TOML; without `[toolchain] channel`; with a `path` toolchain; with a host-qualified channel | 65 ×7 at load | same |
| parent BC1 | `cargo.timeout_seconds: 600`; `build.timeout_seconds: 30`; `build:` on a `pypi` spec; `build.command` on a cargo spec (v1: an unknown field); `platforms.<p>.build.shell` | 65 ×5 | same |
| C2 discovery | an index with an unparseable line; a wrong-case `name`; a non-semver `vers`; a 63-hex `cksum`; a `vers` listed twice; yanked entries | 65 ×5; yanked dropped | unit, local HTTP fixture |
| C2 discovery | `config.json` 404; without `dl`; index 404; 503; 401; 9 MiB body; a 302 from the index host | 65 / 65 / 65 / 69 / 69 / 69 / 69 (names the `Location` host) | unit |
| C2 `dl` | templates with each marker; with none; one rendering `http://` or `https://u@h` | the documented URLs; 65 | unit |
| C2 fetch | `OCX_AUTH_<index>_TOKEN` + a netrc `default` entry; a `dl` on a third host | no `Authorization` on the third-host request; present on the index host | unit, recording server |
| C2 fetch | a `.crate` 302 → `http://`; → a host resolving to `127.0.0.1`; → six hops; → a public host | refused ×3 (69); followed without credentials | unit |
| C2 fetch | a 51 MiB `.crate`; a body cut mid-stream | 65 / 69; nothing written | unit |
| C2 scan/unpack | `.crate`s holding: a symlink; a hardlink; a char device; a FIFO; a PAX global header; `../x`; an absolute path; two `Cargo.toml`; invalid TOML; a 1.1 GiB gzip bomb; 100 001 entries | each 65, at `plan`/`check` (scan) and at `prepare` (unpack) | unit + acceptance |
| C2 unpack | a `.crate` with `.cargo/config.toml` and `rust-toolchain.toml` at the package root, and `src/.cargo/x` deeper | the first two absent on disk with a warning naming them; the deeper path present | unit |
| C2 bins | lib-only; bins all gated by an unrequested feature; no `Cargo.lock`; `rust-version` 1.90 with channel 1.89.0; implicit `src/bin/x.rs` | 65 ×4; `x` expected | unit (via `cargo_toml`) + acceptance |
| C2 closure | `features` closure over `default`, `dep:x`, `x/y` | the expected bin set exactly | unit (table) |
| C2 channel (pass 6) | four specs/crates, each with the rungs above the tested one absent: `cargo.channel`; `cargo.toolchain_file`; a `.crate` with `rust-toolchain.toml`; none | the channel of that rung wins; `channel_origin` = `spec` / `toolchain_file` / `source` / `default` | unit (table) |
| C2 channel (pass 6) | a toolchain file with `targets`, `components` and `profile`; a `.crate` toolchain file with a `path` toolchain or a host-qualified channel | the three keys never reach any argv; 65 ×2 at `plan` | unit |
| C2 channel (pass 6) | a `.crate` holding both `rust-toolchain.toml` and `rust-toolchain` with different channels | rustup's precedence, pinned once verified | unit |
| C3 | an archive spec with two new versions | no `build` on either entry and no `legs.<p>.build`; same jobs as v4's rule | unit + `plan_legs_match_the_rendered_matrix` |
| C3 | a cargo spec with three platforms and one new version; the `build` derivation fed a `metadata-drift` entry (the drift scan skips cargo, S9, so only the pure function can see one) | `build.timeout_seconds` on the new entry, none for the drift kind; `cargo.channel_origin` set; `legs.<p>.build.runner` on all three platforms, also where it equals `legs.<p>.runner`; `schema_version` 5; `schema plan` validates the output | unit |
| C3 / L13 | build host per platform with: `platforms.<p>.build.runner` set; only `build.runner` set; neither; a list at one rung and a different list at another | the first rung that is set, whole; never a union of label sets | unit (table), both kinds |
| C3 / BC3 / L4 | spec A: `build.toolchain` with groups `[a]` and, on platform p, `platforms.<p>.build.toolchain` with groups `[b]`. Spec B: only the per-platform toolchain on p | A: p carries the effective `[b]` list (whole, no merge with `[a]`), every other platform `[a]`. B: `legs.<p>.build.toolchain` on p only; `requires: ["toolchain"]` on every non-drift entry whose `platforms` include p, and on no other | unit |
| C3 rule 8 | an archive spec with `sbom.command` and one drift entry; a cargo spec with `sbom.command` | `sbom_command.timeout_seconds` on every non-drift entry of both, none on the drift entry; absent for a spec with `sbom:` and no command | unit (table) |
| C3 | a platform with `toolchain: {project: ocx.toml}` and no containers | `containers[0].toolchain == {project: "ocx.toml", groups: ["default"]}`; equals the rendered matrix leg | parity test |
| C3 | a plan entry with `build.requires: ["x"]` | `prepare` and `push` exit 65 before any fetch or registry call; the discover step exits 1; the § 5.2 script exits 65 | acceptance + rendered-script fixture |
| C3 | a plan entry with `build.requires: ["toolchain"]` | `prepare` and `push` accept it | acceptance |
| C3 | a plan with an unknown field at the top level, in an entry, in `build`, in `cargo` and in `legs.<p>.build` | ignored by `prepare` and `push` (only `requires` values are must-understand) | unit |
| C3 | `versions[].version` = `../x` or `a/b`; a platform not in `spec.platforms` | `prepare` and `push` exit 65 | unit |
| C3 | a v4 `plan.json` fed to `prepare --plan` for an archive spec | succeeds unchanged | acceptance |
| C4 / C3 | cargo `prepare` without `--platform` (what a v4 renderer emits for a v5 cargo plan); with `--platform freebsd/amd64`; pypi `prepare --platform linux/amd64` | 64 ×3; the first message names `versions[].build` | acceptance |
| C4 | an archive `prepare --platform linux/amd64` | only that bundle; `manifest.json` lists only it | acceptance |
| C4 | `--bundles-dir` after a cargo prepare, with and without `sbom:` (no command) | three files per task, four with `.cdx.json`; accepted by `push --bundles-dir` unchanged | acceptance |
| C4 / S22 | a second cargo prepare over a work dir holding a bundle, `build.json` and `bundle.cdx.json` from the first | the old files are deleted first; the build runs again | acceptance |
| C4 | `--work-dir` inside a directory holding `Cargo.toml` (and separately `.cargo/config.toml`) | exit 78 naming the path; no child spawned | acceptance |
| C5 | argv/env builder with each grammar-rejected token (`-x`, `/`, whitespace, `;`, NUL) | unconstructible (the newtype refuses) | property test |
| C5 env | env with `GH_TOKEN`, `GITHUB_ENV`, `CI_REPOSITORY_URL`, `COSIGN_KEY`, `MY_SECRET`, `OCX_AUTH_X_TOKEN`, a `sign:` `env://K`, `CARGO_REGISTRIES_X_TOKEN` | all but the last absent from every child; the last present in `fetch` only | unit |
| C5 env (pass 3) | env with every `ocx_env::credential_keys()` name, and `OCX_AUTH_Y_TOKEN=env://REAL_SECRET` with `REAL_SECRET` set | none of them, and not `REAL_SECRET`, in any child | unit |
| C5 env (pass 6) | env with `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER`, `CC_aarch64_unknown_linux_gnu`, `AR_aarch64_unknown_linux_gnu`, `CC`, `CFLAGS` | all present in the fetch, cyclonedx and install children | unit |
| C5 env | the install child | has `CARGO_NET_OFFLINE=true`; argv has `--offline`, `--path=`, `--root=`, `--target=` | unit |
| C5 / L13 | a build task whose target differs from the host it runs on | argv carries `--target=<triple of the platform key>`; no host check | unit |
| C5 rustflags | msvc with `CARGO_ENCODED_RUSTFLAGS=a`; with `RUSTFLAGS="-C opt-level=2"`; with neither | `a␟-C␟target-feature=+crt-static`; `-C opt-level=2 -C target-feature=+crt-static`; `--config=target.<triple>.rustflags=[…]` on argv | unit |
| C5 | darwin with and without an operator `MACOSX_DEPLOYMENT_TARGET` | the operator's value; else `11.0` / `10.12` | unit |
| C5 relay | a child printing `a\r::add-mask::x` on stdout and `\x1b[31mred` on stderr | log lines `cargo\| a::add-mask::x` and `cargo\| [31mred`, with no control byte | unit |
| S24 | a child that spawns a grandchild and sleeps past a 1 s timeout | after the timeout no process of its group is alive (Unix) | unit |
| S24 | the extracted helper under `sbom/command.rs` | the shipped `sbom.command` tests pass unchanged | the existing `sbom` tests (Two-Hats proof) |
| C5 | `PATH` without `rustup` | exit 78 naming the docs page | acceptance |
| C5 step 3 / S23 | the cyclonedx child | argv has `--target=<triple>` and the build's feature flags; env is the install env (offline, tokens scrubbed) | unit |
| C5 / S23 | a cargo spec with `sbom:` and `PATH` without `cargo-cyclonedx` | exit 78 before `cargo install`; never a fallback to a minimal document | acceptance |
| C5 | a crate that fails to compile; timeout 60 s on a slow build | exit 1 with the prefixed tail / the timeout | acceptance |
| C5 bins | `content/bin/` lacking one planned bin (and holding one unplanned), with `metadata:` declaring the planned set | exit 1 naming the missing and the unexpected bin, before `ocx package create` runs (ocx's verify mode, `--bin-scan`, alone would accept it: `external/ocx/crates/ocx_package/src/bin_scan.rs:259-294`) | unit over the check, with a fixture tree |
| C5 | built `content/` | no `.crates.toml` or `.crates2.json`; `bin/` equals the plan's `bins` | acceptance |
| C5 / S11 | `$CARGO_HOME/config.toml` with `[source.crates-io] replace-with` pointing at a local registry; the crate ships `.cargo/config.toml` replacing the source elsewhere; crates.io unreachable | the build succeeds, with deps from the operator's replacement | acceptance |
| C6 | cargo `push` without `--plan`; `--plan-sha256` of another file | 64; 65 before any registry call | acceptance |
| C6 | every build leg red (no bundles dir at all) | every planned pair `missing_bundle`; `run-summary.json` written; exit by verdict | acceptance |
| C6 | one planned platform's bundle removed; an extra bundle for an unplanned version | `Partial`, `missing_bundle`, no cascade for V; the unplanned bundle not pushed, with a warning | acceptance |
| C6 | a bundle byte-flipped; `build.json` deleted; a `build.json` copied from another platform; one with an extra field; one with `rustc: "x\u0007"`; one with `kind: "command"` | `build_record_mismatch`; `build_record_missing`; `mismatch`; `missing`; `mismatch`; `mismatch` | acceptance |
| C6 / S23 | a cargo spec with `sbom: {}`: the green run; then a `.cdx.json` byte-flipped after prepare | the attested CycloneDX document lists the fixture crate's one dependency; the flipped one reads `build_record_mismatch` and V does not cascade | acceptance |
| C6 / S23 | a cargo spec with `sbom.command`, two platforms, one leg red | the green platform's SBOM is attested; the red one is `missing_bundle` | acceptance |
| C6 rule 8 | a plan with `sbom_command` whose SBOM job never ran (no `--sbom-dir` content) | push fails each package with `SbomCommandFailed`; nothing is published | acceptance |
| C6 annotations | run 1 pushes linux with features `[a]`; run 2 backfills darwin with features `[b]` | after run 2: `…cargo.features = mixed`; matching keys keep their value; `sh.ocx.mirror.build.kind = cargo` | acceptance (registry inspect) |
| C6 annotations | two legs reporting different `rustc` lines | `…cargo.rustc = mixed` | acceptance |
| C5 step 8 | `request_digest` with features in two orders; with and without a build toolchain | equal; different | unit |
| C7 | each error path above | the stated exit code | covered by the rows above |
| C8 | all six keys ± libc; `darwin/arm64+libc.musl` | the table's triple; 65 | unit (total-function test) |
| C9 | `generate ci` over `tests/fixtures/mirror-cargo.yml` | golden matches; top-level `permissions: {}`; `runs-on: ${{ matrix.runner }}` on prepare; `persist-credentials: false`; `--work-dir "$RUNNER_TEMP/…"`; `!cancelled()` on test; no flatten script and no toolchain step in `prepare`; `grep -c 'secrets\.'` = 0 between `prepare:` and `test:` | golden |
| C9 item 5 | `generate ci` over `mirror-cargo-sbom-command.yml` | `sbom` and `push` download unit artifacts by exact name, never by pattern; `sbom` carries `!cancelled()` | golden |
| C9 / BC4 (pass 6) | `generate ci` over `mirror-cargo-build-runner.yml`, whose `build.runner` differs from its test runners and which sets `build.toolchain` | the discover `units` projection takes `runner` from `legs[p].build.runner` and carries `ocx_project`/`ocx_groups`; `prepare`'s `setup-ocx` reads `project:`/`groups:` from the matrix; `test` keeps `platforms.<p>.runner` | golden + rendered-script fixture over a plan where the two differ |
| C9 prereq | a rendered test body run against two versions, the first failing | both JUnit files written; the step exits 1 after the loop | rendered-script fixture |
| C9 | every existing fixture after the prerequisite commits | byte-identical goldens | golden |
| rule 9 contract | a cargo spec with `sbom:` whose `cargo-cyclonedx` comes only from `build.toolchain`, prepared without activating the group | the leg exits 78; push records `missing_bundle`; nothing is published | acceptance |
| C2–C6 | `plan`, `check`, `prepare` and `push` over the fixture crate on the local index | each exits 0; the version is pushed and cascaded | acceptance |
| § 5.2 | the reference script verbatim, `BUILD_USER=""`, `HOST_LABELS` set to the fixture's labels, a harness-supplied `run-tests.sh`, against the harness registry and local index: one green run, then one with a unit forced red | green: every planned pair pushed, exit 0. Red: push still runs; `run-summary.json` shows `missing_bundle`; the script exits non-zero | acceptance |
| § 5.2 | the reference script with a `HOST_LABELS` that lacks one planned label | exit 64 naming the platform and label; no unit ran | acceptance |
| S21 | the reference script with `BUILD_USER` set, on a host with the `ocx-build` user | units run as `ocx-build`; push credentials absent from their env; `plan.json` read-only to them | manual run before v1 ships (the harness runs `BUILD_USER=""` and cannot observe this) |

**v1 end to end** (`/e2e-test` tier 2: `ocx-sh/e2e-mirror` cases pinned to a dev build of this branch,
`release.yml` `mode=dev`).

| Case | Expected outcome |
|---|---|
| `cargo-build`: one binary-less crate (no upstream release, no C dependencies, a Linux build of 5 min or less) on all six targets, via the rendered workflow | every platform built on its build host, tested natively, pushed, cascaded; `ocx package verify` passes |
| `cargo-build-sbom` | the leg-generated SBOM is attested; `ocx package sbom` reads it |
| a lib-only crate | plan exits 65 and no runner starts |
| one failing platform | the version is partial and its cascade withheld; the next dispatch backfills it |

No case executes a cargo cross build; the contract allows it, and it is a named follow-up (S18). No
non-GitHub CI runs: the GitLab child pipeline was dropped by the owner on 2026-12-03, and § 5.2 is
the non-GitHub proof.

**v1.1: the command kind** (owned by the parent's Validation section; listed so the map is whole).

| Contract | Input | Expected observable outcome | Seam |
|---|---|---|---|
| BC1 | one fixture per BC1 refusal; `platforms.<p>.build.command` beside `build.command`; the kind rule (L3) over every `source.type` | 65 per refusal; the per-platform value wins whole, no merge; the kind follows L3 | `tests/spec_validation.rs` + unit |
| BC2 | the command child | receives the seven `OCX_MIRROR_BUILD_*` variables and no scrubbed name; a relative first element resolves against the spec dir | unit |
| BC2 | a non-zero exit; a timeout; an empty output dir | each fails the task with 1 | unit |
| L8 | `request_digest` with a changed argv; with a changed toolchain; otherwise | different; different; stable | unit |
| BC4 | `generate ci` over `mirror-build-command.yml` | `prepare`'s `setup-ocx` shows the unit's `project:` and `groups:`; no secret between `prepare:` and `test:` | golden |
| BC2 / L10 | a fixture source archive and a script that installs one binary | prepare, test, push pass; a red leg yields `missing_bundle`; `sbom: {}` attests the document the script wrote to `OCX_MIRROR_BUILD_SBOM`; a script that writes none gets the minimal document naming the source archive; a file that is not CycloneDX JSON fails the task | acceptance (in the cached `//test:acceptance` target: no toolchain needed) |
| L13, v1.1 | `command-build`: the BC1 zstd spec, cross-built with zig from one Linux build host, tested on native runners | the first executed cross build and the first executed proof of the build host | `/e2e-test` tier 2 |

---

## § 7 The command build kind (v1.1)

`build.command` on a `github_release` or `url_index` source is the v1.1 increment (parent L12). Its
contracts are the parent's and are not redesigned here: BC1 (spec rules), BC2 (`build::command`:
source into `source/`, the seven `OCX_MIRROR_BUILD_*` variables, cwd = the spec dir, a non-zero exit,
a timeout or an empty output fails with 1, no resume), BC4 (the `mirror-build-command` golden),
BC5 (errors) and BC6 (`docs/build-from-source.md`). It plugs into seams v1 already builds, so v1.1
changes no `plan.json` field:
- `BuildStep::Command(CommandBuild)` and `build::command` (code level above);
- the shared child runner, scrub list and log relay (prefix `build| `);
- `BuildRecord.kind = "command"` with no `rustc`, and `request_digest` over kind, version, asset
  digest, argv, toolchain and platform key (L8);
- `BuildConfig.command` and `PlatformBuildConfig.command` (§ 1);
- `versions[].build`, `legs.<p>.build.runner` and `legs.<p>.build.toolchain` (code level above),
  which the renderer already reads for any spec with a build;
- the `sbom:` document: the file the script writes to `OCX_MIRROR_BUILD_SBOM`, carried as `bundle-{V}-{slug}.cdx.json` with `sbom_sha256` exactly as cargo's is; the minimal document from the plan asset and the `asset-sha256` sidecar only when the script writes none (L10).

Its test rows are the v1.1 block of § 6. Its first executed cross build is the zstd case.

## § 8 What this spec does not decide

- **Tier 2 (post-process).** Only its seam is named here: the window row above. Archive
  `include:`/`exclude:` (`package::filter_members`) is its precedent; the tier-2 ADR generalises it.
- **Container builds** (`build.requires: ["container"]`), `unshare -n` around the install child, a
  secret for a command build, and a first executed cargo cross build. All are named follow-ups.
  Cross builds themselves are in v1 (L13); the vendor split is rejected (Decision 3).
- **`pipeline test` as one command.** Deferred to owner.
- **A self-activating `prepare`** (parent B3 T3). v1 relies on the renderer or the operator to
  activate the build group.
- **The operator's GitLab, Jenkins or cron files.** § 5 is their documented shape, not a mirror
  output.
- **Build caching.** `Swatinem/rust-cache` keyed on crate + channel + triple is the documented
  upgrade.
- **Phases 2–4:** feature-set variants; the rebuild counter `build.rebuild`; a provenance
  attestation per platform manifest (`ocx package attest --type slsaprovenance1`, the durable
  per-platform `rustc` seat), `cargo auditable` builds, and Cargo's own `-Z sbom` once stable.

## § 9 Open items

- **No open question.** OQ1–OQ3 were ruled by the owner on 2026-12-03 and this spec follows the
  rulings: a build leg may hold a read-only source credential (Decision 3 (iv)); `plan.json` v5
  stays declarative with `versions[].build` and `versions[].sbom_command`, and a job graph is
  rejected on principle; the channel honours the source's toolchain file (C2).
- **Deferred to owner** (cargo record): `pipeline test` in v1; refusing to run on a `CI_JOB_TOKEN` +
  `CI_REGISTRY` target; an authenticated bundle-digest channel. The renderer-contract split was
  decided on 2026-12-03: the parent record owns the generic contract, and the move is done (pass 7).
- **Research gaps**, settled by the rollout rather than by an owner:
  - the tier of GitLab `needs:pipeline:job` and the default `needs` limit (documentation only now);
  - `rustup` on the `ubuntu-24.04-arm` and `windows-11-arm` hosted images;
  - Rosetta on arm64 macOS hosted images;
  - the `cargo_toml` dependency footprint;
  - rustup's precedence between `rust-toolchain.toml` and `rust-toolchain` in one `.crate`;
  - the non-Unix arm of the process-group kill (orphaned grandchildren off Unix);
  - SBOM backfill (`pipeline sign --sbom-dir`) over cargo packages;
  - whether `ocx exec` passes `NETRC` to its child, given that it strips `OCX_AUTH_*` (§ 5.1, § 5.2).

---

## Changelog

| Date | Author | Change |
|------|--------|--------|
| 2026-09-17 | Architect (hex-arch-cargo-20260917) | Initial design spec |
| 2026-11-08 | Architect (hex-architect revision) | Rewritten against the post-split crates and plan.json v5; `MirrorTask.build` seam replaces `Acquire`; `--path` build over the verified `.crate`; rustup in prepare; `--bundles-dir` hand-off; credential classes per job; GitLab, cron and Jenkins renders (§ 5); testability table (§ 6) |
| 2026-11-08 | Architect (hex-architect Round 1 fixes) | `versions[].build` marker replaces `prepare[]`; `Option<CargoBuild>`; fetch/offline split; package-root config skipped + ancestor check; bounded fetch/unpack with entry types, host-gated creds, redirect policy; bins check; `request_sha256`; `mixed` annotations; no build resume; prerequisite test-job fixes; `containers[].toolchain`; single-host reference script with isolation and aggregate status; § 6 extended |
| 2026-12-03 | Architect (revised against ADR pass 6) | Companion to the parent `adr_build_legs.md` too; scope = shared build-leg contract + cargo (v1), command kind as a pointer section (§ 7). `sbom` job, `versions[].sbom_command`, `.cdx.json` and `sbom_sha256`, `sbom.assets` refused (pass 3, 5); S24 child runner and the extended scrub; `Option<BuildStep>`, module `build`, `build:` block, `build.json` `kind`, `sh.ocx.mirror.build.kind` (pass 4); build host `legs.<p>.build.runner` (L13), build-toolchain activation and `requires: ["toolchain"]`, channel resolution with `channel_origin` (pass 6); OQ1–OQ3 removed; § 4 on `SbomHardening` and exact-name downloads; § 5.1/§ 5.3 marked unexecuted; § 5.2 rewritten (host-label check, per-unit fresh homes, build-group activation, SBOM step, clean start); § 6 rebuilt against both Validation sections; ADR anchors copied, others marked not re-checked |
| 2026-12-03 | Builder (record move, ADR pass 7) | Cross-references repointed: the shared contract rules (Decision 2, S2–S4, S6–S9, S12, S15, S17, S20–S24, C3, C4, C6, C9) are homed in `adr_build_legs.md` § Shared build-leg contract; the cargo-only rules stay in `adr_cargo_source_kind.md` |
