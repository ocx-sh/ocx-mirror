<!-- doc_type: reference -->

# plan.json

`plan.json` is the forge-neutral contract `ocx-mirror package pipeline plan`
writes: the versions that need work, the assets already resolved for them, and
the CI legs that would test them, and the build facts of a package the mirror builds. This page documents its
shape, its rendering rules and its compatibility promise.

It is a **supported output**, not an implementation detail. The GitHub workflow
[`pipeline generate ci`](./cli.md#pipeline-generate-ci) renders is one consumer
of this document; a GitLab pipeline, a Jenkins job, or a shell script on a cron
box is an equally valid one, and everything such a renderer needs is in here.

## Who writes it, who reads it {#producers-consumers}

**Producer.** [`ocx-mirror package pipeline plan --format json`](./cli.md#pipeline-plan).
JSON is selected automatically when `GITHUB_ACTIONS=true`, so the generated
workflow's `discover` job writes the file without passing the flag. The command
is side-effect-free apart from the derived PEP 751 locks a `source.type: pypi`
mirror needs.

**Consumers.**

- [`ocx-mirror package pipeline prepare --plan <FILE>`](./cli.md#pipeline-prepare)
  — hands `prepare` the assets discover already resolved, so the source is
  crawled once per run instead of once per version.
- Your own renderer. Everything below is written for that reader.

**What it deliberately does not carry.** Nothing in this document names a CI
system. `runner` is a label set, not a GitHub concept; there is no `secrets.`
context, no workflow path, no cron expression, no job name. A field that could
only mean something on one forge does not belong here.

## Document shape {#shape}

An archive mirror with one container platform, one native platform, a
per-platform test override and a `setup:` block:

```json
{
  "schema_version": 5,
  "has_new": true,
  "has_drift": false,
  "versions": [
    {
      "version": "3.29.0_20260610",
      "source_version": "3.29.0",
      "platforms": ["linux/amd64", "darwin/arm64"],
      "kind": "new",
      "variant": null,
      "assets": [
        {
          "platform": "linux/amd64",
          "asset_name": "cmake-3.29.0-linux-x86_64.tar.gz",
          "url": "https://github.com/Kitware/CMake/releases/download/v3.29.0/cmake-3.29.0-linux-x86_64.tar.gz",
          "digest": "sha256:1b2c3d…"
        },
        {
          "platform": "darwin/arm64",
          "asset_name": "cmake-3.29.0-macos-universal.tar.gz",
          "url": "https://github.com/Kitware/CMake/releases/download/v3.29.0/cmake-3.29.0-macos-universal.tar.gz"
        }
      ]
    }
  ],
  "target": "ocx.sh/cmake",
  "ocx_mirror_rev": null,
  "legs": {
    "linux/amd64": {
      "runner": ["ubuntu-latest"],
      "platform_slug": "linux_amd64",
      "docker_platform": "linux/amd64",
      "containers": [
        {
          "id": "alpine_3_20",
          "image": "alpine:3.20",
          "shell": "sh",
          "libc": "musl",
          "setup": ["apk add --no-cache libstdc++"]
        }
      ],
      "tests": [{ "name": "version", "command": "cmake --version" }]
    },
    "darwin/arm64": {
      "runner": ["macos-latest"],
      "platform_slug": "darwin_arm64",
      "docker_platform": "darwin/arm64",
      "containers": [{ "id": "_native_", "shell": "bash" }],
      "tests": [{ "name": "smoke", "script": "tests/smoke.star" }]
    }
  },
  "versions_resolved": { "min": "3.20.0", "min_inclusive": true, "max_inclusive": false }
}
```

A cargo build adds the `.crate` asset, a `build` marker and a `cargo` block to each entry, and a `build` object to each leg:

```json
{
  "schema_version": 5,
  "has_new": true,
  "has_drift": false,
  "target": "ocx.sh/cargo-nextest",
  "versions": [
    {
      "version": "0.9.100_20261108T120000Z",
      "source_version": "0.9.100",
      "kind": "new",
      "variant": null,
      "platforms": ["darwin/arm64", "linux/amd64"],
      "assets": [
        {
          "platform": "darwin/arm64",
          "asset_name": "cargo-nextest-0.9.100.crate",
          "url": "https://static.crates.io/crates/cargo-nextest/0.9.100/download",
          "digest": "sha256:9f2c…"
        },
        {
          "platform": "linux/amd64",
          "asset_name": "cargo-nextest-0.9.100.crate",
          "url": "https://static.crates.io/crates/cargo-nextest/0.9.100/download",
          "digest": "sha256:9f2c…"
        }
      ],
      "build": { "timeout_seconds": 3600, "requires": ["toolchain"] },
      "cargo": {
        "crate": "cargo-nextest",
        "version": "0.9.100",
        "index": "https://index.crates.io",
        "channel": "1.89.0",
        "channel_origin": "spec",
        "features": [],
        "no_default_features": false,
        "bins": ["cargo-nextest"]
      }
    }
  ],
  "legs": {
    "darwin/arm64": {
      "runner": ["macos-15"],
      "platform_slug": "darwin_arm64",
      "docker_platform": "darwin/arm64",
      "build": {
        "runner": ["ubuntu-24.04"],
        "toolchain": { "project": "ocx.toml", "groups": ["build"] }
      },
      "containers": [{ "id": "_native_", "shell": "bash" }],
      "tests": [{ "name": "version", "command": "cargo-nextest --version" }]
    },
    "linux/amd64": {
      "runner": ["ubuntu-24.04"],
      "platform_slug": "linux_amd64",
      "docker_platform": "linux/amd64",
      "build": {
        "runner": ["ubuntu-24.04"],
        "toolchain": { "project": "ocx.toml", "groups": ["build"] }
      },
      "containers": [{ "id": "_native_", "shell": "bash" }],
      "tests": [{ "name": "version", "command": "cargo-nextest --version" }]
    }
  },
  "ocx_mirror_rev": null,
  "versions_resolved": { "min_inclusive": true, "max_inclusive": false }
}
```

Here `darwin/arm64` builds on a Linux host and is tested on its native runner. A command build has the same shape without the `cargo` block.

Generate the machine-readable schema for this document with
[`ocx-mirror schema plan`](./cli.md#schema). Its `$id` is
`https://ocx.sh/schemas/plan/v5.json`.

## Fields {#fields}

### Top level

| Field | Type | Since | Meaning |
|---|---|---|---|
| `schema_version` | integer | 1 | Wire version of this document. See [Compatibility](#compatibility). |
| `has_new` | boolean | 1 | At least one entry is `new` or `backfill-partial` — something must be downloaded and built. Deliberately **false** when the only findings are drift. |
| `has_drift` | boolean | 3 | At least one published version's metadata no longer matches the spec. Report-only; acted on by [`pipeline patch`](./cli.md#pipeline-patch). |
| `versions` | array | 1 | Versions needing action, oldest first. May be empty. |
| `target` | string | 1 | Full OCI repository (`registry/repository`). |
| `ocx_mirror_rev` | string \| null | 1 | The `ocx_mirror.rev` the spec declares. `null` when it declares none — which is most specs; it is a hand-maintained traceability field, not a derived one. |
| `legs` | object | 4 | The spec's CI matrix, keyed by platform key. Empty object when the spec declares no `platforms:`. |
| `versions_resolved` | object | 4 | The version window this run actually filtered by, with every [`versions:`](./mirror-yml.md#versions) bound resolved. Shape: `{min?, min_inclusive, max?, max_inclusive}`. |

### `versions[]`

| Field | Type | Since | Meaning |
|---|---|---|---|
| `version` | string | 1 | The tag the pipeline will publish — build-stamped, and variant-prefixed for a non-default archive variant (`slim-3.29.0_20260610`). Every downstream step keys on this string: it is the **fan-out key**, and what [`prepare --version`](./cli.md#pipeline-prepare) takes. |
| `platforms` | [string] | 1 | Base `os/arch` keys still needing work for this version. Env sources dedupe their `+libc.*` wheels keys onto the base here; the full keys are in `assets[].platform`. |
| `kind` | `"new"` \| `"backfill-partial"` \| `"metadata-drift"` | 1 (`metadata-drift`: 3) | Why the version is listed. For `backfill-partial` under a stamped `build_timestamp`, `version` is the stamped tag an earlier partial run already published, not a new stamp. |
| `source_version` | string | 2 | The upstream version before normalisation (`3.29.0` for `3.29.0_20260610`); **empty** on a `metadata-drift` entry, where a normalized tag cannot be reversed into the version it was stamped from. Informational — `prepare --version` accepts it too, but a variant spec stamps two tags from one release, so the bare form names both and is refused as ambiguous. Fan out on `version`. |
| `variant` | string \| null | 2 | Archive variant this entry belongs to; `null` for the default. |
| `assets` | array | 2 | Resolved download targets — see below. Empty for a `metadata-drift` entry, by construction: the repair re-references the published layers and fetches nothing. |
| `pylock` | string | 2 | Derived PEP 751 lock path, **relative to this file's own directory**. Present only for `source.type: pypi`; the key is omitted otherwise. |
| `build` | object | 5 | Present when the entry's prepare is a build leg per platform. Absent otherwise, and never present on a `metadata-drift` entry. See [`versions[].build`](#versions-build). |
| `cargo` | object | 5 | The cargo build parameters. Present only for `source.type: cargo`. See [`versions[].cargo`](#versions-cargo). |
| `sbom_command` | object | 4 | Present when the spec sets `sbom.command` and the entry is not `metadata-drift`. See [`versions[].sbom_command`](#versions-sbom-command). |

### `versions[].assets[]`

| Field | Type | Meaning |
|---|---|---|
| `platform` | string | Full platform key, including any `+libc.*` suffix (env sources carry the wheels key here). |
| `asset_name` | string | Upstream file name — drives archive-type detection. |
| `url` | string (URL) | Direct download URL, resolved by discover's single source crawl. |
| `digest` | string | Publisher-declared `sha256:<hex>`. Absent when the source declared none. Defined by the sibling `verify:` work — see [`verify`](./mirror-yml.md#verify) for when it is checked. |
| `sbom` | string \| object | The upstream SBOM resolved for this platform: a URL string, or `{url, sha256}`. Omitted when the spec has no [`sbom:`](./mirror-yml.md#sbom) block or the upstream publishes none for the platform. Additive within version 4, so a plan written before the field existed reads unchanged. |

A cargo build lists the `.crate` as the asset of every platform, with `asset_name` `<crate>-<version>.crate` and a `digest` that is always present. The digest is the index checksum, which proves transport integrity against the index's claim and nothing about the index's honesty.

### `versions[].build` {#versions-build}

An entry with this object is built per platform. See [rendering rule 1](#rendering-rules).

| Field | Type | Since | Meaning |
|---|---|---|---|
| `timeout_seconds` | integer | 5 | The bound the mirror enforces on each leg's build child. Give the job at least this, plus toolchain install and setup. |
| `requires` | [string] | 5 | Must-understand list, omitted when empty. v5 emits one value, `toolchain`, when the effective build toolchain is set for any platform of the entry. |

**`requires` is the one exception to "ignore unknown fields".** A renderer that meets a value it does not implement MUST fail the render. It must not drop the entry or run it as if the list were empty. `prepare` and `push` refuse a value they do not implement with exit 65, before any download or registry call. They accept `toolchain`, because they cannot observe whether the renderer activated it.

### `versions[].cargo` {#versions-cargo}

The parameters of one cargo build. All values are plain strings and flags. `prepare` and `push` re-validate each with the grammars of [`cargo`](./mirror-yml.md#cargo).

| Field | Type | Meaning |
|---|---|---|
| `crate` | string | The crate name. |
| `version` | string | The crate version. Equal to `source_version`. |
| `index` | string (URL) | The resolved sparse index base, default included. |
| `channel` | string | The resolved Rust channel. |
| `channel_origin` | `"spec"` \| `"toolchain_file"` \| `"source"` \| `"default"` | Where the channel came from. Informational. |
| `features` | [string] | Cargo features, sorted and deduplicated. |
| `no_default_features` | boolean | Whether the `default` feature is disabled. |
| `bins` | [string] | The expected binary names, sorted. |

### `versions[].sbom_command` {#versions-sbom-command}

| Field | Type | Meaning |
|---|---|---|
| `timeout_seconds` | integer | The bound on one command run. Give the job that bound times the entry's platform count, plus setup. |

The marker is present for every kind. It was added additively within schema 4 and is carried in 5. A renderer that ignores it publishes nothing wrong: push then fails each package with `SbomCommandFailed`.

### `legs.<platform key>` {#legs-fields}

The key is the [`platforms:`](./mirror-yml.md#platforms) key verbatim,
including any `+libc.*` suffix.

| Field | Type | Meaning |
|---|---|---|
| `runner` | [string] | Runner label set: the job must run on a runner carrying **all** of these. Always a list, even where the spec wrote one label. GitHub maps it to `runs-on`, GitLab to `tags`. |
| `platform_slug` | string | The artifact/JUnit join key (`linux/amd64+libc.musl` → `linux_amd64_libc.musl`). Use it verbatim. |
| `docker_platform` | string | The key with any `+libc.*` suffix stripped — what `docker run --platform` accepts. |
| `containers` | array | One entry per container image, or exactly one `_native_` entry when the platform declares no `containers:`. Never empty. |
| `build` | object | Present on every platform of a spec with a build, absent otherwise (since 5). See [`legs.<key>.build`](#legs-build). |
| `tests` | array | The effective test list **for this platform**: `platforms.<key>.tests` when the spec sets it, otherwise the top-level `tests:`. Never a merge — a per-platform list replaces the global one outright, so read it per leg and never from a global field. Never empty. |

### `legs.<key>.build` {#legs-build}

| Field | Type | Since | Meaning |
|---|---|---|---|
| `runner` | [string] | 5 | Required. The resolved build host: a label set of the same shape as `legs.<key>.runner`. It is always written, also when it equals `legs.<key>.runner`, so a renderer never re-derives the fallback. |
| `toolchain` | object | 5 | Optional `{project, groups}`. Present when the effective build toolchain for this platform is set. `groups` is the spec's list as written, and an empty list means only `default`. |

The build host is a declarative fact about where the build runs. It differs from `legs.<key>.runner` when the spec names a [`build.runner`](./mirror-yml.md#build-host). The test jobs of the platform keep `legs.<key>.runner`.

No `requires` value exists for the build host. The target is always passed explicitly, so a renderer that wrongly builds on the test host cannot build the wrong thing silently. The leg either produces the same target from another host, or it fails. The `toolchain` does have a `requires` value, because an ignored toolchain changes the output silently.

### `legs.<key>.containers[]` {#containers}

| Field | Type | Meaning |
|---|---|---|
| `id` | string | The JUnit / gating key. `_native_` for a platform with no containers. `pipeline push` looks results up by this exact string and fails closed when it finds none — do not invent your own. |
| `image` | string | OCI image to run the tests in. **Absent** on the `_native_` leg. |
| `shell` | string | `bash` \| `sh` \| `pwsh` — resolved, never left to the reader to infer. |
| `libc` | `"gnu"` \| `"musl"` | The image's libc family, which selects the statically-linked `ocx` to mount. **Absent** on the `_native_` leg. |
| `setup` | [string] | Provisioning commands, one per image build step, run once per leg before any test. Absent when the container declares none. |
| `toolchain` | object | Optional `{project, groups}`, since 5. Present only on the `_native_` entry of a platform that declares `platforms.<key>.toolchain`. It is the ocx project the native test leg loads. `groups` is the spec's list as written, and an empty list means only `default`. |

### `legs.<key>.tests[]`

Exactly one of the three payload fields is set.

| Field | Type | Meaning |
|---|---|---|
| `name` | string | Unique per spec, `^[a-zA-Z][a-zA-Z0-9_-]*$`. Becomes the JUnit testcase name — `pipeline push` gates on it. |
| `command` | string | Shell command, run verbatim in the leg's `shell`. |
| `script` | string | Path to a Starlark script, **relative to the repository root** (not to the spec's directory). Already checked to exist at validation time. |
| `script_inline` | string | Starlark source, verbatim. |

### `versions_resolved`

| Field | Type | Meaning |
|---|---|---|
| `min` | string | Resolved lower bound. Absent when the spec sets none. |
| `min_inclusive` | boolean | Whether `min` itself is in the window. `true` for the shorthand spelling. |
| `max` | string | Resolved upper bound. Absent when the spec sets none. |
| `max_inclusive` | boolean | Whether `max` itself is in the window. `false` for the shorthand spelling. |

Defined by the sibling `versions:` work — see [`versions`](./mirror-yml.md#versions)
for the bound forms a spec may write.

## Rendering your own pipeline {#rendering}

**The fan-out is `versions[] × legs`.** One prepare job per `versions[]` entry,
or per platform of an entry that carries [`build`](#versions-build). One test
job per `(version, platform key, container)` triple where the platform key
appears in that version's `platforms`. The [rendering rules](#rendering-rules)
below state this precisely.

**Pass `versions[].version`, never `source_version`.** It is the string
`prepare --version`, `patch --version` and the JUnit file names all key on. The
adjacent `source_version` is there to say what upstream called the release, and
passing it fans out correctly only while the spec declares no `variants:`.

Drop every entry whose `kind` is `metadata-drift` before building the prepare
matrix: a drift entry carries no assets by construction, so a prepare leg for
one aborts looking for a bundle nothing wrote. Gate the whole download-and-build
chain on `has_new`, which already excludes them.

**A drift entry is repaired, not prepared.** Its job is
`ocx-mirror package pipeline patch --metadata-only --version <versions[].version>`
— a manifest re-emission against the layers already published, so it downloads
nothing, needs no matrix and takes no `plan.json`. `kind` is what selects it;
there is deliberately no field naming the command, because a flag spelling in
this document would be frozen by the compatibility promise below. Render one
such job per drift entry, or none and read `has_drift` as a report.

The reference GitHub renderer projects the plan with exactly two `jq` lines:

```sh
echo "has_new=$(jq -r '.has_new' plan.json)" >> "${GITHUB_OUTPUT}"
echo "versions=$(jq -c '[.versions[] | select(.kind != "metadata-drift") | {version, platforms, kind}]' plan.json)" >> "${GITHUB_OUTPUT}"
```

The full document — asset URLs included — then travels to the prepare legs as an
artifact, which is what keeps the source crawled once per run.

**The JUnit contract.** [`ocx-mirror package pipeline push`](./cli.md#pipeline-push)
keys its verdict on `(version, platform_slug, container id, test name)` and
**fails closed on a missing result**. Write one file per leg at
`junit-{version}-{platform_slug}-{id}.xml` with classname
`{version}.{platform_slug}.{id}`, using the `platform_slug` and
`containers[].id` this document gives you. Do not re-derive either: a renderer
that slugifies the platform key itself gets `linux_amd64_libc.musl` wrong, and
push then finds no result for a leg that actually ran green.

**Running the three test kinds.** Each entry in `legs.<key>.tests[]` sets
exactly one payload field, and all three run in the leg's `shell`:

| Field set | How to run it |
|---|---|
| `command` | Execute the string verbatim in `shell`. |
| `script` | Repository-root-relative path — hand it to `ocx package test --script <path>`. |
| `script_inline` | Pipe the source to `ocx package test --script -`. |

On a container leg, wrap each invocation in
`docker run --platform <docker_platform> <image>` with a `libc`-matched static
`ocx` mounted in; on a `_native_` leg, call `ocx package test` on the runner
directly.

### Rendering rules {#rendering-rules}

These rules map the declarative facts to work. A renderer owns the job mapping, and the plan never names a job. The rules in the prose above stand for every entry without `build`.

1. **Prepare.**
    - An entry **without** `build` gets one job on the renderer's default host. It runs `ocx-mirror package pipeline prepare --plan plan.json --version <V> --bundles-dir bundles`. A `pypi` spec also needs the `locks/` directory beside `plan.json`.
    - An entry **with** `build` gets one job per platform `p` in `platforms`. It runs on a runner carrying every label of `legs[p].build.runner`, the build host, which may differ from the test host. It runs the same command plus `--platform <p>`.
2. **Test (V, P, C).** It runs on `legs[p].runner`, never on the build host, and needs the prepare job of V (fetch entry) or of (V, P) (build entry). The native leg loads `containers[].toolchain` when present. Fan-out and JUnit naming are unchanged. A test job records every version's JUnit result and fails after the loop.
3. **Push.** One job, after every prepare, test and SBOM job, **including failed ones**. It runs with `--plan plan.json`. It adds `--plan-sha256 <hex>` when the renderer carries the digest outside the artifact store. Push is the completeness gate: a skipped phase turns the run red instead of publishing less.
4. **Credentials.** Prepare and test jobs get at most `source-read`. Only push and patch get `registry-write`. An SBOM job gets `none`. See [Credential classes](#credentials).
5. **Unknown `requires`.** An unknown `versions[].build.requires` value fails the render.
6. **Drift.** An entry of kind `metadata-drift` becomes `pipeline patch --metadata-only`, unchanged.
7. **Host requirements.** Every job needs `ocx-mirror` and `ocx`. A command build needs what its script needs, from the build toolchain (rule 9) and the runner image. A cargo build leg needs `rustup` on `PATH`, and `cargo-cyclonedx` when the leg generates the SBOM.
8. **SBOM (V).** For an entry with `sbom_command`, one job on the renderer's default host, after every prepare job of V, **including failed ones**. It runs `ocx-mirror package pipeline sbom --plan plan.json --version <V> --bundles-dir bundles --out-dir sbom`. Push then also gets `--sbom-dir sbom`. A spec with `sbom:` and no command needs no SBOM job, and push still needs `--plan`.
9. **Build toolchain.** For a build job of platform `p` with `legs[p].build.toolchain`, activate that ocx project and those groups, beside whatever provides `ocx-mirror` itself. The toolchain changes how the job runs, so the entry carries `requires: ["toolchain"]`. A renderer that does not implement activation must fail the render. Without that, a runner image holding another `cmake` would build silently with unpinned tools.

The shipped GitHub renderer pulls a toolchain through the `project:` and `groups:` inputs of `setup-ocx`. That action puts only the `default` group on `PATH`, so the next step runs `ocx --project <project> env -g <groups> --ci=github` to activate the others. On another CI, one wrapper around the same command does the same job. Rule 1 keeps the job command identical on every CI.

### Credential classes {#credentials}

A job holds one of three classes, ordered `none` ⊂ `source-read` ⊂ `registry-write`. The class is fixed per job type.

| Job type | Class | Note |
|----------|-------|------|
| Discover (plan) | `source-read` | At most. It reads upstream and registry state. |
| Prepare, fetch entry | `source-read` | At most. |
| Prepare, build entry | `source-read` | At most. A cargo build sees a registry read credential in its fetch step only, never in the build child. |
| Test | `source-read` | At most. |
| SBOM | `none` | It runs an operator command over fetched or built content with a cleared environment. |
| Push, patch | `registry-write` | The only jobs that hold registry write, signing and announce credentials. |

On a single host, the split holds only if the operator builds it. Prepare, test and the SBOM command must run without push credentials, as a separate OS user or in a disposable container. That user needs no write path to the push user's `HOME`, credential store, `plan.json` or executables. Each unit needs a fresh `CARGO_HOME` and `RUSTUP_HOME`. The plan digest is computed on the push side before any unit runs.

### Bundles hand-off {#bundles}

`prepare --bundles-dir DIR` writes exactly what the test jobs, `pipeline sbom --bundles-dir` and `push --bundles-dir` read. This layout is part of the contract. `{V}` is `versions[].version` verbatim, and `{slug}` is `legs.<key>.platform_slug`.

| File | Written for |
|------|-------------|
| `bundle-{V}-{slug}.tar.xz` | Archive and build kinds. |
| `bundle-{V}-{slug}-metadata.json` | Archive and build kinds. |
| `bundle-{V}-{slug}-build.json` | Build kinds. The build record. |
| `bundle-{V}-{slug}.asset-sha256.json` | A spec with `sbom:`, for a command build and for archive kinds. |
| `bundle-{V}-{slug}.cdx.json` | A cargo build with `sbom:` and no `sbom.command`. |
| `{V}/…` | Env kinds: the version subtree. |

A cargo build with `sbom.command` writes neither SBOM file, because the SBOM job generates the document over the built tree. Same-named files are overwritten and nothing else in `DIR` is touched. A failed prepare writes nothing.

The build record is one JSON object:

| Field | Meaning |
|-------|---------|
| `version`, `platform` | The tag and the full platform key the bundle belongs to. |
| `kind` | `cargo` or `command`. |
| `sha256` | The sha256 of the bundle. |
| `request_sha256` | The digest of the build request. `push` recomputes it from the plan and the spec. The build host is not part of it. |
| `rustc` | The compiler version line. Cargo builds only. |
| `sbom_sha256` | The digest of the leg-generated SBOM, when there is one. |

Push parses the record with unknown fields refused. A missing or unparseable record is `build_record_missing`. A record that disagrees with the plan, the spec or the bundle is `build_record_mismatch`. See [`run-summary.json` failure reasons](./cli.md#run-summary-reasons).

### Consumer read checks {#read-checks}

`prepare` and `push` check these before any download or registry call, and fail with exit 65 otherwise. A renderer that places a plan value in a path or a command should apply the same checks.

- Every `versions[].version` matches `^[0-9A-Za-z][0-9A-Za-z._+-]{0,127}$`.
- Every `legs` key, every platform of an entry and every asset platform is a key of the spec's `platforms:`. A spec without `platforms:` only needs the key to parse, and so does an asset key of an env source.
- Every `versions[].build.requires` value is one the consumer implements.
- Every `versions[].cargo` field passes the grammars of [`cargo`](./mirror-yml.md#cargo).
- When the spec has a build kind, every entry except `metadata-drift` carries `versions[].build`, and `versions[].cargo` too for a cargo build.
- In the same case, every platform of such an entry has a `legs.<p>.build`, because the build host is read from the leg.
- With `--plan-sha256`, the plan file's sha256 equals the given digest.

`prepare --plan` keeps reading plans from earlier schema versions for every existing kind. A spec with a build kind fed a plan that lacks one of the two build-kind checks above fails with exit 65. Regenerate the plan with schema 5 or higher.

A renderer written for schema 4 ignores `build`. It renders one prepare job per entry with no `--platform`, and `prepare` refuses that invocation for an entry carrying `build` (exit 64). The run fails at its first leg rather than building the wrong thing.

## Compatibility {#compatibility}

> `schema_version` increments on **every** change to this document's shape,
> additive or not. It is the only field whose meaning is frozen.
>
> Within one major line of `ocx-mirror`, changes are additive: new fields
> appear, existing fields keep their name, type and meaning.
>
> **Consumers must:**
>
> - **Ignore unknown fields, at every level.** New keys appear anywhere,
>   inside `legs`, `build` and the toolchain objects included. They are not a
>   version bump you need to react to. The one exception is a value in
>   `versions[].build.requires` that you do not implement: fail the render.
> - **Not hard-fail on a higher `schema_version`.** Read the fields you know.
>   A document from a newer `ocx-mirror` is still readable for everything that
>   existed when you wrote your renderer.
> - **Treat an absent optional key as absent**, not as an error — `pylock`,
>   `digest`, `image`, `libc`, `setup`, `build`, `cargo`, `sbom_command` and
>   `toolchain` are omitted rather than nulled.
>
> **ocx-mirror will:**
>
> - Bump `schema_version` and note it in the [changelog](../changelog.md)
>   before removing a field, renaming one, or changing what one means.
> - Never reuse a field name for a different meaning.
> - Keep `pipeline prepare --plan` able to read the plan documents its own
>   major line produced.
>
> A field added under `build` is ignorable unless it changes where or how a job
> runs. Such a change adds a `requires` value instead of a silent field.
>
> A removal or a meaning change is a breaking change and gets a release note.
> Everything else does not.

## Changelog {#history}

| Version | Change |
|---|---|
| 1 | Initial document: `schema_version`, `has_new`, `versions[]`, `target`, `ocx_mirror_rev`. |
| 2 | `source_version`, `variant`, resolved `assets[]` and `pylock` per version entry — so `prepare --plan` consumes the discover crawl instead of re-crawling. |
| 3 | The `metadata-drift` kind and the `has_drift` gate. |
| 4 | `legs`, `versions_resolved`, and a per-asset `digest`. The optional per-asset `sbom` and the per-entry `sbom_command` were added within version 4, additively. |
| 5 | Build facts: `versions[].build` with `requires`, `versions[].cargo`, `legs.<key>.build` with `runner` and `toolchain`, `legs.<key>.containers[].toolchain`, and the `.crate` asset of a cargo build. Rendering rules 1 to 9, including the SBOM job (rule 8), the credential classes and the bundles hand-off layout. Additive: a plan for a spec without a build differs from schema 4 only in `schema_version`. |
