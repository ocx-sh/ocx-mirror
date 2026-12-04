// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use ocx_mirror_spec::{KeylessConfig, Ref, SignConfig};

use super::*;
use crate::ocx_cli::sign::resolve_sign;
use crate::sbom::dependencies::OcxDependency;

#[test]
fn selection_order_is_upstream_then_command_then_generated() {
    let pick = |upstream, command| select_source(Available { upstream, command });
    assert_eq!(pick(true, true), SbomSource::Upstream);
    assert_eq!(pick(true, false), SbomSource::Upstream);
    assert_eq!(pick(false, true), SbomSource::Command);
    assert_eq!(pick(false, false), SbomSource::Generated);
}

#[test]
fn source_serializes_lowercase() {
    let json = |source| serde_json::to_string(&source).expect("serializes");
    assert_eq!(json(SbomSource::Upstream), "\"upstream\"");
    assert_eq!(json(SbomSource::Command), "\"command\"");
    assert_eq!(json(SbomSource::Generated), "\"generated\"");
}

const TARGET: &str = "ghcr.io/o/r/tool:1.0.0";
const SECRET: &str = "sentinel-not-a-secret";

fn config(yaml: &str) -> SbomConfig {
    serde_yaml_ng::from_str(yaml).expect("fixture sbom block parses")
}

fn cdx(extra_properties: &[(&str, &str)]) -> Vec<u8> {
    let properties: Vec<Value> = extra_properties
        .iter()
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect();
    serde_json::to_vec(&json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {"properties": properties},
    }))
    .expect("serializes")
}

fn spdx() -> Vec<u8> {
    serde_json::to_vec(&json!({"spdxVersion": "SPDX-2.3"})).expect("serializes")
}

fn sbom_path(root: &Path, version: &str, platform: &str) -> PathBuf {
    let platform: Platform = platform.parse().expect("fixture platform");
    root.join(sbom_relative_path(version, &platform).expect("legal version"))
}

fn put(root: &Path, bytes: &[u8]) -> PathBuf {
    let path = sbom_path(root, "1.0.0", "linux/amd64");
    std::fs::create_dir_all(path.parent().expect("has a parent")).expect("mkdir");
    std::fs::write(&path, bytes).expect("write");
    path
}

fn request<'a>(config: Option<&'a SbomConfig>, root: Option<&Path>) -> AttachRequest<'a> {
    let mut request = AttachRequest::new(config, None, TARGET, "1.0.0", "linux/amd64");
    request.sbom_dir = root.map(Path::to_path_buf);
    request.build_timestamp = Some("2026-01-02T03:04:05Z".into());
    request
}

/// A fetch seam that fails the test when called.
async fn no_fetch(_: String, _: Option<String>) -> Result<SbomDocument, MirrorError> {
    panic!("the upstream must not be fetched here");
}

