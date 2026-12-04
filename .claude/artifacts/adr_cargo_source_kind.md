# ADR: `source.type: cargo` — a builder inside the mirror

<!--
Architecture Decision Record
Filename: artifacts/adr_cargo_source_kind.md
Owner: Architect (hex-architect, run hex-arch-cargo-20260917; revised 2026-11-08)
Handoff to: /hex-plan → /hex-execute
Format: MADR. Companion design: system_design_cargo_source_kind.md
-->

> **Revised 2026-11-08 and 2026-12-03 (still Proposed, never implemented).** Inputs: dossier
> `.agents/discussions/cargo-native-build.md` (ratified 2026-11-08) and
> `research_ci_neutral_build_job_contracts.md`.
>
> **Pass 1, the architect revision.**
> 1. Stale references are fixed. Paths point at the post-split layout (`8be562e`,
>    `crates/crate_map.toml`), and the `plan.json` bump is v4 → v5 (`PLAN_SCHEMA_VERSION`,
>    `src/command/package/pipeline/plan.rs:67`). Claims were rechecked against code: prepare's
>    window runs through `ocx package create` (`45ac783`), `src/http.rs` is gone,
>    `ocx_mirror_spec::bin_scan` holds only the `BinScanMode` enum, and exit 83 is retired
>    (`ced1025`).
> 2. Renderer neutrality is a first-class contract (S15). The fetch-leg vs build-leg axis is named.
> 3. The build runs `cargo install --path` over a `.crate` the mirror itself fetched and
>    digest-verified. The draft's unconditional `--index` is dropped, because it defeats a corporate
>    `[source.crates-io] replace-with`.
> 4. Every build job is one command: `prepare` provisions Rust through `rustup` (S13) and writes
>    the push-ready hand-off layout (`--bundles-dir`, S17).
> 5. Corporate cargo setup is inherited operator environment (S14), and the credential classes are
>    named (S20).
> 6. The transform tiers are named, not designed (S19).
> 7. The Option B interim is withdrawn (owner: it duplicates discovery), and `cargo.toolchain` is
>    renamed `cargo.channel`.
>
> **Pass 2, the Round 1 review panel** (spec, adversarial quality, security, SOTA research, codex).
> 1. **Decision 2 is re-decided after a rescore: A′, a `versions[].build` marker.** The rescore
>    removed the double-counted duplication rows and the unverified GitLab-limit row. It also added
>    a kind-neutral marker (A′) and a derived DAG (B′). `prepare[]` units (C) were derivable from
>    `versions[]` plus `legs`, so they are withdrawn.
> 2. **Decision 3 is re-decided: (iv), fetch then build offline.** The read credential reaches only
>    `cargo fetch`. The build child gets `--offline` and an environment with the token removed. The
>    vendor split (v) is scored and kept as the zero-secret follow-up.
> 3. **Decision 1 totals are corrected** to A 77, B 81, C 62, D 73.
> 4. **The config-isolation claim was false.** `cargo install --path` reads config starting at
>    `$PATH/.cargo/config.toml` and walking ancestors. So `unpack_crate` skips the package-root
>    `.cargo/` and `rust-toolchain*`, and `prepare` refuses (78) a work dir with an ancestor cargo
>    project (S11).
> 5. **Single-host isolation is a stated operator requirement** (S21). The cron reference keeps
>    going after a failed unit.
> 6. **Prepare is bounded.** The `.crate` fetch is shared with plan and capped at 50 MiB, with
>    host-gated credentials and an SSRF floor. Unpacking keeps regular files and directories only.
> 7. **Push is hardened.**
>    - Installed bins are compared with the planned bins.
>    - `build.json` carries a `request_sha256` that push recomputes from the plan.
>    - Index annotations use uniform-or-`mixed` semantics, because ocx merges them with `extend`.
>    - A missing bundles dir under `--plan` counts as zero bundles.
> 8. **Build kinds never resume.** `test.if` and the test loop's first-failure exit are fixed
>    first, for every kind.
> 9. **Smaller changes.**
>    - `legs.<p>.containers[].toolchain` is added to the plan.
>    - G1 is restated, with `pipeline test` deferred to the owner.
>    - `prepare` and `push` refuse unsupported `requires` values.
>    - The `cargo_toml` crate replaces hand-rolled bin inference.
>    - Same-OS cross builds are documented.
>    - YAGNI trims: `Option<CargoBuild>`, a slimmer `build.json`, no `manifest.json` merge, no
>      `cargo.env`.
>    - A missing `rustup` exits 78.
>
> **Pass 3, the drift revision (2026-12-03).** Checked against `origin/main` `e8657d2` and ocx
> `fdeaac62`. Decisions 1, 3 and 4 stand.
> 1. **The pipeline grew an `sbom` job** (`4e755c0`: the `sbom:` key, `pipeline sbom`, SBOM
>    attestation at push). `plan.json` does not signal the job, and `plan-json.md` § Rendering does
>    not describe it. v5 therefore carries a second marker, `versions[].sbom_command`, with a
>    rendering rule (C3). It lands as a prerequisite for every kind.
> 2. **Decision 2 is rescored with a phase-growth criterion.** A′ still leads, 114 to B′'s 105 of
>    140, and the margin fell from 20 to 9. A tripwire was recorded here; pass 6 withdrew it.
> 3. **`sbom:` works for cargo** (S23). `sbom.assets` is refused, the minimal SBOM names the
>    `.crate`, and `sbom.command` runs over the built tree.
> 4. **OQ3's ocx half is closed.** ocx still has no manifest-level annotation, and none is needed:
>    the per-platform seat is a provenance attestation, which `ocx package attest` already carries
>    (phase 4).
> 5. **Shipped mechanisms are adopted.**
>    - `push --plan` already exists.
>    - The workflow hardening is `SbomHardening`.
>    - The scrub list starts from `ocx_env::credential_keys()` and adds the targets of `OCX_AUTH_*`
>      `env://` references.
>    - Build children are killed by process group, the `sbom/command.rs` precedent (S24).
> 6. **Tier 2 is no longer empty.** Archive `include:`/`exclude:` shipped (`package::filter_members`).
>    The tier-3 variables are renamed `OCX_MIRROR_RECIPE_*` to match `OCX_MIRROR_SBOM_*` (pass 4
>    names them `OCX_MIRROR_BUILD_*`).
> 7. **Stale mechanics are fixed:** no Bazel-side lock (rules_rs), the dev-channel address, ocx's
>    `--bin-scan` flag spelling, the uv precedent in Decision 3 (iii), the `http` arm of
>    `Source::Pypi`, and every file:line anchor (44 checked; 40 claims held, 4 are reworded).
> 8. **Not verified in this pass:**
>    - the non-Unix arm of the `sbom/command.rs` group kill;
>    - SBOM backfill (`pipeline sign --sbom-dir`) over cargo packages;
>    - scanner support for `cargo auditable` data (phase 4);
>    - how `download.rs` builds its client;
>    - the final exit code of a missing `uv`;
>    - the `IF_OPEN`/`IF_CLOSE` expansion behind `test.if`.
>
> The companion `system_design_cargo_source_kind.md` is **not** revised by pass 3. Its § 5.1, § 5.2
> and § 6 predate the `sbom` job. The implementation plan revises them before v1 starts, once
> OQ1–OQ3 are ruled.
>
> **Pass 4, the generalisation (2026-12-03).** Owner ruling: generalise, keep cargo first class,
> design the script build now, reach tools through ocx, and share the existing configuration.
> 1. This record is now the **cargo build kind** of [`adr_build_legs.md`](./adr_build_legs.md), the parent record.
> 2. The parent owns the build-step enum, the `build:` block (`timeout_seconds`, `toolchain`), the
>    `command` build kind, tool provisioning (its Decision B3 amends Decision 4 here), and
>    `legs.<p>.build.toolchain`.
> 3. The generic rules written here govern both kinds: Decision 2, C3, C4, C6, C9, S4, S6, S17 and
>    S20–S24. Pass 7 moved them into the parent (below), and the parent's § Ownership says which
>    record is the home of each rule.
> 4. Changes in this file:
>    - `cargo.timeout_seconds` becomes `build.timeout_seconds`;
>    - `Option<CargoBuild>` becomes `Option<BuildStep>`, and module `cargo_build` becomes `build::cargo`;
>    - `build.json` gains `kind`, and the index gains `sh.ocx.mirror.build.kind`;
>    - `cargo.rebuild` becomes `build.rebuild`;
>    - tier 3 points at the parent, and its variables are `OCX_MIRROR_BUILD_*`.
>
> **Pass 5, native SBOM (2026-12-03, owner question).** A cargo spec with `sbom:` and no
> `sbom.command` now gets a dependency SBOM generated on the build leg by `cargo-cyclonedx`
> (S23, C5 step 3). The pass-3 minimal document that named only the `.crate` is withdrawn. Cargo's
> own `-Z sbom` is nightly only today and is the named successor.
>
> **Pass 6, owner rulings (2026-12-03).** No open question remains.
> 1. **Cross builds are possible from v1** (parent record Decision B5, L13). The build host resolves
>    per platform: `platforms.<p>.build.runner`, else `build.runner`, else `platforms.<p>.runner`.
>    The test leg stays on `platforms.<p>.runner`. `plan.json` carries the resolved host as
>    `legs.<p>.build.runner`, and rendering rule 1 builds there (C3). The mirror ships no cross
>    toolchain; `--target` is always passed, and a foreign target's linker and C compiler come from
>    `build.toolchain` or the runner image (S18, C5). The cargo cross path is contract-possible and
>    not yet executed anywhere. `build.requires: ["cross"]` is withdrawn.
> 2. **OQ1 is ruled: a build leg may hold a read-only source credential.** Decision 3 (iv) is
>    chosen. The vendor split (v) moves to the rejected alternatives, and `build.requires: ["vendor"]`
>    is withdrawn. No new hardening is added.
> 3. **OQ2 is ruled: `plan.json` v5 stays declarative.** Decision 2 A′ is chosen; B′ and C are
>    rejected on principle. The pass-3 tripwire is withdrawn: a later phase adds another declarative
>    fact, and renderers own the job mapping.
> 4. **OQ3 is ruled: the Rust channel honours the source's toolchain file.** First match wins:
>    `cargo.channel`, the new `cargo.toolchain_file`, a toolchain file in the fetched `.crate`, then
>    `stable` (C2). The resolved channel and its origin are recorded in `versions[].cargo` (C3).
> 5. The first executed `build.command` proof is zstd, not LLVM (parent record). The companion
>    design revision is now unblocked; this pass does not perform it.
>
> **Pass 7, the record move (2026-12-03).** The sections that govern every build kind moved into
> [`adr_build_legs.md`](./adr_build_legs.md) § Shared build-leg contract: Decision 2, S2, S3, S4,
> S6, S7, S8, S9, S12, S15, S17, S20–S24, C3, C4, C6, C9, and the scrub list, log relay and
> `build.json` record of C5. This record keeps the cargo-only rules and one pointer per moved
> section. A reference to a moved ID elsewhere in this record resolves in the parent, and a
> reference to a kept ID resolves here.

## Metadata

**Status:** Proposed
**Date:** 2026-09-17 (revised 2026-11-08, 2026-12-03)
**Deciders:** Michael Herwig
**GitHub Issue:** N/A
**Parent record:** [`adr_build_legs.md`](./adr_build_legs.md) (generic build legs; this record is its cargo kind)
**Related Design Spec:** [`system_design_cargo_source_kind.md`](./system_design_cargo_source_kind.md)
**Stack Alignment:**
- [x] Decision fits existing stack (Rust 2024 + Tokio) and `.claude/rules/subsystem-mirror.md` conventions
- [x] Deviations named explicitly in *Boundary and convention violations*
**Domain Tags:** pipeline | spec | source | ci | security
**Supersedes:** N/A. This ADR extends `adr_ocx_mirror.md` › Future Adapters, which assumed cargo crates ship binaries upstream; this ADR covers crates that ship none.
**Superseded By:** N/A

### Classification (hex-architect Phase 3, confirmed)

| Axis | Value |
|---|---|
| Tier | xhigh |
| Blast radius | Cross-area changes plus external contracts. Surfaces: the `mirror.yml` spec; the `pipeline plan/prepare/push` CLI; **`plan.json` v5, a documented third-party contract**; `run-summary.json` reason strings. Crates: `ocx_mirror_spec`, `ocx_mirror_source`, `ocx_mirror_pipeline`, `ocx_mirror_http`, `ocx_mirror_error`. Root: `command/package/pipeline/{plan,prepare,push}` and `generate/{ci,templates}`. Docs. |
| Reversibility | **One-way:** <ul><li>the `cargo:` spec block</li><li>`plan.json`'s `versions[].build` with `requires` semantics, `versions[].cargo`, `versions[].sbom_command`, and `legs.<p>.containers[].toolchain` (renderers outside this repo freeze on these)</li><li>`build.json`'s shape and the `--bundles-dir` layout (both documented in `plan-json.md` as the hand-off contract)</li><li>`prepare --platform` and `--bundles-dir`</li><li>`push --plan-sha256`, and `push --plan` becoming mandatory for build kinds (the flag itself shipped in `4e755c0`)</li><li>the `sh.ocx.mirror.*` annotation keys and their `mixed` value on published indexes</li><li>the product claim shift</li><li>pass 4: the parent record's one-way items (`build:`, `OCX_MIRROR_BUILD_*`, `legs.<p>.build.toolchain`, `build.json` `kind`, `sh.ocx.mirror.build.kind`)</li><li>pass 6: `build.runner` and its resolution order, `legs.<p>.build.runner`, `cargo.toolchain_file`, the channel resolution order and `versions[].cargo.channel_origin`</li></ul> **Two-way:** the GitHub render (regenerated by `verify-generated`), the work-dir internals, and `manifest.json` (no production reader; § C4). |
| Novelty | The first source kind that executes a toolchain. The first prepare job with a per-OS runner. The first `plan.json` field a consumer must refuse on unknown values. |
| Security touch | Upstream build-time code (`build.rs`, proc-macros) executes on a runner. That runner may hold `source-read` credentials in its job environment. |

## Context

