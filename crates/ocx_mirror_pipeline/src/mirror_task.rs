// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::path::PathBuf;

use ocx_oci::Platform;
use url::Url;

use crate::build::BuildStep;
use ocx_mirror_source::url_index::SbomRef;
use ocx_mirror_spec::{AssetType, BinScanMode, MetadataConfig, SbomConfig, Target, VerifyConfig};

/// Variant context carried by a mirror task.
#[derive(Debug, Clone)]
pub struct VariantContext {
    /// Variant name (e.g., "debug", "pgo.lto"). Stored for diagnostics and future annotation support.
    #[allow(dead_code)]
    pub name: String,
    pub is_default: bool,
}

/// What a task needs of the spec's `sbom:` block.
#[derive(Debug, Clone)]
pub struct SbomTask {
    pub config: SbomConfig,
    /// The upstream SBOM resolved for this platform (C-003); the command is
    /// skipped for a platform that has one.
    pub upstream: Option<SbomRef>,
    /// Run `config.command` in-process over the extracted content. Only a
    /// local sync does: the CI prepare leg leaves it to the `sbom` job.
    pub run_command: bool,
}

impl SbomTask {
    /// The CI prepare leg's view: it records the asset hash and runs no
    /// command (the `sbom` job does), and push re-reads the plan's upstream ref.
    pub fn for_ci_prepare(config: Option<&SbomConfig>) -> Option<Self> {
        config.map(|config| Self {
            config: config.clone(),
            upstream: None,
            run_command: false,
        })
    }
}

/// A single unit of work: download + verify + package + push one platform of one version.
/// Self-contained with all data needed for execution.
#[derive(Debug, Clone)]
pub struct MirrorTask {
    #[allow(dead_code)] // Original version kept for Debug output
    pub version: String,
    pub normalized_version: String,
    pub platform: Platform,
    pub download_url: Url,
    pub asset_name: String,
    pub target: Target,
    pub metadata_config: Option<MetadataConfig>,
    /// Whether this task derives its `binaries` claim from the extracted
    /// content tree. Unlike every other metadata input it cannot be resolved
    /// before the download, so it is what forces the scan to sit between
    /// extraction and bundling.
    pub bin_scan: BinScanMode,
    /// Whether this task checks its declared `os.features` against the libc its
    /// packaged binaries link against. Like the scan it reads the extracted
    /// tree, so it lives in the same window between extraction and compression.
    pub libc_lint: bool,
    pub verify_config: Option<VerifyConfig>,
    /// Digest the download must match, when the source declared one.
    pub asset_digest: Option<String>,
    /// Whether a *missing* declared digest fails this asset
    /// (`verify.<source>_digest: require`).
    pub require_digest: bool,
    pub cascade: bool,
    pub spec_dir: PathBuf,
    pub asset_type: AssetType,
    /// Variant context for variant-aware cascade and aliasing.
    pub variant: Option<VariantContext>,
    /// The spec's `sbom:` block; `None` for a spec without one.
    pub sbom: Option<SbomTask>,
    /// The spec's build step for this task; `None` for a spec that downloads
    /// an upstream asset.
    pub build: Option<BuildStep>,
}
