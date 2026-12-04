// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The one read check every `plan.json` consumer runs before it downloads,
//! builds or calls a registry (adr_build_legs.md § Shared build-leg contract,
//! C3 § Evolution; adr_cargo_source_kind.md C3). A plan crosses a CI job
//! boundary, so each string that later reaches a path, URL or argv is
//! re-validated here with the same grammars the producer used.

use std::sync::LazyLock;

use ocx_mirror_source::cargo::{BinName, CargoFeature, CrateName, RustChannel};
use ocx_oci::Platform;
use regex::Regex;

use super::{PlanCargo, PlanReport, PlanVersionKind};
use crate::error::MirrorError;
use crate::spec::{BuildKind, MirrorSpec};

/// Tag-safe: becomes a path segment and a tag component downstream.
static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9A-Za-z][0-9A-Za-z._+-]{0,127}$").expect("the version grammar is a literal that compiles")
});

fn refuse<T>(msg: impl Into<String>) -> Result<T, MirrorError> {
    Err(MirrorError::PlanError(msg.into()))
}

/// Validates a parsed plan against the spec it will be consumed with; any
/// refusal is a `PlanError` (exit 65). Plans of older schema versions pass as
/// long as the spec needs nothing newer than they carry.
pub(crate) fn check_plan_for_consumer(plan: &PlanReport, spec: &MirrorSpec) -> Result<(), MirrorError> {
    let build_kind = spec.build_kind();

    // Platform keys of the legs and of an entry are `spec.platforms` keys. A
    // spec without `platforms:` offers no set to compare with, so the key must
    // at least parse. An env source's assets are keyed by its wheel keys
    // (`+libc.*` included), which are not `platforms:` keys: they must parse.
    let check_platform = |key: &str, at: &str| -> Result<(), MirrorError> {
        let ok = match &spec.platforms {
            Some(declared) => declared.contains_key(key),
            None => key.parse::<Platform>().is_ok(),
        };
        if ok {
            Ok(())
        } else {
            refuse(format!("{at}: platform '{key}' is not a platform of the spec"))
        }
    };
    let check_asset_platform = |key: &str, at: &str| -> Result<(), MirrorError> {
        if !spec.source.is_env() {
            return check_platform(key, at);
        }
        key.parse::<Platform>()
            .map(|_| ())
            .or_else(|_| refuse(format!("{at}: asset platform '{key}' does not parse")))
    };

    for key in plan.legs.keys() {
        check_platform(key, "legs")?;
    }
    for entry in &plan.versions {
        let at = format!("versions[{}]", entry.version);
        if !VERSION_RE.is_match(&entry.version) {
            return refuse(format!("{at}: version is not a valid tag component"));
        }
        for p in &entry.platforms {
            check_platform(p, &at)?;
        }
        for a in &entry.assets {
            check_asset_platform(&a.platform, &at)?;
        }
        if let Some(build) = &entry.build
            && let Some(other) = build.requires.iter().find(|r| *r != "toolchain")
        {
            return refuse(format!(
                "{at}: build.requires '{other}' is not understood by this ocx-mirror"
            ));
        }
        if let Some(cargo) = &entry.cargo {
            check_cargo(cargo).map_err(|e| MirrorError::PlanError(format!("{at}: cargo: {e}")))?;
        }
        if let Some(kind) = build_kind
            && !matches!(entry.kind, PlanVersionKind::MetadataDrift)
        {
            if entry.build.is_none() || (kind == BuildKind::Cargo && entry.cargo.is_none()) {
                return refuse(format!("{at}: regenerate: plan.json schema_version ≥ 5"));
            }
            // The build host of each platform is read from its leg.
            if let Some(p) = entry
                .platforms
                .iter()
                .find(|p| plan.legs.get(*p).is_none_or(|leg| leg.build.is_none()))
            {
                return refuse(format!(
                    "{at}: legs.{p}.build is missing: regenerate: plan.json schema_version ≥ 5"
                ));
            }
        }
    }
    Ok(())
}

fn check_cargo(c: &PlanCargo) -> Result<(), MirrorError> {
    let bad = |what: &str, e: &dyn std::fmt::Display| MirrorError::PlanError(format!("{what}: {e}"));
    CrateName::try_from(c.crate_name.as_str()).map_err(|e| bad("crate", &e))?;
    semver::Version::parse(&c.version).map_err(|e| bad("version", &e))?;
    RustChannel::try_from(c.channel.as_str()).map_err(|e| bad("channel", &e))?;
    for f in &c.features {
        CargoFeature::try_from(f.as_str()).map_err(|e| bad("features", &e))?;
    }
    for b in &c.bins {
        BinName::try_from(b.as_str()).map_err(|e| bad("bins", &e))?;
    }
    match url::Url::parse(&c.index) {
        Ok(u) if u.scheme() == "https" => Ok(()),
        _ => Err(bad("index", &format_args!("'{}' is not an https URL", c.index))),
    }
}
