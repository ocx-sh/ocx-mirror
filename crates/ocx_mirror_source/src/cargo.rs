// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `source.type: cargo` — sparse-index discovery, `.crate` fetch, scan and
//! unpack (adr_cargo_source_kind.md § C1, C2).
//!
//! This module owns every cargo grammar: [`CrateName`], [`BinName`],
//! [`CargoFeature`] and [`RustChannel`] are constructible only through their
//! grammar, and `Display` / `as_str` is the only way out. Spec validation and
//! the plan wire re-validation both call into it, so a value that reaches a
//! subprocess argv has passed one definition.
//!

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::time::Duration;

use url::Url;

mod archive;
mod body;
mod discovery;
mod fetch;
mod manifest;
pub use manifest::{ToolchainFileError, parse_toolchain_toml};
#[cfg(test)]
mod test_server;

/// Deadline of every request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Cap for `config.json` and an index file.
pub const INDEX_BODY_CAP: usize = 8 * 1024 * 1024;
/// Cap for one `.crate`.
pub const CRATE_BODY_CAP: usize = 50 * 1024 * 1024;

/// Why a cargo source operation failed. `ocx_mirror_error::cargo::classify_error`
/// maps each variant to a `MirrorError`: data refusals to 65, an
/// unreachable host to 69.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CargoSourceError {
    /// A grammar newtype was given a value outside its grammar.
    #[error("invalid {what} {value:?}: {reason}")]
    Invalid {
        what: &'static str,
        value: String,
        reason: &'static str,
    },
    /// The index file, `config.json` or the `.crate` is absent (404/410).
    #[error("not found: {0}")]
    NotFound(String),
    /// Index data or crate content that is malformed or refused by the fetch bounds: an
    /// unparseable line, a duplicate `vers`, a bad `dl`, a forbidden entry type.
    #[error("{0}")]
    Malformed(String),
    /// The `.crate` exceeds [`CRATE_BODY_CAP`], or unpacks past an unpack bound.
    #[error("{0}")]
    CrateTooLarge(String),
    /// The fetched `.crate` does not hash to the expected checksum.
    #[error("{0}")]
    ChecksumMismatch(String),
    /// `config.json` or an index file exceeds [`INDEX_BODY_CAP`] (availability).
    #[error("{0}")]
    IndexTooLarge(String),
    /// A redirect the fetch policy refuses; names the `Location` host.
    #[error("refused redirect to {host}")]
    Redirect { host: String },
    /// Host unreachable, 5xx, 401/403 or timeout.
    #[error("{0}")]
    Unavailable(String),
}

/// Reject a Windows device name (`con`, `prn`, `aux`, `nul`, `com1`-`com9`,
/// `lpt1`-`lpt9`), case-insensitively.
fn is_windows_device_name(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || ((lower.starts_with("com") || lower.starts_with("lpt"))
            && matches!(lower.as_bytes(), [_, _, _, b'1'..=b'9']))
}

/// `[first][rest]{0,63}` over ASCII predicates.
fn ident(s: &str, first: fn(u8) -> bool, rest: fn(u8) -> bool) -> bool {
    match s.as_bytes().split_first() {
        Some((&head, tail)) => tail.len() < 64 && first(head) && tail.iter().all(|&b| rest(b)),
        None => false,
    }
}

