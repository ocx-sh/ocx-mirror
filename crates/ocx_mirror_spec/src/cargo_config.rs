// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Validation of `source.type: cargo` and the `cargo:` block
//! (`adr_cargo_source_kind.md` C1, including the pass-6 `toolchain_file` rules).
//!
//! The name, feature and channel grammars are owned by
//! `ocx_mirror_source::cargo`; this module only asks them.

use std::collections::HashSet;
use std::path::{Component, Path};

use ocx_mirror_source::cargo::{BinName, CargoFeature, CrateName, RustChannel, parse_toolchain_toml};

use crate::platform_keys::rust_target_triple;
use crate::wheels::libc_feature;
use crate::{CargoConfig, MirrorSpec, Source};

/// Upper bound on a `toolchain_file`, the same 1 MiB the `.crate` scan applies.
const TOOLCHAIN_FILE_MAX_BYTES: u64 = 1024 * 1024;

/// `source.crate` (or the defaulting `name`) and `source.index`.
pub(crate) fn validate_source(crate_name: Option<&str>, index: Option<&str>, name: &str, errors: &mut Vec<String>) {
    match crate_name {
        Some(value) => {
            if let Err(e) = CrateName::try_from(value) {
                errors.push(format!("source.crate: {e}"));
            }
        }
        None => {
            if let Err(e) = CrateName::try_from(name) {
                errors.push(format!(
                    "name: '{name}' is the default source.crate and is not a valid crate name ({e}); set source.crate"
                ));
            }
        }
    }
    if let Some(index) = index {
        validate_index(index, errors);
    }
}

fn validate_index(index: &str, errors: &mut Vec<String>) {
    let parsed = match url::Url::parse(index) {
        Ok(parsed) => parsed,
        Err(e) => {
            errors.push(format!("source.index: '{index}' is not a valid URL: {e}"));
            return;
        }
    };
    if parsed.scheme() != "https" {
        errors.push(format!(
            "source.index: '{index}' must be an https URL (a 'sparse+' prefix or a git index is not supported)"
        ));
        return;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        errors.push(
            "source.index: must not embed credentials; set OCX_AUTH_<slug>_TOKEN in the environment instead"
                .to_string(),
        );
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        errors.push("source.index: must not carry a query or a fragment".to_string());
    }
}

fn refuse(errors: &mut Vec<String>, present: bool, field: &str, reason: &str) {
    if present {
        errors.push(format!("{field}: not supported for source.type 'cargo' ({reason})"));
    }
}

/// Every cargo-only rule that needs the whole spec.
pub(crate) fn validate_cargo_spec(spec: &MirrorSpec, spec_dir: &Path, errors: &mut Vec<String>) {
    refuse(
        errors,
        spec.assets.is_some(),
        "assets",
        "the mirror builds the binaries from the crate",
    );
    refuse(
        errors,
        spec.variants.is_some(),
        "variants",
        "a cargo spec builds one package per platform key",
    );
    refuse(
        errors,
        spec.asset_type.is_some(),
        "asset_type",
        "there is no downloaded archive to unpack",
    );
    refuse(
        errors,
        spec.wheels.is_some(),
        "wheels",
        "wheels belong to pylock/pypi sources",
    );
    refuse(
        errors,
        spec.wheel_scope != "pip-packages",
        "wheel_scope",
        "it names wheel repositories",
    );
    refuse(
        errors,
        spec.python.is_some(),
        "python",
        "it configures env-package sources",
    );
    refuse(
        errors,
        spec.verify.is_some(),
        "verify",
        "the index checksum is always required",
    );
    refuse(
        errors,
        spec.bin_scan.scans(),
        "bin_scan",
        "the built bins are known from the crate manifest",
    );
    refuse(
        errors,
        spec.sbom.as_ref().is_some_and(|sbom| sbom.assets.is_some()),
        "sbom.assets",
        "there are no upstream assets to select an SBOM from; use sbom.command or the generator",
    );
    refuse(
        errors,
        spec.build.as_ref().is_some_and(|build| build.command.is_some()),
        "build.command",
        "the build is cargo install",
    );

    if let Some(cargo) = &spec.cargo {
        cargo.validate(spec_dir, errors);
    }

    let Some(platforms) = spec.platforms.as_ref().filter(|p| !p.is_empty()) else {
        errors.push("platforms: required for source.type 'cargo' (one build per platform key)".to_string());
        return;
    };
    for (key, config) in platforms {
        if rust_target_triple(key).is_none() {
            errors.push(format!(
                "platforms: '{key}' has no Rust target triple (supported: linux/{{amd64,arm64}} \
                 with an optional +libc.glibc or +libc.musl, darwin/{{amd64,arm64}}, windows/{{amd64,arm64}})"
            ));
        } else if spec.libc_lint
            && let Ok(platform) = key.parse::<ocx_oci::Platform>()
            && platform.segments().first().is_some_and(|os| os == "linux")
            && libc_feature(&platform).is_none()
        {
            errors.push(format!(
                "platforms: '{key}' is a bare Linux key, so the cargo build links glibc and package creation \
                 would refuse it after the build; use '{key}+libc.glibc' or '{key}+libc.musl', or set libc_lint: false"
            ));
        }
        if config
            .tests
            .as_ref()
            .or(spec.tests.as_ref())
            .is_none_or(|t| t.is_empty())
        {
            errors.push(format!(
                "platforms.{key}.tests: a cargo spec needs a non-empty test list for every platform \
                 (set platforms.{key}.tests or a top-level tests:)"
            ));
        }
    }
}

