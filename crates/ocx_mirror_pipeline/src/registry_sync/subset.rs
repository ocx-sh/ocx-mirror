// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Tag and platform subsets: the seams `sync_package` calls so the subset
//! logic fills in without touching the orchestrator.
//!
//! `tags:` selects tags; `platforms:` keeps the matching descriptors of a tag's
//! image index under a new image index the mirror pushes (C-103).

use std::borrow::Cow;

use ocx_index::IndexRoot;
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::RegistrySource;
use ocx_mirror_spec::glob::Glob;
use ocx_oci::{Algorithm, Digest, ImageIndexEntry, ImageManifest, Platform, Reference};

use super::report::PackageOutcome;
use crate::registry_copy::{self, CopyContext, CopyError, PlatformFilter, TagCopyPlan};

/// Whether this source mirrors `tag`: it matches one of `tags:`, or `tags:` is
/// absent. The tag has already passed `tag_copy_plan`'s legality filter.
pub fn is_selected(source: &RegistrySource, tag: &str) -> bool {
    let Some(patterns) = &source.tags else {
        return true;
    };
    // Load validation already refused a bad pattern; one that still fails to
    // compile selects nothing rather than everything.
    patterns
        .iter()
        .any(|pattern| Glob::compile(pattern).is_ok_and(|glob| glob.matches(tag)))
}

/// The source root as `should_skip` compares it: only the selected tags, so a
/// narrowed `tags:` does not re-copy forever and a widened one copies the new
/// tags.
pub fn selected_root<'a>(source: &RegistrySource, root: &'a IndexRoot) -> Cow<'a, IndexRoot> {
    if source.tags.is_none() {
        return Cow::Borrowed(root);
    }
    let mut selected = root.clone();
    selected.tags.retain(|tag, _| is_selected(source, tag));
    Cow::Owned(selected)
}

/// The platform manifests the copy of one tag walks: what `platforms:` selects.
///
/// # Errors
///
/// [`MirrorError::SpecInvalid`] for a platform string that does not parse.
pub fn platform_filter(source: &RegistrySource) -> Result<PlatformFilter, MirrorError> {
    let Some(platforms) = &source.platforms else {
        return Ok(PlatformFilter::All);
    };
    let parsed = platforms
        .iter()
        .map(|platform| {
            platform
                .parse::<Platform>()
                .map_err(|_| MirrorError::SpecInvalid(vec![format!("platforms: '{platform}' is not a platform")]))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(PlatformFilter::Only(parsed))
}

/// What narrowing an upstream document to a platform filter yields.
#[derive(Debug, PartialEq, Eq)]
enum Narrowed {
    /// Not an image index.
    NotAnIndex,
    /// Every descriptor matches: the upstream bytes stand.
    Unchanged,
    /// No descriptor matches; `offered` is what the descriptors carry.
    NoMatch { offered: Vec<Platform> },
    /// The new image index, serialized.
    Replaced(Vec<u8>),
}

/// Narrow an image index document to the descriptors `filter` keeps.
///
/// Each kept descriptor is the upstream JSON value as parsed (`preserve_order`
/// keeps key order), so its annotations and every unknown member survive; every
/// other top-level member of the index is kept too.
fn narrow_index(object: &[u8], filter: &PlatformFilter) -> Result<Narrowed, serde_json::Error> {
    let mut document: serde_json::Value = serde_json::from_slice(object)?;
    let Some(descriptors) = document.get("manifests").and_then(serde_json::Value::as_array) else {
        return Ok(Narrowed::NotAnIndex);
    };
    let total = descriptors.len();
    let kept: Vec<serde_json::Value> = descriptors
        .iter()
        .filter(|descriptor| {
            serde_json::from_value::<ImageIndexEntry>((*descriptor).clone())
                .is_ok_and(|entry| filter.keeps_entry(&entry))
        })
        .cloned()
        .collect();
    if kept.is_empty() {
        let offered = descriptors
            .iter()
            .filter_map(|descriptor| serde_json::from_value::<ImageIndexEntry>(descriptor.clone()).ok())
            .filter_map(|entry| Platform::candidate_from_descriptor(&entry))
            .collect();
        return Ok(Narrowed::NoMatch { offered });
    }
    if kept.len() == total {
        return Ok(Narrowed::Unchanged);
    }
    document["manifests"] = serde_json::Value::Array(kept);
    serde_json::to_vec(&document).map(Narrowed::Replaced)
}

/// What the platform subset did to one tag's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformSubset {
    /// The content is mirrored as is; the root's tag keeps its digest.
    Unchanged,
    /// A new image index holding the matching descriptors was pushed; the
    /// root's tag points at `content`, and `object` is the dispatch object to
    /// write for it.
    Replaced { content: Digest, object: Vec<u8> },
    /// No platform matches (or a single manifest outside `platforms`): the tag
    /// is skipped and counted; whether that leaves the package nothing is
    /// [`classify_empty`]'s decision.
    Skipped(SubsetSkip),
}

/// Why `platforms:` skipped a tag, and what the tag offered instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsetSkip {
    pub reason: String,
    /// The platforms the tag's content declares: the index's descriptors, or the
    /// single manifest's config.
    pub offered: Vec<Platform>,
}

