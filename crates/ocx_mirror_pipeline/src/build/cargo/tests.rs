// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The cargo build child argv/env builders (adr_cargo_source_kind.md C5;
//! design § 6).

use std::path::PathBuf;

use super::*;

fn build(triple: &str) -> CargoBuild {
    CargoBuild {
        crate_name: "ripgrep".try_into().unwrap(),
        version: "14.1.0".to_owned(),
        index: "https://index.crates.io".parse().unwrap(),
        crate_url: "https://static.crates.io/ripgrep.crate".parse().unwrap(),
        digest: format!("sha256:{}", "0".repeat(64)),
        channel: "1.85".try_into().unwrap(),
        features: vec!["pcre2".try_into().unwrap(), "simd".try_into().unwrap()],
        no_default_features: true,
        bins: vec!["rg".try_into().unwrap(), "rg2".try_into().unwrap()],
        triple: triple.to_owned(),
        timeout_seconds: 60,
        sbom: true,
        toolchain: None,
    }
}

fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs.iter().map(|(k, v)| (k.into(), v.into())).collect()
}

fn var<'a>(c: &'a ChildCommand, name: &str) -> Option<&'a str> {
    c.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.to_str().unwrap())
}

fn task() -> PathBuf {
    PathBuf::from("/work/task")
}

fn all(b: &CargoBuild, host: &[(OsString, OsString)], sign: &BTreeSet<String>) -> Vec<ChildCommand> {
    let ctx = ChildContext {
        build: b,
        task_dir: &task(),
        host_env: host,
        sign_env_names: sign,
    };
    let mut v = vec![
        rustup_install(&ctx),
        rustc_version(&ctx),
        cargo_fetch(&ctx),
        cargo_install(&ctx),
    ];
    v.extend(cargo_cyclonedx(&ctx));
    v
}

#[test]
fn no_value_position_starts_with_a_dash() {
    const FLAGS: [&str; 12] = [
        "--profile",
        "--target",
        "--no-self-update",
        "--locked",
        "--offline",
        "--format",
        "--spec-version",
        "--manifest-path",
        "--path",
        "--root",
        "--features",
        "--bin",
    ];
    for c in all(&build("x86_64-unknown-linux-gnu"), &[], &BTreeSet::new()) {
        for (i, a) in c.args.iter().enumerate() {
            if a == "-V" || a == "--no-default-features" {
                continue;
            }
            if a.starts_with('-') {
                let name = a.split('=').next().unwrap();
                assert!(FLAGS.contains(&name), "unknown flag {a}");
                if !a.contains('=') && matches!(name, "--profile" | "--target" | "--format" | "--spec-version") {
                    assert!(!c.args[i + 1].starts_with('-'), "{:?}", c.args);
                }
            }
        }
    }
}

#[test]
fn argv_spellings() {
    let b = build("x86_64-unknown-linux-gnu");
    let host = [];
    let sign = BTreeSet::new();
    let ctx = ChildContext {
        build: &b,
        task_dir: &task(),
        host_env: &host,
        sign_env_names: &sign,
    };
    let r = rustup_install(&ctx);
    assert_eq!(
        r.args.join(" "),
        "toolchain install 1.85 --profile minimal --target x86_64-unknown-linux-gnu --no-self-update"
    );
    assert_eq!(r.timeout, Duration::from_secs(900));
    assert_eq!(rustc_version(&ctx).args, ["+1.85", "-V"]);
    let f = cargo_fetch(&ctx);
    assert_eq!(
        f.args.join(" "),
        "+1.85 fetch --locked --manifest-path=/work/task/source/ripgrep-14.1.0/Cargo.toml"
    );
    let i = cargo_install(&ctx);
    assert_eq!(
        i.args.join(" "),
        "+1.85 install --path=/work/task/source/ripgrep-14.1.0 --locked --offline --root=/work/task/content \
         --target=x86_64-unknown-linux-gnu --no-default-features --features=pcre2,simd --bin=rg --bin=rg2"
    );
    assert_eq!(i.timeout, Duration::from_secs(60));
}

