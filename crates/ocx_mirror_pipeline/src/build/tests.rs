// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::resolve_task_dir;

/// A work dir spelled `symlink/..` is the parent of the symlink's target for
/// the operating system, which is where the orchestrator reads `content/`.
/// The one task dir every build step gets must name that tree, not the
/// lexical parent of the symlink.
#[cfg(unix)]
#[tokio::test]
async fn a_symlink_dotdot_task_dir_resolves_to_the_tree_the_os_sees() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().canonicalize().unwrap();
    let target = real.join("a/b");
    std::fs::create_dir_all(&target).unwrap();
    let link = real.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let resolved = resolve_task_dir(&link.join("../task")).await.unwrap();

    assert_eq!(
        resolved,
        real.join("a/task"),
        "lexical fold would give {}",
        real.join("task").display()
    );
    assert!(resolved.is_dir());
}
