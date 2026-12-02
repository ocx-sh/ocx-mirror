// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Unit tests for the cache-root/digest-file/locks-dir path derivation
//! (C-037, C-038) and the digest read/record round trip (C-039).

use std::sync::Mutex;

use tempfile::TempDir;

use super::*;

// ── cache_root / default_cache_root ─────────────────────────────────────────

#[test]
fn cache_root_returns_the_cli_override_verbatim() {
    let override_path = Path::new("/custom/cache");
    assert_eq!(cache_root(Some(override_path)), override_path);
}

#[test]
fn default_cache_root_prefers_xdg_cache_home() {
    let root = default_cache_root(
        Some(OsString::from("/xdg-cache")),
        Some(PathBuf::from("/home/operator")),
    );
    assert_eq!(root, PathBuf::from("/xdg-cache/ocx-mirror"));
}

#[test]
fn default_cache_root_treats_empty_xdg_cache_home_as_unset() {
    // XDG Base Directory spec: an empty value is equivalent to unset.
    let root = default_cache_root(Some(OsString::new()), Some(PathBuf::from("/home/operator")));
    assert_eq!(root, PathBuf::from("/home/operator/.cache/ocx-mirror"));
}

#[test]
fn default_cache_root_treats_a_relative_xdg_cache_home_as_unset() {
    // XDG Base Directory spec: paths that are not absolute are ignored --
    // otherwise the cache location would silently depend on the invoking CWD.
    let root = default_cache_root(
        Some(OsString::from("relative/cache")),
        Some(PathBuf::from("/home/operator")),
    );
    assert_eq!(root, PathBuf::from("/home/operator/.cache/ocx-mirror"));
}

#[test]
fn default_cache_root_falls_back_to_home_dot_cache() {
    let root = default_cache_root(None, Some(PathBuf::from("/home/operator")));
    assert_eq!(root, PathBuf::from("/home/operator/.cache/ocx-mirror"));
}

#[test]
fn default_cache_root_falls_back_to_a_relative_dot_cache_with_no_home() {
    let root = default_cache_root(None, None);
    assert_eq!(root, PathBuf::from(".cache/ocx-mirror"));
}

// ── digest_file / locks_dir shape (C-038) ────────────────────────────────────

#[tokio::test]
async fn digest_file_and_locks_dir_match_the_c038_shape() {
    let cache = TempDir::new().unwrap();
    let output = TempDir::new().unwrap();
    let hash = output_digest(output.path()).await.unwrap();

    assert_eq!(hash.len(), 64, "sha256 hex digest must be 64 characters");
    assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));

    assert_eq!(
        digest_file(cache.path(), output.path(), "ocx.sh").await.unwrap(),
        cache.path().join("registry-sync").join(&hash).join("ocx.sh.digest"),
    );
    assert_eq!(
        locks_dir(cache.path(), output.path()).await.unwrap(),
        cache.path().join("registry-sync").join("locks").join(&hash),
    );
}

#[tokio::test]
async fn digest_file_is_deterministic_and_scoped_by_as_name() {
    let cache = TempDir::new().unwrap();
    let output = TempDir::new().unwrap();

    let first = digest_file(cache.path(), output.path(), "ocx.sh").await.unwrap();
    let second = digest_file(cache.path(), output.path(), "ocx.sh").await.unwrap();
    assert_eq!(first, second, "path derivation must be a pure function of its inputs");

    let other_source = digest_file(cache.path(), output.path(), "example.com").await.unwrap();
    assert_eq!(
        first.parent(),
        other_source.parent(),
        "two sources sharing one output tree share one hash directory"
    );
    assert_ne!(first, other_source);
}

#[tokio::test]
async fn digest_file_and_locks_dir_error_when_output_does_not_exist() {
    let cache = TempDir::new().unwrap();
    let missing_output = cache.path().join("does-not-exist");

    assert!(matches!(
        digest_file(cache.path(), &missing_output, "ocx.sh").await,
        Err(MirrorError::IndexWriteError(_))
    ));
    assert!(matches!(
        locks_dir(cache.path(), &missing_output).await,
        Err(MirrorError::IndexWriteError(_))
    ));
}

// ── Containment: the load-bearing property (C-038) ───────────────────────────