crates.io is a source registry: it ships `.crate` tarballs and no binaries. Every consumer-facing Rust CLI binary today is built by someone else's CI: cargo-dist in the crate's own repo, Homebrew, conda-forge, nixpkgs, or the cargo-quickinstall farm. No existing source kind can mirror a crate with no upstream binary release. `github_release` and `url_index` need published files (`ocx_mirror_source::resolver`), and `pylock`/`pypi` need wheels.

`source.type: cargo` works in four steps:
1. Discover versions from a sparse index.
2. Fetch the `.crate` and verify it against the index's digest.
3. Fetch dependencies with the operator's cargo configuration.
4. Build offline with `cargo install --path … --locked --offline --target <triple>` on each platform's build host. That host is the platform's own runner unless the spec names another (parent record L13, pass 6).

The resulting `<root>/bin/*` is packaged as that platform's OCX layer. `push` stays the single holder of registry-write credentials.

**Product claim shift (explicit).** Every other kind publishes bytes an upstream produced, and vouches only for transport integrity. A cargo mirror publishes bytes *this pipeline produced* from upstream source. The contract is "immutable once pushed, plus pipeline-claimed provenance": crate, version, `.crate` digest, features, channel, the actual rustc, and the ocx-mirror revision. The output is **not** byte-reproducible (research_cargo_build_supply_chain § Finding 7). Docs and the catalog say "built by", never "mirrored from".

**Renderer neutrality (owner, 2026-11-08).** GitLab instances differ too much for the mirror to render a GitLab pipeline. Another renderer must therefore render the *entire* pipeline, build legs included, from mirror output alone. That renderer might be a GitLab dynamic child pipeline, Jenkins, Buildkite or a cron script.
- `plan.json` is already declared that contract (`docs/reference/plan-json.md`), but it carries only test legs (`legs.<platform>`).
- Prepare is one job per version, on a hard-coded `ubuntu-latest` (`templates/workflow.yml:64-71`).
- The GitHub renderer does not read `legs`. It renders at authoring time, and `leg_parity.rs` pins the parity.
- Cargo is the first kind that needs one prepare per (version × platform), with an environment requirement.
- Since `4e755c0` a spec with `sbom.command` also renders an `sbom` job between prepare and push. `plan.json` carries no signal for it, and `plan-json.md` § Rendering does not mention it (pass 3). The gap exists for every kind, and v5 closes it (C3).

**Settled inputs (not options).** These come from the owner on 2026-09-16/17 and still hold:
- builder-not-mirror;
- the crates.io sparse index is version truth;
- the expected binaries come from the normalized `Cargo.toml`, read *before* building;
- `.crates2.json` is a receipt only;
- features ride `variants:` (phase 2);
- per-platform `prepare`;
- `push` consumes `bundle-{V}-{slug}.tar.xz` unchanged;
- pushed versions are immutable;
- acceptance is one binary-less crate on all six targets via the rendered workflow, **and** via a hand-written non-GitHub job.

"Build legs hold zero secrets" is narrowed by S20 and by the owner ruling of 2026-12-03 (Decision 3).

From the owner on 2026-11-08:
- renderer neutrality;
- the spec states environment needs and the renderer maps them;
- native build per target, with no cross-compilation in v1 (superseded 2026-12-03, pass 6: cross builds are possible from v1 through a separate build host, parent record Decision B5);
- the tier seams are named only (superseded 2026-12-03: tier 3 is designed in the parent record);
- one discovery system: the separate builder repo is dropped.

## Decision Drivers

- **G1, one pasteable command per job.** This is a gate. Every job this change *adds or alters* is one `ocx-mirror` invocation, runnable on GitLab, Jenkins or cron with no GitHub sugar. The test leg is unchanged rendered bash. That is a named gap (violation 11) and an owner decision (§ Deferred to owner); `pipeline test` is the cure. G1 is stated this way because the test leg already violated the AGENTS.md principle before this change.
- **G2, renderer neutrality.** This is a gate: `plan.json` plus `plan-json.md` suffice to render build → test and SBOM → push.
- **G3, one discovery system.** This is a gate: `plan` decides *when*, whatever builds.
- **G4, owner inputs.** This is a gate: cargo-quickinstall is not an upstream.
- **Prepare-window invariant** (`subsystem-mirror.md` › Phase 1). A build tree enters the window exactly where an extracted archive does. That point is the chmod → `authoring-metadata.json` → `ocx package create` → `reject_empty_scan` sequence (`crates/ocx_mirror_pipeline/src/orchestrator.rs:920-1013`).
- **Push is the sole cascade writer and the sole registry-write holder**, wherever the operator gives push its own job or user (S21).
- **Fail closed before spending build minutes.** Lib-only crates, bins filtered to zero and a missing `Cargo.lock` are refused at plan time (65).
- **Cost.** macOS minutes cost 10× and Windows 2× Linux (research_cargo_tooling § Finding 8).
- **YAGNI** (`quality-core.md`). Keep the frozen surface smallest: anything that lands in `plan.json` is a one-way door.

## Industry Context & Research

**Research artifacts:**
- [`research_cargo_competitive_landscape.md`](./research_cargo_competitive_landscape.md)
- [`research_cargo_build_supply_chain.md`](./research_cargo_build_supply_chain.md)
- [`research_cargo_tooling.md`](./research_cargo_tooling.md)
- [`research_cargo_native_build_ci_portability.md`](./research_cargo_native_build_ci_portability.md) (2026-11-02)
- [`research_ci_neutral_build_job_contracts.md`](./research_ci_neutral_build_job_contracts.md) (2026-11-08)
- [`research_slim_llvm_package_size.md`](./research_slim_llvm_package_size.md) (2026-11-08, tier-3 motivation)
- execution baseline: [`research_mirror_per_os_smoke.md`](./research_mirror_per_os_smoke.md)

**Trending approaches:**
- cargo-dist's six-triple `--locked` matrix is the structural analogue. Its `dist-manifest.json` is forge-neutral for artifacts, but its `ci` object is GitHub-only. That object is the anti-pattern to avoid.
- Generator-emits-jobs is the established dynamic shape: GitLab `include: artifact` child pipelines, `buildkite-agent pipeline upload`, nix-eval-jobs JSON lines.
- A secretless build plus a credentialed, digest-verifying push is the SLSA-converged answer to unsandboxed `build.rs`.
- Homebrew builds Rust formulae with `cargo install --locked --root … --path .`. Building from a fetched, verified source tree is the packager norm. `cargo fetch` followed by an `--offline` build is the standard vendoring split (Debian, nixpkgs `cargoDeps`).