#[test]
fn install_env_offline_scrubbed_no_registry_token() {
    let b = build("x86_64-unknown-linux-gnu");
    let host = env(&[
        ("GH_TOKEN", "d"),
        ("CARGO_REGISTRIES_X_TOKEN", "d"),
        ("MY_SECRET", "d"),
        ("CC_x86_64_unknown_linux_gnu", "gcc"),
        ("CFLAGS", "-O2"),
    ]);
    let sign = BTreeSet::new();
    let ctx = ChildContext {
        build: &b,
        task_dir: &task(),
        host_env: &host,
        sign_env_names: &sign,
    };
    let i = cargo_install(&ctx);
    assert_eq!(var(&i, "CARGO_NET_OFFLINE"), Some("true"));
    assert_eq!(var(&i, "CARGO_TERM_COLOR"), Some("never"));
    assert!(var(&i, "CARGO_TARGET_DIR").is_some());
    for gone in ["GH_TOKEN", "CARGO_REGISTRIES_X_TOKEN", "MY_SECRET"] {
        assert!(var(&i, gone).is_none(), "{gone}");
    }
    assert_eq!(var(&i, "CFLAGS"), Some("-O2"));
    // only fetch keeps the registry token; no other child gets it and fetch is not offline.
    assert_eq!(var(&cargo_fetch(&ctx), "CARGO_REGISTRIES_X_TOKEN"), Some("d"));
    assert!(var(&cargo_fetch(&ctx), "CARGO_NET_OFFLINE").is_none());
    assert!(var(&cargo_fetch(&ctx), "GH_TOKEN").is_none());
    for c in [
        rustup_install(&ctx),
        rustc_version(&ctx),
        cargo_cyclonedx(&ctx).unwrap(),
    ] {
        assert!(var(&c, "CARGO_REGISTRIES_X_TOKEN").is_none());
        assert_eq!(var(&c, "CC_x86_64_unknown_linux_gnu"), Some("gcc"));
    }
}

#[test]
fn target_follows_the_platform_not_the_host() {
    let b = build("aarch64-unknown-linux-musl");
    let host = [];
    let sign = BTreeSet::new();
    let ctx = ChildContext {
        build: &b,
        task_dir: &task(),
        host_env: &host,
        sign_env_names: &sign,
    };
    assert!(
        cargo_install(&ctx)
            .args
            .contains(&"--target=aarch64-unknown-linux-musl".to_owned())
    );
}

#[test]
fn cyclonedx_argv_and_env() {
    let b = build("x86_64-unknown-linux-gnu");
    let host = env(&[("GH_TOKEN", "d")]);
    let sign = BTreeSet::new();
    let ctx = ChildContext {
        build: &b,
        task_dir: &task(),
        host_env: &host,
        sign_env_names: &sign,
    };
    let c = cargo_cyclonedx(&ctx).unwrap();
    assert_eq!(
        c.args.join(" "),
        "+1.85 cyclonedx --format json --spec-version 1.5 --manifest-path=/work/task/source/ripgrep-14.1.0/Cargo.toml --target=x86_64-unknown-linux-gnu --no-default-features --features=pcre2,simd"
    );
    assert_eq!(var(&c, "CARGO_NET_OFFLINE"), Some("true"));
    assert!(var(&c, "GH_TOKEN").is_none());
    assert_eq!(c.timeout, Duration::from_secs(300));
    let mut off = b.clone();
    off.sbom = false;
    let ctx = ChildContext { build: &off, ..ctx };
    assert!(cargo_cyclonedx(&ctx).is_none());
}

fn msvc_install(host: &[(&str, &str)]) -> ChildCommand {
    let b = build("x86_64-pc-windows-msvc");
    let host = env(host);
    let sign = BTreeSet::new();
    cargo_install(&ChildContext {
        build: &b,
        task_dir: &task(),
        host_env: &host,
        sign_env_names: &sign,
    })
}

#[test]
fn rustflags_encoded_is_appended() {
    let c = msvc_install(&[("CARGO_ENCODED_RUSTFLAGS", "a")]);
    assert_eq!(
        var(&c, "CARGO_ENCODED_RUSTFLAGS"),
        Some("a\u{1f}-C\u{1f}target-feature=+crt-static")
    );
    assert!(!c.args.iter().any(|a| a.starts_with("--config")));
}

