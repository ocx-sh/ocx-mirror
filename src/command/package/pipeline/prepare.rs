// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx-mirror package pipeline prepare` — download, verify, and bundle one version
//! across all declared platforms. Mirrors the per-version subset of the
//! existing `command/sync.rs` Phase-1 loop.

use std::path::PathBuf;

use ocx_console::DataInterface;

use crate::command::package::pipeline::plan::{
    PlanReport, PlanVersionEntry, PlanVersionKind, check_plan_for_consumer, derive_one_pypi_lock,
    derived_lock_filename, pylock_interpreter_pin, pylock_target_platform, resolve_uv_python, wheel_target_constraints,
};
use crate::command::package::sync::list_upstream_versions;
use crate::error::MirrorError;
use crate::normalizer;
use crate::pipeline::build::BuildStep;
use crate::pipeline::mirror_task::{MirrorTask, SbomTask, VariantContext};
use crate::pipeline::orchestrator::{self, ConcurrencyParams};
use crate::pipeline::python_prepare::{self, SelectedWheel, WheelEnvTask};
use crate::resolver;
use crate::resolver::asset_resolution::AssetResolution;
use crate::spec::{self, MirrorSpec};

mod build_task;
mod bundles_dir;

/// `ocx-mirror package pipeline prepare` subcommand.
///
/// Outputs `{work_dir}/{V}/{platform_slug}/bundle.tar.xz` per declared
/// platform and `{work_dir}/{V}/manifest.json` listing bundles with sizes
/// and digests.
#[derive(clap::Parser)]
pub struct Prepare {
    /// Path to the mirror spec file.
    #[arg(long, default_value = "./mirror.yml")]
    pub spec: PathBuf,

    /// Version to prepare (e.g. `3.29.0`).
    #[arg(long, required = true)]
    pub version: String,

    /// Working directory for intermediate artifacts. Defaults to `./.ocx-mirror`.
    #[arg(long)]
    pub work_dir: Option<PathBuf>,

    /// Path to a `plan.json` produced by `pipeline plan`. When set, tasks are
    /// built from the plan's resolved assets and the source is never queried —
    /// one crawl per pipeline run instead of one per prepare leg (issue #160).
    #[arg(long)]
    pub plan: Option<PathBuf>,

    /// Prepare only this platform key (a `platforms:` key of the spec);
    /// repeatable. Required for a build; refused for `pylock`/`pypi`.
    #[arg(long = "platform", value_name = "KEY")]
    pub platform: Vec<String>,

    /// After a successful prepare, write the hand-off layout `test`, `sbom` and
    /// `push --bundles-dir` read into this directory.
    #[arg(long)]
    pub bundles_dir: Option<PathBuf>,
}

/// The directory holding the spec, as an absolute path. A bare `mirror.yml`
/// has an empty parent, which means the current directory. A build recipe is
/// resolved against it and run with it as cwd, so a relative path would
/// depend on where each child starts.
pub(crate) fn absolute_spec_dir(spec_path: &std::path::Path) -> Result<PathBuf, MirrorError> {
    let parent = spec_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    std::path::absolute(parent)
        .map_err(|e| MirrorError::ExecutionFailed(vec![format!("resolving {}: {e}", parent.display())]))
}

impl Prepare {
    pub async fn execute(&self, _printer: &DataInterface) -> Result<(), MirrorError> {
        let spec_path = &self.spec;
        let spec = spec::load_spec(spec_path).await?;
        let spec_dir = absolute_spec_dir(spec_path)?;

        let work_dir = self
            .work_dir
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from(".ocx-mirror"));

        self.check_platform_flags(&spec)?;
        // Before any download, interpreter lookup or registry call.
        let plan = match &self.plan {
            Some(plan_path) => {
                let plan = read_plan(plan_path).await?;
                check_plan_for_consumer(&plan, &spec)?;
                Some(plan)
            }
            None => None,
        };
        self.check_build_names_platform(&spec, plan.as_ref())?;

        // Env-package sources (`pylock`, `pypi`) take a parallel env-prepare
        // path: wheels are re-selected from a lock (committed for `pylock`,
        // derived in-pipeline for `pypi`) and composed into env packages. The
        // archive/binary path below is untouched.
        if spec.source.is_env() {
            return self.execute_pylock(&spec, &spec_dir, &work_dir).await;
        }

        let tasks = match &plan {
            Some(plan) => build_tasks_from_plan(&spec, &spec_dir, &self.spec, plan, &self.version)?,
            None if matches!(spec.source, spec::Source::Cargo { .. }) => {
                build_cargo_tasks_for_version(&spec, &spec_dir, &self.version).await?
            }
            None => build_tasks_for_version(&spec, &spec_dir, &self.version).await?,
        };

        if tasks.is_empty() {
            return Err(MirrorError::SpecInvalid(vec![format!(
                "version '{}' not found in upstream source or no platforms resolved",
                self.version
            )]));
        }

        let (tasks, missing) = filter_tasks_by_platform(tasks, &self.platform);
        for key in &missing {
            log::warn!(
                "[{}] version {} has no platform '{key}'; nothing to prepare for it",
                spec.name,
                self.version
            );
        }
        if tasks.is_empty() {
            return Ok(());
        }

        log::info!(
            "[{}] Preparing version {} ({} platforms)",
            spec.name,
            self.version,
            tasks.len()
        );

        tokio::fs::create_dir_all(&work_dir)
            .await
            .map_err(|e| MirrorError::ExecutionFailed(vec![format!("failed to create work dir: {e}")]))?;