fn alnum_us(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn alnum_us_dash(b: u8) -> bool {
    alnum_us(b) || b == b'-'
}

fn feature_rest(b: u8) -> bool {
    alnum_us(b) || matches!(b, b'+' | b'.' | b'-')
}

fn feature_part(s: &str) -> bool {
    ident(s, alnum_us, feature_rest)
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn channel_ok(s: &str) -> bool {
    if matches!(s, "stable" | "beta" | "nightly") {
        return true;
    }
    if let Some(date) = s.strip_prefix("nightly-") {
        let parts: Vec<&str> = date.split('-').collect();
        return matches!(parts.as_slice(), [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2
            && all_digits(y) && all_digits(m) && all_digits(d));
    }
    let parts: Vec<&str> = s.split('.').collect();
    matches!(parts.len(), 2 | 3) && parts.iter().all(|p| all_digits(p))
}

macro_rules! grammar_newtype {
    ($(#[$doc:meta])* $name:ident, $what:literal, $check:expr, $reason:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<&str> for $name {
            type Error = CargoSourceError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                let check: fn(&str) -> bool = $check;
                if check(value) {
                    Ok(Self(value.to_owned()))
                } else {
                    Err(CargoSourceError::Invalid {
                        what: $what,
                        value: value.to_owned(),
                        reason: $reason,
                    })
                }
            }
        }

        impl TryFrom<String> for $name {
            type Error = CargoSourceError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::try_from(value.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = CargoSourceError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::try_from(value)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                Self::try_from(raw).map_err(serde::de::Error::custom)
            }
        }
    };
}

grammar_newtype!(
    /// A crate name: `^[A-Za-z][A-Za-z0-9_-]{0,63}$`, not a Windows device name.
    CrateName,
    "crate name",
    |s| ident(s, |b| b.is_ascii_alphabetic(), alnum_us_dash) && !is_windows_device_name(s),
    "must match ^[A-Za-z][A-Za-z0-9_-]{0,63}$ and not be a Windows device name"
);

grammar_newtype!(
    /// A binary target name: `^[A-Za-z0-9_][A-Za-z0-9_-]{0,63}$`, not a Windows device name.
    BinName,
    "bin name",
    |s| ident(s, alnum_us, alnum_us_dash) && !is_windows_device_name(s),
    "must match ^[A-Za-z0-9_][A-Za-z0-9_-]{0,63}$ and not be a Windows device name"
);

grammar_newtype!(
    /// A cargo feature, optionally `dep/feature` shaped.
    CargoFeature,
    "cargo feature",
    |s| match s.split_once('/') {
        Some((a, b)) => feature_part(a) && feature_part(b),
        None => feature_part(s),
    },
    "must be a feature name, optionally of the form name/feature"
);

grammar_newtype!(
    /// A rustup channel: `stable`, `beta`, `nightly[-YYYY-MM-DD]` or `N.N[.N]`.
    /// Host-qualified toolchain names are not constructible.
    RustChannel,
    "rust channel",
    channel_ok,
    "must be stable, beta, nightly[-YYYY-MM-DD] or a version such as 1.89.0"
);

/// Hosts the operator authored (`source.index`, `url_rewrite.to`): private
/// addresses are allowed for them and credentials may be attached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedHosts(Vec<String>);

impl TrustedHosts {
    pub fn new(hosts: impl IntoIterator<Item = String>) -> Self {
        Self(hosts.into_iter().map(|h| h.to_ascii_lowercase()).collect())
    }

    pub fn contains(&self, host: &str) -> bool {
        self.0.iter().any(|h| h.eq_ignore_ascii_case(host))
    }
}

/// One non-yanked version from a crate's sparse-index file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateVersion {
    pub version: semver::Version,
    /// 64 lowercase hex characters, from the index's `cksum`.
    pub cksum: String,
    /// The index `features` map with `features2` merged in.
    pub features: BTreeMap<String, Vec<String>>,
    /// The rendered `dl` URL: `https`, no userinfo.
    pub dl_url: Url,
}

/// One `[[bin]]` target of a scanned crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestBin {
    pub name: BinName,
    pub required_features: Vec<String>,
}

/// What [`scan_crate`] reads out of a `.crate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateManifest {
    /// Implicit and explicit bin targets.
    pub bins: Vec<ManifestBin>,
    /// `package.rust-version`, verbatim.
    pub rust_version: Option<String>,
    /// `<crate>-<vers>/Cargo.lock` is present.
    pub has_lock: bool,
    /// Channel from a package-root `rust-toolchain.toml` / `rust-toolchain`
    /// `None` when absent.
    pub toolchain_channel: Option<RustChannel>,
}

/// What [`unpack_crate`] left out of `dest`: package-root `.cargo/` and
/// `rust-toolchain{,.toml}`, named so `prepare` can warn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnpackReport {
    /// Paths relative to the package root, e.g. `.cargo`, `rust-toolchain.toml`.
    pub skipped: Vec<String>,
}

/// Where a resolved channel came from (`versions[].cargo.channel_origin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelOrigin {
    Spec,
    ToolchainFile,
    Source,
    Default,
}

impl ChannelOrigin {
    /// The wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spec => "spec",
            Self::ToolchainFile => "toolchain_file",
            Self::Source => "source",
            Self::Default => "default",
        }
    }
}

/// A channel and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedChannel {
    pub channel: RustChannel,
    pub origin: ChannelOrigin,
}

