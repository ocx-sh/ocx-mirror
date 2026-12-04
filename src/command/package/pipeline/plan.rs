// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx-mirror package pipeline plan` — compute which versions need work without
//! side-effects. Used by the GHA `discover` job.

pub(crate) mod build_step;
pub(crate) mod cargo;
mod consumer;
mod drift;
mod env;
mod legs;

// Glob, as elsewhere in this refactor: the `#[path]` test modules resolve
// through `use super::super::*;`. `pub(crate)` because `patch` and
// `prepare` reach several of these by their `plan::` path, which the split
// is not meant to change.
pub(crate) use consumer::check_plan_for_consumer;
pub(crate) use drift::*;
pub(crate) use env::*;
pub(crate) use legs::*;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use futures::stream::{self, StreamExt, TryStreamExt};
use ocx_console::DataInterface;
use ocx_oci::{Algorithm, Architecture, OciIdentifier, OperatingSystem, Platform};
use ocx_package::metadata::Metadata;
use ocx_package::publisher::Publisher;
use ocx_package::version::Version;
use ocx_python::{
    Implementation, InterpreterPin, LibcFamily, Pylock, PythonTarget, TargetArchitecture, TargetOperatingSystem,
    TargetPlatform, VariantConstraints,
};
use serde::{Deserialize, Serialize};

use crate::command::package::options::OutputFormat;
use crate::command::package::sync::list_upstream_versions;
use crate::error::MirrorError;
use crate::filter;
use crate::filter::pep440_sort_key;
use crate::normalizer;
use crate::pipeline::lock_derive;
use crate::pipeline::orchestrator::{self, ExpectedMetadata, MetadataPlan};
use crate::pipeline::target_registry::{self, PublishedImage};
use crate::resolver;
use crate::resolver::asset_resolution::AssetResolution;
use crate::source;
use crate::spec::{self, BackfillOrder, BinScanMode, LockOptions, MirrorSpec, PythonConfig, Source, WheelPatterns};
use crate::version_platform_map::VersionPlatformMap;

/// Default `--locks-dir` for `pipeline plan` — where derived PEP 751 locks
/// for `source.type: pypi` mirrors are written, relative to the command's
/// working directory (the same directory `plan.json` is written to via
/// stdout redirect in the generated workflow). Shared with `describe.rs`'s
/// catalog autogen, which looks for an already-derived lock in the same
/// place.
pub(crate) const DEFAULT_LOCKS_DIR: &str = "locks";

/// `plan.json`'s wire version. One constant, not a literal per construction
/// site: v3 lived at two (`build_plan_report` and `env_plan_report`) and
/// nothing tied them together.
///
/// Deliberately a `u32` and not a `serde_repr` enum (quality-rust.md,
/// "Version Enum via serde_repr"): that pattern rejects unrecognised versions
/// on read, and the plan.json contract promises the opposite — a consumer
/// reads the fields it knows and ignores the rest.
pub const PLAN_SCHEMA_VERSION: u32 = 5;

/// Maximum number of published tags read concurrently by the drift scan.
///
/// Each tile is a small, latency-bound registry round trip (an image index, a
/// child manifest, sometimes a config blob) — not a bulk transfer. Same bound
/// and same reasoning as `LocalIndex::refresh_tags` in `ocx_index`: enough to
/// resolve a thousand-version mirror in a handful of rounds while capping the
/// simultaneous burst a registry might answer with `429`.
const DRIFT_SCAN_CONCURRENCY: usize = 64;

/// `new` | `backfill-partial` | `metadata-drift` — what kind of work is needed
/// for this version.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum PlanVersionKind {
    /// Version not yet present in the target registry.
    #[default]
    New,
    /// Version present for some platforms but missing for others.
    BackfillPartial,
    /// Version fully present, but its published metadata no longer matches
    /// what the spec would produce today. Corrected by re-publishing the
    /// config blob against the existing layers — no download, no upstream
    /// fetch.
    MetadataDrift,
}

