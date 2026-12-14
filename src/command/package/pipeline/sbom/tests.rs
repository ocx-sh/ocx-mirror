// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use clap::Parser;
use ocx_exit::ExitCode;

use std::path::{Path, PathBuf};

use super::*;

// Read at run time: Bazel stages `tests/fixtures` as runfiles, not as compile data.
const SPEC_FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mirror-sign-key.yml");

fn parse(args: &[&str]) -> Result<Sbom, clap::Error> {
    let mut argv = vec!["sbom"];
    argv.extend_from_slice(args);
    Sbom::try_parse_from(argv)
}

async fn run(spec_tail: &str, args: &[&str]) -> MirrorError {
    let dir = tempfile::tempdir().expect("tempdir");
    let spec_path = dir.path().join("mirror.yml");
    let spec = tokio::fs::read_to_string(SPEC_FIXTURE).await.expect("fixture");
    tokio::fs::write(&spec_path, format!("{spec}{spec_tail}"))
        .await
        .expect("write");
    let mut argv = vec!["--spec".to_string(), spec_path.to_str().expect("utf-8").to_string()];
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let printer = ocx_console::DataInterface::new(ocx_console::Printer::new(false, false));
    parse(&argv)
        .expect("flags parse")
        .execute(&printer)
        .await
        .expect_err("the verb is a stub")
}

const COMMAND: &str = "sbom:\n  command: [\"true\"]\n";

#[test]
fn the_three_forms_parse() {
    assert!(
        parse(&[
            "--bundles-dir",
            "b",
            "--out-dir",
            "o",
            "--version",
            "1.0.0",
            "--plan",
            "plan.json"
        ])
        .is_ok()
    );
    assert!(parse(&["--pull-only", "--tags", "1.0.0,2.0.0", "--content-dir", "c"]).is_ok());
    assert!(
        parse(&["--pull-only", "--content-dir", "c"]).is_ok(),
        "no tags means every tag"
    );
    assert!(parse(&["--content-dir", "c", "--out-dir", "o"]).is_ok());
}

#[test]
fn flags_from_different_forms_are_refused() {
    assert!(parse(&["--bundles-dir", "b"]).is_err(), "bundles-dir needs out-dir");
    assert!(parse(&["--pull-only"]).is_err(), "pull-only needs a content dir");
    assert!(parse(&["--pull-only", "--tags", "1", "--content-dir", "c", "--out-dir", "o"]).is_err());
    assert!(parse(&["--bundles-dir", "b", "--out-dir", "o", "--content-dir", "c"]).is_err());
    assert!(parse(&["--tags", "1"]).is_err(), "tags without pull-only");
}

#[tokio::test]
async fn a_spec_without_a_command_exits_64() {
    for tail in ["", "sbom: {}\n"] {
        let error = run(tail, &["--content-dir", "c", "--out-dir", "o"]).await;
        assert_eq!(error.kind_exit_code(), ExitCode::UsageError, "{error}");
        assert!(error.to_string().contains("names no sbom.command"), "{error}");
    }
}

#[tokio::test]
async fn a_tag_outside_the_oci_grammar_exits_64() {
    let error = run(COMMAND, &["--pull-only", "--tags", "1.0.0,../x", "--content-dir", "c"]).await;
    assert_eq!(error.kind_exit_code(), ExitCode::UsageError, "{error}");
    assert!(error.to_string().contains("../x"), "{error}");
}

#[test]
fn the_pull_plan_names_the_destination_and_the_ocx_argv() {
    let platform: Platform = "linux/amd64+libc.musl".parse().expect("platform");
    let (destination, argv) = pull_plan(Path::new("/c"), "ghcr.io/o/r", "1.0_b1", &platform);
    assert_eq!(destination, Path::new("/c/1.0_b1/linux-amd64+libc.musl"));
    assert_eq!(
        argv,
        [
            "--format",
            "json",
            "--remote",
            "package",
            "pull",
            "-p",
            "linux/amd64+libc.musl",
            "ghcr.io/o/r:1.0_b1"
        ]
    );
}

#[cfg(unix)]
mod runs {
    use super::*;

