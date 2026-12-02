// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use ocx_mirror_error::MirrorError;
use std::sync::Arc;

use hyper_util::client::proxy::matcher::Matcher;
use ocx_oci::ssrf::ProxyRules;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

fn cdx(version: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"bomFormat": "CycloneDX", "specVersion": version})).unwrap()
}

#[test]
fn cyclonedx_1_5_to_1_7_accepted_with_bytes_unchanged() {
    for version in ["1.5", "1.6", "1.7"] {
        let bytes = cdx(version);
        let document = validate_document(bytes.clone(), "origin").expect(version);
        assert_eq!(document.format, SbomFormat::CycloneDx);
        assert_eq!(document.bytes, bytes);
    }
}

#[test]
fn cyclonedx_1_4_refused() {
    let error = validate_document(cdx("1.4"), "origin").unwrap_err();
    assert!(
        matches!(error, MirrorError::SbomInvalid(ref m) if m.contains("origin")),
        "{error:?}"
    );
}

#[test]
fn spdx_2_accepted_and_others_refused() {
    let spdx = serde_json::to_vec(&json!({"spdxVersion": "SPDX-2.3"})).unwrap();
    assert_eq!(validate_document(spdx, "o").unwrap().format, SbomFormat::Spdx);
    for bytes in [
        serde_json::to_vec(&json!({"spdxVersion": "SPDX-3.0"})).unwrap(),
        serde_json::to_vec(&json!({"hello": "world"})).unwrap(),
        b"not json".to_vec(),
    ] {
        assert!(matches!(
            validate_document(bytes, "o"),
            Err(MirrorError::SbomInvalid(_))
        ));
    }
}

#[test]
fn oversize_refused() {
    let bytes = vec![b' '; MAX_SBOM_BYTES + 1];
    assert!(matches!(
        validate_document(bytes, "o"),
        Err(MirrorError::SbomTooLarge(_))
    ));
}

/// Serve `head` then `body` to the first connection, then hang up.
async fn serve(head: String, body: Vec<u8>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).await;
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(&body).await;
        let _ = stream.shutdown().await;
    });
    format!("http://{address}/sbom.json")
}

async fn ok(body: Vec<u8>) -> String {
    serve(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        ),
        body,
    )
    .await
}

/// A pin no served document matches: the tests that stop before the digest check only need http allowed.
const UNMATCHED_PIN: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn trusted() -> Vec<String> {
    vec!["127.0.0.1".to_string()]
}

async fn fetch(url: &str, sha: Option<&str>) -> Result<SbomDocument, MirrorError> {
    ocx_mirror_test_support::install_crypto_provider();
    fetch_with_rules(&trusted(), direct_rules(), url, sha).await
}

#[tokio::test]
async fn fetch_valid_document_with_matching_sha256_prefixed_or_bare() {
    let bytes = cdx("1.6");
    let hex = hex::encode(Sha256::digest(&bytes));
    let document = fetch(&ok(bytes.clone()).await, Some(&hex)).await.unwrap();
    assert_eq!(document.bytes, bytes);
    let prefixed = format!("sha256:{hex}");
    fetch(&ok(bytes).await, Some(&prefixed)).await.unwrap();
}

#[tokio::test]
async fn fetch_sha256_mismatch() {
    let url = ok(cdx("1.6")).await;
    let wrong = "0".repeat(64);
    let error = fetch(&url, Some(&wrong)).await.unwrap_err();
    assert!(
        matches!(error, MirrorError::SbomDigestMismatch(ref m) if m.contains(&url) && m.contains(&wrong)),
        "{error:?}"
    );
}

#[tokio::test]
async fn fetch_streamed_oversize_without_length() {
    // Chunked, no length: the cap rides on the running total.
    let mut chunked = format!("{:x}\r\n", MAX_SBOM_BYTES + 1).into_bytes();
    chunked.extend(vec![b' '; MAX_SBOM_BYTES + 1]);
    chunked.extend(b"\r\n0\r\n\r\n");
    let url = serve(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_string(),
        chunked,
    )
    .await;
    let error = fetch(&url, Some(UNMATCHED_PIN)).await.unwrap_err();
    assert!(
        matches!(error, MirrorError::SbomTooLarge(ref m) if m.contains(&url)),
        "{error:?}"
    );
}