impl PlanVersionKind {
    /// The kebab-case wire name, matching the `serde(rename_all)` spelling.
    ///
    /// Kept in step with serde by `plan_version_kind_str_matches_serde`; the
    /// plain renderer used to derive this from `Debug`, which silently
    /// rendered a two-word variant as `metadatadrift`.
    fn as_str(&self) -> &'static str {
        match self {
            Self::New => "new",
            Self::BackfillPartial => "backfill-partial",
            Self::MetadataDrift => "metadata-drift",
        }
    }
}

/// A resolved per-platform asset carried in the plan so `prepare` legs can
/// build tasks without re-crawling the source (issue #160 — one crawl per
/// pipeline run instead of N+1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
pub struct PlanAssetEntry {
    /// Platform slug (e.g. `linux/amd64`).
    pub platform: String,
    /// Upstream asset file name (drives archive-type detection downstream).
    pub asset_name: String,
    /// Direct download URL resolved by discover's single source crawl.
    // `with = "String"`, not schemars' own `url2` feature — the `spec/dist.rs`
    // precedent: `schemars` is shared with ocx and its feature list is
    // copied verbatim from ocx's `[workspace.dependencies]`, so a local
    // addition is dropped by the next submodule re-sync.
    #[cfg_attr(feature = "jsonschema", schemars(with = "String"))]
    pub url: url::Url,
    /// Publisher-declared digest (`sha256:<hex>`) for this asset. Absent when
    /// the source declared none — `prepare --plan` then skips the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// The upstream SBOM resolved for this platform. Absent when the
    /// spec has no `sbom:` or the upstream publishes none, so plans written
    /// before the field existed round-trip unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sbom: Option<ocx_mirror_source::url_index::SbomRef>,
}

/// `versions[].build` (since v5): the kind-neutral build marker. An entry with
/// it gets one prepare per element of its `platforms`, on `legs[p].build.runner`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
pub struct PlanVersionBuild {
    /// Bound of one build run, seconds.
    pub timeout_seconds: u64,
    /// Must-understand list: a renderer that meets a value it does not
    /// implement fails the render. v5 emits `toolchain`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
}

/// `versions[].cargo` (since v5, cargo only). Plain strings on the wire;
/// `prepare` and `push` re-validate each with the cargo grammars.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
pub struct PlanCargo {
    #[serde(rename = "crate")]
    pub crate_name: String,
    /// The crate version, equal to `source_version`.
    pub version: String,
    /// The resolved sparse index base, default included.
    pub index: String,
    /// The resolved channel.
    pub channel: String,
    /// `spec`, `toolchain_file`, `source` or `default`. Informational.
    pub channel_origin: String,
    /// Sorted, deduped.
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub no_default_features: bool,
    /// The expected bin set, sorted.
    #[serde(default)]
    pub bins: Vec<String>,
}

/// `versions[].sbom_command`: present iff the spec sets `sbom.command`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
pub struct PlanSbomCommand {
    /// Bound of one command run, seconds.
    pub timeout_seconds: u64,
}

