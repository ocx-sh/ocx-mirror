// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Where a source's index writes go, and how a staged tree replaces the
//! served one.
//!
//! A verbatim or mirror-signed source writes into `<output>/.<as>.stage-<random>`
//! and one atomic swap publishes it; a derived-unsigned source keeps writing in
//! place. `recover_interrupted_swap` finishes what a crashed run left behind.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use ocx_index::IndexStore;
use ocx_mirror_error::MirrorError;

use super::cache::{self, ServedRecord};
use super::served_index::ServedIndex;

/// Where one source's index writes land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTarget {
    /// Directly in `<output>/<as>`, per-package transactions: today's
    /// derived-unsigned behaviour.
    InPlace,
    /// A sibling staging directory `<output>/.<as>.stage-<random>`, swapped
    /// in when the run's index is complete and, if signing, signed.
    Staging(PathBuf),
}

impl OutputTarget {
    /// The directory the source's subtree is written under: `output` for
    /// [`Self::InPlace`] (the store appends `<as>`), the staging directory
    /// otherwise.
    pub fn write_root<'a>(&'a self, output: &'a Path) -> &'a Path {
        match self {
            Self::InPlace => output,
            Self::Staging(path) => path,
        }
    }
}

/// What a mirror-signed source's seed is held to: the served-catalog record and
/// where it lives, for the refusal's message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedGuard {
    pub record: ServedRecord,
    pub record_path: PathBuf,
}

/// The guard for `served`: only a mirror-signed source signs a seed, so only it
/// reads the record.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the record path cannot be derived or
/// the record cannot be read at all.
pub async fn seed_guard(
    served: &ServedIndex,
    cache_root: &Path,
    output: &Path,
    as_name: &str,
) -> Result<Option<SeedGuard>, MirrorError> {
    if *served != ServedIndex::MirrorSigned {
        return Ok(None);
    }
    let record_path = cache::served_catalog_file(cache_root, output, as_name).await?;
    let record = cache::read_served_catalog(&record_path).await?;
    Ok(Some(SeedGuard { record, record_path }))
}

/// The refusal for a seed that is not the tree this mirror last published.
/// `served` is the digest of the served catalog, when there is one to adopt.
fn unrecognized(guard: &SeedGuard, output: &Path, as_name: &str, reason: &str, served: Option<&str>) -> MirrorError {
    let subtree = source_dir(output, as_name);
    // The bare flag adopts only where no record exists; a contradicting record
    // needs the digest named (`cache::adoption`).
    let adopt = match (served, &guard.record) {
        (None, _) => String::new(),
        (Some(_), ServedRecord::Absent) => " If you have checked the served tree and vouch for it as it is, run \
                                             'registry sync' once with '--adopt-served-index' to record it as this \
                                             mirror's own without rebuilding it (every tag stays)."
            .to_owned(),
        (Some(digest), record) => format!(" {}", changed_tree_hint(&subtree, digest, record)),
    };
    MirrorError::ServedIndexUnrecognized(format!(
        "source '{as_name}': the served index '{subtree}' is not the one this mirror last published ({reason}), so it \
         is not signed again; nothing was written. Move '{subtree}' out of '{output}' and run again to rebuild and \
         sign it from the upstream (tags the upstream no longer lists are dropped); if only --cache-dir changed, \
         restore '{record}' instead.{adopt}",
        subtree = subtree.display(),
        output = output.display(),
        record = guard.record_path.display(),
    ))
}

/// The adoption hint where a record exists and does not hold the served
/// digest: a changed tree is the likely tamper case, so the digest is only
/// something to compare against, never a ready-to-paste value.
pub(super) fn changed_tree_hint(subtree: &Path, served: &str, record: &ServedRecord) -> String {
    let compare = format!(
        "compare the hex 'sha256sum {}' prints with {served}, then run 'registry sync' once with \
         '--adopt-served-index=sha256:<that hex>'.",
        subtree.join("c").join("index.json").display(),
    );
    if matches!(record, ServedRecord::Unreadable(_)) {
        format!(
            "The record is damaged, not necessarily the served tree; restoring the record is the safe way out. To \
             adopt the tree as it is instead, {compare}"
        )
    } else {
        format!(
            "The served tree changed after this mirror published it; moving it away is the safe way out. Adopt it \
             only if you can account for that change: {compare}"
        )
    }
}

