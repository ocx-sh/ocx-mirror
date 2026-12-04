// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The manifest half of the scan (adr_cargo_source_kind.md § C2 "Manifest",
//! "Channel resolution"): bins, `rust-version` and the package-root toolchain
//! channel, all read from the [`Scan`] material and nothing else.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::Component;

use cargo_toml::{AbstractFilesystem, Inheritable, Manifest};

use super::archive::Scan;
use super::{BinName, CargoSourceError, CrateManifest, ManifestBin, RustChannel};

fn malformed(msg: impl Into<String>) -> CargoSourceError {
    CargoSourceError::Malformed(msg.into())
}

/// The scanned entry list as a read-only filesystem for `cargo_toml`.
struct EntryFs(HashMap<String, HashSet<Box<str>>>);

impl EntryFs {
    fn new(entries: &[std::path::PathBuf]) -> Self {
        let mut dirs: HashMap<String, HashSet<Box<str>>> = HashMap::new();
        dirs.entry(String::new()).or_default();
        for path in entries {
            let parts: Vec<&str> = path
                .components()
                .filter_map(|c| match c {
                    Component::Normal(p) => p.to_str(),
                    _ => None,
                })
                .collect();
            for (i, part) in parts.iter().enumerate() {
                dirs.entry(parts[..i].join("/")).or_default().insert((*part).into());
            }
        }
        Self(dirs)
    }
}

impl AbstractFilesystem for &EntryFs {
    fn file_names_in(&self, rel_path: &str) -> io::Result<HashSet<Box<str>>> {
        self.0
            .get(rel_path.trim_end_matches('/'))
            .cloned()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

pub(super) fn build(scan: &Scan) -> Result<CrateManifest, CargoSourceError> {
    let mut manifest = Manifest::from_str(&scan.cargo_toml).map_err(|e| malformed(format!("Cargo.toml: {e}")))?;
    if manifest.package.is_none() {
        return Err(malformed("Cargo.toml has no [package]"));
    }
    let fs = EntryFs::new(&scan.entries);
    manifest
        .complete_from_abstract_filesystem::<cargo_toml::Value, _>(&fs, None)
        .map_err(|e| malformed(format!("Cargo.toml: {e}")))?;

    let mut bins: BTreeMap<BinName, Vec<String>> = BTreeMap::new();
    for product in &manifest.bin {
        let raw = product
            .name
            .as_deref()
            .ok_or_else(|| malformed("a [[bin]] has no name"))?;
        let name = BinName::try_from(raw).map_err(|e| malformed(e.to_string()))?;
        bins.entry(name).or_insert_with(|| product.required_features.clone());
    }
    let rust_version = match manifest.package.as_ref().and_then(|p| p.rust_version.as_ref()) {
        Some(Inheritable::Set(v)) => Some(v.clone()),
        Some(Inheritable::Inherited) => return Err(malformed("package.rust-version inherits from a workspace")),
        None => None,
    };

    Ok(CrateManifest {
        bins: bins
            .into_iter()
            .map(|(name, required_features)| ManifestBin {
                name,
                required_features,
            })
            .collect(),
        rust_version,
        has_lock: scan.has_lock,
        toolchain_channel: toolchain_channel(scan)?,
    })
}

/// The channel of the package-root toolchain file, if any. When the `.crate`
/// holds both files, the legacy `rust-toolchain` wins: rustup warns that both
/// files exist and uses the contents of `rust-toolchain` (observed with rustup
/// 1.29.3, pinned by a test).
fn toolchain_channel(scan: &Scan) -> Result<Option<RustChannel>, CargoSourceError> {
    match (&scan.rust_toolchain_legacy, &scan.rust_toolchain_toml) {
        (Some(text), _) => parse_toolchain("rust-toolchain", text, true).map(Some),
        (None, Some(text)) => parse_toolchain("rust-toolchain.toml", text, false).map(Some),
        (None, None) => Ok(None),
    }
}

fn parse_toolchain(file: &str, text: &str, legacy: bool) -> Result<RustChannel, CargoSourceError> {
    let trimmed = text.trim();
    // A legacy file is a bare channel line unless it is TOML with a `[toolchain]` table.
    let is_toml_toolchain = toml::from_str::<toml::Table>(trimmed).is_ok_and(|t| t.contains_key("toolchain"));
    if legacy && !trimmed.is_empty() && !trimmed.contains('\n') && !is_toml_toolchain {
        return RustChannel::try_from(trimmed)
            .map_err(|_| malformed(format!("{file}: channel {trimmed:?} is outside the channel grammar")));
    }
    parse_toolchain_toml(trimmed).map_err(|e| malformed(format!("{file}: {e}")))
}

/// Why a `rust-toolchain.toml` text yields no channel. `Display` reads as the
/// tail of "`<file>` ...", so callers prefix their own file label.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolchainFileError {
    #[error("is not valid TOML: {0}")]
    NotToml(String),
    #[error("has no [toolchain] table")]
    NoTable,
    #[error("sets [toolchain] path, a custom toolchain, which is not supported")]
    Path,
    #[error("has no [toolchain] channel")]
    NoChannel,
    #[error("[toolchain] channel: {0}")]
    Channel(CargoSourceError),
}

/// The `[toolchain] channel` of a `rust-toolchain.toml` text: a table with a
/// channel on the [`RustChannel`] grammar and no `path` (a custom toolchain).
///
/// # Errors
///
/// [`ToolchainFileError`]: the first rule the text breaks.
pub fn parse_toolchain_toml(text: &str) -> Result<RustChannel, ToolchainFileError> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| ToolchainFileError::NotToml(e.to_string()))?;
    let toolchain = table
        .get("toolchain")
        .and_then(toml::Value::as_table)
        .ok_or(ToolchainFileError::NoTable)?;
    if toolchain.contains_key("path") {
        return Err(ToolchainFileError::Path);
    }
    let channel = toolchain
        .get("channel")
        .and_then(toml::Value::as_str)
        .ok_or(ToolchainFileError::NoChannel)?;
    RustChannel::try_from(channel).map_err(ToolchainFileError::Channel)
}

#[cfg(test)]
#[path = "manifest/tests.rs"]
mod tests;