        let http_client = crate::http::client()?;
        let concurrency = ConcurrencyParams {
            max_downloads: spec.concurrency.max_downloads,
            max_bundles: spec.concurrency.max_bundles,
            compression_threads: spec::resolve_compression_threads(
                spec.concurrency.compression_threads,
                spec.concurrency.max_bundles,
            ),
        };

        let builds = std::sync::Arc::new(host_builds(&spec)?);
        let manifest = orchestrator::prepare_version(&tasks, &work_dir, &http_client, &concurrency, builds).await?;

        // `manifest.version` is the tag the run actually published under — the
        // plan's own string on the `--plan` path, the resolved stamp on the
        // bare one. Naming the path from `--version` is what put the manifest
        // in a different directory from its bundles (issue #35).
        let manifest_path = work_dir.join(&manifest.version).join("manifest.json");
        println!("{}", manifest_path.display());

        if let Some(dir) = &self.bundles_dir {
            bundles_dir::export_bundles(&manifest, dir).await?;
        }

        log::debug!(
            "[{}] Prepared {} bundles for version {}",
            spec.name,
            manifest.bundles.len(),
            self.version
        );

        Ok(())
    }

    /// `--platform` must name `spec.platforms` keys and is meaningless for env
    /// sources, whose platforms come from the lock.
    fn check_platform_flags(&self, spec: &MirrorSpec) -> Result<(), MirrorError> {
        if self.platform.is_empty() {
            return Ok(());
        }
        if spec.source.is_env() {
            return Err(MirrorError::SpecUsageError(
                "--platform does not apply to pylock/pypi sources: their platforms come from the lock".to_string(),
            ));
        }
        for key in &self.platform {
            if !spec
                .platforms
                .as_ref()
                .is_some_and(|map| map.contains_key(key.as_str()))
            {
                return Err(MirrorError::SpecUsageError(format!(
                    "--platform '{key}' is not a key of the spec's `platforms:`"
                )));
            }
        }
        Ok(())
    }

    /// A build runs one platform per prepare. Returns whether this run is a build.
    fn check_build_names_platform(&self, spec: &MirrorSpec, plan: Option<&PlanReport>) -> Result<bool, MirrorError> {
        let builds = match plan {
            Some(plan) => plan_entries_for_version(plan, &self.version)
                .iter()
                .any(|entry| entry.build.is_some()),
            None => spec.build_kind().is_some(),
        };
        if builds && self.platform.is_empty() {
            return Err(MirrorError::SpecUsageError(format!(
                "version '{}' is a build (`versions[].build`): it builds per platform, pass --platform, one prepare per platform",
                self.version
            )));
        }
        Ok(builds)
    }

    /// Env-prepare path for `source.type: pylock`/`pypi` specs — the parallel
    /// to the archive/binary path in [`execute`](Self::execute).
    ///
    /// Builds one env task per applicable `wheels:` key of the requested
    /// version, then downloads + repacks + composes them into
    /// `{work_dir}/{version}/env-manifest.json`.
    async fn execute_pylock(
        &self,
        spec: &MirrorSpec,
        spec_dir: &std::path::Path,
        work_dir: &std::path::Path,
    ) -> Result<(), MirrorError> {
        let python = spec.python.as_ref().ok_or_else(|| {
            MirrorError::SpecInvalid(vec![
                "python config is required for source.type 'pylock'/'pypi'".to_string(),
            ])
        })?;
        // The interpreter candidate fetch is the one network dependency of
        // task building; fetching the tag's per-platform leaf candidates here
        // keeps `build_env_tasks` a pure (hermetically testable) local
        // re-selection — each leg then pins its own platform LEAF manifest
        // digest locally. One spec-wide `python.interpreter_package` — no
        // per-key override.
        let interpreter_candidates = fetch_interpreter_candidates(&python.interpreter_package).await?;

        // When `--plan` is supplied (the CI path), restrict prepare to the
        // wheels keys discover still needs for this version. discover emits a
        // backfill-partial entry that lists only the outstanding work, so an
        // already-published tile is not re-composed (and not later false-red at
        // push for a missing JUnit). The allowed set is the FULL key strings
        // from the entry's resolved assets (they carry `+libc.*` suffixes;
        // `entry.platforms` holds only deduped base os/arch strings), falling
        // back to `entry.platforms` for an assets-less legacy plan. Without a
        // plan (standalone prepare), fall back to every applicable wheels key.
        //
        // The entry is looked up under the same either-form contract the task
        // builder below applies to `--version` ([`plan_entry_for_version`]) —
        // matching only the entry's stamped tag would silently yield an EMPTY
        // allowed set for a bare `--version`, and prepare would then compose
        // nothing at all.
        let allowed_platforms: Option<std::collections::HashSet<String>> = match &self.plan {
            Some(plan_path) => {
                let plan = read_plan(plan_path).await?;
                Some(
                    plan_entry_for_version(&plan, &self.version)
                        .map(|entry| {
                            if entry.assets.is_empty() {
                                entry.platforms.iter().cloned().collect()
                            } else {
                                entry.assets.iter().map(|asset| asset.platform.clone()).collect()
                            }
                        })
                        .unwrap_or_default(),
                )
            }
            None => None,
        };

        // `pypi` sources need their own task-building path (a plan-supplied
        // derived lock to consume, or a from-scratch re-derivation when
        // running standalone) — kept as a sibling function rather than
        // widening `build_env_tasks`'s signature, so its existing
        // committed-lock-only test suite stays untouched.
        let tasks = match &spec.source {
            spec::Source::Pypi { .. } => {
                build_pypi_env_tasks(
                    spec,
                    spec_dir,
                    &self.version,
                    &interpreter_candidates,
                    allowed_platforms.as_ref(),
                    self.plan.as_deref(),
                    work_dir,
                )
                .await?
            }
            _ => {
                build_env_tasks(
                    spec,
                    spec_dir,
                    &self.version,
                    &interpreter_candidates,
                    allowed_platforms.as_ref(),
                )
                .await?
            }
        };

        if tasks.is_empty() {
            return Err(MirrorError::SpecInvalid(vec![format!(
                "version '{}' not found in pylock source or no platforms resolved",
                self.version
            )]));
        }

        // The version directory is named by the PUBLISHED tag, which the task
        // builder resolved (`--version` may have named the bare release
        // instead). It must be the one `task_dir` uses, or the manifest's
        // paths do not sit under the directory it is written in and
        // `enumerate_env_manifests` refuses them as out-of-tree.
        let published_tag = tasks[0].normalized_version.clone();

        log::info!(
            "[{}] Preparing pylock env version {} ({} platforms)",
            spec.name,
            published_tag,
            tasks.len()
        );

        tokio::fs::create_dir_all(work_dir)
            .await
            .map_err(|e| MirrorError::ExecutionFailed(vec![format!("failed to create work dir: {e}")]))?;

        let http_client = crate::http::client()?;
        let concurrency = ConcurrencyParams {
            max_downloads: spec.concurrency.max_downloads,
            max_bundles: spec.concurrency.max_bundles,
            compression_threads: spec::resolve_compression_threads(
                spec.concurrency.compression_threads,
                spec.concurrency.max_bundles,
            ),
        };

        let manifest =
            python_prepare::prepare_env_version(&published_tag, &tasks, work_dir, &http_client, &concurrency).await?;

        let manifest_path = work_dir.join(&published_tag).join("env-manifest.json");
        println!("{}", manifest_path.display());

        if let Some(dir) = &self.bundles_dir {
            bundles_dir::export_env_version(&work_dir.join(&published_tag), &published_tag, dir).await?;
        }

        log::debug!(
            "[{}] Prepared {} env packages for version {}",
            spec.name,
            manifest.envs.len(),
            published_tag
        );

        Ok(())
    }
}

