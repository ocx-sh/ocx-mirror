// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Fetch and validate an upstream's own SBOM.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use ocx_mirror_error::MirrorError;
use ocx_oci::ssrf::{
    DialScheme, GuardedResolver, ProxyRules, guard_destination, host_is_trusted, is_forbidden_ip, proxy_rules,
};
use sha2::{Digest as _, Sha256};
use url::{Host, Url};

use super::{SbomDocument, SbomFormat};

/// Size cap of one SBOM, enforced while streaming (15 MiB, ocx's attest cap).
pub const MAX_SBOM_BYTES: usize = 15 * 1024 * 1024;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REDIRECTS: usize = 10;

/// Download `url` through the SSRF floor, check `sha256` when given, and
/// validate the document.
///
/// The floor is `ocx_oci::ssrf`'s, not a copy: `guard_destination` judges the
/// first URL, `GuardedResolver` judges every name the client dials (each
/// redirect hop included), and the redirect policy judges the IP literals a
/// resolver never sees. The release-asset downloader takes a bare client, so
/// this builds its own guarded one instead of accepting the caller's.
/// `trusted_hosts` is the spec's allowance for internal hosts (usually empty).
/// `sha256` is hex, with or without a `sha256:` prefix.
///
/// # Errors
///
/// Exit 65: [`MirrorError::SbomTooLarge`], [`MirrorError::SbomDigestMismatch`],
/// [`MirrorError::SbomInvalid`] (neither CycloneDX 1.5-1.7 nor SPDX 2.x JSON).
/// Exit 69: [`MirrorError::SourceError`] for a refused host, a failed
/// transfer or a non-success status.
pub async fn fetch_upstream(
    trusted_hosts: &[String],
    url: &str,
    sha256: Option<&str>,
) -> Result<SbomDocument, MirrorError> {
    fetch_with_rules(trusted_hosts, proxy_rules(), url, sha256).await
}

