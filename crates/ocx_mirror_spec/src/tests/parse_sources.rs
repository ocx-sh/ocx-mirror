// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::super::*;

/// Parse a spec whose only varying lines are `cascade` / `build_timestamp`,
/// for exercising [`MirrorSpec::cascade_without_build_stamp`].
fn spec_with(cascade: &str, build_timestamp: &str) -> MirrorSpec {
    let yaml = format!(
        r#"
name: gctest
target:
  registry: ocx.sh
  repository: gctest
source:
  type: github_release
  owner: o
  repo: r
  tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"
assets:
  linux/amd64:
    - "x\\.tar\\.gz"
cascade: {cascade}
build_timestamp: {build_timestamp}
"#
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn the_default_tag_pattern_reads_dotted_prereleases() {
    let source: Source = serde_yaml_ng::from_str("{type: github_release, owner: o, repo: r}").unwrap();
    let Source::GithubRelease { tag_pattern, .. } = source else {
        panic!("not a github_release source");
    };
    let pattern = regex::Regex::new(&tag_pattern).unwrap();
    let read = |tag: &str| {
        pattern.captures(tag).map(|found| {
            found
                .name("prerelease")
                .map_or(String::new(), |suffix| suffix.as_str().to_string())
        })
    };

    for (tag, prerelease) in [
        ("v1.0.0", ""),
        ("v1.0.0-rc1", "rc1"),
        ("v1.0.0-rc.1", "rc.1"),
        ("1.0.0-alpha.beta.2", "alpha.beta.2"),
    ] {
        assert_eq!(read(tag).as_deref(), Some(prerelease), "{tag}");
    }
    for tag in ["v1.0.0-rc.", "v1.0.0-.1", "v1.0.0-rc..1", "v1.0.0.1", "v1.0-rc.1"] {
        assert_eq!(read(tag), None, "{tag}");
    }
}

#[test]
fn cascade_without_build_stamp_flags_only_none_plus_cascade() {
    // The GC-unsafe combination: re-pointable cascade tags, no unique stamp.
    assert!(spec_with("true", "none").cascade_without_build_stamp());

    // A retained per-build tag keeps every digest reachable — safe.
    assert!(!spec_with("true", "date").cascade_without_build_stamp());
    assert!(!spec_with("true", "datetime").cascade_without_build_stamp());

    // No cascade means no rolling tag to re-point — safe even with `none`.
    assert!(!spec_with("false", "none").cascade_without_build_stamp());
}

#[test]
fn parse_github_release_spec() {
    let yaml = r#"
name: cmake
target:
  registry: ocx.sh
  repository: cmake
source:
  type: github_release
  owner: Kitware
  repo: CMake
  tag_pattern: "^v(?P<version>\\d+\\.\\d+\\.\\d+)$"
assets:
  linux/amd64:
    - "cmake-.*-linux-x86_64\\.tar\\.gz"
  linux/arm64:
    - "cmake-.*-linux-aarch64\\.tar\\.gz"
  darwin/amd64:
    - "cmake-.*-macos-universal\\.tar\\.gz"
  darwin/arm64:
    - "cmake-.*-macos-universal\\.tar\\.gz"
metadata:
  default: metadata/cmake.json
"#;

    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(spec.name, "cmake");
    assert_eq!(spec.target.registry, "ocx.sh");
    assert_eq!(spec.target.repository, "cmake");
    assert!(matches!(spec.source, Source::GithubRelease { .. }));
    assert_eq!(spec.build_timestamp, BuildTimestampFormat::Datetime);
    assert!(spec.cascade.enabled);
    assert!(!spec.skip_prereleases);
}

#[test]
fn parse_url_index_inline_spec() {
    let yaml = r#"
name: test-tool
target:
  registry: localhost:5000
  repository: test-tool
source:
  type: url_index
  versions:
    "1.0.0":
      assets:
        test-tool-1.0.0-linux-amd64.tar.gz: "https://example.com/test-tool-1.0.0-linux-amd64.tar.gz"
    "1.1.0":
      prerelease: true
      assets:
        test-tool-1.1.0-linux-amd64.tar.gz: "https://example.com/test-tool-1.1.0-linux-amd64.tar.gz"
assets:
  linux/amd64:
    - "test-tool-.*-linux-amd64\\.tar\\.gz"
build_timestamp: date
cascade: false
skip_prereleases: true
"#;

    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(spec.name, "test-tool");
    assert_eq!(spec.build_timestamp, BuildTimestampFormat::Date);
    assert!(!spec.cascade.enabled);
    assert!(spec.skip_prereleases);

    if let Source::UrlIndex(UrlIndexSource {
        mode: UrlIndexMode::Inline { versions },
        ..
    }) = &spec.source
    {
        assert_eq!(versions.len(), 2);
        assert!(versions["1.1.0"].prerelease);
    } else {
        panic!("Expected UrlIndex Inline source, got: {:?}", spec.source);
    }
}

#[test]
fn parse_url_index_remote_spec() {
    let yaml = r#"
name: test-tool
target:
  registry: localhost:5000
  repository: test-tool
source:
  type: url_index
  url: "https://example.com/versions.json"
assets:
  linux/amd64:
    - "test-tool-.*-linux-amd64\\.tar\\.gz"
"#;

    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    if let Source::UrlIndex(UrlIndexSource {
        mode: UrlIndexMode::Remote { url },
        ..
    }) = &spec.source
    {
        assert_eq!(url, "https://example.com/versions.json");
    } else {
        panic!("Expected UrlIndex Remote source, got: {:?}", spec.source);
    }
}

#[test]
fn unknown_key_under_source_is_refused() {
    // Before `deny_unknown_fields`, a stray key under `source:` was ignored
    // outright — which is how a spec can crawl the wrong thing for months
    // while its author reads the key they meant to set.
    let yaml = r#"
name: test-tool
target:
  registry: ocx.sh
  repository: test-tool
source:
  type: github_release
  owner: o
  repo: r
  download_base: "https://artifactory.example.com/"
assets:
  linux/amd64:
    - "x\\.tar\\.gz"
"#;

    let err = serde_yaml_ng::from_str::<MirrorSpec>(yaml)
        .expect_err("an unknown source key must be refused")
        .to_string();
    assert!(err.contains("unknown field `download_base`"), "{err}");
}

#[test]
fn parse_url_index_inline_object_asset() {
    let yaml = r#"
name: test-tool
target:
  registry: localhost:5000
  repository: test-tool
source:
  type: url_index
  versions:
    "1.0.0":
      assets:
        test-tool.tar.gz:
          url: "https://example.com/test-tool.tar.gz"
          sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
assets:
  linux/amd64:
    - "test-tool\\.tar\\.gz"
"#;

    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    let Source::UrlIndex(UrlIndexSource {
        mode: UrlIndexMode::Inline { versions },
        ..
    }) = &spec.source
    else {
        panic!("Expected UrlIndex Inline source, got: {:?}", spec.source);
    };
    let asset = &versions["1.0.0"].assets["test-tool.tar.gz"];
    assert_eq!(asset.url(), "https://example.com/test-tool.tar.gz");
    assert_eq!(
        asset.digest(),
        Some("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")
    );
}

#[test]
fn parse_url_index_inline_mixed_asset_forms() {
    // Additive, so a v1 document that digests one asset keeps the rest bare.
    let yaml = r#"
name: test-tool
target:
  registry: localhost:5000
  repository: test-tool
source:
  type: url_index
  versions:
    "1.0.0":
      assets:
        bare.tar.gz: "https://example.com/bare.tar.gz"
        checked.tar.gz:
          url: "https://example.com/checked.tar.gz"
          sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
assets:
  linux/amd64:
    - ".*\\.tar\\.gz"
"#;

    let spec: MirrorSpec = serde_yaml_ng::from_str(yaml).unwrap();
    let Source::UrlIndex(UrlIndexSource {
        mode: UrlIndexMode::Inline { versions },
        ..
    }) = &spec.source
    else {
        panic!("Expected UrlIndex Inline source, got: {:?}", spec.source);
    };
    let assets = &versions["1.0.0"].assets;
    assert_eq!(assets["bare.tar.gz"].digest(), None);
    assert!(assets["checked.tar.gz"].digest().is_some());
}
