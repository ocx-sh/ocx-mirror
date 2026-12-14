// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::*;

/// [`super::output_target`] without the seed digest, for the tests that read only the target.
async fn output_target(
    served: &ServedIndex,
    output: &Path,
    as_name: &str,
    guard: Option<SeedGuard>,
) -> Result<OutputTarget, MirrorError> {
    super::output_target(served, output, as_name, guard)
        .await
        .map(|(target, _)| target)
}

#[test]
fn the_write_root_is_the_output_in_place_and_the_stage_otherwise() {
    let output = Path::new("out");
    assert_eq!(OutputTarget::InPlace.write_root(output), output);
    let staged = OutputTarget::Staging(PathBuf::from("out/.up.stage-x"));
    assert_eq!(staged.write_root(output), Path::new("out/.up.stage-x"));
}

#[tokio::test]
async fn a_tree_without_a_signature_file_is_not_signed() {
    let directory = tempfile::tempdir().expect("tempdir");
    assert!(
        !served_index_signed(directory.path(), "up").await.expect("absent tree"),
        "no subtree at all"
    );
    let tree = directory.path().join("up").join("c");
    std::fs::create_dir_all(&tree).expect("tree");
    std::fs::write(tree.join("index.json"), b"{}").expect("catalog");
    assert!(
        !served_index_signed(directory.path(), "up")
            .await
            .expect("unsigned tree"),
        "a catalog without its signature"
    );
    std::fs::write(tree.join("index.json.sigstore.json"), b"sig").expect("signature");
    assert!(
        served_index_signed(directory.path(), "up").await.expect("signed tree"),
        "the signature file makes the tree signed"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_dangling_signature_symlink_counts_as_signed() {
    let directory = tempfile::tempdir().expect("tempdir");
    let tree = directory.path().join("up").join("c");
    std::fs::create_dir_all(&tree).expect("tree");
    std::os::unix::fs::symlink(directory.path().join("gone"), tree.join("index.json.sigstore.json"))
        .expect("dangling symlink");
    assert!(
        served_index_signed(directory.path(), "up").await.expect("probe"),
        "a symlink at the path is present, whatever it points at"
    );
}

/// The served catalog of a mirror-signed source, signed for `days` from `now`.
fn serve_catalog_expiring(output: &Path, now: DateTime<Utc>, days: Option<i64>) {
    let tree = output.join("up").join("c");
    std::fs::create_dir_all(&tree).expect("tree");
    let body = match days {
        Some(days) => format!(
            r#"{{"format_version":1,"packages":{{}},"expires_at":"{}"}}"#,
            (now + chrono::Duration::days(days)).format("%Y-%m-%dT%H:%M:%SZ")
        ),
        None => "not json".to_string(),
    };
    std::fs::write(tree.join("index.json"), body).expect("catalog");
}

/// A mirror-signed catalog is signed again once less than half of its
/// lifetime is left.
#[tokio::test]
async fn a_catalog_with_less_than_half_its_lifetime_left_is_due_for_renewal() {
    let now = Utc::now();
    let directory = tempfile::tempdir().expect("tempdir");
    serve_catalog_expiring(directory.path(), now, Some(2));
    assert!(
        renewal_due(directory.path(), "up", now, 30).await.expect("probe"),
        "2 days left of 30"
    );
    serve_catalog_expiring(directory.path(), now, Some(29));
    assert!(
        !renewal_due(directory.path(), "up", now, 30).await.expect("probe"),
        "29 days left of 30"
    );
    serve_catalog_expiring(directory.path(), now, None);
    assert!(
        renewal_due(directory.path(), "up", now, 30).await.expect("probe"),
        "an unreadable catalog is due"
    );
}

#[tokio::test]
async fn a_probe_that_cannot_look_fails_instead_of_answering_unsigned() {
    // `<output>/up` is a regular file, so the lookup under it fails with
    // something other than "not found".
    let directory = tempfile::tempdir().expect("tempdir");
    std::fs::write(directory.path().join("up"), b"not a directory").expect("file");
    let error = served_index_signed(directory.path(), "up")
        .await
        .expect_err("an unreadable tree is not an unsigned one");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
}

#[test]
fn the_publish_log_keeps_events_in_order_and_clones_share_it() {
    let log = IndexPublishLog::default();
    let clone = log.clone();
    log.push(PublishEvent::IndexWrite { as_name: "a".into() });
    clone.push(PublishEvent::RecordPublished {
        as_name: "a".into(),
        verified_expires: None,
    });
    assert_eq!(
        log.events(),
        vec![
            PublishEvent::IndexWrite { as_name: "a".into() },
            PublishEvent::RecordPublished {
                as_name: "a".into(),
                verified_expires: None
            },
        ]
    );
}

// ---- staging, swap and recovery ----

use std::fs;

/// Every file under `root` as (relative path, bytes), directories as an empty
/// byte entry with a trailing slash: equal hashes mean equal trees.
fn tree_hash(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read_dir")
            .map(|e| e.expect("entry"))
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(root).expect("prefix").display().to_string();
            if entry.file_type().expect("type").is_dir() {
                out.push((format!("{rel}/"), Vec::new()));
                walk(&path, root, out);
            } else {
                out.push((rel, fs::read(&path).expect("read")));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A served `up` subtree with a catalog, a signature, a binary blob and an
/// empty directory.
fn serve_tree(output: &Path, marker: &str) {
    let up = output.join("up");
    fs::create_dir_all(up.join("c")).expect("c");
    fs::create_dir_all(up.join("p/x")).expect("p");
    fs::create_dir_all(up.join("empty")).expect("empty");
    fs::write(up.join("c/index.json"), format!("catalog {marker}")).expect("catalog");
    fs::write(up.join("c/index.json.sigstore.json"), b"old signature").expect("signature");
    fs::write(up.join("p/x/blob.bin"), [0u8, 255, 10, 13, 0, marker.len() as u8]).expect("blob");
}

/// A staged `up` subtree under a fresh `.up.stage-t` directory.
fn stage_tree(output: &Path, marker: &str) -> PathBuf {
    let stage = output.join(".up.stage-t");
    fs::create_dir_all(stage.join("up/c")).expect("stage");
    fs::write(stage.join("up/c/index.json"), format!("catalog {marker}")).expect("catalog");
    fs::write(
        stage.join("up/c/index.json.sigstore.json"),
        format!("signature {marker}"),
    )
    .expect("signature");
    stage
}

#[tokio::test]
async fn the_seed_copies_bytes_exactly_and_leaves_the_signature_behind() {
    for served in [ServedIndex::MirrorSigned, ServedIndex::Verbatim] {
        let directory = tempfile::tempdir().expect("tempdir");
        let output = directory.path();
        serve_tree(output, "old");
        let before = tree_hash(&output.join("up"));

        let guard = (served == ServedIndex::MirrorSigned)
            .then(|| settled(b"catalog old"))
            .flatten();
        let target = output_target(&served, output, "up", guard).await.expect("target");
        let OutputTarget::Staging(stage) = target else {
            panic!("{served:?} must be staged");
        };
        assert_eq!(stage.parent(), Some(output));
        assert!(
            stage
                .file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with(".up.stage-"),
            "{stage:?}"
        );
        let expected: Vec<_> = before
            .iter()
            .filter(|(path, _)| path != "c/index.json.sigstore.json")
            .cloned()
            .collect();
        assert_eq!(tree_hash(&stage.join("up")), expected, "{served:?}");
        assert_eq!(tree_hash(&output.join("up")), before, "the served tree is not touched");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&stage).expect("stage").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
    }
}

#[tokio::test]
async fn a_staged_mode_without_a_served_tree_gets_an_empty_stage() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path().join("not-yet");
    let OutputTarget::Staging(stage) = output_target(&ServedIndex::Verbatim, &output, "up", None)
        .await
        .expect("target")
    else {
        panic!("must be staged");
    };
    assert!(names(&stage).is_empty(), "nothing to seed from");
}

#[tokio::test]
async fn the_other_modes_stay_in_place_and_touch_nothing() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    for served in [
        ServedIndex::DerivedUnsigned,
        ServedIndex::DerivedUnsignedUnreachable,
        ServedIndex::VerbatimIncomplete,
        ServedIndex::Refused(super::super::served_index::Refusal::Unreachable),
    ] {
        let target = output_target(&served, output, "up", None).await.expect("target");
        assert_eq!(target, OutputTarget::InPlace, "{served:?}");
        assert_eq!(names(output), ["up"], "{served:?}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_in_the_served_tree_is_refused_and_leaves_no_stage() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    std::os::unix::fs::symlink("/etc/passwd", output.join("up/p/x/link")).expect("symlink");
    let before = tree_hash(&output.join("up"));

    let error = output_target(&ServedIndex::MirrorSigned, output, "up", settled(b"catalog old"))
        .await
        .expect_err("a symlink is never followed");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
    assert_eq!(names(output), ["up"], "the half-built stage is removed");
    assert_eq!(tree_hash(&output.join("up")), before);
}

#[tokio::test]
async fn swapping_in_place_is_a_no_op() {
    let directory = tempfile::tempdir().expect("tempdir");
    serve_tree(directory.path(), "old");
    let before = tree_hash(directory.path());
    swap(&OutputTarget::InPlace, directory.path(), "up")
        .await
        .expect("no-op");
    assert_eq!(tree_hash(directory.path()), before);
}

#[tokio::test]
async fn a_swap_with_nothing_served_renames_the_stage_in() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    let stage = stage_tree(output, "new");
    swap(&OutputTarget::Staging(stage), output, "up").await.expect("swap");
    assert_eq!(names(output), ["up"]);
    assert_eq!(
        fs::read(output.join("up/c/index.json")).expect("catalog"),
        b"catalog new"
    );
}

#[tokio::test]
async fn a_swap_replaces_the_served_tree_and_removes_the_old_one() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let stage = stage_tree(output, "new");
    let staged = tree_hash(&stage.join("up"));
    swap(&OutputTarget::Staging(stage), output, "up").await.expect("swap");
    assert_eq!(names(output), ["up"], "no stage, no marker");
    assert_eq!(tree_hash(&output.join("up")), staged);
}

/// Every file and directory under `root` (itself included) with its permission bits.
fn modes(root: &Path) -> Vec<(PathBuf, u32)> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut found = vec![(
        root.to_path_buf(),
        fs::metadata(root).expect("meta").permissions().mode() & 0o777,
    )];
    for entry in fs::read_dir(root).expect("list") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(modes(&path));
        } else {
            found.push((
                path.clone(),
                fs::metadata(&path).expect("meta").permissions().mode() & 0o777,
            ));
        }
    }
    found
}

