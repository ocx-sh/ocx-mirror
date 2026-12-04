// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The cargo build step (adr_cargo_source_kind.md C5).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ocx_mirror_error::MirrorError;
use ocx_mirror_source::cargo::BinName;

use super::is_file;
use super::record::is_valid_rustc_line;
use super::runner::{self, Relay, RunRequest};
use super::scrub::{ScrubProfile, get_var, scrub_env, set_var};
use super::{BuildOutcome, CargoBuild};

/// Bound for `rustup toolchain install` and `cargo fetch`.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(900);
/// Bound for `cargo cyclonedx`.
const SBOM_TIMEOUT: Duration = Duration::from_secs(300);
/// The static CRT flag pair for msvc targets.
const CRT_STATIC: [&str; 2] = ["-C", "target-feature=+crt-static"];
/// Separator of `CARGO_ENCODED_RUSTFLAGS`.
const ENCODED_SEP: char = '\u{1f}';

/// One child process of the build step, fully described and not yet spawned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildCommand {
    pub program: &'static str,
    pub args: Vec<String>,
    pub env: Vec<(OsString, OsString)>,
    pub timeout: Duration,
}

/// Inputs every builder shares: the build, the task dir, the operator
/// environment and the `sign:` `env://` names the scrub removes.
#[derive(Debug, Clone, Copy)]
pub struct ChildContext<'a> {
    pub build: &'a CargoBuild,
    pub task_dir: &'a Path,
    pub host_env: &'a [(OsString, OsString)],
    pub sign_env_names: &'a BTreeSet<String>,
}

/// Where `prepare` unpacks the `.crate` and the build runs:
/// `<task_dir>/source/<crate>-<vers>`. The unpack and every build child read
/// this one path; a second spelling made the ancestor check see the unpacked
/// `Cargo.toml` above the build dir and refuse every build with 78.
pub(crate) fn crate_source_dir(task_dir: &Path, build: &CargoBuild) -> PathBuf {
    task_dir
        .join("source")
        .join(format!("{}-{}", build.crate_name, build.version))
}

impl ChildContext<'_> {
    fn source_dir(&self) -> String {
        crate_source_dir(self.task_dir, self.build).display().to_string()
    }

    fn plus_channel(&self) -> String {
        format!("+{}", self.build.channel)
    }

    /// Scrubbed env plus the variables every cargo child gets.
    fn base_env(&self, profile: ScrubProfile) -> Vec<(OsString, OsString)> {
        let mut env = scrub_env(self.host_env.to_vec(), self.sign_env_names, profile);
        set_var(
            &mut env,
            "CARGO_TARGET_DIR",
            self.task_dir.join("target").into_os_string(),
        );
        set_var(&mut env, "CARGO_TERM_COLOR", "never".into());
        env
    }

    /// The `--no-default-features` / `--features=` flags shared by install and cyclonedx.
    fn feature_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.build.no_default_features {
            args.push("--no-default-features".to_owned());
        }
        if !self.build.features.is_empty() {
            let joined: Vec<&str> = self.build.features.iter().map(|f| f.as_str()).collect();
            args.push(format!("--features={}", joined.join(",")));
        }
        args
    }
}

fn is_msvc(triple: &str) -> bool {
    triple.ends_with("-windows-msvc")
}

fn is_windows(triple: &str) -> bool {
    triple.contains("-windows-")
}