/// Keeps the tasks whose platform key is in `keys` (all of them when `keys` is
/// empty) and returns the requested keys no task carries.
fn filter_tasks_by_platform(tasks: Vec<MirrorTask>, keys: &[String]) -> (Vec<MirrorTask>, Vec<String>) {
    if keys.is_empty() {
        return (tasks, Vec::new());
    }
    let missing = keys
        .iter()
        .filter(|key| !tasks.iter().any(|task| task.platform.to_string() == **key))
        .cloned()
        .collect();
    let kept = tasks
        .into_iter()
        .filter(|task| keys.contains(&task.platform.to_string()))
        .collect();
    (kept, missing)
}

/// Build [`WheelEnvTask`]s for `version` from the committed pylock.
///
/// Thin wrapper: loads the committed lock and resolves the app version, then
/// delegates task construction to the lock-agnostic [`build_env_tasks_from_lock`].
async fn build_env_tasks(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    version: &str,
    interpreter_candidates: &[(ocx_oci::PackageRef, ocx_oci::Platform)],
    allowed_platforms: Option<&std::collections::HashSet<String>>,
) -> Result<Vec<WheelEnvTask>, MirrorError> {
    let path = match &spec.source {
        spec::Source::Pylock { path, .. } => path,
        // `pypi` sources are handled by the sibling `build_pypi_env_tasks`
        // (its caller, `execute_pylock`, dispatches before ever reaching this
        // function for that source type) — never reached in practice, but
        // a graceful empty result rather than a panic if it ever is.
        _ => return Ok(Vec::new()),
    };

    let lock = crate::source::pylock::load(spec_dir, path)
        .await
        .map_err(|e| crate::error::pylock::classify_error("failed to load pylock source", e))?;
    let app_version = crate::source::pylock::app_version(&lock, spec.source.pylock_app_name(&spec.name))
        .map_err(|e| MirrorError::PylockError(e.to_string()))?;

    build_env_tasks_from_lock(
        spec,
        spec_dir,
        version,
        &lock,
        &app_version,
        interpreter_candidates,
        allowed_platforms,
    )
}

