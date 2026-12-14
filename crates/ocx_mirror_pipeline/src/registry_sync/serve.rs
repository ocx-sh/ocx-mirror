// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The served-index writers: what happens to a source's index once
//! [`decide`](super::served_index::decide) has chosen a mode, and the one place
//! `record_published` is called.
//!
//! A verbatim or mirror-signed index is written into the staging directory and
//! one swap publishes it; a failure before the swap discards the stage. A
//! derived-unsigned source already wrote in place and only records. Every served
//! mode ends in one `record_published`, after the last write; a refused or
//! failed source records nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use ocx_index::{CatalogDocument, IndexStore, RootCheckFailure, check_root_against_catalog};
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::RegistrySpec;

use crate::ocx_cli::index_sign::IndexSigner;

use super::cache;
use super::index_check::UpstreamIndex;
use super::index_write::{build_index_store, write_config_json};
use super::served_index::{Refusal, ServedIndex, ServedIndexInputs, verbatim_incomplete_error};
use super::stage::{self, IndexPublishLog, OutputTarget, PublishEvent, io_error, source_dir};

/// A served `expires` closer than this is served with a warning.
const EXPIRY_WARNING_DAYS: i64 = 7;

/// The upstream's own bytes, as fetched and digest-checked: what verbatim mode
/// serves.
pub struct VerbatimTree {
    /// The fetched `c/index.json`.
    pub catalog: Vec<u8>,
    /// The fetched `c/index.json.sigstore.json`; `Some` iff the probe found one.
    pub signature: Option<Vec<u8>>,
    /// Every root the run fetched, catalog key to its bytes.
    pub roots: BTreeMap<String, Vec<u8>>,
}

/// Everything publishing one source's index reads.
pub struct ServedIndexPublish<'a> {
    pub as_name: &'a str,
    /// The spec's `output:`.
    pub output: &'a Path,
    pub cache_root: &'a Path,
    /// What the next run's short-circuit compares: the caller passes the plan's
    /// `cache_record`, not the bare catalog digest; `cache::record_published`
    /// writes it.
    pub catalog_digest: &'a str,
    /// What [`decide`](super::served_index::decide) chose.
    pub served: ServedIndex,
    /// The inputs `served` was decided from; a refusal's message names the
    /// rewrite keys they carry.
    pub inputs: &'a ServedIndexInputs,
    pub upstream: &'a UpstreamIndex,
    pub target: &'a OutputTarget,
    pub spec: &'a RegistrySpec,
    pub log: &'a IndexPublishLog,
    /// The source's `registry`, the registry its index serves and the signed
    /// statement names.
    pub source_registry: &'a str,
    /// Signs the staged subtree. `Some` exactly when the spec has `index_sign:`;
    /// [`mirror_sign`] fails without one.
    pub signer: Option<&'a dyn IndexSigner>,
    /// The upstream's bytes. `Some` exactly for [`ServedIndex::Verbatim`].
    pub verbatim: Option<&'a VerbatimTree>,
    /// The digest of the served catalog the stage was seeded from and the guard
    /// accepted; `None` when nothing was seeded.
    pub seed_digest: Option<String>,
}