/// Hold the catalog under `root` to the record: `Ok(None)` when `root` has no
/// served tree at all, so there is nothing to seed from, else the digest of the
/// catalog that passed.
fn check_catalog_under(
    root: &Path,
    output: &Path,
    as_name: &str,
    guard: &SeedGuard,
) -> Result<Option<String>, MirrorError> {
    let catalog_path = IndexStore::new(root).source_catalog_path(as_name);
    let catalog = match std::fs::read(&catalog_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error("read the catalog of", &catalog_path, &error)),
    };
    let served = catalog.as_deref().map(cache::digest_of);
    cache::check_seed(&guard.record, catalog.as_deref())
        .map_err(|reason| unrecognized(guard, output, as_name, &reason, served.as_deref()))?;
    Ok(served)
}

/// The dry run's read-only seed check: the served tree's catalog against the
/// record. Writes nothing; the real run checks the staged copy again.
///
/// # Errors
///
/// [`MirrorError::ServedIndexUnrecognized`] when a served tree exists and is not
/// the recorded one; [`MirrorError::IndexWriteError`] for an unreadable file.
pub fn check_served_seed(output: &Path, as_name: &str, guard: &SeedGuard) -> Result<(), MirrorError> {
    let served = source_dir(output, as_name);
    match std::fs::symlink_metadata(&served) {
        Ok(_) => check_catalog_under(output, output, as_name, guard).map(|_| ()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("look at the served tree", &served, &error)),
    }
}

/// The served `c/index.json` of `as_name`, read once, for `--adopt-served-index`:
/// `None` when nothing is served. Every path component below `output` must be a
/// real directory and the catalog a regular file, as the seed copy demands, so
/// the bytes hashed here are the bytes the next run's staged copy holds.
///
/// # Errors
///
/// [`MirrorError::ServedIndexUnrecognized`] for a symlink, a component that is
/// not a plain name, or a served tree with no catalog;
/// [`MirrorError::IndexWriteError`] for an I/O failure.
pub async fn served_catalog_for_adoption(output: &Path, as_name: &str) -> Result<Option<Vec<u8>>, MirrorError> {
    let (output, as_name) = (output.to_path_buf(), as_name.to_owned());
    blocking(move || read_served_catalog_once(&output, &as_name)).await
}

fn read_served_catalog_once(output: &Path, as_name: &str) -> Result<Option<Vec<u8>>, MirrorError> {
    let served = source_dir(output, as_name);
    match std::fs::symlink_metadata(&served) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error("look at the served tree", &served, &error)),
    }
    let refused = |why: String| {
        MirrorError::ServedIndexUnrecognized(format!(
            "source '{as_name}': '{}' {why}, so there is no served index to adopt; nothing was written",
            served.display()
        ))
    };
    let catalog = IndexStore::new(output).source_catalog_path(as_name);
    let relative = catalog
        .strip_prefix(output)
        .map_err(|_| refused("has a catalog path outside the output directory".to_owned()))?;
    let depth = relative.components().count();
    let mut path = output.to_path_buf();
    for (position, component) in relative.components().enumerate() {
        let std::path::Component::Normal(name) = component else {
            return Err(refused(format!(
                "has a catalog path '{}' that is not plain names",
                relative.display()
            )));
        };
        path.push(name);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(refused("holds no c/index.json".to_owned()));
            }
            Err(error) => return Err(io_error("look at", &path, &error)),
        };
        let expected = if position + 1 == depth {
            meta.is_file()
        } else {
            meta.is_dir()
        };
        if meta.file_type().is_symlink() || !expected {
            return Err(refused(format!(
                "holds '{}', which is a symlink or not the regular file or directory it should be",
                path.display()
            )));
        }
    }
    // The walk above names what is wrong; the read below is what holds if a
    // component is swapped for a symlink after it.
    read_no_follow(output, relative).map(Some).map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData {
            refused(format!(
                "holds '{}', which became a symlink or a special file",
                path.display()
            ))
        } else if error.kind() == std::io::ErrorKind::NotFound {
            // Removed after the walk: the same verdict the walk gives.
            refused("holds no c/index.json".to_owned())
        } else {
            io_error("read the catalog of", &path, &error)
        }
    })
}