fn properties(document: &SbomDocument) -> Vec<(String, String)> {
    let value: Value = serde_json::from_slice(&document.bytes).expect("json");
    value["metadata"]["properties"]
        .as_array()
        .expect("properties array")
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap().to_string(),
                p["value"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_spec_without_sbom_attaches_nothing_and_touches_no_file() {
    let dir = tempfile::tempdir().expect("dir");
    // A planted link would fail the read if anything looked at it.
    let path = sbom_path(dir.path(), "1.0.0", "linux/amd64");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/nonexistent", &path).unwrap();
    let mut req = request(None, Some(dir.path()));
    req.sbom = Some(SbomRef::Url("http://127.0.0.1:1/never".into()));
    assert_eq!(prepare_with(&req, no_fetch).await.expect("no error"), None);
    assert_eq!(attach_sbom(&req).await.expect("no error"), None);
}

#[tokio::test]
async fn upstream_wins_over_a_present_sbom_dir_file_and_is_attested_byte_for_byte() {
    let dir = tempfile::tempdir().expect("dir");
    put(dir.path(), &cdx(&[("ocx-mirror:sbom-source", "command")]));
    let cfg = config("command: [gen]");
    let mut req = request(Some(&cfg), Some(dir.path()));
    req.sbom = Some(SbomRef::Verified {
        url: "https://example.com/up.cdx.json".into(),
        sha256: "abc".into(),
    });
    let upstream = cdx(&[("ocx-mirror:keep", "untouched")]);
    let calls = AtomicUsize::new(0);
    let prepared = prepare_with(&req, |url, sha| {
        calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(url, "https://example.com/up.cdx.json");
        assert_eq!(sha.as_deref(), Some("abc"));
        let bytes = upstream.clone();
        async move { validate_document(bytes, "upstream") }
    })
    .await
    .expect("prepared")
    .expect("some");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(prepared.source, SbomSource::Upstream);
    assert_eq!(
        prepared.document.bytes, upstream,
        "no property rewrite for an upstream document"
    );
}

#[tokio::test]
async fn a_leg_document_needs_no_command_and_no_sbom_dir_and_is_stamped_like_one() {
    let cfg = config("{}");
    let mut req = request(Some(&cfg), None);
    req.leg_document = Some(cdx(&[("ocx-mirror:sbom-source", "upstream"), ("keep", "me")]));
    let prepared = prepare_with(&req, no_fetch).await.expect("prepared").expect("some");
    assert_eq!(prepared.source, SbomSource::Command);
    assert_eq!(
        properties(&prepared.document),
        vec![
            ("keep".to_string(), "me".to_string()),
            ("ocx-mirror:sbom-source".to_string(), "command".to_string()),
        ]
    );
}

#[tokio::test]
async fn a_non_cyclonedx_leg_document_is_refused_naming_the_build() {
    let cfg = config("{}");
    let mut req = request(Some(&cfg), None);
    req.leg_document = Some(spdx());
    let error = prepare_with(&req, no_fetch).await.expect_err("refused");
    assert!(matches!(error, MirrorError::SbomInvalid(_)), "{error:?}");
    assert!(error.to_string().contains("written by the build"), "{error}");
}

#[tokio::test]
async fn upstream_wins_over_a_leg_document() {
    let cfg = config("{}");
    let mut req = request(Some(&cfg), None);
    req.leg_document = Some(cdx(&[]));
    req.sbom = Some(SbomRef::Verified {
        url: "https://example.com/up.cdx.json".into(),
        sha256: "abc".into(),
    });
    let upstream = cdx(&[]);
    let prepared = prepare_with(&req, |_, _| {
        let bytes = upstream.clone();
        async move { validate_document(bytes, "upstream") }
    })
    .await
    .expect("prepared")
    .expect("some");
    assert_eq!(prepared.source, SbomSource::Upstream);
}

#[tokio::test]
async fn the_sbom_dir_file_loses_every_mirror_property_and_gets_the_push_owned_source() {
    let dir = tempfile::tempdir().expect("dir");
    put(
        dir.path(),
        &cdx(&[
            ("ocx-mirror:sbom-source", "upstream"),
            ("ocx-mirror:other", "x"),
            ("keep", "me"),
        ]),
    );
    let cfg = config("command: [gen]");
    let prepared = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect("prepared")
        .expect("some");
    assert_eq!(prepared.source, SbomSource::Command);
    assert_eq!(prepared.document.format, SbomFormat::CycloneDx);
    assert_eq!(
        properties(&prepared.document),
        vec![
            ("keep".to_string(), "me".to_string()),
            ("ocx-mirror:sbom-source".to_string(), "command".to_string()),
        ]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_sbom_dir_file_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let elsewhere = dir.path().join("elsewhere.json");
    std::fs::write(&elsewhere, cdx(&[])).unwrap();
    let path = sbom_path(dir.path(), "1.0.0", "linux/amd64");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    let cfg = config("command: [gen]");
    let error = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect_err("refused");
    assert!(matches!(error, MirrorError::SbomInvalid(_)), "{error}");
    assert!(error.to_string().contains("not a regular file"), "{error}");
}

#[tokio::test]
async fn a_directory_in_place_of_the_file_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let path = sbom_path(dir.path(), "1.0.0", "linux/amd64");
    std::fs::create_dir_all(&path).unwrap();
    let cfg = config("command: [gen]");
    let error = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect_err("refused");
    assert!(matches!(error, MirrorError::SbomInvalid(_)), "{error}");
}

#[tokio::test]
async fn an_oversize_sbom_dir_file_is_refused_before_it_is_parsed() {
    let dir = tempfile::tempdir().expect("dir");
    // Not JSON: a parse attempt would report SbomInvalid, so SbomTooLarge proves the cap came first.
    put(dir.path(), &vec![b'x'; MAX_SBOM_BYTES + 1]);
    let cfg = config("command: [gen]");
    let error = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect_err("refused");
    assert!(matches!(error, MirrorError::SbomTooLarge(_)), "{error}");
}

#[tokio::test]
async fn a_non_cyclonedx_sbom_dir_file_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    put(dir.path(), &spdx());
    let cfg = config("command: [gen]");
    let error = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect_err("refused");
    assert!(matches!(error, MirrorError::SbomInvalid(_)), "{error}");
    assert!(error.to_string().contains("CycloneDX"), "{error}");
}

#[tokio::test]
async fn a_command_spec_with_no_file_fails_65_naming_the_platform() {
    let dir = tempfile::tempdir().expect("dir");
    let cfg = config("command: [gen]");
    let error = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect_err("fails");
    assert!(matches!(error, MirrorError::SbomCommandFailed(_)), "{error}");
    assert_eq!(error.kind_exit_code() as i32, 65);
    let message = error.to_string();
    assert!(message.contains("wrote no document") && message.contains("1.0.0") && message.contains("linux/amd64"));
}

#[tokio::test]
async fn a_command_spec_with_no_sbom_dir_fails_65_instead_of_falling_to_minimal() {
    let cfg = config("command: [gen]");
    let error = prepare_with(&request(Some(&cfg), None), no_fetch)
        .await
        .expect_err("fails");
    assert!(matches!(error, MirrorError::SbomCommandFailed(_)), "{error}");
    assert!(error.to_string().contains("--sbom-dir"), "{error}");
}

#[tokio::test]
async fn neither_upstream_nor_command_generates_the_minimal_document() {
    let cfg = config("{}");
    let mut req = request(Some(&cfg), None);
    req.assets = vec![MinimalAsset {
        url: "https://example.com/tool-1.0.0.tar.gz".into(),
        sha256: "ab".repeat(32),
    }];
    let prepared = prepare_with(&req, no_fetch).await.expect("prepared").expect("some");
    assert_eq!(prepared.source, SbomSource::Generated);
    let value: Value = serde_json::from_slice(&prepared.document.bytes).unwrap();
    assert_eq!(value["metadata"]["timestamp"], "2026-01-02T03:04:05Z");
    assert_eq!(value["metadata"]["component"]["name"], "ghcr.io/o/r/tool");
    assert_eq!(value["components"][0]["hashes"][0]["content"], "ab".repeat(32));
}

#[tokio::test]
async fn an_sbom_dir_file_is_ignored_when_the_spec_names_no_command() {
    let dir = tempfile::tempdir().expect("dir");
    put(dir.path(), &cdx(&[("planted", "yes")]));
    let cfg = config("{}");
    let prepared = prepare_with(&request(Some(&cfg), Some(dir.path())), no_fetch)
        .await
        .expect("prepared")
        .expect("some");
    assert_eq!(prepared.source, SbomSource::Generated);
}

fn dependency() -> OcxDependency {
    OcxDependency {
        repository: "ghcr.io/ocx-sh/python".into(),
        digest: format!("sha256:{}", "cd".repeat(32)),
    }
}

#[tokio::test]
async fn an_upstream_spdx_document_with_ocx_dependencies_fails_65_naming_the_fix() {
    let cfg = config("{}");
    let mut req = request(Some(&cfg), None);
    req.sbom = Some(SbomRef::Url("https://example.com/up.spdx.json".into()));
    req.dependencies = vec![dependency()];
    let error = prepare_with(&req, |_, _| async { validate_document(spdx(), "upstream") })
        .await
        .expect_err("fails");
    assert!(matches!(error, MirrorError::SbomSpdxHasOcxDependencies(_)), "{error}");
    assert!(error.to_string().contains("sbom.command"), "{error}");
}

#[tokio::test]
async fn dependencies_are_merged_into_a_command_document_after_the_property_rewrite() {
    let dir = tempfile::tempdir().expect("dir");
    put(dir.path(), &cdx(&[("ocx-mirror:sbom-source", "upstream")]));
    let cfg = config("command: [gen]");
    let mut req = request(Some(&cfg), Some(dir.path()));
    req.dependencies = vec![dependency()];
    let prepared = prepare_with(&req, no_fetch).await.expect("prepared").expect("some");
    let text = String::from_utf8(prepared.document.bytes.clone()).unwrap();
    assert!(text.contains("pkg:oci/python@sha256%3A"), "{text}");
    assert_eq!(
        properties(&prepared.document),
        vec![("ocx-mirror:sbom-source".to_string(), "command".to_string())]
    );
}

fn keyless() -> ResolvedSign {
    let env: BTreeMap<&str, &str> = [("TOK", SECRET)].into();
    resolve_sign(
        &SignConfig {
            keyless: Some(KeylessConfig {
                fulcio: None,
                rekor: None,
                identity_token: Some(Ref::Env("TOK".into())),
            }),
            key: None,
        },
        &|name| env.get(name).map(OsString::from),
        &|_| Err(std::io::Error::other("no files")),
    )
    .expect("fixture resolves")
}

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

#[test]
fn spdx_goes_through_attest_with_the_platform_and_spdx_type_and_no_secret_in_argv() {
    let args = strings(&platform_attest_args(
        TARGET,
        "linux/amd64",
        Path::new("/tmp/sbom.json"),
        PredicateKind::Spdx,
        &keyless(),
    ));
    let at = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("{flag} in {args:?}"))
    };
    assert_eq!(args[at("--type") + 1], "spdx");
    assert_eq!(args[at("-p") + 1], "linux/amd64");
    assert_eq!(args[at("--predicate") + 1], "/tmp/sbom.json");
    assert_eq!(args.last().map(String::as_str), Some(TARGET));
    assert!(at("package") < at("attest") && at("attest") < at("-p"), "{args:?}");
    assert!(args.iter().all(|a| !a.contains(SECRET)), "{args:?}");
}