/// Finish one source: write its index in the chosen mode, swap a staged tree
/// in, then record the publish. A refused or incomplete outcome writes
/// nothing, records nothing and returns the error it carries. Any failure
/// before the swap discards the staging directory.
///
/// # Errors
///
/// The writer's failure; the refusal's error for [`ServedIndex::Refused`];
/// [`MirrorError::VerbatimIncomplete`] for [`ServedIndex::VerbatimIncomplete`].
pub async fn publish_source(publish: &ServedIndexPublish<'_>) -> Result<(), MirrorError> {
    if let Err(error) = write_index(publish).await {
        if let Err(discard) = stage::discard(publish.target, publish.output, publish.as_name).await {
            tracing::warn!("source '{}': {discard}", publish.as_name);
        }
        return Err(error);
    }
    let announced = match announce_staged_catalog(publish).await {
        Ok(announced) => announced,
        Err(error) => {
            if let Err(discard) = stage::discard(publish.target, publish.output, publish.as_name).await {
                tracing::warn!("source '{}': {discard}", publish.as_name);
            }
            return Err(error);
        }
    };
    // A failed swap keeps what recovery needs, so it is not discarded.
    stage::swap(publish.target, publish.output, publish.as_name).await?;
    if let Some((record_path, new)) = announced {
        // The pending record already covers the tree that is now served; a
        // failure here leaves it, which still recognizes it.
        cache::record_served_catalog(&record_path, &[new]).await?;
    } else {
        // An unsigned tree must not stay recognized: a later signing would accept
        // a replay of an older mirror-signed catalog.
        let path = cache::served_catalog_file(publish.cache_root, publish.output, publish.as_name).await?;
        cache::forget_served_catalog(&path).await?;
    }
    if matches!(publish.target, OutputTarget::Staging(_)) {
        publish.log.push(PublishEvent::IndexWrite {
            as_name: publish.as_name.to_owned(),
        });
    }
    record(publish).await
}

/// Before the swap, record the digest of the staged `c/index.json` beside the
/// seed's, so a run that stops around the swap finds either tree recognized.
/// `None` for an in-place target. Hashes the `0700` stage, never the served path
/// an attacker can write.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the staged catalog is absent or the
/// record cannot be written.
async fn announce_staged_catalog(publish: &ServedIndexPublish<'_>) -> Result<Option<(PathBuf, String)>, MirrorError> {
    if !matches!(publish.target, OutputTarget::Staging(_)) {
        return Ok(None);
    }
    let catalog_path = IndexStore::new(publish.target.write_root(publish.output)).source_catalog_path(publish.as_name);
    let bytes = tokio::fs::read(&catalog_path)
        .await
        .map_err(|error| io_error("read the staged catalog", &catalog_path, &error))?;
    let new = cache::digest_of(&bytes);
    let path = cache::served_catalog_file(publish.cache_root, publish.output, publish.as_name).await?;
    // Exactly the tree the stage was seeded from and the one about to be swapped in: a failed
    // earlier run's digest is neither, and a reset leaves no seed to keep.
    let mut digests: Vec<String> = publish.seed_digest.iter().cloned().chain([new.clone()]).collect();
    digests.dedup();
    cache::record_served_catalog(&path, &digests).await?;
    Ok(Some((path, new)))
}

/// The mode's write, up to but not including the swap.
async fn write_index(publish: &ServedIndexPublish<'_>) -> Result<(), MirrorError> {
    let as_name = publish.as_name;
    match publish.served {
        ServedIndex::Refused(refusal) => Err(refusal.into_error(as_name, publish.inputs)),
        // The caller never publishes an incomplete run (it discards the stage
        // and reports the failed packages itself), so this count-free message
        // is the second guard, not the report.
        ServedIndex::VerbatimIncomplete => Err(MirrorError::VerbatimIncomplete(format!(
            "source '{as_name}': the run did not copy every package, so the upstream index cannot be served \
             unchanged; the served index was left as it was"
        ))),
        ServedIndex::Verbatim => match publish.upstream {
            UpstreamIndex::Verified { expires, .. } => {
                if let Some(warning) = expiry_warning(as_name, *expires, Utc::now()) {
                    tracing::warn!("{warning}");
                }
                write_verbatim(publish).await
            }
            UpstreamIndex::Unsigned => write_verbatim(publish).await,
            other => Err(unservable(publish, other)),
        },
        ServedIndex::MirrorSigned => match publish.upstream {
            UpstreamIndex::Unreachable => Err(Refusal::Unreachable.into_error(as_name, publish.inputs)),
            _ => mirror_sign(publish).await,
        },
        ServedIndex::DerivedUnsigned | ServedIndex::DerivedUnsignedUnreachable => {
            finish_derived_unsigned(publish).await
        }
    }
}