#[test]
fn rustflags_plain_is_appended() {
    let c = msvc_install(&[("RUSTFLAGS", "-C opt-level=2")]);
    assert_eq!(
        var(&c, "RUSTFLAGS"),
        Some("-C opt-level=2 -C target-feature=+crt-static")
    );
    assert!(!c.args.iter().any(|a| a.starts_with("--config")));
}

#[test]
fn rustflags_absent_uses_config_arg() {
    let c = msvc_install(&[]);
    assert_eq!(
        c.args.last().unwrap(),
        "--config=target.x86_64-pc-windows-msvc.rustflags=[\"-C\",\"target-feature=+crt-static\"]"
    );
    assert!(var(&c, "RUSTFLAGS").is_none());
}

#[test]
fn non_msvc_gets_no_crt_static() {
    let b = build("x86_64-pc-windows-gnullvm");
    let host = [];
    let sign = BTreeSet::new();
    let c = cargo_install(&ChildContext {
        build: &b,
        task_dir: &task(),
        host_env: &host,
        sign_env_names: &sign,
    });
    assert!(!c.args.iter().any(|a| a.starts_with("--config")));
}

#[test]
fn darwin_deployment_target() {
    let sign = BTreeSet::new();
    for (triple, host, want) in [
        ("aarch64-apple-darwin", vec![], Some("11.0")),
        ("x86_64-apple-darwin", vec![], Some("10.12")),
        (
            "aarch64-apple-darwin",
            vec![("MACOSX_DEPLOYMENT_TARGET", "13.0")],
            Some("13.0"),
        ),
        ("x86_64-unknown-linux-gnu", vec![], None),
    ] {
        let b = build(triple);
        let host = env(&host);
        let c = cargo_install(&ChildContext {
            build: &b,
            task_dir: &task(),
            host_env: &host,
            sign_env_names: &sign,
        });
        assert_eq!(var(&c, "MACOSX_DEPLOYMENT_TARGET"), want, "{triple}");
    }
}

fn bins(names: &[&str]) -> Vec<BinName> {
    names.iter().map(|n| (*n).try_into().unwrap()).collect()
}

fn listing(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

#[test]
fn bins_check_equal_sets_pass() {
    assert!(
        check_bins(
            &listing(&["rg2", "rg"]),
            &bins(&["rg", "rg2"]),
            "x86_64-unknown-linux-gnu"
        )
        .is_ok()
    );
    assert!(check_bins(&listing(&["rg.exe"]), &bins(&["rg"]), "x86_64-pc-windows-msvc").is_ok());
}

#[test]
fn bins_check_names_missing_and_unexpected() {
    let err = check_bins(
        &listing(&["rg", "extra"]),
        &bins(&["rg", "rg2"]),
        "x86_64-unknown-linux-gnu",
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("missing [rg2]") && err.contains("unexpected [extra]"),
        "{err}"
    );
    // `.exe` is only stripped on windows triples.
    assert!(check_bins(&listing(&["rg.exe"]), &bins(&["rg"]), "x86_64-unknown-linux-gnu").is_err());
}

#[tokio::test]
async fn receipts_are_removed_and_absence_is_fine() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".crates.toml"), "x").unwrap();
    std::fs::write(dir.path().join(".crates2.json"), "x").unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    remove_receipts(dir.path()).await.unwrap();
    assert!(!dir.path().join(".crates.toml").exists() && !dir.path().join(".crates2.json").exists());
    assert!(dir.path().join("bin").exists());
    remove_receipts(dir.path()).await.unwrap();
}

/// `run` against fake `rustup` / `cargo` / `rustc` scripts (design § 6). The PATH rides in `host_env`; the process
/// environment is never touched.
#[cfg(unix)]
mod run {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::*;

    const RUSTC_OK: &str = "echo 'rustc 1.85.0 (4d91de4e4 2025-02-17)'";

