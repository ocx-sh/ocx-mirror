// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `build.json` and the canonical build request digest (adr_build_legs.md L8,
//! adr_cargo_source_kind.md C5 step 8).

use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::{BuildKind, ToolchainConfig};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{BuildStep, CargoBuild, CommandBuild};

/// The record `prepare` writes beside a built bundle and `push` verifies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRecord {
    pub version: String,
    /// The full platform key.
    pub platform: String,
    pub kind: BuildKind,
    /// The bundle digest, 64 lowercase hex.
    pub sha256: String,
    /// [`request_digest`] of the build, 64 lowercase hex.
    pub request_sha256: String,
    /// The `rustc -V` line; cargo only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rustc: Option<String>,
    /// Digest of the leg-generated SBOM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sbom_sha256: Option<String>,
}

/// A `rustc -V` line is accepted when it starts `rustc `, is printable ASCII
/// only and is at most 200 characters.
pub fn is_valid_rustc_line(line: &str) -> bool {
    line.starts_with("rustc ") && line.len() <= 200 && line.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// The toolchain in a request: `groups` sorted, because the set is what counts.
#[derive(Serialize)]
struct ToolchainRequest<'a> {
    project: &'a str,
    groups: Vec<&'a str>,
}

fn toolchain_request(toolchain: Option<&ToolchainConfig>) -> Option<ToolchainRequest<'_>> {
    toolchain.map(|t| {
        let mut groups: Vec<&str> = t.groups.iter().map(String::as_str).collect();
        groups.sort_unstable();
        ToolchainRequest {
            project: &t.project,
            groups,
        }
    })
}

/// Field order is the wire contract: `serde_json` serialises a struct in
/// declaration order.
#[derive(Serialize)]
struct CargoRequest<'a> {
    kind: &'static str,
    #[serde(rename = "crate")]
    crate_name: &'a str,
    version: &'a str,
    digest: &'a str,
    channel: &'a str,
    features: Vec<&'a str>,
    no_default_features: bool,
    bins: Vec<&'a str>,
    target: &'a str,
    toolchain: Option<ToolchainRequest<'a>>,
}

#[derive(Serialize)]
struct CommandRequest<'a> {
    kind: &'static str,
    version: &'a str,
    digest: Option<&'a str>,
    /// Kept in order: argv order is part of its meaning.
    argv: &'a [String],
    toolchain: Option<ToolchainRequest<'a>>,
    platform: &'a str,
}

fn sorted<'a>(items: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut v: Vec<&str> = items.collect();
    v.sort_unstable();
    v
}

fn digest_of<T: Serialize>(request: &T) -> Result<String, MirrorError> {
    let json = serde_json::to_string(request)
        .map_err(|e| MirrorError::ExecutionFailed(vec![format!("cannot serialise the build request: {e}")]))?;
    Ok(hex::encode(Sha256::digest(json.as_bytes())))
}

/// `request_sha256` of a cargo build: sha256 of compact JSON with fields
/// `kind, crate, version, digest, channel, features, no_default_features, bins,
/// target, toolchain`; `features`, `bins` and the toolchain groups sorted; no
/// trailing newline. The channel origin and the build host are not part of it.
pub fn cargo_request_digest(build: &CargoBuild) -> Result<String, MirrorError> {
    digest_of(&CargoRequest {
        kind: "cargo",
        crate_name: build.crate_name.as_str(),
        version: &build.version,
        digest: &build.digest,
        channel: build.channel.as_str(),
        features: sorted(build.features.iter().map(|f| f.as_str())),
        no_default_features: build.no_default_features,
        bins: sorted(build.bins.iter().map(|b| b.as_str())),
        target: &build.triple,
        toolchain: toolchain_request(build.toolchain.as_ref()),
    })
}

/// `request_sha256` of a command build: fields `kind, version, digest, argv,
/// toolchain, platform`. `argv` keeps its order. The build host is not part of it.
pub fn command_request_digest(build: &CommandBuild) -> Result<String, MirrorError> {
    digest_of(&CommandRequest {
        kind: "command",
        version: &build.version,
        digest: build.digest.as_deref(),
        argv: &build.argv,
        toolchain: toolchain_request(build.toolchain.as_ref()),
        platform: &build.platform,
    })
}

/// The one function both `prepare` and `push` call.
pub fn request_digest(step: &BuildStep) -> Result<String, MirrorError> {
    match step {
        BuildStep::Cargo(build) => cargo_request_digest(build),
        BuildStep::Command(build) => command_request_digest(build),
    }
}

#[cfg(test)]
#[path = "record/tests.rs"]
mod tests;