/// Read `output/relative` without following a symlink at or below `output`:
/// every directory is opened `O_NOFOLLOW` relative to its parent's handle, the
/// leaf too, and the handle must be a regular file. A symlink or special file
/// is `InvalidData`. A hardlinked catalog is read: its bytes are what is hashed.
#[cfg(target_os = "linux")]
fn read_no_follow(output: &Path, relative: &Path) -> std::io::Result<Vec<u8>> {
    use rustix::fs::{CWD, FileType, Mode, OFlags, fstat, openat};
    use rustix::io::Errno;
    let refused = |errno: Errno| match errno {
        Errno::LOOP | Errno::NOTDIR => std::io::Error::new(std::io::ErrorKind::InvalidData, errno),
        other => other.into(),
    };
    let names: Vec<_> = relative.components().map(|part| part.as_os_str().to_owned()).collect();
    let Some((leaf, directories)) = names.split_last() else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no catalog path"));
    };
    let directory_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut directory = openat(CWD, output, directory_flags, Mode::empty())?;
    for name in directories {
        directory = openat(
            &directory,
            name.as_os_str(),
            directory_flags | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(refused)?;
    }
    // NONBLOCK: a FIFO in the leaf's place must not hang the open.
    let file = openat(
        &directory,
        leaf.as_os_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(refused)?;
    if FileType::from_raw_mode(fstat(&file)?.st_mode) != FileType::RegularFile {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::fs::File::from(file), &mut bytes)?;
    Ok(bytes)
}

/// Elsewhere only the walk in [`read_served_catalog_once`] guards the read.
#[cfg(not(target_os = "linux"))]
fn read_no_follow(output: &Path, relative: &Path) -> std::io::Result<Vec<u8>> {
    std::fs::read(output.join(relative))
}

/// The target a served-index mode writes into: verbatim and mirror-signed
/// output is staged, derived unsigned stays in place.
///
/// A staged mode creates `<output>/.<as>.stage-<random>` (a sibling on the
/// same filesystem, `0700` on unix) and seeds `<stage>/<as>` with a byte-for-byte
/// copy of the served subtree minus its signature, which the mode's own writer
/// produces anew. A symlink anywhere in the served tree is refused, never
/// followed.
///
/// With a `guard`, the staged `c/index.json` is checked against the record
/// before any write: the seed is signed as the mirror's own, so a hand-edited
/// served tree must not reach the signer.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the stage cannot be created or seeded;
/// [`MirrorError::ServedIndexUnrecognized`] when the seed fails the `guard`.
/// The half-built stage is removed first.
///
/// The second value is the digest of the seed catalog the `guard` accepted;
/// `None` when nothing was seeded or no guard applies.
pub async fn output_target(
    served: &ServedIndex,
    output: &Path,
    as_name: &str,
    guard: Option<SeedGuard>,
) -> Result<(OutputTarget, Option<String>), MirrorError> {
    if !matches!(served, ServedIndex::Verbatim | ServedIndex::MirrorSigned) {
        return Ok((OutputTarget::InPlace, None));
    }
    let (output, as_name) = (output.to_path_buf(), as_name.to_owned());
    blocking(move || create_stage(&output, &as_name, guard.as_ref()))
        .await
        .map(|(stage, seed)| (OutputTarget::Staging(stage), seed))
}

/// Complete or roll back a swap an earlier run left half done, and remove
/// leftover `.<as>.stage-*` directories. Runs at the start of a run.
///
/// A swap marker (`<output>/.<as>.swap`) is resolved from what is on disk:
/// the served path is kept when it exists (it is a complete tree, old or new),
/// the staged tree is moved in when the served path is empty (it was complete
/// before the marker was written), and the old tree is moved back when neither
/// is left. The marker and every leftover stage directory of this source go
/// last.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the marker cannot be read or
/// understood, or a rename or removal fails.
pub async fn recover_interrupted_swap(output: &Path, as_name: &str) -> Result<(), MirrorError> {
    let (output, as_name) = (output.to_path_buf(), as_name.to_owned());
    blocking(move || recover(&output, &as_name)).await
}

/// Swap the staged tree in for the served one. A no-op for
/// [`OutputTarget::InPlace`].
///
/// On Linux one `renameat2(RENAME_EXCHANGE)` swaps the two trees atomically; a
/// filesystem or OS without it takes two renames under a recovery marker. The
/// old tree is removed afterwards. On failure before the served path is
/// replaced the old tree stays as it was.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when a rename fails (on Windows, while a
/// handle is open on the served tree).
pub async fn swap(target: &OutputTarget, output: &Path, as_name: &str) -> Result<(), MirrorError> {
    let OutputTarget::Staging(stage_dir) = target else {
        return Ok(());
    };
    let (stage_dir, output, as_name) = (stage_dir.clone(), output.to_path_buf(), as_name.to_owned());
    blocking(move || swap_staged(&stage_dir, &output, &as_name, Strategy::Auto)).await
}

/// Remove the staging directory of a source whose run failed before the swap,
/// so the served subtree stays as it was and nothing is left behind. A no-op
/// for [`OutputTarget::InPlace`] and for a directory already gone.
///
/// Refuses a directory that is not `<output>/.<as>.stage-*`: a caller bug must
/// not turn this into a recursive delete of something else. The removal never
/// follows a symlink.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the directory is not this source's
/// stage or cannot be removed.
pub async fn discard(target: &OutputTarget, output: &Path, as_name: &str) -> Result<(), MirrorError> {
    let OutputTarget::Staging(stage_dir) = target else {
        return Ok(());
    };
    if !is_stage_dir(stage_dir, output, as_name) {
        return Err(MirrorError::IndexWriteError(format!(
            "'{}' is not a staging directory of '{as_name}' in '{}'; not removed",
            stage_dir.display(),
            output.display()
        )));
    }
    let stage_dir = stage_dir.clone();
    blocking(move || match std::fs::remove_dir_all(&stage_dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("remove the staging directory", &stage_dir, &error)),
    })
    .await
}

