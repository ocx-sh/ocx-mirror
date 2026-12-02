// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! OCX dependency components for every CycloneDX SBOM the mirror attests.

use ocx_mirror_error::MirrorError;
use serde_json::{Value, json};

use super::minimal::oci_purl;
use super::{SbomDocument, SbomFormat};

/// One OCX dependency of the package, named by digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcxDependency {
    /// `registry/repository`.
    pub repository: String,
    /// `sha256:<hex>`.
    pub digest: String,
}

/// Add each dependency as a component plus a `dependencies` edge from the
/// package, unless a top-level component with that purl exists (then only the
/// edge is added, through that component's `bom-ref`). A document with no
/// dependencies comes back byte for byte.
///
/// The root ref is `metadata.component`'s `bom-ref`; when missing it is set to
/// the component's purl, else `ocx-mirror:package`. A document without
/// `metadata.component` gets the edge under that fixed ref, unattached.
/// Nested components are not searched. With a non-empty list the document is
/// re-serialized compactly; member order is preserved.
///
/// # Errors
///
/// [`MirrorError::SbomSpdxHasOcxDependencies`] for an SPDX document and at
/// least one dependency; [`MirrorError::SbomInvalid`] for unusable JSON.
pub fn merge_dependencies(document: SbomDocument, dependencies: &[OcxDependency]) -> Result<SbomDocument, MirrorError> {
    if dependencies.is_empty() {
        return Ok(document);
    }
    if document.format == SbomFormat::Spdx {
        return Err(MirrorError::SbomSpdxHasOcxDependencies(
            "the upstream sbom is SPDX and the package has OCX dependencies, which the mirror can only add to CycloneDX: \
             set sbom.command to produce a CycloneDX document instead"
                .into(),
        ));
    }
    let invalid = |reason: String| MirrorError::SbomInvalid(format!("sbom cannot take OCX dependencies: {reason}"));
    let mut value: Value = serde_json::from_slice(&document.bytes).map_err(|error| invalid(error.to_string()))?;
    let root = value
        .as_object_mut()
        .ok_or_else(|| invalid("not a JSON object".into()))?;

    let root_ref = match root
        .get_mut("metadata")
        .and_then(|m| m.get_mut("component"))
        .and_then(Value::as_object_mut)
    {
        Some(component) => match component.get("bom-ref").and_then(Value::as_str) {
            Some(existing) => existing.to_string(),
            None => {
                let bom_ref = component
                    .get("purl")
                    .and_then(Value::as_str)
                    .unwrap_or("ocx-mirror:package")
                    .to_string();
                component.insert("bom-ref".into(), json!(bom_ref));
                bom_ref
            }
        },
        None => "ocx-mirror:package".to_string(),
    };

    let mut sorted: Vec<(String, &OcxDependency)> = dependencies
        .iter()
        .map(|dep| (oci_purl(&dep.repository, Some(&dep.digest)), dep))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted.dedup_by(|a, b| a.0 == b.0);

    let components = root
        .entry("components")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("`components` is not an array".into()))?;
    let mut depends_on: Vec<String> = Vec::new();
    for (purl, dep) in sorted {
        let existing = components
            .iter()
            .find(|c| c.get("purl").and_then(Value::as_str) == Some(purl.as_str()));
        if let Some(existing) = existing {
            if let Some(bom_ref) = existing.get("bom-ref").and_then(Value::as_str) {
                depends_on.push(bom_ref.to_string());
            }
            continue;
        }
        components.push(json!({
            "type": "application",
            "bom-ref": purl,
            "name": dep.repository,
            "purl": purl,
        }));
        depends_on.push(purl);
    }

    let edges = root
        .entry("dependencies")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("`dependencies` is not an array".into()))?;
    let position = edges
        .iter()
        .position(|e| e.get("ref").and_then(Value::as_str) == Some(root_ref.as_str()));
    let edge = match position {
        Some(index) => &mut edges[index],
        None => {
            edges.push(json!({"ref": root_ref}));
            edges
                .last_mut()
                .ok_or_else(|| invalid("dependencies edge vanished".into()))?
        }
    };
    let list = edge
        .as_object_mut()
        .ok_or_else(|| invalid("a `dependencies` entry is not an object".into()))?
        .entry("dependsOn")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("`dependsOn` is not an array".into()))?;
    for bom_ref in depends_on {
        if !list.iter().any(|v| v.as_str() == Some(bom_ref.as_str())) {
            list.push(json!(bom_ref));
        }
    }

    let bytes = serde_json::to_vec(&value).map_err(|error| invalid(error.to_string()))?;
    Ok(SbomDocument {
        format: SbomFormat::CycloneDx,
        bytes,
    })
}

#[cfg(test)]
#[path = "dependencies/tests.rs"]
mod tests;
