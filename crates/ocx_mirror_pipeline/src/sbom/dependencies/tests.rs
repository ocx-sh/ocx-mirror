// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::*;
use crate::sbom::upstream::validate_document;
use serde_json::{Value, json};

fn dep(repository: &str, hex: &str) -> OcxDependency {
    OcxDependency {
        repository: repository.into(),
        digest: format!("sha256:{hex}"),
    }
}

fn cdx(value: &Value) -> SbomDocument {
    validate_document(serde_json::to_vec(value).unwrap(), "test").unwrap()
}

fn base() -> Value {
    json!({
        "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
        "metadata": {"component": {"type": "application", "bom-ref": "root", "name": "tool"}},
        "components": [{"type": "library", "bom-ref": "lib", "name": "lib"}],
    })
}

fn parse(document: &SbomDocument) -> Value {
    serde_json::from_slice(&document.bytes).unwrap()
}

#[test]
fn no_dependencies_returns_input_bytes() {
    let document = cdx(&base());
    assert_eq!(merge_dependencies(document.clone(), &[]).unwrap(), document);
}

#[test]
fn adds_component_and_edge() {
    let merged = merge_dependencies(cdx(&base()), &[dep("ghcr.io/ocx-sh/python", "ab")]).unwrap();
    let purl = "pkg:oci/python@sha256%3Aab?repository_url=ghcr.io/ocx-sh/python";
    let value = parse(&merged);
    assert_eq!(
        value["components"][1],
        json!({"type": "application", "bom-ref": purl, "name": "ghcr.io/ocx-sh/python", "purl": purl})
    );
    assert_eq!(value["dependencies"], json!([{"ref": "root", "dependsOn": [purl]}]));
    validate_document(merged.bytes, "merged").unwrap();
}

#[test]
fn existing_purl_is_not_duplicated_but_is_linked() {
    let purl = "pkg:oci/python@sha256%3Aab?repository_url=ghcr.io/ocx-sh/python";
    let mut document = base();
    document["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "application", "bom-ref": "py", "name": "python", "purl": purl}));
    let merged = merge_dependencies(cdx(&document), &[dep("ghcr.io/ocx-sh/python", "ab")]).unwrap();
    let value = parse(&merged);
    assert_eq!(value["components"].as_array().unwrap().len(), 2);
    assert_eq!(value["dependencies"], json!([{"ref": "root", "dependsOn": ["py"]}]));
}

#[test]
fn two_dependencies_are_sorted_and_existing_edges_extended() {
    let mut document = base();
    document["dependencies"] = json!([{"ref": "root", "dependsOn": ["lib"]}]);
    let merged = merge_dependencies(
        cdx(&document),
        &[dep("ghcr.io/z/zed", "02"), dep("ghcr.io/a/alpha", "01")],
    )
    .unwrap();
    let value = parse(&merged);
    let names: Vec<_> = value["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].clone())
        .collect();
    assert_eq!(names, [json!("lib"), json!("ghcr.io/a/alpha"), json!("ghcr.io/z/zed")]);
    let edge = &value["dependencies"][0];
    assert_eq!(value["dependencies"].as_array().unwrap().len(), 1);
    assert_eq!(edge["dependsOn"].as_array().unwrap().len(), 3);
    assert_eq!(edge["dependsOn"][0], json!("lib"));
}

#[test]
fn missing_root_bom_ref_is_set_from_purl() {
    let mut document = base();
    document["metadata"]["component"] = json!({"type": "application", "name": "tool", "purl": "pkg:oci/tool"});
    let merged = merge_dependencies(cdx(&document), &[dep("r/x", "01")]).unwrap();
    let value = parse(&merged);
    assert_eq!(value["metadata"]["component"]["bom-ref"], json!("pkg:oci/tool"));
    assert_eq!(value["dependencies"][0]["ref"], json!("pkg:oci/tool"));
}

#[test]
fn merge_is_deterministic_and_preserves_other_members() {
    let mut document = base();
    document["x-extra"] = json!({"k": 1});
    let once = merge_dependencies(cdx(&document), &[dep("r/x", "01")]).unwrap();
    assert_eq!(once, merge_dependencies(cdx(&document), &[dep("r/x", "01")]).unwrap());
    assert_eq!(parse(&once)["x-extra"], json!({"k": 1}));
}

fn spdx() -> SbomDocument {
    validate_document(br#"{"spdxVersion":"SPDX-2.3"}"#.to_vec(), "test").unwrap()
}

#[test]
fn spdx_with_dependencies_errors_naming_sbom_command() {
    let error = merge_dependencies(spdx(), &[dep("r/x", "01")]).unwrap_err();
    assert!(matches!(&error, MirrorError::SbomSpdxHasOcxDependencies(m) if m.contains("sbom.command")));
}

#[test]
fn spdx_without_dependencies_is_unchanged() {
    let document = spdx();
    assert_eq!(merge_dependencies(document.clone(), &[]).unwrap(), document);
}