/// The warning for a verified upstream `expires` less than a week away, `None`
/// from then on. The time left is rounded up, to whole days and, under a day,
/// to whole hours, so a freshly signed one-day catalog never reads as "0 days".
fn expiry_warning(as_name: &str, expires: chrono::DateTime<Utc>, now: chrono::DateTime<Utc>) -> Option<String> {
    let left = (expires - now).max(chrono::Duration::zero());
    if left >= chrono::Duration::days(EXPIRY_WARNING_DAYS) {
        return None;
    }
    let hours = (left.num_seconds() + 3599) / 3600;
    let remaining = if hours < 24 {
        format!("{hours} hour{}", if hours == 1 { "" } else { "s" })
    } else {
        let days = (hours + 23) / 24;
        format!("{days} day{}", if days == 1 { "" } else { "s" })
    };
    Some(format!(
        "source '{as_name}': the upstream index expires in {remaining}; serving it anyway"
    ))
}

/// The error for a verbatim mode handed an upstream it may not serve: the
/// second guard behind [`decide`](super::served_index::decide).
fn unservable(publish: &ServedIndexPublish<'_>, upstream: &UpstreamIndex) -> MirrorError {
    let refusal = match upstream {
        UpstreamIndex::Refuted(kind) => Refusal::Refuted(*kind),
        UpstreamIndex::Unreachable => Refusal::Unreachable,
        _ => Refusal::VerbatimUnverifiable,
    };
    refusal.into_error(publish.as_name, publish.inputs)
}

/// `record_published`, with the verified expiry only for a `Verified` upstream.
async fn record(publish: &ServedIndexPublish<'_>) -> Result<(), MirrorError> {
    let verified_expires = match publish.upstream {
        UpstreamIndex::Verified { expires, .. } => Some(*expires),
        _ => None,
    };
    cache::record_published(
        publish.cache_root,
        publish.output,
        publish.as_name,
        publish.catalog_digest,
        verified_expires,
    )
    .await?;
    publish.log.push(PublishEvent::RecordPublished {
        as_name: publish.as_name.to_owned(),
        verified_expires,
    });
    Ok(())
}

