// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::path::PathBuf;

use super::*;

/// The six names are a contract with every `sbom.command` author.
#[test]
fn the_six_variable_names_are_pinned() {
    assert_eq!(ENV_CONTENT, "OCX_MIRROR_SBOM_CONTENT");
    assert_eq!(ENV_OUTPUT, "OCX_MIRROR_SBOM_OUTPUT");
    assert_eq!(ENV_PACKAGE, "OCX_MIRROR_SBOM_PACKAGE");
    assert_eq!(ENV_VERSION, "OCX_MIRROR_SBOM_VERSION");
    assert_eq!(ENV_PLATFORM, "OCX_MIRROR_SBOM_PLATFORM");
    assert_eq!(ENV_LOCK, "OCX_MIRROR_SBOM_LOCK");
}

#[test]
fn the_allowlist_is_exactly_the_five_names() {
    assert_eq!(ENV_ALLOWLIST, ["PATH", "TMPDIR", "LANG", "LC_ALL", "OCX_HOME"]);
}

fn context(lock: Option<&str>) -> SbomCommandContext {
    SbomCommandContext {
        content: PathBuf::from("/work/content"),
        output: PathBuf::from("/work/out.cdx.json"),
        package: "ghcr.io/ocx-sh/e2e-mirror/tool".into(),
        version: "1.2.3".into(),
        platform: "linux/amd64".into(),
        lock: lock.map(PathBuf::from),
        scratch: PathBuf::from("/work/scratch"),
    }
}

#[test]
fn lock_is_set_for_pypi_sources_only() {
    let names = |ctx: &SbomCommandContext| ctx.env().into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert_eq!(
        names(&context(None)),
        [ENV_CONTENT, ENV_OUTPUT, ENV_PACKAGE, ENV_VERSION, ENV_PLATFORM]
    );
    let with_lock = context(Some("/work/pylock.toml"));
    assert_eq!(names(&with_lock).last(), Some(&ENV_LOCK));
    assert!(
        with_lock
            .env()
            .contains(&(ENV_LOCK, OsString::from("/work/pylock.toml")))
    );
}