/// A web server running as another user reads the served tree: a swap
/// publishes files 0644 and directories 0755 whatever the staged modes were
/// (private temp files, a tree an earlier run left at 0600).
#[cfg(unix)]
#[tokio::test]
async fn a_swap_publishes_a_readable_tree() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    let stage = stage_tree(output, "new");
    fs::create_dir_all(stage.join("up/p/sub")).expect("p");
    fs::write(stage.join("up/p/sub/root.json"), b"{}").expect("root");
    for (path, _) in modes(&stage.join("up")) {
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
    }
    swap(&OutputTarget::Staging(stage), output, "up").await.expect("swap");
    for (path, mode) in modes(&output.join("up")) {
        let want = if path.is_dir() { 0o755 } else { 0o644 };
        assert_eq!(mode, want, "{}", path.display());
    }
}

#[test]
fn the_two_rename_path_replaces_the_served_tree_end_to_end() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let stage = stage_tree(output, "new");
    let staged = tree_hash(&stage.join("up"));
    swap_staged(&stage, output, "up", Strategy::TwoRename).expect("swap");
    assert_eq!(names(output), ["up"], "no stage, no marker");
    assert_eq!(tree_hash(&output.join("up")), staged);
}

#[tokio::test]
async fn a_stop_between_the_two_renames_is_completed_by_the_next_run() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let stage = stage_tree(output, "new");
    let staged = tree_hash(&stage.join("up"));
    swap_staged(&stage, output, "up", Strategy::TwoRenameStopAfterFirst).expect_err("the injected stop");
    assert!(!output.join("up").exists(), "the window of the two-rename path");
    assert!(output.join(".up.swap").is_file(), "the marker names the swap");

    recover_interrupted_swap(output, "up").await.expect("recover");
    assert_eq!(names(output), ["up"], "marker and stage are gone");
    assert_eq!(tree_hash(&output.join("up")), staged, "completed forward");
}