#[test]
fn a_staged_document_is_readable_by_a_child_and_removed_on_drop() {
    let document = SbomDocument {
        format: SbomFormat::CycloneDx,
        bytes: cdx(&[]),
    };
    let file = stage_document(&document).expect("staged");
    let path = file.path().to_path_buf();
    assert_eq!(std::fs::read(&path).unwrap(), document.bytes);
    drop(file);
    assert!(!path.exists());
}

#[tokio::test]
async fn attesting_without_a_signer_fails_65_before_any_child_runs() {
    let prepared = PreparedSbom {
        document: SbomDocument {
            format: SbomFormat::Spdx,
            bytes: spdx(),
        },
        source: SbomSource::Upstream,
    };
    let cfg = config("{}");
    let error = attest_prepared(&request(Some(&cfg), None), &prepared)
        .await
        .expect_err("no signer");
    assert!(matches!(error, MirrorError::SbomInvalid(_)), "{error}");
}

fn staged(format: SbomFormat, bytes: Vec<u8>) -> StagedSbom {
    StagedSbom::stage(PreparedSbom {
        document: SbomDocument { format, bytes },
        source: SbomSource::Generated,
    })
    .expect("staged")
}

#[test]
fn only_a_cyclonedx_document_is_staged_for_the_push_flag() {
    let cyclone = staged(SbomFormat::CycloneDx, cdx(&[]));
    let path = cyclone.push_path().expect("cyclonedx rides --sbom");
    assert_eq!(std::fs::read(path).unwrap(), cdx(&[]));
    assert!(
        staged(SbomFormat::Spdx, spdx()).push_path().is_none(),
        "spdx needs attest --type spdx"
    );
}