/// Verbatim mode: the upstream's `c/index.json`, signature and roots byte for
/// byte, into the target's subtree. Dispatch and description objects are the
/// per-package copy's (content-addressed); `config.json` is the mirror's own.
///
/// Writes nothing unless every listed package has a root matching its catalog
/// entry. Unlisted roots go with their package directory; an orphan directory
/// without a root, and one a listed package nests under, stay.
///
/// # Errors
///
/// [`MirrorError::VerbatimIncomplete`] for a missing or mismatching root;
/// [`MirrorError::IndexWriteError`] for an unusable catalog or a failed write.
pub async fn write_verbatim(publish: &ServedIndexPublish<'_>) -> Result<(), MirrorError> {
    let as_name = publish.as_name;
    // In place, the writes below would replace the served tree file by file,
    // with no swap to make them one step and no stage to discard.
    require_staging(publish, "verbatim")?;
    let tree = publish.verbatim.ok_or_else(|| {
        MirrorError::IndexWriteError(format!(
            "source '{as_name}': no upstream index bytes reached the verbatim writer"
        ))
    })?;
    // A verified upstream is served with its signature; writing it without
    // would delete the one the served tree holds.
    if matches!(publish.upstream, UpstreamIndex::Verified { .. }) && tree.signature.is_none() {
        return Err(MirrorError::IndexWriteError(format!(
            "source '{as_name}': the upstream index verified but no signature bytes reached the verbatim writer"
        )));
    }
    let catalog: CatalogDocument = serde_json::from_slice(&tree.catalog)
        .map_err(|error| MirrorError::IndexWriteError(format!("source '{as_name}': the upstream catalog: {error}")))?;
    for key in catalog.packages.keys() {
        check_catalog_key(as_name, key)?;
    }
    let unproven = catalog
        .packages
        .keys()
        .filter(|key| check_root_against_catalog(&catalog, key, tree.roots.get(*key).map(Vec::as_slice)).is_err())
        .count();
    if unproven > 0 {
        return Err(verbatim_incomplete_error(as_name, unproven));
    }

    let write_root = publish.target.write_root(publish.output);
    let store = IndexStore::new(write_root);
    let mut writes = Vec::with_capacity(catalog.packages.len() + 2);
    for key in catalog.packages.keys() {
        let bytes = tree
            .roots
            .get(key)
            .cloned()
            .ok_or_else(|| verbatim_incomplete_error(as_name, 1))?;
        writes.push((store.root_document_path(as_name, key), bytes));
    }
    let catalog_path = store.source_catalog_path(as_name);
    let signature_path = catalog_path.with_file_name("index.json.sigstore.json");
    let listed: BTreeSet<String> = catalog.packages.keys().cloned().collect();
    let p_dir = source_dir(write_root, as_name).join("p");

    let locks = cache::locks_dir(publish.cache_root, publish.output).await?;
    write_config_json(&build_index_store(write_root, &locks), as_name).await?;

    let (catalog_bytes, signature) = (tree.catalog.clone(), tree.signature.clone());
    tokio::task::spawn_blocking(move || -> Result<(), MirrorError> {
        // A stale signature must not sit beside the new catalog.
        if signature.is_none() {
            remove_if_present(&signature_path)?;
        }
        for (path, bytes) in &writes {
            write_atomically(path, bytes)?;
        }
        prune_unlisted_roots(&p_dir, &listed)?;
        write_atomically(&catalog_path, &catalog_bytes)?;
        match &signature {
            Some(bytes) => write_atomically(&signature_path, bytes),
            None => Ok(()),
        }
    })
    .await
    .map_err(|error| MirrorError::IndexWriteError(format!("the verbatim index write task failed: {error}")))??;

    publish.log.push(PublishEvent::IndexWrite {
        as_name: as_name.to_owned(),
    });
    Ok(())
}

/// A mode that publishes by swap is never handed the served tree itself.
fn require_staging(publish: &ServedIndexPublish<'_>, mode: &str) -> Result<(), MirrorError> {
    match publish.target {
        OutputTarget::Staging(_) => Ok(()),
        OutputTarget::InPlace => Err(MirrorError::IndexWriteError(format!(
            "source '{}': a {mode} index is written into a staging directory, and this run handed the writer the \
             served tree itself; nothing was written",
            publish.as_name
        ))),
    }
}

/// Refuse a catalog key that is not a plain repository path: it names the
/// files the writer creates, reads and deletes.
///
/// The key is upstream bytes (and, in a seeded stage, a served file's). Beyond
/// staying inside the tree, it must be its own normal form, so `a/../b` is not
/// a second spelling of `b`, and must have no empty, `.`, `..`, control or
/// separator-like segment.
fn check_catalog_key(as_name: &str, key: &str) -> Result<(), MirrorError> {
    let refuse = |why: &str| {
        MirrorError::IndexWriteError(format!(
            "source '{as_name}': the catalog key {key:?} is not a repository path ({why}); nothing was written"
        ))
    };
    if key.is_empty()
        || key
            .split('/')
            .any(|segment| matches!(segment, "" | "." | "..") || segment.contains(['\\', ':']))
        || key.chars().any(char::is_control)
    {
        return Err(refuse("empty, dot, backslash, colon or control segment"));
    }
    let joined = ocx_util::fs::path::join_under_root(Path::new("/index"), Path::new(key))
        .map_err(|error| refuse(&error.to_string()))?;
    if joined != Path::new("/index").join(Path::new(key)) {
        return Err(refuse("its normal form differs"));
    }
    Ok(())
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), MirrorError> {
    use std::io::Write as _;
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| io_error("create", parent, &error))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| io_error("create a temporary file in", parent, &error))?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_data())
        .map_err(|error| io_error("write", path, &error))?;
    // `NamedTempFile` is 0600; the served tree is read by the web server's user.
    #[cfg(unix)]
    temporary
        .as_file()
        .set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))
        .map_err(|error| io_error("set permissions on", path, &error))?;
    ocx_util::fs::persist_temp_file(temporary, path).map_err(|error| io_error("place", path, &error))
}