#[tokio::test]
async fn a_swap_stopped_with_the_old_tree_only_left_is_rolled_back() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let before = tree_hash(&output.join("up"));
    let stage = output.join(".up.stage-t");
    fs::create_dir(&stage).expect("stage");
    let (served, staged, old) = swap_paths(&stage, output, "up");
    write_swap_marker(output, "up", &served, &staged, &old).expect("marker");
    fs::rename(&served, &old).expect("first rename");

    recover_interrupted_swap(output, "up").await.expect("recover");
    assert_eq!(names(output), ["up"]);
    assert_eq!(tree_hash(&output.join("up")), before, "the old tree is back");
}

#[tokio::test]
async fn a_marker_beside_a_complete_served_tree_is_only_cleaned_up() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let before = tree_hash(&output.join("up"));
    let stage = stage_tree(output, "new");
    let (served, staged, old) = swap_paths(&stage, output, "up");
    write_swap_marker(output, "up", &served, &staged, &old).expect("marker");

    recover_interrupted_swap(output, "up").await.expect("recover");
    assert_eq!(names(output), ["up"]);
    assert_eq!(tree_hash(&output.join("up")), before);
}

#[test]
fn a_failing_first_rename_leaves_the_old_tree_byte_identical() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let before = tree_hash(&output.join("up"));
    let stage = stage_tree(output, "new");
    // A non-empty directory at the old-tree slot makes the rename fail.
    fs::create_dir_all(stage.join("up.old")).expect("slot");
    fs::write(stage.join("up.old/occupant"), b"x").expect("occupant");

    swap_staged(&stage, output, "up", Strategy::TwoRename).expect_err("the first rename fails");
    assert_eq!(tree_hash(&output.join("up")), before);
    assert!(!output.join(".up.swap").exists(), "no marker survives a clean failure");
}

#[test]
fn a_failing_exchange_leaves_the_old_tree_byte_identical() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let before = tree_hash(&output.join("up"));
    let stage = output.join(".up.stage-t");
    fs::create_dir(&stage).expect("a stage without the staged tree");

    swap_staged(&stage, output, "up", Strategy::Auto).expect_err("nothing to swap in");
    assert_eq!(tree_hash(&output.join("up")), before);
}

