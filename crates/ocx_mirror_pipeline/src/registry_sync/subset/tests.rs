// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The tag subset: which tags a `tags:` list selects and how the narrowed root
//! reads to the skip predicate.

use ocx_index::{CatalogEntryStatus, CatalogIndex, IndexStore, RootReadResult};
use ocx_oci::Algorithm;

use super::*;
use crate::registry_sync::index_write::should_skip;

const PACKAGE: &str = "tools/cmake";

fn with_tags(patterns: Option<&[&str]>) -> RegistrySource {
    RegistrySource {
        registry: "ghcr.io".to_string(),
        index: "https://index.example/".to_string(),
        as_name: None,
        include: Vec::new(),
        exclude: Vec::new(),
        trusted_hosts: Vec::new(),
        tags: patterns.map(|list| list.iter().map(|pattern| (*pattern).to_string()).collect()),
        platforms: None,
        index_signature: None,
        index_publishers: None,
        index_copy: Default::default(),
    }
}

fn digest(seed: &str) -> Digest {
    Algorithm::Sha256.hash(seed.as_bytes())
}

/// A root document over `tags`, as the index serves it.
fn root_bytes(tags: &[&str]) -> Vec<u8> {
    let tag_map: serde_json::Map<_, _> = tags
        .iter()
        .map(|tag| {
            (
                (*tag).to_string(),
                serde_json::json!({ "content": digest(tag).to_string() }),
            )
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "repository": "oci://registry.test/mirror/tools/cmake",
        "tags": tag_map,
    }))
    .expect("serialize root")
}

fn parse(raw: &[u8]) -> IndexRoot {
    serde_json::from_slice(raw).expect("parse root")
}

/// Whether `should_skip` skips a package whose destination holds `local` while
/// the source serves `upstream`, judged on `source`'s selected tags.
fn skipped(source: &RegistrySource, upstream: &[&str], local: &[&str]) -> bool {
    let source_raw = root_bytes(upstream);
    let source_root = parse(&source_raw);
    let local_raw = root_bytes(local);
    let local_result = RootReadResult {
        bytes: local_raw.clone(),
        root: parse(&local_raw),
        catalog_status: CatalogEntryStatus::NoCatalog,
    };
    let mut catalog = CatalogIndex::new();
    catalog.insert(PACKAGE.to_string(), IndexStore::root_catalog_entry(&local_raw));
    let selected = selected_root(source, &source_root);
    should_skip(PACKAGE, &source_raw, &selected, Some(&local_result), &catalog, None)
}

#[test]
fn an_absent_tags_list_selects_every_tag() {
    let source = with_tags(None);
    assert!(is_selected(&source, "3.28.1"));
    assert!(is_selected(&source, "latest"));
}

#[test]
fn one_glob_selects_the_tags_it_matches() {
    let source = with_tags(Some(&["3.*"]));
    assert!(is_selected(&source, "3.28.1"));
    assert!(!is_selected(&source, "4.0.0"));
}

#[test]
fn a_tag_is_selected_when_any_glob_matches() {
    let source = with_tags(Some(&["3.*", "latest"]));
    assert!(is_selected(&source, "3.28.1"));
    assert!(is_selected(&source, "latest"));
}

#[test]
fn a_tag_matching_no_glob_is_not_selected() {
    let source = with_tags(Some(&["3.*", "latest"]));
    assert!(!is_selected(&source, "nightly"));
}

#[test]
fn a_glob_matches_the_whole_tag() {
    let source = with_tags(Some(&["1.*"]));
    assert!(is_selected(&source, "1.0"));
    assert!(!is_selected(&source, "21.0"));
    assert!(!is_selected(&source, "x1.0"));
}

#[test]
fn an_empty_tags_list_selects_nothing() {
    assert!(!is_selected(&with_tags(Some(&[])), "latest"));
}

#[test]
fn an_unchanged_selection_is_skipped() {
    let source = with_tags(Some(&["3.*"]));
    assert!(skipped(&source, &["3.28.1", "3.29.0"], &["3.28.1", "3.29.0"]));
}

#[test]
fn a_narrowed_tags_list_skips_instead_of_copying_forever() {
    // Upstream added `4.0.0`, which `tags:` does not select and the
    // destination therefore never holds.
    let source = with_tags(Some(&["3.*"]));
    assert!(skipped(&source, &["3.28.1", "4.0.0"], &["3.28.1"]));
    // Without the subset the same state is a re-copy.
    assert!(!skipped(&with_tags(None), &["3.28.1", "4.0.0"], &["3.28.1"]));
}