#[test]
fn only_the_allowlist_the_scratch_home_and_the_six_variables_reach_the_command() {
    let parent = [
        ("GITHUB_TOKEN", "t"),
        ("OCX_AUTH_GHCR_IO_TOKEN", "t"),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "t"),
        ("AWS_SECRET_ACCESS_KEY", "t"),
        ("PATH", "/usr/bin"),
        ("HOME", "/home/parent"),
        ("XDG_CACHE_HOME", "/home/parent/.cache"),
        ("XDG_CONFIG_HOME", "/home/parent/.config"),
        ("XDG_DATA_HOME", "/home/parent/.local/share"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let env = command_environment(parent, &context(Some("/work/pylock.toml")));
    let names: Vec<_> = env.iter().map(|(name, _)| name.to_str().expect("utf-8")).collect();
    assert_eq!(
        names,
        [
            "PATH",
            "HOME",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            ENV_CONTENT,
            ENV_OUTPUT,
            ENV_PACKAGE,
            ENV_VERSION,
            ENV_PLATFORM,
            ENV_LOCK
        ]
    );
}

#[test]
fn the_child_home_is_under_the_scratch_root_never_the_parents() {
    let parent = [("HOME", "/home/parent"), ("XDG_CONFIG_HOME", "/home/parent/.config")]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let env = command_environment(parent, &context(None));
    for (name, directory) in [
        ("HOME", "home"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
    ] {
        let values: Vec<_> = env.iter().filter(|(key, _)| key == name).collect();
        assert_eq!(values.len(), 1, "{name} is set exactly once");
        assert_eq!(
            PathBuf::from(&values[0].1),
            PathBuf::from("/work/scratch").join(directory),
            "{name}"
        );
    }
}

#[cfg(unix)]
mod runner {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    const VALID_DOC: &str = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1}"#;

    struct Run {
        dir: tempfile::TempDir,
        context: SbomCommandContext,
    }

    impl Run {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let content = dir.path().join("content");
            std::fs::create_dir(&content).expect("content");
            let context = SbomCommandContext {
                content,
                output: dir.path().join("out").join("doc.cdx.json"),
                package: "example.test/tool".into(),
                version: "1.0.0".into(),
                platform: "linux/amd64".into(),
                lock: None,
                scratch: dir.path().join("scratch"),
            };
            Self { dir, context }
        }

        /// Runs `script` under `sh` with only `PATH` in the parent environment.
        async fn run(&self, script: &str, timeout_seconds: u64) -> Result<PathBuf, MirrorError> {
            self.run_with_parent(
                script,
                timeout_seconds,
                [("PATH", std::env::var_os("PATH").unwrap_or_default())],
            )
            .await
        }

        async fn run_with_parent<N: Into<OsString>>(
            &self,
            script: &str,
            timeout_seconds: u64,
            parent: impl IntoIterator<Item = (N, OsString)>,
        ) -> Result<PathBuf, MirrorError> {
            let path = self.dir.path().join("script.sh");
            std::fs::write(&path, script).expect("script");
            let spec = SbomConfig {
                assets: None,
                command: Some(vec!["sh".into(), path.to_string_lossy().into_owned()]),
                timeout_seconds,
            };
            let parent = parent.into_iter().map(|(name, value)| (name.into(), value));
            run_with_parent_env(&spec, &self.context, parent).await
        }
    }

    fn message(result: Result<PathBuf, MirrorError>) -> String {
        match result {
            Err(MirrorError::SbomCommandFailed(message)) => message,
            other => panic!("expected SbomCommandFailed, got {other:?}"),
        }
    }

    fn write_doc(doc: &str) -> String {
        format!("printf '%s' '{doc}' > \"$OCX_MIRROR_SBOM_OUTPUT\"\n")
    }

    #[tokio::test]
    async fn a_valid_cyclonedx_document_is_accepted_and_the_command_runs_in_the_content_dir() {
        let run = Run::new();
        let script = format!("pwd -P > \"$HOME/../pwd\"\n{}", write_doc(VALID_DOC));
        let output = run.run(&script, 30).await.expect("accepted");
        assert_eq!(output, run.context.output);
        assert_eq!(std::fs::read_to_string(&output).expect("read"), VALID_DOC);
        let pwd = std::fs::read_to_string(run.context.scratch.join("pwd")).expect("pwd");
        assert_eq!(
            PathBuf::from(pwd.trim()),
            run.context.content.canonicalize().expect("canonical")
        );
    }

    #[tokio::test]
    async fn a_document_without_bom_format_or_in_another_format_is_not_accepted() {
        for doc in [r#"{"specVersion":"1.6"}"#, r#"{"spdxVersion":"SPDX-2.3"}"#] {
            let run = Run::new();
            let text = message(run.run(&write_doc(doc), 30).await);
            assert!(text.contains("not CycloneDX 1.5–1.7 JSON"), "{doc}: {text}");
            assert!(!run.context.output.exists(), "{doc}: output published");
        }
    }

    #[tokio::test]
    async fn a_document_left_at_the_output_path_before_the_run_is_not_accepted() {
        let run = Run::new();
        std::fs::create_dir_all(run.context.output.parent().expect("parent")).expect("parent");
        std::fs::write(&run.context.output, VALID_DOC).expect("stale");
        assert!(message(run.run("exit 0\n", 30).await).contains("wrote no document"));
    }

    #[tokio::test]
    async fn a_multi_line_stderr_tail_is_one_line_that_keeps_the_last_line() {
        let run = Run::new();
        let text = message(run.run("echo first-line >&2\necho last-line >&2\nexit 1\n", 30).await);
        assert!(!text.contains('\n'), "{text:?}");
        assert!(text.contains("first-line | last-line"), "{text}");
    }

    #[tokio::test]
    async fn a_non_zero_exit_names_the_status_and_the_stderr_tail() {
        let run = Run::new();
        let text = message(run.run("echo boom-marker >&2\nexit 3\n", 30).await);
        assert!(text.contains("exited with status 3"), "{text}");
        assert!(text.contains("boom-marker"), "{text}");
    }

    #[tokio::test]
    async fn a_timeout_kills_the_whole_process_group() {
        let run = Run::new();
        let pid_file = run.dir.path().join("pid");
        let script = format!("sleep 30 &\necho $! > '{}'\nwait\n", pid_file.display());
        let started = std::time::Instant::now();
        let text = message(run.run(&script, 1).await);
        assert!(text.contains("timed out after 1 s"), "{text}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        let pid = std::fs::read_to_string(&pid_file).expect("pid").trim().to_string();
        let mut gone = false;
        for _ in 0..40 {
            if process_gone(&pid) {
                gone = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(gone, "grandchild {pid} survived the timeout");
    }

    /// A failed run leaves nothing at the output path: `pipeline push
    /// --sbom-dir` would attest whatever is there.
    #[tokio::test]
    async fn a_failed_run_leaves_no_file_at_the_output_path() {
        for (name, script, timeout) in [
            ("non-zero exit", format!("{}exit 7\n", write_doc(VALID_DOC)), 30),
            ("invalid json", write_doc("not json"), 30),
            (
                "cyclonedx 1.4",
                write_doc(r#"{"bomFormat":"CycloneDX","specVersion":"1.4","version":1}"#),
                30,
            ),
            ("timeout", format!("{}sleep 30\n", write_doc(VALID_DOC)), 1),
        ] {
            let run = Run::new();
            assert!(run.run(&script, timeout).await.is_err(), "{name}");
            assert!(
                std::fs::symlink_metadata(&run.context.output).is_err(),
                "{name}: a failed run left {}",
                run.context.output.display()
            );
        }
    }

    /// A descendant outside the process group outlives the group kill; it must
    /// not be able to reach the published path.
    #[tokio::test]
    async fn a_descendant_that_escapes_the_group_cannot_write_the_output_after_a_failure() {
        let run = Run::new();
        let script = "setsid sh -c 'sleep 2; echo late > \"$OCX_MIRROR_SBOM_OUTPUT\"' &\nsleep 30\n";
        assert!(message(run.run(script, 1).await).contains("timed out"));
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        assert!(
            std::fs::symlink_metadata(&run.context.output).is_err(),
            "a late write reached the output path"
        );
    }

    /// The output is exactly the validated bytes, and the staging file is not
    /// the published path.
    #[tokio::test]
    async fn the_child_is_handed_a_path_that_is_not_the_published_output() {
        let run = Run::new();
        let script = format!(
            "echo \"$OCX_MIRROR_SBOM_OUTPUT\" > \"$HOME/../seen\"\n{}",
            write_doc(VALID_DOC)
        );
        let output = run.run(&script, 30).await.expect("accepted");
        let seen = std::fs::read_to_string(run.context.scratch.join("seen")).expect("seen");
        assert_ne!(PathBuf::from(seen.trim()), output);
        assert_eq!(std::fs::read_to_string(&output).expect("read"), VALID_DOC);
    }

    /// The command must be told where to write when it writes nothing.
    #[tokio::test]
    async fn a_missing_document_message_names_the_variable_and_says_stdout_is_not_read() {
        let run = Run::new();
        let text = message(run.run("exit 0\n", 30).await);
        assert!(text.contains("OCX_MIRROR_SBOM_OUTPUT"), "{text}");
        assert!(text.contains("stdout is not read"), "{text}");
    }

    /// An unusable scratch path is named, not just "Not a directory".
    #[tokio::test]
    async fn a_prepare_failure_names_the_path() {
        let run = Run::new();
        std::fs::write(&run.context.scratch, "a file where a directory belongs").expect("file");
        let text = message(run.run("exit 0\n", 30).await);
        assert!(text.contains(&*run.context.scratch.to_string_lossy()), "{text}");
    }

    /// `sleep 30 &` keeps stderr open past a clean exit; the job must still end
    /// within the timeout and leave no process behind.
    async fn assert_background_holder_is_bounded(script_head: &str) {
        let run = Run::new();
        let pid_file = run.dir.path().join("pid");
        let script = format!("{script_head}sleep 30 &\necho $! > '{}'\nexit 0\n", pid_file.display());
        let started = std::time::Instant::now();
        let text = message(run.run(&script, 2).await);
        assert!(text.contains("timed out after 2 s"), "{text}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "hung");
        let pid = std::fs::read_to_string(&pid_file).expect("pid").trim().to_string();
        for _ in 0..40 {
            if process_gone(&pid) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("background process {pid} survived");
    }

    #[tokio::test]
    async fn a_background_process_holding_stderr_after_a_clean_exit_times_out_and_dies() {
        assert_background_holder_is_bounded(&write_doc(VALID_DOC)).await;
    }

    #[tokio::test]
    async fn a_background_process_holding_stderr_without_a_document_times_out_and_dies() {
        assert_background_holder_is_bounded("").await;
    }

    /// A regular file's metadata, then a FIFO at the same path: the swap the
    /// open must not hang on.
    #[tokio::test]
    async fn a_fifo_swapped_in_after_the_type_check_is_refused_without_blocking() {
        let run = Run::new();
        let path = run.dir.path().join("swap");
        std::fs::write(&path, VALID_DOC).expect("file");
        let before = std::fs::symlink_metadata(&path).expect("metadata");
        std::fs::remove_file(&path).expect("remove");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo");
        assert!(made.success());
        let started = std::time::Instant::now();
        let result = read_checked(&path, before).await;
        assert!(result.is_err(), "a FIFO must not be accepted");
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "hung");
    }

    /// A regular file swapped for another regular file after the type check:
    /// only the identity comparison catches it (`open_regular` accepts both).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_regular_file_swapped_in_after_the_type_check_is_refused() {
        let run = Run::new();
        let path = run.dir.path().join("swap");
        std::fs::write(&path, VALID_DOC).expect("file");
        let before = std::fs::symlink_metadata(&path).expect("metadata");
        let other = run.dir.path().join("other");
        std::fs::write(&other, VALID_DOC).expect("other");
        std::fs::rename(&other, &path).expect("swap");
        let text = message(read_checked(&path, before).await.map(|_| PathBuf::new()));
        assert!(text.contains("changed while it was opened"), "{text}");
    }

    /// Gone, or a zombie nobody has reaped yet (a container's pid 1 may not).
    fn process_gone(pid: &str) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => true,
            Ok(stat) => stat
                .rsplit(')')
                .next()
                .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        }
    }

    #[tokio::test]
    async fn no_file_is_named() {
        let run = Run::new();
        assert!(message(run.run("exit 0\n", 30).await).contains("wrote no document"));
    }

    #[tokio::test]
    async fn invalid_json_is_not_cyclonedx() {
        let run = Run::new();
        let text = message(run.run(&write_doc("not json"), 30).await);
        assert!(
            text.contains("wrote a document that is not CycloneDX 1.5–1.7 JSON"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn cyclonedx_1_4_is_refused() {
        let run = Run::new();
        let doc = r#"{"bomFormat":"CycloneDX","specVersion":"1.4","version":1}"#;
        let text = message(run.run(&write_doc(doc), 30).await);
        assert!(
            text.contains("wrote a document that is not CycloneDX 1.5–1.7 JSON"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_symlink_at_the_output_path_is_refused() {
        let run = Run::new();
        let target = run.dir.path().join("elsewhere.json");
        std::fs::write(&target, VALID_DOC).expect("target");
        let script = format!("ln -s '{}' \"$OCX_MIRROR_SBOM_OUTPUT\"\n", target.display());
        let text = message(run.run(&script, 30).await);
        assert!(text.contains("not a regular file"), "{text}");
    }

    #[tokio::test]
    async fn an_oversize_output_is_refused() {
        let run = Run::new();
        let script = "head -c 16000000 /dev/zero > \"$OCX_MIRROR_SBOM_OUTPUT\"\n";
        let text = message(run.run(script, 60).await);
        assert!(text.contains("too large"), "{text}");
    }

    /// `PWD`, `SHLVL` and `_` are set by `sh` itself, not inherited.
    const SHELL_OWN: [&str; 3] = ["PWD", "SHLVL", "_"];

    #[tokio::test]
    async fn the_child_sees_only_the_allowlist_the_scratch_home_and_the_six_variables() {
        let run = Run::new();
        let sentinel = "sentinel-not-a-secret";
        let parent = [
            ("PATH", std::env::var_os("PATH").unwrap_or_default()),
            ("OCX_AUTH_example_TOKEN", sentinel.into()),
            ("GITHUB_TOKEN", sentinel.into()),
            ("HOME", "/home/elsewhere".into()),
            ("XDG_CONFIG_HOME", "/home/elsewhere/.config".into()),
        ];
        let script = format!("env > \"$HOME/../dump\"\n{}", write_doc(VALID_DOC));
        run.run_with_parent(&script, 30, parent).await.expect("accepted");

        let dump = std::fs::read_to_string(run.context.scratch.join("dump")).expect("dump");
        assert!(!dump.contains(sentinel), "a secret reached the child");
        let vars: Vec<(&str, &str)> = dump
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(name, _)| !SHELL_OWN.contains(name))
            .collect();
        let allowed: BTreeSet<&str> = ENV_ALLOWLIST
            .into_iter()
            .chain(["HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"])
            .chain([
                ENV_CONTENT,
                ENV_OUTPUT,
                ENV_PACKAGE,
                ENV_VERSION,
                ENV_PLATFORM,
                ENV_LOCK,
            ])
            .collect();
        for (name, _) in &vars {
            assert!(allowed.contains(name), "{name} reached the child");
        }
        for name in ["HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
            let value = vars.iter().find(|(key, _)| *key == name).map(|(_, value)| *value);
            let value = value.unwrap_or_else(|| panic!("{name} unset"));
            assert!(Path::new(value).starts_with(&run.context.scratch), "{name}={value}");
        }
    }
}

fn platform(key: &str) -> Platform {
    key.parse().expect("platform")
}

#[test]
fn the_document_path_is_version_then_platform() {
    for (version, key, expected) in [
        ("1.2.3_20260101", "linux/amd64", "1.2.3_20260101/linux-amd64.cdx.json"),
        ("1.2.3+b1", "linux/arm64/v8", "1.2.3_b1/linux-arm64-v8.cdx.json"),
        ("1.0", "linux/amd64+libc.musl", "1.0/linux-amd64+libc.musl.cdx.json"),
    ] {
        assert_eq!(
            sbom_relative_path(version, &platform(key)),
            Some(PathBuf::from(expected)),
            "{version} {key}"
        );
    }
}

#[test]
fn a_version_that_is_not_one_path_component_has_no_path() {
    for version in ["..", "a/b", "../x", "", "a b", ".hidden"] {
        assert_eq!(
            sbom_relative_path(version, &platform("linux/amd64")),
            None,
            "{version:?}"
        );
    }
}

#[test]
fn a_platform_directory_name_round_trips_and_nothing_else_parses() {
    for key in [
        "linux/amd64",
        "linux/arm64/v8",
        "linux/amd64+libc.musl",
        "darwin/arm64",
        "any",
    ] {
        let name = platform_dir_name(&platform(key));
        assert_eq!(parse_platform_dir_name(&name), Some(platform(key)), "{name}");
    }
    for name in [
        "bad name",
        "linux",
        "linux-amd64-",
        "../x",
        "linux-amd64.cdx.json",
        "Linux-amd64",
        "",
    ] {
        assert_eq!(parse_platform_dir_name(name), None, "{name:?}");
    }
}
