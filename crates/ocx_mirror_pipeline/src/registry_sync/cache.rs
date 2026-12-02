// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The run's out-of-tree state: the source-catalog digest file and the lock
//! directory (C-037, C-038).
//!
//! Both live **outside** `output:`. The served tree is a distributable
//! artifact operators commit and `rsync`; a lock file or a cache file inside it
//! travels with every copy.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use sha2::{Digest, Sha256};

use ocx_mirror_error::MirrorError;

/// Resolve the cache root: `--cache-dir` if given, else
/// `${XDG_CACHE_HOME:-~/.cache}/ocx-mirror/` (C-037).
pub fn cache_root(cli_override: Option<&Path>) -> PathBuf {
    match cli_override {
        Some(path) => path.to_path_buf(),
        None => default_cache_root(std::env::var_os("XDG_CACHE_HOME"), std::env::home_dir()),
    }
}

/// The `--cache-dir`-absent branch of [`cache_root`], with its two environment
/// reads taken as plain values.
///
/// The seam that lets a test drive the fallback chain without mutating
/// process-global environment state — which, on top of racing every other
/// test in the binary, has needed `unsafe` to write since Rust 1.82.
fn default_cache_root(xdg_cache_home: Option<OsString>, home: Option<PathBuf>) -> PathBuf {
    xdg_cache_home
        .map(PathBuf::from)
        // XDG Base Directory spec: an empty or non-absolute value counts as unset.
        .filter(|path| !path.as_os_str().is_empty() && path.is_absolute())
        .or_else(|| home.map(|home_dir| home_dir.join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("ocx-mirror")
}

/// `sha256(canonicalized output path)`, hex-encoded — the join key C-038's
/// digest file and locks dir share.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when `output` cannot be canonicalized —
/// in practice, when it does not exist yet. Deriving these paths is the
/// caller's responsibility to sequence after the output tree exists.
async fn output_digest(output: &Path) -> Result<String, MirrorError> {
    let canonical = tokio::fs::canonicalize(output).await.map_err(|error| {
        MirrorError::IndexWriteError(format!(
            "cannot canonicalize output path '{}': {error}",
            output.display()
        ))
    })?;
    // Hash the raw encoded bytes, not `Path::display()`'s lossy rendering --
    // two distinct non-UTF-8 paths must not collide onto the same digest.
    let hash = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    Ok(hex::encode(hash))
}

/// `<cache-root>/registry-sync/<sha256(canonicalized output path)>/<as>.digest`
/// (C-038).
///
/// Stable per output tree, never per run: it records the source-catalog digest
/// of the last **fully successful** run, so losing, staling or corrupting it
/// costs one extra comparison pass and never correctness. This is not a resume
/// journal.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when `output` cannot be canonicalized.
pub async fn digest_file(cache_root: &Path, output: &Path, as_name: &str) -> Result<PathBuf, MirrorError> {
    Ok(cache_root
        .join("registry-sync")
        .join(output_digest(output).await?)
        .join(format!("{as_name}.digest")))
}

/// `<cache-root>/registry-sync/locks/<sha256(canonicalized output path)>/`
/// (C-038) — the `locks_root` every [`IndexStore`](ocx_index::IndexStore)
/// for this tree is redirected to.
///
/// **Stable per output tree, never per run.** A per-run lock directory would
/// give each run its own lock and defeat serialization entirely — two
/// concurrent runs would both enter a `CatalogTransaction` and one catalog
/// write would be lost. The stable directory makes a second concurrent run
/// block for up to `SOURCE_LOCK_TIMEOUT` and then error, which is the correct
/// outcome.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when `output` cannot be canonicalized.
pub async fn locks_dir(cache_root: &Path, output: &Path) -> Result<PathBuf, MirrorError> {
    Ok(cache_root
        .join("registry-sync")
        .join("locks")
        .join(output_digest(output).await?))
}

/// Read the source-catalog digest the last fully successful run recorded, if
/// any (C-039).
///
/// An absent, unreadable or malformed file is `Ok(None)` — the short-circuit
/// simply does not fire and the run falls back to the per-root pass.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] only for an I/O failure that is not
/// "absent".
pub async fn read_recorded_digest(path: &Path) -> Result<Option<String>, MirrorError> {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(MirrorError::IndexWriteError(format!(
                "cannot read cached digest '{}': {error}",
                path.display()
            )));
        }
    };
    // Non-UTF-8 content is corruption, not an I/O failure -- same "just
    // compare again" outcome as an absent file, never a hard error.
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(None);
    };
    let digest = text.trim();
    if digest.is_empty() {
        Ok(None)
    } else {
        Ok(Some(digest.to_string()))
    }
}

