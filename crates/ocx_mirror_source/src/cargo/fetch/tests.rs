// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Fetch rows of the cargo design test map: fetch x3.

use std::sync::Arc;
use std::time::Duration;

use ocx_mirror_test_support::{EnvRestore, OCX_ENV_LOCK, install_crypto_provider};

use super::*;
use crate::cargo::test_server::{client, http, serve_raw, serve_with};

fn redirect(location: &str) -> Vec<u8> {
    http("302 Found", &format!("Location: {location}\r\n"), b"")
}

fn trusted_loopback() -> TrustedHosts {
    TrustedHosts::new(["127.0.0.1".to_owned()])
}

fn authorized(request: &str) -> bool {
    request.to_ascii_lowercase().contains("\r\nauthorization:")
}

const TOKENS: [(&str, Option<&str>); 2] = [
    ("OCX_AUTH_127_0_0_1_TOKEN", Some("index-secret")),
    ("OCX_AUTH_localhost_TOKEN", Some("third-secret")),
];

#[tokio::test]
async fn credentials_go_only_to_a_trusted_host() {
    let _lock = OCX_ENV_LOCK.lock().await;
    let _env = EnvRestore::set(&TOKENS);
    let (base, recorder) = serve_with(|_| http("200 OK", "", b"crate")).await;
    let port = base.port().unwrap();

    let trusted = Url::parse(&format!("http://127.0.0.1:{port}/c")).unwrap();
    let third = Url::parse(&format!("http://localhost:{port}/c")).unwrap();
    fetch_crate(&client(), &trusted, &trusted_loopback(), false)
        .await
        .unwrap();
    fetch_crate(&client(), &third, &trusted_loopback(), false)
        .await
        .unwrap();

    let seen = recorder.lock().unwrap();
    assert!(authorized(&seen[0]), "the index host gets its credential");
    assert!(!authorized(&seen[1]), "a third host is fetched anonymously");
}

#[tokio::test]
async fn no_credential_follows_a_redirect() {
    let _lock = OCX_ENV_LOCK.lock().await;
    let _env = EnvRestore::set(&TOKENS);
    let (base, recorder) = serve_with(|path| match path {
        "/c" => redirect("/same-host"),
        _ => http("200 OK", "", b"crate"),
    })
    .await;
    let same = base.join("/c").unwrap();
    assert_eq!(
        fetch_crate(&client(), &same, &trusted_loopback(), false).await.unwrap(),
        b"crate"
    );
    {
        let seen = recorder.lock().unwrap();
        assert!(authorized(&seen[0]), "the first request carries the credential");
        assert!(!authorized(&seen[1]), "the same-host hop carries none");
    }

    let (target, target_recorder) = serve_with(|_| http("200 OK", "", b"crate")).await;
    let location = format!("http://localhost:{}/x", target.port().unwrap());
    let (origin, origin_recorder) = serve_with(move |_| redirect(&location)).await;
    let start = Url::parse(&format!("http://127.0.0.1:{}/c", origin.port().unwrap())).unwrap();
    fetch_crate(&client(), &start, &trusted_loopback(), false)
        .await
        .unwrap();
    assert!(authorized(&origin_recorder.lock().unwrap()[0]));
    assert!(
        !authorized(&target_recorder.lock().unwrap()[0]),
        "an off-host hop carries none"
    );
}

#[tokio::test]
async fn redirect_chain_stops_after_five_hops() {
    let chain = |hops: usize| {
        move |path: &str| {
            let n: usize = path.trim_start_matches("/h").parse().unwrap_or(0);
            if n < hops {
                redirect(&format!("/h{}", n + 1))
            } else {
                http("200 OK", "", b"crate")
            }
        }
    };
    let (five, _) = serve_with(chain(5)).await;
    let url = five.join("/h0").unwrap();
    assert_eq!(
        fetch_crate(&client(), &url, &trusted_loopback(), false).await.unwrap(),
        b"crate"
    );

    let (six, _) = serve_with(chain(6)).await;
    let url = six.join("/h0").unwrap();
    assert_eq!(
        fetch_crate(&client(), &url, &trusted_loopback(), false).await,
        Err(CargoSourceError::Redirect {
            host: "127.0.0.1".to_owned()
        })
    );
}

#[test]
fn refusal_judges_scheme_userinfo_and_literal_range() {
    let trusted = trusted_loopback();
    let refused = |url: &str, https_only| refusal(&Url::parse(url).unwrap(), &trusted, https_only);
    assert!(refused("http://example.org/c", true).is_some());
    assert!(refused("https://u:p@example.org/c", true).is_some());
    assert!(refused("https://10.0.0.1/c", true).is_some());
    assert!(refused("https://[::1]/c", true).is_some());
    assert!(
        refused("https://127.0.0.1/c", true).is_none(),
        "a trusted literal is allowed"
    );
    assert!(refused("https://example.org/c", true).is_none());
    assert!(refused("ftp://example.org/c", false).is_some());
}

#[tokio::test]
async fn the_public_entry_point_is_https_only() {
    let (base, recorder) = serve_with(|_| http("200 OK", "", b"crate")).await;
    let url = base.join("/c").unwrap();
    assert!(matches!(
        fetch_crate(&client(), &url, &trusted_loopback(), true).await,
        Err(CargoSourceError::Malformed(_))
    ));
    assert!(recorder.lock().unwrap().is_empty(), "nothing is sent to an http URL");
}