/// A single version entry in the plan output.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
pub struct PlanVersionEntry {
    /// Normalized tag the pipeline publishes — including the
    /// `build_timestamp` stamp, on every source type. Archive sources may
    /// additionally carry a variant prefix (`slim-3.29.0_20260808`); env
    /// sources never do (libc is a platform `os.features` axis there, not a
    /// tag prefix). The whole prepare → test → push chain keys off this
    /// string, so each variant must carry its own tag here.
    pub version: String,
    /// Base `os/arch` platform strings that require work (e.g.
    /// `["linux/amd64", "darwin/arm64"]`) — matches the CI matrix legs. Env
    /// entries dedupe `+libc.*` wheels keys onto their base here; the full
    /// keys live in [`assets`](Self::assets).
    pub platforms: Vec<String>,
    /// Kind of work needed.
    pub kind: PlanVersionKind,
    /// Raw upstream version string (pre-normalization, e.g. `3.29.0` for tag
    /// `3.29.0_20260610`). `prepare --plan` needs it for platform
    /// applicability checks and task construction.
    ///
    /// `#[serde(default)]` keeps schema_version-1 plans parseable; consumers
    /// requiring resolved data must check [`PlanVersionEntry::assets`] first.
    #[serde(default)]
    pub source_version: String,
    /// Variant name this entry belongs to (`None` = default variant).
    #[serde(default)]
    pub variant: Option<String>,
    /// Resolved assets for exactly the platforms in `platforms`. Carried so
    /// `prepare --plan` never re-runs the source generator (issue #160).
    #[serde(default)]
    pub assets: Vec<PlanAssetEntry>,
    /// Relative path (from plan.json's directory) of the derived pylock this
    /// entry was resolved from. Set only for `source.type: pypi`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pylock: Option<String>,
    /// Build marker (since v5); present on every non-drift entry of a build kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<PlanVersionBuild>,
    /// Cargo build parameters (since v5); present iff `source.type: cargo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cargo: Option<PlanCargo>,
    /// Present iff the spec sets `sbom.command` and the entry is not `metadata-drift`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sbom_command: Option<PlanSbomCommand>,
}

/// Structured output of `ocx-mirror package pipeline plan`.
///
/// JSON shape (schema_version 5 — v5 adds the build facts; v4 added a per-asset `digest`, the
/// per-platform `legs` map, and the resolved `versions_resolved` window;
/// v3 added the `metadata-drift` kind and the `has_drift` gate; v2 added
/// `source_version`, `variant`, and resolved `assets` per version entry so
/// `prepare --plan` consumes the discover crawl instead of re-crawling,
/// issue #160):
/// ```json
/// {
///   "schema_version": 5,
///   "has_new": true,
///   "has_drift": false,
///   "versions": [...],
///   "target": "ocx.sh/cmake",
///   "ocx_mirror_rev": "abc123...",
///   "legs": {},
///   "versions_resolved": { "min_inclusive": true, "max_inclusive": false }
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
pub struct PlanReport {
    /// Schema version for forward-compat detection.
    pub schema_version: u32,
    /// `true` when at least one version needs building — `new` or
    /// `backfill-partial`. Deliberately *not* set by `metadata-drift` alone:
    /// the generated workflow gates its download-and-build jobs on this flag,
    /// and a patch has nothing to download.
    pub has_new: bool,
    /// `true` when at least one published version's metadata drifted from the
    /// spec. Gate for the patch job, the counterpart of `has_new`.
    #[serde(default)]
    pub has_drift: bool,
    /// Versions requiring action, oldest first.
    pub versions: Vec<PlanVersionEntry>,
    /// Full OCI repository identifier (registry/repo).
    pub target: String,
    /// The git SHA of `ocx-mirror` used when generating this plan.
    pub ocx_mirror_rev: Option<String>,
    /// Per-platform CI legs — the spec's test matrix, resolved. Keyed by the
    /// `platforms:` key verbatim, including any `+libc.*` suffix. Empty when
    /// the spec declares no `platforms:`.
    ///
    /// `BTreeMap` so the key order is the sorted order `build_matrix` already
    /// emits; a hash order here would rewrite the document on every run.
    #[serde(default)]
    pub legs: BTreeMap<String, PlanLeg>,
    /// The version window this run actually filtered by, both edges resolved.
    ///
    /// `default` keeps schema-3 plans readable by `prepare`.
    #[serde(default)]
    pub versions_resolved: spec::ResolvedBounds,
}

/// `ocx-mirror package pipeline plan` subcommand.
///
/// Reads `mirror.yml`, queries source + target registry, and emits a
/// side-effect-free plan document listing versions that need action.
#[derive(clap::Parser)]
pub struct PlanCmd {
    /// Path to the mirror spec file.
    #[arg(long, default_value = "./mirror.yml")]
    pub spec: PathBuf,

    /// Output format.
    #[arg(long)]
    pub format: Option<OutputFormat>,