**Key insights driving the decision:**
1. A `required-features` gate silently drops a `[[bin]]`. Cargo errors only on zero bins, and only after compiling the dependency tree (rust-lang/cargo#8970, #10289). So the manifest is read first.
2. `Cargo.lock` ships in every `.crate` since Cargo 1.84, and in bin crates since 1.37. So `--locked` is a hard floor.
3. Every proxy, CA and registry-mirror knob cargo has is env or `$CARGO_HOME/config.toml` (research_cargo_native_build_ci_portability). A registry `cargo install <crate>` ignores project-local config. **`cargo install --path P` does not**: discovery starts at `P/.cargo/config.toml` and walks every ancestor ([cargo-install › configuration discovery](https://doc.rust-lang.org/cargo/commands/cargo-install.html#configuration-discovery)). Parity with a registry install therefore needs the package-root `.cargo/` removed and a work dir with no ancestor cargo project (S11).
4. **`--index` and `replace-with` conflict.** An explicit `--index` names a registry source that `[source.crates-io] replace-with` does not redirect. Behind a firewall the draft's unconditional `--index` would dial crates.io and fail. Building `--path` leaves cargo's default registry, and therefore the operator's replacement, in charge of dependencies.
5. Self-managed GitLab has no hosted macOS or Windows runners: operators register their own. A native build per target would exclude platforms an operator has no build runner for. Since pass 6 the build no longer needs a native runner: a separate build host can cross-build (parent record L13). The test still does, because `ocx package test` runs the binary, so a platform without a native test runner stays out of reach.
6. CI-neutral contracts converge on a flat job list with explicit edges. They fail loudly on unknown kinds or credential classes (research_ci_neutral_build_job_contracts). This ADR adopts the fail-loud valve. It does not adopt a job list: the jobs are derivable from `versions[]` and `legs`, so a list would freeze a second copy of them (Decision 2).
7. Hosted runners carry more than a clean consumer machine: the VC++ redistributable, Homebrew dylibs, glibc 2.39. A native build can go green on its own test leg and fail on a user's machine. cargo-dist defaults `msvc-crt-static = true` for this reason (S18).

## Considered Options

### Decision 1 — where the builder lives

| Option | Summary |
|---|---|
| **A** In-repo `Source::Cargo` plus per-platform `prepare` (chosen) | `plan` reads the index and pre-reads the `.crate`. `prepare --platform P` builds on the leg's runner and feeds the tree into the existing window. `push --plan` checks completeness and build records. |
| B Sibling cargo-dist repo publishing GitHub Releases | No mirror change; the build is a GitHub workflow elsewhere. |
| C `local` source, with the rendered template running the build | Smallest Rust diff; the build logic lives in rendered bash. |
| D cargo-quickinstall as an upstream | No build minutes. |

Gates come first. Rows below the gates score each option 1–5. Gate rows are shown, not scored.

| Criterion (w) | A | B | C | D |
|---|---|---|---|---|
| G1 one command per added job | pass | **fail** (the build is a GitHub workflow) | **fail** (the build is template bash) | pass |
| G2 renderer neutrality | pass | **fail** | **fail** (the recipe is absent from mirror output) | pass |
| G3 one discovery system | pass | **fail** (second spec, second discovery; owner 2026-11-08) | pass | pass |
| G4 owner inputs | pass | pass | pass | **fail** |
| Security posture (5) | 4 | 4 | 3 | 1 |
| Invariant reuse (4) | 5 | 5 | 3 | 5 |
| Operator UX: fail-closed, per-platform red (4) | 4 | 2 | 2 | 2 |
| Implementation cost (3) | 2 | 4 | 4 | 5 |
| Blast radius on existing kinds (3) | 3 | 5 | 3 | 5 |
| Build-minute cost (2) | 3 | 3 | 3 | 5 |
| **Weighted (/105)** | **77** | 81 | 62 | 73 |

**Margin statement.** Only B outscores A, at 81 to 77. B wins on implementation cost and blast radius, and it fails G1–G3. D (73) and C (62) score below A and also fail gates. A is the only option that passes every gate.

### Moved: Decision 2, how `plan.json` describes build work (S15)

Decision 2 (a kind-neutral `versions[].build` marker, option A′, ruled by the owner on 2026-12-03) governs every build kind and moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract).

### Decision 3 — credentials on a build leg (S20)

Scores are 1–5.

| Option | Corporate remotes usable (5) | Read-token exposure to upstream code (5) | Operator burden (3) | Implementation cost (2) | Weighted (/75) |
|---|---|---|---|---|---|
| (i) Zero-secret build legs, anonymous cargo remotes only | 1 | 5 | 4 | 5 | 52 |
| (ii) `source-read` in the job env, visible to every child | 5 | 2 | 5 | 5 | 60 |
| (iii) The mirror injects host-keyed creds into cargo (`OCX_AUTH_*` → `CARGO_REGISTRIES_*`, modelled on what `lock_derive` does for uv: `OCX_AUTH_*` → `UV_INDEX_<NAME>_USERNAME`/`_PASSWORD`, `crates/ocx_mirror_pipeline/src/lock_derive.rs:306-319`) | 5 | 1 | 5 | 3 | 51 |
| **(iv) Fetch, then build offline.** `cargo fetch --locked` runs with the operator's read credential, and cargo verifies every dependency checksum against `Cargo.lock` before any upstream code runs. Then `cargo install --path … --locked --offline` runs with registry tokens and providers scrubbed from its env. | 5 | 3 | 5 | 4 | **63** |
| (v) Vendor split (rejected, pass 6). A separate fetch job per version runs `cargo vendor --locked` with the credential. Build legs receive the vendor tree as an artifact and build `--offline` with zero secrets. | 5 | 5 | 3 | 1 | 61 |

**Chosen: (iv), ruled by the owner on 2026-12-03** (the former OQ1; § Security). Each alternative fails as follows:
- **(iii)** hands a credential to the code under build. `lock_derive` runs `uv` at plan time on trusted input, and nothing there executes upstream code.
- **(i)** excludes the operators the corporate requirement exists for.
- **(ii)** puts the token in the environment every malicious crate dumps first.
- **(iv)** removes the token from the build child's env, which is the commodity-malware path. It does **not** remove it from same-user code, because the job env still holds it. Upstream code can read `/proc/<ppid>/environ`, a `credentials.toml`, a credential-provider socket, or, on GitHub-hosted runners with passwordless sudo, the runner's memory.
- **(v)** closes that residual. It costs a new job type in `plan.json` and every renderer, plus a per-version vendor artifact (size unmeasured). It is rejected, not deferred: the owner accepted the (iv) residual ("don't get paranoid here"), and a job type in `plan.json` is the job graph Decision 2 rules out. `build.requires: ["vendor"]` is withdrawn with it.

`--offline` does not stop `build.rs` opening sockets: cargo has no network isolation. Linux `unshare -n` around the install child is a later seam.

**What a leaked read token costs.** Read access to whatever the token can read on the operator's Artifactory or Nexus. That usually means private internal crates, meaning proprietary source, and often other repositories the same token is scoped to. Docs tell operators to issue a token scoped read-only to the cargo remote, and to supply it as an env variable rather than a `credentials.toml`, so that the scrub applies.

### Decision 4 — what a build leg declares about its environment (S16)

The owner settled this on 2026-11-08 ("spec states needs, renderer maps"). The table records the verdict and is not scored.

| Option | Verdict |
|---|---|
| **Runner label set only (`platforms.<p>.runner`, reused).** `prepare` provisions the Rust channel via `rustup`. Native build deps (C compiler, linker, `openssl` headers, `protoc`, `cmake`, `musl-tools`) come from the runner image. | **Chosen.** The mirror models no runner pool, image or forge. It checks the one requirement it can check: `rustup` on `PATH`. Pass 4 adds an optional ocx project group on top (parent record B3). Pass 6 lets the build run on its own label set, resolved from `build.runner` with `platforms.<p>.runner` as the default (parent record L13); the label set stays the only thing the mirror says about the host. |
| Build container image per platform (`containers:`-style) | Follow-up, behind `build.requires: ["container"]`. `containers:` today means *test* images (libc proof); overloading it would let a test-matrix edit change the build. |
| ocx-provisioned toolchains (the spec names ocx packages for rustup, cmake, protoc) | Rejected for v1. It depends on packages that do not exist for all six targets, and it puts build-environment modelling into the spec. **Amended in pass 4:** the spec may name an ocx *project group* for the build leg (`build.toolchain`, parent record B3). It names no packages, and `rustup` itself still comes from the runner image, because the fleet mirrors no rustup package. |

## Decision Outcome

**Chosen:** Decision 1 A, Decision 2 A′ (`versions[].build`; ruled 2026-12-03), Decision 3 (iv) (ruled 2026-12-03), Decision 4 runner-only (amended in pass 4 by the parent record's B3, an optional ocx project group, and in pass 6 by its B5, a separate build host). Pass 3 adds `versions[].sbom_command` under Decision 2.

**Rationale.**
- A is the only builder location that passes all four gates.
- A′ adds the one missing fact, that an entry builds per platform, as kind-neutral data, and tier-3 recipes reuse it unchanged. Pass 3 adds a second fact the same way: that an entry needs an SBOM job (`versions[].sbom_command`). Every existing rule and fact in `plan.json` stays single-sourced, and renderers get a fail-loud valve.
- The `--path` build over a mirror-verified `.crate` makes "planned = built" a property of the bytes. The fetch/offline split keeps the operator's cargo config in charge of dependencies, which is the whole corporate story. It also keeps the read credential away from the build child.

### Sub-decisions

| # | Decision | Chosen | Rejected | Why |
|---|---|---|---|---|
| S1 | Code location | <ul><li>`ocx_mirror_source::cargo`: sparse-index client, `fetch_crate`, `scan_crate`/`unpack_crate`, feature closure, and the grammar newtypes `CrateName`/`BinName`/`CargoFeature`/`RustChannel`; local `thiserror` enum, no spec types (E1)</li><li>`ocx_mirror_spec::cargo_config` (`CargoConfig`)</li><li>`ocx_mirror_spec::platform_keys::rust_target_triple`</li><li>`ocx_mirror_pipeline::build::cargo` (the cargo arm). The child runner, scrub, relay, request digest and `build.json` writer are shared in `ocx_mirror_pipeline::build` (parent record L1)</li><li>root `plan/cargo.rs` (the entry function)</li><li>`ocx_mirror_error::cargo::classify_error`</li></ul> | a `crates/ocx_cargo` sibling | No second consumer (crate-placement › Promotion trigger). Every edge is allowed by `crates/crate_map.toml:10-18`: spec→source, pipeline→source/spec, root→all. |
| (moved) | S2 `MirrorTask` seam | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S3 Plan carrier | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S4 `prepare --platform` | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| S5 | Feature-set variants | **Phase 2.** v1 has top-level `cargo.features`/`no_default_features`/`bins` only, and `variants:` is refused for cargo. The phase-2 shape: `VariantSpec.assets` becomes an `Option`, `features/no_default_features/bins` are added, and validation in `validate_variants` (`crates/ocx_mirror_spec/src/lib.rs:665`) becomes source-aware. The three `EffectiveVariant.assets` callers (`plan.rs:417-421`, `sync.rs:94-97`, `prepare.rs:838-841`) unwrap under that validation guarantee. | a separate `cargo.variants:` list | It shares the name, default and tag-prefix rules. The tag grammar `<name>-<version>` is decided now. |
| (moved) | S6 Test phase | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S7 Rebuild policy | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S8 Provenance | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S9 Other commands | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| S10 | `--locked` | Always, with no knob. A `.crate` without `Cargo.lock` → 65, remedy "raise `versions.min`". | `locked: false` | the lock pins the transitive set that executes on the leg |
| S11 | Planned = built, registry parity | The mirror fetches the `.crate` from `assets[].url` and verifies `assets[].digest` before unpacking. `cargo install --path=<source>/<crate>-<vers>` builds exactly those bytes. There is no `--index` on argv: dependencies come from the packaged `Cargo.lock`, through cargo's default registry and the operator's `replace-with`. **Parity with `cargo install <crate>`:** <ul><li>`unpack_crate` skips the package-root `.cargo/` and `rust-toolchain`/`rust-toolchain.toml`, with a warning naming them. This reproduces registry semantics, where package-local config is never read. One deliberate departure (pass 6, owner): the *channel* a packaged toolchain file names is read at plan time and used when the spec sets none (C2 § Channel resolution). The file itself is still not unpacked, and the build always runs `+<channel>`.</li><li>Refusing such crates instead would reject packages every user installs fine.</li><li>`prepare` refuses (78) when an ancestor of the source dir holds a `Cargo.toml`, `.cargo/config.toml` or `.cargo/config`, other than `$CARGO_HOME`'s own. An ancestor workspace breaks the build, and an ancestor config silently changes it.</li></ul> | `--index <source.index>` plus a post-build hash of `$CARGO_HOME/registry/cache/*` (draft: dials crates.io past `replace-with`) | The verify runs *before* any upstream code. Registry parity is enforced, not assumed. |
| (moved) | S12 Child environment | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| S13 | Toolchain provisioning | `prepare` runs `rustup toolchain install <channel> --profile minimal --target <triple> --no-self-update` itself, and `rustup` on `PATH` is the build leg's one checked requirement (missing → 78). <ul><li>**Trust model:** rustup fetches the channel manifest from `RUSTUP_DIST_SERVER` (default `static.rust-lang.org`) over TLS and checks every component against the manifest's sha256. Signatures are not enforced, so the dist server the operator configures is the trust root.</li><li>**Side effect:** the install persists in `RUSTUP_HOME` (default `~/.rustup`), shared by every rustup user of the host. Parallel installs of one toolchain on a shared host are not relied on (S21).</li></ul> | a rendered toolchain step | keeps the build job one command on every CI; idempotent on a cron box; `RUSTUP_DIST_SERVER` (inherited) covers corporate rustup mirrors |
| S14 | Corporate cargo setup | Inherited operator environment, never spec data: <ul><li>`$CARGO_HOME/config.toml`: `[source.crates-io] replace-with`, `[http] proxy/cainfo`</li><li>env: `CARGO_HTTP_PROXY`, `HTTPS_PROXY`, `CARGO_HTTP_CAINFO`, `CARGO_REGISTRIES_<NAME>_TOKEN`, `RUSTUP_DIST_SERVER`</li></ul> The mirror's own fetches (index, `.crate`) use its existing story: `HTTPS_PROXY`, `OCX_EXTRA_CA_CERTS`, `OCX_AUTH_<slug>_*` and netrc (host-gated, C2), `source.index`, and `source.url_rewrite` / `OCX_MIRROR_URL_REWRITE`. **`OCX_EXTRA_CA_CERTS` is not translated into `CARGO_HTTP_CAINFO`.** The former *adds* roots; the latter *replaces* cargo's trust store, so a translation would break every host the corporate CA does not sign. Docs page: `docs/corporate-cargo.md` (how-to). | a spec `cargo:` proxy/mirror block; CA pass-through | "runners, proxies, auth are not ours to model" (AGENTS.md) |
| (moved) | S15 `plan.json` build work | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| S16 | Build environment | Decision 4: runner label set, plus the optional build toolchain of the parent record's B3 (pass 4), on the build host of the parent record's L13 (pass 6) | build image, ocx toolchains | matrix above |
| (moved) | S17 Hand-off layout | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| S18 | Target and build host (rewritten in pass 6) | <ul><li>The triple comes from the platform key (C8), and `--target` is always passed. There is no host check.</li><li>The build runs on the platform's build host (parent record L13: `platforms.<p>.build.runner`, else `build.runner`, else `platforms.<p>.runner`). The test always runs on `platforms.<p>.runner`. The two may differ per platform in any mixture.</li><li>**Same-OS cross needs nothing new.** `+libc.musl` on a same-arch glibc host works, and `darwin/amd64` built on an arm64 macOS host is the answer to `macos-15-intel` retiring 2027-08. Rosetta for that platform's test leg on hosted images is unverified.</li><li>**A cross-OS or cross-arch build needs the environment to supply a linker for the target**, and a C compiler and archiver for crates with C dependencies. Cargo reads the linker from `CARGO_TARGET_<TRIPLE>_LINKER` or `[target.<triple>] linker` in `$CARGO_HOME/config.toml`, and the `cc` crate reads `CC_<triple>` and `AR_<triple>`. The mirror sets none of them and ships no cross toolchain. They come from `build.toolchain` (an ocx group, parent record B3) or the runner image. The scrub leaves them intact (C5). `rustup` installs the target's standard library on any host (`--target <triple>`, C5 step 1).</li><li>The cargo cross path is **contract-possible and not yet executed anywhere.** The first executed cross build is the command kind's zstd case (parent record, v1.1). An msvc target built off Windows needs a Windows SDK and an msvc-compatible linker on the build host; no such toolchain is named here.</li><li>`*-pc-windows-msvc` builds use a static CRT (cargo-dist default), appended append-aware (C5).</li><li>Darwin targets set `MACOSX_DEPLOYMENT_TARGET` unless the operator did (C5), on any build host.</li></ul> | one runner for build and test (passes 1–5); cross-OS behind `build.requires: ["cross"]` (withdrawn in pass 6); a cross toolchain built into the mirror | Owner ruling of 2026-12-03 (parent record Decision B5). The build host is plain data in `plan.json`, so it needs no must-understand value (parent record BC3). |
| S19 | Tier names and seams | Tier 1 **source kind**: the ecosystem package manager is the recipe (cargo; pypi already). Tier 2 **post-process**: data-declared tree operations for any source. One exists since 2026-11-15, for archives only: `asset_type` `include:`/`exclude:`. Tier 3 **recipe**: an operator-owned build script, designed in pass 4 as the `command` build kind of the parent record. There are two leg classes: **fetch legs** (entries without `build`) and **build legs** (entries with `build`). See § Transform tiers. | "transform" (owner disliked), `patch` (taken by `pipeline patch`), `dist` (taken by `ocx-mirror dist`) | "post-process" says *when* it runs; "recipe" says *who owns* it |
| (moved) | S20 Credential classes | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S21 Single-host renders | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S22 Build-kind resume | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S23 SBOM for cargo (pass 3) | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |
| (moved) | S24 Child process control (pass 3) | Moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract) | | |

### Transform tiers and leg classes (S19 — seams only)

```
prepare_task window (one (version, platform) task; orchestrator.rs:784)
  ├─ fetch kinds : download (I/O permit) → verify → extract → content/          [github_release, url_index]
  └─ build kinds : cargo::fetch_crate → verify (digest required) → cargo::unpack_crate → source/
                   → build::cargo (rustup → rustc -V → cargo fetch → cargo install --offline) → content/
                   → bins check → receipts deleted                            [tier 1: cargo · tier 3: command (adr_build_legs.md)]
  ┄ tier 2 POST-PROCESS seam ┄ (content/ → content/; one archive-only op exists: include/exclude; own ADR)
  → chmod declared (:945-963) → authoring-metadata.json (:965-967) → ocx package create (:968-986)
  → reject_empty_scan (:988-992) → sidecar rename (:993-1001) → drop trees (:1010)
env kinds (pylock/pypi) keep their parallel path (ocx_mirror_pipeline::python_prepare): tier 1 already
```

| Axis | Fetch leg | Build leg |
|---|---|---|
| `plan.json` | `versions[]` entry without `build` | entry with `build` |
| Runs on | any host with `ocx-mirror` + `ocx` | a runner carrying all of `legs[p].build.runner` (pass 6), plus `rustup` and the tools to build for the target on that host |
| Granularity | one per version | one per (version × platform) |
| Who | github_release, url_index, pypi, pylock; any tier-2 post-process | cargo (tier 1), recipes (tier 3) |

- **Tier 3 is designed (pass 4).** It is the `command` build kind of [`adr_build_legs.md`](./adr_build_legs.md): a `build.command` argv on an archive source, run through the S24 helper, with the `OCX_MIRROR_BUILD_*` contract (BC2 there). A non-zero exit or an empty output tree fails closed. Its plan entries carry `build` exactly like cargo, so `plan.json` does not change. `MirrorTask.build` is an enum from the start (S2). The motivating large case is a slim LLVM prefix, measured only if and when someone writes its spec (research_slim_llvm_package_size); archive `include:` makes the subset variant measurable today without new code. The first executed proof of tier 3 is zstd (parent record, pass 6).
- **Tier 2 (named; own ADR).** Post-process covers file subset, strip, and RPATH/install_name/DLL bundling. It runs on every leg class between content and chmod, so the window still sees the final tree. Precedents: `strip_components_config.rs`, create's bin scan, and since 2026-11-15 `package::filter_members` (`crates/ocx_mirror_pipeline/src/package.rs:62`), the archive `include:`/`exclude:` pass. That pass already runs over the extracted tree, after `strip_components` and before the chmod, which is this seam. It is private, and its messages say "archive member". The tier-2 ADR generalises it instead of adding a second file-subset mechanism.

### Quantified Impact (v1)

| Metric | Archive kind | Cargo kind | Notes |
|---|---|---|---|
| Prepare wall time per version | ~1 min, one job | the slowest of six legs: 2–15 min, plus 0.5–1.5 min of `rustup` install, plus `cargo fetch` | legs run in parallel; `versions.new_per_run` bounds fan-out; no resume (S22) |
| Runner cost per version (private repo, 2026 rates) | ≈ $0.02 | ≈ $0.8 (build $0.65 + test $0.16) | macOS dominates; public repos free |
| 20-version backfill | ≈ $0.4 | ≈ $16 | docs recommend `versions.min` + `new_per_run: 2` |
| Plan-time cost | tags + one crawl | plus `config.json`, one index file and one `.crate` (0.1–2 MB typical, ≤ 50 MiB cap) per **new** version | |
| Existing golden renders | — | byte-identical **after** the two prerequisite `fix:` commits (S6), which regenerate every golden in their own commit; three new goldens, `tests/golden/mirror-cargo.txt`, `mirror-cargo-sbom-command.txt` and `mirror-cargo-build-runner.txt` (pass 6) | the renderer branches on "the spec has a build" only |
| Direct dependencies | — | `tar`, `flate2` copied exactly from ocx `[workspace.dependencies]` (`external/ocx/Cargo.toml:215-216`); `semver` mirror-owned (no ocx row; `1.0.28` already in `Cargo.lock`); `cargo_toml` mirror-owned and new to the lock (footprint to confirm with `cargo tree` at implementation); `toml` already a row | § Existing crates considered |

## Technical Details — component contracts (v1)

Every rule below is phrased so a test can be written against it without reading the code. The design spec § 6 maps each rule to a test seam.

### C1 `mirror.yml` surface

```yaml
name: cargo-nextest
target: { registry: ocx.sh, repository: cargo-nextest }
source:
  type: cargo
  crate: cargo-nextest            # optional, default: name
  index: https://index.crates.io  # optional; sparse index base
  url_rewrite: { from: …, to: … } # optional, existing shape: rewrites the .crate download host only
cargo:                            # optional for cargo; refused (65) for every other kind
  channel: "1.89.0"               # optional; resolution order in C2 (pass 6)
  # toolchain_file: rust-toolchain.toml   # optional, pass 6; mutually exclusive with channel
  features: [default-no-update]   # default []
  no_default_features: false      # default false
  bins: [cargo-nextest]           # optional subset; absent = every expected bin
build:                            # optional; shared with every build kind (adr_build_legs.md BC1)
  timeout_seconds: 3600           # default 3600
  toolchain: { project: ocx.toml, groups: [build] }   # optional
  # runner: ubuntu-24.04          # optional build host, pass 6 (adr_build_legs.md L13)
platforms:                        # unchanged schema; required for cargo; `runner` is the test host
  linux/amd64:   { runner: ubuntu-24.04 }
  darwin/arm64:  { runner: macos-15 }
  windows/amd64: { runner: windows-2025, shell: pwsh }
tests: [{ name: version, command: cargo-nextest --version }]
```

| Field | Rule (violation → `SpecInvalid` 65 unless noted) |
|---|---|
| `source.crate` | Matches `^[A-Za-z][A-Za-z0-9_-]{0,63}$`. Not a Windows device name: `con`, `prn`, `aux`, `nul`, `com1`–`com9`, `lpt1`–`lpt9`, case-insensitive. The grammar is owned by `ocx_mirror_source::cargo::CrateName`. |
| `source.index` | Parses as a URL with scheme `https`, and no userinfo, query or fragment (the no-userinfo refusal follows the `Source::Pypi` arm, `crates/ocx_mirror_spec/src/source.rs:441`; unlike that arm, which also takes `http`, cargo takes `https` only). A `sparse+` prefix or a git index URL is refused. |
| `source.url_rewrite` | Accepted (existing `UrlRewrite::check` rules). |
| `cargo.channel` | Matches `^(stable\|beta\|nightly(-\d{4}-\d{2}-\d{2})?\|\d+\.\d+(\.\d+)?)$`; no host-qualified toolchain names (`RustChannel`). Mutually exclusive with `cargo.toolchain_file`: both set → 65. |
| `cargo.toolchain_file` | Pass 6. A path relative to the spec directory, to an operator-owned file in `rust-toolchain.toml` format. It must stay inside the spec directory, exist, parse as TOML and carry `[toolchain] channel` matching the `RustChannel` grammar; a `[toolchain] path` (a custom toolchain) is refused. Every violation → 65 at spec load. Only `channel` is taken; `targets`, `components` and `profile` are ignored, because the target comes from the platform key. |
| `cargo.features[]` | Matches `^[A-Za-z0-9_][A-Za-z0-9_+.-]{0,63}(/[A-Za-z0-9_][A-Za-z0-9_+.-]{0,63})?$` (`CargoFeature`). Existence is checked at plan (C2). |
| `cargo.bins[]` | `BinName`: matches `^[A-Za-z0-9_][A-Za-z0-9_-]{0,63}$`, and is not a Windows device name (the `CrateName` list). Non-empty when present; no duplicates. |
| `build.timeout_seconds`, `build.toolchain`, `build.runner` | Owned by the parent record's BC1 (pass 4; `runner` since pass 6). `cargo.timeout_seconds` does not exist, and `build.command` is refused for cargo. |
| `cargo` on any other kind | Refused; the message names `cargo:` and the source type. |
| Fields refused for cargo | `assets`, `asset_type`, `variants`, `wheels`, `wheel_scope`, `python`, `verify`, `bin_scan`, `sbom.assets` (S23). Each message names the field and the reason. |
| `platforms` for cargo | Required; every key maps through C8. |
| `tests` for cargo | Every platform's effective list (`platforms.<k>.tests`, else top-level) is non-empty **at load**, not only under `generate ci`. A built artifact nobody has run gets no green from an empty JUnit (`push/verdict.rs:101` passes a zero-testcase suite). |
| `annotations` (every kind) | A key starting `sh.ocx.mirror.` is refused. |
| `metadata` | Optional. When absent, the mirror synthesizes it (C5 step 7). |
| `libc_lint`, `build_timestamp`, `versions`, `cascade`, `concurrency`, `sign`, `announce`, `catalog`, `notify`, `sbom` (without `assets`, S23) | As for archive kinds. |

Every v1 field is a literal. A field that ever has to be computed widens to `ValueSource`, the one computed-value shape. It never gains a `_from` sibling or a flag. There is no `cargo.env` in v1, because no v1 requirement needs one.

Fixtures: one file per rule under `tests/fixtures/invalid/cargo_*.yml`, following the `# expect:` convention of `tests/spec_validation.rs`.

### C2 `ocx_mirror_source::cargo` — discovery, fetch, scan, unpack

```rust
pub struct CrateName(String);    // constructed only through the C1 grammars; Display is the only way out.
pub struct BinName(String);      // This module owns every C1 cargo grammar, and spec validation calls
pub struct CargoFeature(String); // into it (the crate-placement convention).
pub struct RustChannel(String);
pub async fn list_versions(client: &reqwest::Client, index: &Url, name: &CrateName)
    -> Result<Vec<VersionInfo>, CargoSourceError>;
pub async fn fetch_crate(client: &reqwest::Client, url: &Url, trusted_hosts: &TrustedHosts)
    -> Result<bytes::Bytes, CargoSourceError>;            // plan pre-read AND prepare: one function
pub fn scan_crate(crate_bytes: &[u8], name: &CrateName, version: &semver::Version)
    -> Result<CrateManifest, CargoSourceError>;            // sync; callers wrap in spawn_blocking
pub fn unpack_crate(crate_bytes: &[u8], name: &CrateName, version: &semver::Version, dest: &Path)
    -> Result<UnpackReport, CargoSourceError>;             // same reader and bounds as scan_crate
pub fn expected_bins(manifest: &CrateManifest, index_features: &BTreeMap<String, Vec<String>>,
    features: &[CargoFeature], no_default_features: bool) -> Result<Vec<BinName>, CargoSourceError>;
```

**Clients and hosts.** Trusted hosts are the `source.index` host and, when set, the `url_rewrite.to` host. These are operator-authored, and private addresses are allowed for them.
- `config.json` and the index file go through the SSRF-floored client (`ocx_mirror_http`, S1 move) with `redirect::Policy::none()`. A redirect → 69, naming the `Location` host. These requests carry the index host's credentials (`ocx_mirror_http::auth`).
- The `.crate` goes through the same floored client, with redirects re-validated:
  - `https` only, at most 5 hops;
  - every hop resolves through the `GuardedResolver`, and a non-trusted hop host must be public;
  - credentials are attached **only** when the request host is a trusted host. A rendered `dl` on any other host is fetched anonymously, with no `OCX_AUTH_*` and no netrc rung, and no credential follows a redirect off the host it was attached for.
- Every body is read through `ocx_mirror_http::read_capped`: 8 MiB for `config.json` and the index file, 50 MiB for the `.crate`. Nothing is written unless the read completed.
- Every request has a 30 s timeout.

**Discovery.**
1. `GET {index}/config.json` comes first. It must parse, and `dl` must be present (else 65). `auth-required` is honoured by the host-gated auth.
2. `GET {index}/{prefix}/{lowercase name}`, with the prefix rule `1/`, `2/`, `3/<c>/`, `<ab>/<cd>/`. The client is `ocx_mirror_http::client()`, following the `pypi::list_versions` precedent (`crates/ocx_mirror_source/src/pypi.rs:109`).
3. Lines are parsed **fail-closed**. Every line must be one JSON object (`serde_json` into a local struct, ignoring unknown fields); an unparseable line aborts the listing with 65. The line's `name` must equal the crate's case-insensitively (else 65). `vers` must be a `semver::Version` (else 65). `cksum` must be 64 lowercase hex characters (else 65). A `vers` that appears twice aborts with 65. `features2` is merged into `features`. Yanked lines are dropped.
4. The `dl` template is rendered per version by substituting `{crate}`, `{version}`, `{prefix}`, `{lowerprefix}` and `{sha256-checksum}`. With no marker, `/{crate}/{version}/download` is appended. The result must be `https` with no userinfo, else 65.
5. Each `VersionInfo` carries one asset, `<crate>-<vers>.crate`, pointing at that URL, with digest `sha256:<cksum>` and `is_prerelease = !vers.pre.is_empty()`. The `cksum` comes from the index. It proves transport integrity against the index's claim, and nothing about the index's honesty.
6. Classification:
   - the crate's index file 404 → `NotFound` → 65;
   - `config.json` 404 → 65 ("not a sparse index");
   - connect failure, 5xx, 401/403, timeout, or a body over its cap → 69.

**Scan** (plan and `check`, per **new** version, in-process; never `cargo metadata`, § Existing crates considered) and **unpack** (prepare) share one reader and every bound:
- The gzip stream decompresses to at most 1 GiB, and the tar holds at most 100 000 entries.
- Every entry path starts `<crate>-<vers>/`, with no `..` component and no absolute or prefix path.
- Entry types are **regular files and directories only**. A symlink, hardlink, character or block device, FIFO, PAX global header or GNU sparse entry → 65.
- There is exactly one `<crate>-<vers>/Cargo.toml`, of at most 1 MiB, and it parses as TOML (else 65).
- `unpack_crate` does not write the package-root `.cargo/` or `rust-toolchain`/`rust-toolchain.toml` (S11). It reports them so `prepare` can warn by name.
- `scan_crate` reads the package-root `rust-toolchain.toml` or legacy `rust-toolchain` when present (pass 6), under the 1 MiB bound of `Cargo.toml`, for the channel resolution below. A legacy `rust-toolchain` is either TOML or a single channel line.
- Every violation → 65.

**Channel resolution** (pass 6, owner ruling of 2026-12-03; the former OQ3). The channel is resolved at plan time, because rendering rule 7 and C5 step 1 install it. First match wins:
1. `cargo.channel` in the spec. Origin `spec`.
2. `cargo.toolchain_file` in the spec (C1). Origin `toolchain_file`.
3. A toolchain file in the fetched `.crate`, found by `scan_crate` at the package root. "Adhere to what the repository defines." Origin `source`.
4. `stable`. Origin `default`.

Only the channel is taken from a toolchain file; `targets`, `components` and `profile` are ignored. A source toolchain file that does not parse, names no channel, names a `path` toolchain or a channel outside the `RustChannel` grammar (a host-qualified name, for example) is refused with `CargoError` 65, before any build, like every other C2 refusal. When the `.crate` holds both files, the mirror follows rustup's own precedence between them (which file rustup prefers is unverified; the implementation pins it with a test). A crates.io `.crate` holds the package directory only, so a toolchain file at a workspace root is often absent from it (how often is unverified). Step 3 therefore mostly helps single-crate repositories. Prepare without `--plan` resolves through the same entry function; push takes the resolved channel from the plan and re-validates its grammar (C3). The actual `rustc -V` is still recorded per leg and annotated as the value or `mixed` (C5, C6).

**Manifest.** `cargo_toml::Manifest`, completed with `complete_from_abstract_filesystem` over the scanned entry list, yields the `[[bin]]` targets, implicit and explicit, with their `required-features`, plus `package.rust-version` and the presence of `<crate>-<vers>/Cargo.lock`. Each bin name must parse as a `BinName` (else 65).

**`expected_bins`.** The enabled set is the closure over the index `features` map, starting from `default` (unless `no_default_features`) ∪ `features`. `dep:x` enables no feature. `x/y` counts as enabled when requested or reached. A bin is expected iff its `required-features` ⊆ enabled.

**Refusals** (all 65, before any build):
- a requested feature absent from the map that is not of `x/y` form;
- zero bins;
- an empty expected set;
- a `cargo.bins` entry outside the expected set;
- `Cargo.lock` absent;
- `rust-version` above the resolved channel, when that channel is a version;
- a source toolchain file the channel resolution refuses (above).

### Moved: the `plan.json` v5 contract (C3)

C3 (the renderer contract: the field table, rendering rules 1–9 and the evolution rules) moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract). Cargo's part of it stays here.

| Field | Since | Contract |
|---|---|---|
| `versions[].cargo` | 5 | Present iff `source.type: cargo`. Fields: `crate`; `version` (the crate version, equal to `source_version`); `index` (resolved, default included); `channel` (the resolved channel, C2 § Channel resolution); `channel_origin` (pass 6: `spec`, `toolchain_file`, `source` or `default`); `features` (sorted, deduped); `no_default_features`; `bins` (the expected set, sorted). Informational for renderers. `prepare` and `push` re-validate every field with the C1/C2 grammars, because the plan crossed an artifact store. |
| `versions[].assets[]` (cargo) | 2 | One per `platforms` element, all naming the same `.crate` URL and `digest`. |

**Rendering rule 7, the cargo part.** Every job needs `ocx-mirror` and `ocx`. A cargo build-leg job also needs `rustup` on `PATH` and the tools that build and link for the target triple on the build host: native tools when host and target agree, a cross toolchain otherwise (S18). It installs `versions[].cargo.channel`. The shared rule 7 is in C3 there.

### Moved: the `prepare` CLI (C4)

C4 (`--platform`, `--bundles-dir`, the work-dir layout, no resume) moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract). The cargo-only check stays here:

- **Work-dir check (S11).** Before the first child is spawned, refuse with `BuildEnvironment` 78 when any ancestor of `<task>/source/<crate>-<vers>` holds `Cargo.toml`, `.cargo/config.toml` or `.cargo/config`, other than `$CARGO_HOME/config{,.toml}`. The message names the path and the remedy: a `--work-dir` outside any cargo project, such as `$RUNNER_TEMP`.

### C5 `ocx_mirror_pipeline::build::cargo` — the build step

This runs inside `prepare_task`'s CPU permit (`orchestrator.rs:925-1013`), after `unpack_crate`.

1. **Toolchain.** If `rustup` is not on `PATH` → `BuildEnvironment` (78), naming the docs page. Then run `rustup toolchain install <channel> --profile minimal --target <triple> --no-self-update`, bounded at 900 s. `<channel>` is the resolved channel of `versions[].cargo` (C2 § Channel resolution). The install runs on the build host, whatever the target.
2. **Compiler fact.** `rustc +<channel> -V` gives the `rustc` build fact. It must start with `rustc ` and contain only printable ASCII, at most 200 chars, else 1.
3. **Fetch.** `cargo +<channel> fetch --locked --manifest-path=<task>/source/<crate>-<vers>/Cargo.toml`, with the fetch env, bounded at 900 s. Cargo verifies every dependency against `Cargo.lock` here, before any upstream code runs. **SBOM (S23, pass 5).** When the spec has `sbom:` and no `sbom.command`, `cargo +<channel> cyclonedx --format json --target=<triple>` runs next, with the build's `--features`/`--no-default-features` flags and the install environment (offline, tokens scrubbed), bounded at 300 s. The mirror moves the file it writes beside the manifest to `<task>/bundle.cdx.json`. `cargo-cyclonedx` absent → `BuildEnvironment` (78); a failed run → 1.
4. **Build.**

   ```
   cargo +<channel> install --path=<task>/source/<crate>-<vers> --locked --offline --root=<task>/content
         --target=<triple> [--no-default-features] [--features=<a,b>] [--bin=<x>]... [--config=<crt-static, msvc only>]
   ```

   - Tokens: only `channel`, `features`, `bins` and `triple` come from data, each a validated newtype. Paths are absolute and mirror-made, and every value rides in `--flag=value` form.
   - Environment: the install env. The child runs through the S24 helper (own process group, group kill), with timeout `build.timeout_seconds`.