/// Serialises tests in this file that mutate the process-wide current
/// directory, and restores it on drop (including on panic/assertion failure)
/// so a red assertion never leaves every later test in the binary running
/// from the wrong directory. Scoped to this file rather than reusing the
/// crate-wide `OCX_ENV_LOCK`: that lock documents itself as covering the
/// `OCX_*` environment specifically, and CWD is a different piece of global
/// state that no other test in this crate touches today.
static CWD_LOCK: Mutex<()> = Mutex::new(());

struct RestoreCwd {
    original: PathBuf,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl RestoreCwd {
    fn enter(dir: &Path) -> Self {
        let guard = CWD_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let original = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        Self {
            original,
            _guard: guard,
        }
    }
}

impl Drop for RestoreCwd {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.original);
    }
}

/// Asserts both `locks_dir` and `digest_file` land under `cache_root` and
/// never under `output`, for one spelling of `output`.
///
/// Both sides of the containment check are canonicalised before comparing:
/// `derived` is rebuilt from `cache_root`'s own canonical form rather than
/// compared as-is, because a raw tempdir path is not necessarily canonical
/// (macOS resolves `/tmp` through a symlink) — and containment must be
/// checked by `Path::starts_with` component matching, never a string prefix
/// (`/out-of-tree` starts with the string `/out` without being inside it).
async fn assert_contained_outside_output(
    cache_root: &Path,
    canonical_cache: &Path,
    output_shape: &Path,
    canonical_output: &Path,
) {
    let locks = locks_dir(cache_root, output_shape).await.unwrap();
    let digest = digest_file(cache_root, output_shape, "ocx.sh").await.unwrap();

    for derived in [locks, digest] {
        assert!(
            derived.starts_with(cache_root),
            "{derived:?} must be built under the cache root {cache_root:?}"
        );
        let canonical_derived = canonical_cache.join(derived.strip_prefix(cache_root).unwrap());
        assert!(
            !canonical_derived.starts_with(canonical_output),
            "{canonical_derived:?} must not be nested under the served output tree {canonical_output:?}",
        );
    }
}

/// Stays a plain `#[test]` driving its own runtime rather than a
/// `#[tokio::test]`: the relative-path shape below needs `CWD_LOCK` held while
/// the (now async) derivation runs, and holding a `std::sync::MutexGuard`
/// across an `.await` is the Block-tier pattern `quality-rust.md` forbids.
/// `block_on` keeps the guard inside one blocking call instead.
#[test]
fn digest_file_and_locks_dir_stay_outside_output_for_every_output_shape() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let cache = TempDir::new().unwrap();
    let output = TempDir::new().unwrap();
    std::fs::create_dir(output.path().join("nested")).unwrap();

    let canonical_cache = std::fs::canonicalize(cache.path()).unwrap();
    let canonical_output = std::fs::canonicalize(output.path()).unwrap();

    // Trailing separator.
    let mut trailing_separator = output.path().as_os_str().to_os_string();
    trailing_separator.push(std::path::MAIN_SEPARATOR_STR);
    let trailing_separator = PathBuf::from(trailing_separator);

    // `..` in the middle, resolving back to the same directory.
    let dot_dot = output.path().join("nested").join("..");

    for shape in [output.path().to_path_buf(), trailing_separator, dot_dot] {
        runtime.block_on(assert_contained_outside_output(
            cache.path(),
            &canonical_cache,
            &shape,
            &canonical_output,
        ));
    }

    // A genuinely relative path can only be produced by changing the
    // process's current directory.
    let relative_output = PathBuf::from(output.path().file_name().unwrap());
    let _cwd = RestoreCwd::enter(output.path().parent().unwrap());
    runtime.block_on(assert_contained_outside_output(
        cache.path(),
        &canonical_cache,
        &relative_output,
        &canonical_output,
    ));
}

// ── read_recorded_digest / record_digest (C-039) ─────────────────────────────

#[tokio::test]
async fn read_recorded_digest_is_none_when_absent() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ocx.sh.digest");
    assert_eq!(read_recorded_digest(&path).await.unwrap(), None);
}

#[tokio::test]
async fn read_recorded_digest_trims_whitespace() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ocx.sh.digest");
    tokio::fs::write(&path, b"  abc123  \n").await.unwrap();
    assert_eq!(read_recorded_digest(&path).await.unwrap(), Some("abc123".to_string()));
}