#[test]
fn a_widened_tags_list_copies_the_newly_selected_tag() {
    let source = with_tags(Some(&["3.*", "4.*"]));
    assert!(!skipped(&source, &["3.28.1", "4.0.0"], &["3.28.1"]));
}

// ── platforms: ─────────────────────────────────────────────────────────────

fn with_platforms(platforms: Option<&[&str]>) -> RegistrySource {
    RegistrySource {
        platforms: platforms.map(|list| list.iter().map(|platform| (*platform).to_string()).collect()),
        ..with_tags(None)
    }
}

fn parsed(platform: &str) -> Platform {
    platform.parse().expect("platform")
}

#[test]
fn an_absent_platforms_list_filters_nothing() {
    assert_eq!(
        platform_filter(&with_platforms(None)).expect("filter"),
        PlatformFilter::All
    );
}

#[test]
fn a_platforms_list_becomes_the_parsed_platforms_in_order() {
    let filter = platform_filter(&with_platforms(Some(&["linux/arm64", "linux/amd64"]))).expect("filter");
    assert_eq!(
        filter,
        PlatformFilter::Only(vec![parsed("linux/arm64"), parsed("linux/amd64")])
    );
}

#[test]
fn an_unparsable_platform_is_a_spec_error() {
    let error = platform_filter(&with_platforms(Some(&["linux/amd64", "no-such"]))).expect_err("refused");
    assert!(matches!(error, MirrorError::SpecInvalid(_)), "{error:?}");
}

fn descriptor_json(seed: &str, platform: Option<(&str, &str)>) -> serde_json::Value {
    let mut descriptor = serde_json::json!({
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "digest": digest(seed).to_string(),
        "size": 423,
        "annotations": { "org.example.seed": seed },
    });
    if let Some((os, architecture)) = platform {
        descriptor["platform"] = serde_json::json!({ "architecture": architecture, "os": os });
    }
    descriptor
}

fn index_bytes(descriptors: &[serde_json::Value]) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": descriptors,
        "annotations": { "org.example.kept": "yes" },
    }))
    .expect("serialize")
}

fn filter(platforms: &[&str]) -> PlatformFilter {
    PlatformFilter::Only(platforms.iter().map(|platform| parsed(platform)).collect())
}

fn replaced(narrowed: Narrowed) -> serde_json::Value {
    let Narrowed::Replaced(bytes) = narrowed else {
        panic!("expected a replacement, got {narrowed:?}");
    };
    serde_json::from_slice(&bytes).expect("parse replacement")
}

#[test]
fn the_new_index_keeps_the_matching_descriptors_verbatim_and_in_order() {
    let linux_amd64 = descriptor_json("a", Some(("linux", "amd64")));
    let linux_arm64 = descriptor_json("b", Some(("linux", "arm64")));
    let darwin = descriptor_json("c", Some(("darwin", "arm64")));
    let upstream = index_bytes(&[darwin, linux_arm64.clone(), linux_amd64.clone()]);

    let index = replaced(narrow_index(&upstream, &filter(&["linux/amd64", "linux/arm64"])).expect("narrow"));

    let kept = index["manifests"].as_array().expect("manifests");
    assert_eq!(kept.len(), 2);
    assert_eq!(
        serde_json::to_string(&kept[0]).unwrap(),
        serde_json::to_string(&linux_arm64).unwrap()
    );
    assert_eq!(
        serde_json::to_string(&kept[1]).unwrap(),
        serde_json::to_string(&linux_amd64).unwrap()
    );
}

#[test]
fn the_new_index_keeps_every_other_top_level_member() {
    let upstream = index_bytes(&[
        descriptor_json("a", Some(("linux", "amd64"))),
        descriptor_json("c", Some(("darwin", "arm64"))),
    ]);
    let index = replaced(narrow_index(&upstream, &filter(&["linux/amd64"])).expect("narrow"));
    assert_eq!(index["schemaVersion"], 2);
    assert_eq!(index["mediaType"], "application/vnd.oci.image.index.v1+json");
    assert_eq!(index["annotations"]["org.example.kept"], "yes");
}

#[test]
fn one_matching_descriptor_is_still_an_image_index() {
    let upstream = index_bytes(&[
        descriptor_json("a", Some(("linux", "amd64"))),
        descriptor_json("c", Some(("darwin", "arm64"))),
    ]);
    let index = replaced(narrow_index(&upstream, &filter(&["linux/amd64"])).expect("narrow"));
    assert_eq!(index["mediaType"], "application/vnd.oci.image.index.v1+json");
    assert_eq!(index["manifests"].as_array().expect("manifests").len(), 1);
}

