// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `source.type: cargo` plan entries (`adr_cargo_source_kind.md` C2 and the
//! cargo rows of C3). One path serves `pipeline plan`, plan-less `prepare` and
//! `package check`: [`CargoSource::discover`] lists the index, [`CargoSource::entry`]
//! pre-reads one version's `.crate` and derives its plan entry, and
//! [`derive_entry`] is the pure half of that, testable without HTTP.

use std::collections::BTreeSet;
use std::path::Path;

use futures::{StreamExt, TryStreamExt, stream};
use ocx_mirror_source::cargo::{
    self, BinName, CargoFeature, CrateManifest, CrateName, CrateVersion, RustChannel, TrustedHosts,
};
use ocx_oci::Platform;
use url::Url;

use super::{PlanAssetEntry, PlanCargo, PlanVersionEntry, PlanVersionKind, stamp_entry_facts};
use crate::error::{self, MirrorError};
use crate::spec::{MirrorSpec, Source, UrlRewrite};

/// The sparse index a cargo source uses when `source.index` is unset.
pub(crate) const DEFAULT_INDEX: &str = "https://index.crates.io/";

/// Crate versions downloaded and scanned at once while planning. Each is up to
/// 50 MiB held in memory, so the bound is small.
const ENTRY_FETCH_CONCURRENCY: usize = 4;

/// What the spec says about the crate, validated once per run.
#[derive(Debug, Clone)]
pub(crate) struct CargoParams {
    pub(crate) crate_name: CrateName,
    pub(crate) index: Url,
    /// Sorted, deduped.
    pub(crate) features: Vec<CargoFeature>,
    pub(crate) no_default_features: bool,
    /// `cargo.bins`, sorted; `None` means every expected bin.
    pub(crate) bins: Option<Vec<BinName>>,
    pub(crate) spec_channel: Option<RustChannel>,
    /// The channel of `cargo.toolchain_file`, read from the spec directory.
    pub(crate) toolchain_file_channel: Option<RustChannel>,
}

fn invalid(what: &str, error: impl std::fmt::Display) -> MirrorError {
    MirrorError::SpecInvalid(vec![format!("{what}: {error}")])
}

impl CargoParams {
    /// # Errors
    ///
    /// `SpecInvalid` (65) when a grammar or the toolchain file no longer holds,
    /// `SpecUsageError` (64) when the spec is not a cargo spec.
    pub(crate) async fn from_spec(spec: &MirrorSpec, spec_dir: &Path) -> Result<Self, MirrorError> {
        let Source::Cargo { crate_name, index, .. } = &spec.source else {
            return Err(MirrorError::SpecUsageError("source.type is not 'cargo'".to_owned()));
        };
        let crate_name =
            CrateName::try_from(crate_name.as_deref().unwrap_or(&spec.name)).map_err(|e| invalid("source.crate", e))?;
        let index = Url::parse(index.as_deref().unwrap_or(DEFAULT_INDEX)).map_err(|e| invalid("source.index", e))?;

        let config = spec.cargo.as_ref();
        let features = config
            .map(|c| c.features.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|f| CargoFeature::try_from(f.as_str()).map_err(|e| invalid("cargo.features", e)))
            .collect::<Result<BTreeSet<_>, _>>()?
            .into_iter()
            .collect();
        let bins = config
            .and_then(|c| c.bins.as_ref())
            .map(|bins| {
                bins.iter()
                    .map(|b| BinName::try_from(b.as_str()).map_err(|e| invalid("cargo.bins", e)))
                    .collect::<Result<BTreeSet<_>, _>>()
                    .map(|set| set.into_iter().collect())
            })
            .transpose()?;
        let spec_channel = config
            .and_then(|c| c.channel.as_deref())
            .map(|c| RustChannel::try_from(c).map_err(|e| invalid("cargo.channel", e)))
            .transpose()?;
        let toolchain_file_channel = match config.and_then(|c| c.toolchain_file.as_deref()) {
            Some(file) => Some(read_toolchain_channel(&spec_dir.join(file), file).await?),
            None => None,
        };
        Ok(Self {
            crate_name,
            index,
            features,
            no_default_features: config.is_some_and(|c| c.no_default_features),
            bins,
            spec_channel,
            toolchain_file_channel,
        })
    }

    fn asset_name(&self, version: &CrateVersion) -> String {
        format!("{}-{}.crate", self.crate_name, version.version)
    }
}

async fn read_toolchain_channel(path: &Path, label: &str) -> Result<RustChannel, MirrorError> {
    let text = tokio::fs::read_to_string(path)
        .await
        .map_err(|e| invalid("cargo.toolchain_file", format!("cannot read '{label}': {e}")))?;
    cargo::parse_toolchain_toml(&text).map_err(|e| invalid("cargo.toolchain_file", format!("'{label}' {e}")))
}