/// Lock-agnostic core of [`build_env_tasks`].
///
/// Pure local re-selection (no source re-crawl — issue #160): when the bare
/// env tag equals `version`, resolves a `PythonTarget` per declared,
/// applicable `wheels:` key and runs `ocx_python::select_wheels`. The private
/// interpreter's platform candidates are fetched by the caller (they need
/// the registry); the per-leg leaf pin is selected locally here.
/// Takes an already-parsed `lock`/`app_version` so it never
/// touches the filesystem — network-free and directly unit-testable.
fn build_env_tasks_from_lock(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    version: &str,
    lock: &ocx_python::Pylock,
    app_version: &str,
    interpreter_candidates: &[(ocx_oci::PackageRef, ocx_oci::Platform)],
    allowed_platforms: Option<&std::collections::HashSet<String>>,
) -> Result<Vec<WheelEnvTask>, MirrorError> {
    // `--version` names either the bare source version — the standalone path,
    // stamped with this run's timestamp below — or a build stamp of it, carried
    // verbatim. A leg whose requested version is neither has no work here.
    //
    // The stamped form is accepted more widely than on the archive path, not
    // identically: `build_tasks_for_version` matches only the raw upstream
    // version, this run's normalized tag, or this run's variant-prefixed tag —
    // all three recomputed from the CURRENT `build_timestamp`. Here
    // `is_build_stamp_of` accepts ANY stamp of the release, deliberately: the
    // plan and prepare run as separate jobs, so a `datetime` stamp the plan job
    // computed never equals one recomputed here, and an exact-form contract
    // would reject every planned tag.
    let published_tag = if version == app_version {
        // Standalone invocation: stamp it with this run's timestamp.
        normalizer::env_version_tag(app_version, &normalizer::build_timestamp(&spec.build_timestamp))
    } else if is_build_stamp_of(version, app_version) {
        // The plan's tag, carried verbatim. Never re-stamped here: `plan` and
        // `prepare` are separate jobs, so a `datetime` stamp recomputed now
        // would differ from the planned one by the seconds between them.
        version.to_string()
    } else {
        return Ok(Vec::new());
    };

    let python = spec
        .python
        .as_ref()
        .ok_or_else(|| MirrorError::SpecInvalid(vec!["python config is required for env sources".to_string()]))?;
    let interpreter_pin = pylock_interpreter_pin(python)?;
    let wheels_map = spec
        .wheels
        .as_ref()
        .ok_or_else(|| MirrorError::SpecInvalid(vec!["wheels config is required for env sources".to_string()]))?;

    let scope = ocx_python::WheelScope::new(spec.wheel_scope.clone());
    let declared_extras = lock.extras.clone();
    // Root = `source.package`/spec name (design decision C); resolved once per
    // version, same as `app_version` in the caller — `entrypoints:` windows
    // are resolved against this version here so `ocx_python::compose_env`
    // stays version-agnostic.
    let root_package = spec.source.pylock_app_name(&spec.name);
    let entrypoint_selection = python.resolve_entrypoint_selection(app_version, root_package);

    let mut tasks = Vec::new();
    for platform in wheels_map.sorted_platforms() {
        let key = platform.to_string();
        if !spec.platform_applies(app_version, &spec::base_platform_key(platform)) {
            continue;
        }
        // Restrict to the wheels keys the plan still needs. `discover` excludes
        // already-published tiles (a backfill-partial run adds only the new
        // keys of an existing version); without this, prepare composes the
        // already-published key too, and push then false-reds it as
        // `missing_junit` (its test leg was skipped, so it has no JUnit).
        if let Some(allowed) = allowed_platforms
            && !allowed.contains(&key)
        {
            continue;
        }

        let python_target = ocx_python::PythonTarget {
            platform: pylock_target_platform(platform, &key)?,
            variant: wheel_target_constraints(wheels_map, platform),
            interpreter: interpreter_pin.clone(),
        };

        let selected = ocx_python::select_wheels(lock, &python_target)
            .map_err(|e| MirrorError::PylockError(format!("wheel selection failed for platform '{key}': {e}")))?;

        let mut wheels = Vec::with_capacity(selected.len());
        for wheel in &selected {
            let url_str = wheel.url.as_deref().ok_or_else(|| {
                MirrorError::PylockError(format!(
                    "wheel '{}' for package '{}' selected with no download URL",
                    wheel.filename, wheel.name
                ))
            })?;
            let url = url::Url::parse(url_str)
                .map_err(|e| MirrorError::PylockError(format!("invalid wheel URL '{url_str}': {e}")))?;
            let wheel_repository = ocx_python::wheel_reference(&scope, wheel).repository;
            wheels.push(SelectedWheel {
                package_name: wheel.name.clone(),
                version: wheel.version.clone(),
                filename: wheel.filename.clone(),
                url,
                sha256: wheel.sha256.clone(),
                wheel_repository,
            });
        }

        tasks.push(WheelEnvTask {
            normalized_version: published_tag.clone(),
            source_version: app_version.to_string(),
            platform: platform.clone(),
            target: spec.target.clone(),
            cascade: spec.cascade.enabled,
            spec_dir: spec_dir.to_path_buf(),
            wheels,
            interpreter: select_interpreter_pin(&python.interpreter_package, interpreter_candidates, platform)?,
            requested_extras: Vec::new(), // W3: spec does not yet encode a per-app extras request
            declared_extras: declared_extras.clone(),
            python_target,
            wheel_scope: scope.clone(),
            entrypoint_selection: entrypoint_selection.clone(),
        });
    }

    Ok(tasks)
}