    const DOC: &str = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1}"#;

    /// A spec with two platforms whose command is `gen.sh`: it needs the
    /// package content as its working directory (`marker.txt`), fails for
    /// linux/arm64 when `fail_arm` is set, and writes a valid document else.
    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        async fn new(fail_arm: bool) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let script = format!(
                "test -f marker.txt || exit 4\n{}printf '%s' '{DOC}' > \"$OCX_MIRROR_SBOM_OUTPUT\"\n",
                if fail_arm {
                    "[ \"$OCX_MIRROR_SBOM_PLATFORM\" = linux/arm64 ] && exit 3\n"
                } else {
                    ""
                }
            );
            tokio::fs::write(dir.path().join("gen.sh"), script)
                .await
                .expect("script");
            let spec = tokio::fs::read_to_string(SPEC_FIXTURE).await.expect("fixture");
            let spec = spec
                .replace(
                    "  linux/amd64:\n    - \"shfmt_v.*_linux_amd64$\"",
                    "  linux/amd64:\n    - \"shfmt_v.*_linux_amd64$\"\n  linux/arm64:\n    - \"shfmt_v.*_linux_arm64$\"",
                )
                .replace(
                    "  linux/amd64:\n    runner: ubuntu-latest",
                    "  linux/amd64:\n    runner: ubuntu-latest\n  linux/arm64:\n    runner: ubuntu-latest",
                );
            let command = format!(
                "sbom:\n  command: [\"sh\", \"{}\"]\n",
                dir.path().join("gen.sh").display()
            );
            tokio::fs::write(dir.path().join("mirror.yml"), format!("{spec}{command}"))
                .await
                .expect("spec");
            Self { dir }
        }

        fn path(&self, relative: &str) -> PathBuf {
            self.dir.path().join(relative)
        }

        /// `bundles/bundle-<version>-<slug>.tar.xz` holding `marker.txt`.
        async fn bundle(&self, version: &str, slug: &str) {
            let marker = self.path("marker.txt");
            tokio::fs::write(&marker, "x").await.expect("marker");
            tokio::fs::create_dir_all(self.path("bundles")).await.expect("dir");
            let mut archive =
                ocx_util::archive::Archive::create(self.path(&format!("bundles/bundle-{version}-{slug}.tar.xz")))
                    .await
                    .expect("create");
            archive.add_file("marker.txt", &marker).await.expect("add");
            archive.finish().await.expect("finish");
        }

        async fn execute(&self, args: &[&str]) -> Result<(), MirrorError> {
            let spec = self.path("mirror.yml");
            let mut argv = vec!["--spec", spec.to_str().expect("utf-8")];
            argv.extend_from_slice(args);
            let printer = ocx_console::DataInterface::new(ocx_console::Printer::new(false, false));
            parse(&argv).expect("flags parse").execute(&printer).await
        }

        async fn run_bundles(&self, extra: &[&str]) -> Result<(), MirrorError> {
            let (bundles, out) = (self.path("bundles"), self.path("out"));
            let mut args = vec![
                "--bundles-dir",
                bundles.to_str().expect("utf-8"),
                "--out-dir",
                out.to_str().expect("utf-8"),
            ];
            args.extend_from_slice(extra);
            self.execute(&args).await
        }
    }

    #[tokio::test]
    async fn the_bundles_form_writes_one_document_per_bundle() {
        let fixture = Fixture::new(false).await;
        fixture.bundle("1.0.0_20260101", "linux_amd64").await;
        fixture.bundle("1.0.0_20260101", "linux_arm64").await;

        fixture.run_bundles(&[]).await.expect("all commands succeed");

        for name in ["linux-amd64", "linux-arm64"] {
            let document = fixture.path(&format!("out/1.0.0_20260101/{name}.cdx.json"));
            assert_eq!(std::fs::read_to_string(document).expect("document"), DOC, "{name}");
        }
    }

    #[tokio::test]
    async fn a_selection_that_matches_no_bundle_exits_65_naming_the_filter() {
        let fixture = Fixture::new(false).await;
        fixture.bundle("1.0.0_20260101", "linux_amd64").await;

        for extra in [&["--version", "9.9.9"][..], &["--version", ""][..]] {
            let error = fixture.run_bundles(extra).await.expect_err("nothing matched");
            let MirrorError::SbomCommandFailed(message) = error else {
                panic!("expected SbomCommandFailed, got {error:?}");
            };
            assert!(message.contains("bundle-<version>-<platform>.tar.xz"), "{message}");
            assert!(message.contains("bundles"), "{message}");
        }
        std::fs::remove_dir_all(fixture.path("bundles")).expect("empty the directory");
        std::fs::create_dir(fixture.path("bundles")).expect("recreate");
        assert!(matches!(
            fixture.run_bundles(&[]).await,
            Err(MirrorError::SbomCommandFailed(_))
        ));
    }

    #[tokio::test]
    async fn the_version_flag_restricts_the_run() {
        let fixture = Fixture::new(false).await;
        fixture.bundle("1.0.0_20260101", "linux_amd64").await;
        fixture.bundle("2.0.0_20260101", "linux_amd64").await;

        fixture
            .run_bundles(&["--version", "2.0.0_20260101"])
            .await
            .expect("run");

        assert!(fixture.path("out/2.0.0_20260101/linux-amd64.cdx.json").is_file());
        assert!(!fixture.path("out/1.0.0_20260101").exists());
    }

    #[tokio::test]
    async fn a_platform_with_an_upstream_sbom_in_the_plan_is_skipped() {
        let fixture = Fixture::new(false).await;
        fixture.bundle("1.0.0_20260101", "linux_amd64").await;
        fixture.bundle("1.0.0_20260101", "linux_arm64").await;
        let plan = serde_json::json!({
            "schema_version": 4, "has_new": true, "has_drift": false, "target": "ocx.sh/shfmt",
            "legs": {}, "versions_resolved": {"min_inclusive": true, "max_inclusive": false},
            "versions": [{
                "version": "1.0.0_20260101", "platforms": ["linux/amd64", "linux/arm64"], "kind": "new",
                "source_version": "1.0.0", "variant": null,
                "assets": [
                    {"platform": "linux/amd64", "asset_name": "a", "url": "https://example.com/a",
                     "sbom": "https://example.com/a.cdx.json"},
                    {"platform": "linux/arm64", "asset_name": "b", "url": "https://example.com/b"}
                ]
            }]
        });
        std::fs::write(fixture.path("plan.json"), plan.to_string()).expect("plan");
        let plan_path = fixture.path("plan.json");

        fixture
            .run_bundles(&["--plan", plan_path.to_str().expect("utf-8")])
            .await
            .expect("run");

        assert!(!fixture.path("out/1.0.0_20260101/linux-amd64.cdx.json").exists());
        assert!(fixture.path("out/1.0.0_20260101/linux-arm64.cdx.json").is_file());
    }

    #[tokio::test]
    async fn one_failing_command_exits_65_and_the_rest_still_run() {
        let fixture = Fixture::new(true).await;
        fixture.bundle("1.0.0_20260101", "linux_amd64").await;
        fixture.bundle("1.0.0_20260101", "linux_arm64").await;

        let error = fixture.run_bundles(&[]).await.expect_err("arm64 fails");

        assert_eq!(error.kind_exit_code(), ExitCode::DataError, "{error}");
        let message = error.to_string();
        assert_eq!(message.lines().count(), 1, "{message}");
        assert!(message.contains("1.0.0_20260101 linux/arm64"), "{message}");
        assert!(message.contains("status 3"), "{message}");
        assert!(fixture.path("out/1.0.0_20260101/linux-amd64.cdx.json").is_file());
        assert!(!fixture.path("out/1.0.0_20260101/linux-arm64.cdx.json").exists());
    }

    #[tokio::test]
    async fn the_content_form_runs_over_a_tag_platform_tree() {
        let fixture = Fixture::new(false).await;
        for platform in ["linux-amd64", "linux-arm64"] {
            let dir = fixture.path(&format!("content/1.2.3_20260101/{platform}"));
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(dir.join("marker.txt"), "x").expect("marker");
        }
        let (content, out) = (fixture.path("content"), fixture.path("out"));

        fixture
            .execute(&[
                "--content-dir",
                content.to_str().expect("utf-8"),
                "--out-dir",
                out.to_str().expect("utf-8"),
            ])
            .await
            .expect("run");

        assert!(fixture.path("out/1.2.3_20260101/linux-amd64.cdx.json").is_file());
        assert!(fixture.path("out/1.2.3_20260101/linux-arm64.cdx.json").is_file());
    }

    #[tokio::test]
    async fn a_hostile_name_in_the_content_tree_is_refused_not_run() {
        let fixture = Fixture::new(false).await;
        let good = fixture.path("content/1.2.3/linux-amd64");
        std::fs::create_dir_all(&good).expect("dir");
        std::fs::write(good.join("marker.txt"), "x").expect("marker");
        std::fs::create_dir_all(fixture.path("content/1.2.3/bad name")).expect("dir");
        std::fs::create_dir_all(fixture.path("content/not a tag/linux-amd64")).expect("dir");
        // A link to a real directory must not be followed either.
        std::os::unix::fs::symlink(&good, fixture.path("content/1.2.3/linux-arm64")).expect("link");
        let (content, out) = (fixture.path("content"), fixture.path("out"));

        let error = fixture
            .execute(&[
                "--content-dir",
                content.to_str().expect("utf-8"),
                "--out-dir",
                out.to_str().expect("utf-8"),
            ])
            .await
            .expect_err("hostile names are refused");

        assert_eq!(error.kind_exit_code(), ExitCode::DataError, "{error}");
        let message = error.to_string();
        for refused in ["bad name", "not a tag", "linux-arm64"] {
            assert!(message.contains(refused), "{refused}: {message}");
        }
        assert!(
            fixture.path("out/1.2.3/linux-amd64.cdx.json").is_file(),
            "the good leg still ran"
        );
        assert!(!fixture.path("out/1.2.3/linux-arm64.cdx.json").exists());
    }
}