/// Record the source-catalog digest after a fully successful run (C-039).
///
/// Called **only** on full success: a run with any failure leaves the previous
/// value in place, so the next run re-compares instead of short-circuiting past
/// work that did not land.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the file cannot be written.
pub async fn record_digest(path: &Path, digest: &str) -> Result<(), MirrorError> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|error| {
            MirrorError::IndexWriteError(format!("cannot create cache directory '{}': {error}", parent.display()))
        })?;
    }
    // ponytail: plain write, not a tempfile+rename dance -- the doc above (and
    // C-039) already treats a lost or torn write as harmless (one extra
    // comparison pass next run), so an atomic publish would defend against a
    // risk the design says does not matter.
    tokio::fs::write(path, format!("{digest}\n")).await.map_err(|error| {
        MirrorError::IndexWriteError(format!("cannot write cached digest '{}': {error}", path.display()))
    })
}

/// Why [`check_rollback`] refused an upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollbackRefused {
    /// The offered `expires` is lower than the highest verified one already
    /// served from this output tree: the upstream was rolled back.
    Lower {
        /// The recorded mark.
        stored: DateTime<Utc>,
        /// The lower value the upstream now presents.
        offered: DateTime<Utc>,
    },
    /// The mark file exists and cannot be read or parsed. A mark that cannot
    /// be trusted refuses, never reads as "no mark yet": a torn write would
    /// otherwise erase the rollback bound.
    UnreadableMark {
        /// What was wrong with it.
        reason: String,
    },
}

impl std::fmt::Display for RollbackRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lower { stored, offered } => write!(
                f,
                "upstream index expires {offered} is lower than the {stored} already verified for this output: \
                 a rollback"
            ),
            Self::UnreadableMark { reason } => write!(
                f,
                "the recorded expiry of the upstream index cannot be read ({reason}), so a rollback \
                 could not be ruled out"
            ),
        }
    }
}

impl std::error::Error for RollbackRefused {}

/// `<cache-root>/registry-sync/<sha256(canonicalized output path)>/<as>.mark`:
/// the highest verified upstream `expires` this output tree has published,
/// beside the source's digest file.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when `output` cannot be canonicalized.
pub async fn mark_file(cache_root: &Path, output: &Path, as_name: &str) -> Result<PathBuf, MirrorError> {
    Ok(digest_file(cache_root, output, as_name)
        .await?
        .with_file_name(format!("{as_name}.mark")))
}

/// Record that a source's index was published: the short-circuit
/// digest and, for a `Verified` outcome (`Some`), the highest verified
/// upstream `expires`, never lowered.
///
/// The mark is raised first and the digest written after it, so a failed mark
/// write leaves the digest, and the short-circuit it feeds, as they were.
///
/// The mark file holds one RFC 3339 timestamp and a newline. It is written to a
/// temporary file beside it, synced, then renamed over the old one, so a crash
/// leaves the previous mark or the new one and never a torn file.
///
/// Caller contract: once per source per run, after the final successful index
/// write in every served-index mode; never after a failed or refused source.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the output cannot be canonicalized or
/// a file cannot be written, or when the existing mark cannot be read (it is
/// then left as it is, never overwritten).
pub async fn record_published(
    cache_root: &Path,
    output: &Path,
    as_name: &str,
    catalog_digest: &str,
    verified_expires: Option<DateTime<Utc>>,
) -> Result<(), MirrorError> {
    let path = digest_file(cache_root, output, as_name).await?;
    // The mark first: a digest written ahead of a failed mark write would short-circuit the next
    // run past a mark that never rose.
    if let Some(offered) = verified_expires {
        let mark = mark_file(cache_root, output, as_name).await?;
        // An unreadable mark is not replaced: overwriting it would erase the bound it was meant to hold.
        let stored = read_mark(&mark).await.map_err(|reason| {
            MirrorError::IndexWriteError(format!("cannot raise the expiry mark '{}': {reason}", mark.display()))
        })?;
        if stored.is_none_or(|stored| stored < offered) {
            write_mark(&mark, offered).await?;
        }
    }
    record_digest(&path, catalog_digest).await
}