#[tokio::test]
async fn read_recorded_digest_is_none_for_an_empty_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ocx.sh.digest");
    tokio::fs::write(&path, b"").await.unwrap();
    assert_eq!(read_recorded_digest(&path).await.unwrap(), None);
}

#[tokio::test]
async fn read_recorded_digest_is_none_for_non_utf8_content() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ocx.sh.digest");
    tokio::fs::write(&path, [0xff_u8, 0xfe, 0xfd]).await.unwrap();
    assert_eq!(read_recorded_digest(&path).await.unwrap(), None);
}

#[tokio::test]
async fn read_recorded_digest_errors_on_a_non_absent_io_failure() {
    let dir = TempDir::new().unwrap();
    // A directory where a file is expected fails to open for reasons other
    // than "absent" -- must surface, not silently read as "no digest yet".
    let path = dir.path().join("looks-like-a-digest-file");
    tokio::fs::create_dir(&path).await.unwrap();
    assert!(matches!(
        read_recorded_digest(&path).await,
        Err(MirrorError::IndexWriteError(_))
    ));
}

#[tokio::test]
async fn record_digest_creates_missing_parent_directories() {
    let cache = TempDir::new().unwrap();
    let path = cache
        .path()
        .join("registry-sync")
        .join("deadbeef")
        .join("ocx.sh.digest");

    record_digest(&path, "abc123").await.unwrap();

    assert_eq!(read_recorded_digest(&path).await.unwrap(), Some("abc123".to_string()));
}

#[tokio::test]
async fn record_digest_overwrites_a_previous_value() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ocx.sh.digest");

    record_digest(&path, "first").await.unwrap();
    record_digest(&path, "second").await.unwrap();

    assert_eq!(read_recorded_digest(&path).await.unwrap(), Some("second".to_string()));
}

// ── record_published / check_rollback contract ─────────────────────────
//
// The mark is the highest verified upstream `expires` a tree has published;
// the file format is one RFC 3339 timestamp.

fn at(day: u32) -> DateTime<Utc> {
    chrono::TimeZone::with_ymd_and_hms(&Utc, 2030, 1, day, 0, 0, 0).unwrap()
}

/// A cache root and an output tree that exists (the digest key canonicalizes it).
fn fixture() -> (TempDir, TempDir) {
    (TempDir::new().unwrap(), TempDir::new().unwrap())
}

async fn publish(cache: &Path, output: &Path, expires: Option<DateTime<Utc>>) {
    record_published(cache, output, "src", "digest-1", expires)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_lower_expiry_than_the_recorded_mark_is_refused() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    let refused = check_rollback(cache.path(), output.path(), "src", at(10))
        .await
        .expect_err("a lower verified expiry is a rollback");
    assert_eq!(
        refused,
        RollbackRefused::Lower {
            stored: at(20),
            offered: at(10)
        }
    );
}

#[tokio::test]
async fn a_rollback_message_does_not_claim_a_refusal_the_caller_may_not_make() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    let refused = check_rollback(cache.path(), output.path(), "src", at(10))
        .await
        .expect_err("a rollback");
    let message = refused.to_string();
    assert!(message.contains("rollback"), "{message}");
    assert!(!message.contains("refusing"), "{message}");
}

#[tokio::test]
async fn a_higher_or_equal_expiry_is_accepted() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    assert_eq!(check_rollback(cache.path(), output.path(), "src", at(20)).await, Ok(()));
    assert_eq!(check_rollback(cache.path(), output.path(), "src", at(25)).await, Ok(()));
}

#[tokio::test]
async fn no_mark_yet_accepts_anything() {
    let (cache, output) = fixture();
    assert_eq!(check_rollback(cache.path(), output.path(), "src", at(1)).await, Ok(()));
}