#[tokio::test]
async fn recovery_removes_the_leftover_stages_of_that_source_only() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    for leftover in [".up.stage-a", ".up.stage-b", ".other.stage-x", ".up.stage-b.stage-c"] {
        fs::create_dir_all(output.join(leftover).join("up/c")).expect("leftover");
    }
    fs::write(output.join(".up.stage-file"), b"a file").expect("file");

    recover_interrupted_swap(output, "up").await.expect("recover");
    assert_eq!(
        names(output),
        [".other.stage-x", ".up.stage-b.stage-c", ".up.stage-file", "up"]
    );
}

/// A symlink named like a stage, leading to a tree outside `output`.
#[cfg(unix)]
fn symlinked_stage(directory: &Path, output: &Path) -> (PathBuf, PathBuf) {
    let elsewhere = directory.join("elsewhere");
    fs::create_dir_all(elsewhere.join("up/c")).expect("elsewhere");
    fs::write(elsewhere.join("up/c/index.json"), b"not ours").expect("file");
    let stage = output.join(".up.stage-t");
    std::os::unix::fs::symlink(&elsewhere, &stage).expect("symlink");
    (stage, elsewhere)
}

#[cfg(unix)]
#[tokio::test]
async fn the_leftover_sweep_neither_removes_a_symlinked_stage_nor_follows_it() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path().join("out");
    fs::create_dir_all(&output).expect("output");
    let (stage, elsewhere) = symlinked_stage(directory.path(), &output);
    let before = tree_hash(&elsewhere);

    recover_interrupted_swap(&output, "up")
        .await
        .expect("a symlink is no leftover stage, so there is nothing to sweep");
    assert!(
        fs::symlink_metadata(&stage).expect("link").file_type().is_symlink(),
        "the link stays"
    );
    assert_eq!(tree_hash(&elsewhere), before, "nothing behind the link moved or went");
}

#[cfg(unix)]
#[tokio::test]
async fn discarding_a_symlinked_stage_never_removes_what_it_points_at() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path().join("out");
    fs::create_dir_all(&output).expect("output");
    let (stage, elsewhere) = symlinked_stage(directory.path(), &output);
    let before = tree_hash(&elsewhere);

    // Whether the link itself goes is not the contract; its target must stay.
    let _ = discard(&OutputTarget::Staging(stage), &output, "up").await;
    assert_eq!(tree_hash(&elsewhere), before, "nothing behind the link was removed");
}

/// A marker naming `stage` for source `up`, written the way a swap writes it.
fn marker_naming(output: &Path, stage: &Path) {
    let (served, staged, old) = swap_paths(stage, output, "up");
    write_swap_marker(output, "up", &served, &staged, &old).expect("marker");
}

#[cfg(unix)]
#[tokio::test]
async fn a_marker_naming_a_symlinked_stage_is_refused_and_nothing_behind_it_is_touched() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path().join("out");
    fs::create_dir_all(&output).expect("output");
    // The tree a symlinked stage would lead recovery into.
    let elsewhere = directory.path().join("elsewhere");
    fs::create_dir_all(elsewhere.join("up/c")).expect("elsewhere");
    fs::write(elsewhere.join("up/c/index.json"), b"not ours").expect("file");
    let stage = output.join(".up.stage-t");
    std::os::unix::fs::symlink(&elsewhere, &stage).expect("symlink");
    marker_naming(&output, &stage);
    let before = tree_hash(&elsewhere);

    let error = recover_interrupted_swap(&output, "up")
        .await
        .expect_err("a marker through a symlink is not one of ours");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
    assert_eq!(tree_hash(&elsewhere), before, "nothing behind the link moved or went");
    assert!(output.join(".up.swap").is_file(), "the marker stays for the operator");
    assert!(
        fs::symlink_metadata(&stage).expect("link").file_type().is_symlink(),
        "the link was not removed"
    );
}

#[tokio::test]
async fn a_marker_whose_stage_is_missing_or_not_a_directory_is_refused() {
    for make_stage in [false, true] {
        let directory = tempfile::tempdir().expect("tempdir");
        let output = directory.path();
        let stage = output.join(".up.stage-t");
        if make_stage {
            fs::write(&stage, b"a file").expect("a file where the stage should be");
        }
        marker_naming(output, &stage);
        let error = recover_interrupted_swap(output, "up")
            .await
            .expect_err("no stage directory, no recovery");
        // The marker is what is refused, not a later step tripping over the file.
        assert!(
            error.to_string().contains("is not one this run understands"),
            "{make_stage}: {error}"
        );
        assert!(output.join(".up.swap").is_file(), "the marker stays");
    }
}