/// How a swap replaces the served tree. [`Self::Auto`] is the production
/// choice; the rest let a test force a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strategy {
    /// The atomic exchange where the platform has it, the two renames otherwise.
    Auto,
    /// The two renames under a marker, whatever the platform offers. Only a
    /// test forces it: production reaches the renames through [`Self::Auto`].
    #[cfg(test)]
    TwoRename,
    /// As [`Self::TwoRename`], dying between the renames: a crash.
    #[cfg(test)]
    TwoRenameStopAfterFirst,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, MirrorError> + Send + 'static,
) -> Result<T, MirrorError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| MirrorError::IndexWriteError(format!("an index staging task failed: {error}")))?
}

pub(super) fn io_error(what: &str, path: &Path, error: &std::io::Error) -> MirrorError {
    MirrorError::IndexWriteError(format!("cannot {what} '{}': {error}", path.display()))
}

/// `<root>/<source dir of as_name>`: the store's own naming, so a staged and a
/// served tree line up.
pub(super) fn source_dir(root: &Path, as_name: &str) -> PathBuf {
    let catalog = IndexStore::new(root).source_catalog_path(as_name);
    catalog
        .ancestors()
        .nth(2)
        .map_or_else(|| root.join(as_name), Path::to_path_buf)
}

fn source_name(as_name: &str) -> String {
    source_dir(Path::new(""), as_name)
        .file_name()
        .map_or_else(|| as_name.to_owned(), |name| name.to_string_lossy().into_owned())
}

fn stage_prefix(as_name: &str) -> String {
    format!(".{}.stage-", source_name(as_name))
}

