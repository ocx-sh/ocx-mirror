<!-- doc_type: reference -->

# CLI Reference

`ocx-mirror` mirrors upstream binary releases into OCI registries. Package-mirroring commands live under the `package` namespace and take a [`mirror.yml`][ref-mirror-yml] spec: `package sync`, `package check`, and `package validate` form the local loop, while the `package pipeline` family implements the generated CI pipeline job by job. `schema` and [`version`](#version) are top-level utilities. A sibling `registry` namespace mirrors a whole upstream index into a corporate registry instead of one tool at a time — [`registry sync`](#registry-sync) takes a [`registry.yml`][ref-registry-yml] spec. A third `dist` namespace mirrors the bootstrap layer — ocx's own release archives and the `dist.json` manifest naming them — into a generic HTTP store rather than a registry; [`dist sync`](#dist-sync) takes a [`dist.yml`][ref-dist-yml] spec.

## Global flags {#global-flags}

| Flag | Values | Description |
|------|--------|-------------|
| `--log-level <LEVEL>` | `trace`, `debug`, `info`, `warn`, `error` | Log verbosity (default: `info`) |
| `--color <WHEN>` | `auto`, `always`, `never` | When to use ANSI colors in output (default: `auto`) |
| `--format <FORMAT>` | `plain`, `json` | Output format for stdout reports (default: `plain`); goes **before** the subcommand, as in `ocx` |
| `--json` | — | Shorthand for `--format json`; combined with `--format`, the last one wins |

`--format` / `--json` is the same option group `ocx` has (`ocx_console::Format`), so `ocx-mirror --json version` reads like `ocx --json version`. Several commands also take a `--format` of their own after the subcommand (`package sync`, `package check`, `package pipeline plan`, `package pipeline sign`, `registry sync`, `dist sync`); those keep working unchanged. When both are given, the output is JSON if either asks for it. `package pipeline plan`, which prints JSON under GitHub Actions by default, prints plain under an explicit root `--format plain`.

When `--log-level` is omitted, verbosity comes from the first of `OCX_LOG_CONSOLE`, `OCX_LOG_LEVEL`, `RUST_LOG` that is set, and from `info` when none is. Those accept full [`tracing` filter directives][tracing-filter], so `RUST_LOG=info,ocx_mirror=debug,reqwest=trace` narrows the noise to the legs you are debugging — which is what to reach for when a fetch fails and the error alone does not say why. Passing `--log-level` explicitly overrides all three. Log targets are per crate (`ocx_mirror_pipeline::…`, `ocx_mirror_spec::…`, and so on), and the `ocx_mirror` prefix used above matches all of them by string prefix; a module-scoped directive instead must name the owning crate, e.g. `ocx_mirror_pipeline::registry_sync=debug`, not `ocx_mirror::pipeline::registry_sync=debug`. Log lines do not print their target (the console formatter runs `with_target(false)`), so read module names from the source tree (`crates/<crate>/src/<module>`).

[tracing-filter]: https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html#directives

## `package sync` {#sync}

Mirror packages from a spec file to an OCI registry: list upstream versions, resolve assets per platform, filter against tags already published, then download, verify, bundle (concurrent), and push (sequential by version, oldest first).

```sh
ocx-mirror package sync <SPEC> [OPTIONS]
```

| Argument / flag | Default | Description |
|-----------------|---------|-------------|
| `<SPEC>` | — | Path to the mirror spec YAML file |
| `--work-dir <DIR>` | `./.ocx-mirror` | Working directory for downloads, bundles, and intermediate artifacts. Persists between runs so failed tasks resume without re-downloading; cleaned up per task after a successful push. |
| `--dry-run` | off | Only check what would be mirrored |
| `--version <V>` | — | Only mirror specific versions. Comma-separated or repeated (`--version 3.28.0,3.29.0`). Matched against the version string extracted from the source. |
| `--latest` | off | Only mirror the highest version. Applied after all other filters. |
| `--fail-fast` | off | Stop on first failure instead of continuing |
| `--format <FMT>` | `plain` | Output format: `plain` (table + summary) or `json` |

`package sync` refuses every [build](./mirror-yml.md#build) kind, a [`source.type: cargo`](./mirror-yml.md#cargo-source) spec and a `build.command` spec alike, with exit 64. A built package is produced on CI legs, so use [`pipeline plan`](#pipeline-plan), [`prepare`](#pipeline-prepare) and [`push`](#pipeline-push).

With an [`sbom:`][spec-sbom] block, the sync attests one SBOM per pushed platform, in the order the block describes. It runs `sbom.command` in-process, for each platform with no upstream SBOM, before the push. The command runs with the operator's own trust. The environment filter [described for the command][spec-sbom-command] keeps the sync host's secrets out of its environment, but not from another process of the same user. An ambiguous upstream SBOM skips that version, and the sync exits 1 unless the version is already published.

## `package check` {#check}

Dry-run alias for [`package sync`](#sync): identical discovery and filtering, no downloads, no pushes. Accepts the same arguments and flags as `package sync` (`--dry-run` is forced on).

On a build spec, `package check` still works. It runs the same plan entry function, including its refusals, and downloads no build input beyond the `.crate` pre-read. It honours `--format`. It refuses `--version` and `--latest` with exit 64. Select versions with `versions:` in the spec instead.

```sh
ocx-mirror package check <SPEC> [OPTIONS]
```

## `package validate` {#validate}

Validate a mirror spec file — YAML schema, regex syntax, required capture groups. No network access.

```sh
ocx-mirror package validate <SPEC>
```

## `schema` {#schema}

Generate a JSON Schema for mirror types and print it to stdout.

```sh
ocx-mirror schema <TARGET>
```

| Argument | Values | Description |
|----------|--------|-------------|
| `<TARGET>` | `url-index` \| `dist` \| `plan` | Which schema to generate |

| Target | Document | `$id` |
|--------|----------|-------|
| `url-index` | The [`url_index`](./mirror-yml.md#source) source document | `https://ocx.sh/schemas/url-index/v1.json` |
| `dist` | [`dist.yml`](./dist-yml.md) | `https://ocx.sh/schemas/dist/v1.json` |
| `plan` | [`plan.json`](./plan-json.md) — the document [`pipeline plan`](#pipeline-plan) writes | `https://ocx.sh/schemas/plan/v4.json` |

## `version` {#version}

Print the `ocx-mirror` version, and with `--verbose` or the root [`--json`](#global-flags) the build provenance baked into the binary.

```sh
ocx-mirror [--json | --format <FORMAT>] version [--verbose]
```

| Flag | Default | Description |
|------|---------|-------------|
| `-v`, `--verbose` | off | Plain output only: add `host:`, `commit:`, `built:`/`target:`/`rustc:` and `ci:` rows for the provenance the build recorded |

Plain output is the bare version token (one line, for scripts). `ocx-mirror --json version` prints the document below, identical with or without `--verbose`. `version` has no `--format` of its own.

```json
{
  "version": "0.7.0-dev+20260923094225",
  "cargo_pkg_version": "0.7.0",
  "channel": "dev",
  "commit": { "sha": "…40 hex…", "short": "4da84558", "describe": "…", "dirty": false, "timestamp": "…" },
  "build": { "timestamp": "…", "profile": "release", "target": "x86_64-unknown-linux-musl", "rustc": "1.95.0" },
  "ci": { "provider": "github-actions", "run_url": "https://github.com/ocx-sh/ocx-mirror/actions/runs/…", "workflow": "…", "ref": "…", "sha": "…" }
}
```

Every key but `version` is optional and absent when the build could not record it: `cargo_pkg_version` appears only when a release or dev build overrode the version, `commit` needs a git checkout (`describe` falls back to the SHA on a checkout without tags, which is what CI builds from), `build` is recorded by CI builds, `ci` by GitHub Actions builds. A build from a source tarball prints `version` alone. The `commit.short` value is also the `rev` in the header of every workflow [`pipeline generate ci`](#pipeline-generate-ci) writes (`unknown` without a checkout).

Test builds (the acceptance suite's binary, and every Bazel build) report fixed placeholders instead — `channel: "test"`, an all-zero commit SHA, `describe: "placeholder-g00000000"`, a `https://ci.invalid/…` run URL — so the binary does not change from one commit to the next. A binary that says `channel: test` was never released.

## `package pipeline` {#pipeline}

Subcommands implementing the per-mirror CI pipeline. Each maps to one job in the workflow rendered by [`pipeline generate ci`](#pipeline-generate-ci): discover → prepare → test → push → notify. `describe`, `announce`, `patch` and `cascade` each own a standalone workflow outside that chain; the `patch` one is `workflow_dispatch` only, because it acts on an already-published mirror on a maintainer's decision; `cascade` and `announce` are dispatch too, each plus an optional schedule its spec opts into ([`cascade`][spec-cascade], [`announce`][spec-announce]). The test job runs `ocx package test` directly; everything else is an `ocx-mirror` invocation.

### `package pipeline generate ci` {#pipeline-generate-ci}

Render (or check) the CI workflow files for a mirror repository. A repository may hold several mirror specs — `--spec` repeats, once per spec (see [Multi-spec repositories][ref-multi-spec]). Each spec gets its own `mirror.yml` / `describe.yml` / `patch.yml` set, plus `cascade.yml` when it publishes rolling tags ([`cascade`][spec-cascade] left at its default, or set to a map) and `announce-from-registry.yml` when it has an [`announce:`][spec-announce] block; the repository gets exactly one `verify-generated.yml` drift guard, unless every spec sets `allow_manual_edits: true`. Generated filenames derive from where each spec sits relative to the repository root: the root spec keeps today's names byte for byte, any other spec gets every name suffixed with its own directory.

```sh
ocx-mirror package pipeline generate ci [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to a mirror spec file; repeat once per spec the repository holds |
| `--repo-root <DIR>` | the directory every `--spec` shares | Repository root the workflows are written under, and generated filenames are computed relative to |
| `--check` | off | Verify generated files are up to date; exit 65 on drift |
| `--format <FMT>` | — | Output format for diagnostics (`plain`, `json`) |

Rendering is idempotent, and does not depend on the order repeated `--spec` flags are given in. Specs with hardcoded webhook URLs or an empty `tests:` list are rejected with exit 64 before any file is written — as are two specs sharing one directory, a spec that does not resolve under `--repo-root`, and a spec path (relative to `--repo-root`) with a character outside `[A-Za-z0-9._@+/-]` or a first character `-`, since generated workflows spell it unquoted in shell commands and file names (see [Multi-spec repositories][ref-multi-spec]).

!!! warning "Do not let a bot bump versions inside generated workflows"
    The mirror repository owns its *action* pins — the drift guard normalises `uses: owner/action@<ref>` away before comparing, so a Renovate or Dependabot digest bump on a generated workflow stays green. Nothing else in those files is bot-editable. In particular the `ocx` version each workflow pins (the `version:` input to `setup-ocx`, and the release the container test legs download) comes from the renderer, so an in-place bump makes the committed file differ from what the spec renders and the drift guard fails with exit 65. Exclude generated workflows from any such rule and update the version by bumping `ocx-mirror` and re-running `generate ci`.

#### With `sbom:` {#pipeline-generate-ci-sbom}

A spec with an [`sbom:`][spec-sbom] block renders more. A spec without one renders the same files as before.

| Addition | Rendered when | Behavior |
|----------|---------------|----------|
| Hardened jobs | `sbom:` is set | A top-level `permissions: {}`, and an explicit `permissions:` block on every job. Checkouts do not persist their credential. The `setup-ocx` cache is off in `discover`, `test`, `push` and `notify`, and in `prepare` when `sbom.command` is set |
| `--plan plan.json` on the push step | `sbom:` is set | The push job downloads the `plan` artifact. The plan names each platform's upstream SBOM |
| `sbom` job | `sbom.command` is set | Needs `discover` and `prepare`, runs the [`pipeline sbom`](#pipeline-sbom) bundle form per version with `permissions: contents: read`, no secrets and no `id-token`, and uploads artifact `sbom-<version>` for one day |
| `--sbom-dir` on the push step | `sbom.command` is set | The `push` job needs `sbom`. It downloads each `sbom-<version>` by exact name with `gh run download`, which needs `actions: read`, into `.artifacts/sbom/<version>/`. It passes `--sbom-dir .artifacts/sbom`. It downloads the bundles by exact name too |
| `mode`, `tags`, `dry_run` dispatch inputs | `sbom:` is set | `mode` is `mirror` (default) or `backfill`. `tags` is a comma-separated list, empty meaning every tag the target holds. `dry_run` defaults to `true` |
| `backfill-pull` job | `sbom.command` is set | Runs only on `workflow_dispatch` with `mode: backfill`. Holds the registry credential and runs no fetched code. Permissions are `contents: read`, plus `packages: read` for a GHCR target. It runs `pipeline sbom --pull-only` and uploads the pulled packages as `sbom-backfill-content` |
| `backfill-sbom` job | `sbom.command` is set | Needs `backfill-pull`. Runs `sbom.command` over the pulled packages with `permissions: contents: read`, no secret and no registry login. It uploads `sbom-backfill` |
| `backfill` job | `sbom:` is set | Same dispatch condition, in environment `backfill`, and `needs: [backfill-sbom]` when that job exists. Runs [`pipeline sign`](#pipeline-sign) with `--tags`, and with `--sbom-dir` when `sbom.command` is set. Permissions are `contents: read`, `packages: write` for a GHCR target, and `id-token: write` under `keyless:` signing. It does not get the push job's `actions`, `checks` or `pull-requests` scopes |

Every other job gains the guard `inputs.mode != 'backfill'`, parenthesised around its existing condition, so a backfill dispatch runs only the backfill jobs. A scheduled or push-triggered run evaluates `inputs.mode` to empty and never reaches a backfill job. The `tags` input reaches a `run:` step only through `env:`, never interpolated into the script. `dry_run: true` reports what a backfill would attest and writes nothing.

The `backfill-pull` and `backfill-sbom` jobs time out after 360 minutes, because the renderer cannot know how many tags the target holds. The per-command `timeout_seconds` bounds each run of the command.

A spec with `sbom:` and no `command` renders no `sbom` or `backfill-sbom` job. The push still attests upstream or minimal SBOMs.

### `package pipeline plan` {#pipeline-plan}

Compute which versions need work. Side-effect-free: queries the upstream source and the target registry, then emits a plan document listing versions to mirror, including the resolved per-platform asset URLs.

```sh
ocx-mirror package pipeline plan [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--format <FMT>` | auto | `plain` or `json`. Without the flag, JSON is selected automatically when `GITHUB_ACTIONS=true`. |
| `--locks-dir <DIR>` | `./locks` | Directory derived PEP 751 locks are written to (`source.type: pypi` only; unused for other source types). Each pypi plan entry's `pylock` field carries a path relative to this command's working directory — the same directory `plan.json` is written to. See the [`python.lock` reference](./mirror-yml.md#python-lock). |

Alongside `new` (not yet published) and `backfill-partial` (published for some platforms, missing for others), a plan entry can carry kind `metadata-drift`: a published `(version, platform)` whose config blob no longer matches what the spec would publish today. Drift is only ever reported, never acted on — a version already scheduled as `new` or `backfill-partial` is never also reported as drifted, since its next push writes current metadata anyway.

The JSON document is `schema_version: 5` and carries a `has_drift` flag alongside `has_new`:

```json
{
  "schema_version": 5,
  "has_new": true,
  "has_drift": false,
  "versions": [
    {
      "version": "3.29.0_20260610",
      "source_version": "3.29.0",
      "platforms": ["linux/amd64"],
      "kind": "new",
      "assets": [
        {
          "platform": "linux/amd64",
          "asset_name": "cmake-3.29.0-linux-x86_64.tar.gz",
          "url": "https://github.com/...",
          "digest": "sha256:..."
        }
      ]
    }
  ],
  "target": "ocx.sh/cmake",
  "ocx_mirror_rev": "abc123...",
  "legs": {},
  "versions_resolved": { "min_inclusive": true, "max_inclusive": false }
}
```

An asset's `digest` is the digest the upstream source declared for it (`sha256:<hex>`), present only when the source declared one; `prepare --plan` verifies the download against it under [`verify:`](./mirror-yml.md#verify).
`legs` is the resolved per-platform test matrix, keyed by the
[`platforms:`](./mirror-yml.md#platforms) key verbatim: where the job runs, what
it runs in, and which tests it runs. It is what lets a renderer for a forge the
GitHub templates do not cover build the whole test fan-out without ever reading
`mirror.yml` — the full contract, field by field, is
[`plan.json`](./plan-json.md). `versions_resolved` is the version window the run
actually filtered by, after resolving
[`versions.min`/`max`](./mirror-yml.md#versions-bounds): an edge the spec does
not set emits no version key, while its inclusivity flag always travels. The
plain renderer prints the same window above the table, including on a "nothing
to do" run.

`has_new` deliberately ignores drift-only versions — the generated workflow's `discover` job gates the download-and-build jobs on it, and a drift fix has nothing to download. The `discover` job also drops every `metadata-drift` entry before building the `prepare` matrix: a drift entry carries no resolved assets, so a `prepare` leg for one would abort looking for a bundle nothing wrote. `has_drift` surfaces the finding for a human to act on with [`pipeline patch`](#pipeline-patch).

### `package pipeline prepare` {#pipeline-prepare}

Download, verify, and bundle one version across all declared platforms. Writes `{work_dir}/{tag}/{platform_slug}/bundle.tar.xz` per platform plus `{work_dir}/{tag}/manifest.json` with sizes and digests, and prints the manifest path on stdout.

`{tag}` is the **normalized tag the run publishes under** — `3.29.0_20260610` on a spec with a `build_timestamp`, variant-prefixed for a non-default variant — not the `--version` argument. The two coincide only when nothing stamps the version. `--version` itself accepts either form: the tag verbatim, or the bare upstream version it was stamped from.

```sh
ocx-mirror package pipeline prepare --version <V> [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--version <V>` | required | Version to prepare. Either the published tag (`3.29.0_20260610`, `slim-3.29.0_20260610`) or the bare upstream version it was stamped from (`3.29.0`). On a spec declaring [`variants`](./mirror-yml.md#variants) the bare form names one tag per variant, so it is **refused as ambiguous** — pass the tag. Rendering from `plan.json`? Fan out on [`versions[].version`](./plan-json.md), never `source_version`. |
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--work-dir <DIR>` | `./.ocx-mirror` | Working directory for intermediate artifacts |
| `--plan <PATH>` | — | A `plan.json` produced by [`pipeline plan`](#pipeline-plan). When set, tasks are built from the plan's resolved assets and the source is never queried — one crawl per pipeline run instead of one per prepare leg. A `metadata-drift` entry is not preparable — repair it with [`pipeline patch --metadata-only`](#pipeline-patch). Optional for a cargo spec: without it, `prepare` resolves the entry through the same function `plan` uses, so the refusals are identical. |
| `--platform <KEY>` | — | Prepare only the tasks whose full platform key is listed. Repeatable. See [Per-platform prepare](#pipeline-prepare-platform). |
| `--bundles-dir <DIR>` | — | After a successful prepare, copy each prepared task into the flat layout that `test`, [`pipeline sbom`](#pipeline-sbom) and [`push`](#pipeline-push) read. See [Bundles directory](#pipeline-prepare-bundles). |

#### Per-platform prepare {#pipeline-prepare-platform}

`--platform` applies to archive and build kinds. A build entry fans out as one prepare per platform, so each build leg runs `prepare --platform <KEY>` on its own runner.

| Case | Result |
|------|--------|
| An entry with `build`, or a build spec run without a plan, and no `--platform` | Exit 64. The message names `versions[].build` and says to pass `--platform`. |
| A value that is not a `platforms:` key of the spec | Exit 64. |
| `--platform` on an env source (`pylock`, `pypi`) | Exit 64. One invocation writes one `env-manifest.json` per version, and a filtered run would overwrite it. |
| A listed key the entry does not need | A warning. |
| No task left after filtering | Exit 0, nothing written. |

`manifest.json` lists the bundles this invocation wrote, so with `--platform` it lists only those. A build task never resumes: it deletes its previous outputs and rebuilds on every invocation.

Before any download, `prepare --plan` also checks the plan. Every `versions[].version` must match `^[0-9A-Za-z][0-9A-Za-z._+-]{0,127}$`, every platform must be a `platforms:` key, and every `requires` value must be one `prepare` implements. A violation exits 65 with `PlanError`. A spec with a build kind fed a plan whose entry lacks `versions[].build` (or `versions[].cargo` for a cargo build), or whose platform lacks `legs.<p>.build`, exits 65. Regenerate the plan with `schema_version` 5 or higher.

#### Bundles directory {#pipeline-prepare-bundles}

With `--bundles-dir DIR`, a successful prepare copies each task into `DIR`. `{V}` is the plan's `versions[].version` verbatim, and `{slug}` is the platform's [`platform_slug`](./plan-json.md#legs-fields).

| Spec | Files written |
|------|---------------|
| Archive and build kinds | `bundle-{V}-{slug}.tar.xz` and `bundle-{V}-{slug}-metadata.json` |
| Build kinds | `bundle-{V}-{slug}-build.json`, the build record |
| With `sbom:` | `bundle-{V}-{slug}.asset-sha256.json`, the digest sidecar |
| Cargo build with `sbom:` and no `sbom.command` | `bundle-{V}-{slug}.cdx.json` instead of the sidecar |
| Env kinds | The version subtree as `{V}/…` |

Same-named files are overwritten and nothing else in `DIR` is touched. A failed prepare writes nothing to `DIR`. Without `--bundles-dir`, the nested `--work-dir` layout is the only output.

### `package pipeline push` {#pipeline-push}

Aggregate JUnit results and publish passing platform packages. Single serial push driver and the sole writer of cascade tags in the pipeline: for each `(version, platform)` pair, all containers must be green for the bundle to publish.

```sh
ocx-mirror package pipeline push --bundles-dir <DIR> --junit-dir <DIR> --write-summary <PATH> [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--bundles-dir <DIR>` | required | Flat directory of `bundle-{V}-{platform_slug}.tar.xz` files, each with its sidecars `bundle-{V}-{platform_slug}-metadata.json` and, when the asset digest is recorded, `bundle-{V}-{platform_slug}.asset-sha256.json`. A build kind adds `bundle-{V}-{platform_slug}-build.json`. [`prepare --bundles-dir`](#pipeline-prepare-bundles) writes this layout. `prepare --work-dir` alone writes a nested `{V}/{platform_slug}/bundle.tar.xz` tree instead |
| `--junit-dir <DIR>` | required | Directory containing `junit-{V}-{platform_slug}-{container_id}.xml` files |
| `--write-summary <PATH>` | required | Path to write the `run-summary.json` output file |
| `--sbom-dir <DIR>` | unset | Directory of [`pipeline sbom`](#pipeline-sbom) outputs, `<DIR>/<version>/<os>-<arch>.cdx.json`. Read only when the spec names `sbom.command` |
| `--plan <FILE>` | unset | The `plan.json` the run resolved. It names each platform's upstream SBOM and downloaded asset. Required for a spec with an [`sbom:`][spec-sbom] block and for every [build](./mirror-yml.md#build) kind: exit 64 without it |
| `--plan-sha256 <HEX>` | unset | Needs `--plan`. The expected sha256 of the plan file, 64 hex digits. Push checks it before anything is published and exits 65 on a mismatch or a malformed value. See [Plan integrity](#pipeline-push-plan-sha256) |

With an [`sbom:`][spec-sbom] block, the push attests one SBOM per published (version, platform) with the spec's `sign:` signer. The source order is the upstream's own, then the `--sbom-dir` file, then the minimal generated document. A CycloneDX document is attached with `ocx package push --sign --sbom`. An SPDX one is attested after the push with `ocx package attest`. A spec with `sbom:` and no `--plan` exits 64, because without the plan a version with an upstream SBOM would get a generated one.

`--sbom-dir` is read as untrusted input. The platform is written with `/` as `-` (`linux-amd64`, `linux-amd64+libc.musl`), and `+` in a version becomes `_`. Only the directory of a version this push publishes is read. Symlinks and non-regular files are refused, and so is a file over 15 MiB, before parsing.

A spec with `sbom.command` and no `--sbom-dir` file for a pushed platform, where the upstream has no SBOM, fails that platform before its push. `run-summary.json` records the failure with exit code 65 and the slug `sbom_command_failed`. The process exit follows the push's own rules, below. The other SBOM failures are recorded the same way, each with exit code 65:

| Slug | Meaning |
|------|---------|
| `sbom_invalid` | An SBOM document is not valid CycloneDX or SPDX JSON. |
| `sbom_too_large` | An SBOM document is over its size cap. |
| `sbom_digest_mismatch` | A fetched SBOM does not match its declared digest. |
| `sbom_ambiguous` | More than one SBOM candidate matches where exactly one is required. |
| `sbom_spdx_ocx_dependencies` | An SPDX SBOM was asked to take OCX dependencies, which only a CycloneDX document can merge. |

The summary also records `sbom_sources` per version.

Exits 0 even when some versions fail — the summary records per-version outcomes. Exits 69 on registry unreachability mid-push, 74 on I/O failure reading JUnit/bundles or writing the summary. A transient push failure (exit 75) is retried with capped, jittered exponential backoff up to `concurrency.max_retries`, each attempt bounded by a timeout — see [`concurrency`][spec-concurrency] for the full policy.

#### With `--plan` {#pipeline-push-plan}

When `--plan` is given, the plan names the set of work push expects, so a missing leg is visible.

- A missing or empty `--bundles-dir` counts as zero bundles, not an error. Every planned pair is then recorded as `missing_bundle`, `run-summary.json` is written, and the exit follows the verdict.
- A build kind publishes only the `(version, platform)` pairs the plan lists for a non-drift entry. A bundle outside that set is ignored with a warning naming it.
- Push re-validates the plan before any registry call: the `requires` values, the path safety of every version and platform, and each `versions[].cargo` field.

#### Plan integrity {#pipeline-push-plan-sha256}

`--plan-sha256` blocks one attack: a build or test leg, which runs upstream code while holding the forge's artifact token, rewriting `plan.json` in the shared store. Such a rewrite could add a version or tag, or drop a red platform so a partial version cascades. It could also alter the cargo values push writes as annotations. Compute the digest where the plan is created, and pass it to push through a channel the legs cannot write.

The flag authenticates the plan only. Bundle bytes are bound by nothing stronger than the build record.

#### Build records {#pipeline-push-build-record}

For each build `(version, platform)` with a bundle, push parses `bundle-{V}-{slug}-build.json` and rejects unknown fields. The record binds the bundle, the plan and the spec against corruption, staleness and omission. It is not a tamper barrier, because all three travel in the same store. Either failure below withholds the version's cascade.

Push also stamps each pushed build package with provenance annotations under `sh.ocx.mirror.`. Every build kind carries `sh.ocx.mirror.rev`, the mirror's `{version}+{sha8}` (the bare version when no commit is baked in), and `sh.ocx.mirror.build.kind`, `cargo` or `command`. A cargo build adds `sh.ocx.mirror.cargo.crate`, `.version`, `.cksum`, `.features` (sorted, comma-joined), `.no-default-features`, `.channel` and `.rustc`.

#### `run-summary.json` failure reasons {#run-summary-reasons}

Each entry of `platforms_failed` carries a `reason` slug. These slugs come from the build path:

| Reason | Meaning |
|--------|---------|
| `missing_bundle` | A `(version, platform)` the plan declares has no bundle. Typical cause: a build leg failed. The version's cascade is withheld, and the next run backfills it. |
| `build_record_missing` | A build bundle has no `-build.json`, or the file does not parse. |
| `build_record_mismatch` | The build record disagrees with the plan or the bundle: another `version` or `platform`, a `kind` other than the spec's, a different `request_sha256`, a `sha256` that is not the bundle's, a cargo record without a valid `rustc` line, a command record that carries one, or an SBOM that disagrees with `sbom_sha256` (digest differs, the leg wrote one the record does not name, the record names one the leg did not leave, or a cargo build with `sbom:` left none). |

The SBOM slugs listed [above](#pipeline-push) are recorded the same way.

For a build without `sbom.command`, push attests the SBOM the build leg produced: `bundle-{V}-{slug}.cdx.json` for a cargo build, or the file a command script wrote to `OCX_MIRROR_BUILD_SBOM`. With `sbom.command`, push takes the `--sbom-dir` file as before.


### `package pipeline sbom` {#pipeline-sbom}

Run the spec's [`sbom.command`][spec-sbom-command] and write one CycloneDX document per (version, platform). The command contract, its environment and the failure cases are documented under [`sbom`][spec-sbom].

```sh
ocx-mirror package pipeline sbom [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--bundles-dir <DIR>` | unset | Flat directory of `bundle-<version>-<platform_slug>.tar.xz` archives, as in [`pipeline push`](#pipeline-push); PyPI sources also read `<version>/env-manifest.json`. The nested `prepare --work-dir` tree is not read. Needs `--out-dir` |
| `--out-dir <DIR>` | unset | Directory the documents are written to, `<version>/<os>-<arch>.cdx.json` |
| `--version <V>` | all | Only this version's bundles. Needs `--bundles-dir` |
| `--plan <FILE>` | unset | Plan naming the platforms that already have an upstream SBOM. Needs `--bundles-dir` |
| `--pull-only` | off | Pull the target's packages into `--content-dir` and run no command. Needs `--content-dir` |
| `--tags <T,T…>` | every tag | Tags to pull, comma separated. Every tag the target holds when absent. Needs `--pull-only` |
| `--content-dir <DIR>` | unset | Pulled packages, `<tag>/<platform>/`, for the backfill forms |

Exactly one of three forms is accepted. Any other combination exits 64.

| Form | Flags | Runs with | Effect |
|------|-------|-----------|--------|
| Bundles | `--bundles-dir` and `--out-dir`, optionally `--version` and `--plan` | No registry credentials | Runs the command for every bundle whose platform has no upstream SBOM in the plan. This is the generated `sbom` job |
| Pull | `--pull-only` and `--content-dir`, optionally `--tags` | Registry credentials | Pulls the packages with `ocx package pull`. Backfill step 1. Runs no command |
| Content | `--content-dir` and `--out-dir` | No registry credentials | Runs the command over the pulled tree. Backfill step 2 |

Every tag is validated against the OCI tag grammar before use. The verb exits 0 when every command succeeded. It exits 65 with one line per failure otherwise, and 64 when the spec names no `sbom.command`. The bundles form also exits 65 when it finds no bundle at all for the selection (none in `--bundles-dir`, or none for `--version`); the message names the directory, the version filter and the expected `bundle-<version>-<platform>.tar.xz` pattern. A bundle skipped because the plan names an upstream SBOM still counts as found.

### `package pipeline notify` {#pipeline-notify}

Post a [Discord][discord] webhook notification from `run-summary.json`. Silent (exit 0, no POST) when all versions were skipped as already existing and no test failures occurred. Reads the webhook URL from [`OCX_MIRROR_DISCORD_HOOK`][env-discord-hook] and the optional mention target from [`OCX_MIRROR_DISCORD_USER_ID`][env-discord-user-id].

```sh
ocx-mirror package pipeline notify --run-summary <PATH>
```

| Flag | Default | Description |
|------|---------|-------------|
| `--run-summary <PATH>` | required | Path to the `run-summary.json` produced by [`pipeline push`](#pipeline-push) |

### `package pipeline describe` {#pipeline-describe}

Publish catalog metadata (README + logo) to the registry by spawning `ocx package description push`. Reads the `catalog:` spec section; when the resolved README (default `CATALOG.md`) does not exist, the command logs and exits 0.

```sh
ocx-mirror package pipeline describe [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |

### `package pipeline announce` {#pipeline-announce}

Announce every tag the target repository currently holds into the index, by spawning `ocx package announce --tags-from-registry`. Additive: it cannot drop a tag the index already commits, and yank markers survive.

This is the catch-up path for a mirror that published before it gained an [`announce:`][spec-announce] block — the push job announces only what its own run wrote, so no future run ever covers that backlog. Driven by the generated `announce-from-registry.yml` workflow, which is dispatched, or run on a timer when the spec sets one.

```sh
ocx-mirror package pipeline announce [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--dry-run` | off | Write the rebuilt entry to a temporary directory and report `updated` / `unchanged` without opening a pull request |

Needs an announce credential unless `--dry-run` is set — [`OCX_ANNOUNCE_TOKEN`][env-announce-token], or under [`transport: git`][spec-announce] in a GitLab job the job's own `CI_JOB_TOKEN` — and without one `ocx` refuses with exit 80, which the command reports as exit 1 carrying that code in its message. Exits 64 when the spec has no `announce:` block — there is no index package to announce into.

**Schedule mode.** A spec that sets [`announce: { schedule: … }`][spec-announce] also gets a `schedule:` trigger on that workflow, keeping the dispatch. `dry_run` has no value outside a dispatch, so the workflow resolves `DRY_RUN` itself — `false` on a schedule event, the input's value on a dispatch — and a scheduled run therefore announces for real. A run that finds nothing new is silent: an unchanged announce commits nothing, and opens a pull request only when an earlier run stranded commits on the announce branch (`unchanged` *with* a pull request URL in the log). Green is *not* proof an announce ran: on a target other than `ghcr.io` — whose credential probe is constant — the announce step is skipped when the registry credentials are absent, and a skipped step leaves the job green, so a scheduled run on a repo whose token was never set or has been rotated looks exactly like a caught-up one. The `::notice::` from the credential check is the only signal, and on a timer nobody reads it — check it after enabling the schedule, and again after any token rotation.

### `package pipeline cascade` {#pipeline-cascade}

Repair the target repository's rolling-tag graph by spawning `ocx package cascade repair`. A cascade breaks when a push lands out of order or dies half-way: `3.29.0` is published, but `3.29`, `3` and `latest` still name the version before it, so everyone installing the unpinned name gets the older package while the registry looks complete. The repair re-points those aliases at content the registry already serves — no upstream download, no new layer.

Runs from the generated `cascade.yml` workflow, emitted for every spec that publishes rolling tags. Dispatch is always available, and its single `dry_run` input defaults to **true**, so a dispatch that changes nothing audits.

```sh
gh workflow run cascade.yml --repo <owner>/<mirror> -f dry_run=false
```

**Schedule mode.** A spec that sets [`cascade: { schedule: … }`][spec-cascade] also gets a `schedule:` trigger on that workflow, keeping the dispatch. `dry_run` has no value outside a dispatch, so the workflow resolves `DRY_RUN` itself — `false` on a schedule event, the input's value on a dispatch — and a scheduled run therefore repairs for real. A healthy one is silent green: nothing to fix, exit 0, no announce. It reds on exit 65 — findings that remain — and on exit 1 when the repair could not run at all (see the exit-code note below). Green is *not* proof a repair happened: on a target other than `ghcr.io` — whose credential probe is constant — the repair step is skipped when the registry credentials are absent, and a skipped step leaves the job green, so a scheduled run on a repo whose token was never set or has been rotated looks exactly like a healthy one. The `::notice::` from the credential check is the only signal, and on a timer nobody reads it — check it after enabling the schedule, and again after any token rotation.

```sh
ocx-mirror package pipeline cascade [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--dry-run` | off | Print the repair plan without writing a tag or touching the index |

!!! warning "Requires ocx 0.6.2 or newer"
    Three floors stack here. `ocx package cascade` does not exist before **0.5.4**, and an older binary rejects the verb as an unknown argument; until the mirror repository's pinned `ocx` reaches 0.5.4, a dispatch fails with exit 1 and a message naming the requirement. The repair is asked to record the tags it left in the registry with `--tags-file`, the one spelling push, announce and the repair share since **0.6.2** — the earlier `--announce-tags` was dropped with no deprecation window, so a 0.5.4-to-0.6.1 binary rejects the flag with exit **64**. The closing announce spawns `ocx package announce <package> --tags-file`, positional package since 0.6.1. A binary that is newer than 0.5.4 and older than 0.6.2 therefore gets further than an older one and still fails, which is the worse failure of the two.

**Exit 65 means findings remain, not that the tool broke.** A `--dry-run` whose plan is non-empty exits 65, and so does a real repair that could not re-point everything it found — both are audit results a maintainer acts on. Every other non-zero outcome (`ocx` missing the verb, a registry refusal, a failed announce) is exit 1.

**Announces what moved.** A repaired alias points at a digest the index does not know, so a run that re-pointed anything ends by announcing those tags — including a run that exited 65, because the aliases it *did* move are live either way. The announce only happens for a real repair, never a dry run, and only for a spec with an [`announce:`][spec-announce] block. An absent [`OCX_ANNOUNCE_TOKEN`][env-announce-token] is a valid configuration and degrades to a notice, exactly as in [`pipeline push`](#pipeline-push); an announce that fails after tags moved fails the command, since that is the state where the index still points at what the repair replaced.

### `package pipeline patch` {#pipeline-patch}

Correct the published metadata of versions the registry already holds, without re-downloading or re-uploading anything. Package metadata lives in the OCI config blob, never in a layer, so a fix is a manifest re-emission that re-references the existing layers by digest — the only bytes uploaded are a config blob the size of `metadata.json`. This is the retroactive counterpart to a `metadata-drift` entry in [`pipeline plan`](#pipeline-plan): fix `metadata.json` (or the spec's `metadata:` block) in the mirror repo, then run `patch` to reach every version already published under the old, wrong metadata — the alternative, deleting tags and re-mirroring, costs hours of upstream download and orphans anyone pinned to a digest.

Runs from the generated `patch.yml` workflow, which is `workflow_dispatch` only — never scheduled, and deliberately not wired to `pipeline plan`'s `has_drift` output. Whether a drift finding is worth re-emitting manifests over is a maintainer's decision; the workflow exists so that acting on it does not need registry push credentials and an index token on somebody's laptop. Dispatch it from the repository's **Actions** tab, or:

```sh
gh workflow run patch.yml --repo <owner>/<mirror> -f version=3.29.0
```

Its three inputs are this command's selection flags. `version` takes one or several versions, separated by spaces or commas, and becomes one `--version` flag each; `min_version` and `max_version` pass through. An input left empty contributes no flag at all, so dispatching with every field blank patches every published version.

```sh
ocx-mirror package pipeline patch --metadata-only [OPTIONS]
```

| Flag | Default | Description |
|------|---------|-------------|
| `--spec <PATH>` | `./mirror.yml` | Path to the mirror spec file |
| `--metadata-only` | — | Required. Republish the metadata blob and nothing else — currently the only mode. |
| `--version <VERSION>` | — | Patch this published version. Repeatable. Matches the leaf tag verbatim or by its version core, so `--version 3.29.0` selects `3.29.0_20260610` on a build-stamped mirror. Composes with `--min-version`/`--max-version` as a union. A version the registry does not publish is a usage error (exit 64), not a silent no-op. |
| `--min-version <VERSION>` | — | Lowest published version to patch, inclusive. Compared on the version core, so it covers every build stamp of the version it names. |
| `--max-version <VERSION>` | — | Highest published version to patch, exclusive. Compared on the version core, so it excludes every build stamp of the version it names. |

Omitting `--version`, `--min-version`, and `--max-version` all at once patches every published version.

`pipeline patch` refuses every [build](./mirror-yml.md#build) kind (cargo and command) with exit 64, because it has no build leg and cannot re-derive a built tree. The drift scan of `pipeline plan` skips build kinds for the same reason.

**Only leaf tags are patched.** A cascade alias (`3.29`, `3.29.0` on a build-stamped mirror, `latest`) shares its leaf's child manifests and re-cascades from it automatically once the leaf is patched, so naming an alias in `--version` is a usage error rather than a silent no-op or a wasted duplicate run.

**Idempotent.** A `(version, platform)` whose published config blob already matches what the spec would publish today is skipped — settled from the config descriptor's digest, with no registry blob fetch for the common case. There is no ledger and no stored range: the comparison against the currently published bytes is the entire mechanism, which is also why the version range lives only on this command line and not in `mirror.yml` — a stored range would need a ledger to know what it had already covered.

**Announces on success.** A run that republished anything ends by announcing (the same `--tags-from-registry` path as [`pipeline announce`](#pipeline-announce)), because the re-emitted manifests are live under digests the index does not yet know. An announce that fails after a successful patch fails the command loudly: that is the state where the index still points at digests the patch just replaced. An *absent* [`OCX_ANNOUNCE_TOKEN`][env-announce-token] does not fail it — a repository without the secret is a valid configuration, and the skip is recorded as a notice, exactly as in [`pipeline push`](#pipeline-push).

**Layer pins are never disturbed.** Layer digests are unchanged by a metadata patch, so no layer is ever orphaned; the patched manifest gets its own canonical `sha256:<hex>` tag alongside the version tag.

### `package pipeline sign` {#pipeline-sign}

Sign every published subject in the target repository that does not already carry a signature: filter first (a pure listing pass, no cryptographic verification), then sign each unsigned subject with `ocx package sign`, narrowing to a platform manifest with `-p <platform>`. Subjects are grouped by digest, so a cascade collapsing five tags onto one index is one subject, and a tag resolving to a bare manifest is itself that subject. Repeatable and convergent — a re-run signs nothing a previous run already signed. Needs a [`sign:`][spec-sign] block on the spec.

Without an [`sbom:`][spec-sbom] block, no generated workflow renders this command. Run it by hand, or add it to your own job with the four-line snippet below. With `sbom:`, the generated `backfill` job runs it, as [`generate ci`](#pipeline-generate-ci-sbom) describes.

```sh
ocx-mirror package pipeline sign [SPEC] [OPTIONS]
```

| Argument / flag | Default | Description |
|-----------------|---------|-------------|
| `[SPEC]` | `./mirror.yml` | Path to the mirror spec file |
| `--dry-run` | off | Report the filter verdict per subject and sign nothing |
| `--force` | off | Sign every subject regardless of any existing signature |
| `--identity <SAN>` | unset | Count only signatures whose certificate identity is this exact value |
| `--issuer <URL>` | unset | Count only signatures whose certificate OIDC issuer is this exact value |
| `--format <FMT>` | `plain` | Output format: `plain` (table + summary) or `json` |
| `--tags <T,T…>` | every tag | Restrict the run to these tags. Applies to signing and to SBOM backfill |
| `--sbom-dir <DIR>` | unset | Directory of [`pipeline sbom`](#pipeline-sbom) outputs used by the SBOM backfill, `<DIR>/<tag>/<os>-<arch>.cdx.json`. Ignored with a warning when the spec has no `sbom:` block |

**Skip rule.** A subject already carrying an existing signature candidate — a signature-typed referrer, the `sha256-<hex>` fallback-index entry of that type, or a `sha256-<hex>.sig` cosign sidecar; attestations (`.att`) and SBOMs (`.sbom`) are not signatures and do not count — is skipped by default. Presence alone decides that default skip: no certificate chain is built and no Rekor entry or trust policy is consulted.

**Narrowing the skip.** `--identity` and `--issuer` change what "already signed" means from *signed by anyone* to *signed by this signer*. A subject carrying only a **different** signer's signature then counts as unsigned and **is signed again** — that is the rotation case the flags exist for: after moving to a new workflow identity, an operator wants their own signature present on everything, and `ocx package sign` appends, so the older signature survives beside the new one. Both flags are exact, byte-equal matches (no glob, no regex), matching `ocx package verify`'s own `--certificate-identity`.

Five rules make the narrowing unambiguous:

- **Given together, they are AND, and both must hold on one signature.** Two signatures each satisfying one half is not a match — nothing signed the subject with the pair named.
- **A signature with no identity to read never matches.** A `sha256-<hex>.sig` cosign sidecar carries its certificate in a per-layer annotation, so there is no single identity to report and all three identity fields are absent; a bundle that cannot be parsed is the same shape. Neither satisfies `--identity` or `--issuer`, so such a subject is signed again. The direction is deliberate: a redundant signature costs one candidate slot, a wrongly skipped subject stays unsigned indefinitely.
- **Narrow on the identity this run signs as.** The re-sign converges because the signature it writes then satisfies the filter — as long as the subject holds fewer than eight signatures. At or above that, convergence is no longer guaranteed even for a correct value: `ocx` lists only the first eight referrers, in whatever order the registry returns them, so a signature this run wrote correctly may sit outside the window the next pass reads and be written again ([ocx-sh/ocx#403](https://github.com/ocx-sh/ocx/issues/403)). A value this run does not produce — another signer's, or any `--identity` against key-pair signing, which carries a public-key hint and no certificate identity — matches nothing the run can ever add, so every pass signs every subject again and walks the subject towards `ocx package verify`'s eight-candidate ceiling. Nothing here catches it: a keyless SAN is minted by the OIDC exchange inside the signing child, so it is not knowable beforehand.
- **`--force` outranks both.** It skips nothing, so there is nothing left for a narrowing flag to narrow; `--force --identity X` signs every subject, exactly as `--force` alone does.
- **Nothing is verified.** The identity and issuer come from a certificate whose chain was not checked, so the flags decide *what to sign*, never *what to trust* — `ocx package verify` remains the only answer to whether a signature is good.

**Report.** `--format json` emits the pinned batch envelope, never a bare array:

```json
{
  "summary": { "status": "partial_failure", "total": 42, "succeeded": 39,
               "failed": 2, "skipped": 1, "exit_code": 75 },
  "items": [
    { "tag": "3.28.1", "platform": null, "status": "succeeded",
      "subject": "sha256:…" },
    { "tag": "3.28.1", "platform": "linux/amd64", "status": "skipped",
      "subject": "sha256:…", "discovery": "referrers_api",
      "reason": "already_signed" },
    { "tag": "3.27.9", "platform": "linux/arm64", "status": "failed",
      "subject": "sha256:…",
      "error": { "code": "temp_fail", "exit": 75 } }
  ]
}
```

`summary.status` is one of `success`, `partial_failure`, `failure`, or `cancelled`; per-item `status` is `succeeded`, `failed`, or `skipped`; `summary.exit_code` mirrors the process exit code, which is the **worst** classified failure among `failed` items — never derived from item counts. See [Exit codes](#exit-codes) for what each carried-through code means.

Every row carries `tag`, `platform` (`null` for the index itself), `status` and `subject`. The other three are conditional: `discovery` names how an existing signature was found and so appears only on an `already_signed` skip, `reason` only on a skip, and `error` only on a failure.

**SBOM backfill.** With an [`sbom:`][spec-sbom] block, the verb also lists, per target (tag, platform), whether an SBOM attestation exists. The predicate types are `https://cyclonedx.org/bom` and `https://spdx.dev/Document`. For each missing one it produces an SBOM in the push's source order and attests it.

1. The upstream's own, re-resolved by discovery for that tag's version. A PyPI source has none. A refused SBOM reference fails that version's rows with exit 65 and never falls through. Two different upstream documents for one tag and platform fail that platform's rows the same way. Under `build_timestamp: datetime` or `date` the match ignores the build part of the published tag. Under `none` it matches the exact tag.
2. The `--sbom-dir` file.
3. The minimal generated document, carrying the target manifest digest.

The run converges: a re-run attests nothing new. `--force` adds another attestation, as it adds another signature. `--dry-run` reports and writes nothing.

The `--format json` report gains the counters `sboms_attested` and `sboms_present`, absent and not zero without `sbom:`. The plain report adds one line per planned SBOM and a closing line, `N sboms attested, N present, N would attest, N failed`. A failed attestation counts toward the exit code like a failed signature.

**Interrupting a run.** `SIGINT` (Ctrl-C) drains the batch rather than killing it: no further subject is attempted, the one in flight is abandoned, and every subject the pass never reached is reported `skipped` with `"reason": "cancelled"` so the report still accounts for all of them. `summary.status` is then `cancelled` — distinct from `partial_failure`, which means subjects actually failed. The exit code still reflects the worst failure the run did reach, so an interrupted pass that hit no failures exits 0 — stderr therefore carries a `warning: interrupted — N of M subjects were never attempted` line, so a run that stopped early is visible without parsing the envelope. Re-running is safe and signs only what is still unsigned.

The backfill runs as its own GitLab job, separate from push — a push job
with `sign:` set already signs each platform manifest inline (S-061, D2):

```yaml
# GitLab CI — keyless, ambient OIDC. mirror.yml carries
#   sign: { keyless: { fulcio: env://SIGSTORE_FULCIO_URL, rekor: env://SIGSTORE_REKOR_URL } }
sign:
  id_tokens:
    SIGSTORE_ID_TOKEN: { aud: sigstore }
  variables:
    SIGSTORE_FULCIO_URL: https://fulcio.corp.example
    SIGSTORE_REKOR_URL: https://rekor.corp.example
  script:
    - ocx-mirror package pipeline sign mirror.yml
```

## `registry sync` {#registry-sync}

Copy one or more whole upstream index sources into a corporate registry you control, and write the servable index tree that points at them: pre-flight every source (fetch its catalog, filter and expand `include`/`exclude` into destination repositories), detect destination collisions across all sources, then copy each source's packages by digest and write the index documents last. A package's root document is written only after every byte it names is confirmed at the destination, so an interrupted run never leaves a partially-visible package.

```sh
ocx-mirror registry sync [SPEC] [OPTIONS]
```

| Argument / flag | Default | Description |
|-----------------|---------|-------------|
| `[SPEC]` | `./registry.yml` | Path to the registry spec. Optional, unlike `package sync`'s required `<SPEC>` — a corporate mirror repo holds exactly one spec |
| `--dry-run` | off | Report what would be copied, and how many bytes, without copying or writing anything — the cache digest included |
| `--fail-fast` | off | Stop at the first per-package failure, overriding the spec's [`on_error:`][spec-on-error] |
| `--repair-catalog` | off | Re-derive `c/index.json` from the root documents already on disk. Wholesale — covers every root under `p/`, including ones the current filter excludes |
| `--adopt-served-index[=<DIGEST>]` | off | Record the `c/index.json` each mirror-signed source serves now as the mirror's own, then stop. Nothing is copied, signed or rebuilt, and no registry is contacted. Without a value it adopts only where no served-index record exists. With `<DIGEST>` (`sha256:` of the served catalog, repeatable) it adopts exactly the sources serving a named digest, whatever their record, and leaves the rest as `not_named`. With `--dry-run` it reports the digest and writes nothing. Cannot be combined with `--repair-catalog`. Refusals exit 78 (`adopt_served_index_refused`: no `index_sign`, a verbatim source) or 65 (`served_index_unrecognized`: the served tree cannot be adopted as it is). See [Mirror-signed mode](./registry-yml.md#mirror-signed) |
| `--cache-dir <DIR>` | `${XDG_CACHE_HOME:-~/.cache}/ocx-mirror` | Directory for the source-catalog digest, the rollback mark, the served-catalog record of a mirror-signed source, the run lock and the index lock files. Never inside `output:` |
| `--format <FMT>` | `plain` | Output format: `plain` (table + summary) or `json` |

### Index outcomes {#registry-sync-index}

Each source reports two index values: what the upstream check found and what the source serves after the run. Which served index a run produces is decided by the rule in [The served index][ref-served-index], and is not repeated here.

| Report field | Values |
|--------------|--------|
| `upstream_index` | `verified`, `unsigned`, `unchecked_present`, `unchecked_absent`, `unreachable`, or `refuted` carrying the failure's `code` and `slug` |
| `served_index` | `verbatim`, `mirror_signed`, `derived_unsigned`, `refused` (decided before any write, the served tree is as it was), `unchanged` (nothing was written; when the run removed the served signature, `derived_unsigned` instead). A `subset_selects_nothing` failure after `unsigned_index: true` removed a served signature reports `derived_unsigned` |
| `served_index_adoption` | Only under `--adopt-served-index`: `outcome` (`adopted`, `would_adopt`, `already_recognized`, `not_named`, `nothing_served`) and the served catalog's `digest`, absent for `nothing_served` |
| `failure`, `failure_detail` | A source-level failure's exit code and slug, and its message |
| `tags_skipped`, `excluded` | Per package, the tags a `platforms` subset skipped. In `counters`, the packages a subset excluded. Both are absent at zero |

`refuted` and `unreachable` can end a successful run with a warning, where the output is derived unsigned. Per package, `resigned` is `true` when its platform manifests were re-signed, and a failed package carries its own `failure` code and slug. The plain output prints one line per source, `upstream index <value>, served index <value>`, and a failed source prints `failed (<slug>, exit <code>)` with the message. A source that fails at source level writes nothing to the registry or the served tree.

A `tags` or `platforms` subset that selects nothing is reported by outcome. A package left with no tag is `excluded`, or fails with `subset_selects_nothing` (78) when the upstream offers the wanted os and architecture and only `os.features` or the variant differ. A package left with no tag writes nothing in either case. A source with `tags` or `platforms` where no package copied or was current fails with `subset_selects_nothing`. Such a source writes nothing either, except that when `unsigned_index: true` already removed the served signature in that run, its `served_index` reports `derived_unsigned`. The summary line appends `, N excluded` only when N is above zero. See [`tags` and `platforms`][ref-subsets].

**Per package versus per process.** Each failing package records its own code and slug in the `--format json` report. The process exits with the code of the first failure under `on_error: fail_fast` or `--fail-fast`, after the report is printed. A failure without a slug, such as a digest mismatch, has no code of its own and exits 1. Under `on_error: continue` it exits 1 when any package or source failed, and the report holds each code.

A source-level refusal decided before any copy follows the same rule. The codes are listed under [Exit codes of the served index][ref-served-exit].

Full field reference — [`registry.yml`][ref-registry-yml].

## `dist sync` {#dist-sync}

Mirror the OCX **bootstrap layer** — the `ocx` release archives plus the `dist.json` manifest naming them — into a generic HTTP store, and rewrite every manifest URL to point at your copy. Nothing here touches an OCI registry: `install.sh` runs `curl` with no token and no `jq`, so the bootstrap path can only read plain files.

```sh
ocx-mirror dist sync [SPEC] [OPTIONS]
```

| Argument / flag | Default | Description |
|-----------------|---------|-------------|
| `[SPEC]` | `./dist.yml` | Path to the distribution spec. Optional, like `registry sync`'s — a distribution mirror repo holds exactly one spec |
| `--dry-run` | off | Resolve and filter the manifest and report what would be mirrored, without downloading, writing, or uploading anything |
| `--format <FMT>` | `plain` | Output format: `plain` (table + summary) or `json` |

There is no `--cache-dir` — the run keeps no delta state, and asks the destination with a `HEAD` instead — and no `--fail-fast`, because a failed archive already stops the run before anything is published.

**Clobber-safe.** A run that cannot place every selected archive writes **no manifest at all**. The destination keeps its previous, internally consistent manifest rather than gaining one that promises archives the store does not hold. Archives that did land stay on disk, so the corrected re-run is cheap.

**Ordered publishes.** Archives first, then the content-addressed snapshot, and the rolling `dist.json` last — a consumer reading mid-run resolves either the old manifest or the new one, and both are fully backed.

**Idempotent.** An archive already in `output:` whose bytes match the manifest digest is re-verified, not re-downloaded; a file the destination already holds is skipped on the strength of a `HEAD`, not a local ledger.

**Digests are upstream's.** `sha256` is copied from the source manifest and never recomputed — re-deriving it from what arrived would verify the copy against itself.

**Installers, on request.** With `publish.installers` set, the same run publishes the setup.ocx.sh installers with the mirror's manifest URL (and optionally a CA bundle and managed config) baked in, after the manifest they name — see [`installers`][ref-dist-yml-installers].

Full field reference — [`dist.yml`][ref-dist-yml].

## Exit codes {#exit-codes}

Codes align with BSD `sysexits.h`, shared with the `ocx` CLI. A code names the caller's next action; `ocx` retired 83–87, and a signing child's `error.detail` slug (`referrers_unsupported`, `unsupported_key_backend`, `transparency_log_unavailable`) says which feature failed.

| Code | Meaning | Raised by |
|------|---------|-----------|
| 0 | Success | — |
| 1 | Pipeline execution failure (download, build, push, verify, republish, a cascade repair that could not run at all, or a failed post-patch / post-repair announce); for `registry sync`, one or more packages or sources failed under `on_error: continue`, a verbatim run did not copy every package, `ocx index sign` failed for a mirror-signed source, or a package failed to copy (digest mismatch, malformed manifest, a rejected push, source content missing, or a package document naming a README or logo the source tree does not serve) — each package's own code is in the report and the run continues per `on_error`; for `dist sync`, an `upload.identity` environment variable was unset or empty, one or more archives failed to download or verify, two releases rendered to the same `publish.layout` path, `select:` left no release at all, an upstream installer lacks a placeholder `publish.installers` fills, or an upload was rejected — no manifest is published in any of those cases | `sync`, `prepare`, `push`, `pipeline patch`, `pipeline cascade`, `pipeline sign`, `registry sync`, `dist sync` |
| 64 | Usage error: hardcoded webhook URL, empty `tests:`, ambiguous shell, no `announce:` block, two specs sharing one directory, a spec outside `--repo-root`, an unparseable `--version`/`--min-version`/`--max-version`, a `--version` the registry does not publish or that names a cascade alias, or a credential-shaped key or malformed `sign:` block anywhere in `mirror.yml` (see the [`sign:`][spec-sign] shape rules); for `registry sync`, the same credential rule plus a missing or wrong `kind:`, or `sources[].index` carrying userinfo; the same three rules apply to `dist.yml` under `dist sync`, plus, for `dist sync`, an unknown or half-configured `OCX_AUTH_<slug>_TYPE` on the manifest or installer fetch; for `pipeline sbom`, a spec with no `sbom.command`, a `--tags` value outside the OCI tag grammar, or flags that fit none of its three forms; for `pipeline prepare`, an entry with `build` and no `--platform`, a `--platform` value that is not a `platforms:` key, or `--platform` on an env source; for `pipeline push`, a build kind or a spec with `sbom:` without `--plan`; for `package sync` and `pipeline patch`, a spec with any build kind (`source.type: cargo` or `build.command`) | `sync`, `validate`, `pipeline generate ci`, `pipeline announce`, `pipeline patch`, `pipeline sign`, `registry sync`, `dist sync`, `pipeline sbom`, `pipeline prepare`, `pipeline push` |
| 65 | Data error: for `registry sync`, `pipeline sign`, and `dist sync`'s manifest and installer fetch, an `OCX_AUTH_<slug>_{USER,TOKEN}` `file://` reference names a file over 64 KiB or one that is not UTF-8; spec validation failed, renderer drift (`--check`) — including a generated workflow left behind by a spec dropped from `--spec` — JUnit/plan/run-summary malformed, cascade findings remain; for `registry sync`, `registry.yml` validation failed (bad `target`/`destination`/`as:`/glob syntax, duplicate `as:`, a missing `{registry}` placeholder with more than one source, an expanded destination that fails the OCI grammar or collides with another package) or a source declared an index `format_version` newer than this build supports; for `dist sync`, `dist.yml` validation failed (empty `output`, a plaintext or userinfo-bearing `source`/`publish.base_url`, an unknown `publish.layout` placeholder, an invalid `publish.installers` template, a site value carrying a single quote, an installer path colliding with another path, an `Authorization` entry in `upload.headers`) or the upstream manifest declared a `schema` newer than this build supports; for every command, the startup CA gate — `OCX_EXTRA_CA_CERTS` names a file that is not a certificate bundle; for SBOMs, an invalid SBOM, one over 15 MiB, a digest mismatch, two candidates where one is required, a failed, timed-out or output-less `sbom.command`, a missing `--sbom-dir` file for a platform that needs one, or an upstream SPDX document for a package with OCX dependencies; in `mirror.yml`, an `sbom:` block without `sign:` or another key the load-time checks refuse; for a cargo build (`CargoError`), any index or `.crate` refusal: an unparseable index line, a duplicate version, a `config.json` without `dl`, a forbidden archive entry type, a `.crate` over 50 MiB or missing at plan or prepare, a crate with no binaries, a missing `Cargo.lock`, or a toolchain file the channel resolution refuses; for a build plan, a `--plan-sha256` mismatch, an unimplemented `requires` value, a path-unsafe version, an unknown platform, or a plan for a build spec that lacks `versions[].build` (or `versions[].cargo` for a cargo build) or a `legs.<p>.build`; for `registry sync`, a `registry.yml` key the load-time checks refuse, and the served-index codes in [Exit codes of the served index][ref-served-exit] | all |
| 69 | Upstream source or target registry unreachable; Discord 5xx / timeout; for `registry sync`, a source's index tree could not be fetched (unreachable, an unparseable or hostless base URL, or a host refused by the SSRF floor), a root's `repository` pointer was unparseable or SSRF-refused, or the destination registry answered a blob-presence probe without a definite yes or no, aborting the whole run; for the upstream SBOM of a version, a refused host, a failed transfer or a non-success status; for `dist sync`, the upstream `dist.json` could not be fetched or parsed, or its body exceeded the 8 MiB cap, or an upstream installer or a `publish.installers` site value could not be fetched or read; for `registry sync`, see [Exit codes of the served index][ref-served-exit] | `sync`, `check`, `plan`, `push`, `notify`, `pipeline patch`, `pipeline sign`, `registry sync`, `dist sync`, `pipeline sbom` |
| 74 | I/O error: template render or file write failure; for `registry sync`, `pipeline sign`, and `dist sync`'s manifest and installer fetch, an `OCX_AUTH_<slug>_{USER,TOKEN}` `file://` or `env://` reference has nothing to read; for `registry sync`, a local write into the served index tree failed (root document, `c/index.json`, `config.json`, a dispatch object, a README/logo object or its removal, or `--repair-catalog`), the served tree could not be read to learn whether it is signed (the check fails closed), or staging or swapping the new tree failed; for `dist sync`, a write into `output:` failed (an archive, `dist.json`, or a snapshot); for every command, the startup CA gate — `OCX_EXTRA_CA_CERTS` names an unreadable file | `pipeline generate ci`, `push`, `pipeline sign`, `registry sync`, `dist sync`; the CA gate: all |
| 75 | Transient failure, retried automatically with capped, jittered backoff and surfaced only once retries are exhausted — either a plain registry push retry (see [`pipeline push`](#pipeline-push)) or a signing child's (`ocx package push --sign` / `ocx package sign`) transient failure, a transparency-log (Rekor) outage included — carried through unchanged from the `ocx` child's own classified exit | `sync`, `push`, `pipeline patch`, `pipeline sign` |
| 77 | Discord 401/403 — webhook secret likely rotated; also a permission refusal during signing, carried through unchanged from the `ocx` child; for `registry sync`, see [Exit codes of the served index][ref-served-exit] | `pipeline notify`, `sync`, `push`, `pipeline patch`, `pipeline sign` |
| 78 | Config error during signing — carried through unchanged from the `ocx` child's own classified exit; also, for `registry sync`, `pipeline sign`, and `dist sync`'s manifest and installer fetch, an `OCX_AUTH_<slug>_{USER,TOKEN}` reference the grammar refuses; for every command, the startup CA gate — `OCX_EXTRA_CA_CERTS` holds inline text that is not a certificate bundle; for a build leg (`BuildEnvironment`), `rustup` or `cargo-cyclonedx` not on `PATH`, or an ancestor `Cargo.toml` or `.cargo/config` above the work directory; for `registry sync`, `--adopt-served-index` with no `index_sign` or with a verbatim source (`adopt_served_index_refused`), and see [Exit codes of the served index][ref-served-exit] | `sync`, `push`, `pipeline patch`, `pipeline sign`, `registry sync`, `dist sync`, `pipeline prepare`; the CA gate: all |
| 79 | Spec file not found; for `registry sync`, see [Exit codes of the served index][ref-served-exit] | all |
| 80 | Authentication failure during signing — carried through unchanged from the `ocx` child's own classified exit | `sync`, `push`, `pipeline patch`, `pipeline sign` |
| 81 | Policy block during signing — a signing offline-refusal (`--offline`) or another local safeguard, carried through unchanged from the `ocx` child; loosen the flag or pass `--force` where `ocx` offers it; for `registry sync`, see [Exit codes of the served index][ref-served-exit] | `sync`, `push`, `pipeline patch`, `pipeline sign` |
| 82 | Unsupported during signing — the destination has no Referrers API and the fallback index was refused, or a `sign.key` reference used one of the five KMS schemes (`awskms://`, `gcpkms://`, `azurekms://`, `hashivault://`, `k8s://`) that `ocx` does not implement; never retried, carried through unchanged from the `ocx` child; for `registry sync`, see [Exit codes of the served index][ref-served-exit] | `sync`, `push`, `pipeline patch`, `pipeline sign` |

<!-- external -->
[discord]: https://discord.com/developers/docs/resources/webhook

<!-- internal -->
[ref-mirror-yml]: ./mirror-yml.md
[ref-registry-yml]: ./registry-yml.md
[ref-served-exit]: ./registry-yml.md#served-index-exit-codes
[ref-subsets]: ./registry-yml.md#subsets
[ref-dist-yml]: ./dist-yml.md
[ref-dist-yml-installers]: ./dist-yml.md#installers
[ref-multi-spec]: ./mirror-yml.md#multi-spec
[spec-announce]: ./mirror-yml.md#announce
[spec-cascade]: ./mirror-yml.md#cascade
[spec-sign]: ./mirror-yml.md#sign
[spec-sbom]: ./mirror-yml.md#sbom
[spec-sbom-command]: ./mirror-yml.md#sbom-command
[ref-served-index]: ./registry-yml.md#the-served-index
[spec-concurrency]: ./mirror-yml.md#concurrency
[spec-on-error]: ./registry-yml.md#on-error
[env-discord-hook]: ./environment.md#ocx-mirror-discord-hook
[env-discord-user-id]: ./environment.md#ocx-mirror-discord-user-id
[env-announce-token]: ./environment.md#ocx-announce-token