#[tokio::test]
async fn a_marker_and_a_discard_apply_the_same_stage_name_rule_as_the_leftover_sweep() {
    // `.up.stage-a.b` starts with the prefix but its suffix has a dot: the
    // sweep never removes such a directory, so neither may the other two act on it.
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    let stage = output.join(".up.stage-a.b");
    fs::create_dir_all(stage.join("up")).expect("stage");
    marker_naming(output, &stage);
    recover_interrupted_swap(output, "up")
        .await
        .expect_err("not a stage name of this source");
    assert!(stage.is_dir());

    let error = discard(&OutputTarget::Staging(stage.clone()), output, "up")
        .await
        .expect_err("not a stage name of this source");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
    assert!(stage.is_dir(), "nothing was removed");

    let ok = output.join(".up.stage-ab12");
    fs::create_dir_all(&ok).expect("a real stage name");
    discard(&OutputTarget::Staging(ok.clone()), output, "up")
        .await
        .expect("a stage of this source is discarded");
    assert!(!ok.exists());
}

#[tokio::test]
async fn an_interrupted_swap_is_reported_without_a_write() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    assert!(!interrupted_swap_pending(output, "up").await.expect("clean tree"));
    assert!(
        !interrupted_swap_pending(&output.join("absent"), "up")
            .await
            .expect("no output directory yet")
    );

    fs::create_dir_all(output.join(".other.stage-x")).expect("another source's stage");
    assert!(
        !interrupted_swap_pending(output, "up").await.expect("other source"),
        "another source's stage is not this source's"
    );

    fs::create_dir_all(output.join(".up.stage-a")).expect("leftover stage");
    let before = tree_hash(output);
    assert!(interrupted_swap_pending(output, "up").await.expect("leftover"));
    assert_eq!(tree_hash(output), before, "the probe writes nothing");

    fs::remove_dir_all(output.join(".up.stage-a")).expect("clean");
    fs::write(output.join(".up.swap"), b"{}").expect("marker");
    assert!(interrupted_swap_pending(output, "up").await.expect("marker"));
}

#[tokio::test]
async fn recovery_without_a_marker_or_leftovers_touches_nothing() {
    let directory = tempfile::tempdir().expect("tempdir");
    serve_tree(directory.path(), "old");
    let before = tree_hash(directory.path());
    recover_interrupted_swap(directory.path(), "up").await.expect("recover");
    assert_eq!(tree_hash(directory.path()), before);
    recover_interrupted_swap(&directory.path().join("absent"), "up")
        .await
        .expect("no output directory yet");
}

#[tokio::test]
async fn a_stale_signature_is_removed_and_its_absence_is_fine() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    remove_stale_signature(output, "up").await.expect("no tree at all");
    serve_tree(output, "old");
    remove_stale_signature(output, "up").await.expect("present");
    assert!(!output.join("up/c/index.json.sigstore.json").exists());
    assert!(output.join("up/c/index.json").exists(), "the catalog stays");
    remove_stale_signature(output, "up").await.expect("absent");
}

#[cfg(unix)]
#[tokio::test]
async fn a_signature_symlink_is_removed_not_followed() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    let target = output.join("elsewhere");
    fs::write(&target, b"keep me").expect("target");
    fs::create_dir_all(output.join("up/c")).expect("c");
    std::os::unix::fs::symlink(&target, output.join("up/c/index.json.sigstore.json")).expect("symlink");
    remove_stale_signature(output, "up").await.expect("remove");
    assert!(
        fs::symlink_metadata(output.join("up/c/index.json.sigstore.json")).is_err(),
        "the link is gone"
    );
    assert_eq!(fs::read(&target).expect("target"), b"keep me");
}

/// A served signature file that is not a bundle is no signature at all: the
/// short-circuit must not keep serving it.
#[tokio::test]
async fn a_served_signature_that_is_not_a_bundle_is_not_usable() {
    let directory = tempfile::tempdir().expect("tempdir");
    let c = directory.path().join("up/c");
    fs::create_dir_all(&c).expect("c");
    let signature = c.join("index.json.sigstore.json");
    assert!(!served_signature_usable(directory.path(), "up").await);
    for garbage in [
        &b"{}"[..],
        b"",
        b"not json",
        b"[]",
        br#"{"dsseEnvelope":{"payload":""}}"#,
        // JSON with a payload, but not a Sigstore bundle.
        br#"{"mediaType":5,"dsseEnvelope":{"payload":"e30="}}"#,
        br#"{"dsseEnvelope":{"payload":"e30=","signatures":"none"}}"#,
    ] {
        fs::write(&signature, garbage).expect("garbage");
        assert!(
            !served_signature_usable(directory.path(), "up").await,
            "{}",
            String::from_utf8_lossy(garbage)
        );
    }
    let signed: serde_json::Value = serde_json::from_slice(include_bytes!("signed_bundle.json")).expect("fixture");
    let mut no_signatures = signed.clone();
    no_signatures["dsseEnvelope"]["signatures"] = serde_json::json!([]);
    let mut no_material = signed.clone();
    no_material
        .as_object_mut()
        .expect("object")
        .remove("verificationMaterial");
    for incomplete in [&no_signatures, &no_material] {
        fs::write(&signature, serde_json::to_vec(incomplete).expect("json")).expect("incomplete");
        assert!(!served_signature_usable(directory.path(), "up").await, "{incomplete}");
    }
    fs::write(&signature, include_bytes!("signed_bundle.json")).expect("bundle");
    assert!(served_signature_usable(directory.path(), "up").await);
}