/// `rustup toolchain install <channel> --profile minimal --target <triple> --no-self-update`.
pub fn rustup_install(ctx: &ChildContext<'_>) -> ChildCommand {
    let b = ctx.build;
    ChildCommand {
        program: "rustup",
        args: [
            "toolchain",
            "install",
            b.channel.as_str(),
            "--profile",
            "minimal",
            "--target",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain([b.triple.clone(), "--no-self-update".to_owned()])
        .collect(),
        env: ctx.base_env(ScrubProfile::Strict),
        timeout: INSTALL_TIMEOUT,
    }
}

/// `rustc +<channel> -V`, bounded like the install.
pub fn rustc_version(ctx: &ChildContext<'_>) -> ChildCommand {
    ChildCommand {
        program: "rustc",
        args: vec![ctx.plus_channel(), "-V".to_owned()],
        env: ctx.base_env(ScrubProfile::Strict),
        timeout: INSTALL_TIMEOUT,
    }
}

/// `cargo +<channel> fetch --locked --manifest-path=<src>/Cargo.toml`; the only
/// child that keeps the registry credentials.
pub fn cargo_fetch(ctx: &ChildContext<'_>) -> ChildCommand {
    ChildCommand {
        program: "cargo",
        args: vec![
            ctx.plus_channel(),
            "fetch".to_owned(),
            "--locked".to_owned(),
            format!("--manifest-path={}/Cargo.toml", ctx.source_dir()),
        ],
        env: ctx.base_env(ScrubProfile::CargoFetch),
        timeout: INSTALL_TIMEOUT,
    }
}

/// `cargo +<channel> cyclonedx --format json --spec-version 1.5 --manifest-path=<src>/Cargo.toml
/// --target=<triple>` plus feature flags, in the install env. `None` when
/// the build has no leg-made SBOM. It writes `<crate>.cdx.json` beside the manifest.
pub fn cargo_cyclonedx(ctx: &ChildContext<'_>) -> Option<ChildCommand> {
    if !ctx.build.sbom {
        return None;
    }
    let mut args = vec![
        ctx.plus_channel(),
        "cyclonedx".to_owned(),
        "--format".to_owned(),
        "json".to_owned(),
        // cargo-cyclonedx defaults to 1.3; the SBOM gate accepts 1.5 to 1.7.
        "--spec-version".to_owned(),
        "1.5".to_owned(),
        format!("--manifest-path={}/Cargo.toml", ctx.source_dir()),
        format!("--target={}", ctx.build.triple),
    ];
    args.extend(ctx.feature_args());
    Some(ChildCommand {
        program: "cargo",
        args,
        env: install_env(ctx).0,
        timeout: SBOM_TIMEOUT,
    })
}

/// `cargo +<channel> install --path=<src> --locked --offline --root=<task>/content
/// --target=<triple> [features] [--bin=<x>]... [--config=<crt-static>]`.
pub fn cargo_install(ctx: &ChildContext<'_>) -> ChildCommand {
    let b = ctx.build;
    let mut args = vec![
        ctx.plus_channel(),
        "install".to_owned(),
        format!("--path={}", ctx.source_dir()),
        "--locked".to_owned(),
        "--offline".to_owned(),
        format!("--root={}", ctx.task_dir.join("content").display()),
        format!("--target={}", b.triple),
    ];
    args.extend(ctx.feature_args());
    args.extend(b.bins.iter().map(|bin| format!("--bin={bin}")));
    let (env, config) = install_env(ctx);
    args.extend(config);
    ChildCommand {
        program: "cargo",
        args,
        env,
        timeout: Duration::from_secs(b.timeout_seconds),
    }
}

/// The install env and, when no operator rustflags variable exists on an msvc
/// target, the `--config=` argument carrying the static CRT.
fn install_env(ctx: &ChildContext<'_>) -> (Vec<(OsString, OsString)>, Option<String>) {
    let triple = &ctx.build.triple;
    let mut env = ctx.base_env(ScrubProfile::Strict);
    set_var(&mut env, "CARGO_NET_OFFLINE", "true".into());
    if triple.contains("-apple-darwin") && get_var(&env, "MACOSX_DEPLOYMENT_TARGET").is_none() {
        let min = if triple.starts_with("aarch64-") {
            "11.0"
        } else {
            "10.12"
        };
        set_var(&mut env, "MACOSX_DEPLOYMENT_TARGET", min.into());
    }
    if !is_msvc(triple) {
        return (env, None);
    }
    let flags = CRT_STATIC.join(" ");
    if let Some(encoded) = get_var(&env, "CARGO_ENCODED_RUSTFLAGS").cloned() {
        let mut v = encoded;
        v.push(format!("{ENCODED_SEP}{}", CRT_STATIC.join(&ENCODED_SEP.to_string())));
        set_var(&mut env, "CARGO_ENCODED_RUSTFLAGS", v);
        (env, None)
    } else if let Some(plain) = get_var(&env, "RUSTFLAGS").cloned() {
        let mut v = plain;
        v.push(format!(" {flags}"));
        set_var(&mut env, "RUSTFLAGS", v);
        (env, None)
    } else {
        let config = format!(
            "--config=target.{triple}.rustflags=[\"{}\",\"{}\"]",
            CRT_STATIC[0], CRT_STATIC[1]
        );
        (env, Some(config))
    }
}

/// The file names in `content/bin/` (`.exe` stripped for windows
/// triples) must equal the plan's `bins`. The error names both differences.
pub fn check_bins(installed: &[String], planned: &[BinName], triple: &str) -> Result<(), MirrorError> {
    let have: BTreeSet<&str> = installed
        .iter()
        .map(|n| {
            if is_windows(triple) {
                n.strip_suffix(".exe").unwrap_or(n)
            } else {
                n.as_str()
            }
        })
        .collect();
    let want: BTreeSet<&str> = planned.iter().map(BinName::as_str).collect();
    if have == want {
        return Ok(());
    }
    let list = |a: &BTreeSet<&str>, b: &BTreeSet<&str>| a.difference(b).copied().collect::<Vec<_>>().join(", ");
    Err(MirrorError::ExecutionFailed(vec![format!(
        "installed bins differ from the plan: missing [{}], unexpected [{}]",
        list(&want, &have),
        list(&have, &want)
    )]))
}

/// Delete the install receipts, which carry builder-absolute paths.
pub async fn remove_receipts(root: &Path) -> Result<(), MirrorError> {
    for name in [".crates.toml", ".crates2.json"] {
        match tokio::fs::remove_file(root.join(name)).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(MirrorError::ExecutionFailed(vec![format!(
                    "removing install receipt {name}: {e}"
                )]));
            }
        }
    }
    Ok(())
}