/// Apply `platforms:` to one copied tag, after the copy walked
/// [`platform_filter`]'s platforms. `object` is the dispatch object the copy
/// returned for `entry`; a replacement image index is pushed to `destination`
/// through `context` (by its own digest when `destination` is digest-addressed).
/// The mirror never signs it: install verifies per platform.
///
/// A single manifest has no descriptor, so its platform is its config's
/// `os`/`architecture`, read from `destination` (the copy pushed it there). A
/// config that declares none is platform-agnostic, as ocx treats a bare
/// manifest, and the tag stays here. The root writer then refuses any dispatch
/// object that is not an image index (`index_write::write_dispatch_objects`), so
/// such a tag is pushed and its package fails at the root write, as it does
/// without `platforms:`. [`skip_before_copy`] skips a single manifest outside
/// `platforms:` before the copy; the check here is the backstop.
///
/// # Errors
///
/// Whatever the destination read or push raises.
pub async fn subset_platforms(
    source: &RegistrySource,
    entry: &TagCopyPlan,
    object: &[u8],
    destination: &Reference,
    context: &CopyContext,
) -> Result<PlatformSubset, MirrorError> {
    let filter = platform_filter(source)?;
    if filter == PlatformFilter::All {
        return Ok(PlatformSubset::Unchanged);
    }
    let narrowed = narrow_index(object, &filter)
        .map_err(|error| MirrorError::ExecutionFailed(vec![format!("tag {:?}: not a manifest: {error}", entry.tag)]))?;
    match narrowed {
        Narrowed::Unchanged => Ok(PlatformSubset::Unchanged),
        Narrowed::NoMatch { offered } => Ok(PlatformSubset::Skipped(SubsetSkip {
            reason: "no platform of the image index matches `platforms:`".to_string(),
            offered,
        })),
        Narrowed::Replaced(bytes) => {
            let content = Algorithm::Sha256.hash(&bytes);
            registry_copy::push_subset_index(destination, &content, &bytes, context)
                .await
                .map_err(copy_failure)?;
            Ok(PlatformSubset::Replaced { content, object: bytes })
        }
        Narrowed::NotAnIndex => {
            let image: ImageManifest = serde_json::from_slice(object).map_err(|error| {
                MirrorError::ExecutionFailed(vec![format!("tag {:?}: not an image manifest: {error}", entry.tag)])
            })?;
            let offered = registry_copy::pull_config_platform(&context.destination_client, destination, &image.config)
                .await
                .map_err(copy_failure)?;
            Ok(match single_manifest_skip(&filter, Some(&offered)) {
                None => PlatformSubset::Unchanged,
                Some(skip) => PlatformSubset::Skipped(skip),
            })
        }
    }
}

/// The skip of a single manifest of `offered` platform outside `filter`, or
/// `None` when it stays (or is an image index, `offered` being `None`).
fn single_manifest_skip(filter: &PlatformFilter, offered: Option<&Platform>) -> Option<SubsetSkip> {
    offered
        .filter(|offered| !filter.keeps(offered))
        .map(|offered| SubsetSkip {
            reason: format!("its platform {offered} is not in `platforms:`"),
            offered: vec![offered.clone()],
        })
}

/// Decide from the source, before the copy, whether `platforms:` skips a tag
/// whose content is a single image manifest outside the list, so the copy never
/// pushes it. `None` when `platforms:` is absent (no request is made), when the
/// content is an image index (judged by [`subset_platforms`]), or when the
/// manifest's platform is kept — a config that declares none is kept.
///
/// # Errors
///
/// [`MirrorError::SpecInvalid`] for a bad platform string; the source read
/// failure otherwise.
pub async fn skip_before_copy(
    source: &RegistrySource,
    source_reference: &Reference,
    content: &Digest,
    context: &CopyContext,
) -> Result<Option<SubsetSkip>, MirrorError> {
    let filter = platform_filter(source)?;
    if filter == PlatformFilter::All {
        return Ok(None);
    }
    let offered = registry_copy::source_single_platform(source_reference, content, context)
        .await
        .map_err(copy_failure)?;
    Ok(single_manifest_skip(&filter, offered.as_ref()))
}

/// At most this many offered platforms are named in a message.
const OFFERED_CAP: usize = 16;

