// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The one `.crate` reader behind [`scan_crate`](super::scan_crate) and
//! [`unpack_crate`](super::unpack_crate) (adr_cargo_source_kind.md § C2
//! "Scan"). A `.crate` is attacker-controlled bytes: every bound and path rule
//! lives in [`walk`], so scan and unpack cannot disagree.

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};

use super::{CargoSourceError, CrateName, UnpackReport};

/// Decompressed bytes of the whole tar.
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
/// `Cargo.toml` and the toolchain files.
const MAX_SMALL_FILE: u64 = 1024 * 1024;

/// The shared bounds; lowered in tests.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub max_unpacked_bytes: u64,
    pub max_entries: usize,
}

impl Limits {
    pub(super) const DEFAULT: Self = Self {
        max_unpacked_bytes: MAX_UNPACKED_BYTES,
        max_entries: MAX_ENTRIES,
    };
}

/// What a scan yields: the raw material of the manifest parse.
#[derive(Debug, Default)]
pub(super) struct Scan {
    /// Every entry path relative to the package root (files and directories).
    pub entries: Vec<PathBuf>,
    pub cargo_toml: String,
    pub rust_toolchain_toml: Option<String>,
    pub rust_toolchain_legacy: Option<String>,
    pub has_lock: bool,
}

fn malformed(msg: impl Into<String>) -> CargoSourceError {
    CargoSourceError::Malformed(msg.into())
}

