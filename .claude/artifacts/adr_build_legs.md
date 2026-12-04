# ADR: Build legs — packages the mirror builds, with `cargo` and `build.command` as the two build kinds

<!--
Architecture Decision Record
Filename: artifacts/adr_build_legs.md
Owner: Architect (/architect, 2026-12-03)
Handoff to: /swarm-plan → /swarm-execute
Format: MADR. Child record: adr_cargo_source_kind.md (the cargo build kind)
-->

## Metadata

**Status:** Proposed
**Date:** 2026-12-03
**Deciders:** Michael Herwig
**GitHub Issue:** N/A
**Related records:** [`adr_cargo_source_kind.md`](./adr_cargo_source_kind.md) (child: the cargo build kind; it keeps the cargo-only rules, and the generic contract rules live in § Shared build-leg contract below), [`system_design_cargo_source_kind.md`](./system_design_cargo_source_kind.md) (companion design; its cross-references point at the homes in these two records)
**Stack Alignment:**
- [x] Decision fits existing stack (Rust 2024 + Tokio) and `.claude/rules/subsystem-mirror.md` conventions
- [x] Deviations named explicitly in *Boundary and convention violations*
**Domain Tags:** pipeline | spec | source | ci | security
**Supersedes:** the scope ruling of 2026-11-08 in `.agents/discussions/cargo-native-build.md` ("cargo + named seams for tier 2 and tier 3; both get their own follow-up ADRs"). Tier 3 is designed here. Tier 2 stays a named seam.
**Superseded By:** N/A

Verified against `origin/main` `e8657d2` and ocx `fdeaac62` unless a line says otherwise.

### Classification

| Axis | Value |
|---|---|
| Tier | xhigh |
| Blast radius | The `mirror.yml` spec (`build:`, `platforms.<p>.build`), `plan.json` v5, the `pipeline prepare/push` CLI, the GitHub render. Crates: `ocx_mirror_spec`, `ocx_mirror_pipeline`, `ocx_mirror_error`; root `command/package/pipeline/*`. Docs. |
| Reversibility | **One-way:** the `build:` block and its override under `platforms.<p>`, including `build.runner` and its resolution order (pass 6); the `OCX_MIRROR_BUILD_*` contract; `legs.<p>.build.toolchain` and `legs.<p>.build.runner` in `plan.json`; `build.json`'s `kind`; the `sh.ocx.mirror.build.kind` annotation. Everything the cargo record already lists as one-way stays so. **Two-way:** module layout, the GitHub render. |
| Novelty | The first operator-declared command that produces the published tree. The first time the mirror names an ocx project for a job that is not a test leg. |
| Security touch | An operator script drives an upstream build system (CMake, configure, make) on a runner. Same class as cargo's `build.rs`, under the same ruling. |

## Context

The cargo record designs one way for the mirror to publish a package nobody upstream ships as a binary: compile a crate. It named a second way, an operator-owned build script, as a seam for a later record.

**Owner ruling, 2026-12-03.**
- Generalise. A build is not a cargo feature; cargo is one kind of build.
- Cargo stays first class in `mirror.yml`. It is mature and widely used, so it keeps its own source type and parameters instead of being expressed as a script.
- A custom script is the native case. The motivating package is an LLVM build, where only a script can say what to build.
- Tools a build needs should be reachable as ocx packages.
- Most of the existing configuration must be shared. A build kind adds keys for the build step and reuses everything else.

**Owner rulings of 2026-12-03, second round (pass 6).**
- **Cross builds are possible from v1.** A build may run on a different host than its test. The spec gains a build host, `build.runner`, resolved per platform (Decision B5, L13). The mirror ships no cross toolchain: the operator brings one through `build.toolchain` or the runner image.
- **The first executed `build.command` proof is zstd, not LLVM.** `facebook/zstd` is a dependency-free C project with a CMake build, and its upstream releases carry a signed source tarball but no Linux or macOS binaries. It is cross-built with zig from a Linux build leg and tested on native runners. LLVM stays the motivating large case and is measured only if and when someone writes its spec.
- **The three open questions of the cargo record are ruled** (its Decisions 2 and 3 and its C2). A build leg may hold a read-only source credential. `plan.json` v5 stays declarative, and a job graph is rejected on principle. The Rust channel honours the source's toolchain file.

**The model.** A mirror run is four independent choices. Only the second is new.

| Axis | Decides | Values |
|---|---|---|
| Source | which versions exist, and which bytes are fetched | `github_release`, `url_index`, `pypi`, `pylock`, `cargo` |
| Build | how the fetched bytes become the package tree | none (today), `cargo`, `command` |
| Post-process | tree-to-tree edits before packaging | archive `include:`/`exclude:` today; tier 2, its own record |
| Package and publish | create, test, SBOM, sign, push | unchanged for every combination |

**What already exists** (and is therefore not designed here):
- The generic half of the contract. The cargo record's `versions[].build` marker, per-platform `prepare`, the `--bundles-dir` hand-off, push as completeness gate, the credential classes and the SBOM job were written kind-neutral in passes 2 and 3.
- An operator-command precedent with a hardened runner: `sbom.command` (`crates/ocx_mirror_pipeline/src/sbom/command.rs`), plus the older `url_index.generator` (`crates/ocx_mirror_source/src/generator.rs`).
- A way for a job to get tools from an ocx project: `platforms.<p>.toolchain`, a `{project, groups}` pair that the native test leg hands to `setup-ocx` (`crates/ocx_mirror_spec/src/platforms_config.rs:85-93`, `templates/workflow.yml:110-115`).
- A file subset over an extracted archive: `package::filter_members` (`crates/ocx_mirror_pipeline/src/package.rs:62`).

**What is missing.**
- The build step is cargo-shaped in the plan (`MirrorTask.build: Option<CargoBuild>`), and pass 2 refused an enum because only one arm existed. A second arm now exists.
- There is no spec surface for a script build.
- No build leg can name the tools it needs. The cargo record chose "runner image only" and rejected ocx-provisioned tools for v1.

## Decision Drivers

- **G1–G4 of the cargo record** stand: one pasteable command per job, renderer neutrality, one discovery system, owner inputs.
- **G5, shared configuration** (owner, 2026-12-03). A build kind may add keys only for the build step. Every other key keeps its meaning. This is a gate.
- **G6, two consumers before the contract freezes.** `plan.json` v5 and the hand-off layout are one-way doors. Designing both kinds first is what shows a rule to be generic.
- **Cargo keeps its plan-time fail-closed pre-read.** The mirror reads the crate manifest before any build minute. A script cannot offer that, so cargo must not be reduced to a script.
- **YAGNI.** A second kind justifies an enum. It does not justify a plug-in system.
- **Boring technology.** Prefer the tool-loading mechanism the fleet already runs over a new one.

## Industry Context & Research

No new research artifact was written for this record. The companion artifacts are those of the cargo record, plus [`research_slim_llvm_package_size.md`](./research_slim_llvm_package_size.md). The conventions below are cited from prior knowledge of their documentation and were not re-read in this pass.