/// `source.type: pypi` env-prepare task building — the `pypi` counterpart to
/// [`build_env_tasks`] (which only reads a committed `pylock` file).
///
/// When `plan_path` resolves to a plan entry carrying a `pylock` path (the
/// lock `pipeline plan` already derived for this version), reads and parses
/// it directly — no `uv`/`ocx` subprocess needed. Otherwise (no `--plan`, or
/// a plan entry without a `pylock` path — e.g. a schema_version-1 plan)
/// re-derives the lock from scratch via the same `pipeline::lock_derive`
/// path `pipeline plan` uses ([`derive_one_pypi_lock`]), so a lone
/// `pipeline prepare` invocation still works end to end without a prior
/// `pipeline plan` run.
async fn build_pypi_env_tasks(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    version: &str,
    interpreter_candidates: &[(ocx_oci::PackageRef, ocx_oci::Platform)],
    allowed_platforms: Option<&std::collections::HashSet<String>>,
    plan_path: Option<&std::path::Path>,
    work_dir: &std::path::Path,
) -> Result<Vec<WheelEnvTask>, MirrorError> {
    let pylock_relative = match plan_path {
        Some(path) => {
            let plan = read_plan(path).await?;
            plan_entry_for_version(&plan, version).and_then(|entry| entry.pylock.clone())
        }
        None => None,
    };

    let (lock, app_version) = match pylock_relative {
        Some(relative) => {
            // The plan carries a path relative to plan.json's own directory
            // (the same directory `--locks-dir` was written under) — resolve
            // it against `plan_path`'s parent, not `spec_dir`.
            let lock_path = plan_path
                .and_then(std::path::Path::parent)
                .unwrap_or(std::path::Path::new("."))
                .join(&relative);
            let contents = tokio::fs::read_to_string(&lock_path).await.map_err(|e| {
                MirrorError::PlanError(format!("failed to read derived lock '{}': {e}", lock_path.display()))
            })?;
            let lock = ocx_python::parse_pylock(&contents).map_err(|e| {
                MirrorError::PylockError(format!(
                    "derived lock '{}' failed to re-parse: {e}",
                    lock_path.display()
                ))
            })?;
            let app_version = crate::source::pylock::app_version(&lock, spec.source.pylock_app_name(&spec.name))
                .map_err(|e| MirrorError::PylockError(e.to_string()))?;
            (lock, app_version)
        }
        None => {
            let app_version = resolve_pypi_app_version(spec, spec_dir, version).await?;
            let python = spec.python.as_ref().ok_or_else(|| {
                MirrorError::SpecInvalid(vec!["python config is required for source.type 'pypi'".to_string()])
            })?;
            let uv_python = resolve_uv_python(python).await?;

            tokio::fs::create_dir_all(work_dir)
                .await
                .map_err(|e| MirrorError::ExecutionFailed(vec![format!("failed to create work dir: {e}")]))?;
            let package = spec.source.pylock_app_name(&spec.name);
            let output_path = work_dir.join(derived_lock_filename(package, &app_version));
            let lock = derive_one_pypi_lock(spec, &uv_python, &app_version, &output_path).await?;
            (lock, app_version)
        }
    };

    build_env_tasks_from_lock(
        spec,
        spec_dir,
        version,
        &lock,
        &app_version,
        interpreter_candidates,
        allowed_platforms,
    )
}

/// The plan entry `version` names, under the same either-form contract
/// [`build_env_tasks_from_lock`] applies to `--version`: the entry's own
/// (build-stamped) publish tag, the bare source version that tag was stamped
/// from, or any other stamp of that same release.
///
/// The bare form is what a hand-run `pipeline prepare --version X.Y.Z --plan …`
/// passes, and an env plan's entry is always stamped — so an equality-only
/// lookup finds nothing there and every caller degrades silently (an empty
/// allowed-platform set composes no env at all).
fn plan_entry_for_version<'a>(plan: &'a PlanReport, version: &str) -> Option<&'a PlanVersionEntry> {
    plan_entries_for_version(plan, version).into_iter().next()
}

/// Every plan entry `version` could name, exact matches first.
///
/// Split out of [`plan_entry_for_version`] because the archive path has to
/// *refuse* an ambiguous bare version rather than take the first: a spec with
/// [`variants`](crate::spec::VariantSpec) publishes `3.29.0_20260610` and
/// `slim-3.29.0_20260610` from one upstream release, so `--version 3.29.0`
/// names two entries and picking either silently prepares the wrong one. An
/// env source cannot hit that — variants are refused there — so the env
/// callers keep the first-match reading.
///
/// An exact `versions[].version` hit wins outright: a tag is unambiguous by
/// construction, and it is the string `plan.json` tells renderers to fan out
/// on.
fn plan_entries_for_version<'a>(plan: &'a PlanReport, version: &str) -> Vec<&'a PlanVersionEntry> {
    let (exact, stamped): (Vec<_>, Vec<_>) = plan
        .versions
        .iter()
        .filter(|entry| {
            entry.version == version
                || entry.source_version == version
                || is_build_stamp_of(version, &entry.source_version)
        })
        .partition(|entry| entry.version == version);

    if exact.is_empty() { stamped } else { exact }
}

/// Whether `tag` is `source_version` carrying a build-metadata stamp — i.e.
/// the tag `normalizer::env_version_tag` would have produced for it in some
/// earlier run of this pipeline.
///
/// Compared through `ocx_package::version::Version` rather than by string prefix so the
/// build separator (`+` on the wire, `_` in a tag) is normalised on both
/// sides, the same way `spec::strip_build` decides platform applicability.
fn is_build_stamp_of(tag: &str, source_version: &str) -> bool {
    match (
        ocx_package::version::Version::parse(tag),
        ocx_package::version::Version::parse(source_version),
    ) {
        (Some(tagged), Some(source)) => tagged.has_build() && spec::strip_build(&tagged) == source,
        _ => false,
    }
}