    /// Directory derived PEP 751 locks are written to (`source.type: pypi`
    /// only). Each pypi `PlanVersionEntry.pylock` carries a path relative to
    /// this directory's parent — i.e. relative to this command's working
    /// directory, same as `plan.json` itself. Unused for any other source
    /// type. Default: `./locks`.
    #[arg(long)]
    pub locks_dir: Option<PathBuf>,
}

impl PlanCmd {
    pub async fn execute(&self, printer: &DataInterface) -> Result<(), MirrorError> {
        let spec_path = &self.spec;
        // Propagated, not re-wrapped: `load_spec` already classifies its own
        // failures — 79 for a missing spec, 65 for a malformed one, 64 for a
        // policy refusal such as a `sign:` block naming a scrubbed variable —
        // and every sibling pipeline command `?`s it straight through. Folding
        // all three into `SourceError` (69) here made `plan` the one step where
        // a refusal reported the wrong exit code and lost its cause chain.
        let spec = spec::load_spec(spec_path).await?;
        let spec_dir = spec_path.parent().unwrap_or(std::path::Path::new("."));
        let locks_dir = self
            .locks_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(DEFAULT_LOCKS_DIR));

        let report = build_plan_report(&spec, spec_dir, &locks_dir).await?;

        // Determine output format: explicit flag, or JSON when in GitHub Actions.
        let use_json = match self.format {
            Some(OutputFormat::Json) => true,
            Some(OutputFormat::Plain) => false,
            None => std::env::var("GITHUB_ACTIONS").is_ok_and(|v| v == "true"),
        };

        if use_json {
            printer
                .print_json(&report)
                .map_err(|e| MirrorError::ExecutionFailed(vec![format!("failed to serialize plan: {e}")]))?;
        } else {
            print_plan_plain(&report);
        }

        Ok(())
    }
}