/// Install the toolchain, record `rustc -V`, `cargo fetch`, optionally
/// `cargo cyclonedx`, `cargo install` into `<task_dir>/content`, check the
/// bins against `build.bins` and delete the install receipts,
/// after the ancestor check.
///
/// `task_dir` holds `source/<crate>-<vers>` (already unpacked). `host_env` is
/// the operator environment the children's is derived from; its `PATH` is where
/// `rustup` and `cargo-cyclonedx` are looked up. Failures are `ExecutionFailed`
/// (1), its message carrying the relayed `<tool>| ` tail; a missing `rustup` or
/// `cargo-cyclonedx` and an ancestor cargo project are `BuildEnvironment` (78),
/// all raised before any child starts.
pub async fn run(
    build: &CargoBuild,
    task_dir: &Path,
    sign_env_names: &BTreeSet<String>,
    host_env: &[(OsString, OsString)],
) -> Result<BuildOutcome, MirrorError> {
    // Children run with the task dir as cwd, so every path they are handed
    // must not depend on the caller's cwd (the default `--work-dir` is relative).
    let task_dir = super::resolve_task_dir(task_dir).await?;
    let task_dir = task_dir.as_path();
    let ctx = ChildContext {
        build,
        task_dir,
        host_env,
        sign_env_names,
    };
    let source_dir = crate_source_dir(task_dir, build);
    check_ancestors(&source_dir, host_env).await?;
    if !on_path(host_env, "rustup").await {
        return Err(MirrorError::BuildEnvironment(
            "`rustup` is not on PATH; install rustup on the build host (docs: corporate-cargo)".to_owned(),
        ));
    }
    let cyclonedx = cargo_cyclonedx(&ctx);
    if cyclonedx.is_some() && !on_path(host_env, "cargo-cyclonedx").await {
        return Err(MirrorError::BuildEnvironment(
            "`cargo-cyclonedx` is not on PATH, and the spec's `sbom:` has no `sbom.command`; add it to the build toolchain"
                .to_owned(),
        ));
    }

    exec(&rustup_install(&ctx), task_dir, "toolchain install").await?;
    let tail = exec(&rustc_version(&ctx), task_dir, "-V").await?;
    let rustc = rustc_line(&tail).ok_or_else(|| {
        MirrorError::ExecutionFailed(vec![format!(
            "`rustc -V` printed no valid version line (must start `rustc `, printable ASCII, at most 200 characters)\n{tail}"
        )])
    })?;
    exec(&cargo_fetch(&ctx), task_dir, "fetch").await?;

    let mut sbom_path = None;
    if let Some(command) = cyclonedx {
        exec(&command, task_dir, "cyclonedx").await?;
        // cargo-cyclonedx writes beside the manifest, wherever it runs.
        let written = source_dir.join(format!("{}.cdx.json", build.crate_name));
        let target = task_dir.join("bundle.cdx.json");
        tokio::fs::rename(&written, &target).await.map_err(|e| {
            MirrorError::ExecutionFailed(vec![format!(
                "`cargo cyclonedx` did not leave {}: {e}",
                written.display()
            )])
        })?;
        sbom_path = Some(target);
    }

    exec(&cargo_install(&ctx), task_dir, "install").await?;
    let content = task_dir.join("content");
    check_bins(&installed_bins(&content.join("bin")).await?, &build.bins, &build.triple)?;
    remove_receipts(&content).await?;
    Ok(BuildOutcome {
        rustc: Some(rustc),
        sbom_path,
    })
}