/// Standalone-prepare (no `--plan`) resolution for a `pypi` source: finds the
/// upstream PyPI version whose (bare) tag equals `version` — the same lookup
/// `build_tasks_for_version` does for the archive/binary path, needed here
/// because a `pypi` source (unlike `pylock`) has no committed lock to read
/// the app version from directly.
async fn resolve_pypi_app_version(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    version: &str,
) -> Result<String, MirrorError> {
    let upstream_versions = list_upstream_versions(spec, spec_dir).await?;

    upstream_versions
        .iter()
        // `--version` may name the published (build-stamped) tag as well as
        // the bare release — same either-form contract as
        // `build_env_tasks_from_lock`, which this feeds.
        .find(|info| info.version == version || is_build_stamp_of(version, &info.version))
        .map(|info| info.version.clone())
        .ok_or_else(|| MirrorError::SpecInvalid(vec![format!("version '{version}' not found in pypi source")]))
}

/// Fetches the interpreter package's advertised `(leaf identifier, platform)`
/// candidates — the per-platform manifest digests behind its tag. One network
/// round-trip per prepare run; each leg's pin is then selected locally from
/// this set by [`select_interpreter_pin`].
///
/// Pinning a platform LEAF manifest instead of the tag's top-level digest is
/// load-bearing (ocx ≥ 0.5.3): a tag's image index is rewritten on every
/// platform push and its old digest garbage-collected, so an index-digest pin
/// is rejected by the publish gate at push time.
async fn fetch_interpreter_candidates(
    interpreter_package: &str,
) -> Result<Vec<(ocx_oci::PackageRef, ocx_oci::Platform)>, MirrorError> {
    let identifier = ocx_oci::PackageRef::parse(interpreter_package).map_err(|e| {
        MirrorError::PylockError(format!(
            "invalid interpreter package reference '{interpreter_package}': {e}"
        ))
    })?;
    // Through `ocx`, not an in-process registry client: the interpreter's
    // registry may be an index-published namespace (`ocx.sh`) that only
    // `ocx`'s own configuration knows how to reach and verify.
    let candidates = crate::pipeline::ocx_cli::inspect::inspect_candidates(&identifier.to_string())
        .await
        .map_err(|e| {
            MirrorError::TargetError(format!(
                "failed to resolve interpreter candidates for '{interpreter_package}': {e}"
            ))
        })?;
    if candidates.is_empty() {
        return Err(MirrorError::TargetError(format!(
            "interpreter package '{interpreter_package}' lists no platform entries"
        )));
    }
    Ok(candidates)
}

/// Selects the interpreter's platform-leaf pin for one env leg and wraps it
/// as the composed package's `PRIVATE` dependency. Pure local selection over
/// [`fetch_interpreter_candidates`]' result, using the same
/// [`ocx_oci::select_best`] relation `ocx package create` pins with (D1
/// parity) — the mirror and a hand-run `create` cannot disagree on which
/// leaf a leg depends on.
fn select_interpreter_pin(
    interpreter_package: &str,
    candidates: &[(ocx_oci::PackageRef, ocx_oci::Platform)],
    platform: &ocx_oci::Platform,
) -> Result<ocx_package::metadata::dependency::Dependency, MirrorError> {
    let winner = match ocx_oci::select_best(platform, candidates) {
        ocx_oci::Selection::Found(identifier) => identifier,
        ocx_oci::Selection::None => {
            let available: Vec<String> = candidates.iter().map(|(_, p)| p.to_string()).collect();
            return Err(MirrorError::PylockError(format!(
                "interpreter package '{interpreter_package}' has no entry compatible with platform '{platform}' (available: {})",
                available.join(", ")
            )));
        }
        ocx_oci::Selection::Ambiguous(tied) => {
            let tied: Vec<String> = tied.iter().map(|id| id.to_string()).collect();
            return Err(MirrorError::PylockError(format!(
                "interpreter package '{interpreter_package}' has {} entries tied for platform '{platform}': {}",
                tied.len(),
                tied.join(", ")
            )));
        }
    };
    let pinned = ocx_oci::PinnedPackageRef::try_from(winner)
        .map_err(|e| MirrorError::TargetError(format!("interpreter identifier not pinnable: {e}")))?;
    Ok(ocx_package::metadata::dependency::Dependency {
        identifier: pinned,
        visibility: ocx_package::metadata::visibility::Visibility::PRIVATE,
        name: None,
    })
}

/// Read and parse a `plan.json` document written by `pipeline plan`.
async fn read_plan(path: &std::path::Path) -> Result<PlanReport, MirrorError> {
    let content = tokio::fs::read_to_string(path)
        .await
        .map_err(|e| MirrorError::PlanError(format!("failed to read plan file '{}': {e}", path.display())))?;
    serde_json::from_str(&content)
        .map_err(|e| MirrorError::PlanError(format!("failed to parse plan file '{}': {e}", path.display())))
}

