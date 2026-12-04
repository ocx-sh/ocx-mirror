// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The child-environment scrub shared by every build kind (`adr_build_legs.md`,
//! "Shared parts of C5"). Hygiene, not a boundary.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};

use ocx_env::SecretReference;

/// Set `name` in `env`, replacing any entry of that name (case-insensitively).
pub(crate) fn set_var(env: &mut Vec<(OsString, OsString)>, name: &str, value: OsString) {
    env.retain(|(k, _)| !env_name_eq(k, name));
    env.push((name.into(), value));
}

/// Windows environment names are case-insensitive.
fn env_name_eq(key: &OsStr, name: &str) -> bool {
    key.to_string_lossy().eq_ignore_ascii_case(name)
}

pub(crate) fn get_var<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsString> {
    env.iter().find(|(k, _)| env_name_eq(k, name)).map(|(_, v)| v)
}

/// Which exceptions apply to the scrub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrubProfile {
    /// No exception: rustup, rustc, `cargo install`, `cargo cyclonedx` and a command build.
    Strict,
    /// `cargo fetch` keeps `CARGO_REGISTRIES_<NAME>_TOKEN` and
    /// `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER`.
    CargoFetch,
}

/// Remove credential variables from `env`: the exact names, the `OCX_AUTH_*` and
/// `COSIGN_*` prefixes, `*_TOKEN` / `*_PASSWORD` / `*_PASSWD` / `*_SECRET` / `*_KEY` / `*_CREDENTIALS`,
/// `ocx_env::credential_keys()`, every name in `sign_env_names` (the spec's
/// `sign:` `env://` refs) and every variable an `OCX_AUTH_*` value names through
/// an `env://` reference. Cross-build variables (`CC_<triple>`,
/// `CARGO_TARGET_<TRIPLE>_LINKER`, ...) survive.
pub fn scrub_env(
    env: Vec<(OsString, OsString)>,
    sign_env_names: &BTreeSet<String>,
    profile: ScrubProfile,
) -> Vec<(OsString, OsString)> {
    // Names are compared upper-cased: Windows environment names are case-insensitive.
    let mut named: BTreeSet<String> = sign_env_names.iter().map(|n| n.to_ascii_uppercase()).collect();
    named.extend(ocx_env::credential_keys().map(str::to_ascii_uppercase));
    for (name, value) in &env {
        if !name.to_string_lossy().to_ascii_uppercase().starts_with("OCX_AUTH_") {
            continue;
        }
        if let SecretReference::Env(target) = SecretReference::parse(&value.to_string_lossy()) {
            named.insert(target.to_ascii_uppercase());
        }
    }
    env.into_iter()
        .filter(|(name, _)| !is_scrubbed(&name.to_string_lossy().to_ascii_uppercase(), &named, profile))
        .collect()
}

fn is_scrubbed(upper: &str, named: &BTreeSet<String>, profile: ScrubProfile) -> bool {
    if EXACT.contains(&upper) || named.contains(upper) || PREFIXES.iter().any(|p| upper.starts_with(p)) {
        return true;
    }
    if is_cargo_registry_credential(upper) {
        return profile != ScrubProfile::CargoFetch;
    }
    SUFFIXES.iter().any(|s| upper.ends_with(s))
}

/// `CARGO_REGISTRIES_<NAME>_TOKEN` and `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER`.
fn is_cargo_registry_credential(upper: &str) -> bool {
    upper.strip_prefix("CARGO_REGISTRIES_").is_some_and(|rest| {
        rest.strip_suffix("_TOKEN")
            .or_else(|| rest.strip_suffix("_CREDENTIAL_PROVIDER"))
            .is_some_and(|name| !name.is_empty())
    })
}

const EXACT: &[&str] = &[
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "ACTIONS_RUNTIME_TOKEN",
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "ACTIONS_ID_TOKEN_REQUEST_URL",
    "GITHUB_ENV",
    "GITHUB_PATH",
    "GITHUB_OUTPUT",
    "GITHUB_STATE",
    "CI_JOB_TOKEN",
    "CI_JOB_JWT",
    "CI_JOB_JWT_V2",
    "CI_REGISTRY_PASSWORD",
    "CI_DEPLOY_PASSWORD",
    "CI_REPOSITORY_URL",
    "OCX_ANNOUNCE_TOKEN",
    "OCX_MIRROR_DISCORD_HOOK",
    "CARGO_REGISTRY_TOKEN",
    "SIGSTORE_ID_TOKEN",
    "AWS_SECRET_ACCESS_KEY",
    "DOCKER_AUTH_CONFIG",
    "NETRC",
];
const PREFIXES: &[&str] = &["OCX_AUTH_", "COSIGN_"];
const SUFFIXES: [&str; 6] = ["_TOKEN", "_PASSWORD", "_PASSWD", "_SECRET", "_KEY", "_CREDENTIALS"];

#[cfg(test)]
#[path = "scrub/tests.rs"]
mod tests;