/// Channel resolution: `cargo.channel`, then the spec's
/// `cargo.toolchain_file` channel, then the crate's own toolchain file, then
/// `stable`. First match wins.
pub fn resolve_channel(
    spec_channel: Option<&RustChannel>,
    spec_toolchain_file_channel: Option<&RustChannel>,
    manifest: &CrateManifest,
) -> ResolvedChannel {
    let picked = spec_channel
        .map(|c| (c, ChannelOrigin::Spec))
        .or_else(|| spec_toolchain_file_channel.map(|c| (c, ChannelOrigin::ToolchainFile)))
        .or_else(|| manifest.toolchain_channel.as_ref().map(|c| (c, ChannelOrigin::Source)));
    match picked {
        Some((channel, origin)) => ResolvedChannel {
            channel: channel.clone(),
            origin,
        },
        None => ResolvedChannel {
            channel: RustChannel("stable".to_owned()),
            origin: ChannelOrigin::Default,
        },
    }
}

/// List the crate's non-yanked versions from the sparse index.
///
/// `client` must be built with `redirect::Policy::none()` (the SSRF-floored
/// client of `ocx_mirror_http` is): a redirect is refused as
/// [`CargoSourceError::Redirect`] only when the client hands the 3xx back, and
/// a following client would defeat that. Each request gets its own 30 s
/// deadline and an 8 MiB body cap.
///
/// # Errors
///
/// 404 of `config.json` or the index file is `NotFound`; malformed index data
/// is `Malformed`; unreachable, 5xx, 401/403, timeout is `Unavailable`; an
/// oversize body is `IndexTooLarge`; a 3xx is `Redirect`.
pub async fn list_versions(
    client: &reqwest::Client,
    index: &Url,
    name: &CrateName,
) -> Result<Vec<CrateVersion>, CargoSourceError> {
    discovery::list_versions(client, index, name).await
}

/// A `.crate` whose SHA-256 was compared with the checksum its caller expected.
/// Only [`fetch_crate_verified`] and [`VerifiedCrate::verify`] make one.
#[derive(Debug)]
pub struct VerifiedCrate(Vec<u8>);

