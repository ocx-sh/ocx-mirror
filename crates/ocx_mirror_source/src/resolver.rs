// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

pub mod asset_resolution;

use std::collections::{HashMap, HashSet};

use ocx_oci::Platform;
use regex::Regex;
use url::Url;

use asset_resolution::{AmbiguousAsset, AssetResolution, ResolvedPlatformAsset};

use crate::VersionInfo;
use crate::url_index::SbomRef;

/// Resolve assets for each platform using the configured regex patterns.
///
/// Takes the whole [`VersionInfo`] rather than its asset map: the
/// publisher-declared digest is keyed by the same asset name the regex picked,
/// and stamping it here is the only place both are in scope.
///
/// For each platform, all patterns are applied against all asset names.
/// - 0 matches → platform absent (skipped, not an error)
/// - 1 distinct asset → resolved
/// - 2+ distinct assets → ambiguous (error)
pub fn resolve_assets(version: &VersionInfo, patterns: &HashMap<Platform, Vec<Regex>>) -> AssetResolution {
    let mut resolved = Vec::new();
    let mut ambiguous = Vec::new();

    for (platform, regexes) in patterns {
        let mut matched: HashSet<String> = HashSet::new();

        for regex in regexes {
            for asset_name in version.assets.keys() {
                if regex.is_match(asset_name) {
                    matched.insert(asset_name.clone());
                }
            }
        }

        match matched.len() {
            0 => {} // Platform absent for this version — skip silently
            1 => {
                let asset_name = matched.into_iter().next().expect("len checked above");
                let url = version.assets[&asset_name].clone();
                let digest = version.asset_digests.get(&asset_name).cloned();
                resolved.push(ResolvedPlatformAsset {
                    platform: platform.clone(),
                    asset_name,
                    url,
                    digest,
                    sbom: None,
                });
            }
            _ => {
                ambiguous.push(AmbiguousAsset {
                    platform: platform.clone(),
                    matched_assets: matched.into_iter().collect(),
                });
            }
        }
    }

    if ambiguous.is_empty() {
        AssetResolution::Resolved(resolved)
    } else {
        AssetResolution::Ambiguous(ambiguous)
    }
}

/// Compiled `sbom.assets` patterns: `platforms[P]` replaces `default` for `P`.
#[derive(Debug, Clone, Default)]
pub struct SbomAssetPatterns {
    pub default: Vec<Regex>,
    pub platforms: HashMap<Platform, Vec<Regex>>,
}

impl SbomAssetPatterns {
    fn for_platform(&self, platform: &Platform) -> &[Regex] {
        self.platforms.get(platform).unwrap_or(&self.default)
    }
}

/// Fill [`ResolvedPlatformAsset::sbom`] with each platform's upstream SBOM.
///
/// url-index first (the platform's asset-level `sbom`, else the version's),
/// then `sbom.assets` matched against the asset names like `assets:`. Both
/// naming one platform, or `sbom.assets` matching 2+ assets, is an `Err` with
/// the message the caller wraps in `SbomAmbiguous`; it fails the version.
pub fn resolve_sboms(
    version: &VersionInfo,
    platforms: &mut [ResolvedPlatformAsset],
    patterns: &SbomAssetPatterns,
) -> Result<(), String> {
    for resolved in platforms {
        let from_index = version
            .sboms
            .get(&resolved.asset_name)
            .or(version.sbom_default.as_ref());
        if let Some(index) = from_index {
            refuse_userinfo(index.url(), &resolved.platform)?;
        }
        let regexes = patterns.for_platform(&resolved.platform);
        let mut matched: Vec<&String> = version
            .assets
            .keys()
            .filter(|name| regexes.iter().any(|re| re.is_match(name)))
            .collect();
        matched.sort();
        resolved.sbom = match (matched.as_slice(), from_index) {
            ([], index) => index.cloned(),
            ([name], None) => {
                let digest = version.asset_digests.get(*name).and_then(|d| d.strip_prefix("sha256:"));
                let url = version.assets[*name].to_string();
                refuse_userinfo(&url, &resolved.platform)?;
                Some(match digest {
                    Some(sha256) => SbomRef::Verified {
                        url,
                        sha256: sha256.to_string(),
                    },
                    None => SbomRef::Url(url),
                })
            }
            ([name], Some(index)) => {
                return Err(format!(
                    "two upstream SBOMs for {}: {} and {name}",
                    resolved.platform,
                    index.url()
                ));
            }
            (many, _) => {
                return Err(format!(
                    "sbom.assets matched {} assets for {}: {}",
                    many.len(),
                    resolved.platform,
                    many.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
                ));
            }
        };
    }
    Ok(())
}