/// Refuse an upstream whose verified `expires` is lower than the recorded
/// mark. Equal or higher, or no mark yet, is accepted.
///
/// An output tree that does not exist yet has no mark. Any other failure to
/// find or read the mark refuses.
///
/// # Errors
///
/// [`RollbackRefused::Lower`] carrying the stored and the offered expiry;
/// [`RollbackRefused::UnreadableMark`] for a mark file that exists and cannot
/// be read or parsed, which fails closed.
pub async fn check_rollback(
    cache_root: &Path,
    output: &Path,
    as_name: &str,
    verified_expires: DateTime<Utc>,
) -> Result<(), RollbackRefused> {
    match tokio::fs::try_exists(output).await {
        Ok(false) => return Ok(()),
        Ok(true) => {}
        Err(error) => {
            return Err(RollbackRefused::UnreadableMark {
                reason: format!("cannot look at the output tree '{}': {error}", output.display()),
            });
        }
    }
    let mark = mark_file(cache_root, output, as_name)
        .await
        .map_err(|error| RollbackRefused::UnreadableMark {
            reason: error.to_string(),
        })?;
    match read_mark(&mark).await {
        Ok(Some(stored)) if verified_expires < stored => Err(RollbackRefused::Lower {
            stored,
            offered: verified_expires,
        }),
        Ok(_) => Ok(()),
        Err(reason) => Err(RollbackRefused::UnreadableMark { reason }),
    }
}

/// The recorded mark: `Ok(None)` for no file, `Err` (the reason) for a file
/// that exists and is not one RFC 3339 timestamp.
async fn read_mark(path: &Path) -> Result<Option<DateTime<Utc>>, String> {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read '{}': {error}", path.display())),
    };
    let text = String::from_utf8(bytes).map_err(|_| format!("'{}' is not text", path.display()))?;
    DateTime::parse_from_rfc3339(text.trim())
        .map(|instant| Some(instant.with_timezone(&Utc)))
        .map_err(|error| format!("'{}' is not a timestamp: {error}", path.display()))
}

async fn write_mark(path: &Path, expires: DateTime<Utc>) -> Result<(), MirrorError> {
    let text = format!("{}\n", expires.to_rfc3339_opts(SecondsFormat::AutoSi, true));
    write_durably(path, text, "expiry mark").await
}

/// Write `text` to `path` so a crash leaves the previous file or the new one,
/// never a torn one, and the rename survives power loss: a temporary file beside
/// it, synced, renamed over it, then its directory synced on unix.
async fn write_durably(path: &Path, text: String, what: &'static str) -> Result<(), MirrorError> {
    let failed = |error: &dyn std::fmt::Display| {
        MirrorError::IndexWriteError(format!("cannot write {what} '{}': {error}", path.display()))
    };
    let Some(parent) = path.parent() else {
        return Err(failed(&"it has no parent directory"));
    };
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|error| failed(&error))?;
    let target = path.to_path_buf();
    let parent = parent.to_path_buf();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let mut temporary = tempfile::NamedTempFile::new_in(&parent)?;
        std::io::Write::write_all(&mut temporary, text.as_bytes())?;
        temporary.as_file().sync_data()?;
        ocx_util::fs::persist_temp_file(temporary, &target)?;
        // The rename is durable only once its directory entry is.
        #[cfg(unix)]
        std::fs::File::open(&parent)?.sync_all()?;
        Ok(())
    })
    .await
    .map_err(|error| failed(&error))?
    .map_err(|error| failed(&error))
}

/// The digest of the `c/index.json` bytes the record and the seed check compare:
/// `sha256:<hex>`, the form the catalog digest has everywhere else.
pub fn digest_of(bytes: &[u8]) -> String {
    ocx_oci::Algorithm::Sha256.hash(bytes).to_string()
}

/// `<cache-root>/registry-sync/<sha256(canonicalized output path)>/<as>.served`:
/// the digests of the `c/index.json` this mirror last published for the source,
/// beside its mark.
///
/// One line once settled; the old digests plus the new one while a swap may not
/// have landed, so a recovery serving either tree is still recognized.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when `output` cannot be canonicalized.
pub async fn served_catalog_file(cache_root: &Path, output: &Path, as_name: &str) -> Result<PathBuf, MirrorError> {
    Ok(digest_file(cache_root, output, as_name)
        .await?
        .with_file_name(format!("{as_name}.served")))
}

/// What the served-catalog record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServedRecord {
    /// No record: never published by a build that records, or the cache moved.
    Absent,
    /// The recognized digests, each `sha256:<64 lowercase hex>`.
    Digests(Vec<String>),
    /// The file exists and is not a list of digests. Refuses, like an
    /// unreadable mark: reading it as absent would let a torn write drop the anchor.
    Unreadable(String),
}