/// Core plan computation: load registry state, fetch upstream, filter, classify.
///
/// Extracted so that integration tests can call it without going through the
/// full CLI surface (file-system spec path, `Printer`, format detection).
pub(crate) async fn build_plan_report(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    locks_dir: &Path,
) -> Result<PlanReport, MirrorError> {
    refuse_empty_tests(spec)?;

    // Build target identifier for registry queries.
    let client = crate::command::package::registry_client()?;
    let publisher = Publisher::new(client);
    let identifier = OciIdentifier::from_parts(&spec.target.repository, &spec.target.registry);

    // Fetch existing tags from the target registry to build the platform map.
    // Fail-safe (issue #157): only an authoritative "repository not found"
    // (first publish) yields an empty list; any other failure aborts the plan
    // so published versions are never re-flagged as new.
    let all_tags: Vec<String> = target_registry::list_target_tags(&publisher, &identifier).await?;

    // Determine which (version, platform) pairs are already present.
    let source_version_tags: HashSet<String> = {
        // Collect version-string forms we care about (including variant-prefixed).
        let mut tags = HashSet::new();
        for tag in &all_tags {
            if let Some(v) = Version::parse(tag) {
                tags.insert(v.to_string());
            }
        }
        tags
    };

    let tags_needing_platform_check: Vec<&str> = all_tags
        .iter()
        .filter(|t| source_version_tags.contains(t.as_str()))
        .map(String::as_str)
        .collect();

    // Fail-safe (issue #157): a transient manifest fetch failure aborts
    // instead of leaving the version's platform set empty (which would
    // classify it as New with the full platform set → republish).
    let platform_info =
        target_registry::fetch_published_platforms(&publisher, &identifier, &tags_needing_platform_check).await?;

    let version_map = VersionPlatformMap::from_tags_and_platforms(&all_tags, platform_info);

    // A cargo source is discovered through its own sparse-index path and its
    // entries are pre-read per version; it has no drift scan, so
    // `has_drift` is always false and the patch job never fires for it.
    if let Source::Cargo { .. } = &spec.source {
        let bounds = spec::resolve_version_bounds(spec.versions.as_ref(), spec_dir).await?;
        let build_ts = normalizer::build_timestamp(&spec.build_timestamp);
        let versions =
            cargo::build_cargo_plan_entries(spec, spec_dir, &all_tags, &version_map, &bounds, &build_ts).await?;
        return Ok(env_plan_report(spec, versions, &bounds));
    }

    // Fetch upstream versions. `list_upstream_versions` already classifies
    // the failure per source type (pylock/pypi: PylockError/PypiError for
    // malformed lock or index content vs SourceError for an unreachable one;
    // github_release/url_index: always SourceError) — propagate as-is instead
    // of re-stamping every failure as SourceError, which would collapse a data
    // error into an availability one.
    let upstream_versions = list_upstream_versions(spec, spec_dir).await?;

    // Resolve the `versions:` window once per run, before the env dispatch:
    // both seams below (the env candidate selector and `filter_versions`)
    // filter by the same resolved edges, and `plan.json` reports them.
    let bounds = spec::resolve_version_bounds(spec.versions.as_ref(), spec_dir).await?;

    // Build timestamp (reuse existing normalizer).
    let build_ts = normalizer::build_timestamp(&spec.build_timestamp);

    // Env sources (`pylock`, `pypi`) select wheel SETS (N per platform) via
    // `ocx_python::select_wheels` instead of the regex `resolve_assets`, which
    // assumes exactly one asset per platform and errors (`AmbiguousAsset`) on
    // 2+ — structurally incompatible with wheel sets (D1,
    // plan_pylock_mirror.md). They build their own `PlanVersionEntry` list
    // directly rather than joining the regex path below.
    //
    // Metadata drift is not scanned for them: an env package's metadata is
    // composed from the lock at prepare time (`compose_env`), not resolved
    // from a spec-declared `metadata.json`, so `orchestrator::metadata_plan_for`
    // has nothing to compare a published tile against. `has_drift` is therefore
    // always false here, and the patch job never fires for an env mirror.
    match &spec.source {
        Source::Pylock { path, .. } => {
            let versions = build_pylock_plan_entries(
                spec,
                spec_dir,
                path,
                &upstream_versions,
                &all_tags,
                &version_map,
                &build_ts,
            )
            .await?;
            return Ok(env_plan_report(spec, versions, &bounds));
        }
        // Discovery already ran above via `list_upstream_versions` (dispatches
        // to `source::pypi::list_versions`); per-version lock derivation
        // happens inside `build_pypi_plan_entries` (design decision A,
        // plan_python_mirror_v2 W2.A3) — reuses the same lock-agnostic
        // `build_env_plan_entries` the `pylock` branch above calls, once a
        // lock has been derived for a candidate version.
        Source::Pypi { .. } => {
            let versions = build_pypi_plan_entries(
                spec,
                &upstream_versions,
                &bounds,
                &all_tags,
                &version_map,
                locks_dir,
                &build_ts,
            )
            .await?;
            return Ok(env_plan_report(spec, versions, &bounds));
        }
        Source::Cargo { .. } => {
            return Err(MirrorError::ExecutionFailed(vec![
                "a cargo source is planned before the upstream crawl".to_owned(),
            ]));
        }
        Source::GithubRelease { .. } | Source::UrlIndex(_) => {}
    }

    // Resolve assets per effective variant — same logic as sync.rs.
    let effective_variants = spec.effective_variants();
    let mut resolved_versions = Vec::new();
    let sbom_patterns = match spec.sbom.as_ref() {
        Some(sbom) => Some(
            sbom.assets
                .as_ref()
                .map(|a| a.compiled())
                .transpose()
                .map_err(|e| MirrorError::SpecInvalid(vec![e]))?
                .unwrap_or_default(),
        ),
        None => None,
    };

    for variant in &effective_variants {
        let patterns = variant
            .assets
            .compiled()
            .map_err(|e| MirrorError::SpecInvalid(vec![e]))?;

        for version_info in &upstream_versions {
            if let AssetResolution::Resolved(platforms) = resolver::resolve_assets(version_info, &patterns)
                && let Ok(normalized) = normalizer::normalize_version(&version_info.version, &build_ts)
            {
                // Drop `(version, platform)` pairs the platform does not apply to
                // (out-of-window or excluded per `platforms.<p>` applicability).
                // These then never reach plan.json, so discover never reports
                // them as "missing" and the pair is never scheduled/built/tested.
                let mut platforms: Vec<_> = platforms
                    .into_iter()
                    .filter(|asset| spec.platform_applies(&version_info.version, &asset.platform.to_string()))
                    .collect();

                // An SBOM conflict fails this version only (C-003).
                if let Some(patterns) = &sbom_patterns
                    && let Err(message) = resolver::resolve_sboms(version_info, &mut platforms, patterns)
                {
                    log::error!("[{}] {}", spec.name, MirrorError::SbomAmbiguous(message));
                    continue;
                }

                let tagged = match &variant.name {
                    Some(name) => format!("{name}-{normalized}"),
                    None => normalized,
                };
                resolved_versions.push(filter::ResolvedVersion {
                    version: version_info.version.clone(),
                    normalized_version: tagged,
                    variant: variant.name.clone(),
                    platforms,
                    is_prerelease: version_info.is_prerelease,
                });
            }
        }
    }

    // Apply filter pipeline — no exact-version or latest flags for the plan command.
    let filtered = filter::filter_versions(
        resolved_versions,
        &[], // no exact-version pin
        spec.skip_prereleases,
        spec.versions.as_ref(),
        &bounds,
        &version_map,
        false, // latest
    );

    // Classify each filtered version: New or BackfillPartial.
    //
    // After filter_versions, each ResolvedVersion.platforms contains ONLY the
    // platforms that still need work (filter_versions trims already-present tiles).
    // To distinguish New from BackfillPartial we need to know whether the version
    // has ANY tile already on the registry.
    //
    // Declared platform set comes from spec.platforms; if absent, every resolved
    // platform is "all declared" so any filtered version must be New.
    let declared_platform_count = spec.platforms.as_ref().map_or(0, |p| p.len());
    let mut version_entries = build_version_entries(&filtered, &all_tags, declared_platform_count);

    // Output is oldest-first (filter_versions already sorts semver ascending).
    let has_new = !version_entries.is_empty();
    stamp_entry_facts(spec, &mut version_entries);

    // Published versions whose metadata the spec has since corrected. Appended
    // after the build entries so the download-and-build legs keep leading the
    // plan, and never for a version already scheduled above — one version, one
    // matrix leg.
    // A built tree cannot be re-derived without a build, so a command build has no drift scan (as cargo has none).
    let drift_entries = if spec.build_kind().is_some() {
        Vec::new()
    } else {
        detect_metadata_drift(&publisher, &identifier, spec, spec_dir, &all_tags, &version_entries).await?
    };
    let has_drift = !drift_entries.is_empty();
    version_entries.extend(drift_entries);

    let target = format!("{}/{}", spec.target.registry, spec.target.repository);
    let ocx_mirror_rev = spec.ocx_mirror.as_ref().and_then(|c| c.rev.clone());

    Ok(PlanReport {
        schema_version: PLAN_SCHEMA_VERSION,
        has_new,
        has_drift,
        versions: version_entries,
        target,
        ocx_mirror_rev,
        legs: build_legs(spec),
        versions_resolved: bounds,
    })
}

