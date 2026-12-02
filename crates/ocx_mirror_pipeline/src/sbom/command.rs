// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The `sbom.command` runner contract.
//!
//! The child runs with a cleared environment: [`ENV_ALLOWLIST`] when set, the
//! four home variables of [`SbomCommandContext::scratch_env`] pointing under
//! a per-command scratch directory, plus the six `OCX_MIRROR_SBOM_*`
//! variables of [`SbomCommandContext::env`]; [`command_environment`] is the
//! one function that decides this.
//!
//! That is an environment filter, not a sandbox. A process of the same user
//! can read the parent's `/proc/<pid>/environ` and any file under the real
//! home by absolute path, so in a local `package sync` the command runs with
//! the operator's trust. In CI the isolation is the job boundary: the `sbom`
//! job holds no credential at all.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::SbomConfig;
use ocx_oci::Platform;
use tokio::io::AsyncReadExt;

use crate::sbom::SbomFormat;
use crate::sbom::upstream::{MAX_SBOM_BYTES, validate_document};

/// Absolute path of the extracted package content (read only).
pub const ENV_CONTENT: &str = "OCX_MIRROR_SBOM_CONTENT";
/// Absolute path the command writes one CycloneDX JSON document to; the mirror
/// publishes it to its final location after validating it.
pub const ENV_OUTPUT: &str = "OCX_MIRROR_SBOM_OUTPUT";
/// Target repository, e.g. `ghcr.io/ocx-sh/e2e-mirror/tool`.
pub const ENV_PACKAGE: &str = "OCX_MIRROR_SBOM_PACKAGE";
/// The version being mirrored.
pub const ENV_VERSION: &str = "OCX_MIRROR_SBOM_VERSION";
/// The platform in canonical grammar, e.g. `linux/amd64`.
pub const ENV_PLATFORM: &str = "OCX_MIRROR_SBOM_PLATFORM";
/// PyPI sources only: absolute path of the resolved `pylock.toml`.
pub const ENV_LOCK: &str = "OCX_MIRROR_SBOM_LOCK";

/// The only variables of the mirror's own environment the child inherits.
///
/// `HOME` and the `XDG_*` directories are not here: the child gets fresh ones
/// under [`SbomCommandContext::scratch`], so a credential file in the parent's
/// home is out of its reach.
pub const ENV_ALLOWLIST: [&str; 5] = ["PATH", "TMPDIR", "LANG", "LC_ALL", "OCX_HOME"];

/// The values of the six variables for one (version, platform).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomCommandContext {
    pub content: PathBuf,
    pub output: PathBuf,
    pub package: String,
    pub version: String,
    pub platform: String,
    /// `Some` for PyPI sources only.
    pub lock: Option<PathBuf>,
    /// A directory the runner creates for this command alone; the child's
    /// `HOME` and `XDG_*` directories live under it.
    pub scratch: PathBuf,
}

impl SbomCommandContext {
    /// Where the child writes its document: a private file under
    /// [`Self::scratch`]. The runner publishes it to [`Self::output`] only
    /// after it validates, so a failed run leaves nothing at the output path.
    fn staging(&self) -> PathBuf {
        self.scratch.join("output.cdx.json")
    }

    /// This context with every path made absolute against the current
    /// directory. The child runs in [`Self::content`], so a relative path
    /// handed to it would resolve against a different directory than the one
    /// the caller meant.
    fn absolute(&self) -> std::io::Result<Self> {
        let mut context = self.clone();
        context.content = std::path::absolute(&self.content)?;
        context.output = std::path::absolute(&self.output)?;
        context.scratch = std::path::absolute(&self.scratch)?;
        context.lock = self.lock.as_deref().map(std::path::absolute).transpose()?;
        Ok(context)
    }