#[test]
fn without_tags_every_listed_legal_tag_is_pulled() {
    let listed = ["1.0.0", "sha256:abc", "latest", "a/b"].map(String::from).to_vec();
    assert_eq!(select_tags(&[], listed.clone()), ["1.0.0", "latest"]);
    assert_eq!(select_tags(&["2.0.0".to_string()], listed), ["2.0.0"]);
}

/// The child spawned here signs nothing, so the runner's ambient signing secrets stay out.
#[cfg(unix)]
#[test]
fn pull_never_hands_the_ambient_signing_secrets_to_ocx() {
    let _env_lock = ocx_mirror_test_support::ocx_env_lock();
    let dir = tempfile::tempdir().expect("tempdir");
    let script = ocx_mirror_test_support::fake_ocx_recording_secrets(dir.path());
    let _ambient = ocx_mirror_test_support::plant_ambient_signing_secrets();
    let _ = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(pull_one(&script, &[], dir.path()));
    assert_eq!(
        ocx_mirror_test_support::observed_signing_secrets(dir.path()).as_deref(),
        Some("token=[] password=[]"),
    );
}

/// An executable shell script that prints `stdout` and exits 0.
#[cfg(unix)]
fn stub_ocx_printing(dir: &Path, stdout: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let report = dir.join("report.json");
    std::fs::write(&report, stdout).expect("report");
    let script = dir.join("stub-ocx");
    std::fs::write(&script, format!("#!/bin/sh\ncat '{}'\n", report.display())).expect("script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

/// A version-2 `package pull` report with one item is read and the package's
/// `content` directory is what lands at the destination.
#[cfg(unix)]
#[test]
fn pull_copies_the_content_of_the_one_item_of_a_version_2_report() {
    let _env_lock = ocx_mirror_test_support::ocx_env_lock();
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("package-root");
    std::fs::create_dir_all(root.join("content")).expect("content");
    std::fs::write(root.join("content/tool"), b"payload").expect("file");
    let report = format!(r#"{{"schema_version":2,"items":[{{"path":"{}"}}]}}"#, root.display());
    let script = stub_ocx_printing(dir.path(), &report);
    let destination = dir.path().join("out");

    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(pull_one(&script, &[], &destination))
        .expect("a version-2 report is read");

    assert_eq!(std::fs::read(destination.join("tool")).expect("copied"), b"payload");
}

/// A report of another version is refused, naming the upgrade, and nothing is copied.
#[cfg(unix)]
#[test]
fn pull_refuses_a_report_of_another_version_naming_the_upgrade() {
    let _env_lock = ocx_mirror_test_support::ocx_env_lock();
    let dir = tempfile::tempdir().expect("tempdir");
    let script = stub_ocx_printing(dir.path(), r#"{"schema_version":99,"items":[{"path":"/nowhere"}]}"#);
    let destination = dir.path().join("out");

    let error = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(pull_one(&script, &[], &destination))
        .expect_err("version 99 is not readable");

    assert!(error.contains("unreadable pull report"), "{error}");
    assert!(error.contains("schema_version 99"), "{error}");
    assert!(error.contains("upgrade ocx-mirror"), "{error}");
    assert!(!destination.exists(), "nothing is copied from a refused report");
}