/// Whether `name` is a staging directory name of this source:
/// `.<as>.stage-<random>`, the random part alphanumeric and non-empty. A dot
/// in it means another source's stage (`.up.stage-a` vs `.up.stage-a.stage-b`).
fn is_stage_name(name: &str, as_name: &str) -> bool {
    name.strip_prefix(&stage_prefix(as_name))
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Whether `dir` is `<output>/.<as>.stage-<random>`: the one rule that every
/// removal and every recovery of a stage applies, so none of them acts on a
/// directory a marker or a caller merely names.
fn is_stage_dir(dir: &Path, output: &Path, as_name: &str) -> bool {
    dir.parent() == Some(output)
        && dir
            .file_name()
            .is_some_and(|name| is_stage_name(&name.to_string_lossy(), as_name))
}

fn marker_path(output: &Path, as_name: &str) -> PathBuf {
    output.join(format!(".{}.swap", source_name(as_name)))
}

/// The served tree, the staged tree and the slot the old tree moves to while
/// the two-rename path runs.
fn swap_paths(stage_dir: &Path, output: &Path, as_name: &str) -> (PathBuf, PathBuf, PathBuf) {
    (
        source_dir(output, as_name),
        source_dir(stage_dir, as_name),
        stage_dir.join(format!("{}.old", source_name(as_name))),
    )
}

fn create_stage(
    output: &Path,
    as_name: &str,
    guard: Option<&SeedGuard>,
) -> Result<(PathBuf, Option<String>), MirrorError> {
    std::fs::create_dir_all(output).map_err(|error| io_error("create the output directory", output, &error))?;
    let mut builder = tempfile::Builder::new();
    let prefix = stage_prefix(as_name);
    builder.prefix(&prefix);
    // The default is 0777 minus the umask: the stage holds the unpublished tree.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let created = builder
        .tempdir_in(output)
        .map_err(|error| io_error("create a staging directory in", output, &error))?
        .keep();
    // tempfile hands back an absolute path; `is_stage_dir` compares against
    // `output` as the caller wrote it, so rebuild the stage in that form.
    let stage = created.file_name().map_or(created.clone(), |name| output.join(name));
    let served = source_dir(output, as_name);
    let seeded = match std::fs::symlink_metadata(&served) {
        Ok(_) => copy_tree(
            &served,
            &source_dir(&stage, as_name),
            Path::new(""),
            &Path::new("c").join("index.json.sigstore.json"),
        )
        .and_then(|()| guard.map_or(Ok(None), |guard| check_catalog_under(&stage, output, as_name, guard))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error("look at the served tree", &served, &error)),
    };
    match seeded {
        Ok(seed) => Ok((stage, seed)),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&stage);
            Err(error)
        }
    }
}

/// Copy `src` to `dst` byte for byte, skipping `skip` (relative to the tree
/// root, `rel` is the position of `src`). Symlinks and special files are
/// refused: a served tree holds neither, and following one would stage bytes
/// from outside it.
fn copy_tree(src: &Path, dst: &Path, rel: &Path, skip: &Path) -> Result<(), MirrorError> {
    let meta = std::fs::symlink_metadata(src).map_err(|error| io_error("look at", src, &error))?;
    if meta.is_dir() {
        std::fs::create_dir(dst).map_err(|error| io_error("create", dst, &error))?;
        for entry in std::fs::read_dir(src).map_err(|error| io_error("list", src, &error))? {
            let entry = entry.map_err(|error| io_error("list", src, &error))?;
            let child = rel.join(entry.file_name());
            if child != skip {
                copy_tree(&entry.path(), &dst.join(entry.file_name()), &child, skip)?;
            }
        }
        std::fs::set_permissions(dst, meta.permissions()).map_err(|error| io_error("set permissions on", dst, &error))
    } else if meta.is_file() {
        std::fs::copy(src, dst)
            .map(drop)
            .map_err(|error| io_error("copy", src, &error))
    } else {
        Err(MirrorError::IndexWriteError(format!(
            "the served tree holds '{}', which is not a regular file or directory (symlinks are refused)",
            src.display()
        )))
    }
}

/// Replace the served tree with the staged one, then remove the stage directory.
fn swap_staged(stage_dir: &Path, output: &Path, as_name: &str, strategy: Strategy) -> Result<(), MirrorError> {
    let (served, staged, old) = swap_paths(stage_dir, output, as_name);
    let served_exists = match std::fs::symlink_metadata(&served) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(io_error("look at the served tree", &served, &error)),
    };
    // The stage is built private (0700, 0600 temp files, modes copied from an
    // earlier run's tree); the served tree must be readable by the web server.
    make_readable(&staged)?;
    if !served_exists {
        // Nothing is served yet: one plain rename, no window to protect.
        std::fs::rename(&staged, &served).map_err(|error| io_error("move the staged tree to", &served, &error))?;
    } else if strategy == Strategy::Auto
        && exchange(&staged, &served).map_err(|error| io_error("swap in", &served, &error))?
    {
        // The old tree now sits at the staged path.
    } else {
        swap_by_two_renames(output, as_name, (&served, &staged, &old), strategy)?;
    }
    if let Err(error) = std::fs::remove_dir_all(stage_dir) {
        // The new tree is served; the next run's recovery removes what is left.
        tracing::warn!("cannot remove the staging directory '{}': {error}", stage_dir.display());
    }
    Ok(())
}