#[tokio::test]
async fn fetch_404_is_an_error_naming_url_and_status() {
    let url = serve(
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
        vec![],
    )
    .await;
    let error = fetch(&url, Some(UNMATCHED_PIN)).await.unwrap_err();
    assert!(
        matches!(error, MirrorError::SourceError(ref m) if m.contains(&url) && m.contains("404")),
        "{error:?}"
    );
}

#[tokio::test]
async fn untrusted_loopback_is_refused_before_any_request() {
    ocx_mirror_test_support::install_crypto_provider();
    let url = ok(cdx("1.6")).await;
    let error = fetch_with_rules(&[], direct_rules(), &url, Some(UNMATCHED_PIN))
        .await
        .unwrap_err();
    assert!(
        matches!(error, MirrorError::SourceError(ref m) if m.contains("refused")),
        "{error:?}"
    );
}

#[tokio::test]
async fn redirect_to_a_forbidden_literal_is_refused() {
    let url = serve(
        "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_string(),
        vec![],
    )
    .await;
    let error = fetch(&url, Some(UNMATCHED_PIN)).await.unwrap_err();
    assert!(
        matches!(error, MirrorError::SourceError(ref m) if m.contains("SSRF")),
        "{error:?}"
    );
}

/// No proxy: a developer's own `HTTPS_PROXY` cannot flip a test's route.
fn direct_rules() -> Arc<ProxyRules> {
    Arc::new(ProxyRules::new(Matcher::builder().build()))
}

/// Like [`serve`], and also reports the request it read.
async fn serve_recording(head: String, body: Vec<u8>) -> (String, tokio::sync::oneshot::Receiver<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let read = stream.read(&mut request).await.unwrap_or(0);
        let _ = sender.send(String::from_utf8_lossy(&request[..read]).to_string());
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(&body).await;
        let _ = stream.shutdown().await;
    });
    (format!("http://{address}/sbom.json"), receiver)
}

fn carries_credential(request: &str) -> bool {
    request.to_ascii_lowercase().contains("authorization:")
}

#[tokio::test]
async fn a_credential_configured_for_the_host_is_never_sent() {
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let _restore = ocx_mirror_test_support::EnvRestore::set(&[
        ("OCX_AUTH_127_0_0_1_TYPE", Some("bearer")),
        ("OCX_AUTH_127_0_0_1_TOKEN", Some("sbom-test-token")),
    ]);
    let bytes = cdx("1.6");
    let pin = hex::encode(Sha256::digest(&bytes));
    let (url, request) = serve_recording(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        ),
        bytes,
    )
    .await;
    fetch(&url, Some(&pin)).await.unwrap();
    let request = request.await.unwrap();
    assert!(!carries_credential(&request), "{request}");
}

#[tokio::test]
async fn a_url_with_user_information_is_refused_without_connecting_and_never_echoed() {
    ocx_mirror_test_support::install_crypto_provider();
    let (url, request) = serve_recording("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_string(), vec![]).await;
    let with_userinfo = url.replacen("http://", "http://sbom-user:sbom-secret-pw@", 1);
    let error = fetch(&with_userinfo, None).await.unwrap_err();
    let MirrorError::SourceError(message) = &error else {
        panic!("{error:?}");
    };
    assert!(
        !message.contains("sbom-secret-pw") && !message.contains("sbom-user"),
        "{message}"
    );
    // The listener never saw a connection: its task still waits in accept, so the sender is alive and empty.
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), request)
            .await
            .is_err(),
        "the refused URL still opened a connection"
    );
}

#[tokio::test]
async fn plain_http_without_a_sha256_is_refused_before_any_connection() {
    ocx_mirror_test_support::install_crypto_provider();
    let (url, request) = serve_recording("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_string(), vec![]).await;
    let error = fetch(&url, None).await.unwrap_err();
    assert!(
        matches!(error, MirrorError::SourceError(ref m) if m.contains("plain http")),
        "{error:?}"
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), request)
            .await
            .is_err(),
        "plain http without a sha256 still opened a connection"
    );
}
