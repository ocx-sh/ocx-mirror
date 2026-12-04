// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Validation of the `build:` block and `platforms.<p>.build` overrides
//! (`adr_build_legs.md` BC1, L2, L3, L4, L13).
//!
//! The cargo-only rules live in `cargo_config`; this module owns what every
//! build kind shares, plus the command-kind rules of "With a build".

use std::ops::RangeInclusive;

use crate::validate::validate_toolchain;
use crate::{AssetType, BuildKind, MirrorSpec, Source};

/// Accepted `build.timeout_seconds`: one minute to six hours.
const TIMEOUT_RANGE: RangeInclusive<u64> = 60..=21600;

/// One level of the build surface (top-level or a platform override).
struct Level<'a> {
    label: String,
    command: Option<&'a [String]>,
    runner: Option<&'a [String]>,
    toolchain: Option<&'a crate::ToolchainConfig>,
}

impl Level<'_> {
    fn validate(&self, errors: &mut Vec<String>) {
        let label = &self.label;
        if let Some(command) = self.command {
            if command.is_empty() {
                errors.push(format!("{label}.command: must be a non-empty list"));
            } else if command[0].trim().is_empty() {
                errors.push(format!(
                    "{label}.command: the first element, the program, must not be empty"
                ));
            }
        }
        if let Some(runner) = self.runner
            && (runner.is_empty() || runner.iter().any(|l| l.trim().is_empty()))
        {
            errors.push(format!("{label}.runner: labels must be non-empty"));
        }
        if let Some(toolchain) = self.toolchain {
            validate_toolchain(&format!("{label}.toolchain"), toolchain, errors);
        }
    }
}

/// Append every `build:` problem of `spec` to `errors`.
pub(crate) fn validate_build(spec: &MirrorSpec, errors: &mut Vec<String>) {
    let mut platform_keys: Vec<&String> = spec.platforms.iter().flat_map(|m| m.keys()).collect();
    platform_keys.sort();

    let mut levels = Vec::new();
    if let Some(build) = &spec.build {
        if !TIMEOUT_RANGE.contains(&build.timeout_seconds) {
            errors.push(format!(
                "build.timeout_seconds: {} is out of range (60..=21600)",
                build.timeout_seconds
            ));
        }
        levels.push(Level {
            label: "build".to_string(),
            command: build.command.as_deref(),
            runner: build.runner.as_deref(),
            toolchain: build.toolchain.as_ref(),
        });
    }
    for key in &platform_keys {
        if let Some(build) = spec
            .platforms
            .as_ref()
            .and_then(|m| m.get(*key))
            .and_then(|p| p.build.as_ref())
        {
            levels.push(Level {
                label: format!("platforms.{key}.build"),
                command: build.command.as_deref(),
                runner: build.runner.as_deref(),
                toolchain: build.toolchain.as_ref(),
            });
        }
    }
    for level in &levels {
        level.validate(errors);
    }

    let source = spec.source.type_name();
    match spec.source {
        Source::Cargo { .. } => {
            // The top-level refusal is `cargo_config`'s; the overrides are ours.
            for level in levels.iter().filter(|l| l.label != "build" && l.command.is_some()) {
                errors.push(format!(
                    "{}.command: not supported for source.type 'cargo' (the build is cargo install)",
                    level.label
                ));
            }
            return;
        }
        Source::Pylock { .. } | Source::Pypi { .. } => {
            for level in &levels {
                errors.push(format!(
                    "{}: not supported for source.type '{source}' (an env package is composed from the lock, not built)",
                    level.label
                ));
            }
            return;
        }
        _ => {}
    }

    if spec.build_kind() != Some(BuildKind::Command) {
        if !levels.is_empty() {
            errors.push(
                "build.command: required for a build on an archive source (a build: block with no \
                 effective command on any platform is not a build)"
                    .to_string(),
            );
        }
        return;
    }
    if spec.variants.is_some() {
        errors.push("variants: not supported with a build (a build produces one package per platform key)".to_string());
    }
    if spec.sbom.as_ref().is_some_and(|sbom| sbom.assets.is_some()) {
        errors.push("sbom.assets: not supported with a build; use sbom.command or the generator".to_string());
    }
    let Some(platforms) = spec.platforms.as_ref().filter(|p| !p.is_empty()) else {
        errors.push("platforms: required with a build (one build per platform key)".to_string());
        return;
    };
    for (key, config) in platforms {
        if spec.effective_build_command(key).is_none() {
            errors.push(format!(
                "platforms.{key}.build.command: required (set it or a top-level build.command; every platform key of a command build needs a command)"
            ));
        }
        if config
            .tests
            .as_ref()
            .or(spec.tests.as_ref())
            .is_none_or(|t| t.is_empty())
        {
            errors.push(format!(
                "platforms.{key}.tests: a build needs a non-empty test list for every platform \
                 (set platforms.{key}.tests or a top-level tests:)"
            ));
        }
        if let Some(asset_type) = &spec.asset_type
            && matches!(asset_type.resolve(key), AssetType::Binary { .. })
        {
            errors.push(format!(
                "asset_type: a command build needs type 'archive' (platform '{key}' resolves to 'binary')"
            ));
        }
    }
}