/// The filters of `source` as the operator wrote them: `tags: [1.*], platforms: [linux/amd64]`.
fn filters_as_written(source: &RegistrySource) -> String {
    let mut written = Vec::new();
    if let Some(tags) = &source.tags {
        written.push(format!("tags: [{}]", tags.join(", ")));
    }
    if let Some(platforms) = &source.platforms {
        written.push(format!("platforms: [{}]", platforms.join(", ")));
    }
    written.join(", ")
}

/// Whether `offered` has the os and architecture of one of `wanted` and was
/// skipped anyway: it differs only in `variant` or `os.features`. `Any` on
/// either side is no near miss.
fn is_near_miss(wanted: &[Platform], offered: &Platform) -> bool {
    let Platform::Specific { os, arch, .. } = offered else {
        return false;
    };
    wanted
        .iter()
        .any(|wanted| matches!(wanted, Platform::Specific { os: o, arch: a, .. } if o == os && a == arch))
}

/// `offered` in canonical form, sorted and deduplicated, capped at [`OFFERED_CAP`].
fn offered_list(offered: &[Platform]) -> String {
    let mut names: Vec<String> = offered.iter().map(ToString::to_string).collect();
    names.sort();
    names.dedup();
    let more = names.len().saturating_sub(OFFERED_CAP);
    names.truncate(OFFERED_CAP);
    let mut list = names.join(", ");
    if more > 0 {
        list.push_str(&format!(", and {more} more"));
    }
    list
}

/// What a package is when the subset leaves it no tag this run.
#[derive(Debug)]
pub enum EmptyPackage {
    /// The upstream offers the wanted os and architecture, which a `variant` or
    /// `os.features` difference keeps out: the filter is wrong, so the package fails.
    NearMiss(MirrorError),
    /// Nothing the filters want: the operator's exclusion, with the reason.
    Excluded(String),
}

/// Classify a package none of whose tags the subset keeps.
///
/// `offered` is the platforms of the tags `platforms:` skipped, `unselected`
/// the count of tags `tags:` left out.
pub fn classify_empty(
    package: &str,
    source: &RegistrySource,
    filter: &PlatformFilter,
    offered: &[Platform],
    unselected: usize,
) -> EmptyPackage {
    let written = filters_as_written(source);
    let PlatformFilter::Only(wanted) = filter else {
        return EmptyPackage::Excluded(if unselected > 0 {
            format!("{written} selects no tag of this package")
        } else {
            "the package has no tag to mirror".to_string()
        });
    };
    if let Some(example) = offered.iter().find(|offered| is_near_miss(wanted, offered)) {
        return EmptyPackage::NearMiss(MirrorError::SubsetSelectsNothing(format!(
            "{package:?}: {written} selects no tag; its entries are {}: a platform must name the entry's \
             os.features and variant, e.g. {example}",
            offered_list(offered)
        )));
    }
    EmptyPackage::Excluded(if offered.is_empty() {
        format!("{written} selects no tag of this package")
    } else {
        format!(
            "{written} selects no tag of this package; its entries are {}",
            offered_list(offered)
        )
    })
}

/// The source-level failure when the subset left every package of `source`
/// nothing: no package at all, or every package ended excluded or failed on
/// [`MirrorError::SubsetSelectsNothing`]. `None` for a source without `tags:` or
/// `platforms:` (`include` and `exclude` behave as they always did), for one with a
/// copied or current package, and for one with a package that failed otherwise: that
/// package may have written, so its own failure stands.
///
/// `packages` is each package's outcome and failure slug.
pub fn source_selects_nothing<'a>(
    source: &RegistrySource,
    as_name: &str,
    packages: impl IntoIterator<Item = (PackageOutcome, Option<&'a str>)>,
) -> Option<MirrorError> {
    if source.tags.is_none() && source.platforms.is_none() {
        return None;
    }
    // No package at all (empty catalog, or `include` / `exclude` left none) selects nothing too.
    let mut seen = false;
    for (outcome, slug) in packages {
        seen = true;
        match outcome {
            PackageOutcome::Copied | PackageOutcome::Skipped => return None,
            PackageOutcome::Excluded => {}
            PackageOutcome::Failed if slug == Some("subset_selects_nothing") => {}
            PackageOutcome::Failed => return None,
        }
    }
    if !seen {
        return Some(MirrorError::SubsetSelectsNothing(format!(
            "source '{as_name}': no package was selected (the upstream catalog is empty, or `include`/`exclude` \
             left none), so nothing was published"
        )));
    }
    Some(MirrorError::SubsetSelectsNothing(format!(
        "source '{as_name}': {} selects no tag of any package, so nothing was published",
        filters_as_written(source)
    )))
}

fn copy_failure(error: CopyError) -> MirrorError {
    match error {
        CopyError::Abort(inner) => inner,
        other => MirrorError::ExecutionFailed(vec![other.to_string()]),
    }
}

#[cfg(test)]
#[path = "subset/tests.rs"]
mod tests;
