// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

#![cfg(unix)]

use std::time::{Duration, Instant};

use super::*;

/// A grandchild that left the process group (`setsid`) survives the group kill
/// and keeps the stdout and stderr pipes open. The deadline must still end the
/// run: the relay handles are aborted, so a leftover process cannot hang the job.
#[tokio::test]
async fn a_detached_grandchild_holding_the_pipes_cannot_outlast_the_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let args = vec!["-c".to_owned(), "setsid sleep 20 & exit 0".to_owned()];
    let relay = Relay {
        tool: "test",
        tail: Default::default(),
    };
    let request = RunRequest {
        program: "/bin/sh",
        args: &args,
        current_dir: dir.path(),
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        timeout: Duration::from_secs(1),
    };

    let started = Instant::now();
    let result = run_relayed(&request, Some(&relay)).await;

    assert!(matches!(result, Err(RunError::TimedOut(_))), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "returned after {:?}",
        started.elapsed()
    );
}