async fn fetch_with_rules(
    trusted_hosts: &[String],
    rules: Arc<ProxyRules>,
    url: &str,
    sha256: Option<&str>,
) -> Result<SbomDocument, MirrorError> {
    // The raw URL may carry user information; every message names the redacted form.
    let parsed = Url::parse(url);
    let shown = match &parsed {
        Ok(parsed) => redacted(parsed),
        Err(_) => "<unparseable URL>".to_string(),
    };
    let source_error = |reason: String| MirrorError::SourceError(format!("upstream sbom {shown}: {reason}"));
    let parsed = parsed.map_err(|error| source_error(format!("unparseable URL: {error}")))?;
    // reqwest turns URL user information into a Basic `Authorization` header, plain http
    // included (CWE-319, CWE-532): the fetch is anonymous, so refuse before any request.
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(source_error(
            "the URL carries user information; an upstream SBOM is fetched anonymously".into(),
        ));
    }
    let host = match parsed.host() {
        Some(Host::Ipv6(address)) => address.to_string(),
        Some(host) => host.to_string(),
        None => return Err(source_error("the URL names no host".into())),
    };
    let scheme = if parsed.scheme() == "http" {
        DialScheme::Http
    } else {
        DialScheme::Https
    };
    // Plain http is only acceptable when a sha256 pins the bytes (CWE-494, CWE-319).
    if scheme == DialScheme::Http && sha256.is_none() {
        return Err(source_error(
            "plain http is refused without a sha256 to pin the document".into(),
        ));
    }
    guard_destination(
        scheme,
        &host,
        parsed.port_or_known_default().unwrap_or(443),
        trusted_hosts,
        &rules,
    )
    .await
    .map_err(|error| source_error(format!("refused: {error}")))?;

    let hop_trusted = trusted_hosts.to_vec();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        let downgrade = attempt.url().scheme() == "http"
            && attempt
                .previous()
                .last()
                .is_some_and(|previous| previous.scheme() == "https");
        let literal = attempt
            .url()
            .host_str()
            .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok());
        let forbidden =
            literal.is_some_and(|ip| is_forbidden_ip(ip) && !host_is_trusted(&ip.to_string(), &hop_trusted));
        let userinfo = !attempt.url().username().is_empty() || attempt.url().password().is_some();
        if downgrade || forbidden || userinfo {
            return attempt.error("redirect refused by the SSRF floor");
        }
        attempt.follow()
    });
    let client = ocx_mirror_http::builder()
        .redirect(policy)
        .timeout(REQUEST_TIMEOUT)
        .dns_resolver(Arc::new(GuardedResolver::new(Arc::new(trusted_hosts.to_vec()), rules)))
        .build()
        .map_err(|error| source_error(format!("cannot build an HTTP client: {error}")))?;

    // Anonymous by design: no contract gives an upstream SBOM a credential, and the
    // `OCX_AUTH_<slug>_*` lookup is not host-exact (CWE-522, CWE-319).
    let mut response = client.get(parsed.as_str()).send().await.map_err(|error| {
        // reqwest's Display hides why a redirect was refused; the cause is the SSRF verdict.
        let cause = std::error::Error::source(&error).map_or(String::new(), |cause| format!(": {cause}"));
        source_error(format!("request failed: {error}{cause}"))
    })?;
    if !response.status().is_success() {
        return Err(source_error(format!("HTTP {}", response.status())));
    }

    // The cap rides on the running total, never on `Content-Length`: a lying or
    // absent length still cannot buffer past it.
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| source_error(format!("cannot read the body: {error}")))?
    {
        if bytes.len() + chunk.len() > MAX_SBOM_BYTES {
            return Err(MirrorError::SbomTooLarge(format!(
                "sbom too large: {url} exceeds {MAX_SBOM_BYTES} bytes"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    if let Some(expected) = sha256 {
        let expected = expected
            .strip_prefix("sha256:")
            .unwrap_or(expected)
            .to_ascii_lowercase();
        let actual = hex::encode(Sha256::digest(&bytes));
        if actual != expected {
            return Err(MirrorError::SbomDigestMismatch(format!(
                "sbom digest mismatch for {url}: expected sha256:{expected}, got sha256:{actual}"
            )));
        }
    }
    validate_document(bytes, url)
}

/// `url` with its user information removed, for messages.
fn redacted(url: &Url) -> String {
    let mut copy = url.clone();
    let _ = copy.set_username("");
    let _ = copy.set_password(None);
    copy.to_string()
}

/// Classify `bytes` as CycloneDX or SPDX JSON; `origin` names the URL or file
/// in the error.
///
/// CycloneDX acceptance, version range included, is `ocx_sign`'s
/// `summarize_cyclonedx`; SPDX is accepted on its `spdxVersion` alone, because
/// the mirror attests the document unchanged and never reads its packages.
///
/// # Errors
///
/// [`MirrorError::SbomInvalid`] and [`MirrorError::SbomTooLarge`].
pub fn validate_document(bytes: Vec<u8>, origin: &str) -> Result<SbomDocument, MirrorError> {
    if bytes.len() > MAX_SBOM_BYTES {
        return Err(MirrorError::SbomTooLarge(format!(
            "sbom too large: {origin} exceeds {MAX_SBOM_BYTES} bytes"
        )));
    }
    let invalid = |reason: String| MirrorError::SbomInvalid(format!("sbom {origin} is not usable: {reason}"));
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| invalid(format!("not JSON: {error}")))?;
    let format = if value.get("bomFormat").and_then(|v| v.as_str()) == Some("CycloneDX") {
        ocx_sign::sbom::cyclonedx::summarize_cyclonedx(&bytes).map_err(|error| invalid(error.to_string()))?;
        SbomFormat::CycloneDx
    } else if value
        .get("spdxVersion")
        .and_then(|v| v.as_str())
        .is_some_and(|version| version.starts_with("SPDX-2."))
    {
        SbomFormat::Spdx
    } else {
        return Err(invalid("neither CycloneDX 1.5-1.7 nor SPDX 2.x JSON".into()));
    };
    Ok(SbomDocument { format, bytes })
}

#[cfg(test)]
#[path = "upstream/tests.rs"]
mod tests;