/// Refuse when an ancestor of the source dir holds a `Cargo.toml` or a
/// `.cargo/config{,.toml}` other than `$CARGO_HOME`'s own (`BuildEnvironment`).
async fn check_ancestors(source_dir: &Path, host_env: &[(OsString, OsString)]) -> Result<(), MirrorError> {
    let cargo_home = get_var(host_env, "CARGO_HOME").map(PathBuf::from).or_else(|| {
        get_var(host_env, "HOME")
            .or_else(|| get_var(host_env, "USERPROFILE"))
            .map(|h| Path::new(h).join(".cargo"))
    });
    for ancestor in source_dir.ancestors().skip(1) {
        let mut candidates = vec![ancestor.join("Cargo.toml")];
        if cargo_home.as_deref() != Some(&ancestor.join(".cargo")) {
            candidates.extend(["config.toml", "config"].map(|n| ancestor.join(".cargo").join(n)));
        }
        for path in candidates {
            let exists = tokio::fs::try_exists(&path)
                .await
                .map_err(|e| MirrorError::BuildEnvironment(format!("cannot check {}: {e}", path.display())))?;
            if exists {
                return Err(MirrorError::BuildEnvironment(format!(
                    "{} sits above the build directory and would change or break the build; use a --work-dir outside any cargo project",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

/// Whether `name` (or `name.exe`) is a file in a `PATH` directory of `env`.
async fn on_path(env: &[(OsString, OsString)], name: &str) -> bool {
    let Some(path) = get_var(env, "PATH") else {
        return false;
    };
    for dir in std::env::split_paths(path) {
        if is_file(&dir.join(name)).await || is_file(&dir.join(format!("{name}.exe"))).await {
            return true;
        }
    }
    false
}

/// The `rustc -V` line in a relayed `rustc| ` tail, when it is a valid one.
fn rustc_line(tail: &str) -> Option<String> {
    tail.lines()
        .filter_map(|line| line.strip_prefix("rustc| "))
        .find(|line| is_valid_rustc_line(line))
        .map(str::to_owned)
}

/// File names in `content/bin/`.
async fn installed_bins(bin_dir: &Path) -> Result<Vec<String>, MirrorError> {
    let fail = |e: std::io::Error| MirrorError::ExecutionFailed(vec![format!("reading {}: {e}", bin_dir.display())]);
    let mut names = Vec::new();
    let mut entries = match tokio::fs::read_dir(bin_dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        Err(e) => return Err(fail(e)),
    };
    while let Some(entry) = entries.next_entry().await.map_err(fail)? {
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    Ok(names)
}

/// Run one child through the shared runner with its output relayed under
/// `<program>| `. Returns the rendered tail; a failure names `step` and carries it.
async fn exec(command: &ChildCommand, cwd: &Path, step: &str) -> Result<String, MirrorError> {
    let relay = Relay {
        tool: command.program,
        tail: Default::default(),
    };
    let result = runner::run_relayed(
        &RunRequest {
            program: command.program,
            args: &command.args,
            current_dir: cwd,
            env: command.env.clone(),
            timeout: command.timeout,
        },
        Some(&relay),
    )
    .await;
    let tail = relay.tail.lock().unwrap_or_else(|e| e.into_inner()).render();
    match result {
        Ok(()) => Ok(tail),
        Err(e) => Err(MirrorError::ExecutionFailed(vec![format!(
            "{} {step}: {e}\n{tail}",
            command.program
        )])),
    }
}

#[cfg(test)]
#[path = "cargo/tests.rs"]
mod tests;
