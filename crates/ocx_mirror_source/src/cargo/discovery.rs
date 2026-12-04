// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Sparse-index discovery (adr_cargo_source_kind.md § C2 "Discovery"). The
//! index is foreign data: every refusal here fails closed rather than skipping
//! a line.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

use super::body::{self, BodyError};
use super::{CargoSourceError, CrateName, CrateVersion, INDEX_BODY_CAP, REQUEST_TIMEOUT};

#[derive(Deserialize)]
struct Config {
    dl: Option<String>,
}

#[derive(Deserialize)]
struct IndexLine {
    name: String,
    vers: String,
    cksum: String,
    #[serde(default)]
    yanked: bool,
    #[serde(default)]
    features: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    features2: BTreeMap<String, Vec<String>>,
}

/// The sparse-index directory prefix for an already-lowercased crate name.
fn prefix(name: &str) -> String {
    match name.len() {
        1 => "1".to_owned(),
        2 => "2".to_owned(),
        3 => format!("3/{}", &name[..1]),
        _ => format!("{}/{}", &name[..2], &name[2..4]),
    }
}

/// GET one index document: no redirect followed, 30 s deadline, 8 MiB cap,
/// host-keyed credentials. Status classification: adr_cargo_source_kind.md § C2.
async fn get_capped(client: &reqwest::Client, url: &Url, what: &str) -> Result<Vec<u8>, CargoSourceError> {
    let mut request = client.get(url.clone()).timeout(REQUEST_TIMEOUT);
    if let Some(credential) =
        ocx_mirror_http::auth::resolve(url).map_err(|error| CargoSourceError::Unavailable(error.to_string()))?
    {
        request = credential.apply(request);
    }
    let mut response = request
        .send()
        .await
        .map_err(|error| CargoSourceError::Unavailable(format!("cannot fetch {what}: {}", error.without_url())))?;

    let status = response.status();
    if status.is_redirection() {
        let host = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|location| url.join(location).ok())
            .and_then(|target| target.host_str().map(str::to_owned))
            .unwrap_or_else(|| "(unparseable location)".to_owned());
        return Err(CargoSourceError::Redirect { host });
    }
    if matches!(status.as_u16(), 404 | 410) {
        return Err(CargoSourceError::NotFound(what.to_owned()));
    }
    if !status.is_success() {
        return Err(CargoSourceError::Unavailable(format!("{what} answered {status}")));
    }
    body::read(&mut response, what, INDEX_BODY_CAP)
        .await
        .map_err(|error| match error {
            BodyError::TooLarge(message) => CargoSourceError::IndexTooLarge(message),
            BodyError::Failed(message) => CargoSourceError::Unavailable(message),
        })
}

/// Render one version's download URL from the `dl` template.
fn render_dl(dl: &str, name: &CrateName, version: &semver::Version, cksum: &str) -> Result<Url, CargoSourceError> {
    let crate_name = name.as_str();
    let version_text = version.to_string();
    let markers = ["{crate}", "{version}", "{prefix}", "{lowerprefix}", "{sha256-checksum}"];
    let rendered = if markers.iter().any(|marker| dl.contains(marker)) {
        dl.replace("{crate}", crate_name)
            .replace("{version}", &version_text)
            .replace("{prefix}", &prefix(crate_name))
            .replace("{lowerprefix}", &prefix(&crate_name.to_ascii_lowercase()))
            .replace("{sha256-checksum}", cksum)
    } else {
        format!("{}/{crate_name}/{version_text}/download", dl.trim_end_matches('/'))
    };
    let url = Url::parse(&rendered)
        .map_err(|error| CargoSourceError::Malformed(format!("config.json dl does not render to a URL: {error}")))?;
    if url.scheme() != "https" {
        return Err(CargoSourceError::Malformed(
            "config.json dl must render to an https URL".to_owned(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CargoSourceError::Malformed(
            "config.json dl must not carry credentials".to_owned(),
        ));
    }
    Ok(url)
}

fn parse_line(raw: &str, name: &CrateName) -> Result<(semver::Version, IndexLine), CargoSourceError> {
    let line: IndexLine = serde_json::from_str(raw)
        .map_err(|error| CargoSourceError::Malformed(format!("unparseable index line: {error}")))?;
    if !line.name.eq_ignore_ascii_case(name.as_str()) {
        return Err(CargoSourceError::Malformed(format!(
            "index line names crate {:?}, expected {name}",
            line.name
        )));
    }
    let version = semver::Version::parse(&line.vers).map_err(|error| {
        CargoSourceError::Malformed(format!("index version {:?} is not semver: {error}", line.vers))
    })?;
    let hex_ok = line.cksum.len() == 64 && line.cksum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex_ok {
        return Err(CargoSourceError::Malformed(format!(
            "index cksum for {version} is not 64 lowercase hex characters"
        )));
    }
    Ok((version, line))
}

/// See [`super::list_versions`].
pub(super) async fn list_versions(
    client: &reqwest::Client,
    index: &Url,
    name: &CrateName,
) -> Result<Vec<CrateVersion>, CargoSourceError> {
    let base = index.as_str().trim_end_matches('/');
    let join = |path: &str| {
        Url::parse(&format!("{base}/{path}"))
            .map_err(|error| CargoSourceError::Malformed(format!("index URL does not extend: {error}")))
    };

    let config_url = join("config.json")?;
    let config_body = get_capped(client, &config_url, "config.json")
        .await
        .map_err(|error| match error {
            CargoSourceError::NotFound(_) => CargoSourceError::NotFound("config.json (not a sparse index)".to_owned()),
            other => other,
        })?;
    let config: Config = serde_json::from_slice(&config_body)
        .map_err(|error| CargoSourceError::Malformed(format!("config.json is not valid: {error}")))?;
    let dl = config
        .dl
        .ok_or_else(|| CargoSourceError::Malformed("config.json has no dl".to_owned()))?;

    let lower = name.as_str().to_ascii_lowercase();
    let index_url = join(&format!("{}/{lower}", prefix(&lower)))?;
    let body = get_capped(client, &index_url, &format!("index file for {name}")).await?;
    let text =
        String::from_utf8(body).map_err(|_| CargoSourceError::Malformed("index file is not valid UTF-8".to_owned()))?;

    let mut seen = BTreeSet::new();
    let mut versions = Vec::new();
    for raw in text.lines() {
        let (version, line) = parse_line(raw, name)?;
        if !seen.insert(version.clone()) {
            return Err(CargoSourceError::Malformed(format!(
                "index lists version {version} more than once"
            )));
        }
        if line.yanked {
            continue;
        }
        let mut features = line.features;
        for (feature, enables) in line.features2 {
            features.entry(feature).or_default().extend(enables);
        }
        let dl_url = render_dl(&dl, name, &version, &line.cksum)?;
        versions.push(CrateVersion {
            version,
            cksum: line.cksum,
            features,
            dl_url,
        });
    }
    Ok(versions)
}

#[cfg(test)]
#[path = "discovery/tests.rs"]
mod tests;