impl CargoConfig {
    /// Append every `cargo:` problem to `errors`; `spec_dir` anchors `toolchain_file`.
    pub fn validate(&self, spec_dir: &Path, errors: &mut Vec<String>) {
        if let Some(channel) = &self.channel
            && let Err(e) = RustChannel::try_from(channel.as_str())
        {
            errors.push(format!("cargo.channel: {e}"));
        }
        match &self.toolchain_file {
            Some(_) if self.channel.is_some() => {
                errors.push("cargo.toolchain_file: mutually exclusive with cargo.channel; set exactly one".to_string())
            }
            Some(file) => validate_toolchain_file(file, spec_dir, errors),
            None => {}
        }
        for (position, feature) in self.features.iter().enumerate() {
            if let Err(e) = CargoFeature::try_from(feature.as_str()) {
                errors.push(format!("cargo.features[{position}]: {e}"));
            }
        }
        if let Some(bins) = &self.bins {
            if bins.is_empty() {
                errors.push("cargo.bins: must not be empty when present (omit it for every bin)".to_string());
            }
            let mut seen = HashSet::new();
            for (position, bin) in bins.iter().enumerate() {
                if let Err(e) = BinName::try_from(bin.as_str()) {
                    errors.push(format!("cargo.bins[{position}]: {e}"));
                }
                if !seen.insert(bin) {
                    errors.push(format!("cargo.bins: duplicate entry '{bin}'"));
                }
            }
        }
    }
}

/// The seven `cargo.toolchain_file` rules: inside the spec
/// directory, exists, valid TOML, `[toolchain] channel` present and on the
/// `RustChannel` grammar, no `[toolchain] path`. The seventh, mutual exclusion
/// with `channel`, is checked by the caller.
fn validate_toolchain_file(file: &str, spec_dir: &Path, errors: &mut Vec<String>) {
    let label = "cargo.toolchain_file";
    let relative = Path::new(file);
    if file.trim().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir))
    {
        errors.push(format!(
            "{label}: '{file}' must be a relative path inside the spec directory"
        ));
        return;
    }
    let dir = if spec_dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        spec_dir
    };
    let full = dir.join(relative);
    // Canonicalised on both sides so a symlink cannot step out of the directory.
    let (Ok(resolved), Ok(root)) = (full.canonicalize(), dir.canonicalize()) else {
        errors.push(format!("{label}: '{file}' does not exist in the spec directory"));
        return;
    };
    if !resolved.starts_with(&root) {
        errors.push(format!("{label}: '{file}' resolves outside the spec directory"));
        return;
    }
    let content = match std::fs::metadata(&resolved) {
        Ok(meta) if meta.is_file() && meta.len() <= TOOLCHAIN_FILE_MAX_BYTES => std::fs::read_to_string(&resolved),
        Ok(_) => {
            errors.push(format!("{label}: '{file}' must be a regular file of at most 1 MiB"));
            return;
        }
        Err(e) => Err(e),
    };
    let content = match content {
        Ok(content) => content,
        Err(e) => {
            errors.push(format!("{label}: '{file}' cannot be read as text: {e}"));
            return;
        }
    };
    if let Err(e) = parse_toolchain_toml(&content) {
        errors.push(format!("{label}: '{file}' {e}"));
    }
}

/// The `source.type` name of a non-cargo source, for the `cargo:` refusal.
pub(crate) fn refuse_cargo_block(source: &Source, errors: &mut Vec<String>) {
    if matches!(source, Source::Cargo { .. }) {
        return;
    }
    errors.push(format!(
        "cargo: only supported for source.type 'cargo' (source.type is '{}')",
        source.type_name()
    ));
}