/// Counts decompressed bytes and fails the read once past the bound.
struct Capped<R> {
    inner: R,
    left: u64,
    exceeded: Rc<Cell<bool>>,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n as u64 > self.left {
            self.exceeded.set(true);
            return Err(io::Error::other("decompressed size bound exceeded"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// Validate `path` against `root` and return it relative to the package root.
fn relative(path: &Path, root: &str) -> Result<PathBuf, CargoSourceError> {
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Normal(first)) if first == root => {}
        _ => return Err(malformed(format!("crate entry {path:?} is not under {root}/"))),
    }
    let mut rel = PathBuf::new();
    for c in parts {
        match c {
            Component::Normal(p) => {
                // Windows strips trailing dots/spaces, reads `:` as a stream and `\` as a separator, so such a
                // name lands as `.cargo` or `rust-toolchain.toml` past the root filter; non-UTF-8 would skip it.
                if p.to_str()
                    .is_none_or(|s| s.ends_with(['.', ' ']) || s.contains([':', '\\']))
                {
                    return Err(malformed(format!(
                        "crate entry {path:?} has a component Windows resolves to another name"
                    )));
                }
                rel.push(p);
            }
            _ => return Err(malformed(format!("crate entry {path:?} escapes {root}/"))),
        }
    }
    Ok(rel)
}

fn read_small(entry: &mut impl Read, size: u64, what: &str) -> Result<Vec<u8>, CargoSourceError> {
    if size > MAX_SMALL_FILE {
        return Err(malformed(format!("{what} exceeds 1 MiB")));
    }
    let mut buf = Vec::new();
    entry
        .take(MAX_SMALL_FILE + 1)
        .read_to_end(&mut buf)
        .map_err(|e| malformed(format!("cannot read {what}: {e}")))?;
    if buf.len() as u64 > MAX_SMALL_FILE {
        return Err(malformed(format!("{what} exceeds 1 MiB")));
    }
    Ok(buf)
}

fn utf8(buf: Vec<u8>, what: &str) -> Result<String, CargoSourceError> {
    String::from_utf8(buf).map_err(|_| malformed(format!("{what} is not UTF-8")))
}

/// What the sink is handed for one accepted entry.
pub(super) struct Item<'a> {
    pub rel: &'a Path,
    pub is_dir: bool,
    pub mode: u32,
    pub data: &'a mut dyn Read,
}

/// Read the archive under every bound, calling `sink` for each accepted entry
/// (the package root itself excluded) and returning the scan material.
pub(super) fn walk(
    crate_bytes: &[u8],
    name: &CrateName,
    version: &semver::Version,
    limits: &Limits,
    sink: &mut dyn FnMut(Item<'_>) -> Result<(), CargoSourceError>,
) -> Result<Scan, CargoSourceError> {
    let root = format!("{name}-{version}");
    let exceeded = Rc::new(Cell::new(false));
    let reader = Capped {
        inner: GzDecoder::new(crate_bytes),
        left: limits.max_unpacked_bytes,
        exceeded: Rc::clone(&exceeded),
    };
    let too_large =
        || CargoSourceError::CrateTooLarge(format!("crate unpacks past {} bytes", limits.max_unpacked_bytes));
    let io_err = |e: io::Error| {
        if exceeded.get() {
            too_large()
        } else {
            malformed(format!("unreadable crate archive: {e}"))
        }
    };

    // A read that hit the decompression bound surfaces as an io error deeper down.
    let fix = |e: CargoSourceError| if exceeded.get() { too_large() } else { e };

    let mut scan = Scan::default();
    let mut seen_manifest = false;
    let mut count = 0usize;
    let mut archive = Archive::new(reader);
    for entry in archive.entries().map_err(&io_err)? {
        let mut entry = entry.map_err(&io_err)?;
        count += 1;
        if count > limits.max_entries {
            return Err(CargoSourceError::CrateTooLarge(format!(
                "crate holds more than {} entries",
                limits.max_entries
            )));
        }
        let kind = entry.header().entry_type();
        let is_dir = match kind {
            EntryType::Regular => false,
            EntryType::Directory => true,
            other => return Err(malformed(format!("crate holds a forbidden entry type {other:?}"))),
        };
        let path = entry.path().map_err(&io_err)?.into_owned();
        let rel = relative(&path, &root)?;
        if rel.as_os_str().is_empty() {
            if !is_dir {
                return Err(malformed(format!("crate entry {path:?} is the package root as a file")));
            }
            continue;
        }
        let mode = entry.header().mode().unwrap_or(0o644);
        let size = entry.size();
        scan.entries.push(rel.clone());

        let special = if is_dir { None } else { rel.to_str() };
        if let Some(n) = special
            && !n.contains(['/', '\\'])
            && ["Cargo.toml", "Cargo.lock"]
                .iter()
                .any(|exact| n != *exact && folds_equal(n, exact))
        {
            return Err(malformed(format!(
                "crate entry {n:?} is a case variant of a cargo root file"
            )));
        }
        let held = match special {
            Some("Cargo.toml") => {
                if std::mem::replace(&mut seen_manifest, true) {
                    return Err(malformed("crate holds more than one Cargo.toml"));
                }
                let buf = read_small(&mut entry, size, "Cargo.toml").map_err(&fix)?;
                scan.cargo_toml = utf8(buf.clone(), "Cargo.toml")?;
                Some(buf)
            }
            Some(f @ ("rust-toolchain.toml" | "rust-toolchain")) => {
                let buf = read_small(&mut entry, size, f).map_err(&fix)?;
                let text = utf8(buf.clone(), f)?;
                if f == "rust-toolchain" {
                    scan.rust_toolchain_legacy = Some(text);
                } else {
                    scan.rust_toolchain_toml = Some(text);
                }
                Some(buf)
            }
            Some("Cargo.lock") => {
                scan.has_lock = true;
                None
            }
            _ => None,
        };
        match held {
            Some(buf) => sink(Item {
                rel: &rel,
                is_dir,
                mode,
                data: &mut buf.as_slice(),
            })
            .map_err(&fix)?,
            None => sink(Item {
                rel: &rel,
                is_dir,
                mode,
                data: &mut entry,
            })
            .map_err(&fix)?,
        }
    }
    if !seen_manifest {
        return Err(malformed("crate holds no package-root Cargo.toml"));
    }
    toml::from_str::<toml::Table>(&scan.cargo_toml)
        .map_err(|e| malformed(format!("Cargo.toml is not valid TOML: {e}")))?;
    Ok(scan)
}

pub(super) fn scan(
    crate_bytes: &[u8],
    name: &CrateName,
    version: &semver::Version,
    limits: &Limits,
) -> Result<Scan, CargoSourceError> {
    walk(crate_bytes, name, version, limits, &mut |_| Ok(()))
}

/// Case-insensitive filesystems (APFS, NTFS) fold some non-ASCII letters onto ASCII, so ASCII folding is too narrow.
fn folds_equal(a: &str, b: &str) -> bool {
    a.to_uppercase() == b.to_uppercase() || a.to_lowercase() == b.to_lowercase()
}

/// Package-root material `prepare` must not feed to a build.
fn skipped_root(rel: &Path) -> Option<String> {
    let mut parts = rel.components();
    let Some(Component::Normal(first)) = parts.next() else {
        return None;
    };
    let first = first.to_str()?;
    let is_root_file = parts.next().is_none();
    let hit = folds_equal(first, ".cargo")
        || (is_root_file && (folds_equal(first, "rust-toolchain") || folds_equal(first, "rust-toolchain.toml")));
    hit.then(|| first.to_owned())
}

/// Create each missing directory of `rel`'s parent chain under `dest`, refusing
/// a pre-existing symlink or non-directory on the way.
fn ensure_dirs(dest: &Path, rel: &Path, verified: &mut HashSet<PathBuf>) -> Result<PathBuf, CargoSourceError> {
    let mut cur = dest.to_path_buf();
    for c in rel.components() {
        cur.push(c);
        if verified.contains(&cur) {
            continue;
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(malformed(format!("unpack target {cur:?} is not a plain directory"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir(&cur).map_err(|e| malformed(format!("cannot create {cur:?}: {e}")))?;
            }
            Err(e) => return Err(malformed(format!("cannot inspect {cur:?}: {e}"))),
        }
        verified.insert(cur.clone());
    }
    Ok(cur)
}

pub(super) fn unpack(
    crate_bytes: &[u8],
    name: &CrateName,
    version: &semver::Version,
    dest: &Path,
    limits: &Limits,
) -> Result<UnpackReport, CargoSourceError> {
    std::fs::create_dir_all(dest).map_err(|e| malformed(format!("cannot create {dest:?}: {e}")))?;
    let mut report = UnpackReport::default();
    let mut verified = HashSet::new();
    walk(crate_bytes, name, version, limits, &mut |item| {
        if let Some(skipped) = skipped_root(item.rel) {
            if !report.skipped.contains(&skipped) {
                report.skipped.push(skipped);
            }
            return Ok(());
        }
        if item.is_dir {
            ensure_dirs(dest, item.rel, &mut verified)?;
            return Ok(());
        }
        let parent = item.rel.parent().unwrap_or(Path::new(""));
        let dir = ensure_dirs(dest, parent, &mut verified)?;
        let target = dir.join(item.rel.file_name().unwrap_or_default());
        let mut opts = OpenOptions::new();
        // create_new is O_EXCL: it refuses an existing path, a symlink included.
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, item.mode & 0o777);
        let mut file = opts
            .open(&target)
            .map_err(|e| malformed(format!("cannot create {target:?}: {e}")))?;
        io::copy(item.data, &mut file).map_err(|e| malformed(format!("cannot write {target:?}: {e}")))?;
        Ok(())
    })?;
    Ok(report)
}

#[cfg(test)]
#[path = "archive/tests.rs"]
pub(in crate::cargo) mod tests;