impl VerifiedCrate {
    /// Compare the SHA-256 of `bytes` with `expected_sha256` (lowercase hex).
    ///
    /// # Errors
    ///
    /// `ChecksumMismatch` (65) when they differ.
    pub fn verify(bytes: Vec<u8>, expected_sha256: &str) -> Result<Self, CargoSourceError> {
        if ocx_oci::Algorithm::Sha256
            .hash(&bytes)
            .hex()
            .eq_ignore_ascii_case(expected_sha256)
        {
            Ok(Self(bytes))
        } else {
            Err(CargoSourceError::ChecksumMismatch(format!(
                "the downloaded .crate does not match the expected checksum (sha256:{expected_sha256})"
            )))
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// Fetch one `.crate` under the redirect, credential and size rules, then
/// compare the SHA-256 of the body with `expected_sha256` (lowercase hex, the
/// index's `cksum`) before anything reads it.
///
/// `client` must be the SSRF-floored client ([`floored_client`]): redirects are
/// followed here, by hand, at most 5 hops, so each hop passes the floor's
/// resolver and a re-check of its scheme (https), userinfo and, for a
/// non-trusted IP literal, its range. Credentials are attached only to the
/// first request, and only when its host is trusted: none follows a redirect.
///
/// # Errors
///
/// 404/410 is `NotFound`; a refused or over-long redirect is `Redirect`; an
/// oversize body is `CrateTooLarge`; unreachable, 5xx, 401/403, timeout or a
/// cut body is `Unavailable`; an initial URL that is not https is `Malformed`;
/// a body that does not hash to `expected_sha256` is `ChecksumMismatch`.
pub async fn fetch_crate_verified(
    client: &reqwest::Client,
    url: &Url,
    trusted_hosts: &TrustedHosts,
    expected_sha256: &str,
) -> Result<VerifiedCrate, CargoSourceError> {
    fetch::fetch_crate_verified(client, url, trusted_hosts, true, expected_sha256).await
}

/// The SSRF-floored client the `.crate` fetch needs: `redirect::Policy::none()`,
/// the dial-time floor and a 30 s connect and request bound, with `hosts`
/// as the trusted set.
///
/// # Errors
///
/// `Unavailable` when the client cannot be built.
pub fn floored_client(hosts: &[String]) -> Result<reqwest::Client, CargoSourceError> {
    ocx_mirror_http::ssrf_floored_client(
        None,
        hosts,
        std::sync::Arc::new(ocx_oci::ssrf::ProxyRules::from_system()),
        REQUEST_TIMEOUT,
        REQUEST_TIMEOUT,
    )
    .map_err(|e| CargoSourceError::Unavailable(e.to_string()))
}

/// Scan a verified `.crate` in memory under the scan bounds (sync; callers wrap
/// in `spawn_blocking`). Taking [`VerifiedCrate`] keeps unchecked bytes out of the reader.
///
/// # Errors
///
/// Every bound or path violation is `Malformed` or `CrateTooLarge` (65).
pub fn scan_crate(
    crate_file: &VerifiedCrate,
    name: &CrateName,
    version: &semver::Version,
) -> Result<CrateManifest, CargoSourceError> {
    manifest::build(&archive::scan(
        crate_file.as_bytes(),
        name,
        version,
        &archive::Limits::DEFAULT,
    )?)
}

/// Unpack a `.crate` into `dest` with the same reader and bounds as [`scan_crate`].
///
/// # Errors
///
/// As [`scan_crate`]; also `Malformed` when a path under `dest` exists as a
/// symlink or the file cannot be created. Writes only inside `dest`.
pub fn unpack_crate(
    crate_file: &VerifiedCrate,
    name: &CrateName,
    version: &semver::Version,
    dest: &Path,
) -> Result<UnpackReport, CargoSourceError> {
    archive::unpack(crate_file.as_bytes(), name, version, dest, &archive::Limits::DEFAULT)
}

/// The bins a build with these features produces (`expected_bins`).
///
/// # Errors
///
/// `Malformed` (65) for a missing `Cargo.lock`, a crate with no bins, a
/// requested feature absent from `index_features` that is not of `x/y` form,
/// or an empty expected set.
pub fn expected_bins(
    manifest: &CrateManifest,
    index_features: &BTreeMap<String, Vec<String>>,
    features: &[CargoFeature],
    no_default_features: bool,
) -> Result<Vec<BinName>, CargoSourceError> {
    let refuse = |msg: String| Err(CargoSourceError::Malformed(msg));
    if !manifest.has_lock {
        return refuse("the crate ships no Cargo.lock".into());
    }
    if manifest.bins.is_empty() {
        return refuse("the crate has no bin targets".into());
    }
    for f in features {
        if !f.as_str().contains('/') && !index_features.contains_key(f.as_str()) {
            return refuse(format!("feature {f} is not defined by the crate"));
        }
    }
    let mut enabled: BTreeSet<&str> = BTreeSet::new();
    let mut work: Vec<&str> = features.iter().map(CargoFeature::as_str).collect();
    if !no_default_features {
        work.push("default");
    }
    while let Some(f) = work.pop() {
        if let Some((dep, _)) = f.split_once('/') {
            // `x?/y` is weak: it enables `x/y` only, never `x`.
            enabled.insert(f);
            if !dep.ends_with('?') && enabled.insert(dep) {
                work.extend(index_features.get(dep).into_iter().flatten().map(String::as_str));
            }
        } else if !f.starts_with("dep:") && enabled.insert(f) {
            work.extend(index_features.get(f).into_iter().flatten().map(String::as_str));
        }
    }
    let expected: Vec<BinName> = manifest
        .bins
        .iter()
        .filter(|b| b.required_features.iter().all(|r| enabled.contains(r.as_str())))
        .map(|b| b.name.clone())
        .collect();
    if expected.is_empty() {
        return refuse("no bin is built by the selected features".into());
    }
    Ok(expected)
}

/// Refuse a crate whose `rust-version` is above the resolved channel, when that
/// channel is a version (`stable`, `beta` and `nightly` are not compared).
///
/// # Errors
///
/// `Malformed` (65) when the `rust-version` is above the channel or does not parse.
pub fn check_rust_version(manifest: &CrateManifest, channel: &ResolvedChannel) -> Result<(), CargoSourceError> {
    let Some(required) = manifest.rust_version.as_deref() else {
        return Ok(());
    };
    let minor = |s: &str| -> Option<(u64, u64)> {
        let mut parts = s.split('.');
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
    };
    let have = channel.channel.as_str();
    if !have.starts_with(|c: char| c.is_ascii_digit()) {
        return Ok(());
    }
    let need = minor(required)
        .ok_or_else(|| CargoSourceError::Malformed(format!("package.rust-version {required:?} does not parse")))?;
    // Both are digits-and-dots by grammar; compare major.minor, so channel
    // `1.89` (any 1.89.x) satisfies `rust-version = "1.89.1"`.
    match minor(have) {
        Some(have_mm) if need > have_mm => Err(CargoSourceError::Malformed(format!(
            "package.rust-version {required} is above the channel {have}"
        ))),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "cargo/tests.rs"]
mod tests;