Every established packager gives a recipe the same small contract: a source directory, an install prefix, a version, and nothing else guaranteed.
- conda-build: `SRC_DIR`, `PREFIX`, `PKG_VERSION`, with `build.sh` and `bld.bat` as separate per-OS scripts ([environment variables](https://docs.conda.io/projects/conda-build/en/latest/user-guide/environment-variables.html)).
- nixpkgs: `$src` and `$out` ([stdenv](https://nixos.org/manual/nixpkgs/stable/#chap-stdenv)).
- Arch: `$srcdir` and `$pkgdir` ([PKGBUILD](https://wiki.archlinux.org/title/PKGBUILD)).

Two points carry over. The contract is environment variables plus an exit code, not flags. And a per-OS script is normal, which is why the per-platform override exists (L4).

## Considered Options

### Decision B1 — scope

The owner ruled on 2026-12-03. The table records the verdict and is not scored.

| Option | Verdict |
|---|---|
| Cargo only, script build in a later record (the state after pass 3) | Superseded. The contract would freeze with one consumer. |
| **Generic build legs, with `cargo` and `command` designed together** | **Chosen.** |
| Script build only, with cargo written as a script by each operator | Rejected. Cargo loses first-class status and the plan-time pre-read (lib-only crates, filtered bins and a missing lock are refused before any runner is paid for). |

### Decision B2 — where a script build attaches in the spec

Scores are 1–5.

| Criterion (w) | (i) `build:` block on the existing archive sources | (ii) new `source.type: build` with its own discovery keys | (iii) a recipe file outside `mirror.yml` |
|---|---|---|---|
| G3 one discovery system | pass | **fail** (re-declares where versions come from) | pass |
| G5 shared configuration | pass | **fail** | pass |
| Existing keys keep their meaning (5) | 4 | 3 | 4 |
| Operator learns one new concept (4) | 5 | 2 | 3 |
| Validation stays in one loader (3) | 5 | 4 | 2 |
| Implementation cost (2) | 4 | 2 | 3 |
| **Weighted (/70)** | **63** | 39 | 44 |

**Chosen: (i).** A script build is an archive source whose fetched asset is source code, plus a `build:` block. `github_release` or `url_index` still decide which versions exist. `assets`, `asset_type`, `verify`, `versions` and `platforms` keep their meaning. The one shift is stated outright: for a build, `asset_type` describes the fetched source archive, so `strip_components`, `include:` and `exclude:` trim the source, not the package.

### Decision B3 — how a build leg gets its tools

Scores are 1–5.

| Criterion (w) | T1 runner image only (cargo record, pass 2) | T2 the leg activates an ocx project group; the mirror declares which | T3 `prepare` activates the group for its own children (`ocx env --format json`, or an `ocx exec` wrapper) |
|---|---|---|---|
| Tools are versioned and lock-pinned (5) | 1 | 5 | 5 |
| Reuses an existing config type and mechanism (4) | 5 | 5 | 3 |
| The job command is identical on every CI (4) | 5 | 4 | 5 |
| New frozen surface between mirror and ocx (3) | 5 | 5 | 2 |
| Fails closed before build minutes (3) | 2 | 3 | 5 |
| Implementation cost (2) | 5 | 4 | 2 |
| **Weighted (/105)** | 76 | **93** | 82 |

**Chosen: T2.**
- The spec names a `{project, groups}` pair with the existing `ToolchainConfig` type. `plan.json` carries it per platform. The renderer activates it for the build leg, exactly as the native test leg is activated today.
- On GitHub that is `setup-ocx`'s `project:` and `groups:` inputs. On any other CI it is one wrapper around the same command: `ocx exec -g default,build -- ocx-mirror package pipeline prepare …`. Both put the group's tools on `PATH` for `prepare` and so for its children. Two consequences of the wrapper, found while revising the companion design (2026-12-03): `ocx exec` resolves its command only among the project's packages, so the project's `default` group must provide `ocx-mirror` itself; and `ocx exec` strips `OCX_AUTH_*` from the child, so a `prepare` that needs such a credential for its own source fetch (a private cargo index, cargo record S14) does not receive it through the wrapper. That combination (non-GitHub CI, build toolchain, private index) is a documented limitation, not a design gap: the operator of such a CI writes the job, and supplies the index credential another way. The companion design names a netrc fallback, unverified.
- The mirror adds no spawn. Today it never runs `ocx exec` and loads no project environment for a child (`crates/ocx_mirror_pipeline/src/ocx_cli.rs:45-64` only forwards variables).
- **Why not T3.** It needs either the JSON of the project-tier `ocx env`, whose schema was not verified, or an `ocx exec` wrapper around each child. `ocx exec` resolves the command only against the composed packages' `PATH`, never the ambient one (ocx `crates/ocx_cli/src/command.rs:415-418`), so `rustup`, `bash` or `pwsh` from the runner image would not be found. T3 stays a named follow-up, because a self-activating `prepare` is the better end state.
- **What `ocx exec` gives a build leg** (read at ocx `fdeaac62`; the `setup-ocx` action was not read). A lock is required (`lock_missing` 78, `lock_stale` 65), a tool with no build for the host is refused (`no_host_leaf` 78), and `ocx exec` strips `OCX_AUTH_*` from the child.

### Decision B4 — the child environment of a script build

| Option | Verdict |
|---|---|
| **The deny-list scrub (S12, and the scrub list of C5, both in § Shared build-leg contract), shared by both kinds** | **Chosen.** A CMake build needs the operator's environment as much as cargo does: proxies, compiler variables, the Windows system variables, the macOS SDK variables. One scrub for both kinds is one thing to test. |
| The five-name allowlist of `sbom/command.rs` | Rejected for builds. It suits a scanner and breaks a compiler. |
| `ocx exec --clean` | Rejected. It leaves only the composed variables plus `SystemRoot`, and it presupposes T3. |

The read-credential exception of cargo's `cargo fetch` step has no counterpart here: the script's own environment carries no token. The leg may still hold a `source-read` credential for the mirror's own source fetch. The owner ruled on 2026-12-03 that this is acceptable for every build kind (§ Security), so the same-user residual the cargo record accepts applies to command builds too.

The scrub removes credentials only. It leaves every compiler and linker variable in place (`CC`, `CC_<triple>`, `AR_<triple>`, `CARGO_TARGET_<TRIPLE>_LINKER`, `CFLAGS`), because none of them matches an exact scrub name, the `OCX_AUTH_*`/`COSIGN_*` prefixes or the `_TOKEN`/`_PASSWORD`/`_SECRET` suffixes. Nor is any of them among `ocx_env::credential_keys()`, which names five `OCX_*` variables (`external/ocx/crates/ocx_env/src/tests.rs:194-206`, read at the worktree's submodule pointer). A cross toolchain that configures the build through such variables therefore reaches the build child intact.

### Decision B5 — where a build leg runs (pass 6)

The owner ruled on 2026-12-03. The table records the verdict and is not scored.

| Option | Verdict |
|---|---|
| One host for build and test, `platforms.<p>.runner` (passes 1–5: "native build per target, no cross-compilation in v1") | Superseded. Every platform paid for its own native build runner, macOS minutes included, and `windows/arm64` needed an arm64 build runner. |
| **A separate build host, resolved per platform, with the test host unchanged** | **Chosen.** The build host defaults to the test host, so a spec that names no build host behaves exactly as before. |
| A cross build behind a must-understand `build.requires: ["cross"]` | Rejected and withdrawn. The build host is plain data in `plan.json` (`legs.<p>.build.runner`), and rule 1 of C3 names it. Why no `requires` value is needed is stated in BC3. |
| A cross toolchain built into the mirror (zig, cargo-zigbuild or xwin invoked by `prepare`) | Rejected. The mirror passes the target and nothing else. A toolchain is the operator's choice, reached as an ocx project group (B3) or from the runner image. |

The test leg always runs on `platforms.<p>.runner`, because `ocx package test` stands in for a consumer machine and needs a native host. Build and test hosts may therefore differ per platform, in any mixture: every platform built on `ubuntu-24.04` and each tested natively, or only `windows/arm64` built elsewhere.

## Decision Outcome

**Chosen:** B1 generic build legs with two kinds, B2 a `build:` block on the existing archive sources, B3 T2, B4 the shared scrub, B5 a separate build host resolved per platform (pass 6).

**Rationale.** The contract is already generic, so the change is small where it is one-way: one spec block, one environment contract, one `plan.json` field. Cargo keeps what makes it first class. A script build reuses discovery, verification, packaging, testing, SBOM, signing and push unchanged, and adds only the step between "source extracted" and "tree ready".

### Sub-decisions

| # | Decision | Chosen | Rejected | Why |
|---|---|---|---|---|
| L1 | Build step in code | `MirrorTask.build: Option<BuildStep>`, with `enum BuildStep { Cargo(CargoBuild), Command(CommandBuild) }`. Module `ocx_mirror_pipeline::build` with `build::cargo`, `build::command`, and the shared parts: child runner (S24), scrub, log relay, request digest, `build.json` writer. | the pass-2 `Option<CargoBuild>`; a `trait BuildStep` with dynamic dispatch | A closed set of two is an enum. The pass-2 objection was the single arm. |
| L2 | Spec surface | A top-level `build:` block: `command`, `runner` (pass 6), `toolchain`, `timeout_seconds`. `cargo:` keeps the cargo parameters only. `cargo.timeout_seconds` moves to `build.timeout_seconds`. | timeout and toolchain duplicated under `cargo:` | One home for what both kinds share (G5). |
| L3 | Which kind a spec is | `source.type: cargo` → cargo build, and `build.command` is refused. An archive source with `build.command` → command build. An archive source without it → no build, as today. `build:` on `pypi`/`pylock` is refused. | a `build.kind` key | The kind follows from keys that already exist. |
| L4 | Per-platform override | `platforms.<p>.build: { command?, toolchain?, runner? }`. A present field replaces the top-level one entirely, with no merge, as `platforms.<p>.tests` does. `runner` follows the same field-wise rule and adds one fallback below the top level (L13). | one script for every OS | Windows and Unix scripts differ (conda's `build.sh`/`bld.bat`). A group whose tool lacks a build for one host fails the whole activation there, so groups differ per platform too. |
| L5 | Build toolchain vs test toolchain | Separate. `build.toolchain` feeds the build leg, and `platforms.<p>.toolchain` keeps feeding the native test leg. Same type, two declarations. | reuse `platforms.<p>.toolchain` for both | The test leg stands in for a consumer machine. Build tools on its `PATH` can mask a missing runtime file, most plainly on Windows, where `PATH` is the DLL search path. |
| L6 | Source for a command build | The asset the plan resolved for the platform, fetched, verified and extracted by the existing path into `source/`. The same regex under every platform key selects one source archive for all platforms. `asset_type` must be `archive`. | a `build.source` key | Reuse. `github_release` lists uploaded assets only, not the auto-generated tarballs (`crates/ocx_mirror_source/src/github_release.rs:309-310`). An upstream without a source asset is reached through `url_index`. |
| L7 | Metadata and binaries | Command builds need `metadata:`, as every archive kind does, and `bin_scan:` behaves as for archive kinds. Cargo keeps its synthesized metadata and forced verify mode. | synthesizing metadata for scripts | The mirror cannot know what a script installs. |
| L8 | `build.json` | Adds `kind` (`cargo` or `command`). `rustc` is present for cargo only. `request_sha256` covers, for a command build: kind, version, asset digest, the effective argv, the effective toolchain, the platform key. The build host is not part of it (pass 6): the platform key names the target, and the host that produced it is not a property of the request. Push recomputes it from the plan and the spec. | the argv in `plan.json` | Push loads the spec anyway. The script's own content is covered by the mirror repository revision that `--ci-annotations` already stamps. |
| L9 | Provenance annotation | `sh.ocx.mirror.build.kind` joins `sh.ocx.mirror.rev`, with the uniform-or-`mixed` rule of S8. The `sh.ocx.mirror.cargo.*` keys stay cargo-only. | a source URL and digest annotation for command builds | YAGNI. The plan asset and the minimal SBOM already name the source. |
| L10 | SBOM | S23 holds for every build kind. `sbom.assets` is refused, because an upstream SBOM describes upstream's binary. `sbom.command` runs over the built tree, and wins when set. Without one, a kind whose recipe the mirror owns describes its own build: cargo generates a dependency SBOM on the leg (S23, pass 5). A command build describes its own build the same way (owner, 2026-12-03: an SBOM of a package the mirror builds is a build artifact, not a download): the script may write a CycloneDX JSON document to `OCX_MIRROR_BUILD_SBOM` (BC2). That file travels exactly as cargo's does, as `bundle-{V}-{slug}.cdx.json` bound by `sbom_sha256` in `build.json`, and push attests it. Only a command build whose script writes nothing falls back to the minimal document naming the fetched source, with a warning, because that document describes an input and not the built package. | the minimal document as the only answer for a command build (passes 4–6) | Nothing in S23 depends on cargo. The build knows what it linked; a scan after the fact or a note about the source archive knows less. |
| L11 | Deferred, for both kinds alike | Variants (phase 2), a rebuild counter as `build.rebuild` (phase 3), provenance attestation (phase 4), container builds, a build cache. | — | One schedule for both kinds. Cross builds left this list in pass 6 (L13). |
| L12 | Implementation order | The shared contract, then cargo (v1), then `build.command` (v1.1). `build.runner` ships in the v1 contract, but its first executed end-to-end proof is the zstd case of v1.1. In v1 it is covered only by unit and acceptance tests of the resolution and of the rendered matrix. | script first | Owner: cargo first hand. The command kind is the smaller increment once the contract exists. |
| L13 | Build host (pass 6) | **Resolution per platform `p`, first match wins:** (1) `platforms.<p>.build.runner`; (2) top-level `build.runner`; (3) `platforms.<p>.runner`. The test leg always runs on `platforms.<p>.runner`. Step 3 is a default, not a merge: label sets are never combined. The resolved value is written to `plan.json` as `legs.<p>.build.runner` (BC3). The target is always passed explicitly (cargo `--target <triple>`, the command kind's `OCX_MIRROR_BUILD_PLATFORM`), and the mirror performs no host check and supplies no cross toolchain. | one runner for build and test (passes 1–5); `build.requires: ["cross"]`; a mirror-built cross toolchain | L4 already replaces field by field, so `runner` needs no exception to it, only a third rung for the default. With the default equal to `platforms.<p>.runner`, a build spec that names no build host builds natively, as passes 1–5 designed. |

### Shared configuration (G5)

One row per existing top-level key. "Same" means the key keeps today's meaning and rules.

| Key | Cargo build | Command build |
|---|---|---|
| `name`, `target`, `versions`, `skip_prereleases`, `cascade`, `build_timestamp`, `concurrency` | same | same |
| `source` | `type: cargo` | `github_release` or `url_index`, same |
| `assets` | refused (the index names the `.crate`) | same; selects the source archive |
| `asset_type` | refused | same, `archive` only; trims the source |
| `verify` | refused (the index digest is always required) | same |
| `metadata` | optional, synthesized when absent | same (required) |
| `bin_scan` | refused, verify mode forced | same |
| `libc_lint`, `annotations`, `sign`, `notify`, `announce`, `catalog`, `ocx_mirror`, `allow_manual_edits` | same | same |
| `sbom` | same, without `assets`; with no command the build leg generates the document | same, without `assets`; with no command the script's `OCX_MIRROR_BUILD_SBOM` file is the document |
| `tests` | same, and non-empty for every platform at load | same, and non-empty for every platform at load |
| `platforms` | required; `runner` is the test host, and the build host when no `build.runner` applies (L13); `containers`, `shell`, `toolchain`, `tests` are test-leg keys as today | the same |
| `variants`, `python`, `wheels`, `wheel_scope` | refused | refused (variants: phase 2) |
| **New:** `build` | `runner`, `toolchain`, `timeout_seconds` | `command`, `runner`, `toolchain`, `timeout_seconds` |
| **New:** `cargo` | `channel` or `toolchain_file` (pass 6), `features`, `no_default_features`, `bins` | refused |
| **New:** `platforms.<p>.build` | `runner`, `toolchain` | `command`, `runner`, `toolchain` |

Spec inheritance and multi-spec files (`docs/reference/mirror-yml.md` § inheritance) treat `build` and `cargo` like any other top-level key. That section was not read in this pass.

## Technical Details — component contracts

### BC1 `mirror.yml` — the `build:` block

```yaml
name: zstd
target: { registry: ocx.sh, repository: zstd }
source: { type: github_release, … }                 # unchanged: discovers versions of facebook/zstd
assets:                                             # unchanged: one regex, every platform key
  linux/amd64:   &src ['^zstd-[0-9.]+\.tar\.gz$']   # the source tarball, not .sha256, .sig or .tar.zst
  linux/arm64:   *src
  darwin/arm64:  *src
  windows/amd64: *src
  windows/arm64: *src
asset_type: { type: archive, strip_components: 1 }  # unchanged shape; trims the source
build:                                              # NEW
  command: [uv, run, recipes/zstd.py]               # argv, no shell; one script for every platform
  runner: ubuntu-24.04                              # NEW in pass 6: every platform builds on Linux (L13)
  toolchain: { project: ocx.toml, groups: [build] } # uv, zig, cmake and ninja from ocx
  timeout_seconds: 1800
platforms:                                          # `runner` is the native test host
  linux/amd64:   { runner: ubuntu-24.04 }
  linux/arm64:   { runner: ubuntu-24.04-arm }
  darwin/arm64:  { runner: macos-15 }
  windows/amd64: { runner: windows-2025 }
  windows/arm64: { runner: windows-11-arm }
metadata: { default: metadata/zstd.json }           # unchanged
tests: [{ name: version, command: zstd --version }]
sign: …                                             # unchanged; `sbom:` needs it
sbom: { command: [syft, …] }                        # unchanged
```

The recipe reads `OCX_MIRROR_BUILD_PLATFORM`, picks the zig target for it, and drives the CMake project under `build/cmake` with zig as the C compiler, installing into `OCX_MIRROR_BUILD_OUTPUT`. Because every platform builds on Linux, no per-platform `build.command` override is needed.

**Python recipes run through `uv run` (owner, 2026-12-03).** The recipe carries its interpreter and dependency requirements in a PEP 723 inline header (`# /// script`), and `uv` comes from the build group (`ocx.sh/astral-sh/uv`, already a tool of this repository's `ocx.toml`). This is the convention the fleet's `url_index` generators already follow (`command: ["uv", "run", "scripts/generate.py"]`, read on 2026-12-03 in `ocx-contrib/mirror-hermeticbuild`). It is a documented convention, not a rule the mirror enforces: `build.command` stays a plain argv. `uv run` resolves the header's dependencies from the network on the build leg, which v1 does not isolate.

**A source that a script discovers is the same contract.** `build` is allowed on `url_index` (BC1 table below), and `url_index` already takes a `generator` (`crates/ocx_mirror_source/src/generator.rs`): an operator command that prints the url-index document, a map of version to asset file name to download URL with an optional sha256. A project with no GitHub releases, or one whose versions need custom logic, therefore needs nothing new:

```yaml
source:
  type: url_index
  generator:
    command: [uv, run, scripts/generate.py]   # prints versions, source URLs and digests
assets:
  linux/amd64: &src ['^lua-[0-9.]+\.tar\.gz$']   # matched against the file names the generator printed
  darwin/arm64: *src
asset_type: { type: archive, strip_components: 1 }
verify: { url_index_digest: require }       # existing key: a missing digest fails
build:
  command: [uv, run, recipes/lua.py]
```

The generator runs in the plan job, as today, and the recipe on the build leg. Two scripts, two phases, and neither sees the other's environment.

**What this example does not claim.** Upstream's release assets were checked on 2026-12-03 at v1.6.0: a signed source tarball `zstd-1.6.0.tar.gz` (with `.sha256`, `.sig` and a `.tar.zst`) and Windows zips only. The following is unverified:
- that zig cross-builds zstd for the darwin and windows targets; we have not run it;
- that the darwin build links without a macOS SDK on the Linux host;
- the fleet identifiers of the zig, cmake and ninja packages the `build` group names.

A zig-built Windows binary uses the GNU ABI, which the recipe chooses; the command kind has no fixed triple mapping.

| Field | Rule (violation → `SpecInvalid` 65) |
|---|---|
| `build` | Allowed with `source.type` `github_release`, `url_index` or `cargo`. Refused for `pypi` and `pylock`. |
| `build.command` | A non-empty argv with a non-empty first element. Required for a build on an archive source. Refused with `source.type: cargo`. |
| `build.toolchain` | The existing `ToolchainConfig` and its rules (`crates/ocx_mirror_spec/src/validate.rs:376-398`). Optional. |
| `build.runner` | Optional. The type and rules of `platforms.<p>.runner`: one label or a list of labels (`crates/ocx_mirror_spec/src/platforms_config.rs:119-129`). Resolved per platform by L13. |
| `build.timeout_seconds` | `60..=21600`, default 3600. |
| `platforms.<p>.build` | `command`, `runner` and `toolchain`, under the same rules. `command` is refused for cargo. |
| With a build | `platforms` is required. The effective `tests` list of every platform is non-empty. `asset_type` is `archive` for a command build. `variants` is refused. `sbom.assets` is refused. |
| `cargo.timeout_seconds` | Does not exist. `build.timeout_seconds` replaces it. |

### BC2 `build::command` — the command build step

It runs in `prepare_task`, inside the bundle permit, between `package::extract` and the chmod (`crates/ocx_mirror_pipeline/src/orchestrator.rs:940` and `:959`).

1. **Source.** The existing download and verify run unchanged. `package::extract` targets `<task>/source/` instead of `content/`, with `strip_components` and `include:`/`exclude:` as configured.
2. **Directories.** `<task>/work/` and `<task>/content/` are created empty.
3. **Command.** The effective argv is `platforms.<p>.build.command`, else `build.command`. A first element that contains a path separator resolves against the spec directory. A bare name resolves on `PATH`. No shell is involved.
4. **Working directory.** The spec directory, as for `url_index.generator`.
5. **Environment.** The process environment minus the shared scrub list, with no exception, plus:

   | Variable | Value |
   |---|---|
   | `OCX_MIRROR_BUILD_SOURCE` | absolute path of the extracted source, writable, private to the task |
   | `OCX_MIRROR_BUILD_WORK` | absolute path of an empty scratch directory |
   | `OCX_MIRROR_BUILD_OUTPUT` | absolute path of an empty directory; what the command installs there is the package |
   | `OCX_MIRROR_BUILD_VERSION` | the upstream version (`source_version`) |
   | `OCX_MIRROR_BUILD_PLATFORM` | the platform key, e.g. `linux/amd64+libc.musl` |
   | `OCX_MIRROR_BUILD_PACKAGE` | the target repository |
   | `OCX_MIRROR_BUILD_SBOM` | absolute path of a file that does not exist yet. A CycloneDX JSON document the command writes there is the package's SBOM (L10). It is read only when the spec has `sbom:` and no `sbom.command`; a file that is not a CycloneDX JSON document fails the task. What check the shipped SBOM path applies to a document was not re-read in this pass. |

   `OCX_MIRROR_BUILD_PLATFORM` names the **target**, never the host. A script must not assume that the host it runs on is the target it builds for: the build host is resolved separately (L13) and may be another OS or architecture. Whatever makes the target buildable on that host (a cross compiler, a sysroot, an SDK) comes from `build.toolchain` or the runner image, never from the mirror.

6. **Run.** Through the shared child runner: own process group, group kill, `build.timeout_seconds`. Output is relayed line by line with the prefix `build| ` and the control-character filter of the shared log relay.
7. **Verdict.** A spawn error, a non-zero exit, a timeout, or an output directory with no regular file fails the task with `ExecutionFailed` (1) and the relayed tail.
8. **Window, unchanged.** The chmod of declared binaries, `authoring-metadata.json`, `ocx package create` with `bin_scan` and `libc_lint` per spec, `reject_empty_scan`, the sidecar rename.
9. **Record.** `build.json` with `kind: "command"` (L8). `source/`, `work/` and `content/` are removed after the bundle.
10. **No resume.** As S22: a build task deletes its previous outputs first. For a command build those are `bundle.tar.xz`, `metadata.json`, `authoring-metadata.json`, `build.json`, the `asset-sha256` sidecar, `source/`, `work/` and `content/`.

`prepare --platform` is required for every entry with `build`, and for a build spec run without a plan, as S4 and C4 say.

### BC3 `plan.json` v5 — what this record adds

C3 (§ Shared build-leg contract) is the contract. This record adds the `legs.<p>.build` object with two fields, widens one sentence, and amends rendering rule 1.

| Field | Since | Contract |
|---|---|---|
| `legs.<p>.build` | 5 | Present on every platform of a spec with a build (either kind), absent otherwise. |
| `legs.<p>.build.runner` | 5 | Required inside `legs.<p>.build` (pass 6). The resolved build host of `p` (L13), a label set of the same shape as `legs.<p>.runner`. It is always written, also when it equals `legs.<p>.runner`, so a renderer never re-derives the fallback. It is a declarative fact about where the build runs, not a job and not a marker. |
| `legs.<p>.build.toolchain` | 5 | Optional `{project, groups}`. Present when the spec's effective build toolchain for `p` is set. The renderer activates that ocx project and those groups for the build-leg job of `p`, beside whatever it activates to get `ocx-mirror` itself. `groups` is the effective list. |
| `versions[].build` | 5 | Present on every non-drift entry of a build kind, cargo **or** command. |
| `versions[].build.requires` | 5 | Carries `toolchain` when the effective build toolchain is set for any platform of the entry. It is the first value v5 emits. |
| `versions[].cargo` | 5 | Unchanged: cargo only. A command build has no kind block. |

**Rendering rule 1, amended (pass 6).** A build-leg job of `(V, p)` runs on a runner carrying every label of `legs.<p>.build.runner`. Test jobs of `p` keep `legs.<p>.runner`. The amended text is in rule 1 of C3.

**Rendering rule 9.** For a build-leg job of platform `p` with `legs.<p>.build.toolchain`: activate the project. The toolchain changes how the job runs, so by the evolution rule of C3 the entry carries `requires: ["toolchain"]`, and a renderer that does not implement activation must fail the render. Without that, a runner image holding another `cmake` would build silently with unpinned tools. `prepare` and `push` accept the value: they cannot observe activation.

**No `requires` value for the build host (pass 6).** `legs.<p>.build.runner` is part of v5 from its first release, and rule 1 names it, so a v5 renderer that ignores it does not implement v5; a v4 renderer already fails at prepare (64, Decision 2). A renderer that wrongly builds on `legs.<p>.runner` cannot build the wrong thing silently, because the target is passed explicitly on every host: the leg either produces the same target from a costlier native host, or it fails, for example when a tool of the build group has no build for that host (ocx `no_host_leaf` 78). `toolchain` keeps its `requires` value because an ignored toolchain does change the output silently.

### BC4 GitHub renderer delta

C9 applies to both kinds, with these changes.
- The branch condition is "the spec has a build", not `Source::Cargo`.
- Each `units` element takes its `runner` from `legs.<p>.build.runner`, so `prepare` runs on the build host and `test` keeps the test host (pass 6).
- Each `units` element carries `ocx_project` and `ocx_groups` when the platform has a build toolchain. These are the matrix names the test leg already uses (`generate/ci/matrix.rs:253-257`). `ocx_groups` is `default` plus the declared groups, so `ocx-mirror` stays on `PATH`.
- The `prepare` job's `setup-ocx` step takes `project:` and `groups:` from the unit, and `project:` falls back to `ocx.toml` when the unit has no build toolchain (an empty `project:` disables the project load, and `ocx-mirror` with it).
- `setup-ocx` pulls every group in `groups:` but activates only `default` (it runs `ocx env --ci=github` without `-g`). A step after it, gated on the unit's `ocx_groups`, runs `ocx --project <project> env -g <groups> --ci=github`. The native test leg's `platforms.<p>.toolchain` gets the same step.
- One more golden pair, `mirror-build-command`.

### BC5 Error mapping

| Case | Variant | Exit |
|---|---|---|
| Every BC1 rule | `SpecInvalid` | 65 |
| Command build fails, times out, or leaves an empty output | `ExecutionFailed` | 1 |
| The toolchain cannot be activated | not the mirror's: `setup-ocx` or `ocx exec` fails before `prepare` starts (ocx codes 78, 65, 64) | — |
| `build.json` problems at push | C6's `build_record_missing` / `build_record_mismatch` | by verdict |

The cargo record's `CargoError` and `BuildEnvironment` stay as they are. A command build has no host tool the mirror itself requires.

### BC6 Docs

- `docs/reference/mirror-yml.md`: a `## build` section after `asset_type`, with the BC2 contract table, the kind rule (L3), the source rule (L6), the build-host resolution (L13) and the shared-configuration table. `platforms` gains `build`.
- A new how-to, `docs/build-from-source.md`: one worked script build (the zstd spec of BC1), the toolchain group, the per-OS override, a cross build from one Linux build host with native test hosts, and the "built by" wording.
- `docs/reference/plan-json.md`: `legs.<p>.build.runner`, `legs.<p>.build.toolchain`, the amended rule 1 and rule 9.
- `CATALOG.md` and the catalog wording: "built by ocx-mirror from upstream source" for every build kind.

## Shared build-leg contract

The rules below govern every build kind. They moved here from [`adr_cargo_source_kind.md`](./adr_cargo_source_kind.md) on 2026-12-03 (pass 7, the record move). The wording is the cargo record's, adjusted only where a cross-reference changed home. Rule IDs keep their names: S2, S3, S4, S6, S7, S8, S9, S12, S15, S17, S20–S24, C3, C4, C6 and C9 live in this section. S1, S5, S10, S11, S13, S14, S16, S18, S19, C1, C2, C5 (the cargo build step), C7, C8, C10 and Decisions 1, 3 and 4 stay in the cargo record, and a reference to one of them inside this section means the cargo record's. Where moved text says "the cargo record", that is `adr_cargo_source_kind.md`.

### Decision 2 — how `plan.json` describes build work (S15)

| Option | Shape |
|---|---|
| A Per-entry kind block plus a kind rule (2026-09-17 draft) | `versions[].cargo.targets {platform → triple}`. `plan-json.md` gains "an entry with `cargo` fans prepare out per platform on `legs.<p>.runner`". |
| **A′ Kind-neutral build marker (chosen; ruled 2026-12-03)** | `versions[].build: {timeout_seconds, requires?}`. A documented rule says that an entry with `build` gets one prepare per element of its `platforms`, on `legs[p].build.runner` (pass 6; `legs[p].runner` before it), with `--platform p`. Every other entry keeps v4's one-prepare-per-entry rule. Tier-3 recipes set the same marker. |
| B Flat `jobs[]` DAG (the research artifact's recommendation; rejected) | `jobs: [{id, kind, phase, needs[], requires{leg,…}, inputs[], outputs[], credentials}]`, with tests per (V, P, C). The renderer emits one job per element and refuses an unknown `kind` or `credentials` value. |
| B′ Derived `jobs[]` with the shipped grouping (rejected on principle, 2026-12-03) | Like B, but emitted by the mirror from `versions[]` and `legs`, grouped as the GitHub render groups (prepare per unit, test per (P, C), one push). |
| C `prepare[]` units (pass-1 choice; rejected) | Top-level `prepare: [{version, platforms[], leg?, timeout_seconds?, requires?}]` for every kind. Tests and push keep the `versions[] × legs` derivation. |

Scores are 1–5. Duplication is counted once, in *Frozen surface*. The GitLab job-limit row was dropped from scoring because its numbers are unverified (research gap); it is noted below.

| Criterion (w) | A | A′ | B | B′ | C | Notes |
|---|---|---|---|---|---|---|
| Renderer completeness from file + doc (5) | 3 | 4 | 5 | 5 | 4 | A′/C leave fan-out, test and push to documented rules; B/B′ spell every job out |
| v4 rendering rules kept (4) | 4 | 5 | 2 | 2 | 3 | A′ adds one conditional rule (two since pass 3); C replaces "one per entry"; B/B′ make the rules a parallel description |
| New build kinds and tiers need no renderer change (4) | 1 | 4 | 4 | 4 | 4 | A needs a rule per kind; pass 2 assumed a cross build needs a new `requires` value under every option (withdrawn in pass 6: the build host is plain data, `legs.<p>.build.runner`) |
| The shipped renderer consumes it at runtime (3) | 3 | 4 | 3 | 4 | 4 | A′: one `jq` projection over `versions[]` + `legs` |
| Semantic extensions fail loud (3) | 1 | 4 | 4 | 4 | 4 | valve: `build.requires` / `kind` / `requires` |
| Frozen surface (3) | 4 | 5 | 1 | 2 | 3 | A′: one optional object; C restates version and platforms per unit; B restates the test fan-out |
| Implementation cost (2) | 4 | 5 | 2 | 3 | 4 | |
| **Weighted (/120), pass 2; superseded by the pass-3 table below** | 67 | 105 | 77 | 85 | 89 | |

**Honest trade-off.**
- **Why C lost.** C was carrying `version` and `platforms` that `versions[]` already holds. Only `leg`, `timeout_seconds` and `requires` were not derivable, and A′ keeps exactly those: `leg` is implied as `p`, and the other two sit under a marker.
- **Where B′ was argued to be right (pass 2).** B′ spells out the complete job set, so it was held to be the better contract once the pipeline grew a phase the derivation rules cannot express. The owner rejected that framing in pass 6 (below).
- **The unscored GitLab note.** B lists tests per (V, P, C), so GitLab's per-job `needs` limit (50 by default, unverified) bites B first.

This is the biggest one-way door in the ADR. It was carried as OQ2 and is ruled (pass 6, below).

**Pass 3 rescore (2026-12-03).** A phase the v4 rules cannot express arrived four weeks after the pass-2 score: the `sbom` job (`4e755c0`). Two things change.
- A new criterion, weight 4: *a phase added later cannot be skipped silently by an older renderer.* Under B and B′ a renderer refuses an unknown `kind` at render time, before any runner minute. Under the marker options an old renderer ignores the new marker, and the run fails only at push.
- A′ now needs a second marker, `versions[].sbom_command` (C3), so its *Frozen surface* score drops from 5 to 4.

| | A | A′ | B | B′ | C |
|---|---|---|---|---|---|
| Pass-2 total (/120) | 67 | 105 | 77 | 85 | 89 |
| Frozen surface correction (3) | 0 | −3 | 0 | 0 | 0 |
| Phase growth, score 1–5 (4) | 2 | 3 | 5 | 5 | 3 |
| **Weighted (/140)** | 75 | **114** | 97 | 105 | 101 |

A′ still leads, and its margin over B′ fell from 20 to 9. The two score tables are kept as history. The outcome is the owner's ruling below, not the score.
- **The invariant that keeps A′ sound: push is the completeness gate.** Push checks every phase whose output it consumes against the plan. A skipped phase therefore reds the run instead of publishing less: a missing bundle is `missing_bundle`, and a missing command SBOM is `SbomCommandFailed`, which never falls through to the minimal document.

**Owner ruling, 2026-12-03 (pass 6; the former OQ2).** A′ is chosen. B′ and C are rejected, and B′ on principle: `plan.json` declares *what* is to be done, never *how*. How the plan maps to CI jobs is an implementation detail of each renderer, so a job graph should never be necessary. The pass-3 tripwire is withdrawn. A later phase adds another declarative fact to the entry or the leg, as `versions[].build`, `versions[].sbom_command` and `legs.<p>.build.runner` do, and renderers own the job mapping.

**What an old (v4) renderer does with a v5 cargo plan.** It ignores `build` and renders one prepare per entry with no `--platform`. `prepare` refuses that invocation for any entry carrying `build` (exit 64, with a message naming `versions[].build`, C4). The run fails at its first leg rather than building the wrong thing. For an existing kind without `sbom.command`, the v4 and v5 rules yield an identical job set. With `sbom.command`, v5 adds the SBOM job of rule 8. The v4 document never described that job, although the shipped GitHub render already runs it.

### Sub-decisions of the shared contract

| # | Decision | Chosen | Rejected | Why |
|---|---|---|---|---|
| S2 | `MirrorTask` seam | `build: Option<BuildStep>`, with `BuildStep::Cargo(CargoBuild)` as the cargo record's arm (pass 4; L1) (`crates/ocx_mirror_pipeline/src/mirror_task.rs:47-79`). For the `Cargo` arm, the I/O step is `cargo::fetch_crate` (the plan's own fetch), then the existing `verify` with the digest required, then `cargo::unpack_crate` into `source/`. The build writes `content/`, and the window is unchanged. Refactor commit: the field is added as `None` at every construction site, output-identical (Two Hats). | the draft's `Acquire` enum replacing `download_url`/`asset_name`/`asset_type`/`verify_config` (dropped: verify and the window are reused, so replacing four fields broke every construction site for nothing); the pass-2 `Option<CargoBuild>` (withdrawn in pass 4: the second arm, `Command`, is now designed); the generic `download` + archive extractor (uncapped, `download.rs:25-26`, and blind to entry types and package-root config) | the `.crate` is a downloaded, digest-verified archive; only its fetch and unpack need cargo-specific bounds |
| S3 | Plan carrier | The `.crate` goes in `versions[].assets[]` (one per platform, `digest = sha256:<cksum>`). Build parameters go in `versions[].cargo` (`skip_serializing_if`, the `pylock` idiom at `plan.rs:171-174`), with the marker in `versions[].build` (S15). `schema_version` goes **4 → 5**. `prepare --plan` is optional for cargo: the plan-less path computes the entry with the same function `plan` uses. `push --plan` is **required** for build kinds (64). The flag shipped in `4e755c0` and is already required for a spec with `sbom:`; build kinds join that rule. | `--plan` mandatory at prepare (the draft) | One implementation, two call sites. Push needs the planned set because per-platform legs fail partially, and a missing leg is otherwise invisible (`push.rs:151-155` derives platforms from the files present). |
| S4 | `prepare --platform` | Repeatable, for archive and build kinds: keep only tasks whose full platform key is listed. A value that is not a `spec.platforms` key → 64. A listed key the entry lacks → warning; zero tasks left → exit 0, nothing written. **Env kinds → 64**, because one invocation writes one `env-manifest.json` per version and a filtered run would overwrite it. **An entry with `build` and no `--platform` → 64.** | all kinds; cargo only | The smallest honest filter. The 64 is what makes a v4 renderer fail loud. |
| S6 | Test phase | **Unchanged in shape.** Build legs upload `bundle-{V}-{slug}`. The existing `test` job (`workflow.yml:98-164`) runs `ocx package test`, and push gates by JUnit. Two pre-existing defects are fixed for every kind as prerequisite `fix:` commits: `test.if` gains `!cancelled()` (`workflow.yml:100`), and the test body records every version's JUnit and fails after the loop instead of exiting at the first failed version (`generate/ci/matrix.rs:530-531`). | smoke test inline on the build leg | zero change to a contract three modules share |
| S7 | Rebuild policy | **Phase 3**, unchanged: `build.rebuild: N` (pass 4: shared by both build kinds) → annotation `sh.ocx.mirror.build.rebuild`, refused by `deny_unknown_fields` until then | rebuild number in the tag | the `+{timestamp}`/`_{timestamp}` stamp already is the artifact identity |
| S8 | Provenance | Index annotations (C6): `sh.ocx.mirror.rev`, `sh.ocx.mirror.build.kind` and `sh.ocx.mirror.cargo.{crate,version,cksum,features,no-default-features,channel,rustc}`. Each key holds the value every platform of the resulting index shares, or the literal `mixed`. These are pipeline claims, not attestations; `cksum` proves transport integrity of what the index named, not that the index was honest. `sh.ocx.mirror.` is reserved: a spec `annotations:` key under it is refused (65) for **every** kind. Build-provenance referrer + `cargo-auditable`: phase 4. SBOM attestation shipped in `4e755c0` (S23) | per-platform index annotations; omit-on-disagreement (draft: ocx merges index annotations with `extend`, `external/ocx/crates/ocx_oci/src/client.rs:822-826`, so an omitted key keeps a stale claim) | `mixed` is the only removal semantics `extend` allows; the durable per-platform seat is the phase-4 provenance attestation (OQ3) |
| S9 | Other commands | `package check` works: it calls the same entry function, refusals included. `package sync` and `pipeline patch` refuse cargo (64). The drift scan skips cargo (the env precedent, `plan.rs:354-365`). | host-only build in `sync` | the pipeline is the product path; drift needs the pre-read for published versions |
| S12 | Child environment | Every child (`rustup`, `rustc -V`, `cargo fetch`, `cargo install`) gets: <ul><li>cwd = the task dir (never the source tree)</li><li>`CARGO_TARGET_DIR=<task>/target` and `CARGO_TERM_COLOR=never`</li><li>the process env **minus** the scrub list (C5)</li></ul> `cargo fetch` keeps cargo's registry credentials. `cargo install` loses them and runs `--offline` with `CARGO_NET_OFFLINE=true`. | allow-list; `env_clear` | Windows cargo needs its environment, and so does every S14 knob. That is why the five-name allowlist of `sbom/command.rs` and `GeneratorEnv::Isolated` does not fit a build. The scrub is hygiene, not a boundary: same-user code can read `/proc/<ppid>/environ`. The boundary is what the job is given (S20, S21). |
| S15 | `plan.json` build work | Decision 2 A′: `versions[].build` plus the `requires` must-understand list, and since pass 3 `versions[].sbom_command`; contract in C3 | A, B, B′, C | matrix above; owner ruling of 2026-12-03 (the former OQ2): the plan stays declarative |
| S17 | Hand-off layout | `prepare --bundles-dir DIR` (all kinds) writes exactly what test, `pipeline sbom --bundles-dir` and `push --bundles-dir` read (C4). It is one-way, because `plan-json.md` documents it. | the rendered bash flatten (`matrix.rs:611-659`) | a prepare job becomes one command; existing renders keep the flatten until a separate adoption change |
| S20 | Credential classes | `none` ⊂ `source-read` ⊂ `registry-write`, documented per job type in `plan-json.md`. Discover, fetch prepare, build prepare and test → at most `source-read`. Push and patch → `registry-write`. The `sbom` job → `none`: it runs an operator command over fetched or built content with a cleared environment. Within a build prepare, only `cargo fetch` sees `source-read` (Decision 3 (iv)). | per-entry `credentials` data | Classes are fixed per job type today. A future per-entry class arrives as a `requires` value. |
| S21 | Single-host renders | Where build, test and push share a machine (cron, one Jenkins agent), the class split holds **only if the operator builds it**. The `docs/getting-started.md` non-GitHub section states it as a requirement: <ul><li>prepare, test and the SBOM command run without push credentials, as a separate OS user or in a disposable container;</li><li>that user has no write path to the push user's `HOME`, credential store, `plan.json`, or any executable push runs (`ocx`, `ocx-mirror`);</li><li>each unit gets a fresh `CARGO_HOME`/`RUSTUP_HOME` (seeded from the operator's config) or a fresh container;</li><li>`plan_sha256` is computed on the push side before any unit runs.</li></ul> | mirror-enforced sandboxing | the execution environment is the operator's (threat model); the mirror cannot build users or containers, only state what its guarantees rest on |
| S22 | Build-kind resume | **None.** A build task deletes its previous outputs and rebuilds on every invocation. | the archive resume key plus `build-request.json` (pass 1) | A resume key cannot cover operator env (`RUSTFLAGS`, cargo config), and an interrupted rebuild could leave a stale `build.json` adoptable. YAGNI: legs are ephemeral on every forge. |
| S23 | SBOM for cargo (pass 3) | `sbom:` is accepted with the shipped semantics (`crates/ocx_mirror_spec/src/sbom_config.rs`; source order upstream → command → minimal; `sign:` required). <ul><li>`sbom.assets` is refused (65). A crate has no release assets, so there is no upstream document.</li><li>`sbom:` without a command yields a **dependency SBOM generated on the build leg** (pass 5). After `cargo fetch`, and before any upstream code runs, the mirror runs `cargo cyclonedx` for the build's target and feature flags (C5 step 3). `cargo-cyclonedx` resolves through `cargo metadata` for that target and feature set, so the document lists what this build links, not the whole lock. The file travels as `bundle-{V}-{slug}.cdx.json`, bound by `sbom_sha256` in `build.json`, and push attests it with source `generated`.</li><li>`cargo-cyclonedx` on `PATH` is then a host requirement of the leg. Missing → 78, never a silent fall back to the minimal document. The fleet ships it as an ocx package, so it is one line in the build group, and this repository's own release already runs it (`ocx.toml:40`, `scripts/release_sbom.py`).</li><li>`sbom.command`, when set, wins: it runs in the `sbom` job over the built tree, unchanged, and the leg generates nothing. `OCX_MIRROR_SBOM_LOCK` stays PyPI-only in v1.</li><li>The `sbom` job is neither leg class: it runs on any host, as a fetch leg does, once per version, with credential class `none`. For a build entry it runs once per version, after every `(V, P)` prepare, failed ones included, over the bundles that exist.</li></ul> | the pass-3 minimal document naming only the `.crate` (withdrawn in pass 5: with tools reachable through `build.toolchain`, provisioning `cargo-cyclonedx` is one line in an ocx group); a mirror-owned emitter over the packaged `Cargo.lock` (a superset of what one target links, and non-domain code); Cargo's own `-Z sbom` precursor files (nightly only on 2026-12-03; stabilising it is an accepted 2026 Rust project goal, and it is the successor to adopt once stable) | The mirror owns the cargo recipe, so it can describe the build without an operator command. Attestation is the shipped path. |
| S24 | Child process control (pass 3) | Every child runs in its own process group. The whole group is killed on timeout, after exit, and on SIGINT/SIGTERM, as `sbom/command.rs` does (`process_group(0)`, `kill_group`). cargo spawns `rustc`, build scripts and linkers, and `kill_on_drop` alone leaves them running. This is the third runner after `generator.rs` and `sbom/command.rs`, so the group-kill, timeout and tail logic is first extracted from `sbom/command.rs` into one helper (a Two-Hats refactor). Off Unix the helper falls back to `kill_on_drop` on the direct child, and orphaned grandchildren there are a named gap. | `kill_on_drop` only (pass 2) | A 3600 s build that times out must not keep a runner busy. |

### C3 `plan.json` v5 (the renderer contract)

```json
{ "schema_version": 5, "has_new": true, "has_drift": false, "target": "ocx.sh/cargo-nextest",
  "versions": [{ "version": "0.9.100_20261108T120000Z", "source_version": "0.9.100", "kind": "new",
    "variant": null, "platforms": ["darwin/arm64", "linux/amd64"],
    "assets": [
      { "platform": "darwin/arm64", "asset_name": "cargo-nextest-0.9.100.crate",
        "url": "https://static.crates.io/crates/cargo-nextest/0.9.100/download", "digest": "sha256:<64 hex>" },
      { "platform": "linux/amd64",  "asset_name": "cargo-nextest-0.9.100.crate",
        "url": "https://static.crates.io/crates/cargo-nextest/0.9.100/download", "digest": "sha256:<64 hex>" } ],
    "build": { "timeout_seconds": 3600 },
    "cargo": { "crate": "cargo-nextest", "version": "0.9.100", "index": "https://index.crates.io",
      "channel": "1.89.0", "channel_origin": "spec", "features": [], "no_default_features": false, "bins": ["cargo-nextest"] } }],
  "legs": { "darwin/arm64": { "runner": ["macos-15"], "platform_slug": "darwin_arm64",
              "build": { "runner": ["macos-15"] },
              "containers": [{ "id": "_native_", "shell": "bash", "toolchain": { "project": "ocx.toml", "groups": ["default"] } }],
              "…": "unchanged" },
            "linux/amd64":  { "runner": ["ubuntu-24.04"], "platform_slug": "linux_amd64",
              "build": { "runner": ["ubuntu-24.04"] }, "…": "unchanged" } },
  "ocx_mirror_rev": null, "versions_resolved": { "min_inclusive": true, "max_inclusive": false } }
```

| Field | Since | Contract |
|---|---|---|
| `versions[].build` | 5 | Optional object. Present iff the entry's prepare is a **build leg per platform**. It is never present on a `metadata-drift` entry. |
| `versions[].build.timeout_seconds` | 5 | The bound the mirror enforces on each leg's build child (`cargo install`, or the build command). Give the job at least this, plus toolchain install and setup (GitLab's default job timeout is 60 min). |
| `versions[].build.requires` | 5 | Optional, omitted when empty. v5 emits one value, `toolchain` (pass 4; BC3). **Must-understand:** a renderer that meets a value it does not implement MUST fail the render. It must not drop the entry or run it as if the list were empty. This is the one exception to "ignore unknown fields". |
| `versions[].sbom_command` | 4 (additive), carried in 5 | Optional object, for every kind (pass 3). Present iff the spec sets `sbom.command` and the entry is not `metadata-drift`. `timeout_seconds` bounds one command run; give the job that bound times the entry's platform count, plus setup. A renderer that ignores the marker publishes nothing wrong: push then fails each package with `SbomCommandFailed`. |
| `legs.<p>.build.runner` | 5 | Defined in BC3 below (pass 6). |
| `legs.<p>.containers[].toolchain` | 5 | Optional `{project, groups}`, present only on the `_native_` entry of a platform that declares `platforms.<p>.toolchain`. It is the ocx project the native test leg loads. `groups` is the effective list, `["default"]` when none is declared. It mirrors `matrix.rs:187` and is pinned by the leg-parity test. |

**Rendering rules.** These extend `plan-json.md` § Rendering. The v4 rules stand for every entry without `build`, and rule 8 adds the SBOM job for any entry with `sbom_command`.
1. **Prepare.**
   - For an entry **without** `build`: one job on the renderer's default host, running
     `ocx-mirror package pipeline prepare --plan plan.json --version <V> --bundles-dir bundles`.
     `locks/` travels beside `plan.json` for `pypi`, as today.
   - For an entry **with** `build`: one job per `p ∈ platforms`, on a runner carrying every label of `legs[p].build.runner` (pass 6; the build host, which may differ from the test host), running the same command plus `--platform <p>`.
2. **Test (V, P, C).** It runs on `legs[p].runner`, never on the build host. It needs V's prepare job (fetch) or (V, P)'s (build). The native leg loads `containers[].toolchain` when present. Fan-out and JUnit naming are unchanged. A test job records every version's JUnit and fails after the loop.
3. **Push.** It runs after every prepare, test and SBOM job (rule 8), **including failed ones**, with `--plan plan.json`. It adds `--plan-sha256 <hex>` when the renderer carries the digest outside the artifact store. There is one push job.
4. **Credentials (S20).** Prepare and test jobs get at most `source-read`; only push and patch get `registry-write`. An SBOM job gets `none`. On a single host, S21 applies.
5. An unknown `build.requires` value fails the render.
6. Drift entries → `pipeline patch --metadata-only`, unchanged.
7. **Host requirements.** Every job needs `ocx-mirror` and `ocx`. A command build needs what its script needs (rule 9). A cargo build-leg job has further host requirements, which the cargo record states.
8. **SBOM (V)** (pass 3; absent from `plan-json.md` today for every kind). For an entry with `sbom_command`: one job on the renderer's default host, after every prepare job of V, **including failed ones**, running
   `ocx-mirror package pipeline sbom --plan plan.json --version <V> --bundles-dir bundles --out-dir sbom`.
   Push then also gets `--sbom-dir sbom`. A spec with `sbom:` and no command needs no SBOM job, and push still needs `--plan`.

**Evolution.**
- v5 is additive, and `$id` is `https://ocx.sh/schemas/plan/v5.json`.
- `versions[].sbom_command` lands additively within v4, as a prerequisite. The precedent is the per-asset `versions[].assets[].sbom`, which `4e755c0` added within v4. v5 documents both.
- A field added under `build` is ignorable unless it changes *where or how* the job runs. Such a change must add a `requires` value. The reserved vocabulary is `container` and recipe-specific capabilities, both follow-ups. `cross` and `vendor` are withdrawn (pass 6): the build host is v5 data that rule 1 names, and the vendor split is rejected (Decision 3).
- A later phase adds another declarative fact, never a job list (Decision 2, owner ruling of 2026-12-03). Renderers own the mapping from facts to jobs.
- `prepare` and `push` themselves refuse a `requires` value they do not implement, with `PlanError` 65 before any download or registry call. v5 implements one, `toolchain`, which they accept (pass 4).
- A v4 renderer is covered by § Decision 2.
- `prepare --plan` keeps reading v4 documents for every existing kind. A cargo spec fed a plan without `versions[].cargo` or `build` → `PlanError` 65 ("regenerate: plan.json schema_version ≥ 5").
- **Path safety on read.** Before using a value in a path, `prepare` and `push` check that every `versions[].version` matches `^[0-9A-Za-z][0-9A-Za-z._+-]{0,127}$`, and that every platform is a `spec.platforms` key. Else `PlanError` 65.

### C4 `prepare` CLI

```
ocx-mirror package pipeline prepare --version V [--plan plan.json] [--platform KEY]... [--bundles-dir DIR] [--work-dir D] [--spec S]
```
- **`--platform` (S4).** Applies to archive and build kinds; env kinds → 64.
  - An entry with `build`, or a spec with a build (cargo or `build.command`) run without a plan, with no `--platform` → 64. The message names `versions[].build` ("builds per platform: pass --platform, one prepare per platform").
  - A value that is not a `spec.platforms` key → 64.
- **`requires` and path safety (C3).** Checked before any download.
- **Without `--plan` (cargo).** Discovery and pre-read for `V` run through the plan's own entry function, so refusals are identical to `plan`'s.
- **`--bundles-dir DIR` (all kinds).** After a successful prepare, `prepare` copies each prepared task into the layout that test and `push --bundles-dir` read:
  - archive and build kinds: `DIR/bundle-{V}-{slug}.tar.xz` and `DIR/bundle-{V}-{slug}-metadata.json`;
  - build kinds additionally: `DIR/bundle-{V}-{slug}-build.json`;
  - with `sbom:` in the spec: `DIR/bundle-{V}-{slug}.asset-sha256.json`, the sidecar the rendered flatten copies today, for a command build. A cargo build without `sbom.command` writes `DIR/bundle-{V}-{slug}.cdx.json` instead; with `sbom.command` it writes neither, because the SBOM job generates the document over the built tree (S23);
  - env kinds: the version subtree as `DIR/{V}/…`.

  `{V}` is the plan's `versions[].version` verbatim, and `{slug}` is `platform_key_slug(key)` (`crates/ocx_mirror_spec/src/platform_keys.rs:118`). Same-named files are overwritten, and nothing else in `DIR` is touched. A failed prepare writes nothing to `DIR`.
- **Work dir.**
  - The layout is unchanged: `{work_dir}/{V_SLUG}/{slug}/{bundle.tar.xz, metadata.json, authoring-metadata.json}`, plus `build.json` for build kinds, and, when the spec has `sbom:`, `bundle.asset-sha256.json` (or `bundle.cdx.json` for an SBOM the build leg produced, either kind).
  - `manifest.json` keeps today's semantics: it lists the bundles this invocation wrote, so with `--platform` it lists only those. It has no production reader; only tests read it.
  - Two concurrent `prepare` processes on one work dir stay unsupported, as today.
- **Build kinds: no resume (S22).** A build task deletes its previous `bundle.tar.xz`, `metadata.json`, `authoring-metadata.json`, `build.json`, `bundle.asset-sha256.json`, `bundle.cdx.json`, `source/`, `target/` and `content/` before fetching. After the bundle, `source/`, `target/` and `content/` are removed, as `content/` already is (`orchestrator.rs:1010`).

### Shared parts of C5 — child scrub, log relay and `build.json`

The cargo build step (C5) stays in the cargo record. These three parts of it are shared by every build kind. The command kind uses them through BC2 and L8.

**`build.json` record.** `prepare_version` writes it once the bundle digest is known (`orchestrator.rs:416`), beside the `manifest.json` write (`orchestrator.rs:427-444`):

   ```json
   {"version": "<tag>", "platform": "<full key>", "kind": "cargo", "sha256": "<64 hex>", "request_sha256": "<64 hex>", "rustc": "<line>"}
   ```

With a leg-generated SBOM (S23) the record also carries `sbom_sha256`. `request_sha256` is computed by `build::request_digest`, the one function both prepare and push call. The cargo request fields are in the cargo record's C5 step 8, and the command request is L8.

**Scrub list.** Hygiene, not a boundary. It is removed from every child's env, with the exceptions in the cargo record's C5 child-environment table:
- exact names: `GH_TOKEN`, `GITHUB_TOKEN`, `ACTIONS_RUNTIME_TOKEN`, `ACTIONS_ID_TOKEN_REQUEST_TOKEN`, `ACTIONS_ID_TOKEN_REQUEST_URL`, `GITHUB_ENV`, `GITHUB_PATH`, `GITHUB_OUTPUT`, `GITHUB_STATE`, `CI_JOB_TOKEN`, `CI_JOB_JWT`, `CI_JOB_JWT_V2`, `CI_REGISTRY_PASSWORD`, `CI_DEPLOY_PASSWORD`, `CI_REPOSITORY_URL` (it embeds the job token), `OCX_ANNOUNCE_TOKEN`, `OCX_MIRROR_DISCORD_HOOK`, `CARGO_REGISTRY_TOKEN` (a crates.io *publish* token, never needed to read), `SIGSTORE_ID_TOKEN`;
- prefixes: `OCX_AUTH_*`, `COSIGN_*`;
- the pattern: any name ending `_TOKEN`, `_PASSWORD` or `_SECRET`;
  - *Implementation note, 2026-12-04 (decision D16).* The shipped list in `crates/ocx_mirror_pipeline/src/build/scrub.rs` is wider than the list above. It adds the suffixes `_PASSWD`, `_KEY` and `_CREDENTIALS`, and the exact names `AWS_SECRET_ACCESS_KEY`, `DOCKER_AUTH_CONFIG` and `NETRC`. A build child needs none of them, and no variable this ADR requires a child to receive is removed. The `CARGO_REGISTRIES_<NAME>_TOKEN` and `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER` exception for `cargo fetch` is unchanged. This note records a divergence from the ADR text; the owner may narrow the code back to the list above.
- every variable named by the spec's `sign:` `env://NAME` refs;
- every name in `ocx_env::credential_keys()`, the list ocx keeps of credential variables a child must not inherit (the mirror already reads it at `crates/ocx_mirror_spec/src/validate.rs:645`). The exact names above are the ones that list does not cover;
- every variable an `OCX_AUTH_*` value names through an `env://` reference (`ocx_env::SecretReference::parse`). The `OCX_AUTH_*` prefix alone removes the pointer and leaves the secret. A `file://` reference cannot be scrubbed: the file stays readable to same-user code, which is the residual the owner accepted on 2026-12-03 (§ Security).

**Cross-build variables survive the scrub** (checked in pass 6). `CARGO_TARGET_<TRIPLE>_LINKER`, `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`, `CC_<triple>`, `CXX_<triple>`, `AR_<triple>` and their unsuffixed forms match no exact name, no prefix and no suffix above. `ocx_env::credential_keys()` names five `OCX_*` variables only (`external/ocx/crates/ocx_env/src/tests.rs:194-206`, at the worktree's submodule pointer). A cross toolchain configured through them therefore reaches `cargo fetch`, `cargo cyclonedx` and `cargo install` intact. The scrub needs no change for cross builds.

No API enumerates these names today. `render_sign_env` (`generate/ci/permissions.rs`) walks the `sign:` `Ref::Env` names for the renderer only. The plan lifts that walk into `ocx_mirror_spec`, so the renderer and the scrub share it.

**Log relay.** Every child's stdout **and** stderr is streamed line by line:
- split on `\n`;
- remove `\r`, every other C0 control, DEL and C1 (U+0080–U+009F), with invalid UTF-8 replaced lossily;
- prefix with `<tool>| ` (`rustup| `, `rustc| `, `cargo| `).

The last 40 lines are kept for the error, prefixed and stripped the same way. No relayed line can start a CI workflow command such as `::add-mask::` (CWE-117). Neither shipped runner sanitises its relay (`generator.rs`, `sbom/command.rs`; checked at `e8657d2`), so the filter is new code. It lives in the `build` module's relay, not in the S24 helper: the helper extraction is behaviour-preserving, and the `sbom` command keeps its unfiltered forward until a separate `fix:` moves the filter into the helper.

### C6 `push` delta

```
ocx-mirror package pipeline push --bundles-dir … --junit-dir … --write-summary … [--plan plan.json [--plan-sha256 HEX]]
```
- **`--plan`** shipped in `4e755c0` and is required when the spec has `sbom:`. It becomes required for build kinds too (64 without it). When given:
  - A **missing or empty bundles dir is zero bundles**, not an error (a missing dir errors today, `push/bundles.rs:78-83`; an empty one is already zero bundles, `push.rs:153-155`). Every planned pair is then `missing_bundle`, `run-summary.json` is written, and the exit follows the verdict.
  - Build kinds publish **only** `(V, P)` with `P ∈ versions[V].platforms` of a non-drift entry. A bundle outside that set is ignored with a warning naming it. Other kinds enumerate `versions[] ∪ bundles`, as today.
  - Every planned `(V, P)` with no bundle → `PlatformFailure { reason: "missing_bundle" }`, and V's cascade is withheld (the `push.rs:276` condition). A red build leg reads `Partial`, `any_red` is true, and the next run backfills via `backfill-partial` + `cascade_backfilled_entries`.
  - `requires` refusal, path safety, and re-validation of every `versions[].cargo` field with the C1/C2 grammars all run before any registry call.
- **`--plan-sha256 HEX`.** The plan file's sha256 must equal HEX before anything is pushed, else `PlanError` 65.
  - **What it blocks:** a build or test leg, which is upstream code holding the forge's artifact token, rewriting `plan.json` in the shared store to change what push publishes. That could mean adding a version or tag, dropping a red platform from `platforms` so a partial version cascades, or altering the `versions[].cargo` values push writes as annotations.
  - **What it does not do:** it authenticates the plan only. Bundle bytes are bound by nothing stronger than the build record (§ Security).
- **Build records** (build kinds, per `(V, P)` with a bundle). `bundle-{V}-{slug}-build.json` is parsed with `deny_unknown_fields`.
  - Absent or unparseable → `build_record_missing`.
  - Any of the following → `build_record_mismatch`: `version` ≠ V; `platform` ≠ P; `kind` ≠ the spec's build kind; `request_sha256` ≠ `request_digest` computed from the plan and the spec for (V, P); `sha256` ≠ sha256(bundle); or a `rustc` outside the C5 grammar.

  Either one withholds V's cascade. The check binds bundle, record and plan against corruption, staleness and omission. It is **not** a tamper barrier, because all three travel in the same store.
- **SBOMs** (S23). The shipped path is unchanged. Per `(V, P)` with a bundle, push takes the `--sbom-dir` file when the spec has a command. Otherwise a cargo build supplies the leg's `bundle-{V}-{slug}.cdx.json`, which must match `build.json`'s `sbom_sha256` (else `build_record_mismatch`), and a command build supplies the same file when its script wrote one to `OCX_MIRROR_BUILD_SBOM` (parent L10), under the same `sbom_sha256` check. Only a command build without that file gets the minimal document from the plan asset and the `asset-sha256` sidecar. Either goes to `ocx package push --sbom`, which attests before any tag is written. A missing command SBOM fails that platform with `SbomCommandFailed` and withholds V's cascade.
- **`run-summary.json`.** `platforms_failed[].reason` gains `build_record_missing` and `build_record_mismatch`. `missing_bundle` is now reachable for plan-declared pairs.

### C9 GitHub renderer delta (`generate/ci.rs`, `ci/matrix.rs`, `templates/workflow.yml`)

**Prerequisites for every kind** (S6), as separate `fix:` commits that regenerate the goldens:
- `test.if: ${{ !cancelled() && … }}`;
- the test body records every version's JUnit and exits non-zero after the loop.

**For a spec with a build** (cargo here; the command kind per BC4):
1. `discover` adds two outputs:
   - `units` = `jq` over `plan.json`: every `(entry with build, p ∈ platforms)` → `{version, platform: p, platform_slug: .legs[p].platform_slug, runner: .legs[p].build.runner}` (the build host, pass 6; the `test` job keeps its own runner). The step **errors** if any entry carries a `build.requires` value other than `toolchain` (rule 5), or if `has_new` is true and `units` is empty. No maps are baked at render time.
   - `plan_sha256`.
2. The `prepare` job:
   - `strategy.matrix.include: ${{ fromJson(needs.discover.outputs.units) }}`, `runs-on: ${{ matrix.runner }}`, `fail-fast: false`;
   - `permissions: { contents: read }`; `actions/checkout` with `persist-credentials: false`; matrix values reach the shell only through `env:`; `shell: bash` (Git Bash on Windows);
   - steps: `setup-ocx` (`groups: default`, plus the unit's build toolchain when one is declared; BC4), then one step running `ocx-mirror package pipeline prepare --plan plan.json --version "$VERSION" --platform "$PLATFORM" --work-dir "$RUNNER_TEMP/ocx-mirror" --bundles-dir bundles`, then an upload of `bundle-${VERSION}-${PLATFORM_SLUG}`. There is no toolchain step and no flatten script.
3. A cargo spec always renders with `SbomHardening` (`generate/ci/sbom.rs`), the hardening a spec with `sbom:` already gets: top-level `permissions: {}`, explicit per-job permissions, and `persist-credentials: false`. Push keeps its job-level grant.
4. Push downloads `plan` and passes `--plan plan.json --plan-sha256 ${{ needs.discover.outputs.plan_sha256 }}` through `env:`.
5. With `sbom.command` (pass 3), the `sbom` job keeps its per-version matrix. It gains `!cancelled()`, and it downloads V's unit artifacts by the exact names in `units`, never by pattern. Push downloads the same exact names. Today's render assumes one `bundle-<version>` artifact per version (`tests/golden/sbom-command-keyless-ghcr.txt`), which per-unit uploads break.

Notify is byte-identical. There is a new `tests/fixtures/mirror-cargo.yml` + `tests/golden/mirror-cargo.txt`. A second pair, `mirror-cargo-sbom-command`, pins item 5. The build leg loads the repo's `default` ocx group, so that group must resolve on every build host (docs + the golden's comment). A third pair, `mirror-cargo-build-runner`, pins a spec whose `build.runner` differs from the test runners (pass 6).


## Ownership of the detailed rules

The move is done (2026-12-03, pass 7). The testable rules that govern every build kind live in § Shared build-leg contract above. The cargo record keeps the cargo-only rules and a one-line pointer for each moved section. Every S and C ID has exactly one home.

| Rule | Home | Applies to command builds |
|---|---|---|
| Decision 2, C3 (`versions[].build`, `requires`, `sbom_command`, rendering rules 1–8) | here, § Shared build-leg contract | as written, ruled by the owner on 2026-12-03, except rule 7's `rustup`, which is cargo's (the cargo record keeps it). Rule 1 runs the build on `legs.<p>.build.runner` (pass 6). A command build needs what its script needs, from the build toolchain (rule 9) and the runner image. C3's `versions[].cargo` and `versions[].assets[]` (cargo) rows stay in the cargo record. |
| Decision 3 (credentials) | the cargo record | the class split is S20 here, and the 2026-12-03 ruling is in § Security here. The fetch-then-offline options table is cargo's own; a script gets no token (B4). |
| Decision 4, S16 (build environment) | the cargo record | amended by B3 and B5 for both kinds, and those two decisions are here: the resolved build host (L13), plus an optional ocx project group. `rustup` still comes from the runner image unless the fleet mirrors it. |
| S2 (`MirrorTask` seam) | here | L1. The `Cargo` arm is described there. |
| S4, C4 (`prepare --platform`, `--bundles-dir`, the work-dir layout, no resume) | here | as written. The ancestor-cargo-project check (S11) is cargo only and stays in the cargo record. |
| S3 (plan carrier, `push --plan` mandatory), S6 (test phase), S7 (rebuild counter), S9 (other commands), S12 (child environment and scrub), S15, S17 (hand-off), S20, S21 (credential classes, single host), S22, S23, S24 | here | as written. S3's `.crate` asset and `versions[].cargo` are cargo's, and so is S12's fetch exception. |
| S8 (provenance) | here | the reserved `sh.ocx.mirror.` namespace and the uniform-or-`mixed` rule, yes. The `sh.ocx.mirror.cargo.*` keys are cargo's (L9), and the cargo record keeps the annotation overlay of C6. |
| C5 (the cargo build step) | the cargo record | cargo only, except the scrub list, the log relay and `build.json`, which are shared and live here under "Shared parts of C5". |
| C6 (push) | here | as written. Build records and the planned-only publish rule cover both kinds. Annotations: L9; the cargo overlay stays in the cargo record. |
| C7 (errors) | the cargo record | BC5 here is the command kind's mapping. |
| C9 (renderer) | here | BC4 amends it. |
| C10 (docs) | the cargo record | BC6 adds to it. |
| S19 (tiers) | the cargo record | historical. Tier 3 is this record. |
| S1, S5, S10, S11, S13, S14, S18, C1, C2, C8 | the cargo record | cargo only. S18 holds cargo's cross-build notes; the generic build host is L13 here. |

## NFR coverage

| NFR | Coverage |
|---|---|
| Scalability | As the cargo record: build-leg jobs are Σ (new versions × platforms), capped by `versions.new_per_run`. |
| Latency and cost | **Unmeasured.** The timeout cap is 21600 s. That equals GitHub's hosted job limit of six hours, so a hosted build must set less and leave room for setup; the cap serves larger and self-hosted runners. For a large build such as LLVM, hosted disk and link-time memory are the suspected limits (unverified); it is measured only if and when someone writes that spec. An operator picks a larger build host through `build.runner` without changing the test host (L13). A Linux build host for every platform is also the cost lever: macOS build minutes cost about 10× Linux (cargo record, Decision Drivers). |
| Availability | A red leg is one `missing_bundle`, backfilled next run, as for cargo. |
| Security | § Security. |
| Operability | Every relayed line carries a tool prefix: `build| ` for a command build, and `rustup| `, `rustc| ` or `cargo| ` for cargo. The mirror repository revision is on the index through `--ci-annotations`, so a published package names the recipe revision that built it. |

### Security

The 2026-09-17 ruling (cargo record § Security) covers this case: upstream build code runs on a build leg, and the leg holds no registry-write, signing, announce or webhook credential.

**Owner ruling, 2026-12-03, extending it** (the cargo record's former OQ1): a build leg of either kind may hold a read-only source credential in its job environment. The execution environment is trusted (`security-threat-model.md`), and the defence is against outside attackers, so the ruling accepts the same-user residual instead of adding a zero-secret vendor job. The existing measures stay as written and nothing is added: the shared scrub, and for cargo the `--offline` build with the token removed from its child.

| Attacker (in scope) | Path | Control |
|---|---|---|
| Upstream source author | A CMake script, configure script or generated tool that runs during the build | No write credential on the leg; the shared scrub; cwd outside the source tree; the relay filter; process-group kill |
| Same | A crafted source archive (path escape, bomb) | The existing extract path of archive kinds. It is unchanged, and so are its limits: the generic download is uncapped today (`crates/ocx_mirror_pipeline/src/download.rs:25-26`). Named, not fixed here. |
| Same | Output that reaches outside the tree or carries build-host paths | `ocx package create`'s existing checks. Embedded absolute paths (RPATH, debug info) are a quality risk, and tier 2 is where they get rewritten. |
| Registry serving a tool of the build group | A swapped package, including a cross toolchain such as zig | ocx's own lock: digests are pinned in `ocx.lock`, and a stale or absent lock stops the leg. |

The operator's script is trusted, as `url_index.generator` and `sbom.command` are. An operator who needs a secret inside the script cannot have one in v1; a `build.requires` value is the seam.

## Boundary and convention violations introduced

1. **A second meaning for `asset_type` on a build.** It describes the fetched source, so `include:`/`exclude:` trim the source and not the package. Stated in docs, not hidden.
2. **`cargo.timeout_seconds` is gone before it shipped**, in favour of `build.timeout_seconds`.
3. **Two toolchain declarations of one type** (`build.toolchain`, `platforms.<p>.toolchain`). Deliberate (L5).
4. **The mirror names an ocx project it does not load itself.** The renderer or the operator activates it (B3). A self-activating `prepare` is the follow-up.
5. **The cargo record kept the detailed generic rules until 2026-12-03. Done.** Two records with one contract between them was a liability. The generic rules moved into § Shared build-leg contract, and the cargo record now holds cargo-only rules plus a one-line pointer per moved section.
6. **A command build inherits the uncapped generic download.**
7. **`build.requires` gets its first real value** (`toolchain`), which every third-party renderer of a build spec with a toolchain must implement.
8. **Build and test may run on different hosts** (pass 6, L13). A cross-built binary is first executed on the native test leg, so a binary that links cleanly but is broken at run time is caught there, not on the build leg. The red shows up one job later than for a native build, and the build minutes are already spent.
9. **The mirror passes a target it cannot make buildable.** It ships no cross toolchain; a cross build works only when the operator's build group or runner image supplies one.

## Open questions

None. The three questions this record inherited from the cargo record were ruled by the owner on 2026-12-03 (pass 6):
- the former OQ1: a build leg of either kind may hold a read-only source credential (§ Security);
- the former OQ2: `plan.json` v5 stays declarative with the kind-neutral `versions[].build` marker and `versions[].sbom_command`. A later phase adds another declarative fact, and renderers own the job mapping. A job graph is rejected on principle. The rule is now a project principle in `AGENTS.md`, and making the built-in GitHub renderer a replaceable consumer of the published contract, with an operator renderer hook, is tracked in [#129](https://github.com/ocx-sh/ocx-mirror/issues/129);
- the former OQ3: the Rust channel honours the source's toolchain file (cargo record C2).

## Implementation Plan (phase-level)

**Before v1 starts.**
- [x] **Done 2026-12-03 (pass 7).** The generic sections of the cargo record moved into § Shared build-leg contract (see § Ownership), and the cross-references of the companion design now point at the new homes. The cargo record holds cargo-only rules. The owner rulings are in, so nothing blocks the remaining content revision of the design.

**v1, shared contract and cargo.** The cargo record's steps 0–8, with these changes: `MirrorTask.build: Option<BuildStep>` and the `build` module (L1); `BuildConfig` in `ocx_mirror_spec` with `runner`, `timeout_seconds` and `toolchain`, including the `platforms.<p>.build` overrides of `runner` and `toolchain` (L2, L4, L13); `legs.<p>.build.runner`, `legs.<p>.build.toolchain`, `requires: ["toolchain"]`, the amended rendering rule 1 and rule 9 (BC3, BC4). `build.runner` is tested in v1 by unit tests of the resolution and an acceptance or golden check of the rendered matrix; its first executed cross build is the zstd case of v1.1 (L12).

**v1.1, the command kind.**
1. [ ] Spec: `build.command`, `platforms.<p>.build.command`, the remaining BC1 rules and fixtures.
2. [ ] `build::command` (BC2), `build.json` `kind`, the request digest for command builds.
3. [ ] Plan: `versions[].build` on command entries.
4. [ ] Renderer: the branch condition, the golden pair.
5. [ ] Docs (BC6). Acceptance: a fixture source archive with a script that installs one binary, on the local harness; then the zstd case of the end-to-end table, cross-built with zig from a Linux build host and tested on native runners, through the dev channel.

**Named follow-ups:** tier 2 (post-process over the built tree, starting from `filter_members`); a self-activating `prepare` (B3 T3); `rustup` as a fleet mirror, so cargo's toolchain can come from the build group; a secret for a script behind `build.requires`; a cap on the generic download; build caching.

**Context, not a plan step.** A hermetic LLVM toolchain package (clang, lld, and sysroots such as musl, llvm-mingw and a macOS SDK) could later serve as a general cross toolchain in a build group. It would be a separate packaging project outside these records. Whether the Apple SDK may be redistributed is an unresolved licence question for it.

## Validation

- [x] Unit: every BC1 refusal has a fixture; the effective command and toolchain honour the per-platform override; no merge between levels; the kind rule (L3) over every `source.type`. — every_invalid_fixture_reports_the_diagnostics_it_declares, command_override_replaces_top_level_whole, toolchain_override_is_not_merged_with_top_level, kind_url_index_with_only_platform_command_is_command
- [x] Unit (pass 6): the build host resolves through all three rungs of L13 for both kinds; a list-valued `runner` at one rung is never combined with another rung; `legs.<p>.build.runner` is written for every platform of a build spec, also when it equals `legs.<p>.runner`, and is absent for a spec without a build. — runner_rung1_platform_build_runner_wins, runner_rung2_top_level_build_runner, runner_rung3_platform_test_runner, runner_label_sets_are_never_combined, c3_l13_leg_build_runner_written_even_when_equal, c3_archive_spec_has_no_build_anywhere
- [x] Golden (pass 6): a build spec with `build.runner` renders `prepare` on the build host and `test` on `platforms.<p>.runner`. — build_specs_render_byte_identically_to_their_goldens (mirror-cargo-build-runner.txt), discover_projects_one_unit_per_build_entry_and_platform_on_the_build_host
- [x] Unit: the command child receives the seven variables and no scrubbed name; a non-zero exit, a timeout and an empty output each fail the task; a relative first element resolves against the spec directory. — script_sees_all_seven_variables_and_no_scrubbed_secret, nonzero_exit_fails_with_relayed_tail, timeout_fails, empty_output_fails_and_nested_file_passes, relative_argv_resolves_against_spec_dir_and_bare_name_on_path
- [x] Unit: `request_sha256` changes when the argv or the toolchain changes, and is stable otherwise. — command_digest_changes_when_argv_toolchain_or_platform_change, command_digest_ignores_host_side_fields
- [x] Golden: `mirror-build-command.txt` shows the unit's `project:` and `groups:` on `setup-ocx` in `prepare`, and no secret between `prepare:` and `test:`. — build_specs_render_byte_identically_to_their_goldens (mirror-build-command.txt), build_goldens_hold_the_prepare_and_test_invariants
- [x] Acceptance: the fixture script build passes prepare, test, push; a red leg yields `missing_bundle`; `sbom: {}` attests the document the script wrote to `OCX_MIRROR_BUILD_SBOM`, and the minimal document naming the source archive when the script wrote none. — test_the_command_build_runs_validate_check_plan_prepare_push_and_publishes_the_installed_binary, test_a_recipe_failing_on_one_platform_records_missing_bundle_and_withholds_the_cascade, test_a_cyclonedx_file_the_recipe_writes_is_attested_as_the_package_sbom, test_a_recipe_that_writes_no_sbom_gets_the_minimal_document_naming_the_source
- [x] Contract: a plan with `legs.<p>.build.toolchain` rendered without activation fails in the build, not at push, and publishes nothing. — test_a_recipe_needing_a_build_group_tool_fails_on_the_leg_when_nothing_activates_it
- [x] The security review reads `security-threat-model.md` and the ruling paragraph of the cargo record first. — review r1/r2 security seat

### End-to-end, by tier of the `/e2e-test` skill

| Tier | What runs | Proves | Cannot prove |
|---|---|---|---|
| 0, acceptance harness (every PR) | Cargo: a fixture crate with one dependency on a local sparse index, real `cargo` and `rustup`, Linux only. Script: a fixture source archive and a script that installs one binary. Both through plan, prepare, test, push and SBOM against the local registry, plus the cargo record's reference script run verbatim. | Every refusal and exit code, a red leg (`missing_bundle`), a foreign `build.json`, the leg-generated SBOM, the single-host job. | Other operating systems, real runners, the rendered workflow. |
| 0 on Windows, local | The same modules against a cross-built `ocx-mirror.exe` through `scripts/windows_local.sh`. | MSVC and static-CRT behaviour before a CI round trip. | Hosted-runner images. |
| 2, dispatched fixture | New cases in the `ocx-sh/e2e-mirror` repository, one spec and one generated workflow per case, pinned to a dev build of this branch (`release.yml` `mode=dev`). Green: `cargo-build` on all six targets, `cargo-build-sbom`, `command-build`: the BC1 zstd spec, cross-built with zig from one Linux build host and tested on native runners. It is the first executed proof of the build host (L13) and of a cross build (v1.1). Red: a lib-only crate (plan exits 65 and no runner starts), one failing platform (partial version, cascade withheld, backfilled by the next dispatch). | The rendered workflow, per-platform runners, a build host that differs from the test host, tool activation, real signing and SBOM attestation, verification with `ocx package verify` and `ocx package sbom`. | A non-GitHub CI (dropped, see below). A cargo cross build: the contract allows it, and no case executes it yet. |

- The cargo modules need a host Rust toolchain. They carry the `requires_rust_toolchain` marker, stay out of the remote-cached `//test:acceptance` target, and run in the sharded native lane. The script-build fixture needs no toolchain and runs in the cached target.
- Tier 1 (the contrib fleet against a local registry) gains nothing until a fleet repository adopts a build. It keeps proving that existing specs are unaffected.
- zstd is not in the contrib fleet today. Its `e2e-mirror` case needs a build group with zig, cmake and ninja, which the fleet already mirrors as ocx packages (package identifiers unverified).
- An LLVM build is not an end-to-end gate. It stays the motivating large case and is measured only if and when someone writes its spec, in its own mirror repository.
- **No GitLab run** (owner, 2026-12-03). The dispatched GitLab child pipeline is dropped from the acceptance bar. Renderer neutrality (G2) stays a design gate. Its only executed proof is the cargo record's reference script in tier 0: a hand-written non-GitHub job that drives the pipeline from `plan.json` on one host. A real forge other than GitHub is unproven until an operator runs one.
- `e2e-mirror` itself still lives on the branch `hex/signing-dogfood-mirror`.

## Links

- [`adr_cargo_source_kind.md`](./adr_cargo_source_kind.md) — the cargo build kind, and for now the detailed generic rules
- [`adr_mirror_source_generators.md`](./adr_mirror_source_generators.md) — the first operator-declared command
- [`adr_mirror_signing.md`](./adr_mirror_signing.md) — signing and the SBOM feature
- [`security-threat-model.md`](../rules/security-threat-model.md), [`subsystem-mirror.md`](../rules/subsystem-mirror.md), [`crate-placement.md`](../rules/crate-placement.md)
- `.agents/discussions/cargo-native-build.md` — the ratified dossier whose scope ruling this record supersedes

---

## Changelog

| Date | Author | Change |
|------|--------|--------|
| 2026-12-03 | Architect | Initial record, after the owner ruling to generalise: build-step enum, `build:` block, the command kind, tools through an ocx project group, shared-configuration table |
| 2026-12-03 | Architect (pass 6, owner rulings) | Cross builds possible from v1: Decision B5, L13 build-host resolution (`platforms.<p>.build.runner` → `build.runner` → `platforms.<p>.runner`), `legs.<p>.build.runner`, amended rendering rule 1, no `requires` value for the host, scrub checked against cross-compiler variables; BC1 example is zstd cross-built with zig, the LLVM measurement step is dropped; the cargo record's OQ1–OQ3 are ruled (read credential allowed, `plan.json` stays declarative, channel honours the toolchain file); no open question remains |
| 2026-12-03 | Builder (pass 7, record move) | The shared build-leg contract moved here from the cargo record: Decision 2, S2, S3, S4, S6, S7, S8, S9, S12, S15, S17, S20–S24, C3, C4, C6, C9, and the shared parts of C5 (scrub list, log relay, `build.json` record). § Ownership rewritten as a home table; violation 5 and the "Before v1" item read as done |
| 2026-12-04 | Builder (end-to-end fix) | BC4: `setup-ocx` was read; it activates only `default`, so the renderer adds an `ocx env -g … --ci=github` step for build and test toolchains, and the build `prepare` job falls back to `project: ocx.toml`. B3's claim that `setup-ocx`'s inputs put the group on `PATH` held for pulling only |