/// An SBOM is fetched anonymously, so a reference carrying user information is
/// refused here, before it reaches an error text or `plan.json` (CWE-532). The
/// message never names the URL.
fn refuse_userinfo(url: &str, platform: &Platform) -> Result<(), String> {
    match Url::parse(url) {
        Ok(parsed) if !parsed.username().is_empty() || parsed.password().is_some() => Err(format!(
            "the upstream SBOM URL for {platform} carries user information; an upstream SBOM is fetched anonymously"
        )),
        Ok(_) => Ok(()),
        Err(_) => Err(format!("the upstream SBOM URL for {platform} does not parse")),
    }
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn re(s: &str) -> Regex {
        Regex::new(s).unwrap()
    }

    fn platform(s: &str) -> Platform {
        s.parse().unwrap()
    }

    /// A version carrying just the asset map — no source here declares a
    /// digest, so every resolution below stamps `None`.
    fn info(assets: HashMap<String, Url>) -> VersionInfo {
        VersionInfo {
            version: "1.0.0".to_string(),
            assets,
            asset_digests: HashMap::new(),
            is_prerelease: false,
            sboms: HashMap::new(),
            sbom_default: None,
        }
    }

    fn sbom_version(assets: &[&str], sboms: &[(&str, &str)], default: Option<&str>) -> VersionInfo {
        let mut v = info(
            assets
                .iter()
                .map(|a| (a.to_string(), url(&format!("https://example.com/{a}"))))
                .collect(),
        );
        v.sboms = sboms
            .iter()
            .map(|(a, u)| (a.to_string(), SbomRef::Url(u.to_string())))
            .collect();
        v.sbom_default = default.map(|u| SbomRef::Url(u.to_string()));
        v
    }

    fn one(p: &str, asset: &str) -> Vec<ResolvedPlatformAsset> {
        vec![ResolvedPlatformAsset {
            platform: platform(p),
            asset_name: asset.to_string(),
            url: url(&format!("https://example.com/{asset}")),
            digest: None,
            sbom: None,
        }]
    }

    fn pats(default: &[&str], platforms: &[(&str, &[&str])]) -> SbomAssetPatterns {
        SbomAssetPatterns {
            default: default.iter().map(|s| re(s)).collect(),
            platforms: platforms
                .iter()
                .map(|(p, rs)| (platform(p), rs.iter().map(|s| re(s)).collect()))
                .collect(),
        }
    }

    #[test]
    fn sbom_url_index_asset_level_wins_over_version_level() {
        let v = sbom_version(
            &["t.tgz"],
            &[("t.tgz", "https://x/asset.json")],
            Some("https://x/ver.json"),
        );
        let mut p = one("linux/amd64", "t.tgz");
        resolve_sboms(&v, &mut p, &SbomAssetPatterns::default()).unwrap();
        assert_eq!(p[0].sbom, Some(SbomRef::Url("https://x/asset.json".into())));
    }

    #[test]
    fn sbom_version_level_used_when_asset_has_none() {
        let v = sbom_version(&["t.tgz"], &[], Some("https://x/ver.json"));
        let mut p = one("linux/amd64", "t.tgz");
        resolve_sboms(&v, &mut p, &SbomAssetPatterns::default()).unwrap();
        assert_eq!(p[0].sbom, Some(SbomRef::Url("https://x/ver.json".into())));
    }

    #[test]
    fn sbom_none_anywhere_stays_none() {
        let v = sbom_version(&["t.tgz", "t.cdx.json"], &[], None);
        let mut p = one("linux/amd64", "t.tgz");
        resolve_sboms(&v, &mut p, &pats(&["nomatch"], &[])).unwrap();
        assert_eq!(p[0].sbom, None);
    }

    #[test]
    fn sbom_assets_single_match_becomes_the_asset_url_with_known_digest() {
        let mut v = sbom_version(&["t.tgz", "t.cdx.json"], &[], None);
        v.asset_digests.insert("t.cdx.json".into(), "sha256:abc".into());
        let mut p = one("linux/amd64", "t.tgz");
        resolve_sboms(&v, &mut p, &pats(&[r"\.cdx\.json$"], &[])).unwrap();
        assert_eq!(
            p[0].sbom,
            Some(SbomRef::Verified {
                url: "https://example.com/t.cdx.json".into(),
                sha256: "abc".into()
            })
        );
        v.asset_digests.clear();
        resolve_sboms(&v, &mut p, &pats(&[r"\.cdx\.json$"], &[])).unwrap();
        assert_eq!(p[0].sbom, Some(SbomRef::Url("https://example.com/t.cdx.json".into())));
    }

    #[test]
    fn sbom_assets_two_matches_is_an_error_naming_both() {
        let v = sbom_version(&["t.tgz", "a.cdx.json", "b.cdx.json"], &[], None);
        let mut p = one("linux/amd64", "t.tgz");
        let err = resolve_sboms(&v, &mut p, &pats(&[r"\.cdx\.json$"], &[])).unwrap_err();
        assert_eq!(
            err,
            "sbom.assets matched 2 assets for linux/amd64: a.cdx.json, b.cdx.json"
        );
    }

    #[test]
    fn sbom_platform_override_replaces_default() {
        let v = sbom_version(&["t.tgz", "a.cdx.json", "b.spdx.json"], &[], None);
        let patterns = pats(&[r"a\.cdx"], &[("linux/arm64", &[r"b\.spdx"])]);
        let mut amd = one("linux/amd64", "t.tgz");
        let mut arm = one("linux/arm64", "t.tgz");
        resolve_sboms(&v, &mut amd, &patterns).unwrap();
        resolve_sboms(&v, &mut arm, &patterns).unwrap();
        assert_eq!(amd[0].sbom.as_ref().unwrap().url(), "https://example.com/a.cdx.json");
        assert_eq!(arm[0].sbom.as_ref().unwrap().url(), "https://example.com/b.spdx.json");
    }

    #[test]
    fn sbom_reference_with_user_information_is_refused_without_echoing_it() {
        let secret = "sbom-secret-pw";
        // The second does not parse (a `/` in the password ends the authority), so a
        // parse failure is refused too rather than let through unchecked.
        for userinfo in [
            format!("https://sbom-user:{secret}@x/ver.json"),
            format!("https://sbom-user:a/{secret}@x/ver.json"),
        ] {
            // url-index reference alone, and in conflict with an `sbom.assets` match.
            for patterns in [pats(&["nomatch"], &[]), pats(&[r"\.cdx\.json$"], &[])] {
                let v = sbom_version(&["t.tgz", "a.cdx.json"], &[], Some(&userinfo));
                let mut p = one("linux/amd64", "t.tgz");
                let err = resolve_sboms(&v, &mut p, &patterns).unwrap_err();
                assert!(!err.contains(secret) && !err.contains("sbom-user"), "{err}");
                assert!(p[0].sbom.is_none());
            }
        }
        // an asset URL carrying user information
        let mut v = sbom_version(&["t.tgz"], &[], None);
        v.assets.insert(
            "a.cdx.json".into(),
            url(&format!("https://sbom-user:{secret}@x/a.cdx.json")),
        );
        let mut p = one("linux/amd64", "t.tgz");
        let err = resolve_sboms(&v, &mut p, &pats(&[r"\.cdx\.json$"], &[])).unwrap_err();
        assert!(!err.contains(secret) && !err.contains("sbom-user"), "{err}");
    }

    #[test]
    fn sbom_url_index_and_assets_conflict_names_both() {
        let v = sbom_version(&["t.tgz", "a.cdx.json"], &[], Some("https://x/ver.json"));
        let mut p = one("linux/amd64", "t.tgz");
        let err = resolve_sboms(&v, &mut p, &pats(&[r"\.cdx\.json$"], &[])).unwrap_err();
        assert_eq!(
            err,
            "two upstream SBOMs for linux/amd64: https://x/ver.json and a.cdx.json"
        );
    }

    #[test]
    fn single_pattern_single_match() {
        let mut assets = HashMap::new();
        assets.insert(
            "tool-linux-amd64.tar.gz".to_string(),
            url("https://example.com/tool-linux-amd64.tar.gz"),
        );
        assets.insert(
            "tool-darwin-arm64.tar.gz".to_string(),
            url("https://example.com/tool-darwin-arm64.tar.gz"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(platform("linux/amd64"), vec![re(r"tool-linux-amd64\.tar\.gz")]);
        patterns.insert(platform("darwin/arm64"), vec![re(r"tool-darwin-arm64\.tar\.gz")]);

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(resolved) => {
                assert_eq!(resolved.len(), 2);
                let linux = resolved.iter().find(|r| r.platform == platform("linux/amd64")).unwrap();
                assert_eq!(linux.asset_name, "tool-linux-amd64.tar.gz");
                let darwin = resolved
                    .iter()
                    .find(|r| r.platform == platform("darwin/arm64"))
                    .unwrap();
                assert_eq!(darwin.asset_name, "tool-darwin-arm64.tar.gz");
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }

    #[test]
    fn multiple_patterns_same_asset_deduplicates() {
        let mut assets = HashMap::new();
        assets.insert(
            "tool-linux-x86_64.tar.gz".to_string(),
            url("https://example.com/tool.tar.gz"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(
            platform("linux/amd64"),
            vec![re(r"tool-linux-x86_64\.tar\.gz"), re(r"tool-linux-.*\.tar\.gz")],
        );

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(resolved) => {
                assert_eq!(resolved.len(), 1);
                assert_eq!(resolved[0].asset_name, "tool-linux-x86_64.tar.gz");
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }

    #[test]
    fn multiple_patterns_different_assets_ambiguous() {
        let mut assets = HashMap::new();
        assets.insert(
            "tool-linux-amd64.tar.gz".to_string(),
            url("https://example.com/a.tar.gz"),
        );
        assets.insert(
            "tool-linux-x86_64.tar.gz".to_string(),
            url("https://example.com/b.tar.gz"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(
            platform("linux/amd64"),
            vec![re(r"tool-linux-amd64\.tar\.gz"), re(r"tool-linux-x86_64\.tar\.gz")],
        );

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(_) => panic!("Expected ambiguous"),
            AssetResolution::Ambiguous(amb) => {
                assert_eq!(amb.len(), 1);
                assert_eq!(amb[0].platform, platform("linux/amd64"));
                assert_eq!(amb[0].matched_assets.len(), 2);
            }
        }
    }

    #[test]
    fn libc_variants_resolve_independently() {
        // Two libc variants share os/arch but are distinct Platform keys, each
        // with its own pattern list — they resolve to their own asset with no
        // ambiguity.
        let mut assets = HashMap::new();
        assets.insert(
            "cpython-3.12-gnu.tar.zst".to_string(),
            url("https://example.com/cpython-3.12-gnu.tar.zst"),
        );
        assets.insert(
            "cpython-3.12-musl.tar.zst".to_string(),
            url("https://example.com/cpython-3.12-musl.tar.zst"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(
            platform("linux/amd64+libc.glibc"),
            vec![re(r"cpython-.*-gnu\.tar\.zst")],
        );
        patterns.insert(
            platform("linux/amd64+libc.musl"),
            vec![re(r"cpython-.*-musl\.tar\.zst")],
        );

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(resolved) => {
                assert_eq!(resolved.len(), 2);
                let glibc = resolved
                    .iter()
                    .find(|r| r.platform == platform("linux/amd64+libc.glibc"))
                    .unwrap();
                assert_eq!(glibc.asset_name, "cpython-3.12-gnu.tar.zst");
                let musl = resolved
                    .iter()
                    .find(|r| r.platform == platform("linux/amd64+libc.musl"))
                    .unwrap();
                assert_eq!(musl.asset_name, "cpython-3.12-musl.tar.zst");
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }

    #[test]
    fn zero_matches_platform_absent() {
        let mut assets = HashMap::new();
        assets.insert(
            "tool-linux-amd64.tar.gz".to_string(),
            url("https://example.com/tool.tar.gz"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(platform("linux/amd64"), vec![re(r"tool-linux-amd64\.tar\.gz")]);
        patterns.insert(platform("darwin/arm64"), vec![re(r"tool-darwin-arm64\.tar\.gz")]);

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(resolved) => {
                assert_eq!(resolved.len(), 1);
                assert_eq!(resolved[0].platform, platform("linux/amd64"));
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }

    #[test]
    fn universal_binary_same_url_different_platforms() {
        let mut assets = HashMap::new();
        assets.insert(
            "tool-macos-universal.tar.gz".to_string(),
            url("https://example.com/tool-macos-universal.tar.gz"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(platform("darwin/amd64"), vec![re(r"tool-macos-universal\.tar\.gz")]);
        patterns.insert(platform("darwin/arm64"), vec![re(r"tool-macos-universal\.tar\.gz")]);

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(resolved) => {
                assert_eq!(resolved.len(), 2);
                // Both platforms resolve to the same asset
                for r in &resolved {
                    assert_eq!(r.asset_name, "tool-macos-universal.tar.gz");
                }
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }

    #[test]
    fn a_declared_digest_is_stamped_onto_the_resolved_asset() {
        // The carrier: whatever the source declared for the asset name the
        // regex picked travels with the URL. An asset with no declared digest
        // stays `None` — that is every source's state until WP-A fills them.
        let mut assets = HashMap::new();
        assets.insert(
            "tool-linux-amd64.tar.gz".to_string(),
            url("https://example.com/a.tar.gz"),
        );
        assets.insert(
            "tool-darwin-arm64.tar.gz".to_string(),
            url("https://example.com/b.tar.gz"),
        );

        let mut asset_digests = HashMap::new();
        asset_digests.insert("tool-linux-amd64.tar.gz".to_string(), "sha256:abc".to_string());

        let version = VersionInfo {
            version: "1.0.0".to_string(),
            assets,
            asset_digests,
            is_prerelease: false,
            sboms: HashMap::new(),
            sbom_default: None,
        };

        let mut patterns = HashMap::new();
        patterns.insert(platform("linux/amd64"), vec![re(r"tool-linux-amd64\.tar\.gz")]);
        patterns.insert(platform("darwin/arm64"), vec![re(r"tool-darwin-arm64\.tar\.gz")]);

        match resolve_assets(&version, &patterns) {
            AssetResolution::Resolved(resolved) => {
                let linux = resolved.iter().find(|r| r.platform == platform("linux/amd64")).unwrap();
                assert_eq!(linux.digest.as_deref(), Some("sha256:abc"));
                let darwin = resolved
                    .iter()
                    .find(|r| r.platform == platform("darwin/arm64"))
                    .unwrap();
                assert_eq!(darwin.digest, None);
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }

    #[test]
    fn cmake_naming_convention_old_and_new() {
        let mut assets = HashMap::new();
        assets.insert(
            "cmake-3.28.0-linux-x86_64.tar.gz".to_string(),
            url("https://example.com/cmake-3.28.0-linux-x86_64.tar.gz"),
        );

        let mut patterns = HashMap::new();
        patterns.insert(
            platform("linux/amd64"),
            vec![
                re(r"cmake-.*-linux-x86_64\.tar\.gz"),
                re(r"cmake-.*-Linux-x86_64\.tar\.gz"),
            ],
        );

        match resolve_assets(&info(assets), &patterns) {
            AssetResolution::Resolved(resolved) => {
                assert_eq!(resolved.len(), 1);
                assert_eq!(resolved[0].asset_name, "cmake-3.28.0-linux-x86_64.tar.gz");
            }
            AssetResolution::Ambiguous(_) => panic!("Expected resolved"),
        }
    }
}