    fn script(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Fake cargo: `fetch` ok, `cyclonedx` writes `ripgrep.cdx.json` beside its
    /// `--manifest-path` (as the real tool does) and records its cwd there,
    /// `install` creates the bins named by `--bin=`, a receipt, then runs `install_extra`.
    fn cargo_script(install_extra: &str) -> String {
        format!(
            r#"case "$2" in
fetch) echo fetching; exit 0;;
cyclonedx)
  for a in "$@"; do case "$a" in --manifest-path=*) manifest="${{a#--manifest-path=}}";; esac; done
  echo "$PWD" > "${{manifest%/*}}/cyclonedx.cwd"
  echo '{{"bomFormat":"CycloneDX"}}' > "${{manifest%/*}}/ripgrep.cdx.json"; exit 0;;
install)
  for a in "$@"; do case "$a" in --root=*) root="${{a#--root=}}";; --bin=*) bins="$bins ${{a#--bin=}}";; esac; done
  /bin/mkdir -p "$root/bin"
  for b in $bins; do echo built > "$root/bin/$b"; done
  echo r > "$root/.crates.toml"; echo r > "$root/.crates2.json"
  {install_extra}
  exit 0;;
esac"#
        )
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        bin: PathBuf,
        task: PathBuf,
        marker: PathBuf,
    }

    /// `tmp/{bin,task/source/ripgrep-14.1.0}`; fake `rustup` records its run in `marker`.
    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        let task = tmp.path().join("task");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(task.join("source/ripgrep-14.1.0")).unwrap();
        let marker = tmp.path().join("rustup-ran");
        script(
            &bin,
            "rustup",
            &format!("echo ran > {}; echo installing; exit 0", marker.display()),
        );
        script(&bin, "rustc", RUSTC_OK);
        script(&bin, "cargo", &cargo_script(""));
        script(&bin, "cargo-cyclonedx", "exit 0");
        Fixture {
            _tmp: tmp,
            bin,
            task,
            marker,
        }
    }

    fn host(bin: &Path) -> Vec<(OsString, OsString)> {
        vec![("PATH".into(), bin.into()), ("HOME".into(), "/nonexistent-home".into())]
    }

    async fn go(f: &Fixture, b: &CargoBuild) -> Result<BuildOutcome, MirrorError> {
        run(b, &f.task, &BTreeSet::new(), &host(&f.bin)).await
    }

    fn msg(e: &MirrorError) -> String {
        match e {
            MirrorError::ExecutionFailed(m) => m.join("\n"),
            MirrorError::BuildEnvironment(m) => m.clone(),
            other => panic!("unexpected error {other:?}"),
        }
    }

    fn one_bin(b: &mut CargoBuild) {
        b.bins = vec!["rg".try_into().unwrap()];
    }

    #[tokio::test]
    async fn happy_path_builds_bin_moves_sbom_and_drops_receipts() {
        let f = fixture();
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        let out = go(&f, &b).await.unwrap();
        assert_eq!(out.rustc.as_deref(), Some("rustc 1.85.0 (4d91de4e4 2025-02-17)"));
        assert_eq!(out.sbom_path, Some(f.task.join("bundle.cdx.json")));
        assert!(f.task.join("bundle.cdx.json").is_file());
        assert!(!f.task.join("source/ripgrep-14.1.0/ripgrep.cdx.json").exists());
        let cwd = std::fs::read_to_string(f.task.join("source/ripgrep-14.1.0/cyclonedx.cwd")).unwrap();
        assert_eq!(
            Path::new(cwd.trim()),
            f.task,
            "cyclonedx runs in the task dir, not the source tree"
        );
        assert!(f.task.join("content/bin/rg").is_file());
        assert!(!f.task.join("content/.crates.toml").exists());
        assert!(!f.task.join("content/.crates2.json").exists());
    }

    /// The default `--work-dir` is relative: every child runs with its cwd in
    /// the task dir, so a path handed to it must not be relative to the caller.
    #[tokio::test]
    async fn a_relative_task_dir_reaches_every_child_as_an_absolute_path() {
        let f = fixture();
        let cwd = std::env::current_dir().unwrap();
        let up = cwd.components().count() - 1;
        let mut relative: PathBuf = std::iter::repeat_n("..", up).collect();
        relative.push(f.task.strip_prefix("/").unwrap());
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        run(&b, &relative, &BTreeSet::new(), &host(&f.bin)).await.unwrap();
        assert!(f.task.join("content/bin/rg").is_file());
        assert!(f.task.join("bundle.cdx.json").is_file());
    }

    #[tokio::test]
    async fn no_sbom_means_no_cyclonedx_and_no_requirement() {
        let f = fixture();
        std::fs::remove_file(f.bin.join("cargo-cyclonedx")).unwrap();
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        b.sbom = false;
        let out = go(&f, &b).await.unwrap();
        assert_eq!(out.sbom_path, None);
        assert!(!f.task.join("bundle.cdx.json").exists());
    }

    #[tokio::test]
    async fn nonzero_exit_is_execution_failed_with_the_prefixed_tail() {
        let f = fixture();
        script(
            &f.bin,
            "cargo",
            "case \"$2\" in fetch) exit 0;; esac\necho 'error: linker not found' >&2\necho 'compiling x'\nexit 101",
        );
        let mut b = build("x86_64-unknown-linux-gnu");
        b.sbom = false;
        let e = go(&f, &b).await.unwrap_err();
        assert!(matches!(e, MirrorError::ExecutionFailed(_)), "{e:?}");
        let m = msg(&e);
        assert!(m.contains("101"), "{m}");
        assert!(m.contains("cargo| error: linker not found"), "{m}");
        assert!(m.contains("cargo| compiling x"), "{m}");
    }

    #[tokio::test]
    async fn only_the_last_forty_lines_are_kept() {
        let f = fixture();
        script(
            &f.bin,
            "cargo",
            "case \"$2\" in fetch) exit 0;; esac\ni=0; while [ $i -lt 60 ]; do echo line$i; i=$((i+1)); done\nexit 1",
        );
        let mut b = build("x86_64-unknown-linux-gnu");
        b.sbom = false;
        let m = msg(&go(&f, &b).await.unwrap_err());
        assert!(m.contains("cargo| line59") && m.contains("cargo| line20"), "{m}");
        assert!(!m.contains("cargo| line19\n") && !m.ends_with("cargo| line19"), "{m}");
    }

    #[tokio::test]
    async fn timeout_is_execution_failed() {
        let f = fixture();
        script(
            &f.bin,
            "cargo",
            "case \"$2\" in fetch) exit 0;; esac\necho started\n/bin/sleep 30",
        );
        let mut b = build("x86_64-unknown-linux-gnu");
        b.sbom = false;
        b.timeout_seconds = 1;
        let started = std::time::Instant::now();
        let e = go(&f, &b).await.unwrap_err();
        assert!(matches!(e, MirrorError::ExecutionFailed(_)), "{e:?}");
        assert!(msg(&e).contains("timed out"), "{}", msg(&e));
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    /// Through the build path: the timeout kills the grandchild too.
    #[tokio::test]
    async fn timeout_kills_the_whole_process_group() {
        let f = fixture();
        let pidfile = f.task.join("grandchild.pid");
        script(
            &f.bin,
            "cargo",
            &format!(
                "case \"$2\" in fetch) exit 0;; esac\n/bin/sleep 60 &\necho $! > {}\nwait",
                pidfile.display()
            ),
        );
        let mut b = build("x86_64-unknown-linux-gnu");
        b.sbom = false;
        b.timeout_seconds = 1;
        assert!(go(&f, &b).await.is_err());
        let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_owned();
        let alive = || {
            std::process::Command::new("kill")
                .args(["-0", &pid])
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        for _ in 0..50 {
            if !alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("grandchild {pid} survived the timeout");
    }

    #[tokio::test]
    async fn missing_rustup_is_build_environment_before_any_child() {
        let f = fixture();
        std::fs::remove_file(f.bin.join("rustup")).unwrap();
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        let e = go(&f, &b).await.unwrap_err();
        assert!(matches!(e, MirrorError::BuildEnvironment(_)), "{e:?}");
        assert!(msg(&e).contains("rustup"));
        assert!(!f.task.join("content").exists());
    }

    #[tokio::test]
    async fn missing_cyclonedx_with_sbom_is_build_environment_before_any_child() {
        let f = fixture();
        std::fs::remove_file(f.bin.join("cargo-cyclonedx")).unwrap();
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        let e = go(&f, &b).await.unwrap_err();
        assert!(matches!(e, MirrorError::BuildEnvironment(_)), "{e:?}");
        assert!(msg(&e).contains("cargo-cyclonedx"));
        assert!(!f.marker.exists(), "rustup must not have run");
    }

    #[tokio::test]
    async fn ancestor_cargo_project_is_build_environment_before_any_child() {
        for ancestor_file in ["Cargo.toml", ".cargo/config.toml", ".cargo/config"] {
            let f = fixture();
            let path = f.task.parent().unwrap().join(ancestor_file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            let mut b = build("x86_64-unknown-linux-gnu");
            one_bin(&mut b);
            let e = go(&f, &b).await.unwrap_err();
            assert!(matches!(e, MirrorError::BuildEnvironment(_)), "{ancestor_file}: {e:?}");
            assert!(msg(&e).contains(&path.display().to_string()), "{}", msg(&e));
            assert!(!f.marker.exists(), "{ancestor_file}: a child ran");
        }
    }

    #[tokio::test]
    async fn an_unreadable_ancestor_is_build_environment_not_a_pass() {
        let f = fixture();
        // `.cargo` as a file makes `.cargo/config.toml` fail with ENOTDIR, not NotFound.
        std::fs::write(f.task.parent().unwrap().join(".cargo"), "").unwrap();
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        let e = go(&f, &b).await.unwrap_err();
        assert!(matches!(e, MirrorError::BuildEnvironment(_)), "{e:?}");
        assert!(msg(&e).contains("cannot check"), "{}", msg(&e));
        assert!(!f.marker.exists(), "a child ran");
    }

    #[tokio::test]
    async fn cargo_homes_own_config_is_not_an_ancestor_project() {
        let f = fixture();
        let home = f.task.parent().unwrap().join(".cargo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("config.toml"), "").unwrap();
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        let mut env = host(&f.bin);
        env.push(("CARGO_HOME".into(), home.into()));
        run(&b, &f.task, &BTreeSet::new(), &env).await.unwrap();
    }

    #[tokio::test]
    async fn bins_mismatch_is_execution_failed() {
        let f = fixture();
        let b = build("x86_64-unknown-linux-gnu"); // plans rg and rg2; the fake builds both via --bin
        let mut one = b.clone();
        one.bins = vec!["rg".try_into().unwrap()];
        script(&f.bin, "cargo", &cargo_script("echo x > \"$root/bin/extra\""));
        let e = go(&f, &one).await.unwrap_err();
        assert!(msg(&e).contains("unexpected [extra]"), "{}", msg(&e));
    }

    #[tokio::test]
    async fn invalid_rustc_line_is_execution_failed() {
        let f = fixture();
        script(&f.bin, "rustc", "echo 'not a compiler'");
        let mut b = build("x86_64-unknown-linux-gnu");
        one_bin(&mut b);
        let e = go(&f, &b).await.unwrap_err();
        assert!(matches!(e, MirrorError::ExecutionFailed(_)), "{e:?}");
    }
}

/// The toolchain file's `targets`, `components` and `profile` never reach an
/// argv: the install is always `--profile minimal --target <triple>`, and no
/// other child names a component, a profile or a second target.
#[test]
fn toolchain_file_targets_components_and_profile_never_reach_argv() {
    let b = build("x86_64-unknown-linux-gnu");
    let host = env(&[]);
    let sign = BTreeSet::new();
    let commands = all(&b, &host, &sign);
    let install = commands.iter().find(|c| c.program == "rustup").unwrap();
    assert_eq!(
        install.args.join(" "),
        "toolchain install 1.85 --profile minimal --target x86_64-unknown-linux-gnu --no-self-update"
    );
    for c in commands.iter().filter(|c| c.program != "rustup") {
        for arg in &c.args {
            assert!(
                !["--profile", "--component", "-c"].contains(&arg.as_str()) && !arg.starts_with("--component"),
                "{} {arg}",
                c.program
            );
        }
        let targets: Vec<_> = c.args.iter().filter(|a| a.starts_with("--target")).collect();
        assert!(targets.len() <= 1, "{:?}", c.args);
    }
}