/// Map filtered resolved versions to plan entries.
///
/// The emitted `version` is the **variant-prefixed normalized tag**
/// (`rv.normalized_version`, e.g. `slim-3.13.9`), not the bare upstream
/// version. The generated workflow keys the whole prepare → test → push chain
/// off this string; if a non-default variant carried only the bare upstream
/// version it would collapse onto the default variant and never be prepared,
/// tested, or pushed.
fn build_version_entries(
    filtered: &[filter::ResolvedVersion],
    all_tags: &[String],
    declared_platform_count: usize,
) -> Vec<PlanVersionEntry> {
    filtered
        .iter()
        .map(|rv| {
            let missing_platforms: Vec<String> = rv.platforms.iter().map(|pa| pa.platform.to_string()).collect();

            // Backfill-partial when the bare upstream version already has at least
            // one platform tile on the registry but some declared platforms remain.
            // A stamped tag from a partial run counts too: filter rewrote `normalized_version` to it.
            let version_on_registry = [&rv.version, &rv.normalized_version]
                .iter()
                .filter_map(|s| Version::parse(s))
                .any(|v| all_tags.iter().any(|t| Version::parse(t).is_some_and(|tv| tv == v)));
            let kind = if version_on_registry && declared_platform_count > missing_platforms.len() {
                PlanVersionKind::BackfillPartial
            } else {
                PlanVersionKind::New
            };

            // Carry the resolved assets so `prepare --plan` never re-runs the
            // source generator (issue #160). After filter_versions,
            // rv.platforms holds exactly the platforms that still need work.
            let assets: Vec<PlanAssetEntry> = rv
                .platforms
                .iter()
                .map(|pa| PlanAssetEntry {
                    platform: pa.platform.to_string(),
                    asset_name: pa.asset_name.clone(),
                    url: pa.url.clone(),
                    digest: pa.digest.clone(),
                    sbom: pa.sbom.clone(),
                })
                .collect();

            PlanVersionEntry {
                version: rv.normalized_version.clone(),
                platforms: missing_platforms,
                kind,
                source_version: rv.version.clone(),
                variant: rv.variant.clone(),
                assets,
                pylock: None,
                ..Default::default()
            }
        })
        .collect()
}