#[test]
fn every_descriptor_matching_leaves_the_upstream_bytes_alone() {
    let upstream = index_bytes(&[
        descriptor_json("a", Some(("linux", "amd64"))),
        descriptor_json("b", Some(("linux", "arm64"))),
    ]);
    assert_eq!(
        narrow_index(&upstream, &filter(&["linux/arm64", "linux/amd64", "darwin/arm64"])).expect("narrow"),
        Narrowed::Unchanged
    );
}

#[test]
fn no_matching_descriptor_is_no_match() {
    let upstream = index_bytes(&[descriptor_json("a", Some(("linux", "amd64")))]);
    assert_eq!(
        narrow_index(&upstream, &filter(&["windows/amd64"])).expect("narrow"),
        Narrowed::NoMatch {
            offered: vec![parsed("linux/amd64")]
        }
    );
}

#[test]
fn a_descriptor_without_a_platform_does_not_match() {
    let upstream = index_bytes(&[
        descriptor_json("attestation", None),
        descriptor_json("a", Some(("linux", "amd64"))),
    ]);
    let index = replaced(narrow_index(&upstream, &filter(&["linux/amd64"])).expect("narrow"));
    assert_eq!(index["manifests"].as_array().expect("manifests").len(), 1);
}

#[test]
fn a_single_manifest_is_not_an_index() {
    let manifest = serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": {}, "layers": [],
    }))
    .expect("serialize");
    assert_eq!(
        narrow_index(&manifest, &filter(&["linux/amd64"])).expect("narrow"),
        Narrowed::NotAnIndex
    );
}

#[test]
fn a_single_manifest_outside_platforms_is_skipped_before_the_copy() {
    let reason = single_manifest_skip(&filter(&["linux/amd64"]), Some(&parsed("darwin/arm64")));
    assert!(reason.is_some_and(|skip| skip.reason.contains("darwin/arm64")));
}

#[test]
fn a_single_manifest_inside_platforms_an_agnostic_one_and_an_index_stay() {
    let wanted = filter(&["linux/amd64"]);
    assert_eq!(single_manifest_skip(&wanted, Some(&parsed("linux/amd64"))), None);
    assert_eq!(single_manifest_skip(&wanted, Some(&Platform::Any)), None);
    assert_eq!(single_manifest_skip(&wanted, None), None);
}

// ── Near miss, exclusion and the offered-platform message ───────────────────

fn classify(source: &RegistrySource, offered: &[&str], unselected: usize) -> EmptyPackage {
    let offered: Vec<Platform> = offered.iter().map(|platform| parsed(platform)).collect();
    classify_empty(
        "e2e/release",
        source,
        &platform_filter(source).expect("filter"),
        &offered,
        unselected,
    )
}

fn near_miss_message(verdict: EmptyPackage) -> String {
    match verdict {
        EmptyPackage::NearMiss(error) => {
            assert_eq!(error.slug(), Some("subset_selects_nothing"));
            error.to_string()
        }
        EmptyPackage::Excluded(reason) => panic!("expected a near miss, got an exclusion: {reason}"),
    }
}

fn exclusion(verdict: EmptyPackage) -> String {
    match verdict {
        EmptyPackage::Excluded(reason) => reason,
        EmptyPackage::NearMiss(error) => panic!("expected an exclusion, got a near miss: {error}"),
    }
}

#[test]
fn an_entry_with_os_features_the_filter_omits_is_a_near_miss() {
    let message = near_miss_message(classify(
        &with_platforms(Some(&["linux/amd64"])),
        &["linux/arm64+libc.glibc", "linux/amd64+libc.glibc"],
        0,
    ));
    assert_eq!(
        message,
        "registry sync: \"e2e/release\": platforms: [linux/amd64] selects no tag; its entries are \
         linux/amd64+libc.glibc, linux/arm64+libc.glibc: a platform must name the entry's os.features and \
         variant, e.g. linux/amd64+libc.glibc"
    );
}

#[test]
fn an_entry_with_a_variant_the_filter_omits_is_a_near_miss() {
    let message = near_miss_message(classify(
        &with_platforms(Some(&["linux/arm64"])),
        &["linux/arm64/v8"],
        0,
    ));
    assert!(message.contains("e.g. linux/arm64/v8"), "{message}");
}

#[test]
fn an_entry_of_another_os_or_architecture_is_no_near_miss() {
    for offered in ["darwin/amd64", "linux/arm64", "windows/arm64"] {
        let reason = exclusion(classify(&with_platforms(Some(&["linux/amd64"])), &[offered], 0));
        assert!(reason.contains(offered), "{reason}");
    }
}

