// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The `sbom:` block of `mirror.yml` — opt-in SBOM production.
//!
//! Presence of the block selects SBOM production; `sbom: {}` selects the
//! minimal generator alone. Every SBOM is attested with the mirror's `sign:`
//! identity, so the block requires one.

use std::collections::{BTreeMap, HashMap};

use ocx_mirror_source::resolver::SbomAssetPatterns;
use ocx_oci::Platform;
use serde::Deserialize;

/// Default for [`SbomConfig::timeout_seconds`].
const DEFAULT_TIMEOUT_SECONDS: u64 = 600;
/// Accepted range for [`SbomConfig::timeout_seconds`].
const TIMEOUT_RANGE: std::ops::RangeInclusive<u64> = 1..=3600;

/// SBOM production settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SbomConfig {
    /// Where the upstream's own SBOM sits among the release assets.
    #[serde(default)]
    pub assets: Option<SbomAssets>,
    /// Argv of a generator run in the `sbom` job, verbatim (no shell).
    #[serde(default)]
    pub command: Option<Vec<String>>,
    /// Timeout of `command`, in seconds (1..=3600).
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
}

/// Regexes over a version's asset names that select the upstream SBOM.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SbomAssets {
    /// Patterns used for every platform without an entry in `platforms`.
    #[serde(default)]
    pub default: Vec<String>,
    /// Per-platform patterns; an entry replaces `default` for that platform.
    /// Keys stay strings so a bad one is reported under the `sbom:` prefix.
    #[serde(default)]
    pub platforms: BTreeMap<String, Vec<String>>,
}

fn default_timeout_seconds() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

impl SbomAssets {
    /// Compile the patterns for the resolver. Keys were checked by `validate`.
    pub fn compiled(&self) -> Result<SbomAssetPatterns, String> {
        let compile = |patterns: &[String]| -> Result<Vec<regex::Regex>, String> {
            patterns
                .iter()
                .map(|p| regex::Regex::new(p).map_err(|e| format!("sbom.assets: invalid regex '{p}': {e}")))
                .collect()
        };
        let mut platforms = HashMap::new();
        for (key, patterns) in &self.platforms {
            let platform = key
                .parse::<Platform>()
                .map_err(|_| format!("sbom.assets.platforms: '{key}' is not a supported platform"))?;
            platforms.insert(platform, compile(patterns)?);
        }
        Ok(SbomAssetPatterns {
            default: compile(&self.default)?,
            platforms,
        })
    }
}

impl SbomConfig {
    /// Append every `sbom:` problem to `errors`. `has_sign` is whether the spec
    /// carries a `sign:` block; `asset_patterns` are the patterns `assets:` uses.
    pub fn validate(&self, has_sign: bool, asset_patterns: &[String], errors: &mut Vec<String>) {
        if !has_sign {
            errors
                .push("sbom: needs a sign: block, because the mirror attests every SBOM with that signer".to_string());
        }
        if self.command.as_ref().is_some_and(Vec::is_empty) {
            errors.push("sbom.command: must be a non-empty list".to_string());
        }
        if self
            .command
            .as_ref()
            .and_then(|command| command.first())
            .is_some_and(|program| program.trim().is_empty())
        {
            errors.push("sbom.command: the first element, the program, must not be empty".to_string());
        }
        if !TIMEOUT_RANGE.contains(&self.timeout_seconds) {
            errors.push(format!(
                "sbom.timeout_seconds: {} is out of range (1..=3600)",
                self.timeout_seconds
            ));
        }
        let Some(assets) = &self.assets else { return };
        check_patterns("sbom.assets.default", &assets.default, asset_patterns, errors);
        for (key, patterns) in &assets.platforms {
            if key.parse::<Platform>().is_err() {
                errors.push(format!("sbom.assets.platforms: '{key}' is not a supported platform"));
            }
            check_patterns(
                &format!("sbom.assets.platforms.{key}"),
                patterns,
                asset_patterns,
                errors,
            );
        }
    }
}

fn check_patterns(label: &str, patterns: &[String], asset_patterns: &[String], errors: &mut Vec<String>) {
    for pattern in patterns {
        // Literal equality is the one overlap decidable at load; any other is a runtime ambiguity.
        if asset_patterns.contains(pattern) {
            errors.push(format!(
                "{label}: pattern '{pattern}' is also an assets: pattern, so it would select the package asset as the SBOM"
            ));
        }
        if let Err(e) = regex::Regex::new(pattern) {
            errors.push(format!("{label}: invalid regex '{pattern}': {e}"));
        }
    }
}

#[cfg(test)]
mod tests;