/// Set files 0644 and directories 0755 under `dir`, repairing a tree an
/// earlier run left private. Symlinks never occur here; `copy_tree` refuses them.
#[cfg(unix)]
fn make_readable(dir: &Path) -> Result<(), MirrorError> {
    use std::os::unix::fs::PermissionsExt as _;
    for entry in std::fs::read_dir(dir).map_err(|error| io_error("list", dir, &error))? {
        let path = entry.map_err(|error| io_error("list", dir, &error))?.path();
        if path.is_dir() {
            make_readable(&path)?;
        } else {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
                .map_err(|error| io_error("set permissions on", &path, &error))?;
        }
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| io_error("set permissions on", dir, &error))
}

#[cfg(not(unix))]
fn make_readable(_dir: &Path) -> Result<(), MirrorError> {
    Ok(())
}

/// `true` when the two trees were exchanged atomically, `false` when the
/// platform or filesystem cannot (the caller falls back).
#[cfg(target_os = "linux")]
fn exchange(staged: &Path, served: &Path) -> std::io::Result<bool> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    match renameat_with(CWD, staged, CWD, served, RenameFlags::EXCHANGE) {
        Ok(()) => Ok(true),
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => Ok(false),
        Err(errno) => Err(errno.into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn exchange(_staged: &Path, _served: &Path) -> std::io::Result<bool> {
    Ok(false)
}

fn swap_by_two_renames(
    output: &Path,
    as_name: &str,
    (served, staged, old): (&Path, &Path, &Path),
    strategy: Strategy,
) -> Result<(), MirrorError> {
    let marker = marker_path(output, as_name);
    write_swap_marker(output, as_name, served, staged, old)?;
    if let Err(error) = std::fs::rename(served, old) {
        let _ = std::fs::remove_file(&marker);
        return Err(io_error("move the served tree aside from", served, &error));
    }
    #[cfg(test)]
    if strategy == Strategy::TwoRenameStopAfterFirst {
        return Err(MirrorError::IndexWriteError(
            "injected stop between the two renames".into(),
        ));
    }
    let _ = strategy;
    if let Err(error) = std::fs::rename(staged, served) {
        return match std::fs::rename(old, served) {
            Ok(()) => {
                let _ = std::fs::remove_file(&marker);
                Err(io_error("move the staged tree to", served, &error))
            }
            // The marker stays: the next run's recovery puts the old tree back.
            Err(rollback) => Err(MirrorError::IndexWriteError(format!(
                "cannot move the staged tree to '{}' ({error}) nor put the old tree back ({rollback}); the next run restores it",
                served.display()
            ))),
        };
    }
    std::fs::remove_file(&marker).map_err(|error| io_error("remove the swap marker", &marker, &error))
}

/// The marker names both trees of a swap as JSON. It is written to a temporary
/// file, synced and renamed, so a reader sees it whole or not at all.
fn write_swap_marker(
    output: &Path,
    as_name: &str,
    served: &Path,
    staged: &Path,
    old: &Path,
) -> Result<(), MirrorError> {
    use std::io::Write;
    let path = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| MirrorError::IndexWriteError(format!("the path '{}' is not valid UTF-8", path.display())))
    };
    let body = serde_json::json!({ "served": path(served)?, "staged": path(staged)?, "old": path(old)? }).to_string();
    let marker = marker_path(output, as_name);
    let mut file =
        tempfile::NamedTempFile::new_in(output).map_err(|error| io_error("create a swap marker in", output, &error))?;
    file.write_all(body.as_bytes())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|error| io_error("write the swap marker", &marker, &error))?;
    file.persist(&marker)
        .map_err(|error| io_error("place the swap marker", &marker, &error.error))?;
    #[cfg(unix)]
    std::fs::File::open(output)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| io_error("sync", output, &error))?;
    Ok(())
}