fn remove_if_present(path: &Path) -> Result<(), MirrorError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("remove", path, &error)),
    }
}

/// Every root under `p_dir` as its catalog key. An `o` directory beside a
/// root of the same name is that package's object directory, not a namespace.
fn collect_root_keys(dir: &Path, prefix: &str, keys: &mut Vec<String>) -> Result<(), MirrorError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error("list", dir, &error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| io_error("list", dir, &error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry
            .file_type()
            .map_err(|error| io_error("look at", &entry.path(), &error))?;
        if kind.is_file() {
            if let Some(stem) = name.strip_suffix(".json") {
                keys.push(format!("{prefix}{stem}"));
            }
        } else if kind.is_dir() && !(name == "o" && dir.with_added_extension("json").is_file()) {
            collect_root_keys(&entry.path(), &format!("{prefix}{name}/"), keys)?;
        }
    }
    Ok(())
}

/// Remove the roots under `p_dir` the catalog does not list, each with its
/// package directory, then the namespace directories that emptied.
fn prune_unlisted_roots(p_dir: &Path, listed: &BTreeSet<String>) -> Result<(), MirrorError> {
    let mut keys = Vec::new();
    collect_root_keys(p_dir, "", &mut keys)?;
    for key in keys.iter().filter(|key| !listed.contains(*key)) {
        let package_dir = p_dir.join(key.split('/').collect::<PathBuf>());
        remove_if_present(&package_dir.with_added_extension("json"))?;
        let nested = format!("{key}/");
        if !listed.iter().any(|other| other.starts_with(&nested)) {
            match std::fs::remove_dir_all(&package_dir) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error("remove", &package_dir, &error)),
            }
        }
        let mut parent = package_dir.parent();
        while let Some(dir) = parent.filter(|dir| *dir != p_dir) {
            // Non-empty (a sibling package) stops the climb.
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
            parent = dir.parent();
        }
    }
    Ok(())
}

/// Mirror-signed mode: `ocx index sign <staging subtree> --registry <registry>
/// --expires-in <DURATION>` over the derived tree, secrets through the child's
/// stdin or environment.
///
/// Never signs after a refuted upstream: [`decide`](super::served_index::decide)
/// refuses that first, and this is the second guard behind it.
///
/// # Errors
///
/// The refutation's error after a [`UpstreamIndex::Refuted`] upstream;
/// [`MirrorError::SpecUsageError`] without a signer;
/// [`MirrorError::IndexSignFailed`] when the child fails, times out or cannot
/// be spawned: a source failure, so the run goes on. Either way the served
/// subtree is unchanged: this only writes into the staging directory.
pub async fn mirror_sign(publish: &ServedIndexPublish<'_>) -> Result<(), MirrorError> {
    if let UpstreamIndex::Refuted(kind) = publish.upstream {
        return Err(kind.error(format!(
            "source '{}': the upstream index signature {}, so the derived index is not signed; \
             nothing was written",
            publish.as_name,
            kind.describe()
        )));
    }
    require_staging(publish, "mirror-signed")?;
    let signer = publish.signer.ok_or_else(|| {
        MirrorError::SpecUsageError(format!(
            "source '{}': the index is mirror-signed but no 'index_sign:' signer was resolved",
            publish.as_name
        ))
    })?;
    let write_root = publish.target.write_root(publish.output).to_path_buf();
    // The signature vouches for every byte the tree holds, so it is never put
    // over a seed that disagrees with its own catalog.
    let as_name = publish.as_name.to_owned();
    let checked = write_root.clone();
    tokio::task::spawn_blocking(move || check_staged_roots(&checked, &as_name))
        .await
        .map_err(|error| MirrorError::IndexWriteError(format!("the staged tree check task failed: {error}")))??;
    let subtree = source_dir(&write_root, publish.as_name);
    signer
        .sign(&subtree, publish.source_registry, publish.spec.index_expires_in_days())
        .await
}