#[test]
fn an_any_entry_or_an_any_wish_is_no_near_miss() {
    assert!(!is_near_miss(&[parsed("linux/amd64")], &Platform::Any));
    assert!(!is_near_miss(&[Platform::Any], &parsed("linux/amd64")));
    assert!(is_near_miss(
        &[parsed("linux/amd64")],
        &parsed("linux/amd64+libc.glibc")
    ));
}

#[test]
fn a_tag_filter_that_matched_nothing_is_an_exclusion_naming_the_filter() {
    let source = with_tags(Some(&["1.*"]));
    let reason = exclusion(classify_empty("e2e/release", &source, &PlatformFilter::All, &[], 3));
    assert_eq!(reason, "tags: [1.*] selects no tag of this package");
}

#[test]
fn the_offered_list_is_sorted_deduplicated_and_capped() {
    let offered: Vec<Platform> = ["linux/arm64", "linux/amd64", "linux/arm64"]
        .iter()
        .map(|platform| parsed(platform))
        .collect();
    assert_eq!(offered_list(&offered), "linux/amd64, linux/arm64");

    let many: Vec<Platform> = (0..20)
        .map(|index| parsed(&format!("linux/amd64+libc.f{index:02}")))
        .collect();
    let list = offered_list(&many);
    assert_eq!(list.matches("libc.f").count(), OFFERED_CAP, "{list}");
    assert!(list.ends_with(", and 4 more"), "{list}");
    assert!(list.starts_with("linux/amd64+libc.f00, linux/amd64+libc.f01"), "{list}");
}

#[test]
fn a_package_name_with_a_newline_is_escaped_in_the_message() {
    let verdict = classify_empty(
        "evil\nname",
        &with_platforms(Some(&["linux/amd64"])),
        &filter(&["linux/amd64"]),
        &[parsed("linux/amd64+libc.glibc")],
        0,
    );
    assert!(!near_miss_message(verdict).contains('\n'));
}

const SUBSET_SLUG: Option<&str> = Some("subset_selects_nothing");

#[test]
fn a_source_fails_when_every_package_is_excluded_or_a_near_miss() {
    let source = with_platforms(Some(&["linux/amd64"]));
    let all_excluded = [(PackageOutcome::Excluded, None); 2];
    let error = source_selects_nothing(&source, "upstream", all_excluded).expect("fails");
    assert_eq!(error.slug(), Some("subset_selects_nothing"));
    assert!(
        error.to_string().contains("'upstream': platforms: [linux/amd64]"),
        "{error}"
    );
    let mixed = [(PackageOutcome::Excluded, None), (PackageOutcome::Failed, SUBSET_SLUG)];
    assert!(source_selects_nothing(&source, "upstream", mixed).is_some());
}

#[test]
fn a_source_with_a_copied_or_current_package_does_not_fail() {
    let source = with_platforms(Some(&["linux/amd64"]));
    for kept in [PackageOutcome::Copied, PackageOutcome::Skipped] {
        let list = [(PackageOutcome::Excluded, None), (kept, None)];
        assert!(source_selects_nothing(&source, "upstream", list).is_none(), "{kept:?}");
    }
}

/// A package that failed otherwise may have landed writes, so "nothing was published" would be
/// false: its own failure stands, whatever else the subset excluded or failed on.
#[test]
fn a_source_with_a_package_that_failed_otherwise_keeps_that_failure() {
    let source = with_platforms(Some(&["linux/amd64"]));
    for others in [(PackageOutcome::Excluded, None), (PackageOutcome::Failed, SUBSET_SLUG)] {
        let list = [(PackageOutcome::Failed, Some("resign_unverified")), others];
        assert!(source_selects_nothing(&source, "upstream", list).is_none());
    }
    let failed = [(PackageOutcome::Failed, None), (PackageOutcome::Excluded, None)];
    assert!(source_selects_nothing(&source, "upstream", failed).is_none());
}

#[test]
fn a_source_with_no_package_at_all_fails() {
    let source = with_platforms(Some(&["linux/amd64"]));
    let error = source_selects_nothing(&source, "upstream", []).expect("fails");
    assert_eq!(error.slug(), Some("subset_selects_nothing"));
    assert!(error.to_string().contains("no package was selected"), "{error}");
    assert!(source_selects_nothing(&with_tags(None), "upstream", []).is_none());
}

#[test]
fn a_source_without_a_subset_filter_does_not_fail_here() {
    // `include` / `exclude` alone keep today's behaviour.
    let plain = with_tags(None);
    assert!(source_selects_nothing(&plain, "upstream", [(PackageOutcome::Excluded, None)]).is_none());
}
