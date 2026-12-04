// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The command build step (adr_build_legs.md BC2).

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use super::*;

const CDX: &str = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1}"#;

struct Fixture {
    tmp: tempfile::TempDir,
    spec: PathBuf,
    task: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let spec = tmp.path().join("spec");
    let task = tmp.path().join("task");
    std::fs::create_dir_all(&spec).unwrap();
    std::fs::create_dir_all(task.join("source")).unwrap();
    Fixture { tmp, spec, task }
}

fn script(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn build(f: &Fixture, argv: &[&str]) -> CommandBuild {
    CommandBuild {
        argv: argv.iter().map(|s| (*s).to_owned()).collect(),
        spec_dir: f.spec.clone(),
        version: "1.2.3".to_owned(),
        platform: "linux/amd64+libc.musl".to_owned(),
        package: "mirror/tool".to_owned(),
        digest: None,
        toolchain: None,
        timeout_seconds: 30,
        sbom: true,
    }
}

fn host(extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = vec![("PATH".into(), "/usr/bin:/bin".into())];
    env.extend(extra.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))));
    env
}

async fn go(f: &Fixture, b: &CommandBuild, host_env: &[(OsString, OsString)]) -> Result<BuildOutcome, MirrorError> {
    run(b, &f.task, &BTreeSet::new(), host_env).await
}

fn msg(e: MirrorError) -> String {
    match e {
        MirrorError::ExecutionFailed(m) => m.join("\n"),
        other => panic!("unexpected error {other:?}"),
    }
}

#[tokio::test]
async fn script_sees_all_seven_variables_and_no_scrubbed_secret() {
    let f = fixture();
    let dump = f.tmp.path().join("env.txt");
    script(
        &f.spec,
        "recipe.sh",
        &format!(
            "env > {}\npwd > {}.pwd\necho x > \"$OCX_MIRROR_BUILD_OUTPUT/out\"",
            dump.display(),
            dump.display()
        ),
    );
    let b = build(&f, &["./recipe.sh"]);
    go(
        &f,
        &b,
        &host(&[
            ("GITHUB_TOKEN", "dummy-a"),
            ("MY_PASSWORD", "dummy-b"),
            ("KEEP_ME", "yes"),
        ]),
    )
    .await
    .unwrap();
    let env = std::fs::read_to_string(&dump).unwrap();
    let task = f.task.display();
    for want in [
        format!("OCX_MIRROR_BUILD_SOURCE={task}/source"),
        format!("OCX_MIRROR_BUILD_WORK={task}/work"),
        format!("OCX_MIRROR_BUILD_OUTPUT={task}/content"),
        "OCX_MIRROR_BUILD_VERSION=1.2.3".to_owned(),
        "OCX_MIRROR_BUILD_PLATFORM=linux/amd64+libc.musl".to_owned(),
        "OCX_MIRROR_BUILD_PACKAGE=mirror/tool".to_owned(),
        format!("OCX_MIRROR_BUILD_SBOM={task}/sbom.cdx.json"),
        "KEEP_ME=yes".to_owned(),
    ] {
        assert!(env.lines().any(|l| l == want), "missing {want} in:\n{env}");
    }
    assert!(
        !env.contains("dummy-a") && !env.contains("dummy-b"),
        "scrubbed secret leaked"
    );
    // cwd is the spec dir
    let pwd = std::fs::read_to_string(format!("{}.pwd", dump.display())).unwrap();
    assert_eq!(
        std::fs::canonicalize(pwd.trim()).unwrap(),
        std::fs::canonicalize(&f.spec).unwrap()
    );
}

#[tokio::test]
async fn relative_argv_resolves_against_spec_dir_and_bare_name_on_path() {
    let f = fixture();
    std::fs::create_dir_all(f.spec.join("scripts")).unwrap();
    script(
        &f.spec.join("scripts"),
        "rel.sh",
        "echo x > \"$OCX_MIRROR_BUILD_OUTPUT/rel\"",
    );
    go(&f, &build(&f, &["scripts/rel.sh"]), &host(&[])).await.unwrap();
    assert!(f.task.join("content/rel").is_file());

    let bin = f.tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(&bin, "mytool", "echo x > \"$OCX_MIRROR_BUILD_OUTPUT/bare\"");
    let env = vec![("PATH".into(), bin.into_os_string())];
    go(&f, &build(&f, &["mytool"]), &env).await.unwrap();
    assert!(f.task.join("content/bare").is_file());
}