/// Build `MirrorTask`s for `version` from the resolved assets a `pipeline plan`
/// run already crawled — no source query (issue #160: N prepare matrix legs
/// re-crawling the source exhausted the GitHub GraphQL points budget).
///
/// `version` is resolved under the either-form contract
/// [`plan_entries_for_version`] defines: the entry's own variant-prefixed
/// normalized tag (the string the workflow matrix carries and the one
/// `plan.json` documents as the fan-out key), or the bare upstream version it
/// was stamped from. Matching the tag alone was the whole of issue #83 — a
/// renderer iterating `versions[]` and passing the obvious field worked
/// without `--plan` and failed with it, per version, in CI. Spec-owned task
/// fields (target, verify, cascade, metadata, asset_type) come from the local
/// spec; only the asset resolution is taken from the plan.
fn build_tasks_from_plan(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    spec_path: &std::path::Path,
    plan: &PlanReport,
    version: &str,
) -> Result<Vec<MirrorTask>, MirrorError> {
    let entry = match plan_entries_for_version(plan, version).as_slice() {
        [entry] => *entry,
        [] => {
            return Err(MirrorError::PlanError(format!(
                "version '{version}' not present in plan"
            )));
        }
        candidates => {
            return Err(MirrorError::PlanError(format!(
                "version '{version}' names {} plan entries — pass one of their `version` strings: {}",
                candidates.len(),
                candidates
                    .iter()
                    .map(|entry| entry.version.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    };

    // Drift first: a `metadata-drift` entry has no assets *by construction*
    // (the repair re-references the published layers by digest and never
    // touches the upstream source), so the empty-assets arm below sent every
    // reader of this message after a schema mismatch that does not exist —
    // the plan was written by this same binary seconds earlier. `prepare` is
    // simply the wrong verb, and `plan`'s own plain-text output has always
    // said which one is right; only the JSON path left the reader to find out.
    if matches!(entry.kind, PlanVersionKind::MetadataDrift) {
        // `--spec` is named rather than left to its `./mirror.yml` default:
        // this message exists to be pasted, and the reader most likely to hit
        // it runs a multi-spec repository — where the default either misses or,
        // worse, finds a root spec and patches a different package.
        return Err(MirrorError::PlanError(format!(
            "plan entry for '{tag}' is a metadata-drift finding, which carries no assets by \
             construction — repair it with `ocx-mirror package pipeline patch --spec {spec} \
             --metadata-only --version {tag}`, which re-publishes the metadata against the \
             existing layers and downloads nothing",
            tag = entry.version,
            spec = spec_path.display()
        )));
    }

    if entry.assets.is_empty() {
        // Now genuinely about the schema — but only when it is. A current
        // plan with an empty `assets` was edited or written by hand, and
        // telling its author to regenerate for schema_version 2 wastes the
        // same hour twice.
        let cause = if plan.schema_version < 2 {
            format!(
                "regenerate plan.json with an ocx-mirror that emits schema_version >= 2 (this one is {})",
                plan.schema_version
            )
        } else {
            format!(
                "the plan is schema_version {}, so the entry was hand-edited — regenerate it with \
                 `ocx-mirror package pipeline plan`",
                plan.schema_version
            )
        };
        return Err(MirrorError::PlanError(format!(
            "plan entry for '{version}' carries no resolved assets — {cause}"
        )));
    }

    tasks_from_entry(spec, spec_dir, entry)
}

/// One task per applicable asset of a plan entry. Shared by `--plan` and the
/// plan-less cargo path, which derives the entry with the plan's own function.
pub(crate) fn tasks_from_entry(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    entry: &PlanVersionEntry,
) -> Result<Vec<MirrorTask>, MirrorError> {
    let effective_variants = spec.effective_variants();
    let variant = effective_variants
        .iter()
        .find(|v| v.name == entry.variant)
        .ok_or_else(|| {
            MirrorError::PlanError(format!(
                "variant '{}' from plan not declared in spec",
                entry.variant.as_deref().unwrap_or("<default>")
            ))
        })?;

    // `off` is expressed by dropping the digest, so `verify` needs no policy
    // of its own. Read from the local spec, never from the plan: the policy is
    // an operator decision, the digest is the datum.
    let policy = spec.digest_policy();
    let mut tasks = Vec::new();
    for asset in &entry.assets {
        // Re-check applicability for consistency with the crawl path; plan
        // already drops non-applicable pairs, so this only matters for
        // hand-edited plan documents.
        if !spec.platform_applies(&entry.source_version, &asset.platform) {
            continue;
        }

        let platform = asset
            .platform
            .parse()
            .map_err(|e| MirrorError::PlanError(format!("invalid platform '{}' in plan: {e}", asset.platform)))?;

        let asset_type = variant
            .asset_type
            .as_ref()
            .map(|at| at.resolve(&asset.platform))
            .unwrap_or(spec::AssetType::Archive {
                strip_components: None,
                include: Vec::new(),
                exclude: Vec::new(),
            });

        let build = build_task::step_for(spec, spec_dir, entry, asset)?;
        // A cargo build is created in ocx's verify mode: the bins check of
        // the build step proves the names, and create proves the files.
        let bin_scan = match build {
            Some(BuildStep::Cargo(_)) => spec::BinScanMode::Verify,
            _ => variant.bin_scan,
        };
        tasks.push(MirrorTask {
            version: entry.source_version.clone(),
            normalized_version: entry.version.clone(),
            platform,
            download_url: asset.url.clone(),
            asset_name: asset.asset_name.clone(),
            target: spec.target.clone(),
            metadata_config: variant.metadata.clone(),
            bin_scan,
            libc_lint: variant.libc_lint,
            verify_config: spec.verify.clone(),
            asset_digest: policy.apply(asset.digest.as_ref()),
            require_digest: policy.requires_digest(),
            cascade: spec.cascade.enabled,
            spec_dir: spec_dir.to_path_buf(),
            asset_type,
            variant: variant.name.as_ref().map(|name| VariantContext {
                name: name.clone(),
                is_default: variant.is_default,
            }),
            sbom: SbomTask::for_ci_prepare(spec.sbom.as_ref()),
            build,
        });
    }

    Ok(tasks)
}

/// The plan-less cargo path: list the index, derive the requested version's
/// entry with the plan's own function, and build its tasks like `--plan` does.
async fn build_cargo_tasks_for_version(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    version: &str,
) -> Result<Vec<MirrorTask>, MirrorError> {
    use crate::command::package::pipeline::plan::cargo::{CargoSource, resolved_version};

    let source = CargoSource::from_spec(spec, spec_dir).await?;
    let build_ts = normalizer::build_timestamp(&spec.build_timestamp);
    for upstream in source.discover().await? {
        let Ok(tag) = normalizer::normalize_version(&upstream.version.to_string(), &build_ts) else {
            continue;
        };
        if upstream.version.to_string() != version && tag != version {
            continue;
        }
        let platforms: Vec<String> = resolved_version(&source.params, spec, &upstream, tag.clone())?
            .platforms
            .iter()
            .map(|asset| asset.platform.to_string())
            .collect();
        let entry = source
            .entry(spec, &upstream, tag, platforms, PlanVersionKind::New)
            .await?;
        return tasks_from_entry(spec, spec_dir, &entry);
    }
    Ok(Vec::new())
}

/// The build executor for this spec: `sign:` env names leave the build
/// children's environment, and the `url_rewrite` target is as trusted as the index.
fn host_builds(spec: &MirrorSpec) -> Result<orchestrator::HostBuilds, MirrorError> {
    let rewrite = spec::UrlRewrite::resolve(spec.source.url_rewrite())?;
    Ok(orchestrator::HostBuilds {
        sign_env_names: spec
            .sign
            .iter()
            .flat_map(|sign| sign.env_names().into_keys().map(str::to_owned))
            .collect(),
        extra_trusted_hosts: rewrite
            .and_then(|r| url::Url::parse(&r.to).ok())
            .and_then(|u| u.host_str().map(str::to_owned))
            .into_iter()
            .collect(),
    })
}

/// Build `MirrorTask`s for a specific version string across all resolved platforms.
///
/// Lists upstream versions, finds the one matching `version`, applies asset patterns,
/// and returns one task per resolved platform. Returns an empty Vec if the version
/// is not found (no error; caller decides whether to treat this as an error).
async fn build_tasks_for_version(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    version: &str,
) -> Result<Vec<MirrorTask>, MirrorError> {
    let upstream_versions = list_upstream_versions(spec, spec_dir).await?;

    let build_ts = normalizer::build_timestamp(&spec.build_timestamp);
    let effective_variants = spec.effective_variants();
    let policy = spec.digest_policy();
    let mut tasks = Vec::new();

    for variant in &effective_variants {
        let patterns = variant
            .assets
            .compiled()
            .map_err(|e| MirrorError::SpecInvalid(vec![e]))?;

        for version_info in &upstream_versions {
            // Normalize the upstream version to compare against the requested version.
            let normalized = match normalizer::normalize_version(&version_info.version, &build_ts) {
                Ok(v) => v,
                Err(_) => continue,
            };

            // Apply variant prefix to match the normalized tag format.
            let tagged = match &variant.name {
                Some(name) => format!("{name}-{normalized}"),
                None => normalized.clone(),
            };

            // Skip versions that don't match the requested version.
            // Accept either the raw upstream version or the normalized/tagged form.
            let matches = version_info.version == version || normalized == version || tagged == version;
            if !matches {
                continue;
            }

            match resolver::resolve_assets(version_info, &patterns) {
                AssetResolution::Resolved(platforms) => {
                    for platform_asset in &platforms {
                        let platform_str = platform_asset.platform.to_string();
                        // Skip pairs the platform does not apply to (out-of-window
                        // or excluded). `pipeline plan` already drops them from the
                        // matrix; this keeps `prepare` consistent if invoked
                        // directly for such a `(version, platform)`.
                        if !spec.platform_applies(&version_info.version, &platform_str) {
                            continue;
                        }
                        let asset_type = variant
                            .asset_type
                            .as_ref()
                            .map(|at| at.resolve(&platform_str))
                            .unwrap_or(spec::AssetType::Archive {
                                strip_components: None,
                                include: Vec::new(),
                                exclude: Vec::new(),
                            });

                        let build = build_task::step_for_crawled(
                            spec,
                            spec_dir,
                            &tagged,
                            &version_info.version,
                            platform_asset,
                        )?;
                        tasks.push(MirrorTask {
                            version: version_info.version.clone(),
                            normalized_version: tagged.clone(),
                            platform: platform_asset.platform.clone(),
                            download_url: platform_asset.url.clone(),
                            asset_name: platform_asset.asset_name.clone(),
                            target: spec.target.clone(),
                            metadata_config: variant.metadata.clone(),
                            bin_scan: variant.bin_scan,
                            libc_lint: variant.libc_lint,
                            verify_config: spec.verify.clone(),
                            asset_digest: policy.apply(platform_asset.digest.as_ref()),
                            require_digest: policy.requires_digest(),
                            cascade: spec.cascade.enabled,
                            spec_dir: spec_dir.to_path_buf(),
                            asset_type,
                            variant: variant.name.as_ref().map(|name| VariantContext {
                                name: name.clone(),
                                is_default: variant.is_default,
                            }),
                            sbom: SbomTask::for_ci_prepare(spec.sbom.as_ref()),
                            build,
                        });
                    }
                }
                AssetResolution::Ambiguous(amb) => {
                    for a in &amb {
                        log::warn!(
                            "[{}] Ambiguous asset match for version {} on {}: {:?}",
                            spec.name,
                            version_info.version,
                            a.platform,
                            a.matched_assets
                        );
                    }
                }
            }
        }
    }

    Ok(tasks)
}

#[cfg(test)]
#[path = "prepare/tests.rs"]
mod tests;