    /// The home variables the child gets in place of the parent's: `HOME` and
    /// the three `XDG_*` directories, each a fresh directory under
    /// [`Self::scratch`].
    pub fn scratch_env(&self) -> Vec<(&'static str, OsString)> {
        [
            ("HOME", "home"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
        ]
        .map(|(name, directory)| (name, self.scratch.join(directory).into_os_string()))
        .into()
    }

    /// The variables the child gets besides the allowlist; `ENV_LOCK` only
    /// when there is a lock.
    pub fn env(&self) -> Vec<(&'static str, OsString)> {
        let mut vars = vec![
            (ENV_CONTENT, self.content.clone().into_os_string()),
            (ENV_OUTPUT, self.staging().into_os_string()),
            (ENV_PACKAGE, OsString::from(&self.package)),
            (ENV_VERSION, OsString::from(&self.version)),
            (ENV_PLATFORM, OsString::from(&self.platform)),
        ];
        if let Some(lock) = &self.lock {
            vars.push((ENV_LOCK, lock.clone().into_os_string()));
        }
        vars
    }
}

/// The complete environment of the command child: the allowlisted variables of
/// `parent`, the scratch home variables and the variables of `context`,
/// nothing else.
///
/// The runner calls `env_clear()` on the child and then sets exactly this
/// list, so a variable absent here never reaches the command.
pub fn command_environment(
    parent: impl IntoIterator<Item = (OsString, OsString)>,
    context: &SbomCommandContext,
) -> Vec<(OsString, OsString)> {
    let mut vars: Vec<(OsString, OsString)> = parent
        .into_iter()
        .filter(|(name, _)| ENV_ALLOWLIST.iter().any(|allowed| name == allowed))
        .collect();
    vars.extend(
        context
            .scratch_env()
            .into_iter()
            .chain(context.env())
            .map(|(name, value)| (OsString::from(name), value)),
    );
    vars
}

/// The directory (and file stem) name of a platform: its canonical string with
/// `/` as `-`, e.g. `linux-amd64`, `linux-arm64-v8`, `linux-amd64+libc.musl`.
pub fn platform_dir_name(platform: &Platform) -> String {
    platform.to_string().replace('/', "-")
}

/// The platform a [`platform_dir_name`] names, or `None` for any other string.
///
/// Directory names read back from disk are untrusted: the name must survive a
/// parse and render back to itself, so no spelling but the canonical one passes.
pub fn parse_platform_dir_name(name: &str) -> Option<Platform> {
    let (head, features) = name
        .split_once('+')
        .map_or((name, None), |(head, rest)| (head, Some(rest)));
    let canonical = match features {
        Some(features) => format!("{}+{features}", head.replace('-', "/")),
        None => head.replace('-', "/"),
    };
    let platform: Platform = canonical.parse().ok()?;
    (platform_dir_name(&platform) == name).then_some(platform)
}

/// Where the document of one (version, platform) lives under an SBOM root:
/// `<version>/<platform>.cdx.json`. The `sbom` job writes it and the push job
/// reads it through this one function.
///
/// `None` when the version cannot be one path component: the build separator
/// `+` becomes `_` (as in an OCI tag), and what remains must be a legal tag,
/// so `..` and `/` never reach the file system.
pub fn sbom_relative_path(version: &str, platform: &Platform) -> Option<PathBuf> {
    let version = version.replace('+', "_");
    crate::registry_copy::is_legal_oci_tag(&version)
        .then(|| PathBuf::from(version).join(format!("{}.cdx.json", platform_dir_name(platform))))
}

/// Bytes of the child's stderr kept for the failure message.
const STDERR_TAIL_BYTES: usize = 4096;

/// Run `spec.command` once for `context` and return the path of the
/// validated CycloneDX document it wrote (`context.output`).
///
/// The child gets [`command_environment`] and nothing else, no stdin, and its
/// own process group so a timeout kills the generator's children too. The
/// command writes to a private staging file; only a document that validates is
/// published to `context.output`, so a failed run leaves nothing there. A file
/// already at the output path is removed first.
///
/// # Errors
///
/// [`MirrorError::SbomCommandFailed`] (exit 65) naming which of: non-zero
/// exit, timeout (process group killed; a stderr still open at the deadline
/// counts), no file, invalid CycloneDX 1.5-1.7.
/// Never a fall-through to the minimal generator.
pub async fn run_sbom_command(spec: &SbomConfig, context: &SbomCommandContext) -> Result<PathBuf, MirrorError> {
    run_with_parent_env(spec, context, std::env::vars_os().collect::<Vec<_>>()).await
}

/// [`run_sbom_command`] with the parent environment injected, so tests never
/// touch the process environment.
pub(crate) async fn run_with_parent_env(
    spec: &SbomConfig,
    context: &SbomCommandContext,
    parent: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<PathBuf, MirrorError> {
    let context = &context
        .absolute()
        .map_err(|error| failed(format!("could not resolve the command's paths: {error}")))?;
    let Some((program, args)) = spec.command.as_deref().and_then(<[String]>::split_first) else {
        return Err(failed("the spec names no command".to_string()));
    };
    prepare(context)
        .await
        .map_err(|error| failed(format!("could not prepare the run: {error}")))?;

    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(&context.content)
        .env_clear()
        .envs(command_environment(parent, context))
        .stdin(Stdio::null())
        // The report owns stdout; the command's own stdout stays visible on stderr.
        .stdout(Stdio::from(std::io::stderr()))
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| failed(format!("could not start {program}: {error}")))?;
    let pid = child.id();
    let _registered = Registration::new(pid);
    let mut stderr = child.stderr.take().map(|pipe| tokio::spawn(stderr_tail(pipe)));

    // One deadline covers the exit and the stderr drain: a background process
    // that outlives the command holds the pipe open, which would otherwise
    // hang the job. A drain that times out after a clean exit is a timeout
    // failure, because a leftover process is exactly what the group kill below
    // exists for and its output cannot be trusted.
    let deadline = Duration::from_secs(spec.timeout_seconds);
    let outcome = tokio::time::timeout(deadline, async {
        let status = child.wait().await;
        let tail = match stderr.as_mut() {
            Some(task) => task.await.unwrap_or_default(),
            None => String::new(),
        };
        (status, tail)
    })
    .await;
    // Every exit ends the group, so nothing the command left behind survives
    // to touch the output after the check below; "no such process" is ignored.
    kill_group(pid).await;
    drop(_registered);
    let (status, tail) = match outcome {
        Ok((status, tail)) => (
            status.map_err(|error| failed(format!("could not wait for the command: {error}")))?,
            tail,
        ),
        Err(_) => {
            // Best effort: the group kill already took the child, this reaps it.
            let _ = child.kill().await;
            if let Some(task) = stderr {
                task.abort();
            }
            return Err(failed(format!("timed out after {} s", spec.timeout_seconds)));
        }
    };
    if !status.success() {
        let status = status
            .code()
            .map_or_else(|| status.to_string(), |code| code.to_string());
        // One line, so a caller that keeps a message's first line still keeps
        // the decisive end of the tail.
        let tail = tail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(failed(if tail.is_empty() {
            format!("exited with status {status}")
        } else {
            format!("exited with status {status}; stderr ends: {tail}")
        }));
    }
    let bytes = read_document(&context.staging()).await?;
    publish(&context.output, &bytes)
        .await
        .map_err(|error| failed(format!("could not write {}: {error}", context.output.display())))?;
    Ok(context.output.clone())
}

fn failed(message: String) -> MirrorError {
    MirrorError::SbomCommandFailed(message)
}

/// Scratch home directories, the output's parent, and no stale output or
/// staging file. An error names the path that failed.
async fn prepare(context: &SbomCommandContext) -> Result<(), String> {
    let at = |path: &Path| {
        let path = path.to_path_buf();
        move |error: std::io::Error| format!("{}: {error}", path.display())
    };
    for (_, directory) in context.scratch_env() {
        let directory = PathBuf::from(directory);
        tokio::fs::create_dir_all(&directory).await.map_err(at(&directory))?;
    }
    if let Some(parent) = context.output.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(at(parent))?;
    }
    for stale in [context.staging(), context.output.clone()] {
        match tokio::fs::remove_file(&stale).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(at(&stale)(error)),
            _ => {}
        }
    }
    Ok(())
}