#[tokio::test]
async fn nonzero_exit_fails_with_relayed_tail() {
    let f = fixture();
    script(&f.spec, "r.sh", "echo boom-line; exit 3");
    let m = msg(go(&f, &build(&f, &["./r.sh"]), &host(&[])).await.unwrap_err());
    assert!(m.contains("status 3") && m.contains("build| boom-line"), "{m}");
}

#[tokio::test]
async fn timeout_fails() {
    let f = fixture();
    script(&f.spec, "r.sh", "sleep 30");
    let mut b = build(&f, &["./r.sh"]);
    b.timeout_seconds = 1;
    let m = msg(go(&f, &b, &host(&[])).await.unwrap_err());
    assert!(m.contains("timed out"), "{m}");
}

#[tokio::test]
async fn empty_output_fails_and_nested_file_passes() {
    let f = fixture();
    script(&f.spec, "empty.sh", "mkdir -p \"$OCX_MIRROR_BUILD_OUTPUT/a/b\"");
    let m = msg(go(&f, &build(&f, &["./empty.sh"]), &host(&[])).await.unwrap_err());
    assert!(m.contains("no file"), "{m}");
    script(
        &f.spec,
        "deep.sh",
        "mkdir -p \"$OCX_MIRROR_BUILD_OUTPUT/a/b\"; echo x > \"$OCX_MIRROR_BUILD_OUTPUT/a/b/f\"",
    );
    go(&f, &build(&f, &["./deep.sh"]), &host(&[])).await.unwrap();
}

#[tokio::test]
async fn spawn_error_fails() {
    let f = fixture();
    let m = msg(go(&f, &build(&f, &["./missing.sh"]), &host(&[])).await.unwrap_err());
    assert!(m.contains("could not start"), "{m}");
}

#[tokio::test]
async fn valid_sbom_is_moved_to_bundle() {
    let f = fixture();
    script(
        &f.spec,
        "r.sh",
        &format!("echo x > \"$OCX_MIRROR_BUILD_OUTPUT/f\"\necho '{CDX}' > \"$OCX_MIRROR_BUILD_SBOM\""),
    );
    let out = go(&f, &build(&f, &["./r.sh"]), &host(&[])).await.unwrap();
    let target = f.task.join("bundle.cdx.json");
    assert_eq!(out.sbom_path.as_deref(), Some(target.as_path()));
    assert!(target.is_file());
    assert!(!f.task.join("sbom.cdx.json").exists());
}

#[tokio::test]
async fn non_cyclonedx_sbom_fails() {
    let f = fixture();
    script(
        &f.spec,
        "r.sh",
        "echo x > \"$OCX_MIRROR_BUILD_OUTPUT/f\"\necho 'not json' > \"$OCX_MIRROR_BUILD_SBOM\"",
    );
    let m = msg(go(&f, &build(&f, &["./r.sh"]), &host(&[])).await.unwrap_err());
    assert!(m.contains("OCX_MIRROR_BUILD_SBOM"), "{m}");
}

#[tokio::test]
async fn no_sbom_file_gives_none() {
    let f = fixture();
    script(&f.spec, "r.sh", "echo x > \"$OCX_MIRROR_BUILD_OUTPUT/f\"");
    let out = go(&f, &build(&f, &["./r.sh"]), &host(&[])).await.unwrap();
    assert_eq!(out.sbom_path, None);
}

/// A stat error on the SBOM path is not "the build wrote no SBOM": the minimal
/// document would be published in place of the build's own. A symlink loop at
/// `OCX_MIRROR_BUILD_SBOM` makes the stat fail with ELOOP.
#[tokio::test]
async fn an_unreadable_sbom_path_fails_the_build_instead_of_reading_as_absent() {
    let f = fixture();
    script(
        &f.spec,
        "r.sh",
        "echo x > \"$OCX_MIRROR_BUILD_OUTPUT/f\"\nln -s \"$OCX_MIRROR_BUILD_SBOM\" \"$OCX_MIRROR_BUILD_SBOM\"",
    );

    let m = msg(go(&f, &build(&f, &["./r.sh"]), &host(&[])).await.unwrap_err());

    assert!(m.contains("OCX_MIRROR_BUILD_SBOM"), "{m}");
}