#[tokio::test]
async fn a_catalog_without_a_usable_expiry_is_due_and_an_unreadable_tree_is_an_error() {
    let now = Utc::now();
    let directory = tempfile::tempdir().expect("tempdir");
    assert!(
        renewal_due(directory.path(), "up", now, 30).await.expect("missing"),
        "no catalog is due"
    );
    let c = directory.path().join("up/c");
    fs::create_dir_all(&c).expect("c");
    fs::write(c.join("index.json"), br#"{"format_version":1,"packages":{}}"#).expect("no expiry");
    assert!(renewal_due(directory.path(), "up", now, 30).await.expect("no expires"));
    fs::write(c.join("index.json"), br#"{"format_version":1,"expires_at":"soon"}"#).expect("bad expiry");
    assert!(renewal_due(directory.path(), "up", now, 30).await.expect("malformed"));
    // A catalog written by an older mirror carries the expiry under `expires`, a
    // key the reader no longer takes: it is renewed at once, never trusted.
    fs::write(
        c.join("index.json"),
        br#"{"format_version":1,"packages":{},"expires":"2999-01-01T00:00:00Z"}"#,
    )
    .expect("old expiry key");
    assert!(renewal_due(directory.path(), "up", now, 30).await.expect("old key"));
    fs::write(
        c.join("index.json"),
        br#"{"format_version":1,"packages":{},"expires_at":"2999-01-01T00:00:00Z"}"#,
    )
    .expect("current expiry key");
    assert!(
        !renewal_due(directory.path(), "up", now, 30).await.expect("current key"),
        "the same far-future expiry under the current key is not due, so the old-key case above is a rejection of the key"
    );

    let blocked = tempfile::tempdir().expect("tempdir");
    fs::write(blocked.path().join("up"), b"file").expect("file");
    let error = renewal_due(blocked.path(), "up", now, 30)
        .await
        .expect_err("not a not-found");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
}

/// Without this, a broken exchange would hide behind the two-rename fallback
/// in every swap test above.
#[cfg(target_os = "linux")]
#[test]
fn the_exchange_swaps_two_trees_in_one_step_on_the_test_filesystem() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (a, b) = (directory.path().join("a"), directory.path().join("b"));
    fs::create_dir(&a).expect("a");
    fs::create_dir(&b).expect("b");
    fs::write(a.join("f"), b"a").expect("a file");
    fs::write(b.join("f"), b"b").expect("b file");
    assert!(exchange(&a, &b).expect("exchange"), "RENAME_EXCHANGE is available");
    assert_eq!(fs::read(a.join("f")).expect("a"), b"b");
    assert_eq!(fs::read(b.join("f")).expect("b"), b"a");
}

// ---- the seed trust anchor ----

fn guard(record: ServedRecord) -> Option<SeedGuard> {
    Some(SeedGuard {
        record,
        record_path: PathBuf::from("/cache/up.served"),
    })
}

/// A settled record over `catalog`'s digest.
fn settled(catalog: &[u8]) -> Option<SeedGuard> {
    guard(ServedRecord::Digests(vec![cache::digest_of(catalog)]))
}

/// The served tree with the catalog and a root both rewritten so they agree
/// with each other: what a consistent edit by hand leaves.
fn edit_consistently(output: &Path) {
    let up = output.join("up");
    fs::write(up.join("p/x/blob.bin"), b"attacker root").expect("root");
    fs::write(up.join("c/index.json"), b"catalog listing the attacker root").expect("catalog");
}

#[tokio::test]
async fn a_seed_edited_consistently_is_refused_and_leaves_no_stage() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let record = settled(b"catalog old");
    edit_consistently(output);
    let before = tree_hash(&output.join("up"));

    let error = output_target(&ServedIndex::MirrorSigned, output, "up", record)
        .await
        .expect_err("an edited seed is not the published one");
    assert!(matches!(error, MirrorError::ServedIndexUnrecognized(_)), "{error:?}");
    assert_eq!(names(output), ["up"], "no stage is left behind");
    assert_eq!(tree_hash(&output.join("up")), before, "the served tree is not touched");
}

#[tokio::test]
async fn an_untouched_seed_is_accepted() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let OutputTarget::Staging(stage) = output_target(&ServedIndex::MirrorSigned, output, "up", settled(b"catalog old"))
        .await
        .expect("a recorded seed is staged")
    else {
        panic!("must be staged");
    };
    assert_eq!(
        fs::read(stage.join("up/c/index.json")).expect("staged catalog"),
        fs::read(output.join("up/c/index.json")).expect("served catalog"),
    );
}

#[tokio::test]
async fn a_pending_record_accepts_the_tree_either_side_of_the_swap() {
    for served in ["old", "new"] {
        let directory = tempfile::tempdir().expect("tempdir");
        serve_tree(directory.path(), served);
        let record = guard(ServedRecord::Digests(vec![
            cache::digest_of(b"catalog old"),
            cache::digest_of(b"catalog new"),
        ]));
        output_target(&ServedIndex::MirrorSigned, directory.path(), "up", record)
            .await
            .unwrap_or_else(|error| panic!("{served}: {error}"));
    }
}

