// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Runs one spec-declared child process under a deadline.
//!
//! The child gets exactly the environment it is handed, no stdin, and its own
//! process group, so a timeout, a normal exit or SIGINT/SIGTERM of the mirror
//! kills everything the child left behind (Unix only: elsewhere only the
//! direct child is killed). Its stdout goes to the mirror's
//! stderr (the report owns stdout); the tail of its stderr is kept for the
//! failure message.

use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt};

use super::relay::{TailBuffer, prefix_line};

/// Where a child's output goes in relay mode: both streams, line by line,
/// filtered and prefixed `<tool>| ` onto the mirror's stderr, the last lines
/// also pushed into `tail` for the caller's failure message.
#[derive(Debug, Clone)]
pub struct Relay {
    pub tool: &'static str,
    pub tail: Arc<Mutex<TailBuffer>>,
}

/// One child process to run.
#[derive(Debug, Clone)]
pub struct RunRequest<'a> {
    pub program: &'a str,
    pub args: &'a [String],
    pub current_dir: &'a Path,
    /// The complete environment: the child's own is cleared first.
    pub env: Vec<(OsString, OsString)>,
    /// One deadline covers the exit and the stderr drain.
    pub timeout: Duration,
}

/// Why a child run did not succeed.
#[derive(Debug)]
pub enum RunError {
    Spawn {
        program: String,
        source: std::io::Error,
    },
    Wait(std::io::Error),
    TimedOut(Duration),
    /// Non-zero exit; `tail` is the one-line stderr tail, empty when there was none.
    Exited {
        status: String,
        tail: String,
    },
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn { program, source } => write!(f, "could not start {program}: {source}"),
            Self::Wait(source) => write!(f, "could not wait for the command: {source}"),
            Self::TimedOut(timeout) => write!(f, "timed out after {} s", timeout.as_secs()),
            Self::Exited { status, tail } if tail.is_empty() => write!(f, "exited with status {status}"),
            Self::Exited { status, tail } => write!(f, "exited with status {status}; stderr ends: {tail}"),
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } | Self::Wait(source) => Some(source),
            Self::TimedOut(_) | Self::Exited { .. } => None,
        }
    }
}

/// Run the child to a zero exit.
///
/// # Errors
///
/// [`RunError`] naming which of: spawn failure, wait failure, timeout (process
/// group killed; a stderr still open at the deadline counts), non-zero exit.
pub async fn run(request: &RunRequest<'_>) -> Result<(), RunError> {
    run_relayed(request, None).await
}

/// [`run`] with the child's stdout and stderr relayed through `relay` (the
/// build steps), instead of stdout inherited and a stderr byte tail kept.
///
/// # Errors
///
/// As [`run`]; the tail of a failed child is in `relay.tail`, not the error.
pub async fn run_relayed(request: &RunRequest<'_>, relay: Option<&Relay>) -> Result<(), RunError> {
    let program = request.program;
    let mut command = tokio::process::Command::new(program);
    command
        .args(request.args)
        .current_dir(request.current_dir)
        .env_clear()
        .envs(request.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        // The report owns stdout; the command's own stdout stays visible on stderr.
        .stdout(if relay.is_some() {
            Stdio::piped()
        } else {
            Stdio::from(std::io::stderr())
        })
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    // Before the spawn: a signal that lands between the spawn and the registration
    // below would otherwise take the default action, killing the mirror with the
    // signal (no 130/143) and leaving the command's group running.
    install_signal_listener();
    let mut child = command.spawn().map_err(|source| RunError::Spawn {
        program: program.to_string(),
        source,
    })?;
    let pid = child.id();
    let _registered = Registration::new(pid);
    let mut stdout_drain = None;
    let mut stderr = match relay {
        None => child.stderr.take().map(|pipe| tokio::spawn(stderr_tail(pipe))),
        Some(relay) => {
            stdout_drain = child
                .stdout
                .take()
                .map(|pipe| tokio::spawn(relay_lines(pipe, relay.clone())));
            child
                .stderr
                .take()
                .map(|pipe| tokio::spawn(relay_lines(pipe, relay.clone())))
        }
    };

    // One deadline covers the exit and the stderr drain: a background process
    // that outlives the command holds the pipe open, which would otherwise
    // hang the job. A drain that times out after a clean exit is a timeout
    // failure, because a leftover process is exactly what the group kill below
    // exists for and its output cannot be trusted.
    let outcome = tokio::time::timeout(request.timeout, async {
        let status = child.wait().await;
        if let Some(task) = stdout_drain.as_mut() {
            let _ = task.await;
        }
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
        Ok((status, tail)) => (status.map_err(RunError::Wait)?, tail),
        Err(_) => {
            // Best effort: the group kill already took the child, this reaps it.
            let _ = child.kill().await;
            for task in [stdout_drain, stderr].into_iter().flatten() {
                task.abort();
            }
            return Err(RunError::TimedOut(request.timeout));
        }
    };
    if status.success() {
        return Ok(());
    }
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
    Err(RunError::Exited { status, tail })
}

/// Bytes of the child's stderr kept for the failure message.
const STDERR_TAIL_BYTES: usize = 4096;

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

/// Longest relayed line; a longer one is split.
const LINE_CAP: u64 = 64 * 1024;

/// Relay `pipe` to EOF: each line sanitised and prefixed onto stderr and into
/// the shared tail. Returns an empty string (the tail lives in `relay`).
async fn relay_lines<R: tokio::io::AsyncRead + Unpin>(pipe: R, relay: Relay) -> String {
    let mut reader = tokio::io::BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let read = (&mut reader).take(LINE_CAP).read_until(b'\n', &mut buf).await;
        if !matches!(read, Ok(n) if n > 0) {
            break;
        }
        if buf.last() == Some(&b'\n') {
            buf.pop();
        }
        let line = prefix_line(relay.tool, &buf);
        eprintln!("{line}");
        relay.tail.lock().unwrap_or_else(|e| e.into_inner()).push(line);
    }
    String::new()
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
            // The listener replaced the default signal action, so the exit status
            // the default action would have given has to be produced here.
            std::process::exit(code);
        });
    });
}

#[cfg(not(unix))]
fn install_signal_listener() {}

#[cfg(test)]
mod tests;