/// Plain-text rendering of `PlanReport` — one row per version.
pub(crate) fn print_plan_plain(report: &PlanReport) {
    // One line per set edge, above the early return on purpose: a run the
    // ceiling held back is exactly the run whose ceiling the operator needs
    // printed, and a resolved bound is not in the spec to read back.
    let window = &report.versions_resolved;
    for (edge, value, inclusive, origin) in [
        ("min", &window.min, window.min_inclusive, window.min_origin),
        ("max", &window.max, window.max_inclusive, window.max_origin),
    ] {
        if let Some(value) = value {
            let edge_kind = if inclusive { "inclusive" } else { "exclusive" };
            println!("resolved {edge}: {value} ({edge_kind}, from {origin})");
        }
    }

    if report.versions.is_empty() {
        println!("nothing to do — target is up to date");
        return;
    }

    println!("target: {}", report.target);
    if let Some(rev) = &report.ocx_mirror_rev {
        println!("ocx_mirror_rev: {rev}");
    }
    println!();

    let versions: Vec<String> = report.versions.iter().map(|v| v.version.clone()).collect();
    let kinds: Vec<String> = report.versions.iter().map(|v| v.kind.as_str().to_string()).collect();
    let platforms: Vec<String> = report.versions.iter().map(|v| v.platforms.join(", ")).collect();

    // Simple aligned table without pulling in Printer::print_table to avoid
    // mutating the Printer reference across the async boundary.
    let v_w = versions.iter().map(|s| s.len()).max().unwrap_or(7).max(7);
    let k_w = kinds.iter().map(|s| s.len()).max().unwrap_or(4).max(4);

    println!("{:<v_w$}  {:<k_w$}  platforms", "version", "kind", v_w = v_w, k_w = k_w);
    println!("{}", "-".repeat(v_w + k_w + 20));

    for ((v, k), p) in versions.iter().zip(kinds.iter()).zip(platforms.iter()) {
        println!("{:<v_w$}  {:<k_w$}  {}", v, k, p, v_w = v_w, k_w = k_w);
    }

    // Drift is reported, never auto-scheduled: patching is a human decision, so
    // the reader of a plan needs the command as well as the rows.
    let drifted = report
        .versions
        .iter()
        .filter(|v| matches!(v.kind, PlanVersionKind::MetadataDrift))
        .count();
    if drifted > 0 {
        println!();
        println!(
            "{drifted} published version(s) carry metadata the spec has since changed — \
             correct them with `ocx-mirror package pipeline patch --metadata-only`"
        );
    }
}

#[cfg(test)]
#[path = "plan/tests.rs"]
mod tests;
