// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `.crate` fetch (adr_cargo_source_kind.md § C2 "Clients and hosts"). The
//! `dl` host is foreign data: it is fetched anonymously unless the operator
//! authored it, and a redirect is re-judged as if it were a fresh `dl`.

use url::{Host, Url};

use super::body::{self, BodyError};
use super::{CRATE_BODY_CAP, CargoSourceError, REQUEST_TIMEOUT, TrustedHosts};

/// Redirect hops followed before the next one is refused.
const MAX_HOPS: usize = 5;

/// Why a URL may not be requested.
fn refusal(url: &Url, trusted: &TrustedHosts, https_only: bool) -> Option<&'static str> {
    if https_only && url.scheme() != "https" {
        return Some("not an https URL");
    }
    if !matches!(url.scheme(), "https" | "http") {
        return Some("not an http(s) URL");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Some("carries credentials");
    }
    let Some(host_text) = url.host_str() else {
        return Some("has no host");
    };
    // A literal never reaches the resolver, so its range is judged here.
    let literal = match url.host() {
        Some(Host::Ipv4(ip)) => Some(std::net::IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => Some(std::net::IpAddr::V6(ip)),
        _ => None,
    };
    match literal {
        Some(ip) if !trusted.contains(host_text) && ocx_oci::ssrf::is_forbidden_ip(ip) => {
            Some("an address outside the public range")
        }
        _ => None,
    }
}

fn host_of(url: &Url) -> String {
    url.host_str().unwrap_or("(no host)").to_owned()
}

/// See [`super::fetch_crate_verified`]. `https_only` is `false` only under
/// test, where the server is plain loopback.
pub(super) async fn fetch_crate_verified(
    client: &reqwest::Client,
    url: &Url,
    trusted: &TrustedHosts,
    https_only: bool,
    expected_sha256: &str,
) -> Result<super::VerifiedCrate, CargoSourceError> {
    let bytes = fetch_crate(client, url, trusted, https_only).await?;
    let expected = expected_sha256.to_owned();
    // Hashing up to 50 MiB must not run on the async executor.
    tokio::task::spawn_blocking(move || super::VerifiedCrate::verify(bytes, &expected))
        .await
        .map_err(|error| CargoSourceError::Unavailable(format!("checksum task failed: {error}")))?
}

/// See [`super::fetch_crate`]. `https_only` is `false` only under test, where
/// the server is plain loopback.
pub(super) async fn fetch_crate(
    client: &reqwest::Client,
    url: &Url,
    trusted: &TrustedHosts,
    https_only: bool,
) -> Result<Vec<u8>, CargoSourceError> {
    if let Some(reason) = refusal(url, trusted, https_only) {
        return Err(CargoSourceError::Malformed(format!(
            "crate URL for {} is refused: {reason}",
            host_of(url)
        )));
    }

    let mut current = url.clone();
    let mut hops = 0;
    loop {
        let mut request = client.get(current.clone()).timeout(REQUEST_TIMEOUT);
        // Decided on the first request only, and before it is sent: a hop never
        // inherits, and never resolves, a credential.
        if hops == 0
            && current.host_str().is_some_and(|host| trusted.contains(host))
            && let Some(credential) = ocx_mirror_http::auth::resolve(&current)
                .map_err(|error| CargoSourceError::Unavailable(error.to_string()))?
        {
            request = credential.apply(request);
        }
        let mut response = request
            .send()
            .await
            .map_err(|error| CargoSourceError::Unavailable(format!("cannot fetch crate: {}", error.without_url())))?;

        let status = response.status();
        if status.is_redirection() {
            let target = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|location| current.join(location).ok());
            let Some(target) = target else {
                return Err(CargoSourceError::Redirect {
                    host: "(unparseable location)".to_owned(),
                });
            };
            hops += 1;
            // A trusted host is the operator's own index host: a foreign `dl` host must not steer the
            // fetch onto another one (the floor skips its address checks for it), so only the origin
            // host may be a trusted hop target.
            let foreign_trusted =
                target.host_str().is_some_and(|host| trusted.contains(host)) && target.host_str() != url.host_str();
            if hops > MAX_HOPS || foreign_trusted || refusal(&target, trusted, https_only).is_some() {
                return Err(CargoSourceError::Redirect { host: host_of(&target) });
            }
            current = target;
            continue;
        }
        if matches!(status.as_u16(), 404 | 410) {
            return Err(CargoSourceError::NotFound("crate".to_owned()));
        }
        if !status.is_success() {
            return Err(CargoSourceError::Unavailable(format!("crate answered {status}")));
        }
        return body::read(&mut response, "crate", CRATE_BODY_CAP)
            .await
            .map_err(|error| match error {
                BodyError::TooLarge(message) => CargoSourceError::CrateTooLarge(message),
                BodyError::Failed(message) => CargoSourceError::Unavailable(message),
            });
    }
}

#[cfg(test)]
#[path = "fetch/tests.rs"]
mod tests;