/// Hold the staged tree's roots to its staged catalog before it is signed:
/// every listed key has a root whose sha256 is the catalog's entry, and no root
/// sits on disk that the catalog does not list.
///
/// The stage starts as a byte copy of the served tree, so a root or catalog
/// edited there by hand would otherwise be signed as the mirror's own.
///
/// # Errors
///
/// [`MirrorError::RootCatalogMismatch`] naming the first disagreement;
/// [`MirrorError::IndexWriteError`] for an unreadable file or a catalog key
/// that is not a repository path.
fn check_staged_roots(write_root: &Path, as_name: &str) -> Result<(), MirrorError> {
    let store = IndexStore::new(write_root);
    let catalog_path = store.source_catalog_path(as_name);
    let catalog = match std::fs::read(&catalog_path) {
        Ok(bytes) => serde_json::from_slice::<CatalogDocument>(&bytes).map_err(|error| {
            MirrorError::IndexWriteError(format!(
                "source '{as_name}': the staged catalog '{}': {error}",
                catalog_path.display()
            ))
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => CatalogDocument {
            format_version: 1,
            packages: Default::default(),
            expires: None,
        },
        Err(error) => return Err(io_error("read the staged catalog", &catalog_path, &error)),
    };
    let mismatch = |key: &str, why: &str| {
        MirrorError::RootCatalogMismatch(format!(
            "source '{as_name}': the staged root of {key:?} {why}; nothing was signed"
        ))
    };
    for key in catalog.packages.keys() {
        check_catalog_key(as_name, key)?;
        let path = store.root_document_path(as_name, key);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_error("read the staged root", &path, &error)),
        };
        check_root_against_catalog(&catalog, key, bytes.as_deref()).map_err(|failure| {
            mismatch(
                key,
                match failure {
                    RootCheckFailure::RootDigestMismatch => "does not match its catalog entry",
                    RootCheckFailure::RootNotFound => "is missing",
                    RootCheckFailure::PackageNotInCatalog => "is not listed",
                },
            )
        })?;
    }
    let mut on_disk = Vec::new();
    collect_root_keys(&source_dir(write_root, as_name).join("p"), "", &mut on_disk)?;
    // A package directory without its root keeps the objects a failed copy
    // wrote first; they are objects, not roots.
    let is_object = |key: &str| {
        let segments: Vec<&str> = key.split('/').collect();
        segments
            .windows(2)
            .any(|pair| pair[0] == "o" && matches!(pair[1], "sha256" | "sha384" | "sha512"))
    };
    match on_disk
        .iter()
        .find(|key| !is_object(key) && !catalog.packages.contains_key(key.as_str()))
    {
        Some(key) => Err(mismatch(key, "is on disk but not listed in the catalog")),
        None => Ok(()),
    }
}

/// Derived-unsigned mode: finish a source, in place.
///
/// The per-package transactions already wrote and logged the tree, so there is
/// nothing left to write; the caller records afterwards.
pub async fn finish_derived_unsigned(_publish: &ServedIndexPublish<'_>) -> Result<(), MirrorError> {
    Ok(())
}

#[cfg(test)]
#[path = "serve/tests.rs"]
mod tests;