#[tokio::test]
async fn a_served_tree_without_a_record_is_refused_naming_the_reset() {
    let served = cache::digest_of(b"catalog old");
    for (record, adopt) in [
        (ServedRecord::Absent, "'--adopt-served-index'".to_owned()),
        (
            ServedRecord::Unreadable("it is not text".to_owned()),
            "'--adopt-served-index=sha256:<that hex>'".to_owned(),
        ),
    ] {
        let directory = tempfile::tempdir().expect("tempdir");
        let output = directory.path();
        serve_tree(output, "old");
        let error = output_target(&ServedIndex::MirrorSigned, output, "up", guard(record.clone()))
            .await
            .expect_err("no record, no trust");
        let message = error.to_string();
        assert!(message.starts_with("registry sync: "), "{message}");
        assert!(message.contains(&output.join("up").display().to_string()), "{message}");
        assert!(message.contains("Move"), "{message}");
        assert!(message.contains("/cache/up.served"), "{message}");
        assert!(
            message.contains(&adopt),
            "the refusal names the adoption act: {message}"
        );
        assert!(
            !message.contains(&format!("--adopt-served-index={served}")),
            "never a ready-to-paste override: {message}"
        );
        assert!(
            message.find("Move") < message.find("--adopt-served-index"),
            "the reset comes first: {message}"
        );
        if matches!(record, ServedRecord::Unreadable(_)) {
            assert!(message.contains("record is damaged"), "{message}");
            assert!(!message.contains("changed after"), "the tree is not blamed: {message}");
        }
        assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::DataError);
        assert_eq!(error.slug(), Some("served_index_unrecognized"));
        assert_eq!(names(output), ["up"], "no stage is left behind");
    }
}

#[tokio::test]
async fn a_served_tree_without_a_catalog_is_refused() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    fs::remove_file(output.join("up/c/index.json")).expect("remove catalog");
    let error = output_target(&ServedIndex::MirrorSigned, output, "up", settled(b"catalog old"))
        .await
        .expect_err("nothing to compare");
    assert!(error.to_string().contains("c/index.json"), "{error}");
    assert!(
        !error.to_string().contains("--adopt-served-index"),
        "no catalog, nothing to adopt: {error}"
    );
    assert_eq!(names(output), ["up"]);
}

#[tokio::test]
async fn no_served_tree_needs_no_record() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path().join("not-yet");
    let OutputTarget::Staging(stage) =
        output_target(&ServedIndex::MirrorSigned, &output, "up", guard(ServedRecord::Absent))
            .await
            .expect("an empty stage")
    else {
        panic!("must be staged");
    };
    assert!(names(&stage).is_empty());
}

#[tokio::test]
async fn a_verbatim_seed_is_not_checked() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    edit_consistently(output);
    let target = output_target(&ServedIndex::Verbatim, output, "up", None)
        .await
        .expect("a verbatim stage is replaced from upstream bytes, so its seed is not judged");
    assert!(matches!(target, OutputTarget::Staging(_)));
}

#[tokio::test]
async fn the_seed_guard_is_built_for_a_mirror_signed_source_only() {
    let directory = tempfile::tempdir().expect("tempdir");
    let cache_root = directory.path().join("cache");
    let output = directory.path().join("public");
    fs::create_dir_all(&output).expect("output");
    assert!(
        seed_guard(&ServedIndex::Verbatim, &cache_root, &output, "up")
            .await
            .expect("verbatim")
            .is_none()
    );
    let guard = seed_guard(&ServedIndex::MirrorSigned, &cache_root, &output, "up")
        .await
        .expect("mirror-signed")
        .expect("a guard");
    assert_eq!(guard.record, ServedRecord::Absent);
    assert_eq!(
        guard.record_path,
        cache::served_catalog_file(&cache_root, &output, "up")
            .await
            .expect("path")
    );
}

#[tokio::test]
async fn a_dry_run_check_reads_the_served_catalog_and_writes_nothing() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let before = tree_hash(output);
    check_served_seed(output, "up", &settled(b"catalog old").expect("guard")).expect("recognized");
    let error = check_served_seed(output, "up", &guard(ServedRecord::Absent).expect("guard")).expect_err("no record");
    assert!(matches!(error, MirrorError::ServedIndexUnrecognized(_)), "{error:?}");
    edit_consistently(output);
    let edited = tree_hash(output);
    check_served_seed(output, "up", &settled(b"catalog old").expect("guard")).expect_err("edited");
    assert_eq!(tree_hash(output), edited, "nothing written");
    assert_ne!(before, edited);
    assert_eq!(names(output), ["up"]);
    // No served tree: nothing to judge.
    let empty = tempfile::tempdir().expect("tempdir");
    check_served_seed(empty.path(), "up", &guard(ServedRecord::Absent).expect("guard")).expect("nothing served");
}

