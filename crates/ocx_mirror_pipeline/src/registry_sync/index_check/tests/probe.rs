// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `probe_signature` against a loopback server: the outcome is decided by the
//! HTTP answer alone.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::super::*;

/// The path the probe must ask for, under a capability-style base path.
const SIGNATURE_URL_PATH: &str = "/secret-capability/c/index.json.sigstore.json";

/// Serve `status` and `body` for the signature path and `418` for any other,
/// so a probe that asks the wrong URL is never mistaken for a `404`.
/// Returns the index base to probe.
async fn serve(status: &'static str, body: Vec<u8>) -> String {
    ocx_mirror_test_support::install_crypto_provider();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while let Ok(read) = stream.read(&mut chunk).await {
                request.extend_from_slice(&chunk[..read]);
                if read == 0 || request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let head = String::from_utf8_lossy(&request).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or_default();
            let (status, body) = if path == SIGNATURE_URL_PATH {
                (status, body.as_slice())
            } else {
                ("418 I'm a teapot", b"".as_slice())
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.flush().await;
        }
    });
    format!("http://{address}/secret-capability/")
}

async fn probe(status: &'static str, body: Vec<u8>) -> SignatureProbe {
    let base = serve(status, body).await;
    probe_signature(&reqwest::Client::new(), &base).await
}

#[tokio::test]
async fn a_200_is_present_with_the_body_as_served() {
    assert_eq!(
        probe("200 OK", b"a bundle".to_vec()).await,
        SignatureProbe::Present(b"a bundle".to_vec())
    );
}

#[tokio::test]
async fn a_404_is_absent() {
    assert_eq!(probe("404 Not Found", Vec::new()).await, SignatureProbe::Absent);
}

#[tokio::test]
async fn a_410_and_a_500_are_unreachable_never_absent() {
    for status in ["410 Gone", "500 Internal Server Error"] {
        assert_eq!(probe(status, Vec::new()).await, SignatureProbe::Unreachable, "{status}");
    }
}

#[tokio::test]
async fn a_refused_connection_is_unreachable() {
    ocx_mirror_test_support::install_crypto_provider();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    drop(listener);
    let base = format!("http://{address}/secret-capability/");
    assert_eq!(
        probe_signature(&reqwest::Client::new(), &base).await,
        SignatureProbe::Unreachable
    );
}

#[tokio::test]
async fn a_body_over_the_cap_is_present_and_one_byte_past_it() {
    let SignatureProbe::Present(body) = probe("200 OK", vec![b'x'; SIGNATURE_BYTES_CAP * 2]).await else {
        panic!("an oversize body is a bad signature, not an absent or unreachable one");
    };
    assert_eq!(body.len(), SIGNATURE_BYTES_CAP + 1);
}

#[tokio::test]
async fn a_body_exactly_at_the_cap_is_kept_whole() {
    let SignatureProbe::Present(body) = probe("200 OK", vec![b'x'; SIGNATURE_BYTES_CAP]).await else {
        panic!("a body at the cap is present");
    };
    assert_eq!(body.len(), SIGNATURE_BYTES_CAP);
}

/// Serve `statuses` in order, one per request (the last repeats), counting
/// every request; returns the base and the counter.
async fn serve_sequence(statuses: &'static [&'static str]) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    ocx_mirror_test_support::install_crypto_provider();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    let count = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while let Ok(read) = stream.read(&mut chunk).await {
                request.extend_from_slice(&chunk[..read]);
                if read == 0 || request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let index = seen.fetch_add(1, Ordering::SeqCst).min(statuses.len() - 1);
            let body = b"a bundle";
            let response = format!(
                "HTTP/1.1 {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                statuses[index],
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.flush().await;
        }
    });
    (format!("http://{address}/secret-capability/"), count)
}

#[tokio::test]
async fn a_transient_500_is_retried_and_the_next_answer_decides() {
    let (base, count) = serve_sequence(&["500 Internal Server Error", "200 OK"]).await;
    assert_eq!(
        probe_signature(&reqwest::Client::new(), &base).await,
        SignatureProbe::Present(b"a bundle".to_vec())
    );
    assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn an_answer_that_stays_500_is_unreachable_after_three_requests() {
    let (base, count) = serve_sequence(&["500 Internal Server Error"]).await;
    assert_eq!(
        probe_signature(&reqwest::Client::new(), &base).await,
        SignatureProbe::Unreachable
    );
    assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_404_is_final_on_the_first_request() {
    let (base, count) = serve_sequence(&["404 Not Found"]).await;
    assert_eq!(
        probe_signature(&reqwest::Client::new(), &base).await,
        SignatureProbe::Absent
    );
    assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
}