#[tokio::test]
async fn a_staged_document_needs_no_child_after_the_push() {
    // No signer and no ocx on this request: a child run would fail, so Ok proves none ran.
    let cfg = config("{}");
    let source = staged(SbomFormat::CycloneDx, cdx(&[]))
        .finish_after_push(&request(Some(&cfg), None))
        .await
        .expect("the push attested it");
    assert_eq!(source, SbomSource::Generated);
}

#[tokio::test]
async fn an_spdx_document_is_attested_after_the_push_and_needs_the_signer() {
    let cfg = config("{}");
    let error = staged(SbomFormat::Spdx, spdx())
        .finish_after_push(&request(Some(&cfg), None))
        .await
        .expect_err("attest runs and has no signer");
    assert!(matches!(error, MirrorError::SbomInvalid(_)), "{error}");
}

mod asset_sha256_file {
    use super::*;

    const HEX: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

    fn bundle(dir: &Path) -> PathBuf {
        dir.join("bundle-1.0.0-linux_amd64.tar.xz")
    }

    #[test]
    fn the_file_sits_beside_the_bundle() {
        assert_eq!(
            asset_sha256_path(Path::new("/b/bundle-1.0.0-linux_amd64.tar.xz")),
            Path::new("/b/bundle-1.0.0-linux_amd64.asset-sha256.json")
        );
    }