/// A redirect may reach the origin host, or an untrusted one under the floor, but never a *different*
/// trusted host: the floor skips its address checks for those.
#[tokio::test]
async fn a_hop_onto_a_different_trusted_host_is_refused_unsent() {
    let (target, target_recorder) = serve_with(|_| http("200 OK", "", b"crate")).await;
    let location = format!("http://localhost:{}/x", target.port().unwrap());
    let (origin, _) = serve_with(move |_| redirect(&location)).await;
    let start = Url::parse(&format!("http://127.0.0.1:{}/c", origin.port().unwrap())).unwrap();
    let both = TrustedHosts::new(["127.0.0.1".to_owned(), "localhost".to_owned()]);

    assert_eq!(
        fetch_crate(&client(), &start, &both, false).await,
        Err(CargoSourceError::Redirect {
            host: "localhost".to_owned()
        })
    );
    assert!(target_recorder.lock().unwrap().is_empty(), "the hop was sent");
}

#[tokio::test]
async fn a_literal_hop_into_a_private_range_is_refused_unsent() {
    let (base, _) = serve_with(|_| redirect("http://10.0.0.1:9/c")).await;
    let url = base.join("/c").unwrap();
    assert_eq!(
        fetch_crate(&client(), &url, &trusted_loopback(), false).await,
        Err(CargoSourceError::Redirect {
            host: "10.0.0.1".to_owned()
        })
    );
}

#[tokio::test]
async fn a_hop_resolving_to_loopback_is_stopped_by_the_floor() {
    install_crypto_provider();
    let _lock = OCX_ENV_LOCK.lock().await;
    // No ambient proxy: it would route the hop around the resolver under test.
    let _env = EnvRestore::set(&[
        ("HTTP_PROXY", None),
        ("http_proxy", None),
        ("HTTPS_PROXY", None),
        ("https_proxy", None),
        ("ALL_PROXY", None),
        ("all_proxy", None),
    ]);
    let floored = ocx_mirror_http::ssrf_floored_client(
        None,
        &["127.0.0.1".to_owned()],
        Arc::new(ocx_oci::ssrf::ProxyRules::from_system()),
        Duration::from_secs(5),
        Duration::from_secs(30),
    )
    .unwrap();
    let (target, target_recorder) = serve_with(|_| http("200 OK", "", b"crate")).await;
    let location = format!("http://localhost:{}/x", target.port().unwrap());
    let (origin, _) = serve_with(move |_| redirect(&location)).await;
    let start = origin.join("/c").unwrap();

    let result = fetch_crate(&floored, &start, &trusted_loopback(), false).await;
    assert!(matches!(result, Err(CargoSourceError::Unavailable(_))), "{result:?}");
    assert!(target_recorder.lock().unwrap().is_empty(), "the hop was never dialled");
}

#[tokio::test]
async fn an_oversize_crate_is_too_large() {
    let (base, _) = serve_with(|_| http("200 OK", "", &vec![0u8; CRATE_BODY_CAP + 1024 * 1024])).await;
    let url = base.join("/c").unwrap();
    assert!(matches!(
        fetch_crate(&client(), &url, &trusted_loopback(), false).await,
        Err(CargoSourceError::CrateTooLarge(_))
    ));
}

#[tokio::test]
async fn a_body_cut_mid_stream_yields_nothing() {
    let base = serve_raw(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nabc".to_vec()).await;
    let url = base.join("/c").unwrap();
    assert!(matches!(
        fetch_crate(&client(), &url, &trusted_loopback(), false).await,
        Err(CargoSourceError::Unavailable(_))
    ));
}

#[tokio::test]
async fn absent_and_failing_statuses_classify() {
    let (gone, _) = serve_with(|_| http("410 Gone", "", b"")).await;
    let (down, _) = serve_with(|_| http("503 Service Unavailable", "", b"")).await;
    let trusted = trusted_loopback();
    assert!(matches!(
        fetch_crate(&client(), &gone.join("/c").unwrap(), &trusted, false).await,
        Err(CargoSourceError::NotFound(_))
    ));
    assert!(matches!(
        fetch_crate(&client(), &down.join("/c").unwrap(), &trusted, false).await,
        Err(CargoSourceError::Unavailable(_))
    ));
}

#[tokio::test]
async fn a_body_matching_the_expected_checksum_is_verified() {
    let base = serve_raw(http("200 OK", "", b"crate")).await;
    let expected = ocx_oci::Algorithm::Sha256.hash(b"crate").hex().to_string();
    let verified = fetch_crate_verified(&client(), &base, &trusted_loopback(), false, &expected)
        .await
        .unwrap();
    assert_eq!(verified.as_bytes(), b"crate");
}

#[tokio::test]
async fn a_body_missing_the_expected_checksum_is_refused_as_a_checksum_mismatch() {
    let base = serve_raw(http("200 OK", "", b"crate")).await;
    let wrong = "0".repeat(64);
    let error = fetch_crate_verified(&client(), &base, &trusted_loopback(), false, &wrong)
        .await
        .unwrap_err();
    assert!(matches!(error, CargoSourceError::ChecksumMismatch(_)), "{error:?}");
}
