// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::*;
use crate::sbom::upstream::validate_document;

const TS: &str = "2026-01-02T03:04:05Z";
const DIGEST: &str = "sha256:aaaa";

fn tool() -> String {
    format!(
        r#"{{"type":"application","name":"ocx-mirror","version":"{}"}}"#,
        env!("CARGO_PKG_VERSION")
    )
}

fn asset(url: &str, sha: &str) -> MinimalAsset {
    MinimalAsset {
        url: url.into(),
        sha256: sha.into(),
    }
}

fn wheel(name: &str, version: &str) -> MinimalWheel {
    MinimalWheel {
        name: name.into(),
        version: version.into(),
        url: format!("https://files.example/{name}-{version}.whl"),
        sha256: "ff".into(),
    }
}

fn input() -> MinimalInput {
    MinimalInput {
        repository: "ghcr.io/ocx-sh/e2e/tool".into(),
        version: "1.2.3".into(),
        manifest_digest: Some(DIGEST.into()),
        build_timestamp: TS.into(),
        assets: vec![],
        wheels: vec![],
    }
}

fn text(document: &SbomDocument) -> String {
    String::from_utf8(document.bytes.clone()).unwrap()
}

#[test]
fn release_assets_golden() {
    let mut input = input();
    input.assets = vec![
        asset("https://example.com/dl/tool-b.tar.gz?x=1", "bb"),
        asset("https://example.com/dl/tool-a.tar.gz", "aa"),
    ];
    let expected = format!(
        concat!(
            r#"{{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"#,
            r#""metadata":{{"timestamp":"{ts}","tools":{{"components":[{tool}]}},"#,
            r#""component":{{"type":"application","bom-ref":"{purl}","name":"ghcr.io/ocx-sh/e2e/tool","version":"1.2.3","purl":"{purl}"}},"#,
            r#""properties":[{{"name":"ocx-mirror:sbom-source","value":"generated"}}]}},"#,
            r#""components":["#,
            r#"{{"type":"file","bom-ref":"file:https://example.com/dl/tool-a.tar.gz","name":"tool-a.tar.gz","hashes":[{{"alg":"SHA-256","content":"aa"}}],"externalReferences":[{{"type":"distribution","url":"https://example.com/dl/tool-a.tar.gz"}}]}},"#,
            r#"{{"type":"file","bom-ref":"file:https://example.com/dl/tool-b.tar.gz?x=1","name":"tool-b.tar.gz","hashes":[{{"alg":"SHA-256","content":"bb"}}],"externalReferences":[{{"type":"distribution","url":"https://example.com/dl/tool-b.tar.gz?x=1"}}]}}"#,
            r#"]}}"#
        ),
        ts = TS,
        tool = tool(),
        purl = "pkg:oci/tool@sha256%3Aaaaa?repository_url=ghcr.io/ocx-sh/e2e/tool",
    );
    assert_eq!(text(&generate_minimal(&input).unwrap()), expected);
}

#[test]
fn pypi_wheels_golden() {
    let mut input = input();
    input.manifest_digest = None;
    input.wheels = vec![wheel("Zeta_Pkg", "2.0"), wheel("alpha", "1.0+local")];
    let expected = format!(
        concat!(
            r#"{{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"#,
            r#""metadata":{{"timestamp":"{ts}","tools":{{"components":[{tool}]}},"#,
            r#""component":{{"type":"application","bom-ref":"{purl}","name":"ghcr.io/ocx-sh/e2e/tool","version":"1.2.3","purl":"{purl}"}},"#,
            r#""properties":[{{"name":"ocx-mirror:sbom-source","value":"generated"}}]}},"#,
            r#""components":["#,
            r#"{{"type":"library","bom-ref":"pkg:pypi/alpha@1.0%2Blocal","name":"alpha","version":"1.0+local","purl":"pkg:pypi/alpha@1.0%2Blocal","hashes":[{{"alg":"SHA-256","content":"ff"}}],"externalReferences":[{{"type":"distribution","url":"https://files.example/alpha-1.0+local.whl"}}]}},"#,
            r#"{{"type":"library","bom-ref":"pkg:pypi/zeta-pkg@2.0","name":"Zeta_Pkg","version":"2.0","purl":"pkg:pypi/zeta-pkg@2.0","hashes":[{{"alg":"SHA-256","content":"ff"}}],"externalReferences":[{{"type":"distribution","url":"https://files.example/Zeta_Pkg-2.0.whl"}}]}}"#,
            r#"]}}"#
        ),
        ts = TS,
        tool = tool(),
        purl = "pkg:oci/tool?repository_url=ghcr.io/ocx-sh/e2e/tool",
    );
    assert_eq!(text(&generate_minimal(&input).unwrap()), expected);
}

#[test]
fn two_runs_and_shuffled_input_are_byte_equal() {
    let mut a = input();
    a.assets = vec![asset("https://e/x1", "1"), asset("https://e/x2", "2")];
    a.wheels = vec![wheel("a", "1"), wheel("b", "2")];
    let mut b = a.clone();
    b.assets.reverse();
    b.wheels.reverse();
    let first = generate_minimal(&a).unwrap();
    assert_eq!(first, generate_minimal(&a).unwrap());
    assert_eq!(first, generate_minimal(&b).unwrap());
}

#[test]
fn digest_changes_only_the_purl() {
    let with = text(&generate_minimal(&input()).unwrap());
    let mut no_digest = input();
    no_digest.manifest_digest = None;
    let without = text(&generate_minimal(&no_digest).unwrap());
    assert!(with.contains("@sha256%3Aaaaa?repository_url="));
    assert!(!without.contains('@') || !without.contains("pkg:oci/tool@"));
    assert!(without.contains("pkg:oci/tool?repository_url=ghcr.io/ocx-sh/e2e/tool"));
}

#[test]
fn registry_port_is_encoded_in_repository_url() {
    assert_eq!(
        oci_purl("localhost:5000/a/tool", None),
        "pkg:oci/tool?repository_url=localhost%3A5000/a/tool"
    );
}

#[test]
fn output_passes_validate_document() {
    let mut input = input();
    input.assets = vec![asset("https://e/x", "1")];
    input.wheels = vec![wheel("a", "1")];
    let document = generate_minimal(&input).unwrap();
    let validated = validate_document(document.bytes.clone(), "generated").unwrap();
    assert_eq!(validated, document);
    assert_eq!(document.format, SbomFormat::CycloneDx);
}

#[test]
fn a_pypi_purl_name_folds_dots_and_separator_runs() {
    let mut input = input();
    input.wheels = vec![wheel("Foo.Bar__baz", "1.0")];
    let text = text(&generate_minimal(&input).unwrap());
    assert!(text.contains(r#""purl":"pkg:pypi/foo-bar-baz@1.0""#), "{text}");
    assert!(text.contains(r#""name":"Foo.Bar__baz""#), "{text}");
}