#[tokio::test]
async fn none_leaves_the_mark_untouched() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    publish(cache.path(), output.path(), None).await;
    assert!(
        check_rollback(cache.path(), output.path(), "src", at(10))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_mark_is_never_lowered_by_a_later_record() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    publish(cache.path(), output.path(), Some(at(5))).await;
    assert!(
        check_rollback(cache.path(), output.path(), "src", at(10))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_higher_record_raises_the_mark() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    publish(cache.path(), output.path(), Some(at(25))).await;
    assert!(
        check_rollback(cache.path(), output.path(), "src", at(22))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_refused_source_that_records_nothing_leaves_the_mark_where_it_was() {
    // The caller contract: a refused check is followed by no record call. The
    // mark must then still be the old one — it neither moved nor vanished.
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    assert!(
        check_rollback(cache.path(), output.path(), "src", at(10))
            .await
            .is_err()
    );
    assert_eq!(check_rollback(cache.path(), output.path(), "src", at(20)).await, Ok(()));
    assert!(
        check_rollback(cache.path(), output.path(), "src", at(19))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_mark_is_kept_per_source() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    assert_eq!(
        check_rollback(cache.path(), output.path(), "other", at(1)).await,
        Ok(())
    );
}

#[tokio::test]
async fn a_record_is_durable_and_leaves_no_partial_file_behind() {
    let (cache, output) = fixture();
    publish(cache.path(), output.path(), Some(at(20))).await;
    let digest = digest_file(cache.path(), output.path(), "src").await.unwrap();
    assert_eq!(std::fs::read_to_string(&digest).unwrap(), "digest-1\n");
    let names: Vec<String> = std::fs::read_dir(digest.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.contains("tmp")),
        "no temp file may survive a write: {names:?}"
    );
    // The mark is on disk, not only in the process: it must hold in a fresh check.
    assert!(
        check_rollback(cache.path(), output.path(), "src", at(10))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_malformed_or_torn_mark_refuses_instead_of_reading_as_no_mark() {
    // Fail closed: a mark that cannot be parsed must not erase the rollback
    // bound, whatever a crashed write left in it.
    for torn in [
        "",
        "\n",
        "not a timestamp",
        "2026-0",
        "2026-01-01T00:00:00",
        "\u{0}\u{0}",
    ] {
        let (cache, output) = fixture();
        publish(cache.path(), output.path(), Some(at(20))).await;
        let mark = mark_file(cache.path(), output.path(), "src").await.unwrap();
        std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
        std::fs::write(&mark, torn).unwrap();
        assert!(
            check_rollback(cache.path(), output.path(), "src", at(30))
                .await
                .is_err(),
            "a mark of {torn:?} must refuse, even for a higher expiry"
        );
    }
}

#[tokio::test]
async fn a_failed_mark_write_leaves_the_digest_as_it_was() {
    let (cache, output) = fixture();
    let digest = digest_file(cache.path(), output.path(), "src").await.unwrap();
    // A directory where the mark file belongs: the mark can be neither read nor written.
    let mark = mark_file(cache.path(), output.path(), "src").await.unwrap();
    std::fs::create_dir_all(&mark).unwrap();
    record_published(cache.path(), output.path(), "src", "digest-2", Some(at(20)))
        .await
        .expect_err("an unwritable mark fails the record");
    assert!(
        !digest.exists(),
        "no digest may short-circuit the next run past a mark that did not rise"
    );
}

// ── the served-catalog record ───────────────────────────────────────────────

fn sha(tag: char) -> String {
    format!("sha256:{}", tag.to_string().repeat(64))
}

#[tokio::test]
async fn served_catalog_record_sits_beside_the_mark() {
    let (cache, output) = fixture();
    let mark = mark_file(cache.path(), output.path(), "src").await.unwrap();
    let served = served_catalog_file(cache.path(), output.path(), "src").await.unwrap();
    assert_eq!(served, mark.with_file_name("src.served"));
}

#[tokio::test]
async fn a_settled_record_reads_back_as_exactly_one_digest() {
    let (cache, output) = fixture();
    let path = served_catalog_file(cache.path(), output.path(), "src").await.unwrap();
    record_served_catalog(&path, &[sha('a')]).await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{}\n", sha('a')));
    assert_eq!(
        read_served_catalog(&path).await.unwrap(),
        ServedRecord::Digests(vec![sha('a')])
    );
    // A second write replaces, never appends.
    record_served_catalog(&path, &[sha('b')]).await.unwrap();
    assert_eq!(
        read_served_catalog(&path).await.unwrap(),
        ServedRecord::Digests(vec![sha('b')])
    );
}

#[tokio::test]
async fn a_pending_record_accepts_the_old_and_the_new_digest() {
    let (cache, output) = fixture();
    let path = served_catalog_file(cache.path(), output.path(), "src").await.unwrap();
    record_served_catalog(&path, &[sha('a'), sha('b')]).await.unwrap();
    let record = read_served_catalog(&path).await.unwrap();
    assert_eq!(record, ServedRecord::Digests(vec![sha('a'), sha('b')]));
    for (bytes, tag) in [(b"old".as_slice(), 'a'), (b"new".as_slice(), 'b')] {
        let digest = digest_of(bytes);
        let record = ServedRecord::Digests(vec![digest.clone(), sha(tag)]);
        assert_eq!(check_seed(&record, Some(bytes)), Ok(()), "{digest}");
    }
    assert!(check_seed(&record, Some(b"third")).is_err());
}

#[tokio::test]
async fn an_unreadable_record_refuses_instead_of_reading_as_absent() {
    let (cache, output) = fixture();
    let path = served_catalog_file(cache.path(), output.path(), "src").await.unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for garbage in [
        b"".as_slice(),
        b"\n",
        b"not a digest\n",
        b"sha256:abc\n",
        b"\xff\xfe\n",
        b"sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n",
    ] {
        std::fs::write(&path, garbage).unwrap();
        let record = read_served_catalog(&path).await.unwrap();
        assert!(matches!(record, ServedRecord::Unreadable(_)), "{garbage:?}: {record:?}");
        assert!(check_seed(&record, Some(b"anything")).is_err(), "{garbage:?}");
    }
    std::fs::remove_file(&path).unwrap();
    let absent = read_served_catalog(&path).await.unwrap();
    assert_eq!(absent, ServedRecord::Absent);
    assert!(check_seed(&absent, Some(b"anything")).is_err(), "no trust on first use");
}

#[test]
fn a_seed_without_a_catalog_is_refused_even_under_a_record() {
    let record = ServedRecord::Digests(vec![digest_of(b"x")]);
    assert!(check_seed(&record, None).is_err());
}

#[tokio::test]
async fn forgetting_an_absent_record_is_fine() {
    let (cache, output) = fixture();
    let path = served_catalog_file(cache.path(), output.path(), "src").await.unwrap();
    forget_served_catalog(&path).await.expect("nothing to forget");
    record_served_catalog(&path, &[sha('a')]).await.unwrap();
    forget_served_catalog(&path).await.unwrap();
    assert!(!path.exists());
}

// ── --adopt-served-index ────────────────────────────────────────────────────

#[test]
fn the_bare_flag_adopts_only_unrecorded_trees_and_named_digests_only_their_own_source() {
    let served = digest_of(b"served");
    let other = digest_of(b"other");
    let bare: &[String] = &[];
    let named = std::slice::from_ref(&served);
    let elsewhere = std::slice::from_ref(&other);
    let contradicting = ServedRecord::Digests(vec![other.clone()]);
    let unreadable = ServedRecord::Unreadable("it is not text".to_owned());
    let pending = ServedRecord::Digests(vec![other.clone(), served.clone()]);

    // Bare: only where no record exists.
    assert_eq!(adoption(&ServedRecord::Absent, &served, bare), Adoption::Adopt);
    assert_eq!(adoption(&pending, &served, bare), Adoption::AlreadyRecognized);
    assert!(matches!(adoption(&contradicting, &served, bare), Adoption::Refuse(why) if why.contains(&other)));
    assert!(matches!(adoption(&unreadable, &served, bare), Adoption::Refuse(_)));
    // Named: exactly the sources serving a named digest, whatever their record.
    for record in [&ServedRecord::Absent, &contradicting, &unreadable] {
        assert_eq!(adoption(record, &served, named), Adoption::Adopt, "{record:?}");
        assert_eq!(adoption(record, &served, elsewhere), Adoption::NotNamed, "{record:?}");
    }
    assert_eq!(adoption(&pending, &served, elsewhere), Adoption::AlreadyRecognized);
}

#[test]
fn the_adopt_value_parser_takes_only_the_record_s_digest_form() {
    let digest = digest_of(b"served");
    assert_eq!(parse_served_digest(&digest), Ok(digest.clone()));
    for bad in [
        "",
        "sha256:",
        &digest[7..],
        &digest.to_uppercase(),
        &format!("{digest}\n"),
        &format!("sha512:{}", &digest[7..]),
    ] {
        assert!(parse_served_digest(bad).is_err(), "{bad:?}");
    }
}