/// Write `bytes` to `path` through a temp file in the same directory and a
/// rename, so the path never holds a partial document.
async fn publish(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
    let result = async {
        tokio::fs::write(&temp, bytes).await?;
        tokio::fs::rename(&temp, path).await
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temp).await;
    }
    result
}

/// The last [`STDERR_TAIL_BYTES`] of the stream, lossily decoded; reads to EOF.
async fn stderr_tail(mut pipe: tokio::process::ChildStderr) -> String {
    let mut tail: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(read) = pipe.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        tail.extend_from_slice(&chunk[..read]);
        if tail.len() > STDERR_TAIL_BYTES {
            tail.drain(..tail.len() - STDERR_TAIL_BYTES);
        }
    }
    String::from_utf8_lossy(&tail).into_owned()
}

/// SIGKILL the child's whole process group. The `kill` utility is used
/// because the crate has no libc binding; `kill_on_drop` and `child.kill()`
/// still cover the direct child if it is missing.
async fn kill_group(pid: Option<u32>) {
    let _ = tokio::task::spawn_blocking(move || kill_group_now(pid)).await;
}

fn kill_group_now(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", "--"])
            .arg(format!("-{pid}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// Process groups of the commands running right now.
static RUNNING: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// A command's process group, listed in [`RUNNING`] while the guard lives.
struct Registration(Option<u32>);

impl Registration {
    fn new(pid: Option<u32>) -> Self {
        if let Some(pid) = pid {
            install_signal_listener();
            RUNNING.lock().unwrap_or_else(|e| e.into_inner()).push(pid);
        }
        Self(pid)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            RUNNING.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| *p != pid);
        }
    }
}

/// On the first command of the process: one listener task that, on SIGINT or
/// SIGTERM, kills every command in [`RUNNING`] and exits with the status the
/// signal's default action would have given (130, 143).
///
/// Registering a handler replaces the default action for the rest of the
/// process, so the task is also what keeps the mirror killable by those
/// signals once the commands are done. `pipeline sign`'s own SIGINT handling
/// (`sign_backfill`) never shares a process with this: neither `package sync`
/// nor `pipeline sbom` runs a signing backfill.
#[cfg(unix)]
fn install_signal_listener() {
    use tokio::signal::unix::{SignalKind, signal};
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let (Ok(mut interrupt), Ok(mut terminate)) = (signal(SignalKind::interrupt()), signal(SignalKind::terminate()))
        else {
            return;
        };
        tokio::spawn(async move {
            let code = tokio::select! {
                _ = interrupt.recv() => 130,
                _ = terminate.recv() => 143,
            };
            let running = std::mem::take(&mut *RUNNING.lock().unwrap_or_else(|e| e.into_inner()));
            for pid in running {
                kill_group_now(Some(pid));
            }
            std::process::exit(code);
        });
    });
}