/// The pure half of [`CargoSource::entry`]: a version, its scanned manifest and
/// the spec in, the v5 entry out. Every index or manifest refusal that needs the manifest
/// lives here. A `MetadataDrift` entry is returned bare: cargo has no drift
/// scan, and a drift entry carries neither `cargo`, assets nor `build`.
///
/// # Errors
///
/// `CargoError` (65): a requested feature the crate does not define, no bin
/// built by the selected features, `cargo.bins` outside the expected set, no
/// `Cargo.lock`, or a `rust-version` above the resolved channel.
pub(crate) fn derive_entry(
    params: &CargoParams,
    spec: &MirrorSpec,
    version: &CrateVersion,
    manifest: &CrateManifest,
    tag: String,
    platforms: Vec<String>,
    kind: PlanVersionKind,
) -> Result<PlanVersionEntry, MirrorError> {
    let mut entry = PlanVersionEntry {
        version: tag,
        platforms,
        source_version: version.version.to_string(),
        kind,
        ..Default::default()
    };
    if matches!(entry.kind, PlanVersionKind::MetadataDrift) {
        return Ok(entry);
    }

    let expected = cargo::expected_bins(
        manifest,
        &version.features,
        &params.features,
        params.no_default_features,
    )
    .map_err(|e| error::cargo::classify_error(&e))?;
    let bins = match &params.bins {
        Some(wanted) => {
            if let Some(stray) = wanted.iter().find(|b| !expected.contains(b)) {
                return Err(MirrorError::CargoError(format!(
                    "cargo.bins: '{stray}' is not built by the selected features of {} {}",
                    params.crate_name, version.version
                )));
            }
            wanted.clone()
        }
        None => {
            let mut all = expected;
            all.sort();
            all
        }
    };
    let channel = cargo::resolve_channel(
        params.spec_channel.as_ref(),
        params.toolchain_file_channel.as_ref(),
        manifest,
    );
    cargo::check_rust_version(manifest, &channel).map_err(|e| error::cargo::classify_error(&e))?;

    let asset_name = params.asset_name(version);
    entry.assets = entry
        .platforms
        .iter()
        .map(|platform| PlanAssetEntry {
            platform: platform.clone(),
            asset_name: asset_name.clone(),
            url: version.dl_url.clone(),
            digest: Some(format!("sha256:{}", version.cksum)),
            sbom: None,
        })
        .collect();
    entry.cargo = Some(PlanCargo {
        crate_name: params.crate_name.to_string(),
        version: version.version.to_string(),
        index: params.index.to_string(),
        channel: channel.channel.to_string(),
        channel_origin: channel.origin.as_str().to_owned(),
        features: params.features.iter().map(ToString::to_string).collect(),
        no_default_features: params.no_default_features,
        bins: bins.iter().map(ToString::to_string).collect(),
    });
    stamp_entry_facts(spec, std::slice::from_mut(&mut entry));
    Ok(entry)
}

/// The network half: discovery and the per-version pre-read.
pub(crate) struct CargoSource {
    pub(crate) params: CargoParams,
    client: reqwest::Client,
    trusted: TrustedHosts,
    rewrite: Option<UrlRewrite>,
}

impl CargoSource {
    /// # Errors
    ///
    /// As [`CargoParams::from_spec`]; `SourceError` (69) when the client cannot be built.
    pub(crate) async fn from_spec(spec: &MirrorSpec, spec_dir: &Path) -> Result<Self, MirrorError> {
        let params = CargoParams::from_spec(spec, spec_dir).await?;
        let rewrite = UrlRewrite::resolve(spec.source.url_rewrite())?;
        // The index host and the operator's rewrite target are operator-authored.
        let hosts = trusted_list(&params, rewrite.as_ref());
        let trusted = TrustedHosts::new(hosts.clone());
        let client = cargo::floored_client(&hosts).map_err(|e| error::cargo::classify_error(&e))?;
        Ok(Self {
            params,
            client,
            trusted,
            rewrite,
        })
    }

    /// Every non-yanked version, `dl` URLs already rewritten.
    ///
    /// # Errors
    ///
    /// `CargoError` (65) or `SourceError` (69) per `classify_error`.
    pub(crate) async fn discover(&self) -> Result<Vec<CrateVersion>, MirrorError> {
        let mut versions = cargo::list_versions(&self.client, &self.params.index, &self.params.crate_name)
            .await
            .map_err(|e| error::cargo::classify_error(&e))?;
        if let Some(rewrite) = &self.rewrite {
            for version in &mut versions {
                version.dl_url = rewrite.apply(&version.dl_url)?;
            }
        }
        Ok(versions)
    }