#[tokio::test]
async fn the_seed_digest_is_the_catalog_the_guard_accepted() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "old");
    let (_, seed) = super::output_target(&ServedIndex::MirrorSigned, output, "up", settled(b"catalog old"))
        .await
        .expect("a recorded seed is staged");
    assert_eq!(seed, Some(cache::digest_of(b"catalog old")));

    let empty = directory.path().join("not-yet");
    let (_, seed) = super::output_target(&ServedIndex::MirrorSigned, &empty, "up", guard(ServedRecord::Absent))
        .await
        .expect("an empty stage");
    assert_eq!(seed, None, "nothing was seeded");
}

#[tokio::test]
async fn a_record_naming_another_digest_says_the_tree_changed_and_asks_for_a_sha256sum() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path();
    serve_tree(output, "edited");
    let served = cache::digest_of(b"catalog edited");
    let error = output_target(&ServedIndex::MirrorSigned, output, "up", settled(b"catalog old"))
        .await
        .expect_err("a changed tree is refused");
    let message = error.to_string();
    assert!(message.contains("changed after this mirror published it"), "{message}");
    assert!(message.contains("sha256sum"), "{message}");
    assert!(message.contains(&served), "{message}");
    assert!(
        message.contains("'--adopt-served-index=sha256:<that hex>'"),
        "{message}"
    );
    assert!(
        !message.contains(&format!("--adopt-served-index={served}")),
        "{message}"
    );
    assert!(message.find("Move") < message.find("sha256sum"), "{message}");
}

/// `read_no_follow` on its own: the walk in front of it catches the same trees
/// first, so only a direct call shows the hardened read refuses them too.
#[cfg(target_os = "linux")]
#[test]
fn the_hardened_read_refuses_a_symlink_or_special_file_on_its_own() {
    use std::os::unix::fs::symlink;
    let relative = Path::new("up/c/index.json");
    let tree = |setup: &dyn Fn(&Path, &Path)| {
        let directory = tempfile::tempdir().expect("tempdir");
        let output = directory.path().join("out");
        let outside = directory.path().join("outside");
        fs::create_dir_all(output.join("up/c")).expect("tree");
        fs::create_dir_all(outside.join("c")).expect("outside");
        fs::write(outside.join("c/index.json"), b"catalog outside").expect("outside catalog");
        setup(&output, &outside);
        (directory, read_no_follow(&output, relative))
    };

    let (_kept, control) = tree(&|output, _| fs::write(output.join(relative), b"catalog").expect("catalog"));
    assert_eq!(control.expect("a regular file is read"), b"catalog");

    type Setup<'a> = &'a dyn Fn(&Path, &Path);
    let cases: [(&str, Setup); 3] = [
        ("symlinked leaf", &|output, outside| {
            symlink(outside.join("c/index.json"), output.join(relative)).expect("symlink");
        }),
        ("symlinked directory", &|output, outside| {
            fs::remove_dir_all(output.join("up")).expect("remove");
            fs::create_dir_all(output.join("up")).expect("up");
            symlink(outside.join("c"), output.join("up/c")).expect("symlink");
        }),
        ("fifo", &|output, _| {
            rustix::fs::mknodat(
                rustix::fs::CWD,
                output.join(relative),
                rustix::fs::FileType::Fifo,
                rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
                0,
            )
            .expect("mkfifo");
        }),
    ];
    for (name, setup) in cases {
        let (_kept, read) = tree(setup);
        let error = read.expect_err(name);
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{name}: {error}");
    }
}

#[tokio::test]
async fn a_stage_of_a_relative_output_is_discarded_after_a_failed_source() {
    // The CLI passes `output` as written in the registry file, relative to the
    // working directory; the stage must stay `<output>/.<as>.stage-*` in that
    // same form or the guard refuses its own stage.
    let holder = tempfile::tempdir_in(".").expect("tempdir in the working directory");
    let output = PathBuf::from(holder.path().file_name().expect("name")).join("site");
    let target = output_target(&ServedIndex::Verbatim, &output, "up", None)
        .await
        .expect("target");
    let OutputTarget::Staging(stage) = &target else {
        panic!("must be staged");
    };
    assert_eq!(stage.parent(), Some(output.as_path()));
    discard(&target, &output, "up")
        .await
        .expect("a genuine stage is discarded");
    assert!(!stage.exists(), "the stage is gone");
}

/// A served signature the run cannot read is a renewal trigger, never an abort.
#[tokio::test]
async fn an_unreadable_served_signature_is_not_usable_instead_of_an_error() {
    let directory = tempfile::tempdir().expect("tempdir");
    let signature = directory.path().join("up/c/index.json.sigstore.json");
    // A directory at the path fails the read for any user, root included.
    fs::create_dir_all(&signature).expect("signature as a directory");
    assert!(
        !served_signature_usable(directory.path(), "up").await,
        "renewal, not an abort"
    );
}