#[cfg(not(unix))]
fn install_signal_listener() {}

/// Read the output without following a link, capped while reading, and check
/// it is CycloneDX 1.5-1.7.
async fn read_document(path: &Path) -> Result<Vec<u8>, MirrorError> {
    let before = match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(failed(format!(
                "wrote no document; write it to the file named by {ENV_OUTPUT} (stdout is not read)"
            )));
        }
        Err(error) => return Err(failed(format!("could not inspect the output: {error}"))),
    };
    read_checked(path, before).await
}

async fn read_checked(path: &Path, before: std::fs::Metadata) -> Result<Vec<u8>, MirrorError> {
    let not_cyclonedx =
        |reason: String| failed(format!("wrote a document that is not CycloneDX 1.5–1.7 JSON: {reason}"));
    if !before.is_file() {
        return Err(not_cyclonedx(
            "the output is not a regular file (a link or a directory)".to_string(),
        ));
    }
    // `open_regular` opens with `O_NONBLOCK`, so a FIFO swapped in after the
    // check above cannot hang the open.
    let owned = path.to_path_buf();
    let opened = tokio::task::spawn_blocking(move || ocx_util::fs::open_regular(&owned))
        .await
        .map_err(|error| failed(format!("could not open the output: {error}")))?;
    let Some((file, opened)) = opened.map_err(|error| failed(format!("could not open the output: {error}")))? else {
        return Err(not_cyclonedx("the output is not a regular file".to_string()));
    };
    // A swap between the check and the open is caught by comparing identity.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
            return Err(not_cyclonedx("the output changed while it was opened".to_string()));
        }
    }
    #[cfg(not(unix))]
    let _ = opened;
    let mut bytes = Vec::new();
    tokio::fs::File::from_std(file)
        .take(MAX_SBOM_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| failed(format!("could not read the output: {error}")))?;
    if bytes.len() > MAX_SBOM_BYTES {
        return Err(not_cyclonedx(format!("too large (over {MAX_SBOM_BYTES} bytes)")));
    }
    // The push path's validator, so a document the runner accepts is one push accepts;
    // it also accepts SPDX, which a generator command may not emit.
    let document = validate_document(bytes, "the command output").map_err(|error| not_cyclonedx(error.to_string()))?;
    if document.format != SbomFormat::CycloneDx {
        return Err(not_cyclonedx("the document is not CycloneDX".to_string()));
    }
    Ok(document.bytes)
}

#[cfg(test)]
#[path = "command/tests.rs"]
mod tests;