5. **Bins check.** The file names in `content/bin/`, with `.exe` stripped for `*-windows-*` triples, must equal the plan's `bins` exactly. Otherwise → 1, naming the missing and unexpected names. This is needed because ocx's verify mode accepts a declared name that is absent from disk (re-verified at ocx `fdeaac62`) (`external/ocx/crates/ocx_package/src/bin_scan.rs:259-294`).
6. **Receipts.** Delete `content/.crates.toml` and `content/.crates2.json`. They carry the builder's absolute paths and must never be published.
7. **Window, unchanged.**
   - Authoring metadata: without `metadata:`, the mirror synthesizes one interface-visible `PATH` entry `${installPath}/bin`, with `binaries` = the plan's `bins`. This replaces the `orchestrator.rs:803-805` bail for build kinds. With `metadata:`, the operator's file is used, with an absent `binaries` filled from the plan's `bins`.
   - Create runs with `--bin-scan` (ocx's verify mode; the flag is a boolean pair with `--no-bin-scan`) and `libc_lint` per spec.
8. **`build.json`.** The record and its `request_sha256` computation moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract). The cargo request is:

   `request_sha256` is the sha256 of the canonical build request: compact JSON with fixed field order `kind, crate, version, digest, channel, features, no_default_features, bins, target, toolchain` (the effective `build.toolchain`, or null; pass 4), sorted arrays, and no trailing newline. `channel` is the resolved channel. Its origin (pass 6) is recorded in `versions[].cargo.channel_origin` and is not part of the digest, because the origin does not change what is built. Neither is the build host: the target is in the digest, and the host that produced it is not a property of the request.

**Child environments.**

| | rustup, rustc | cargo fetch | cargo install |
|---|---|---|---|
| cwd | task dir | task dir | task dir |
| `CARGO_TARGET_DIR`, `CARGO_TERM_COLOR=never` | — | set | set |
| scrub list (below) | applied | applied, **except** `CARGO_REGISTRIES_<NAME>_TOKEN` and `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER` | applied, no exception |
| `CARGO_NET_OFFLINE=true` | — | — | set |
| msvc static CRT | — | — | append-aware (below) |
| `MACOSX_DEPLOYMENT_TARGET` | — | — | darwin targets, on any build host: the operator's value, else `11.0` (aarch64) or `10.12` (x86_64), matching rustc's own target minimum so C dependencies built by `cc` agree |

**Static CRT, append-aware.** Cargo's rustflags sources are mutually exclusive: `CARGO_ENCODED_RUSTFLAGS` beats `RUSTFLAGS`, which beats `target.<triple>`/`target.<cfg>` rustflags, which beat `build.rustflags`. So:
- When the operator env sets `CARGO_ENCODED_RUSTFLAGS`, append `␟-C␟target-feature=+crt-static` to it.
- Else when it sets `RUSTFLAGS`, append ` -C target-feature=+crt-static` to it.
- Else pass `--config=target.<triple>.rustflags=["-C","target-feature=+crt-static"]`. Cargo joins that array with the operator's `target.<triple>`/`target.<cfg>` rustflags, and it supersedes an operator `build.rustflags`. `docs/corporate-cargo.md` says to move MSVC flags to `target.<triple>.rustflags`.

**Scrub list and log relay.** Both moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract), because every build kind shares them. The child-environment table above names the cargo exceptions to the scrub.

**Failures** → `ExecutionFailed` (1) for that task, with the tail: spawn error, toolchain install failure, fetch failure, timeout, non-zero `cargo`, or a bins mismatch. Not 65, because a compile failure is upstream's and per-platform, and `platforms.<p>.exclude` is the operator's tool. `rustup` absent and the work-dir check → 78.

### Moved: the `push` delta (C6)

C6 (`--plan`, `--plan-sha256`, build records, SBOMs, `run-summary.json` reasons) moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract). The cargo annotation overlay stays here:

- **Annotations** (cargo). The run map is built once per run (`crates/ocx_mirror_spec/src/annotations.rs:49`, called at `push.rs:183`). A per-version overlay is merged over it before `invoke_push` (`push.rs:300`), and the same overlay goes on every platform push of V.
  - **Keys:**
    - `sh.ocx.mirror.rev` = this binary's version + short sha (`build_info`);
    - `sh.ocx.mirror.build.kind` = `cargo` (pass 4; parent record L9);
    - `…cargo.crate` and `…cargo.version`;
    - `…cargo.cksum` = the asset `digest` (`sha256:<hex>`);
    - `…cargo.features` = comma-joined, sorted, or `""` when there are none;
    - `…cargo.no-default-features` = `true` or `false`;
    - `…cargo.channel`;
    - `…cargo.rustc`.
  - **Semantics.** Each value is computed over the **resulting index**: the platforms this run pushes, plus, for a `backfill-partial` entry, the platforms already published. Retained platforms are represented by the existing index annotation, read through `ocx_mirror_pipeline::target_registry`; a read failure → `TargetError` 69, the issue #157 fail-safe. If every value agrees, the key carries that value; otherwise it carries the literal `mixed`. Because ocx merges index annotations with `extend` (`client.rs:822-826`), writing `mixed` is the removal semantics: an omitted key would keep a stale claim.

### C7 Error mapping

| Variant | Exit | When |
|---|---|---|
| `CargoError(String)` **new** (`ocx_mirror_error::cargo::classify_error`, the `pypi` precedent) | 65 | every C2 refusal (including an unparseable line, a duplicate `vers`, `config.json` without `dl`, a TOML failure, a forbidden entry type); the rendered `dl` is not https or carries userinfo; the `.crate` is 404/410 at plan **or prepare**; the `.crate` exceeds 50 MiB |
| `BuildEnvironment(String)` **new** | 78 | `rustup` not on `PATH`; `cargo-cyclonedx` not on `PATH` when S23 needs it; the C4 work-dir check. This is a host configuration error, so a retry cannot fix it (`quality-rust-exit_codes.md`, the `SignMaterialMissing` → 78 precedent) |
| `SourceError` | 69 | index, `config.json` or `.crate` host unreachable (plan **or prepare**), 5xx, 401/403, timeout, a refused redirect, a body over the index cap |
| `ExecutionFailed` | 1 | every other C5 failure; a `.crate` digest mismatch at prepare (the existing verify path) |
| `SpecUsageError` | 64 | `package sync` / `pipeline patch` on cargo; prepare on an entry with `build` and no `--platform`; a `--platform` value not in `spec.platforms`; `--platform` on an env kind; cargo `push` without `--plan` |
| `PlanError` | 65 | a cargo prepare/push with a plan lacking `versions[].cargo` or `build`; a `--plan-sha256` mismatch; an unimplemented `requires` value; a path-unsafe version or an unknown platform |
| `TargetError` | 69 | the existing-index annotation read for a `backfill-partial` entry failed (C6) |
| `SpecInvalid` | 65 | every C1 rule |

The 65/69 split follows `PypiError` vs `SourceError` (`subsystem-mirror.md` › Error Model): "absent or malformed" is data, and "unknown" is availability. Missing `uv` does not map to 78 today: it is a spawn-failure string whose final code pass 3 did not trace. The divergence is flagged (violation 16). No existing 78 variant fits a missing host tool. All twelve are signing, registry-sync or auth specific, so `BuildEnvironment` is new.

### C8 Platform key → target triple (`ocx_mirror_spec::platform_keys::rust_target_triple`, beside `platform_key_slug`)

| Key | Triple | Test runner, `platforms.<p>.runner` (docs default) |
|---|---|---|
| `linux/amd64`, `linux/amd64+libc.glibc` | `x86_64-unknown-linux-gnu` | `ubuntu-24.04` |
| `linux/amd64+libc.musl` | `x86_64-unknown-linux-musl` | `ubuntu-24.04` (+ `musl-tools` only for C deps, on a native build) |
| `linux/arm64`, `+libc.glibc` / `+libc.musl` | `aarch64-unknown-linux-gnu` / `-musl` | `ubuntu-24.04-arm` |
| `darwin/amd64` | `x86_64-apple-darwin` | `macos-15-intel`, or `macos-15` (arm64, Rosetta for the test leg; S18) |
| `darwin/arm64` | `aarch64-apple-darwin` | `macos-15` |
| `windows/amd64` | `x86_64-pc-windows-msvc` | `windows-2025` |
| `windows/arm64` | `aarch64-pc-windows-msvc` | `windows-11-arm` |

The test runner is also the build host unless `build.runner` or `platforms.<p>.build.runner` names another (pass 6, parent record L13). The docs give no default cross build host for cargo, because no cargo cross build has been executed yet (S18).

Any other key, or a libc feature on darwin or windows → 65 at validate. Linux without a libc feature means gnu (the cargo-dist default). `libc_lint` (inside `ocx package create`) verifies the built binary against `os.features`, unchanged. A bare Linux key with `libc_lint` on is refused at validate (65), because the build links glibc and create would refuse the bundle after the build; this resolves issue 132.

### Moved: the GitHub renderer delta (C9)