/// The three paths a marker names, checked against where this run's source
/// puts them: a marker that points elsewhere is not one of ours.
fn read_swap_marker(output: &Path, as_name: &str, marker: &Path) -> Result<(PathBuf, PathBuf, PathBuf), MirrorError> {
    let text = std::fs::read_to_string(marker).map_err(|error| io_error("read the swap marker", marker, &error))?;
    let unusable = || {
        MirrorError::IndexWriteError(format!(
            "the swap marker '{}' is not one this run understands; remove it once '{}' is a complete tree",
            marker.display(),
            source_dir(output, as_name).display()
        ))
    };
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| unusable())?;
    let field = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .ok_or_else(unusable)
    };
    let (served, staged, old) = (field("served")?, field("staged")?, field("old")?);
    let stage_dir = staged.parent().ok_or_else(unusable)?;
    if !is_stage_dir(stage_dir, output, as_name)
        || (served.clone(), staged.clone(), old.clone()) != swap_paths(stage_dir, output, as_name)
    {
        return Err(unusable());
    }
    // A symlink here would have recovery rename and remove whatever it points
    // at, and the marker is a file an operator or an earlier crash left.
    if !std::fs::symlink_metadata(stage_dir).is_ok_and(|meta| meta.is_dir()) {
        return Err(unusable());
    }
    Ok((served, staged, old))
}

fn exists(path: &Path) -> Result<bool, MirrorError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error("look at", path, &error)),
    }
}

fn recover(output: &Path, as_name: &str) -> Result<(), MirrorError> {
    let marker = marker_path(output, as_name);
    if exists(&marker)? {
        let (served, staged, old) = read_swap_marker(output, as_name, &marker)?;
        if !exists(&served)? {
            // Both candidates were complete before the marker was written.
            let restore = if exists(&staged)? { &staged } else { &old };
            if exists(restore)? {
                std::fs::rename(restore, &served)
                    .map_err(|error| io_error("restore the served tree from", restore, &error))?;
            } else {
                tracing::warn!(
                    "the swap of '{as_name}' left no tree to restore at '{}'",
                    served.display()
                );
            }
        }
        std::fs::remove_file(&marker).map_err(|error| io_error("remove the swap marker", &marker, &error))?;
    }
    for stage in leftover_stages(output, as_name)? {
        std::fs::remove_dir_all(&stage).map_err(|error| io_error("remove the leftover stage", &stage, &error))?;
    }
    Ok(())
}

/// The `.<as>.stage-*` directories of this source under `output`.
fn leftover_stages(output: &Path, as_name: &str) -> Result<Vec<PathBuf>, MirrorError> {
    let entries = match std::fs::read_dir(output) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error("list", output, &error)),
    };
    let mut stages = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error("list", output, &error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_stage_name(&name, as_name) && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            stages.push(entry.path());
        }
    }
    Ok(stages)
}

/// Whether an earlier run left a swap marker or a staging directory of this
/// source: what [`recover_interrupted_swap`] would act on. Reads only, so a
/// dry run can say it is leaving them.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the output directory cannot be listed.
pub async fn interrupted_swap_pending(output: &Path, as_name: &str) -> Result<bool, MirrorError> {
    let (output, as_name) = (output.to_path_buf(), as_name.to_owned());
    blocking(move || Ok(exists(&marker_path(&output, &as_name))? || !leftover_stages(&output, &as_name)?.is_empty()))
        .await
}

/// Whether the served subtree holds `c/index.json.sigstore.json` now: the
/// *served signed* input of the served-index rule.
///
/// Only an absent file is `false`: a tree an existing spec produced never
/// holds one. A symlink at that path counts as present even when it dangles.
/// Any other failure to look is an error, because answering `false` for a
/// tree that could not be read would let the downgrade guard pass over a
/// signed one.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the probe fails for any reason but
/// the file being absent.
pub async fn served_index_signed(output: &Path, as_name: &str) -> Result<bool, MirrorError> {
    let signature = IndexStore::new(output)
        .source_catalog_path(as_name)
        .with_file_name("index.json.sigstore.json");
    match tokio::fs::symlink_metadata(&signature).await {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(MirrorError::IndexWriteError(format!(
            "cannot tell whether the served index of '{as_name}' is signed ('{}'): {error}",
            signature.display()
        ))),
    }
}