    /// Fetch, verify, scan and derive one version's entry.
    ///
    /// # Errors
    ///
    /// As [`derive_entry`]; also a fetch failure per `classify_error` and a
    /// checksum mismatch (`CargoError`, 65).
    pub(crate) async fn entry(
        &self,
        spec: &MirrorSpec,
        version: &CrateVersion,
        tag: String,
        platforms: Vec<String>,
        kind: PlanVersionKind,
    ) -> Result<PlanVersionEntry, MirrorError> {
        let manifest = if matches!(kind, PlanVersionKind::MetadataDrift) {
            None
        } else {
            let crate_file = cargo::fetch_crate_verified(&self.client, &version.dl_url, &self.trusted, &version.cksum)
                .await
                .map_err(|e| error::cargo::classify_error(&e))?;
            let (name, vers) = (self.params.crate_name.clone(), version.version.clone());
            let scanned = tokio::task::spawn_blocking(move || {
                cargo::scan_crate(&crate_file, &name, &vers).map_err(|e| error::cargo::classify_error(&e))
            })
            .await
            .map_err(|e| MirrorError::ExecutionFailed(vec![format!("crate scan task failed: {e}")]))??;
            Some(scanned)
        };
        match manifest {
            Some(manifest) => derive_entry(&self.params, spec, version, &manifest, tag, platforms, kind),
            None => Ok(PlanVersionEntry {
                version: tag,
                platforms,
                kind,
                source_version: version.version.to_string(),
                ..Default::default()
            }),
        }
    }
}

fn trusted_list(params: &CargoParams, rewrite: Option<&UrlRewrite>) -> Vec<String> {
    params
        .index
        .host_str()
        .map(str::to_owned)
        .into_iter()
        .chain(
            rewrite
                .and_then(|r| Url::parse(&r.to).ok())
                .and_then(|u| u.host_str().map(str::to_owned)),
        )
        .collect()
}

/// The platforms a crate version applies to, as filter input: one asset per
/// applicable platform key, all the same `.crate`.
pub(crate) fn resolved_version(
    params: &CargoParams,
    spec: &MirrorSpec,
    version: &CrateVersion,
    normalized: String,
) -> Result<crate::filter::ResolvedVersion, MirrorError> {
    let mut keys: Vec<&String> = spec.platforms.iter().flat_map(|p| p.keys()).collect();
    keys.sort();
    let platforms = keys
        .into_iter()
        .filter(|key| spec.platform_applies(&version.version.to_string(), key))
        .map(|key| {
            let platform: Platform = key
                .parse()
                .map_err(|e| invalid(&format!("platforms.{key}"), format!("{e}")))?;
            Ok(crate::resolver::asset_resolution::ResolvedPlatformAsset {
                platform,
                asset_name: params.asset_name(version),
                url: version.dl_url.clone(),
                digest: Some(format!("sha256:{}", version.cksum)),
                sbom: None,
            })
        })
        .collect::<Result<Vec<_>, MirrorError>>()?;
    Ok(crate::filter::ResolvedVersion {
        version: version.version.to_string(),
        normalized_version: normalized,
        variant: None,
        platforms,
        is_prerelease: !version.version.pre.is_empty(),
    })
}

/// `pipeline plan` for a cargo spec: discover, filter like every other kind
/// (versions policy, new versus already published), then pre-read each
/// surviving version. Oldest first.
///
/// # Errors
///
/// Any refusal of [`CargoSource::discover`] or [`CargoSource::entry`]; the
/// first failing version fails the plan, as a refused crate must not be
/// silently skipped.
pub(crate) async fn build_cargo_plan_entries(
    spec: &MirrorSpec,
    spec_dir: &Path,
    all_tags: &[String],
    version_map: &crate::version_platform_map::VersionPlatformMap,
    bounds: &crate::spec::ResolvedBounds,
    build_timestamp: &Option<String>,
) -> Result<Vec<PlanVersionEntry>, MirrorError> {
    let source = CargoSource::from_spec(spec, spec_dir).await?;
    let upstream = source.discover().await?;

    let mut resolved = Vec::new();
    for version in &upstream {
        match crate::normalizer::normalize_version(&version.version.to_string(), build_timestamp) {
            Ok(normalized) => resolved.push(resolved_version(&source.params, spec, version, normalized)?),
            Err(e) => log::warn!("[{}] Skipping version {}: {e}", spec.name, version.version),
        }
    }
    let filtered = crate::filter::filter_versions(
        resolved,
        &[],
        spec.skip_prereleases,
        spec.versions.as_ref(),
        bounds,
        version_map,
        false,
    );
    let declared = spec.platforms.as_ref().map_or(0, |p| p.len());
    let planned = super::build_version_entries(&filtered, all_tags, declared);

    let mut jobs = Vec::with_capacity(planned.len());
    for planned_entry in planned {
        let version = upstream
            .iter()
            .find(|v| v.version.to_string() == planned_entry.source_version)
            .ok_or_else(|| {
                MirrorError::ExecutionFailed(vec![format!(
                    "planned version {} has no upstream crate version",
                    planned_entry.source_version
                )])
            })?;
        jobs.push((version, planned_entry));
    }
    // `buffered` yields in plan order, so the first failing version in that
    // order fails the plan, and the entries stay oldest first.
    stream::iter(jobs)
        .map(|(version, planned_entry)| {
            source.entry(
                spec,
                version,
                planned_entry.version,
                planned_entry.platforms,
                planned_entry.kind,
            )
        })
        .buffered(ENTRY_FETCH_CONCURRENCY)
        .try_collect()
        .await
}