C9 (the discover outputs, the prepare matrix, hardening and the goldens) applies to every build kind and moved to [adr_build_legs.md § Shared build-leg contract](./adr_build_legs.md#shared-build-leg-contract).

### C10 Docs

- `docs/reference/mirror-yml.md`: `source.type: cargo`, `cargo:` with the channel resolution order and `cargo.toolchain_file` (pass 6), the C8 table with the build-host notes of S18 (what a cross build needs from the environment), the claim shift, a cost note, and glibc-floor and static-CRT notes. For crates with no C dependencies, it recommends `+libc.musl` keys.
- `docs/reference/plan-json.md`: the v5 shape, `versions[].build`, `versions[].cargo` (with `channel_origin`), `legs.<p>.build.runner`, `versions[].sbom_command` with the SBOM rendering rule (absent today for every kind), `containers[].toolchain`, `requires`, the hand-off layout (`--bundles-dir`, `build.json`), the credential classes table, the new rendering rules, and a changelog row.
- `docs/reference/cli.md`: `prepare --platform/--bundles-dir`, `push --plan/--plan-sha256`, exit codes (78 is new for the mirror's build path), and the new reasons.
- **`docs/corporate-cargo.md`** (new how-to). It covers:
  - the S14 knobs table;
  - `source.index`/`url_rewrite` for an internal index, and `OCX_AUTH_*` for the plan leg;
  - supplying the cargo read token via env (scope: read-only, cargo remote only);
  - why `OCX_EXTRA_CA_CERTS` is not passed to cargo;
  - MSVC rustflags placement;
  - the GitLab `CI_JOB_TOKEN` residual.
- `docs/getting-started.md`: a **new** section for a non-GitHub CI. The page has none today, and GitLab appears only in `cli.md`'s signing snippet. It carries the job commands, the SBOM job, and the S21 single-host isolation requirements with the design § 5.2 reference script.
- `CATALOG.md` wording.
- `security-threat-model.md`: the ruling paragraph.
- `subsystem-mirror.md`: module-map rows.

## Existing crates considered (`quality-core.md` › Don't Own Non-Domain Code)

| Need | Considered | Verdict |
|---|---|---|
| Index-line parsing | `crates-index` (sparse support) | **Not used.** Its git feature pulls the gix family, which AGENTS.md records as a cost the mirror already refused for ocx. Its sparse API is built around a local cache dir. The parse it would save is a six-field `serde_json` struct, and `serde_json` is already a dependency. Footprint without `git` is unverified. |
| Manifest parsing and bin inference | `cargo_toml` (`Manifest::complete_from_abstract_filesystem`); `cargo metadata --no-deps` with cwd outside the tree; a hand-rolled walk | **`cargo_toml`.** It handles implicit and explicit targets, `autobins` and `required-features` over an in-memory entry list. `cargo metadata` has the highest fidelity, but it needs cargo on the plan host (a new host requirement for every non-GitHub renderer) and an unpack at plan time. The hand-rolled walk was the pass-1 design, and it is non-domain code. |
| Tar/gzip | `tar`, `flate2` (ocx rows) | Used. The mirror owns only the policy: bounds, entry types, prefix, skipped paths. |
| Version grammar | `semver` | Used (mirror-owned row). |
| Feature closure | none (cargo's resolver is internal) | Owned. It is domain logic: which bins a feature set builds. |
| `dl` template rendering | `crates-index` | Owned: five markers, cargo-documented, and table-tested against cargo's examples. |

## NFR coverage

| NFR | Coverage |
|---|---|
| Scalability | Build-leg jobs number Σ (new versions × platforms), capped by `versions.new_per_run`. The GitHub matrix allows at most 256. On GitLab, render one child pipeline: cross-pipeline `needs:pipeline:job` may be Premium+, unverified. Keep units × test jobs within the `needs` limit (50 by default, unverified, a research gap) by grouping tests per (P, C) as GitHub does. There is no build cache in v1; `Swatinem/rust-cache` keyed on crate + channel + triple is the documented upgrade. |
| Availability | An index or `dl` host down at plan → 69 before any build minute. A leg failing mid-build reds that leg only: push records `missing_bundle`, and the next run backfills. A registry down at push → the existing 75 (retried) / 69 / 82 ladder. |
| Latency | Plan: +3 requests and at most one `.crate` per new version. Build: 2–15 min per leg in parallel, plus 0.5–1.5 min of `rustup` install, plus `cargo fetch`. |
| Security | § Security: ruling, attackers, controls, residuals. |
| Cost | ≈ $0.8 per version private, $0 public. Surfaced in docs together with `versions.min` and `new_per_run`. |
| Operability | One red platform produces one red leg, a `run-summary.json` row (`missing_bundle` / `build_record_*`) and a Discord row. `platforms.<p>.exclude` silences a known-bad `(V, P)`. Every relayed build line is tool-prefixed. A rerun rebuilds (S22). |

### Security — ruling and controls

**Ruling (2026-09-17, extending the 2026-08-14 ruling in `security-threat-model.md`).** Executing upstream `build.rs`/proc-macro code on a build leg is inside the threat model, as an accepted risk. The compensating control is the job split: build legs never hold registry-write, signing, announce or webhook credentials, and `push` alone does.
- This holds wherever the renderer runs push as its own job (GitHub, GitLab, per-stage Jenkins agents).
- On a single host it holds only if the operator builds the split (S21).

**Owner ruling, 2026-12-03, extending it (the former OQ1).** A build leg may hold a read-only `source-read` credential in its job environment, hidden from the build child (Decision 3 (iv)), and this holds for every build kind (parent record § Security). The owner's words: "don't get paranoid here". It is consistent with `security-threat-model.md`: the execution environment is trusted, and the defence is against outside attackers. The same-user residual below is therefore accepted, not mitigated further. The existing measures stay as written (the scrub, `--offline`, the token kept from the install child), and no new hardening is added.

| Attacker (in scope) | Path | Control |
|---|---|---|
| Malicious crate author or transitive dependency | Arbitrary code in `build.rs`/proc-macro on the build leg | <ul><li>No registry-write credential on the leg (S20). Rendered: no `secrets.*` in `prepare`, `permissions: contents: read`, `persist-credentials: false`.</li><li>The read credential reaches `cargo fetch` only.</li><li>The S12 scrub; `--locked`; `--offline`; cwd outside the source tree; receipts stripped.</li></ul> **Residual (accepted by the 2026-12-03 ruling):** the code can read whatever the leg holds (env, `/proc/<ppid>/environ`, `credentials.toml`, runner memory), bounded to `source-read`. **Forge residual:** GitLab injects `CI_JOB_TOKEN` into every job, and by default it can push to the project's own container registry. The scrub hides it from the children only. A spec whose `target` is that registry must have the operator restrict the job token, or build in a project without registry write (design § 5.1; refuse-to-run is § Deferred to owner). |
| Same, on a single host | Reading push credentials, rewriting `plan.json`, or trojaning an executable push later runs (`ocx`, `ocx-mirror`), or a shared `CARGO_HOME`/`RUSTUP_HOME` that later builds use | S21 operator requirements; the design § 5.2 reference script runs units as a separate user with a fresh `HOME`; `plan_sha256` is taken before any unit |
| Same, via the CI log | A crafted line that starts a workflow command (`::add-mask::`, `::stop-commands::`) when relayed | Every relayed line, stdout and stderr, is tool-prefixed and stripped of `\r` and C0/C1 controls (C5) |
| Same, via package-local config | A packaged `.cargo/config.toml` setting `rustc-wrapper`, `linker`, `[env]` or `[source]` to override `replace-with`; a `rust-toolchain.toml` | `unpack_crate` skips them (S11); `+<channel>` overrides any toolchain file; the ancestor check (C4). Since pass 6 a packaged toolchain file can choose the channel when the spec sets none, through the `RustChannel` grammar only: a `path` toolchain, a host-qualified name and every other field are refused or ignored (C2), and rustup still fetches that channel from the operator's dist server (S13). |
| Index operator / network / compromised index | A crafted `name`/`vers`/`cksum`/`[[bin]]`/`dl`, or a crafted `.crate` (bomb, path escape, link entry, device entry, duplicate `Cargo.toml`) | <ul><li>C1/C2 grammars before storage, and again at prepare and push.</li><li>Fail-closed parsing; caps on both fetches; type and path checks on both reads.</li><li>The digest is verified **before** any unpack or build (S11). A compromised index can serve a matching `cksum` for malicious bytes, which is the attacker row above.</li></ul> |
| Same, SSRF | A `dl` template, or a redirect from the index or `dl` host, pointing at `169.254.169.254` or an internal host | <ul><li>`dl` must render to `https` without userinfo.</li><li>Every fetch runs on the SSRF floor: the `ocx_oci::ssrf::guard_destination` pre-flight plus the `GuardedResolver`. Index fetches allow no redirects; `.crate` redirects are re-validated per hop.</li><li>Trusted (private-allowed) hosts are only the `source.index` and `url_rewrite.to` hosts.</li><li>The floor's constructor moves from `crates/ocx_mirror_pipeline/src/registry_sync/catalog.rs:166-198` into `ocx_mirror_http`, where the cargo client becomes its next caller beside `registry_copy.rs:256` (a Two-Hats move). `read_capped` is already there (`crates/ocx_mirror_http/src/lib.rs:178`).</li><li>Applying it to `url_index`/`github_release` downloads is a named follow-up, because the class is pre-existing there (still unguarded on main: `url_index.rs:229`, `github_release.rs:191`).</li></ul> |
| Same, credential exfiltration | A `dl` on a third host harvesting `OCX_AUTH_*` or a netrc `default` credential | Credentials are attached only for trusted hosts. They are never sent to a rendered `dl` host outside that set, and they never follow a cross-host redirect (C2). |
| A sibling leg of the same run (research_cargo_build_supply_chain § Finding 4) | Overwriting another leg's `bundle-*`, `build.json`, the `plan` artifact or `junit-*` | **Residual, accepted.** `build_record_*` binds bundle, record and plan for consistency only. `--plan-sha256`, taken from discover's job output, blocks plan rewrites (C6). The class is pre-existing: test legs run upstream binaries before push reads the same store. An authenticated bundle-digest channel before attestations is § Deferred to owner. SLSA (phase 4) attests what push received. |

Dependency confusion across registries is not introduced. Dependencies resolve from the packaged `Cargo.lock`'s sources through cargo's own source replacement, with the lock's checksums enforced at `cargo fetch`. Nothing in `mirror.yml` names an environment variable to *read*.

## Boundary and convention violations introduced (named, not smoothed)

1. **First subprocess that runs upstream code.** `url_index.generator` runs operator code, and `uv`/`ocx` are trusted tools. Covered by the 2026-09-17 ruling.
2. **Build legs may hold `source-read` credentials in their job environment while running upstream code.** They are hidden from the build child only. This widens the 2026-09-17 ruling; the owner ruled it acceptable on 2026-12-03 (§ Security).
3. **`plan.json` v5 adds two conditional rendering rules:** entries with `build` fan out per platform, and entries with `sbom_command` get an SBOM job (rule 8). The v4 rules stand otherwise.
4. **`build.requires` is must-understand**, the first `plan.json` field whose unknown *values* a consumer must refuse. It is a narrow exception to "ignore unknown fields" (`plan-json.md:251`).
5. **First prepare job on a non-`ubuntu-latest` runner.** The build leg requires the repo's `default` ocx group to resolve on every build host, darwin and windows included when the spec builds there.
6. **`push --plan` becomes mandatory for build kinds, as it already is for `sbom:` specs, and for build kinds push publishes only planned `(V, P)`.** The second half is a semantic asymmetry.
7. **`sh.ocx.mirror.` becomes a reserved annotation namespace for every kind.** That is a new load-time refusal for existing specs. Annotations become per-version for cargo, and `mixed` is a published value.
8. **`bin_scan:` becomes source-conditional:** refused for cargo and forced to `verify`, with the extra bins check (C5).
9. **Crate-boundary move.** The SSRF-floored client builder moves down from `ocx_mirror_pipeline::registry_sync::catalog` into `ocx_mirror_http`.
10. **Dependencies.** `tar` and `flate2` are copy-exact. `semver` and `cargo_toml` are mirror-owned rows with no ocx counterpart (the `octocrab` precedent), and they need a CLAUDE.md Dependency-model note.
11. **G1 holds for the jobs this change adds or alters, not for the test leg.** The cargo pipeline's test leg is rendered bash on every non-GitHub CI (`matrix.rs:483-533`). `pipeline test` in v1 is an owner decision (§ Deferred to owner).
12. **Pre-existing gaps:**
    - Fixed as prerequisite `fix:` commits for every kind: the test loop's first-failure exit (`matrix.rs:530-531`); `test.if` without a status function (`workflow.yml:100`); and `pipeline plan` accepting an empty effective test list. On that last one, `plan-json.md:149` says `legs.<p>.tests` is "Never empty" while `build_legs` uses `unwrap_or_default()` (`plan/legs.rs:71`), and push passes a zero-testcase JUnit (`push/verdict.rs:101`).
    - Fixed in v5: `platforms.<p>.toolchain` reached the GitHub matrix (`matrix.rs:187`) but not `PlanLeg`/`PlanContainer` (`plan/legs.rs:18-54`).
    - Fixed as a prerequisite (pass 3): `plan.json` and `plan-json.md` § Rendering say nothing about the `sbom` job (C3 rule 8).
    - Named, not fixed here (pass 3): neither shipped runner strips control characters from relayed child output (C5 Log relay).
13. **Product claim shift** in docs and catalog: "built by ocx-mirror from crates.io source", never "mirrored".
14. **Phase 2 (named now):** `VariantSpec.assets` goes from required to `Option`, moving enforcement from the type to `validate`.
15. **Single-host renders:** the build/push credential split is the operator's to build (S21). The mirror states the requirement and cannot enforce it.
16. **Exit-code divergence:** missing `rustup` → 78, while missing `uv` is not 78 (pre-existing; final code untraced). Aligning `uv` is a separate `fix:`.
17. **`prepare --platform` is refused for env kinds**, an asymmetry that keeps `env-manifest.json` whole.
18. **v5 carries a marker for a phase that is not cargo's own** (`versions[].sbom_command`, pass 3). It closes a renderer-neutrality gap that exists on main for every kind. It is a declarative fact like `versions[].build`, which is the shape the owner ruled every later phase takes (Decision 2).
19. **A third subprocess runner** (pass 3). The group-kill helper is extracted from `sbom/command.rs` first (S24).
20. **The scrub is a deny-list where the two shipped runners use a five-name allowlist** (pass 3). This is deliberate: a build needs the operator's environment (S12, S14), and since pass 6 a cross build needs the toolchain's linker and compiler variables (C5).
21. **A packaged toolchain file can choose the channel** (pass 6, owner). Registry parity (S11) says package-local configuration is never read, and a registry `cargo install` ignores the crate's toolchain file. The channel is the one exception, taken through the `RustChannel` grammar and only when the spec names none.
22. **Build and test may run on different hosts** (pass 6, parent record L13). A cross-built binary is first executed on the native test leg, so a link-clean but runtime-broken binary reds there, after its build minutes are spent.

## Migration / rollout

- **Existing specs.** Nothing breaks, except a spec already using an `sh.ocx.mirror.*` annotation key (65; no known case). An old binary refuses `cargo:` and `type: cargo` via `deny_unknown_fields` and the tag (65).
- **`prepare` CLI.**
  - `--platform` (archive + build) and `--bundles-dir` (all kinds) are additive.
  - `manifest.json` semantics are unchanged.
  - The archive resume and work-dir layout are unchanged; build kinds never resume.
- **Bundle artifact layout.** Names are the same; build kinds add `bundle-{V}-{slug}-build.json`. `enumerate_bundles` matches `.tar.xz` only (`push/bundles.rs:108-110`), so the extra file is inert for every other reader.
- **`plan.json` consumers.** v5 is additive. Third-party renderers of existing kinds need no change unless the spec sets `sbom.command`. Then they must implement rule 8, or push fails each package with `SbomCommandFailed`. They should also read `containers[].toolchain`. A cargo renderer must read `versions[].build` and run each build leg on `legs.<p>.build.runner` (pass 6), and a v4 renderer fails loud (64). `ocx-mirror schema plan` emits v5.
- **GitHub renderer.** Two prerequisite `fix:` commits change the test job of every golden, landing first. After them, cargo-only branches keep every existing golden byte-identical. Downstream mirror repos see the two fixes on their next `generate ci`, and nothing else until a spec gains a build (`type: cargo` or `build.command`).
- **Bazel surface.**
  - Third-party crates need no `BUILD.bazel` edit: the packages use `all_crate_deps`, and rules_rs reads `Cargo.lock` (`MODULE.bazel:99-124`). There is no Bazel-side lock (pass 3).
  - The four rows go into root `[workspace.dependencies]`, which holds none of them today, and the members take them `.workspace = true`. `tar` 0.4.46, `flate2` 1.1.10 and `semver` 1.0.28 are already in `Cargo.lock` transitively; `cargo_toml` is new to it.
  - `task bazel:build:drift` and `task bazel:patch:check` police the result.
  - `crates/TEST_TARGET_MAP.toml` counts rise; the floor is rise-only.
  - The cargo acceptance module needs `rustup` and a Rust toolchain on the test host. That is an undeclared host input under the remote-cached `//test:acceptance`. Declare it, or keep the module out of the cached target with a recorded reason. `test/BUILD.bazel` says the cache is "only sound while `data` covers everything the suite reads", so a host `rustup` may not leak in. Recommended: a `requires_rust_toolchain` marker (`test/conftest.py`, beside `requires_posix_shell`) that the Bazel runner deselects and the sharded native lane runs.
  - Lane limits move in the same commit (pass 3): `test/SUITE_FLOOR` (426 today), and for each `test/limits/<os>-release/` lane that skips the module, its `SKIP_CEILING` plus one `SKIPS.md` row per skipped id. `scripts/accept_floor.py` fails on an unlisted skip.
- **Docs.** C10.
- **Staged rollout.**
  1. Unit tests: index parser, fetch policy, scan/unpack bounds, feature closure, triple table, argv/env builder, scrub list, log relay, request digest, validation fixtures, `versions[].build` derivation, push checks, golden.
  2. Acceptance harness `test/`, as `test/tests/test_mirror_cargo.py` in the `test_mirror_pypi.py` shape. It uses a fixture crate with one dependency, served from a local sparse index plus a `dl` dir. This is a new fixture: `test/src/static_index.py` writes ocx-index trees, not a cargo index. It runs real `cargo` + `rustup` on linux/amd64 and covers:
     - all four commands;
     - **the design § 5.2 reference script, run verbatim**, which is the hand-written non-GitHub job of the acceptance bar;
     - a `$CARGO_HOME/config.toml` with `[source.crates-io] replace-with` pointing at a local registry, plus a crate shipping its own `.cargo/config.toml` that replaces the source. The build must succeed through the operator's replacement.
  3. `/e2e-test` Tier 2, the dev channel: a dev build of ocx-mirror (`release.yml` `mode=dev`, `ghcr.io/ocx-sh/dev/mirror:<ver>-pr<N>`) mirrors one binary-less crate (no upstream release, no C deps, a Linux build of 5 min or less) into a scratch target on all six targets, via the rendered workflow. A GitLab child pipeline generated from `plan.json` alone was part of this bar until the owner dropped it on 2026-12-03 (parent record § End-to-end); design § 5.1 stays as documentation, unexecuted.
  4. Later phases.

## Consequences

**Positive.**
- The first mirrorable path for binary-less crates.
- A forge-neutral build marker that tier-3 recipes reuse.
- Per-platform prepare and a one-command hand-off.
- Corporate cargo works through the operator's own config, and the read token is kept from the build child.
- Pipeline provenance on the index.
- `package check` as a free dry run.
- Two pre-existing test-job defects fixed for every kind.
- The SBOM job becomes renderable from `plan.json` for every kind, and a cargo package carries an attested dependency SBOM from v1 without an operator command (S23).

**Negative.**
- The pipeline executes upstream code on build legs, possibly beside `source-read` credentials.
- macOS minutes.
- `plan.json` grows a must-understand field that third parties must implement.
- Push gains a build-kind-only flag requirement and publish rule.
- The build leg loads the project toolchain on every OS.
- No build-kind resume, so a rerun rebuilds.
- v5 carries two phase markers, and every later phase adds another declarative fact that renderers must learn to map (Decision 2, owner ruling of 2026-12-03).
- A cargo spec with `sbom:` and no command needs `cargo-cyclonedx` on every build leg (S23).

**Risks.**
- **glibc floor.** A gnu build links the runner's glibc (2.39 on `ubuntu-24.04`). *Mitigation:* docs prefer `+libc.musl` for crates without C dependencies, and the oldest supported runner image otherwise. An older-glibc container test leg reds a too-new binary. Follow-ups: a max-`GLIBC_x.y` symbol check (a lint in create, or an annotation), a container build (`requires: ["container"]`), and zigbuild's glibc pin.
- **Host-only dylibs.** A darwin build can link Homebrew libraries the test runner has and users lack. *Mitigation:* docs recommend vendored features (e.g. `openssl/vendored`). A foreign-dylib lint and tier-2 install_name rewriting are follow-ups.
- **Toolchain drift across legs** when the resolved channel is `stable` and a release lands mid-run. *Mitigation:* `rustc` is recorded per leg, and the index says `mixed` when legs disagree (owner ruling of 2026-12-03, C2). A toolchain file in the spec or the source pins the channel.
- **`x86_64-apple-darwin` is Tier 2 with host tools, and `macos-15-intel` retires 2027-08.** `platforms.darwin/amd64` is opt-in. A same-OS build on an arm64 build host is the documented path (S18), but Rosetta for its test leg on hosted images is unverified.
- **A cross-built binary is first run on the test leg** (pass 6). A missing runtime library, a wrong deployment target or a mis-linked CRT passes the build and reds only on the native test leg. *Mitigation:* the test leg is mandatory and non-empty for every platform (C1), and push withholds the cascade of a red platform. The cargo cross path itself is unexecuted (S18).
- **`rustup` on hosted arm images** (`ubuntu-24.04-arm`, `windows-11-arm`) is unverified. A missing install is a clean 78; the renderer fix is a setup step on those runners.
- **Orphaned build processes off Unix.** The process-group kill is Unix-only, so on Windows a timed-out build can leave `rustc` or a linker running (S24). *Mitigation:* the runner's own job timeout ends the job. A job-object arm is a follow-up.

## Open questions

None. The owner ruled the three remaining questions on 2026-12-03 (pass 6):
- **OQ1, a read credential on a build leg.** Ruled: allowed. Decision 3 (iv) is chosen, the vendor split (v) is rejected, and `build.requires: ["vendor"]` is withdrawn (§ Security). The ruling covers every build kind (parent record B4).
- **OQ2, the shape of `plan.json` v5.** Ruled: A′, the kind-neutral `versions[].build` marker plus `versions[].sbom_command`. B′ and C are rejected; a job graph is rejected on principle. The tripwire is withdrawn: a later phase adds another declarative fact, and renderers own the job mapping (Decision 2).
- **OQ3, toolchain truth.** Ruled: the channel resolves `cargo.channel` → `cargo.toolchain_file` → the source's toolchain file → `stable` (C2 § Channel resolution), and the actual `rustc -V` is still recorded per leg and annotated as the value or `mixed`. The second half was closed in pass 3: no ocx change. ocx still sets no manifest-level annotation (`--annotation` is index-only, and the platform entry is `annotations: None`, `external/ocx/crates/ocx_oci/src/client.rs:819`). The per-platform seat is the phase-4 provenance attestation on the platform manifest, which `ocx package attest --type slsaprovenance1 -p <platform>` already carries.

**Resolved since the draft (no longer open).**
- Cross-leg tampering is accepted, and `--plan-sha256` blocks plan rewrites (pre-existing class).
- `windows/arm64` stays in the acceptance bar: the native runner is GA, and `exclude` handles `ring`-class failures.
- Build configurability: a fixed `cargo install` with `features`/`no_default_features`/`bins`. There is no `cargo.env` in v1. A free-form script is tier 3.
- Proxy/CA/registry mirrors: inherited (S14).
- Native build deps: the runner image (S16), and since pass 4 optionally an ocx project group (parent record B3).
- The tier-2 name is "post-process" (S19).
- Slim LLVM: its record exists, the parent record designs the script build (pass 4). It is measured only if and when someone writes its spec; the first executed script build is zstd (pass 6).
- Cross builds: possible from v1 through a separate build host (pass 6, parent record Decision B5; S18).
- The per-platform `rustc` seat needs no ocx change (pass 3; OQ3).
- `sbom:` for cargo (pass 3; S23).

## Deferred to owner (decisions, not open markers)

- **Decided 2026-12-03 (owner: generalise):** [`adr_build_legs.md`](./adr_build_legs.md) owns the generic contract, and the physical move of the sections is done (pass 7). The original item: split `plan.json` v5 (`versions[].build`, `requires`, `containers[].toolchain`) and the credential classes into their own ADR, so a non-cargo reader finds the renderer contract without the cargo detail. Pass 3 strengthens the case: v5 now also carries `versions[].sbom_command` and the SBOM rendering rule, which concern every kind.
- `pipeline test` in v1 (violation 11). The architect's judgement is **not in v1**. A one-command test leg must port the container prelude, the setup-image build, the per-shell wrappers, JUnit emission with the job-URL property, and the env-kind target resolution (the test-body and container-prelude renderers in `generate/ci/matrix.rs`). That is a cross-kind contract of its own, and its JUnit naming is already documented in `plan-json.md`.
- Refuse to run a build when `CI_JOB_TOKEN` is set and `target` is the job's own `CI_REGISTRY`, instead of documenting the residual.
- An authenticated bundle-digest channel before attestations: build legs report digests through the forge's job outputs, and push verifies them, instead of the accepted residual.

## Implementation Plan (phase-level; `/hex-plan` decomposes)

**Before v1 starts** (pass 3): revise the companion design (L2 jobs, § 3, § 4, § 5.1, § 5.2, § 6) for the SBOM job, S23 and S24. Its § 5.2 script and § 6 test map are acceptance inputs below, so they must not lag the ADR. The owner ruled OQ1–OQ3 on 2026-12-03 (pass 6), so this revision is unblocked; it also takes in the pass-6 changes (the build host, `legs.<p>.build.runner`, the channel resolution). Pass 6 does not perform it. The parent record, `adr_build_legs.md`, orders the whole (pass 4): the shared contract and cargo first (v1), then the command kind (v1.1). The move of the generic sections out of this record is done (pass 7).

**v1**
0. [ ] Prerequisite `fix:` commits (every kind, goldens regenerated):
   - the test loop records every version's JUnit, then fails;
   - `test.if` with `!cancelled()`;
   - `pipeline plan` refuses an empty effective test list;
   - `plan.json` gains `versions[].sbom_command` (additive in v4), and `plan-json.md` § Rendering gains the SBOM rule (C3 rule 8).
1. [ ] Two-Hats refactors, output-identical: `MirrorTask.build: Option<BuildStep>` (`None` everywhere); the SSRF-floored builder moves into `ocx_mirror_http`; the child-runner helper is extracted from `sbom/command.rs` (S24); the `sign:` env-name walk moves from `generate/ci/permissions.rs` into `ocx_mirror_spec`.
2. [ ] Spec: `Source::Cargo`, `CargoConfig` (`crates/ocx_mirror_spec/src/cargo_config.rs`) with `channel` or `toolchain_file`, `BuildConfig` with `runner` and the per-platform `runner` and toolchain overrides (parent record L2, L4, L13), C1 validation + fixtures, `rust_target_triple`, the `sh.ocx.mirror.` reservation. Deps `tar`, `flate2`, `semver`, `cargo_toml` as root `[workspace.dependencies]` rows (no `BUILD.bazel` edit).
3. [ ] `ocx_mirror_source::cargo`: discovery, `fetch_crate`, `scan_crate`/`unpack_crate` (including the source toolchain-file read), feature closure, newtypes. `ocx_mirror_error::cargo::classify_error`; `CargoError`, `BuildEnvironment`.
4. [ ] Plan v5: the `plan/cargo.rs` entry function (shared with prepare and check), the channel resolution, `.crate` assets, `versions[].cargo` with `channel_origin`, `versions[].build` with `requires: ["toolchain"]`, `legs.<p>.build.runner`, `legs.<p>.build.toolchain`, `containers[].toolchain` + parity test, `PLAN_SCHEMA_VERSION = 5`, schema `$id`.
5. [ ] Prepare:
   - `--platform` (archive + build), `--bundles-dir` (all kinds);
   - `requires` and path checks; the work-dir check;
   - `ocx_mirror_pipeline::build::cargo` (rustup, fetch, offline install, env, scrub, static CRT, deployment target, log relay, bins check, request digest);
   - synthesized metadata, `build.json`, the `cargo cyclonedx` SBOM (S23), no resume.
6. [ ] Push: `--plan` completeness and the planned-only publish rule, zero bundles, `--plan-sha256`, build-record checks, the `mixed` annotation overlay, the leg-generated SBOM and its `sbom_sha256` check (S23), reasons. `sync`/`patch` refusals; `check` support.
7. [ ] Renderer: cargo discover outputs, prepare matrix on `legs.<p>.build.runner`, `SbomHardening`, `--work-dir "$RUNNER_TEMP/…"`, push plan download, per-unit artifact names in the `sbom` and push jobs, build-toolchain activation on the prepare unit; three goldens.
8. [ ] Docs (C10), the ruling paragraph, module-map rows. Acceptance harness (incl. the § 5.2 script and `replace-with`); `TEST_TARGET_MAP.toml` rows, lane floors and `SKIPS.md` rows; `/e2e-test` Tier 2 (the rendered workflow; the GitLab child pipeline was dropped by the owner on 2026-12-03).

**Phase 2:** feature-set variants (S5). **Phase 3:** a rebuild counter, `build.rebuild`, for both kinds (S7; parent record L11). **Phase 4** (rescoped in pass 3; SBOM attestation itself shipped in `4e755c0`):
- a build-provenance attestation per platform manifest (`ocx package attest --type slsaprovenance1`, present at ocx `fdeaac62`). It is the durable per-platform `rustc` seat (OQ3, closed in pass 3);
- `cargo auditable` builds, so the dependency set is also embedded in the binary;
- Cargo's own SBOM precursor (`-Z sbom`) as the source of the dependency SBOM, once it is stable (pass 5).

**Named follow-ups (not designed here):**
- the tier-2 ADR (tier 3 is the parent record);
- container builds (`requires: ["container"]`); `unshare -n` around the install child. Cross builds are no longer a follow-up (pass 6, S18), and the vendor split is rejected (Decision 3);
- a first executed cargo cross build, for example in an `e2e-mirror` case with a build group that supplies the target's linker (S18);
- `pipeline test`;
- `--bundles-dir` in the shared template, and `push --plan` for specs without `sbom:`;
- the SSRF floor on all foreign downloads;
- relay sanitising for the `sbom` command's forwarded output;
- the max-`GLIBC` check;
- drift/patch for cargo;
- an index-override env var if a second operator needs byte-identical specs;
- aligning missing-`uv` to 78.

## Validation

- [x] Unit:
  - every C1/C2/C7 refusal has a test, and the triple table is total over the six keys ± libc; — every_invalid_fixture_reports_the_diagnostics_it_declares (tests/fixtures/invalid/cargo_*.yml), maps_the_six_keys_and_libc_variants
  - no argv token can be built from an unvalidated string (property test: the grammars reject `-x`, `/`, whitespace, `;`, NUL); — crate_name_refuses_hostile_and_malformed, bin_name_refuses_hostile_and_malformed, cargo_feature_refuses_hostile_and_malformed, rust_channel_refuses_hostile_and_host_qualified (table over the hostile inputs, not proptest)
  - the scrub list removes each named variable and the pattern; fetch keeps `CARGO_REGISTRIES_X_TOKEN`, and install drops it; — common_credential_names_and_suffixes_are_removed_in_every_profile, fetch_keeps_only_cargo_registry_credentials, install_env_offline_scrubbed_no_registry_token
  - the scrub removes the target of an `OCX_AUTH_*` `env://` reference and every `ocx_env::credential_keys()` name; — every_ocx_credential_key_and_auth_env_target_is_removed
  - a timed-out build leaves no process of its group alive (Unix); — timeout_kills_the_whole_process_group
  - the msvc rustflags rule appends to whichever source wins; — rustflags_encoded_is_appended, rustflags_plain_is_appended, rustflags_absent_uses_config_arg
  - `\r` and C0/C1 controls never survive the relay; — stdout_carriage_return_cannot_start_a_workflow_command, every_control_class_is_removed
  - `request_digest` is stable under feature order; — cargo_digest_is_stable_under_feature_and_bin_order
  - `versions[].build` derivation: absent for archive and env kinds, present on every non-drift cargo entry — env_source_entries_never_carry_a_build_marker
  - `versions[].sbom_command` derivation: present iff the spec sets `sbom.command` and the entry is not drift, for every kind — sbom_command_is_stamped_on_non_drift_entries_for_every_build_kind, sbom_command_is_absent_for_every_build_kind_without_sbom_command
  - channel resolution (pass 6): each of the four rungs wins when the ones above it are absent, `channel_origin` names the rung, `cargo.channel` with `cargo.toolchain_file` is refused (65), and `targets`/`components`/`profile` in a toolchain file never reach the argv; a source toolchain file with a `path` toolchain or a host-qualified channel is refused (65); — c2_channel_origin_follows_the_resolution_order, channel_rungs_resolve_in_order_with_their_origin, cargo_channel_with_toolchain_file.yml fixture, toolchain_file_targets_components_and_profile_never_reach_argv, bad_source_toolchain_files_are_refused
  - build host (pass 6): `legs.<p>.build.runner` follows the three rungs of the parent record's L13, and the C5 argv carries `--target` from the platform key whatever the host. — runner_rung1_platform_build_runner_wins, runner_rung3_platform_test_runner, c3_cargo_spec_three_platforms_one_new_version, target_follows_the_platform_not_the_host
- [x] Golden:
  - after the prerequisites, existing renders are byte-identical; — native_specs_render_byte_identically_to_their_goldens
  - `mirror-cargo.txt` shows `runs-on: ${{ matrix.runner }}` on `prepare`, `persist-credentials: false`, `!cancelled()` on `test`, and `--work-dir "$RUNNER_TEMP/…"`; — build_goldens_hold_the_prepare_and_test_invariants, build_specs_render_byte_identically_to_their_goldens
  - `grep -c 'secrets\.'` = 0 between `prepare:` and `test:`; — build_goldens_hold_the_prepare_and_test_invariants
  - there is no flatten script and no toolchain step in `prepare`; — build_goldens_hold_the_prepare_and_test_invariants
  - `mirror-cargo-sbom-command.txt` downloads unit artifacts by exact name in `sbom` and `push`; — unit_artifact_names_keep_the_jq_interpolation, build_specs_render_byte_identically_to_their_goldens
  - `mirror-cargo-build-runner.txt` runs `prepare` on `legs.<p>.build.runner` and `test` on `legs.<p>.runner` where the two differ (pass 6). — build_specs_render_byte_identically_to_their_goldens, discover_projects_one_unit_per_build_entry_and_platform_on_the_build_host
- [x] Acceptance:
  - the four commands on a local index; — test_validate_check_plan_prepare_push_exit_zero_and_the_version_is_cascaded
  - a lib-only crate fails at plan with 65; — test_plan_of_a_lib_only_crate_exits_65
  - cargo `prepare` without `--platform` exits 64; — test_prepare_without_platform_exits_64_and_names_the_build
  - a red leg yields `Partial` + `missing_bundle`, and all legs red yields every pair `missing_bundle` with exit by verdict; — test_push_with_one_leg_missing_is_partial_withholds_the_cascade_and_ignores_an_unplanned_bundle, test_push_with_every_build_leg_red_marks_every_planned_pair_missing_bundle
  - a tampered bundle or a foreign `build.json` yields `build_record_mismatch`; — test_push_refuses_a_bundle_whose_build_record_is_faulty
  - `--bundles-dir` output is accepted by `push` unchanged; — test_bundles_dir_holds_the_bundle_its_metadata_and_the_build_record, test_validate_check_plan_prepare_push_exit_zero_and_the_version_is_cascaded
  - the § 5.2 script runs green and reports a failed unit without skipping push; — test_the_script_runs_green_and_publishes_every_planned_pair, test_a_unit_forced_red_is_reported_red_and_publishes_nothing_for_that_unit
  - `replace-with` survives a crate-shipped `.cargo/config.toml`; — test_the_operators_source_replacement_survives_a_crate_shipped_cargo_config
  - a cargo spec with `sbom: {}` attests a CycloneDX document that lists the fixture crate's one dependency, a leg without `cargo-cyclonedx` exits 78, and with `sbom.command` one red leg leaves the other platforms' SBOMs attested. — test_a_cargo_sbom_is_attested_and_lists_the_one_dependency, test_prepare_with_sbom_and_no_cargo_cyclonedx_on_path_exits_78_before_any_child, test_a_command_sbom_with_one_leg_red_attests_the_green_platform_and_marks_the_red_missing_bundle
- [x] Mixed-version contract tests:
  - a v4 archive plan into v5 `prepare`; — test_a_v4_plan_of_an_archive_spec_still_prepares
  - a v5 cargo plan rendered by v4 rules (no `--platform`) → 64; — test_a_v5_cargo_plan_prepared_without_platform_exits_64
  - a plan with `build.requires: ["x"]` → `prepare` and `push` exit 65 before any fetch or registry call; — test_an_unknown_requires_value_exits_65_in_prepare_and_push_before_any_fetch_or_registry_call
  - unknown fields anywhere are ignored; — unknown_fields_are_ignored_at_every_level, c3_unknown_fields_are_ignored
  - a plan with `sbom_command` run without the SBOM job → push fails each package with `SbomCommandFailed`, and nothing is published. — test_push_of_an_sbom_command_plan_whose_sbom_job_never_ran_fails_each_package_and_publishes_nothing
- [x] Single-host checklist (S21) verified on the reference script: units run as another user, push credentials are absent from their env, and `plan.json` is read-only to them. — 2026-12-04, in an `ubuntu:24.04` container holding the user `ocx-build` (`scripts/s21_container_check.sh`, test_s21_units_run_as_the_build_user_without_push_credentials_and_cannot_write_plan_json): units ran as `ocx-build` with 0 credential variables and could write neither `plan.json` nor its directory; the red twin test_the_s21_probe_goes_red_with_no_build_user_and_a_writable_plan sees the publisher, 2 credential variables and a writable `plan.json`
- [x] The security review reads `security-threat-model.md` and this ADR's ruling paragraph first. — review r1/r2 security seat
- [x] `task verify:scoped` locally; CI `task verify`. — `task verify:scoped`: release gate on hex/adr-build-legs, exit 0; CI: the `lint`, `test`, `build` and `docs` jobs of verify-basic run 47264540431 on `7bc000b`, all success

## Links

- [`adr_ocx_mirror.md`](./adr_ocx_mirror.md) — base pipeline, build-timestamp tag decision
- [`adr_mirror_source_generators.md`](./adr_mirror_source_generators.md) — first operator-declared subprocess (the tier-3 argv shape)
- [`adr_ocx_python_crate.md`](./adr_ocx_python_crate.md) — sibling-crate precedent (and why it does not apply)
- [`adr_pypi_lock_derivation.md`](./adr_pypi_lock_derivation.md) — plan-time derivation shipped to prepare; credential injection into `uv` (Decision 3 (iii))
- [`adr_mirror_signing.md`](./adr_mirror_signing.md) — the `sign:` block, and its § "Reversed: SBOMs are not produced", the only committed record of the SBOM feature (S23, phase 4)
- [`adr_bazel_crate_split.md`](./adr_bazel_crate_split.md) — crate map and error boundary (E1/E2)
- [`security-threat-model.md`](../rules/security-threat-model.md), [`subsystem-mirror.md`](../rules/subsystem-mirror.md), [`crate-placement.md`](../rules/crate-placement.md)
- Cargo: [registry index](https://doc.rust-lang.org/cargo/reference/registry-index.html), [cargo-install (configuration discovery)](https://doc.rust-lang.org/cargo/commands/cargo-install.html#configuration-discovery), [cargo-fetch](https://doc.rust-lang.org/cargo/commands/cargo-fetch.html), [source replacement](https://doc.rust-lang.org/cargo/reference/source-replacement.html), [config (rustflags precedence)](https://doc.rust-lang.org/cargo/reference/config.html#buildrustflags), [rust-lang/cargo#8970](https://github.com/rust-lang/cargo/issues/8970); [`cargo_toml`](https://docs.rs/cargo_toml); [GitLab downstream pipelines](https://docs.gitlab.com/ci/pipelines/downstream_pipelines/); [SLSA v1.1 requirements](https://slsa.dev/spec/v1.1/requirements); [cargo-auditable](https://github.com/rust-secure-code/cargo-auditable)

---

## Changelog

| Date | Author | Change |
|------|--------|--------|
| 2026-09-17 | Architect (hex-arch-cargo-20260917) | Initial draft |
| 2026-09-17 | Architect (hex-arch-cargo-20260917) | hex-architect Round-1 panel fixes applied (4 Block, 7 High, 17 Warn) |
| 2026-09-17 | Orchestrator (hex-arch-cargo-20260917) | Re-validation residuals applied (3 Warn, 3 Suggest) |
| 2026-11-08 | Architect (hex-architect revision) | Post-split paths; plan.json v5; `--path` build over a mirror-verified `.crate`; rustup provisioning + `--bundles-dir`; corporate setup inherited + credential classes; tier seams; `cargo.channel`; static CRT; Option B interim withdrawn; OQs reconciled to three |
| 2026-11-08 | Architect (hex-architect Round 1 fixes) | D1 totals corrected; D2 re-decided to A′ `versions[].build` (C withdrawn); D3 re-decided to (iv) fetch/offline, (v) scored; config-discovery parity (S11); single-host isolation (S21); bounded fetch/unpack, entry types, host-gated creds, redirect policy; bins check; `request_sha256` binding; `mixed` annotation semantics; no build resume (S22); prerequisite test-job fixes; `containers[].toolchain`; G1 restated; scrub/relay/rustflags/deployment target; `cargo_toml`; same-OS cross; YAGNI trims; `BuildEnvironment` 78; `requires` refused by prepare/push; Bazel rollout; Deferred-to-owner list |
| 2026-12-03 | Architect (pass 3, drift revision) | Checked against main `e8657d2` and ocx `fdeaac62`: `versions[].sbom_command` + SBOM rendering rule; D2 rescored (A′ 114/140, tripwire); S23 SBOM for cargo; S24 process-group helper; scrub extended; OQ3's ocx half closed; tier-2 precedent; `OCX_MIRROR_RECIPE_*`; Bazel, dev-channel and flag fixes; 44 anchors checked, 4 claims reworded |
| 2026-12-03 | Architect (pass 4, generalisation) | Owner ruling: generalise. This record becomes the cargo build kind of `adr_build_legs.md`: `build.timeout_seconds`, `build.toolchain`, `Option<BuildStep>`, module `build::cargo`, `build.json` `kind`, `sh.ocx.mirror.build.kind`, `build.rebuild`; Decision 4 amended by the parent's B3; tier 3 points at the parent |
| 2026-12-03 | Architect (pass 5, native SBOM) | S23: a cargo spec with `sbom:` and no command gets a dependency SBOM from `cargo cyclonedx` on the build leg (`bundle-{V}-{slug}.cdx.json`, `sbom_sha256`); the `.crate`-only minimal document is withdrawn; `-Z sbom` named as successor |
| 2026-12-03 | Architect (pass 6, owner rulings) | Cross builds possible from v1: S18 rewritten, build host from the parent's L13, `legs.<p>.build.runner`, rendering rules 1, 2 and 7, C8 runner column, scrub checked against cross-compiler variables, `cross`/`vendor` withdrawn from the `requires` vocabulary; OQ1 ruled (Decision 3 (iv), vendor split rejected), OQ2 ruled (A′, plan stays declarative, tripwire withdrawn), OQ3 ruled (channel resolution with `cargo.toolchain_file` and the source's toolchain file, `channel_origin`); third golden; companion design revision unblocked |
| 2026-12-03 | Builder (pass 7, record move) | The generic contract moved to `adr_build_legs.md` § Shared build-leg contract; this record keeps the cargo-only rules (S1, S5, S10, S11, S13, S14, S16, S18, S19, C1, C2, C5, C7, C8, C10, Decisions 1, 3, 4) and one pointer per moved section |
