// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The minimal SBOM generator: CycloneDX 1.6, deterministic.

use ocx_mirror_error::MirrorError;
use serde_json::{Value, json};

use super::{SbomDocument, SbomFormat};

/// One upstream asset used for a platform (release-asset sources).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimalAsset {
    pub url: String,
    pub sha256: String,
}

/// One wheel of the resolved lock (PyPI sources).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimalWheel {
    pub name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
}

/// Everything the generator reads; it touches no network or disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimalInput {
    /// Target repository, e.g. `ghcr.io/ocx-sh/e2e-mirror/tool`.
    pub repository: String,
    pub version: String,
    /// The target manifest digest when known (backfill), else the purl has no `@digest`.
    pub manifest_digest: Option<String>,
    /// The build timestamp the push already records (`metadata.timestamp`).
    pub build_timestamp: String,
    pub assets: Vec<MinimalAsset>,
    pub wheels: Vec<MinimalWheel>,
}

/// Generate the document. Two runs over equal input are byte-equal.
///
/// Components are sorted, keys keep insertion order (`serde_json` runs with
/// `preserve_order`), and no `serialNumber` is written: CycloneDX does not
/// require one and a random UUID would break byte equality.
///
/// # Errors
///
/// [`MirrorError::SbomInvalid`] when the document cannot be serialized.
pub fn generate_minimal(input: &MinimalInput) -> Result<SbomDocument, MirrorError> {
    let purl = oci_purl(&input.repository, input.manifest_digest.as_deref());

    let mut components: Vec<(String, Value)> = Vec::new();
    for asset in &input.assets {
        let bom_ref = format!("file:{}", asset.url);
        components.push((
            bom_ref.clone(),
            json!({
                "type": "file",
                "bom-ref": bom_ref,
                "name": asset_name(&asset.url),
                "hashes": [{"alg": "SHA-256", "content": asset.sha256}],
                "externalReferences": [{"type": "distribution", "url": asset.url}],
            }),
        ));
    }
    for wheel in &input.wheels {
        let wheel_purl = format!(
            "pkg:pypi/{}@{}",
            percent_encode(&ocx_python::naming::normalize_package_name(&wheel.name), false),
            percent_encode(&wheel.version, false)
        );
        components.push((
            wheel_purl.clone(),
            json!({
                "type": "library",
                "bom-ref": wheel_purl,
                "name": wheel.name,
                "version": wheel.version,
                "purl": wheel_purl,
                "hashes": [{"alg": "SHA-256", "content": wheel.sha256}],
                "externalReferences": [{"type": "distribution", "url": wheel.url}],
            }),
        ));
    }
    components.sort_by(|a, b| a.0.cmp(&b.0));
    let components: Vec<Value> = components.into_iter().map(|(_, value)| value).collect();

    let document = json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {
            "timestamp": input.build_timestamp,
            "tools": {"components": [{
                "type": "application",
                "name": "ocx-mirror",
                "version": env!("CARGO_PKG_VERSION"),
            }]},
            "component": {
                "type": "application",
                "bom-ref": purl,
                "name": input.repository,
                "version": input.version,
                "purl": purl,
            },
            "properties": [{"name": "ocx-mirror:sbom-source", "value": "generated"}],
        },
        "components": components,
    });
    let bytes = serde_json::to_vec(&document)
        .map_err(|error| MirrorError::SbomInvalid(format!("generated sbom is not serializable: {error}")))?;
    Ok(SbomDocument {
        format: SbomFormat::CycloneDx,
        bytes,
    })
}

/// `pkg:oci/<last repository segment>[@<digest>]?repository_url=<repository>`.
///
/// Follows the purl spec's oci example: `:` in the digest becomes `%3A`, and
/// the `repository_url` value is percent-encoded except `/` (so a registry
/// port reads `localhost%3A5000/x`).
pub(super) fn oci_purl(repository: &str, digest: Option<&str>) -> String {
    let name = repository.rsplit('/').next().unwrap_or(repository);
    let mut purl = format!("pkg:oci/{}", percent_encode(name, false));
    if let Some(digest) = digest {
        purl.push('@');
        purl.push_str(&percent_encode(digest, false));
    }
    purl.push_str("?repository_url=");
    purl.push_str(&percent_encode(repository, true));
    purl
}

fn percent_encode(value: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The last path segment of the asset URL. Not percent-decoded.
fn asset_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().unwrap_or(path).to_string()
}

#[cfg(test)]
#[path = "minimal/tests.rs"]
mod tests;