    #[tokio::test]
    async fn a_recorded_hash_reads_back_and_absence_is_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_asset_sha256(&bundle(dir.path())).await.expect("absent"), None);
        record_asset_sha256(&bundle(dir.path()), HEX).await.expect("record");
        assert_eq!(
            read_asset_sha256(&bundle(dir.path())).await.expect("reads").as_deref(),
            Some(HEX)
        );
    }

    async fn refused(content: &[u8]) -> MirrorError {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(asset_sha256_path(&bundle(dir.path())), content).expect("write");
        read_asset_sha256(&bundle(dir.path())).await.expect_err("refused")
    }

    #[tokio::test]
    async fn a_malformed_file_is_refused() {
        assert!(matches!(refused(b"not json").await, MirrorError::SbomInvalid(_)));
        assert!(matches!(
            refused(br#"{"sha256":"abc"}"#).await,
            MirrorError::SbomInvalid(_)
        ));
        let extra = format!(r#"{{"sha256":"{HEX}","other":1}}"#);
        assert!(matches!(refused(extra.as_bytes()).await, MirrorError::SbomInvalid(_)));
    }

    #[tokio::test]
    async fn an_oversize_file_is_refused() {
        let padded = format!(r#"{{"sha256":"{HEX}"}}{}"#, " ".repeat(5000));
        assert!(matches!(refused(padded.as_bytes()).await, MirrorError::SbomInvalid(m) if m.contains("larger")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("elsewhere.json");
        std::fs::write(&target, format!(r#"{{"sha256":"{HEX}"}}"#)).expect("write");
        std::os::unix::fs::symlink(&target, asset_sha256_path(&bundle(dir.path()))).expect("link");
        assert!(matches!(
            read_asset_sha256(&bundle(dir.path())).await,
            Err(MirrorError::SbomInvalid(m)) if m.contains("regular file")
        ));
    }
}

#[tokio::test]
async fn a_command_spec_without_an_sbom_dir_names_the_flag_it_lacks() {
    let request = AttachRequest::new(None, None, TARGET, "1.0.0", "linux/amd64");
    let message = read_command_document(&request).await.expect_err("no dir").to_string();
    assert!(message.contains("only through --sbom-dir"), "{message}");
    assert!(!message.contains("no extracted content"), "{message}");
}
