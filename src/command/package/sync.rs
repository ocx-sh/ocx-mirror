// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::collections::HashSet;
use std::path::PathBuf;

use ocx_console::progress::ProgressManager;

use super::options::{self, SyncOptions};
use crate::error::MirrorError;
use crate::filter;
use crate::normalizer;
use crate::pipeline::mirror_result::MirrorResult;
use crate::pipeline::mirror_task::{MirrorTask, SbomTask, VariantContext};
use crate::pipeline::orchestrator;
use crate::pipeline::target_registry;
use crate::resolver;
use crate::resolver::asset_resolution::AssetResolution;
use crate::source;
use crate::spec::{self, MirrorSpec};
use crate::version_platform_map::VersionPlatformMap;
use ocx_package::publisher::Publisher;
use ocx_package::version::Version;

#[derive(clap::Args)]
pub struct Sync {
    /// Path to the mirror spec YAML file
    pub spec: PathBuf,

    #[clap(flatten)]
    pub options: SyncOptions,
}

impl Sync {
    pub async fn execute(
        &self,
        printer: &ocx_console::DataInterface,
        progress: &ProgressManager,
    ) -> Result<(), MirrorError> {
        let spec_path = &self.spec;
        let spec = spec::load_spec(spec_path).await?;
        let spec_dir = spec_path.parent().unwrap_or(std::path::Path::new("."));
        refuse_build_spec(&spec, "package sync")?;

        // Authenticate with target registry before starting progress bars.
        // This ensures any credential prompt (e.g., GPG for Docker credential helpers)
        // appears on a clean terminal, not interleaved with indicatif output.
        // A malformed or insecure forwarded `OCX_MIRRORS` aborts here rather
        // than degrading to an identity map (which would route reads to the
        // firewall-blocked origin — the anti-goal replace semantics prevent).
        let client = crate::command::package::registry_client()?;
        let publisher = Publisher::new(client);
        let identifier = ocx_oci::OciIdentifier::from_parts(&spec.target.repository, &spec.target.registry);
        log::debug!("[{}] Fetching existing tags from {}", spec.name, identifier);
        // Fail-safe (issue #157): only an authoritative "repository not found"
        // (first publish) yields an empty list; any other failure aborts so
        // published versions are never treated as absent.
        let all_tags: Vec<String> = target_registry::list_target_tags(&publisher, &identifier).await?;
        log::debug!("[{}] Found {} existing tags", spec.name, all_tags.len());

        // List upstream versions
        let prep_spinner = progress.spinner(format!("preparing {}", spec.name));

        let upstream_versions = list_upstream_versions(&spec, spec_dir).await?;
        log::debug!("[{}] Found {} upstream versions", spec.name, upstream_versions.len());

        // The `versions:` window, both edges resolved once per run.
        let bounds = crate::spec::resolve_version_bounds(spec.versions.as_ref(), spec_dir).await?;

        // Generate build timestamp
        let build_ts = normalizer::build_timestamp(&spec.build_timestamp);
        log::debug!("[{}] Build timestamp: {:?}", spec.name, build_ts);

        // Resolve assets per variant + normalize versions
        let effective_variants = spec.effective_variants();
        let mut resolved_versions = Vec::new();
        // Same upstream-SBOM resolution as `pipeline plan` (C-003), so a local
        // sync honours `sbom.assets` and url-index SBOMs exactly as CI does.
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
        // Versions whose upstream SBOM is ambiguous; reported as failures below
        // unless the version is already mirrored.
        let mut sbom_failures: Vec<(String, String)> = Vec::new();

        for variant in &effective_variants {
            let patterns = variant
                .assets
                .compiled()
                .map_err(|e| MirrorError::SpecInvalid(vec![e]))?;

            for version_info in &upstream_versions {
                match resolver::resolve_assets(version_info, &patterns) {
                    AssetResolution::Resolved(mut platforms) => {
                        if let Some(patterns) = &sbom_patterns
                            && let Err(message) = resolver::resolve_sboms(version_info, &mut platforms, patterns)
                        {
                            let error = MirrorError::SbomAmbiguous(message);
                            log::error!("[{}] {error}", spec.name);
                            sbom_failures.push((version_info.version.clone(), error.to_string()));
                            continue;
                        }
                        match normalizer::normalize_version(&version_info.version, &build_ts) {
                            Ok(normalized) => {
                                // Prepend variant prefix to the normalized version tag
                                let tagged = match &variant.name {
                                    Some(name) => format!("{name}-{normalized}"),
                                    None => normalized,
                                };
                                log::debug!(
                                    "[{}] Resolved version {} -> {} ({} platforms)",
                                    spec.name,
                                    version_info.version,
                                    tagged,
                                    platforms.len()
                                );
                                resolved_versions.push(filter::ResolvedVersion {
                                    version: version_info.version.clone(),
                                    normalized_version: tagged,
                                    variant: variant.name.clone(),
                                    platforms,
                                    is_prerelease: version_info.is_prerelease,
                                });
                            }
                            Err(e) => {
                                log::warn!("[{}] Skipping version {}: {e}", spec.name, version_info.version);
                            }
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

        // Identify source versions that already have tags on the registry.
        // Include variant-prefixed forms so we detect already-mirrored variant tags.
        let source_version_tags: HashSet<String> = resolved_versions
            .iter()
            .filter_map(|rv| {
                let v = Version::parse(&rv.version)?;
                Some(v.to_string())
            })
            .chain(resolved_versions.iter().filter_map(|rv| {
                let name = rv.variant.as_ref()?;
                let v = Version::parse(&format!("{name}-{}", rv.version))?;
                Some(v.to_string())
            }))
            .collect();

        let tags_needing_platform_check: Vec<&str> = all_tags
            .iter()
            .filter(|t| {
                source_version_tags.contains(t.as_str())
                    // A stamped tag of a source version: a partial run published only that.
                    || Version::parse(t)
                        .filter(Version::has_build)
                        .and_then(|v| v.parent())
                        .is_some_and(|p| source_version_tags.contains(&p.to_string()))
            })
            .map(String::as_str)
            .collect();

        // Build platform-aware version map.
        // Fetch manifests for matching tags to determine which platforms are already pushed.
        // Fail-safe (issue #157): a transient manifest fetch failure aborts
        // instead of leaving the version's platform set empty (which would
        // classify it as unpublished → rebuild + republish → tag re-point).
        let platform_info =
            target_registry::fetch_published_platforms(&publisher, &identifier, &tags_needing_platform_check).await?;

        let version_map = VersionPlatformMap::from_tags_and_platforms(&all_tags, platform_info);

        // Filter (now platform-aware and variant-aware)
        let filtered = filter::filter_versions(
            resolved_versions,
            &self.options.version,
            spec.skip_prereleases,
            spec.versions.as_ref(),
            &bounds,
            &version_map,
            self.options.latest,
        );

        // An ambiguous SBOM fails its version, unless that version is already published.
        let sbom_failures: Vec<String> = sbom_failures
            .into_iter()
            .filter(|(version, _)| {
                !Version::parse(version).is_some_and(|parsed| all_tags.contains(&parsed.to_string()))
            })
            .map(|(version, error)| format!("{version}: {error}"))
            .collect();

        if filtered.is_empty() {
            log::info!("[{}] Nothing to mirror", spec.name);
            return if sbom_failures.is_empty() {
                Ok(())
            } else {
                Err(MirrorError::ExecutionFailed(sbom_failures))
            };
        }

        // Build mirror tasks — find variant context for each resolved version
        // `off` is expressed by dropping the digest, so `verify` needs no
        // policy of its own.
        let policy = spec.digest_policy();
        let mut tasks = Vec::new();
        for rv in &filtered {
            // Find matching effective variant for metadata/asset_type inheritance
            let eff_variant = effective_variants
                .iter()
                .find(|ev| ev.name == rv.variant)
                .expect("resolved version must have matching variant");

            for platform_asset in &rv.platforms {
                let platform_str = platform_asset.platform.to_string();
                let asset_type = eff_variant
                    .asset_type
                    .as_ref()
                    .map(|at| at.resolve(&platform_str))
                    .unwrap_or(crate::spec::AssetType::Archive {
                        strip_components: None,
                        include: Vec::new(),
                        exclude: Vec::new(),
                    });

                tasks.push(MirrorTask {
                    version: rv.version.clone(),
                    normalized_version: rv.normalized_version.clone(),
                    platform: platform_asset.platform.clone(),
                    download_url: platform_asset.url.clone(),
                    asset_name: platform_asset.asset_name.clone(),
                    target: spec.target.clone(),
                    metadata_config: eff_variant.metadata.clone(),
                    bin_scan: eff_variant.bin_scan,
                    libc_lint: eff_variant.libc_lint,
                    verify_config: spec.verify.clone(),
                    asset_digest: policy.apply(platform_asset.digest.as_ref()),
                    require_digest: policy.requires_digest(),
                    cascade: spec.cascade.enabled,
                    spec_dir: spec_dir.to_path_buf(),
                    asset_type,
                    variant: rv.variant.as_ref().map(|name| VariantContext {
                        name: name.clone(),
                        is_default: eff_variant.is_default,
                    }),
                    build: None,
                    sbom: spec.sbom.as_ref().map(|config| SbomTask {
                        config: config.clone(),
                        upstream: platform_asset.sbom.clone(),
                        run_command: true,
                    }),
                });
            }
        }

        // Clear the prep spinner before starting orchestration
        drop(prep_spinner);

        log::info!(
            "[{}] Mirroring {} versions ({} tasks)",
            spec.name,
            filtered.len(),
            tasks.len()
        );

        if self.options.dry_run {
            for task in &tasks {
                log::info!(
                    "[{}] Would mirror {} {} ({})",
                    spec.name,
                    task.normalized_version,
                    task.platform,
                    task.asset_name
                );
            }
            return Ok(());
        }

        let work_dir = self.options.work_dir.join(&spec.name);
        tokio::fs::create_dir_all(&work_dir)
            .await
            .map_err(|e| MirrorError::ExecutionFailed(vec![format!("failed to create work dir: {e}")]))?;

        // Through the factory, never `Client::new()`: the default trusts the
        // bundled Mozilla roots only, so behind a TLS-intercepting proxy every
        // asset download fails verification with no way to fix it from config.
        let http_client = crate::http::client()?;

        // Resolved here because this is the only place that can: the chain is
        // `sync` -> `orchestrator::execute_mirror` -> `push_task` ->
        // `pipeline::push::push_and_cascade`, and `execute_mirror` takes only
        // spec-*derived* values (annotations, concurrency), never the
        // `MirrorSpec` itself. So the resolved block is threaded down as one
        // parameter rather than handing the orchestrator the whole spec or
        // reaching for a global (ARCH-13).
        //
        // Once per run, before the first push (C-054): a `sign:` naming an
        // unset variable fails here, with one message naming the field, rather
        // than after N platforms have published and advanced their tags
        // unsigned.
        let sign = crate::pipeline::ocx_cli::sign::resolve_sign_from_env(spec.sign.as_ref())?;

        let compression_threads = crate::spec::resolve_compression_threads(
            spec.concurrency.compression_threads,
            spec.concurrency.max_bundles,
        );

        let results = orchestrator::execute_mirror(
            tasks,
            &publisher,
            &http_client,
            &work_dir,
            version_map,
            progress,
            self.options.fail_fast,
            orchestrator::ConcurrencyParams {
                max_downloads: spec.concurrency.max_downloads,
                max_bundles: spec.concurrency.max_bundles,
                compression_threads,
            },
            &crate::annotations::build_annotations(&spec.annotations),
            sign.as_ref(),
            spec.sbom.as_ref(),
        )
        .await;

        // Report results
        let has_failures = options::report_results(&results, self.options.format, printer);

        if has_failures || !sbom_failures.is_empty() {
            let errors: Vec<String> = sbom_failures
                .into_iter()
                .chain(results.iter().filter_map(|r| match r {
                    MirrorResult::Failed {
                        version,
                        platform,
                        error,
                    } => Some(format!("{version} {platform}: {error}")),
                    _ => None,
                }))
                .collect();
            return Err(MirrorError::ExecutionFailed(errors));
        }

        Ok(())
    }
}

fn cargo_refusal(command: &str) -> MirrorError {
    MirrorError::SpecUsageError(format!(
        "{command} does not support source.type 'cargo': a cargo mirror builds on CI legs; use `pipeline plan`, `pipeline prepare` and `pipeline push` (`package check` plans it)"
    ))
}

/// `package sync` and `pipeline patch` have no build leg and cannot re-derive a
/// built tree: a spec with any build kind is refused up front (64) rather than half-run.
pub(crate) fn refuse_build_spec(spec: &MirrorSpec, command: &str) -> Result<(), MirrorError> {
    match spec.build_kind() {
        None => Ok(()),
        Some(spec::BuildKind::Cargo) => Err(cargo_refusal(command)),
        Some(spec::BuildKind::Command) => Err(MirrorError::SpecUsageError(format!(
            "{command} does not support a command build (build.command): a built package is produced on CI legs; use `pipeline plan`, `pipeline prepare` and `pipeline push` (`package check` plans it)"
        ))),
    }
}

/// List upstream versions from the configured source.
pub(crate) async fn list_upstream_versions(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
) -> Result<Vec<source::VersionInfo>, MirrorError> {
    list_upstream_versions_in(spec, spec_dir, source::generator::GeneratorEnv::Inherit).await
}

/// [`list_upstream_versions`] with the environment a `generator:` runs under:
/// a caller holding credentials passes `Isolated`.
pub(crate) async fn list_upstream_versions_in(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    generator_env: source::generator::GeneratorEnv,
) -> Result<Vec<source::VersionInfo>, MirrorError> {
    let mut versions = crawl_source(spec, spec_dir, generator_env).await?;

    // One seam, four callers: `sync`, `check`, `pipeline plan` and a
    // `--plan`-less `prepare` all see rewritten URLs, and `plan.json` carries
    // them — so `prepare --plan` inherits the rewrite without knowing it
    // exists. Env sources are structurally unaffected: their `assets` map is
    // empty by construction.
    if let Some(rewrite) = spec::UrlRewrite::resolve(spec.source.url_rewrite())? {
        // The spec form is refused *by name* on an env source, precisely so an
        // accepted-but-inert field cannot lie. The environment form cannot be
        // refused — one variable covers a whole CI run, and most of that run is
        // archive sources it does apply to — so it says so instead. Named, not
        // valued: this line reaches a durable CI log.
        if let Some(source_type) = spec.source.env_type_name()
            && ocx_env::dynamic(spec::URL_REWRITE_ENV).is_some_and(|value| !value.is_empty())
        {
            log::warn!(
                "{} does not apply to source.type '{source_type}' — point source.indexes at the proxy instead",
                spec::URL_REWRITE_ENV,
            );
        }
        for info in &mut versions {
            for url in info.assets.values_mut() {
                *url = rewrite.apply(url)?;
            }
        }
    }
    Ok(versions)
}

/// The source crawl itself, before any download-host rewrite.
async fn crawl_source(
    spec: &MirrorSpec,
    spec_dir: &std::path::Path,
    generator_env: source::generator::GeneratorEnv,
) -> Result<Vec<source::VersionInfo>, MirrorError> {
    match &spec.source {
        spec::Source::GithubRelease {
            owner,
            repo,
            tag_pattern,
            ..
        } => {
            // Not declared by ocx_env (the GitHub API token is the mirror's own input), so the
            // by-name secret read: the value never formats.
            let token = ocx_env::dynamic_secret("GITHUB_TOKEN").filter(|token| !token.expose().is_empty());
            let octocrab = source::github_release::api_client(token.as_ref().map(ocx_env::Sensitive::expose))?;

            let pattern = regex::Regex::new(tag_pattern)
                .map_err(|e| MirrorError::SpecInvalid(vec![format!("invalid tag_pattern: {e}")]))?;

            log::debug!("Fetching GitHub releases for {}/{}", owner, repo);
            source::github_release::list_versions(&octocrab, owner, repo, &pattern, spec.concurrency.rate_limit_ms)
                .await
                .map_err(|e| MirrorError::SourceError(format!("failed to list GitHub releases: {e:#}")))
        }
        spec::Source::UrlIndex(url_index_source) => match &url_index_source.mode {
            spec::UrlIndexMode::Remote { url } => {
                log::debug!("Fetching remote URL index from {}", url);
                source::url_index::from_remote(url)
                    .await
                    .map_err(|e| MirrorError::SourceError(format!("failed to fetch url_index: {e}")))
            }
            spec::UrlIndexMode::Inline { versions } => {
                log::debug!("Loading {} inline versions", versions.len());
                source::url_index::from_inline(versions)
                    .map_err(|e| MirrorError::SourceError(format!("invalid url_index versions: {e}")))
            }
            spec::UrlIndexMode::Generator { generator } => {
                log::debug!("Running generator: {}", generator.command.join(" "));
                source::url_index::from_generator(generator, spec_dir, generator_env)
                    .await
                    .map_err(|e| MirrorError::SourceError(format!("generator failed: {e}")))
            }
        },
        spec::Source::Pylock { path, .. } => {
            log::debug!("Reading pylock source for {}", spec.name);
            source::pylock::list_versions(spec_dir, path, spec.source.pylock_app_name(&spec.name))
                .await
                .map_err(|e| crate::error::pylock::classify_error("failed to read pylock source", e))
        }
        spec::Source::Cargo { .. } => Err(cargo_refusal("the upstream crawl")),
        spec::Source::Pypi { .. } => {
            let package_name = spec.source.pylock_app_name(&spec.name);
            let indexes = spec.source.pypi_indexes();
            log::debug!("Querying {} simple index(es) for {}", indexes.len(), package_name);
            source::pypi::list_versions(package_name, &indexes)
                .await
                .map_err(|e| crate::error::pypi::classify_error("failed to list PyPI releases", e))
        }
    }
}
