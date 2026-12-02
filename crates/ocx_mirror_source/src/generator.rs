// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Spawning a spec-declared generator command and collecting its stdout.
//!
//! Lifted out of [`crate::url_index::from_generator`] so a second
//! caller — a `versions:` bound resolved from a vendor pointer — runs the
//! command under exactly the same timeout, kill-on-drop and
//! non-zero-exit / empty-output classification. The only behavioural
//! difference from the original is the `ensure!` below.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;

/// Configuration for an external generator command.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratorConfig {
    /// Command to execute. First element is the executable, rest are arguments.
    /// Must output url_index JSON to stdout.
    pub command: Vec<String>,
    /// Working directory for the command.
    /// Relative paths are resolved from the mirror spec directory.
    /// Default: the spec directory.
    pub working_directory: Option<String>,
    /// Timeout in seconds for the generator command. Default: 60.
    #[serde(default = "default_generator_timeout")]
    pub timeout_seconds: u64,
}

impl GeneratorConfig {
    /// Resolve the working directory for this generator.
    /// Default: spec directory. If `working_directory` is set, resolve relative to spec dir.
    pub fn resolve_working_directory(&self, spec_dir: &Path) -> PathBuf {
        match &self.working_directory {
            Some(wd) => spec_dir.join(wd),
            None => spec_dir.to_path_buf(),
        }
    }
}

fn default_generator_timeout() -> u64 {
    60
}

/// The environment a generator child gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratorEnv {
    /// The parent's whole environment: what `plan` and `sync` have always run it with.
    Inherit,
    /// An allowlist and a scratch home, for a run inside a job that holds
    /// credentials (`pipeline sign`): the generator is code the spec points at,
    /// so no signing key, OIDC request token or `OCX_AUTH_*` may reach it.
    Isolated,
}

/// Variables an [`GeneratorEnv::Isolated`] child keeps from its parent. `HOME`
/// and the `XDG_*` directories are replaced by a scratch directory instead.
const ISOLATED_ALLOWLIST: [&str; 5] = ["PATH", "TMPDIR", "LANG", "LC_ALL", "OCX_HOME"];

/// Run a generator command under its timeout and return its raw stdout.
///
/// Empty output and a non-zero exit are both hard errors: a generator that
/// says nothing is indistinguishable from one that silently failed, and
/// treating either as "no versions" is how a mirror quietly stops mirroring.
pub async fn run(config: &GeneratorConfig, spec_dir: &Path, env: GeneratorEnv) -> anyhow::Result<Vec<u8>> {
    // `command[0]` below is index-safe only because `Source::validate` guards
    // the url_index caller. This helper now has a second caller, so it guards
    // itself rather than inheriting someone else's precondition.
    anyhow::ensure!(!config.command.is_empty(), "generator command is empty");

    let working_dir = config.resolve_working_directory(spec_dir);

    let mut command = tokio::process::Command::new(&config.command[0]);
    command
        .args(&config.command[1..])
        .current_dir(&working_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Held until the child is done: it is the child's `HOME`.
    let _scratch = match env {
        GeneratorEnv::Inherit => None,
        GeneratorEnv::Isolated => Some(isolate(&mut command)?),
    };

    let timeout = Duration::from_secs(config.timeout_seconds);
    let result = tokio::time::timeout(timeout, async {
        let output = command
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("failed to run generator '{}': {e}", config.command[0]))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!(
                "generator '{}' failed (exit {}): {}",
                config.command.join(" "),
                output.status,
                stderr.trim()
            );
        }

        if output.stdout.is_empty() {
            anyhow::bail!("generator '{}' produced no output", config.command.join(" "));
        }

        Ok(output.stdout)
    })
    .await;

    match result {
        Ok(inner) => inner,
        Err(_) => anyhow::bail!(
            "generator '{}' timed out after {}s",
            config.command.join(" "),
            config.timeout_seconds
        ),
    }
}

/// Clear the child's environment down to [`ISOLATED_ALLOWLIST`] plus a fresh
/// scratch `HOME` and `XDG_*`, so a credential file under the real home is out
/// of its reach by name.
fn isolate(command: &mut tokio::process::Command) -> anyhow::Result<tempfile::TempDir> {
    let scratch = tempfile::tempdir()?;
    command.env_clear();
    for name in ISOLATED_ALLOWLIST {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    for (name, directory) in [
        ("HOME", "home"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
    ] {
        let path = scratch.path().join(directory);
        std::fs::create_dir(&path)?;
        command.env(name, path);
    }
    Ok(scratch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn empty_command_is_refused_before_any_spawn() {
        // The one behaviour the lift adds: the url_index caller is guarded by
        // `Source::validate`, the bounds caller is not.
        let config = GeneratorConfig {
            command: Vec::new(),
            working_directory: None,
            timeout_seconds: 10,
        };

        let err = run(&config, Path::new("."), GeneratorEnv::Inherit).await.unwrap_err();
        assert!(err.to_string().contains("generator command is empty"), "got: {err}");
    }

    const PLANTED: [(&str, &str); 3] = [
        ("MIRROR_SIGNING_KEY", "sentinel-not-a-secret"),
        ("OCX_AUTH_x_TOKEN", "sentinel-not-a-secret"),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "sentinel-not-a-secret"),
    ];

    /// What a generator that prints its environment sees, with the secrets planted.
    async fn environment_seen_by_generator(env: GeneratorEnv) -> String {
        let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
        let _restore = ocx_mirror_test_support::EnvRestore::set(&PLANTED.map(|(name, value)| (name, Some(value))));
        let config = GeneratorConfig {
            command: vec!["sh".to_string(), "-c".to_string(), "env".to_string()],
            working_directory: None,
            timeout_seconds: 10,
        };
        String::from_utf8(run(&config, Path::new("."), env).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn an_isolated_generator_sees_none_of_the_credentials_of_its_parent() {
        let seen = environment_seen_by_generator(GeneratorEnv::Isolated).await;
        for (name, _) in PLANTED {
            assert!(!seen.contains(name), "{name} reached the generator:\n{seen}");
        }
        assert!(!seen.contains("sentinel-not-a-secret"), "{seen}");
        assert!(seen.lines().any(|line| line.starts_with("PATH=")), "{seen}");
        let real_home = std::env::var("HOME").unwrap_or_default();
        for name in ["HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
            let line = seen.lines().find(|line| line.starts_with(&format!("{name}="))).unwrap();
            assert_ne!(line, format!("{name}={real_home}"), "{seen}");
        }
    }

    #[tokio::test]
    async fn an_inheriting_generator_still_sees_the_whole_environment() {
        let seen = environment_seen_by_generator(GeneratorEnv::Inherit).await;
        for (name, value) in PLANTED {
            assert!(
                seen.lines().any(|line| line == format!("{name}={value}")),
                "{name}:\n{seen}"
            );
        }
    }
}
