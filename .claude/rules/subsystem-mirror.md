---
paths:
  - src/**
  - tests/**
  - crates/**
---

# Mirror Subsystem

Standalone Cargo workspace (root package `ocx_mirror` + member crates under `crates/`) mirror upstream tool releases to OCI registries. YAML-configured, two-phase pipeline.

## Design Rationale

Separate workspace: mirror tool standalone binary, own CLI, not part of `ocx` package manager. Two-phase pipeline (prepare concurrent, push sequential) ensure cascade tag order correct — tags push in semver order so `latest` always point to highest version. Design-pattern catalog + Rust conventions: `quality-rust.md` (Design Patterns) + `quality-core.md` (SOLID/DRY/KISS/YAGNI); mirror-specific module/pipeline layout below.

## Module Map

Authority for which crate may depend on which is `crates/crate_map.toml` (enforced by `tests/workspace_structure.rs`); this table is the human-readable index. Paths without a crate prefix live in the root `ocx_mirror` package (`src/`).

| Path | Purpose |
|------|---------|
| `command.rs` | Top-level `Command` dispatcher: `Package` / `Registry` / `Dist` (subcommand groups) + `Version` + `Schema` — `url-index` \| `dist` \| `plan`, behind the `jsonschema` feature; threads printer + progress. `apply_format` folds the root `--format`/`--json` (`ocx_console::Format`) into each command's own format — JSON if either asks for it |
| `command/version.rs` | `version [--verbose]` (JSON via the root `--json`/`--format json`, `ocx_console::Format`, folded in by `Command::apply_format`) — copy of ocx's `version` command and its `VersionData`/verbose rendering; plain prints the bare version token |
| `build_info.rs` | Compile-time provenance (`Provenance`, `version()`, `short_sha()`) — copy of ocx's `app::build_info`. Fed by the root `build.rs` (vergen-gix), so it must stay in the root package: `option_env!` sees only the owning package's `rustc-env`. Under `__testing` (and in every Bazel build, via `rustc_env_files`) the values are the fixed placeholders of `testing_provenance.env`. `short_sha()` is also `generate ci`'s `{OCX_MIRROR_REV}` |
| `command/package/mod.rs` | `PackageCommand` dispatcher: routes sync/check/validate/pipeline |
| `command/registry/mod.rs` | `RegistryCommand` dispatcher for `ocx-mirror registry <verb>` — currently just `Sync`; sibling to `command/package`, wired into the top-level `Command::Registry` arm |
| `command/registry/sync.rs` | `registry sync` CLI verb (`Sync`): spec path positional (default `./registry.yml`) + `RegistrySyncOptions`; loads the spec, runs the sync, renders the report, maps the outcome to an exit code (C-045) |
| `command/registry/options.rs` | Re-export of `ocx_mirror_pipeline::options::RegistrySyncOptions` — the shared `registry` verb flags (`--dry-run`, `--fail-fast`, `--repair-catalog`, `--cache-dir`, `--format`), defined in the pipeline crate because `ocx_mirror_pipeline::registry_sync` takes it directly (C-009) |
| `command/dist/mod.rs` | `DistCommand` dispatcher for `ocx-mirror dist <verb>` — currently just `Sync`; third sibling to `command/package` and `command/registry`, wired into the top-level `Command::Dist` arm. The only namespace that touches no OCI registry |
| `command/dist/sync.rs` | `dist sync` CLI verb (`Sync`): spec path positional (default `./dist.yml`) + `DistSyncOptions`; same load → run → report → classify shape as `registry sync` |
| `command/dist/options.rs` | `DistSyncOptions` — `--dry-run`, `--format` only. No `--cache-dir` (the destination is asked with a HEAD instead of a local ledger) and no `--fail-fast` (a failed archive already stops the run before anything is published) |
| `command/package/sync.rs` | Main sync command: spec → versions → filter → pipeline |
| `ocx_mirror_pipeline::target_registry` | Fail-safe target-registry state loading (`list_target_tags`, `fetch_published_platforms`, `extract_platforms`) shared by sync + plan + push + patch + `python_push`; only authoritative not-found counts as absent (issue #157). At the pipeline layer, not under `command/`, so the env-push leg reaches it without an upward edge |
| `command/package/check.rs` | Dry-run sync |
| `command/package/validate.rs` | Spec validation only |
| `command/package/options.rs` | Shared `SyncOptions` (--exact-version, --latest, --fail-fast); re-exports `OutputFormat` from `ocx_mirror_pipeline::options` (C-009) |
| `command/package/pipeline/mod.rs` | `Pipeline` subcommand dispatcher; routes to generate/plan/prepare/push/notify |
| `command/package/pipeline/generate/mod.rs` | `generate` subgroup dispatcher |
| `command/package/pipeline/generate/ci.rs` | `pipeline generate ci` — `GenerateCi`, spec loading, render orchestration |
| `command/package/pipeline/generate/ci/matrix.rs` | Test-matrix legs, container wrapper, per-leg run steps; owns `workflow.yml`'s test loop |
| `command/package/pipeline/generate/ci/build.rs` | Build-leg rendering for a spec with `build:` or a cargo source; the only render-time fact is `build_kind()`, everything per run is read from `plan.json` by the discover job |
| `command/package/pipeline/generate/ci/slot.rs` | `SpecSlot` — where a spec sits under the repo root, and the file names and trigger paths that follow |
| `command/package/pipeline/generate/ci/aux_workflows.rs` | `describe` / `announce-from-registry` / `patch` / `cascade` / `verify-generated` renderers and their templates |
| `command/package/pipeline/generate/ci/permissions.rs` | GHCR job scopes and registry login steps |
| `command/package/pipeline/generate/ci/drift.rs` | Writing generated files; the `--check` comparison, pin-normalised |
| `command/package/pipeline/plan.rs` | `pipeline plan` — discover new work, emit plan.json (schema v5, `PLAN_SCHEMA_VERSION`; v5 adds the declarative `versions[].build` marker and `versions[].cargo`: entries carry `source_version`, `variant`, resolved per-platform `assets` each with an optional publisher `digest`; the document adds top-level `legs` and `versions_resolved`). Contract: `docs/reference/plan-json.md` |
| `command/package/pipeline/plan/env.rs` | `pylock`/`pypi` candidate selection, wheel constraints, per-version lock derivation |
| `command/package/pipeline/plan/drift.rs` | Published-metadata drift: config-digest short circuit, leaf versions, drift entries |
| `command/package/pipeline/plan/legs.rs` | `build_legs(spec)` → the plan's `legs`: per platform key the `runner` label set, `platform_slug`, `docker_platform`, the container legs (a single `_native_` sentinel when the platform declares no `containers:`) and the effective `tests` — `platforms.<k>.tests` **replaces** the top-level list rather than merging with it, which is why legs are keyed by platform and the plan carries no flat `tests`. Derives through the same `resolved_id`/`resolved_shell`/`native_shell`/`platform_key_slug` helpers `generate/ci/matrix.rs` uses, pinned to it by `plan_legs_match_the_rendered_matrix`: a drifting second copy would hand a non-GitHub renderer JUnit names `pipeline push` never looks up, and push fails closed on a missing result. The GitHub renderer does **not** read `legs` — it renders at authoring time, when no plan exists |
| `command/package/pipeline/plan/cargo.rs` | `source.type: cargo` plan entries: `CargoSource::discover` lists the index, `entry` pre-reads one `.crate` and derives the entry (`derive_entry` is the pure half). One path serves `pipeline plan`, plan-less `prepare` and `package check` |
| `command/package/pipeline/plan/consumer.rs` | The one read check every `plan.json` consumer runs before it downloads, builds or calls a registry: re-validates each string that reaches a path, URL or argv with the producer's grammars; failures are `PlanError` (65) |
| `command/package/pipeline/plan/build_step.rs` | The one plan-entry → `BuildStep` derivation; `prepare` records `request_sha256` from it and `push` recomputes it, so the digests cannot drift |
| `command/package/pipeline/prepare/build_task.rs` | `MirrorTask.build` from a plan entry (or the plan-less derivation); one pure function for both paths |
| `command/package/pipeline/prepare.rs` | `pipeline prepare --version V [--plan plan.json]` — download + bundle; `--plan` builds from discover's resolved assets, no source re-crawl (issue #160). `--platform KEY` (repeatable) filters tasks and is required for a build entry (one prepare per build leg); `--bundles-dir DIR` copies each task into the flat layout `test`/`sbom`/`push` read |
| `command/package/pipeline/push.rs` | `pipeline push` — serial push driver, writes run-summary.json |
| `command/package/pipeline/push/alias.rs` | Rolling aliases and the backfill cascade repair (`cascade_backfilled_entries`, `re_cascade_entry`) |
| `command/package/pipeline/push/verdict.rs` | AND-across-containers JUnit evaluation and the resulting `VersionStatus` |
| `command/package/pipeline/push/gating.rs` | Which container legs gate a `+libc.*` platform entry |
| `command/package/pipeline/push/build_record.rs` | Build records at push: each planned build `(V, P)` needs a `bundle-{V}-{slug}-build.json` agreeing with plan, spec and bundle (`build_record_missing` / `build_record_mismatch`); assembles the `sh.ocx.mirror.*` provenance annotations (`rev` = `{version}+{sha8}`, `build.kind`, `cargo.*`) |
| `command/package/pipeline/push/bundles.rs` | Bundle discovery and slug ↔ platform-key mapping |
| `command/package/pipeline/notify.rs` | `pipeline notify` — Discord webhook POST |
| `command/package/pipeline/cascade.rs` | `pipeline cascade` — wraps `ocx package cascade repair --tags-file` (needs ocx ≥ 0.6.2), then announces the tags it left in the registry |
| `command/package/pipeline/sign.rs` | `pipeline sign` — backfill signatures and, with `sbom:`, SBOM attestations over published versions; `--tags`, `--sbom-dir` |
| `command/package/pipeline/sbom.rs` | `pipeline sbom --spec <PATH> [--tags ...]` — produce SBOM documents (every tag when `--tags` is omitted) for the generated `sbom` job |
| `ocx_mirror_spec` | `MirrorSpec` root and its `impl`; shared regexes. Children's types re-exported `pub` at the crate root: members name `ocx_mirror_spec::…`, the root package `crate::spec::…` through its `pub use ocx_mirror_spec as spec` |
| `ocx_mirror_spec::forge` | The announce forge vocabulary `validate_announce_config` checks against — `RepoCoordinate` (`[HOST/]NAMESPACE/PROJECT`), `ForgeKind`, `WriteTransport`, and the six rules over them. **Mirror-owned, not linked**: these types live in `ocx_announce`, an internal-tier crate the satellite linking rule forbids a consumer linking. Fail-fast only — the mirror hands these values to an installed `ocx` binary as argv, and `ocx` parses them again with its own stricter grammar and refuses at exit 64 |
| `ocx_mirror_spec::validate` | Every validation rule. Rejected documents are covered by `tests/fixtures/invalid/*.yml`, one file per rule |
| `ocx_mirror_spec::load` | `load_spec()`, `extends:` chain resolution, shallow merge |
| `ocx_mirror_spec::platform_keys` | Slug and `container_id` derivation — the join key between `prepare`'s bundle name, the renderer's JUnit name, and `push`'s lookup |
| `ocx_mirror_spec::source` | `Source` enum (GithubRelease, UrlIndex, Pylock, Pypi, Cargo) + `PackageIndex`; `deny_unknown_fields` alongside the `type` tag, so a stray or misspelled key is refused instead of silently crawling the wrong thing. `pypi_indexes()` owns the pypi.org default. A `pypi` index URL carrying userinfo is refused at validation — credentials never live in a contributed spec, and the URL would reach `uv`'s argv. `GeneratorConfig`/`UrlIndexVersion` live in `ocx_mirror_source::generator`/`ocx_mirror_source::url_index` (D-P4), re-exported here at their old path. Also `UrlRewrite {from, to}`, the download-host prefix substitution: `resolve()` prefers `OCX_MIRROR_URL_REWRITE` (`<from>=<to>`, split at the first `=`) over the spec block and never merges the two; `apply()` substitutes the prefix and passes a URL that does not carry it through unchanged; `check()` refuses an empty half, a non-`http(s)` prefix, or userinfo in **either** half — in a message naming the part, **never the value**, because the environment form reports it verbatim into a CI log. `resolve()` also normalises both halves through `Url::parse` (WHATWG form): a `from` of `https://GitHub.com/` or `https://github.com:443/` would otherwise validate clean and then match nothing, and a normalised `to` always carries a path, so a crafted upstream URL's remainder cannot reach back into the authority. Every variant declares `url_rewrite` so an env source refuses it *by name* (its proxy seam is `source.indexes`), and `UrlIndexSource` is `{mode: UrlIndexMode, url_rewrite}` — the exactly-one-of `url`/`versions`/`generator` check now yields the mode |
| `ocx_mirror_spec::python_config` | `PythonConfig` (interpreter version/ABI + `interpreter_package` ref, `lock` = pypi lock-derivation options, `entrypoints` = console-script synthesis mode) — required for `source.type: pylock`/`pypi` |
| `ocx_mirror_spec::{build_config,cargo_config}` | `build:` block and `platforms.<p>.build` validation (shared rules, command kind: every platform needs an effective `build.command`; a `build:` with none on an archive source is refused) and `source.type: cargo` / `cargo:` validation; `MirrorSpec::build_kind()` is the one kind decision |
| `ocx_mirror_spec::target` | `Target` (registry + repository) |
| `ocx_mirror_spec::assets` | `AssetPatterns` (platform → regex[] mapping). Keys are `os/arch[/variant][+libc.<flavor>[,…]]` parsed via `ocx_oci::Platform::from_str`; a `+libc.glibc`/`+libc.musl` suffix lands in `os_features` and publishes as an OCI `os.features` entry |
| `ocx_mirror_spec::asset_type` | `AssetTypeConfig` (Archive vs Binary) |
| `ocx_mirror_spec::wheels` | `WheelPatterns` (`wheels:` map, env sources only): platform key (optional single `+libc.<flavor>` os_feature) → ordered wheel-tag prefix filter (admissibility + ranking); `effective_filter` derives per-key defaults (`["any"]` plain linux, `["manylinux","any"]` glibc, `["musllinux","any"]` musl, macosx/win elsewhere); key published verbatim as the image-index platform entry; `base_platform_key`/`libc_feature` helpers |
| `ocx_mirror_spec::value_source` | `ValueSource` — one spec value written inline, fetched over HTTP, read from a file, or produced by a command: a literal string, `{url}`, `{file}` (relative to the spec dir, same 64 KiB cap), or `{generator: GeneratorConfig}`, deliberately the same shape `source.url_index` already uses. Visitor-deserialized with the same exactly-one-of wording as `UrlIndexSource`; `validate(field, errors)` applies the `source.indexes` URL rules including the userinfo refusal, against the caller's dotted field name; `resolve(field, spec_dir)` yields trimmed text and is fail-closed — every failure is `SourceError` (69), so a bound that cannot be produced never widens the window it exists to narrow. The `url:` arm follows `dist_sync::fetch_manifest`, not `url_index::from_remote`: host-keyed auth, `error_for_status`, a 30 s request timeout, and `ocx_mirror_http::read_capped` at 64 KiB |
| `ocx_mirror_spec::versions_config` | Version filter — `new_per_run`, `backfill` order, `poll_interval`, and the two window edges as `Option<Bound>`; `deny_unknown_fields`, load-bearing because an `inclusive:` one level too high would otherwise mirror every release while looking correct. `Bound {version: ValueSource, inclusive}` is spelled either as a bare version string (keeping today's edges — `min` inclusive, `max` exclusive) or as a map where `inclusive` is **required**, one visitor per edge so each knows its own shorthand default. Also `ResolvedBounds` (the `plan.json` `versions_resolved` shape, plus `admits()`), `BoundOrigin`, and `resolve_version_bounds()` — run once per crawling command (`sync`, `check`, `pipeline plan`), never at load, and checked with `filter::version_cmp` rather than `Version::parse` so a pointer serving a four-component PEP 440 release resolves |
| `ocx_mirror_spec::cascade_config` | `CascadeConfig` — `cascade:` as bool or `{schedule}` map (hand-rolled `Deserialize` visitor, so the map branch keeps its `unknown field` diagnostic; map implies enabled); `validate` charset-checks the cron |
| `ocx_mirror_spec::verify_config` | `VerifyConfig` (`deny_unknown_fields` — a `sha265_file:` would otherwise sit in a committed spec verifying nothing): `checksums_file` plus the two digest axes, `github_asset_digest` and `url_index_digest`, both a `DigestPolicy` = `off` \| `if_present` (default) \| `require`. Hand-rolled visitor rather than `untagged`, per the `cascade_config.rs` precedent: the pre-#76 `true`/`false` spelling still parses (`true` = `if_present`, `false` = `off`) and a mistyped name is named. `MirrorSpec::digest_policy()` picks the axis from `source.type` and is `Off` outright for `pylock`/`pypi`, whose wheels verify against the lock's own hashes |
| `ocx_mirror_spec::metadata_config` | Metadata.json path config |
| `ocx_mirror_spec::concurrency_config` | Parallel download/bundle limits, source rate limiting, push retry count (`max_retries`) — no push-parallelism knob (`max_pushes` removed; a spec still setting it keeps parsing, ignored) |
| `ocx_mirror_spec::tests_config` | `TestEntry` (`name` plus exactly one of `command`/`script`/`script_inline`) and `TestKind`; top-level `tests:` schema. `Serialize` as well as `Deserialize`: this type **is** `plan.json`'s `legs.<key>.tests[]` shape, so a field added here widens the plan's wire contract |
| `ocx_mirror_spec::platforms_config` | `PlatformConfig`, `ContainerConfig` (`image`/`shell`/`id`/`setup` — `setup` provisions the leg's image once per leg via `docker build`); `platforms:` matrix schema; per-platform version applicability (`min_version`/`max_version`/`exclude` of `ExcludeEntry`+`Severity`). `runner` is a forge-neutral **label set** — still required, `Vec<String>` through a hand-rolled visitor taking one label or a list (GitHub reads it as `runs-on`, GitLab as `tags`), and the renderer re-emits the single-label spelling unchanged. `ContainerConfig::resolved_id`/`resolved_shell` and `PlatformConfig::native_shell` sit on the spec types because the CI renderer *and* `plan/legs.rs` both derive from them; a second copy hands one of them a join key the other never wrote |
| `ocx_mirror_spec::ocx_mirror_config` | `OcxMirrorConfig` (`rev` only, `deny_unknown_fields`); pins nothing — reported as `ocx_mirror_rev` in `pipeline plan` |
| `ocx_mirror_spec::announce_config` | `AnnounceConfig` (`package`, optional `fork`, `index_repo` as `[HOST/]NAMESPACE/PROJECT` parsed by `ocx_mirror_spec::forge`'s `RepoCoordinate`, optional `forge` / `transport` for a self-hosted GitLab over the git transport, optional `schedule` putting the generated catch-up workflow on a timer — checked by `validate_announce_config`); logical index name, spelled out — never derived from `target` |
| `ocx_mirror_spec::notify_config` | `NotifyConfig`, `DiscordConfig` (`webhook_secret` + `user_id` snowflake); the URL-reject validator itself is `ocx_mirror_spec::validate::policy_check_notify` |
| `ocx_mirror_spec::sign_config` | `SignConfig` (`keyless:` xor `key:`), `KeylessConfig`, `KeyConfig` (string or map — hand-rolled `Deserialize` keeps serde's `unknown field` naming), `KeyFullConfig`, and `Ref` (literal, `env://NAME`, `file://PATH`; `Debug` redacts literals). Shape refusals run in two seats: the raw merged document before deserialization (null block or tag, `key` map without `ref`, non-string secret scalar) and `ocx_mirror_spec::validate::validate_sign_config` over the typed value (mode tags, empty or PEM-bearing ref, literal in a secret-class field, `env://` name grammar, empty `file://`); every refusal is `SpecUsageError` (64) naming the dotted field, never the value |
| `ocx_mirror_spec::registry` | `RegistrySpec` root (`registry.yml`) + `RegistrySource`, `RegistryConcurrency`, `OnError` — a different root type from `MirrorSpec`, not a variant of it (C-001…C-004, C-006); re-exported through `ocx_mirror_spec` alongside `MirrorSpec`, the root façade's `lib.rs` untouched (C-008) |
| `ocx_mirror_spec::dist` | `DistSpec` root (`dist.yml`) + `Select`, `Publish`, `Upload`, `Identity` — the third root type, same tier and re-export shape as `RegistrySpec`. **Convention, third occurrence:** a spec root validates a grammar by calling into the module that owns it (here `ocx_mirror_spec::layout::LayoutTemplate`, as `ocx_mirror_spec::registry` calls `ocx_mirror_spec::destination` and `ocx_mirror_spec::registry::index_host`). The owner of a grammar is the only place that can validate it; since the split every such owner lives in `ocx_mirror_spec` beside the roots, so the upward call into the pipeline this once was is gone |
| `ocx_mirror_spec::prescan` | `pre_scan()` — raw-`serde_yaml_ng::Value` scan of a merged spec document before typed deserialization: credential deny-list at any depth, the `kind:` discriminator (parameterised — `registry.yml` and `dist.yml` pass their expected kind; `load_spec` passes `None` for `mirror.yml`, which skips the `kind:` job and keeps the deny-list), `sources[].index` userinfo (C-005); every rejection is `SpecUsageError` (64), no offending value ever echoed. The deny-list is why `dist.yml` spells its upload credentials `identity:` with `*_env` names — a key called `auth` is refused at any depth, and the guard is worth more than the field name |
| `ocx_mirror_source::generator` | `run(&GeneratorConfig, spec_dir) -> Vec<u8>` — spawn a spec-declared generator under its timeout with `kill_on_drop`, and treat a non-zero exit **or** empty stdout as a hard error (a generator that says nothing is indistinguishable from one that silently failed). Lifted verbatim out of `url_index::from_generator` when a resolved `versions:` bound became a second caller; the one addition is guarding `command.is_empty()` itself rather than inheriting `Source::validate`'s precondition |
| `ocx_mirror_source::github_release` | GitHub API client, tag pattern extraction. octocrab supplies the `Release` model and route building only — the HTTP stack is `ocx_mirror_http`'s, injected as a `tower_service::Service` through `OctocrabBuilder::with_service`, because octocrab's own client reads no proxy variables and trusts the platform store alone. That service path builds only under octocrab's `NoConfig`, so base URI, `User-Agent` and `Authorization` are the transport's |
| `ocx_mirror_source::url_index` | JSON index fetch (remote, inline, generator); the remote fetch builds its client through `ocx_mirror_http`, so it carries the same roots and connect bound as every other mirror-owned request. An asset is an `IndexAsset` — untagged `"<url>"` \| `{url, sha256}`, so the generated schema renders the two forms as a `oneOf` and every generator written against v1 keeps validating: additive, still url-index **v1** under the same `$id`. `split_assets` validates both halves at crawl time — the URL parses, and the declared digest normalises to `sha256:<hex>` through `ocx_oci::Digest`, the same parser the download leg re-applies — so malformed foreign input fails before a gigabyte moves |
| `ocx_mirror_source::pylock` | PEP 751 `pylock.toml` reader → single `VersionInfo` (the app's locked version, PEP 503 name match); wheel selection happens later in `plan.rs`/`prepare.rs` via `ocx_python` |
| `ocx_mirror_source::pypi` | `source.type: pypi` discovery over the **Simple Repository API**: `GET {index}/{project}/` content-negotiated to PEP 691 JSON, falling back to a PEP 503 HTML anchor scan (Artifactory/Nexus serve only the latter). Versions come from the listed *filenames* (`uv_distribution_filename`, re-exported by `ocx_python`) — PEP 700's `versions` key is 1.1-only and has no HTML twin. One `VersionInfo` per version with ≥1 non-yanked file (PEP 592); PEP 440-aware prerelease flag; `assets` stays empty (wheel selection happens later, same as `pylock`). Indexes are tried in order and the first that **has** the project wins — never merged, which is the dependency-confusion guard |
| `ocx_mirror_source::cargo` | `source.type: cargo`: sparse-index discovery, `.crate` fetch, scan and bounded unpack. Owns the C1 grammars (`CrateName`, `BinName`, `CargoFeature`, `RustChannel`), constructible only through their grammar. Children: `discovery` (index lines, fail closed), `fetch` (`dl` host, SSRF floor, capped body), `archive` (the one `.crate` reader behind scan and unpack), `manifest` (bins, `rust-version`, toolchain channel), `body` (capped read) |
| `ocx_mirror_http::auth` | Host-keyed credentials for the mirror's own HTTP legs: `OCX_AUTH_<slug>_{TYPE,USER,TOKEN}` → `netrc` (`$NETRC`, else `~/.netrc`) → anonymous, resolved per **request URL** so one lock naming several hosts sends each host only its own credential. Nothing in `mirror.yml` names a variable — a contributed spec able to do so is a spec able to exfiltrate one (the reason npm/pnpm dropped env expansion from project-level `.npmrc`). The OCI legs keep `ocx_oci::auth`'s own ladder; netrc is deliberately absent there |
| `ocx_mirror_http` | The only constructor for a mirror-owned `reqwest::Client`: bundled Mozilla roots, the platform trust store (`SSL_CERT_FILE`/`SSL_CERT_DIR`) **and** the operator's `OCX_EXTRA_CA_CERTS` — resolved once at startup by `install_extra_roots` through `ocx_config::tls`, and handed to the three OCI client factories via `extra_roots()` (a scan test refuses a fourth factory without it). Also `read_capped(response, label, cap)`, the bounded in-memory body read lifted from `dist_sync::fetch_manifest`: a declared oversize `Content-Length` is refused before a byte is read, and the running total is checked before each chunk, so an endpoint that omits or lies about the header still cannot stream past the cap. Auth, status and 404 policy stay at the call sites — they differ by leg by design, only the read is identical |
| `ocx_mirror_http::retry` | `jitter()` — ±10% backoff spread shared by the `ocx package push` retry ladder (`ocx_mirror_pipeline::ocx_cli::push`) and the GitHub release listing (`ocx_mirror_source::github_release`) |
| `ocx_mirror_pipeline::orchestrator` | `execute_mirror()`: prepare (concurrent) + push (sequential) |
| `ocx_mirror_pipeline::orchestrator::{build_exec,build_files}` | The build window: `build_exec` is the executor seam (`HostBuilds` real, a fake in tests) turning a `BuildStep` into `<task>/content/`; `build_files` writes what a build adds beside the bundle (synthesized authoring metadata, `build.json`) |
| `ocx_mirror_pipeline::build` | Build steps: `BuildStep` (`Cargo` / `Command`) is the seam `MirrorTask` carries. Children: `runner` (one child under a deadline, own process group, no stdin), `scrub` (credential-stripped child environment, hygiene not a boundary), `relay` (log relay: tool-prefixed, control characters stripped, tail kept for the error), `record` (`build.json` and the canonical `request_sha256`), `cargo` (rustup, `cargo fetch`, offline `--locked` build, cargo-cyclonedx), `command` (the spec's argv under the `OCX_MIRROR_BUILD_*` contract) |

| `ocx_mirror_pipeline::download` | Single GET buffered to a file — no retry, no resume; an empty body is an error |
| `ocx_mirror_pipeline::lock_derive` | `pipeline plan`'s per-candidate PEP 751 lock derivation for `source.type: pypi`: shells `uv pip compile` (indexes map onto `--index`/`--default-index` — uv treats the default as *lowest* priority, so the last entry is it — with `--index-strategy first-index` pinned, and credentials injected as `UV_INDEX_<NAME>_*` env, never argv) — universal locks (the default) via `--python-version X.Y`, no interpreter on disk; only `universal: false` materializes the pinned interpreter via `ocx package pull` (`--python <path>`) — relaxes the `requires-python` floor (uv#15995), stamps a provenance header, fail-closed re-parses via `ocx_python::parse_pylock` |
| `ocx_mirror_pipeline::python_prepare` | pylock/pypi env-prepare path (parallel to the archive `orchestrator::prepare_version`): per (version, wheels key) download wheels → verify(sha256==lock) → repack → collide → `compose_env` → write `metadata.json` + N `tar.zst` layers + `env-manifest.json`; entry `platform` = full wheels key (push `-p` verbatim), `platform_slug` = base slug (JUnit naming) |
| `ocx_mirror_pipeline::python_push` | pylock/pypi env-push helpers: read `env-manifest.json`, build the multi-layer `ocx package push --cascade -m META LAYERS…` invocation, spawn it; `register_wheel_layers` also pushes each not-yet-published wheel standalone to its content-addressed `pip-packages/...:<sha256>` repository first, so the app's own layer args' `:from=` mount tail has a source blob to reuse |
| `ocx_mirror_pipeline::ocx_cli` | The `ocx` subprocess boundary: binary resolution and `OCX_*` env forwarding |
| `ocx_mirror_pipeline::ocx_cli::push` | `ocx package push` — argv assembly, one attempt, the retry ladder (`PUSH_TIMEOUT`, `push_once`, `push_with_retry`) |
| `ocx_mirror_pipeline::ocx_cli::create` | `ocx package create` — `CreateRequest` argv (root `--remote` unless `OCX_OFFLINE`/`OCX_FROZEN` is truthy, so a tag-only dependency pins to the registry's current leaf rather than a cached index pointer; `bin_scan` → `--no-bin-scan`/none/`--bin-scan`, `libc_lint: false` → `--no-libc-lint`), one bounded invocation (`CREATE_TIMEOUT`), and `compiled_sidecar_path` (ocx's `<stem>-metadata.json` naming, copied because it lives in `ocx_cli`) |
| `ocx_mirror_pipeline::ocx_cli::announce` | `ocx package announce <package>` — credential gate over both rungs of `ocx`'s API ladder (`OCX_ANNOUNCE_TOKEN`, and the GitLab job token under `transport: git`), `TagSource`, argv (`--fork`/`--forge`/`--transport` only when the spec sets them), one bounded invocation |
| `ocx_mirror_pipeline::verify` | `verify(config, client, file, asset_name, declared_digest, require_digest)`: the publisher-declared digest first, then `verify.checksums_file`. The download URL is deliberately **not** a parameter — the check is host-independent, which is what makes rewriting the download host safe. `off` is expressed by the caller passing no digest (`DigestPolicy::apply` at the three `MirrorTask` construction sites), so there is no policy to re-read here; `require` with nothing declared fails the asset *after* the download, one wasted fetch bought for one place owning the policy |
| `ocx_mirror_pipeline::package` | Lay the asset out into the content tree (extract, binary placement, the #51 chmod), resolve the spec's metadata file, render the authoring sidecar — bundling is `ocx package create`'s |
| `ocx_mirror_pipeline::push` | Push to registry + cascade tag compute |
| `ocx_mirror_pipeline::mirror_task` | `MirrorTask`: self-contained work unit |
| `ocx_mirror_pipeline::mirror_result` | `MirrorResult`: Pushed/Skipped/Failed |
| `ocx_mirror_pipeline::registry_copy` | The copy engine: by-digest transfer of manifests and blobs from a source registry into the destination registry (C-021…C-026, C-046) — classifies nothing, no tag parsed or cascade computed; a sibling of `ocx_mirror_pipeline::registry_sync`, not a child, matching the crate's flat-siblings-with-child-directories shape (`orchestrator.rs` + `orchestrator/`, `ocx_cli.rs` + `ocx_cli/push.rs`) |
| `ocx_mirror_pipeline::registry_sync` | `registry sync`'s run: pre-flight over every source (client → catalog → filter/expand), then collision detection across all sources, then the per-source copy pass, then the report (C-040, C-044); children own the rest |
| `ocx_mirror_spec::glob` | `Glob` — compiled `include:`/`exclude:` package-name pattern, literal characters plus `*` only, built on the direct `regex` dependency (C-009, C-010) |
| `ocx_mirror_spec::destination` | Where a copied package lands: `DestinationTemplate` expansion over five placeholders (`{registry}`/`{namespace}`/`{package}` resolved in the pre-flight; `{upstream_host}`/`{upstream_repository}` read from each package's root and expanded in phase 2, so their collisions are not a pre-flight check), the OCI repository grammar guard, prefix containment, the `oci://` pointer, collision detection (C-011…C-015) — the destination trust boundary, every rule refuses rather than normalises |
| `ocx_mirror_pipeline::registry_sync::catalog` | The source side: SSRF-guarded HTTP client + the four index-tree fetches (`config.json`, `c/index.json`, `p/<ns>/<pkg>.json`, and the README/logo objects a root's `desc` names under `p/<ns>/<pkg>/o/` — verified against their digests, C-048), plus the SSRF check on a root's physical `repository` host (C-016…C-020) — two separate trust mechanisms for two trust situations: the index base URL is operator-authored config, a root's `repository` pointer is foreign data. `catalog::index_host` itself lives in `ocx_mirror_spec::registry::index_host` (moved down, D-P4/C1). The description fetch is the one place this module tells C-040's classes apart: foreign bytes that will not validate (a dangling `desc` reference, a digest mismatch) are `ExecutionFailed` and fail one package; a read that did not answer stays `SourceError` and aborts |
| `ocx_mirror_pipeline::registry_sync::cache` | The run's out-of-tree state, derived from `sha256(canonicalized output path)` and kept outside `output:`: the source-catalog digest file, the lock directory (C-037, C-038), the rollback mark and the `<as>.served` record, the digests of the `c/index.json` this mirror last published, which a mirror-signed seed must match (`check_seed`; pending two-digest form across a swap, settled one-digest form after; written by `write_durably`) |
| `ocx_mirror_pipeline::registry_sync::index_write` | Writing the servable index tree: store construction (locks redirected out of `output:`), the root rewrite + tag merge, the per-package `CatalogTransaction`, dispatch objects, the README/logo objects beside them and their prune once the root no longer names them, `config.json`, the skip predicate (four conditions — the fourth compares every package-level field, so a description-only change re-syncs), `--repair-catalog` (C-027…C-036, C-047, C-048) — writes are additive for tag history; the mirror owns its own tag-union merge because `CatalogTransaction::write_root` itself is merge-blind, and the only deletion it ever performs is of a non-`.json` object under `o/` that no root field references |
| `ocx_mirror_pipeline::registry_sync::plan` | The pre-flight phase: filter → expand → collide → short-circuit → per-root fallback → work list, plus the `--dry-run` byte estimate (C-039, C-043) — runs before a single byte is copied, over every source |
| `ocx_mirror_pipeline::registry_sync::report` | The run report + its two renderings (C-042, C-043's output half); local `OutputFormat` + free `report_*` function convention, since no `Printable` trait is reachable from this crate |
| `ocx_mirror_pipeline::registry_sync::index_check` | The upstream index check: fetch and judge the source's `c/index.json` signature under `index_publishers`, yielding an `UpstreamIndex` verdict |
| `ocx_mirror_pipeline::registry_sync::served_index` | `decide()`: the pure served-index rule (rows 0 to 8) from the upstream verdict and the spec's keys |
| `ocx_mirror_pipeline::registry_sync::serve` | The served-index writers per decided mode, and the one place the served record is written |
| `ocx_mirror_pipeline::registry_sync::stage` | The `<output>/.<as>.stage-<random>` staging tree, the seed check against the `.served` record, the atomic swap, and the read behind `--adopt-served-index` |
| `ocx_mirror_pipeline::registry_sync::subset` | Tag and platform subsets: ocx `is_compatible` matching, so `linux/arm64` does not select `linux/arm64/v8` |
| `ocx_mirror_pipeline::registry_sync::resign` | Re-signing: verify upstream under the root's `publishers`, copy, sign the copy, append the mirror's entry; `resign_*` slugs |
| `ocx_mirror_pipeline::sbom` | SBOM production for `sbom:` specs: `attach`, `upstream` fetch, `command` runner, `minimal` CycloneDX generator, `dependencies` merge, `backfill` |
| `ocx_mirror_pipeline::sign_backfill` | Backfill signing of already-published versions for `pipeline sign` |
| `ocx_mirror_pipeline::dist_sync` | `dist sync`'s run: fetch the upstream `dist.json`, apply `select:`, mirror each archive into `output:` at the rendered layout, rewrite each row's `url`, then write `dist.json` + `dist/<sha256>.json` and optionally upload. Two invariants live here: **clobber-safety** (a run that cannot place every selected archive publishes no manifest at all — and its second half, a run that selected *nothing* publishes nothing either, since that case passes the partial-run guard trivially) and **publish order** (archives → snapshot → rolling manifest last). No `.sha256` sidecar is emitted: nothing read one (`install.sh` uses the manifest's inline per-row `sha256`), and Artifactory reads a `*.sha256` PUT as a checksum declaration about the sibling rather than as a file, so it could not be served faithfully either. Each row is probed against the destination, fetched, uploaded and cleaned up as **one unit** (`mirror_row`) rather than in two phases, so a PUT overlaps another row's GET; `max_downloads` bounds rows in flight and an inner semaphore bounds concurrent PUTs at `max_uploads`. The probe compares the store's reported `X-Checksum-Sha256` against the manifest's declared digest, so an archive already in the store costs neither transfer and the skip is verified rather than existence-only (a store reporting no digest degrades to existence). Two error classes: a fetch failure reds one row and the pass continues, a destination refusal aborts the run (`RowStep`). `retain_archives` (auto = `upload.is_none()`) discards each staged archive once its upload is confirmed, so peak disk is `max_downloads × largest archive` rather than the whole mirror. The two-file tail (snapshot, then rolling manifest) stays sequential because its order is the invariant. Only content-addressed paths are HEAD-skippable — `dist.json` is rolling and republished every run (`upload::Precheck`). The upstream manifest fetch is capped at 8 MiB the same way `registry_sync::catalog` caps an index document |
| `ocx_mirror_pipeline::dist_sync::installers` | `publish.installers` (opt-in): site-patched copies of the setup.ocx.sh installers. `prepare` runs **before** the archive pass — resolves `ca_bundle`/`managed_config` (`ValueSource`; a `'` is refused, every dialect single-quotes the value), fetches each upstream installer (host-keyed auth, 1 MiB cap) and fails closed if a placeholder about to be filled is absent; its rolling and per-version paths are claimed in the same `claimed` map as the archive layout. `Prepared::write` runs **after** the manifest: rolling copy embeds the rolling `dist.json` URL, the pinned copy (named by its own sha256) and the per-version copy (same bytes, under `publish.layout`'s directory for the manifest's stable `latest`) embed the snapshot URL. `OCX_INSTALL_MIRROR_URL` is never filled — the manifest is already rewritten. Upload order extends the publish invariant: pinned (`HeadFirst`) → per-version → rolling last |
| `ocx_mirror_pipeline::dist_sync::manifest` | The `dist.json` type, its filter/re-point pass, and the hand-rolled renderer. Unknown keys round-trip via `#[serde(flatten)]`; the rendering puts every leaf object on one line and emits `latest` first because `install.sh`'s `get_latest_version` / `dist_row` parse with `grep -o '{[^{}]*}'`, which is line-based. That cross-repo contract is pinned from this side by an acceptance test running the same pipeline — `ocx-sh/www-setup` shares no CI with this repository |
| `ocx_mirror_spec::layout` | `LayoutTemplate` — plain substitution over `{version}`/`{tag}`/`{target}`/`{filename}`/`{channel}`, same closed-set doctrine as `DestinationTemplate`; `InstallerTemplate` does the same for `publish.installers`, with a per-kind placeholder set (`{filename}`/`{shell}` always, `{sha256}` for snapshots, `{version}`/`{tag}` for version copies). The run's containment boundary: every substituted value comes off a foreign manifest and is refused, never normalised, if it is not a single safe path component |
| `ocx_mirror_pipeline::dist_sync::upload` | The native HTTP PUT: one implementation (Artifactory generic, Nexus raw, GitLab generic, WebDAV are the same request; Azure differs by a header), HEAD-before-PUT idempotency **only under `Precheck::HeadFirst`** (the content-addressed `dist/<sha256>.json` snapshot); `dist.json` and the archives PUT under `Precheck::Unconditional` (an archive has already been probed by `mirror_row`, so a second HEAD would re-ask a settled question). Four `X-Checksum-*` headers (MD5/SHA-1/SHA-256/SHA-512) computed off the body in one `spawn_blocking`, env-resolved credentials with redacting `Debug`, retry on transport/5xx/429 only — never 4xx — and `Retry-After` clamped to 300 s |
| `ocx_mirror_pipeline::dist_sync::report` | The `dist sync` report + its two renderings; same local `OutputFormat` + free `report_*` convention as `registry_sync/report.rs` |
| `ocx_mirror_pipeline` (`lib.rs`) | Crate root: module declarations only. `ocx_cli` is always reached as `crate::ocx_cli::…` / `super::…`, never `ocx_cli::` at a path root, which ocx's satellite scan reads as the forbidden `ocx_cli` crate |
| `ocx_mirror_spec::annotations` | OCI annotations on every published index: `ocx package push --ci-annotations=<provider>` (GitHub + GitLab: source, revision, created, version) under the spec's `annotations:` overlay, rendered as the `--annotation KEY=VALUE` tail that overrides it. The provider is named, never autodetected — a bare `--ci-annotations` outside CI is exit 64. `image.created` is the one key the mirror pins itself, once per run and only on GitHub Actions, which exposes no pipeline clock: without it each platform's own `ocx package push` would date one version's legs apart |
| `ocx_mirror_report::discord` | Discord webhook HTTP client |
| `ocx_mirror_report::junit` | JUnit XML parser; produces `TestResult` per `(V, P, C, name)` |
| `ocx_mirror_report::run_summary` | `RunSummary` schema (serialized to run-summary.json) |
| `ocx_mirror_spec::version_platform_map` | Tracks `(version, platform)` pairs across push legs |
| `ocx_mirror_spec::normalizer` | `normalize_version()`: add build timestamp |
| `ocx_mirror_source::resolver` | `resolve_assets()`: apply regex patterns to asset names |
| `ocx_mirror_spec::filter` | `filter_versions()`: apply bounds, prerelease skip, backfill cap — it takes the run's `ResolvedBounds` rather than re-reading the spec's strings, so a bound fetched from a vendor pointer reaches the same seam a literal one does. Also `pep440_sort_key()` — the total order over version strings that `plan` and `push` sort by — and `version_cmp()`/`within_bounds_ex()`, the comparator every bound routes through: `ocx_package::version::Version` first, PEP 440 for the ≥4-component releases it rejects, fail-open when neither parses. `within_bounds()` is the 3-arg min-inclusive/max-exclusive wrapper the per-platform windows and `exclude:` ranges keep; `versions.min`/`max` carry their own edges and go through `ResolvedBounds::admits`, as does `select_pypi_candidates` |
| `ocx_mirror_error` | `MirrorError` variants and exit code mappings; generic crates (`ocx_mirror_http`, `ocx_mirror_report`, `ocx_mirror_source::github_release`) return local `thiserror` leaf errors, converted here via `impl From<Local> for MirrorError` — same variant, same rendered message (E2/D-P5) |
| `ocx_mirror_error::cargo` | `classify_error` for `source.type: cargo` failures: index or `.crate` refusal → `CargoError` (65), `rustup`/`cargo-cyclonedx` missing or an ancestor `Cargo.toml` → `BuildEnvironment` (78); beside `MirrorError` so the source crate never names it |
| `ocx_mirror_error::{pylock,pypi}` | `classify_error` — exit-code classification for `source.type: pylock`/`pypi` failures: pylock — a `LockError` in the chain → `PylockError` (65); pypi — a 404 from every index → `PypiError` (65); anything else (unreadable file, connection, 5xx, malformed body) → `SourceError` (69) |
| `lib.rs` | Library root. Public surface is `Command`, `error`, `spec` and `install_extra_roots` (the binary's startup gate — `main` runs it before `Command` dispatch so a bad `OCX_EXTRA_CA_CERTS` bundle exits under `ocx`'s own code) and nothing else — a wide surface would silence `dead_code`, which the crate denies on |
| `main.rs` | `Cli` + `main()`; everything else lives in the library |
| `ocx_mirror_test_support` | Dev-only. `OCX_ENV_LOCK` — one guard per test binary serialising the tests that read or write the process-global `OCX_*` environment — plus `EnvRestore`/`no_ci_env`, the flaky fake `ocx` push, and `install_crypto_provider` |

## Pipeline Architecture

**Two-phase**: prepare (concurrent) then push (sequential by version).

### Phase 1: Prepare (concurrent)

1. Fetch upstream versions (GitHub API or URL index)
2. Resolve assets per platform (regex match)
3. Filter versions (min/max, prerelease, backfill cap)
4. Parallel: download → verify → **extract → chmod declared binaries → `ocx package create`** → drop tree (two independent semaphores: I/O vs CPU)

The mirror is a thin orchestrator here: it lays the tree out (asset types, `strip_components`, binary renaming, bare compressed binaries — create's `--extract` knows none of that) and then hands it to **one** `ocx package create <content> --platform --metadata --output --force -j` subprocess (`ocx_mirror_pipeline::ocx_cli::create`). Create owns everything the published metadata needs from the tree and the index: it pins tag-only dependencies to the platform's manifest digest (issue #90), runs `bin_scan`, the publish-time validation and the libc check, and writes the bundle plus the compiled `bundle-metadata.json`, which the mirror renames to `metadata.json` (the CI `cp` step's and push's input) after `reject_empty_scan` passes on it. Never re-implement a create step in-process — a second copy of create's projection is what refused every tag-only dependency.

The bolded window is load-bearing, because the tree is gone afterwards. The chmod runs before create (keyed on the *hand-declared* `binaries`, and skipped under `verify`, whose refusal of a non-executable declared name it would otherwise pre-empt). A resume — `bundle.tar.xz` **and** `metadata.json` on disk, and `authoring-metadata.json` (create's `--metadata` input) byte-equal to what the spec renders today — reuses both verbatim and re-runs `reject_empty_scan` on the sidecar. A bundle without its sidecar is an interrupted create, and a changed or missing authoring file means the spec moved; both are created again from the archive still on disk, with the stale sidecar deleted first so a failed re-create cannot leave it adoptable. So a spec metadata fix reaches a work dir `package sync` kept across a failed push, but a flipped `libc_lint` does not — a bundle on disk is **not** evidence the libc check passed — and the operator must discard it. No warning fires for this: it would fire on every resumed run. The publisher-declared digest is the one exception: it reads the downloaded archive rather than the content tree, so the resume branch **does** re-check it, and refuses the bundle outright when the archive is gone (the operator deletes the bundle to re-download and re-verify).

The download-free paths (`pipeline plan`'s drift check, `pipeline patch`) cannot run create, so `ExpectedMetadata` is `published: None` while a dependency is tag-only and adopts the published pin for the same registry/repository/tag (`adopting_pins_from`, the `adopting_binaries_from` precedent). No match after adoption is drift that `patch` refuses by name — only create pins.

### Phase 2: Push (sequential by version, oldest first)

1. Push bundle to registry, each attempt bounded by a 3600s timeout; a
   transient failure (`ocx package push` exit 75, a transparency-log outage
   under `sign:` included; exit 69 and 82 are never retried, since a rerun
   would not change that outcome) is retried up to `concurrency.max_retries`
   extra attempts with 1s-doubling-to-30s-capped backoff plus ±10% jitter
2. Cascade derived tags if enabled (X.Y.Z → X.Y → X → latest)
3. Track pushed (version, platform) pairs for cascade correctness
4. Complete the cascade for the platforms an EARLIER run published
   (`push/alias.rs::cascade_backfilled_entries`)

Step 4 exists because `--cascade` merges only the pushed leg's own platform
entry into each rolling tag, so both push loops give it to *every* leg of a
whole version. That covers a version published in one run and not one completed
across two: the first run withholds `--cascade` while the version is still
partial, and `pipeline plan` trims the tiles it published from the backfill
run, so nothing ever cascades them and `X.Y`/`X`/`latest` end up holding the
backfilled platform alone. The repair re-emits each such entry from the
registry's own descriptors (published layers by digest + published config
metadata verbatim, the `pipeline patch` mechanism), and **skips** any entry
whose config bytes the running build would not reproduce exactly — a re-push
there would rewrite the platform manifest digest instead of only moving tags.
Best-effort: the packages are published either way, so a failure warns.

Under a stamped `build_timestamp` a partial run leaves only `X.Y.Z_<stamp>`, so `filter_versions` looks the version up through `VersionPlatformMap::published_tag` (bare tag, else the newest stamp) and plans the backfill into that tag; the cascade repair then reads that tag's index.

With `sign:` set on the spec: push signs each platform manifest inline as it
lands, the closing sign sweep signs each index once its tag is written, and
the legacy in-process leg signs per reference (platform, then tag) with no
sweep of its own.

The 75/69 split above only exists from **ocx ≥ 0.5.3** onward, and the
Rekor-outage-as-75 arm only from the ocx release carrying the exit-code collapse
(83–87 retired, 82 is `Unsupported`; `adr_exit_code_taxonomy.md` in
`ocx-sh/ocx`) — an older `ocx` exits 83 for that outage, which this build no
longer retries; the floor is whatever release the submodule pointer names — the `ocx`
binary that actually runs the push subprocess, i.e. whatever `ocx.toml` /
`ocx.lock` toolchain the running `ocx-mirror` is co-located with, not the
separately-pinned `ocx` version a *generated* downstream workflow bakes into
its own `setup-ocx` step. An older `ocx` maps every registry-client failure to
exit 69, so a stale toolchain pin retries nothing regardless of
`concurrency.max_retries`, and there is deliberately no runtime warning for
it — the invariant is enforced by keeping this repository's own `ocx.toml` /
`ocx.lock` current, the same discipline the prepare-window invariant above
depends on.

**ocx ≥ 0.5.5 is a hard floor, not a degradation.** From 0.5.5 the sidecar
`pipeline prepare` writes carries no top-level `platform` key (the platform
travels on `--platform`), and an older `ocx package push` / `package test`
demands the key and exits **65** — not a retried code — on every push leg.
`ocx.toml` pins `ocx` itself for exactly this reason, so a local `task verify`
and CI agree; the baseline setup action (`ocx-sh/conventions` `actions/setup`, pinned in
`verify-basic.yml`) carries the same floor and moves with the baseline version.

**Four legs raise that floor.** Three are rejected by an older binary with exit
**64**: `pipeline announce` (`ocx_mirror_pipeline::ocx_cli::announce` spawns the
positional package, 0.6.1, and `--tags-file`, the 0.6 replacement for
`--tags-from-file`), `pipeline describe` (`command/package/pipeline/describe.rs` spawns
`package description push`, which did not exist as a subcommand — 0.6.0), and
`pipeline cascade` (`command/package/pipeline/cascade.rs` spawns `cascade repair --tags-file`,
which replaced `--announce-tags` in **0.6.2** with no window, then reuses
`invoke_announce`). The fourth is `pipeline prepare` / `package sync`
(`ocx_mirror_pipeline::ocx_cli::create` spawns `ocx package create --platform
--metadata`): create pins a tag-only dependency per platform, and resolving
then pushing an `ocx.sh/…` index-routed pin needs ocx-sh/ocx#504's fix —
**0.6.3**. Every prepare spawns create, so the effective floor is 0.6.3 for
every mirror repository; `setup-ocx` pins and `ocx.toml` move with the
submodule pointer.

## Spec Format (YAML)

Key fields: `name`, `target` (registry + repo), `source` (GithubRelease, UrlIndex, Pylock, Pypi or Cargo), `assets` (platform → regex[]; keys may carry a `+libc.glibc`/`+libc.musl` suffix to publish per-libc variants sharing one os/arch), `asset_type` (Archive/Binary), `cascade` (bool, or a map `{schedule}` that also puts the generated repair workflow on a timer), `versions` (min/max bounds, new_per_run, backfill), `verify` (two digest policies + `checksums_file`), `concurrency`, `bin_scan` (off/auto/verify), `libc_lint` (bool, default **on** — total opt-out for the create-time libc check, mirroring `ocx package create --no-libc-lint`). Env sources (`pylock`/`pypi`) replace `assets`/`asset_type`/`variants` with the required `wheels:` map (`ocx_mirror_spec::wheels`); libc is an `os.features` platform axis there — no variant/libc tag prefix, one image index, per-key entries (`build_timestamp` stamps an env tag exactly as it stamps an archive one); push gates each entry's JUnit by libc-compatible container legs (`ocx_mirror_spec::infer_libc_from_image`, shared from the spec crate).

Source types:
- `github_release`: `{owner, repo, tag_pattern}` — regex with `(?P<version>...)` capture
- `url_index`: Remote URL, inline versions, or generator command; one asset is either `"<url>"` or `{url, sha256}`
- `cargo`: build a crate from a sparse registry index; no download of an upstream binary (`cargo:` block, `build:` shared with command builds)
- `pylock` / `pypi`: env sources — see `ocx_mirror_spec::wheels` and the `python:` block

`source.url_rewrite: {from, to}` (both `http(s)` prefixes, credentials refused in either half)
substitutes the **download** host while discovery stays where it is; `github_release`/`url_index` only, refused by
name on the env sources. `OCX_MIRROR_URL_REWRITE=<from>=<to>` replaces the spec's block wholesale —
operator-set, never spec-named, and the seam is the tail of `list_upstream_versions`, so `sync`,
`check`, `pipeline plan` and a `--plan`-less `prepare` all see rewritten URLs and `plan.json`
carries them.

Several fields take two spellings, each keeping the older one byte-compatible:

| Field | Short form | Long form |
|-------|-----------|-----------|
| `verify.github_asset_digest`, `verify.url_index_digest` | `true` / `false` | `off` \| `if_present` (default) \| `require` |
| `versions.min`, `versions.max` | a version string (min inclusive, max exclusive) | `{version, inclusive}` — `inclusive` **required**, `version` a literal, `{url}` or `{generator}` resolved once per run |
| `platforms.<k>.runner` | one label | a list of labels (GitHub `runs-on`, GitLab `tags`) |
| `cascade` | `true` / `false` | `{schedule}` |

`source:`, `verify:` and `versions:` carry `deny_unknown_fields`: a stray key under any of the three
used to leave a spec looking correct while mirroring the wrong thing.

Spec inheritance via `extends:` (shallow merge, child override parent). `extends:` cannot contribute
`source.url_rewrite` alone — that is what the environment override is for.

### Per-platform version applicability

`platforms.<p>` carries `min_version` (inclusive) / `max_version` (exclusive) / `exclude` (list of `ExcludeEntry`: single `version` or a `min_version`/`max_version` range, `severity: broken|skip` default `broken`, optional `reason`). The single source of truth is two predicates on `MirrorSpec`: `platform_applies(version, platform)` and `exclude_hit(version, platform)` (both strip build metadata via `parent()` before comparison, reusing the `ocx_mirror_spec::filter` min-inclusive/max-exclusive convention).

Enforcement choke points:
- **Resolve** — `plan.rs::build_plan_report` + `prepare.rs::build_tasks_for_version` drop non-applicable `(V,P)` via `platform_applies`, so they never reach `plan.json`, are never scheduled/built/tested, and never red the run.
- **Test matrix** — the generated `workflow.yml` test loop skips a version when `matrix.platform ∉ version.platforms` (the discover output already excludes them). Same mechanism fixes the backfill-partial false-red.
- **Push visibility** — `push/gating.rs::collect_excluded_platforms` records `severity: broken` excludes into `VersionSummary.platforms_excluded` (`ExcludedPlatform { platform, reason }`); `skip` stays silent.

To re-enable a pair, delete the entry (next clean run backfills). Use these fields instead of bumping the global `versions.min` for a late-added / dropped / broken platform.

### Discord notify

`notify.discord.user_id` (snowflake, non-secret) is inlined by the renderer into the notify job env as `OCX_MIRROR_DISCORD_USER_ID`. `notify.rs` emits **one Discord message per published version** (one embed each — avoids Discord's 1024-char field cap and reads as a distinct notification per release); a message carrying a partial/failed version is prefixed with a scoped `<@id>` mention. Consecutive POSTs are paced (~750ms) and `ocx_mirror_report::discord::post` retries HTTP 429 honoring `retry_after` (3 retries, capped) to stay under Discord's webhook rate limit. `ocx_mirror_report::discord` carries `content` + `allowed_mentions` (`parse: []` + explicit `users` so only that user pings). 🔒 rows render `platforms_excluded`.

## Error Model

`MirrorError` enum with exit codes, owned by `ocx_mirror_error`. See `ocx_mirror_error::MirrorError::kind_exit_code`.
Generic crates never name `MirrorError`; each returns local leaf `thiserror` variants whose
`Display` is byte-identical to the `MirrorError` variant it maps to, and `ocx_mirror_error`
carries the `From<Local> for MirrorError` impls (E1/E2/D-P5, `adr_bazel_crate_split.md` § C3).

| Variant | Exit code | Meaning |
|---------|-----------|---------|
| `SpecInvalid` | 65 (DataError) | Schema validation failed |
| `SpecNotFound` | 79 (NotFound) | `mirror.yml` not found at spec path |
| `ExecutionFailed` | 1 (Failure) | Mirror pipeline execution error |
| `SourceError` | 69 (Unavailable) | Upstream source unreachable |
| `PylockError` | 65 (DataError) | `source.type: pylock`/`pypi` resolution failure: no locked package matches the app name, invalid platform/variant, no compatible wheel (`select_wheels`), wheel sha256 ≠ lock hash, collision, or compose failure — all malformed spec/lock content, not a transient resource. Also covers a `pypi` lock-derivation `uv pip compile` non-zero exit or fail-closed re-parse rejection (`lock_derive.rs`). `RepackError` maps to `ExecutionFailed` (1); download failure to `SourceError` (69); `uv` binary missing/spawn failure, timeout, or interpreter materialization failure also maps to `ExecutionFailed` (1) |
| `PypiError` | 65 (DataError) | `source.type: pypi` discovery failure classified as malformed input: a Simple API 404 from **every** configured index (the package name exists on none of them). A genuinely unreachable index — connection refused, timeout, 5xx, 401, malformed body — stays `SourceError` (69), because it means "unknown", not "absent"; see `ocx_mirror_error::pypi::classify_error` |
| `TargetError` | 69 (Unavailable) | Target registry read failed (tag list / manifest fetch) — fail-safe abort instead of re-flagging published versions as new (issue #157) |
| `SpecUsageError` | 64 (UsageError) | Invalid `mirror.yml` usage: hardcoded webhook URL, empty `tests:`, ambiguous shell, `ocx_install:` block, a malformed `sign:` block (`ocx_mirror_spec::sign_config`), a credential-named key anywhere in the document (`ocx_mirror_spec::prescan` deny-list), or a malformed `OCX_MIRROR_URL_REWRITE` — no `=` separator, an empty half, a non-`http(s)` prefix, or userinfo in `to`; the message names the variable and never its value, because it reaches a durable CI log |
| `RendererDrift` | 65 (DataError) | `--check` mode: generated files differ from current spec |
| `JunitParseError` | 65 (DataError) | JUnit XML parse failure in `pipeline push` |
| `RunSummaryError` | 65 (DataError) | Cannot read or write `run-summary.json` |
| `CargoError` | 65 (DataError) | `source.type: cargo` index or `.crate` refusal: unparseable index line, duplicate version, `config.json` without `dl`, forbidden archive entry, `.crate` over cap, no binaries, no `Cargo.lock`, refused toolchain file; slug `cargo_error` |
| `BuildEnvironment` | 78 (Config) | A build leg's host is unfit: `rustup` or `cargo-cyclonedx` not on `PATH`, or an ancestor `Cargo.toml`/`.cargo/config` above the work directory; slug `build_environment` |
| `PlanError` | 65 (DataError) | `plan.json` missing/malformed, version absent from plan, or plan lacks resolved assets (`prepare --plan`) |
| `TemplateError` | 74 (IoError) | Workflow template render failure |
| `WebhookUnavailable` | 69 (Unavailable) | Discord 5xx / timeout in `pipeline notify` |
| `WebhookPermissionDenied` | 77 (PermissionDenied) | Discord 401/403 — webhook secret likely rotated |
| `CascadeUnrepaired` | 65 (DataError) | `ocx package cascade repair` ran and findings remain — carries `ocx`'s own exit 65 through unchanged, so an audit result never reads as the tool breaking (which stays `ExecutionFailed`) |
| `IndexWriteError` | 74 (IoError) | A local filesystem write into the served index tree under `output:` failed (root document, `c/index.json`, `config.json`, dispatch object, `--repair-catalog`) — always aborts the run, never the package. **Two classes, not one**: `ocx_mirror_pipeline::registry_sync::index_write`'s own `refused()` helper documents the split by *whose fault it is* — a shape or validation refusal of *upstream* bytes (a root that is not a JSON object, a dispatch object that fails `validate_image_index`) fails only that package as `ExecutionFailed` (1) instead, so a hostile source cannot deny a whole mirror by publishing one malformed package; only a genuinely local write failure (disk full, `EACCES`, a broken output tree) is `IndexWriteError` |
| `ServedIndexUnrecognized` | 65 (DataError) | A mirror-signed source's served tree, copied into the stage as its seed, is not the `c/index.json` this mirror last published or adopted (`registry_sync::stage`, checked on the staged copy before any write; no record means refuse, no trust on first use) — fails the source, not the run unless fail-fast; slug `served_index_unrecognized`; the reset is moving `<output>/<as>` out (CWE-345) |
| `AdoptServedIndexRefused` | 78 (Config) | `registry sync --adopt-served-index` against a spec with nothing to adopt: no `index_sign`, or a verbatim source; slug `adopt_served_index_refused`. A served tree the act cannot adopt as it is (a record naming another digest under the bare flag, a symlinked or missing catalog, a named digest no source serves) is `ServedIndexUnrecognized` (65) |
| `ResignSignFailed` | the child's code (`sign_exit_code`) | `ocx package sign` failed while re-signing a copied manifest; slug `resign_sign_failed`; 69/74/75 end the run |
| `ResignDestinationCrowded` | 78 (Config) | The re-sign destination holds more candidates than the 8-candidate window can judge; slug `resign_destination_crowded` |
| `ResignUpstreamTooLarge` | 65 (DataError) | An upstream attestation or signature blob exceeds the size cap; slug `resign_upstream_too_large` |
| `ResignCredentialRefused` | 78 (Config) | The re-sign step refused a credential-bearing input; slug `resign_credential_refused` |
| `SubsetSelectsNothing` | 78 (Config) | A `tags:`/`platforms:` subset selects no tag. Package level: the upstream offers the wanted os and architecture and only `os.features` or `variant` differ (a near miss), so the filter is wrong. Source level: no package of a source with `tags`/`platforms` copied or was current, and nothing is published. A package with no near miss is `PackageOutcome::Excluded`, not an error; slug `subset_selects_nothing` |
| `IndexSignFailed` | 1 (Failure) | `ocx index sign` of the served root failed; slug `index_sign_failed` |
| `IndexFormatUnsupported` | 65 (DataError) | A source index declared a `config.json` `format_version` above the one `ocx_index` supports (carries the declared version) — not transient, so `SourceError` (69) would make CI retry forever on something retry can never fix; the run writes nothing |

## Test Pipeline {#test-pipeline}

`ocx-mirror package pipeline` is a family of subcommands that together implement per-mirror CI pipelines. The pipeline smoke-tests every `(version, platform)` pair before publishing to the registry, preventing broken packages from reaching users.

### Subcommand contracts

| Subcommand | Role in pipeline | Key invariant |
|-----------|-----------------|---------------|
| `pipeline generate ci` | Renderer — writes `.github/workflows/{mirror,describe,verify-generated}.yml` | Idempotent; `--check` exits 65 on drift. Emits `verify-generated.yml` (drift guard, R4) unless `allow_manual_edits: true`. Rejects hardcoded webhook URLs at parse time (R3) |
| `pipeline plan` | Discover — find new work | Side-effect-free for `github_release`/`url_index`/`pylock` (cargo pre-reads one `.crate` per new version); calls registry + source, emits `plan.json` (schema v5: resolved asset URLs per entry, each with an optional publisher `digest`, plus top-level `legs` — the spec's test matrix resolved per platform — and `versions_resolved`, the window both edges resolved to. Contract and compatibility promise: `docs/reference/plan-json.md`; `ocx-mirror schema plan` emits it). For `source.type: pypi`, additionally derives one PEP 751 lock per candidate version into `--locks-dir` (default `./locks`, via `ocx_mirror_pipeline::lock_derive`) — not side-effect-free for that source type; each entry's `pylock` field carries the derived lock's path |
| `pipeline prepare --version V [--plan plan.json] [--platform KEY]... [--bundles-dir DIR]` | Prepare — download (or build) + bundle | One version across all platforms (a build entry needs `--platform`, one prepare per build leg; `--bundles-dir` copies each task into the flat layout `test`/`sbom`/`push` read); writes `bundle-{V}-{P}.tar.xz` per platform. With `--plan`, tasks come from the plan's resolved assets — the source is never queried (one crawl per run, issue #160); without it, falls back to a standalone crawl |
| `pipeline push [--plan P --plan-sha256 HEX]` | Push — publish greens | `--plan-sha256` authenticates the plan before anything publishes (mismatch exits 65); a build kind requires `--plan`; serial driver; AND across containers for each `(V, P)`; sole cascade-tag writer in the publish pipeline (`pipeline cascade` below re-points existing aliases on dispatch) |
| `pipeline notify` | Notify — Discord report | Reads `run-summary.json`; silent when all skipped-existing |
| `pipeline cascade [--dry-run]` | Repair — re-point broken rolling aliases (dispatch; timer when `cascade.schedule` is set) | Drives `ocx package cascade repair`; exit 65 = findings remain, everything else non-zero = exit 1. Announces the tags it moved even after a 65, never on a dry run |
| `pipeline sign` | Backfill — sign (and SBOM-attest) published versions | Converges: a re-run adds nothing unless `--force`; `--sbom-dir` is ignored with a warning without `sbom:` |
| `pipeline sbom --spec <PATH> [--tags ...]` | Produce — SBOM documents per `(version, platform)` | Runs `sbom.command` under the env allowlist; an ambiguous upstream SBOM drops the version (error log); upstream fetch transport failure exits 69 |

### R1: Cross-mirror concurrency invariant

Generated workflows include a workflow-level `concurrency:` block:

```yaml
concurrency:
  group: mirror-${{ github.workflow }}-publish
  cancel-in-progress: false
```

`cancel-in-progress: false` ensures a push job is never aborted mid-flight, preventing cascade-tag corruption. Different mirror repos use different workflow names so the group key remains repo-scoped.

`cascade.yml` joins the **same** group rather than owning one: a repair and a live push both re-point the same rolling aliases. It cannot read the push workflow's `github.workflow`, so the renderer bakes the resolved literal (`mirror-<spec.name>-publish`, since the push workflow's `name:` *is* `spec.name`) into the generated file — `publish_concurrency_group` in `generate/ci/aux_workflows.rs`, pinned by a test that derives both ends from one render.

The guarantee is mutual exclusion, not a queue: GitHub holds one *pending* run per group, so the run waiting behind the live one is cancelled when a newer run of either workflow arrives. A scheduled repair can therefore be dropped by a busy publish (grey "cancelled", never red), and a pending publish can be dropped by a repair — accepted, since Actions offers no mutex primitive and neither outcome corrupts tags. A spec must not give `cascade.schedule` the same cron as `versions.poll_interval`.

`announce-from-registry.yml` keeps a group of its own (`mirror-${{ github.workflow }}-announce-from-registry`) and must **not** be folded into the publish group, even though it too can carry a schedule (`announce.schedule`). It writes index pull requests only, never registry tags, so concurrent announce writers contend on a per-package index branch: the fast-forward path is CAS with a retry, and the spent-branch reset path can drop a racing branch commit, which the next full from-registry run re-adds. Joining the publish group would instead let a queued push cancel the pending catch-up. The publish-group coupling exists solely because cascade and push re-point the same rolling aliases. A spec must not give `announce.schedule` the same cron as `versions.poll_interval` either — that schedules the catch-up against the push job's own closing announce.

### R3: Webhook URL rejection invariant

`policy_check_notify` in `ocx_mirror_spec::validate` validates the `discord.webhook_secret` field at spec parse time. Any value matching `discord.com`, `discordapp.com`, or the pattern `^https?://` is rejected with `SpecUsageError` (exit 64) before any file is written. The webhook URL never appears in generated files or in log output.

### R4: Generated drift guard (`verify-generated.yml`)

`pipeline generate ci` emits `.github/workflows/verify-generated.yml` alongside each spec's `mirror.yml` + `describe.yml` + `patch.yml` (+ `cascade.yml` when the spec cascades, + `announce-from-registry.yml` when the spec announces). On `pull_request` + push to `main` it runs `ocx-mirror package pipeline generate ci --check` (called directly — setup-ocx activates the project toolchain onto PATH), which re-renders from `mirror.yml` and exits 65 on drift — so a hand-edit to any generated workflow fails CI (forbids manual edits to the generated surface). The guard checks all rendered files, including itself.

**Pins are mirror-repo-owned.** Before diffing, `check_drift` normalizes every `uses: owner/action@<ref>` line (`normalize_for_drift` in `generate/ci/drift.rs`), stripping the `@<ref>` digest/tag and any trailing `# vX` comment. A downstream Renovate/Dependabot bump of an action pin therefore does **not** trip the guard — the mirror repo owns its pins. The `owner/action` identity is preserved, so swapping in a *different* action, or any change to step logic, still reds. Templates ship a known-good seed pin (incl. `ocx-sh/setup-ocx`, SHA-pinned) for the first render.

Opt-out (discouraged): top-level `allow_manual_edits: true` in `mirror.yml`. When set, the renderer omits `verify-generated.yml` and `execute()` prints a stderr note so the disabled guard is never silent. Use only when a repo deliberately maintains its workflows by hand. Field lives on `MirrorSpec` (`ocx_mirror_spec`), defaults `false`.

### Cross-references

- Design spec: `.claude/artifacts/system_design_mirror_test_pipeline.md` — component contracts, CLI shape, GHA job contracts, install strategy
- ADR: `.claude/artifacts/adr_ocx_mirror_test_pipeline.md` — rationale, risk register, open-call resolutions

## Test Layout

Unit tests do not live inline in the module they exercise. Each module's test
corpus sits in a sibling `tests/` directory, wired with
`#[cfg(test)] #[path = "<mod>/tests.rs"] mod tests;` — a `#[path]` module is
still a child, so `use super::super::*;` reaches private items unchanged.
Cross-topic helpers go in that directory's `support.rs`.

`#[path]` resolves a module's children against the directory holding its own
file rather than a subdirectory named after it, so each child names its own
path too. That is what keeps the corpus in `<mod>/tests/` and leaves `<mod>/`
for production modules.

Root `tests/`: `spec_validation.rs` (`tests/fixtures/invalid/*.yml`, `# expect:`
comments), `registry_spec_validation.rs` (same pattern for `registry.yml`,
`tests/fixtures/invalid_registry/*.yml`), `golden/` (rendered workflows), and
the cross-crate guards `workspace_structure.rs`, `source_scan.rs`,
`log_targets.rs`. The root library
exposes only `Command`, `error`, `spec`, `install_extra_roots`, so `dead_code`
covers the CLI glue; members' `pub` items are interface it cannot see — prune
unused ones by hand.

## Quality Gate

During review-fix loops, run `task rust:verify` — not full `task verify`.
Full `task verify` = final gate before commit.