/// Read the record at `path`.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] for an I/O failure other than "absent".
pub async fn read_served_catalog(path: &Path) -> Result<ServedRecord, MirrorError> {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(ServedRecord::Absent),
        Err(error) => {
            return Err(MirrorError::IndexWriteError(format!(
                "cannot read the served-catalog record '{}': {error}",
                path.display()
            )));
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(ServedRecord::Unreadable("it is not text".to_owned()));
    };
    let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(&text).split('\n').collect();
    if text.is_empty() || !lines.iter().all(|line| is_served_digest(line)) {
        return Ok(ServedRecord::Unreadable(
            "it is not a list of sha256 digests".to_owned(),
        ));
    }
    Ok(ServedRecord::Digests(lines.into_iter().map(str::to_owned).collect()))
}

/// The seed check: `Ok` only for a record of digests that holds the digest of
/// the staged `c/index.json`. The `Err` is the reason, for the refusal's message.
pub fn check_seed(record: &ServedRecord, staged_catalog: Option<&[u8]>) -> Result<(), String> {
    let digests = match record {
        ServedRecord::Absent => return Err("no publish record".to_owned()),
        ServedRecord::Unreadable(why) => return Err(format!("the publish record cannot be read: {why}")),
        ServedRecord::Digests(digests) => digests,
    };
    let Some(catalog) = staged_catalog else {
        return Err("it holds no c/index.json".to_owned());
    };
    let got = digest_of(catalog);
    if digests.contains(&got) {
        Ok(())
    } else {
        Err(format!("its catalog is {got}, the record holds {}", digests.join(", ")))
    }
}

/// Whether `text` is `sha256:<64 lowercase hex>`, the one form the record holds.
pub fn is_served_digest(text: &str) -> bool {
    text.strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// The value parser of `--adopt-served-index=<DIGEST>`.
///
/// # Errors
///
/// The usage message for a value that is not `sha256:<64 lowercase hex>`.
pub fn parse_served_digest(text: &str) -> Result<String, String> {
    if is_served_digest(text) {
        Ok(text.to_owned())
    } else {
        Err("expected sha256:<64 lowercase hex digits>, the digest of the served c/index.json".to_owned())
    }
}

/// What `--adopt-served-index` does with one served catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Adoption {
    /// The record already holds the served digest: nothing to write.
    AlreadyRecognized,
    /// Write the served digest as the record.
    Adopt,
    /// Digests were named and this source serves none of them: left as it is.
    NotNamed,
    /// The record names another digest (or cannot be read) and the operator did
    /// not name this one. The reason, for the refusal.
    Refuse(String),
}

/// The adoption rule. The bare flag (`named` empty) adopts only where no record
/// exists. Named digests adopt exactly the sources serving one of them, whatever
/// their record, so an override is bound to the bytes the operator inspected and
/// never reaches another source unseen.
pub fn adoption(record: &ServedRecord, served: &str, named: &[String]) -> Adoption {
    match record {
        ServedRecord::Digests(digests) if digests.iter().any(|digest| digest == served) => Adoption::AlreadyRecognized,
        _ if !named.is_empty() => {
            if named.iter().any(|digest| digest == served) {
                Adoption::Adopt
            } else {
                Adoption::NotNamed
            }
        }
        ServedRecord::Absent => Adoption::Adopt,
        ServedRecord::Digests(digests) => Adoption::Refuse(format!("the record holds {}", digests.join(", "))),
        ServedRecord::Unreadable(why) => Adoption::Refuse(format!("the record cannot be read: {why}")),
    }
}

/// Replace the record with `digests`, durably.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the file cannot be written.
pub async fn record_served_catalog(path: &Path, digests: &[String]) -> Result<(), MirrorError> {
    let text: String = digests.iter().map(|digest| format!("{digest}\n")).collect();
    write_durably(path, text, "served-catalog record").await
}

/// Remove the record: the tree it described is no longer mirror-signed.
/// An absent record is fine.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the file cannot be removed.
pub async fn forget_served_catalog(path: &Path) -> Result<(), MirrorError> {
    let failed = |error: std::io::Error| {
        MirrorError::IndexWriteError(format!(
            "cannot remove the served-catalog record '{}': {error}",
            path.display()
        ))
    };
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(failed(error)),
    }
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        let parent = parent.to_path_buf();
        tokio::task::spawn_blocking(move || std::fs::File::open(parent)?.sync_all())
            .await
            .map_err(|error| failed(std::io::Error::other(error)))?
            .map_err(failed)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "cache/tests.rs"]
mod tests;