/// Whether the served `c/index.json.sigstore.json` reads as a Sigstore bundle
/// carrying a DSSE envelope: within the size cap the verifier applies, parsed
/// by the same `sigstore::bundle::Bundle` type `ocx_sign` parses, with a
/// non-empty `dsseEnvelope.payload`, a non-empty `dsseEnvelope.signatures` list
/// and a `verificationMaterial` object. Structure only; the mirror does not verify its
/// own signature on every run. An absent, unreadable or unparseable file is
/// `false`: the tree does not carry a signature a client can use, and the
/// caller signs again rather than aborting the run.
pub async fn served_signature_usable(output: &Path, as_name: &str) -> bool {
    let signature = IndexStore::new(output)
        .source_catalog_path(as_name)
        .with_file_name("index.json.sigstore.json");
    let bytes = match tokio::fs::read(&signature).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(error) => {
            tracing::warn!("cannot read the served signature '{}': {error}", signature.display());
            return false;
        }
    };
    if bytes.len() > super::index_check::SIGNATURE_BYTES_CAP {
        return false;
    }
    serde_json::from_slice::<sigstore::bundle::Bundle>(&bytes)
        .ok()
        .and_then(|bundle| serde_json::to_value(bundle).ok())
        .and_then(|bundle| {
            let envelope = bundle.get("dsseEnvelope")?;
            let payload = envelope.get("payload")?.as_str()?;
            let signatures = envelope.get("signatures")?.as_array()?;
            Some(!payload.is_empty() && !signatures.is_empty() && bundle.get("verificationMaterial")?.is_object())
        })
        .unwrap_or(false)
}

/// Whether the served catalog of a mirror-signed source must be signed again
/// now: its `expires` is less than half of `index_expires_in_days` away, or
/// cannot be read. Without this, a source whose upstream never changes would
/// keep the short-circuit until the signature lapses.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the probe fails in a way that is not
/// an unreadable catalog.
pub async fn renewal_due(
    output: &Path,
    as_name: &str,
    now: DateTime<Utc>,
    index_expires_in_days: u32,
) -> Result<bool, MirrorError> {
    let catalog = IndexStore::new(output).source_catalog_path(as_name);
    let bytes = match tokio::fs::read(&catalog).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(io_error("read the served catalog", &catalog, &error)),
    };
    let expires = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|catalog| catalog.get("expires")?.as_str().map(str::to_owned))
        .and_then(|expires| DateTime::parse_from_rfc3339(&expires).ok());
    let half_lifetime = chrono::Duration::hours(i64::from(index_expires_in_days) * 12);
    Ok(expires.is_none_or(|expires| expires.with_timezone(&Utc) - now < half_lifetime))
}

/// Remove a stale `c/index.json.sigstore.json` from the served subtree before
/// the first catalog commit of a derived-unsigned run, so no window serves a
/// new catalog beside an old signature. A symlink is removed, not followed;
/// an absent file is fine.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the removal fails for any other reason.
pub async fn remove_stale_signature(output: &Path, as_name: &str) -> Result<(), MirrorError> {
    let signature = IndexStore::new(output)
        .source_catalog_path(as_name)
        .with_file_name("index.json.sigstore.json");
    match tokio::fs::remove_file(&signature).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("remove the stale signature", &signature, &error)),
    }
}

/// One event a run reports to an [`IndexPublishLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishEvent {
    /// An index file of the source's served tree was written, or the staged
    /// tree swapped in.
    IndexWrite { as_name: String },
    /// `cache::record_published` ran for the source.
    RecordPublished {
        as_name: String,
        verified_expires: Option<DateTime<Utc>>,
    },
}

/// The smallest observer of a run's index writes and publish records.
///
/// The per-mode publish-record contract tests read it: exactly one
/// [`PublishEvent::RecordPublished`] per source per run, after the last
/// [`PublishEvent::IndexWrite`], `Some` only for a `Verified` upstream, none
/// after a refused source. Cloning shares the log.
#[derive(Debug, Clone, Default)]
pub struct IndexPublishLog {
    events: Arc<Mutex<Vec<PublishEvent>>>,
}

impl IndexPublishLog {
    /// Append an event.
    pub fn push(&self, event: PublishEvent) {
        // A poisoned log means a test thread panicked mid-push; the events
        // already pushed are still the record.
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    }

    /// The events so far, in order.
    pub fn events(&self) -> Vec<PublishEvent> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
#[path = "stage/tests.rs"]
mod tests;
