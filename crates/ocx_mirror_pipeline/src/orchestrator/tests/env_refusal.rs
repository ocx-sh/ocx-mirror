// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! A prepare run whose `OCX_OFFLINE` or `OCX_FROZEN` holds a value `ocx` itself
//! refuses fails with the configuration-error exit code, naming the variable.

use super::super::*;
use super::support::*;

/// Both keys, each driven alone: neither falls back to "unset" and neither
/// surfaces as the generic failed-run code.
#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_offline_or_frozen_value_fails_the_run_with_the_config_exit_code() {
    ocx_mirror_test_support::install_crypto_provider();
    let (offline_key, frozen_key) = (ocx_env::OCX_OFFLINE.name, ocx_env::OCX_FROZEN.name);
    let state_key = ocx_env::__OCX_ENV_STATE.name;

    let spec_dir = spec_dir_declaring("");
    let work_dir = tempfile::tempdir().expect("temp work dir");
    let task = offline_task(spec_dir.path(), BinScanMode::Off, false);
    let dir = task_dir(work_dir.path(), &task.normalized_version, &task.platform);
    std::fs::create_dir_all(&dir).expect("task dir");
    staged_asset(&dir.join(&task.asset_name)).await;
    let script = fake_ocx_create(&dir).display().to_string();

    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    for (offline, frozen, key) in [(Some("maybe"), None, offline_key), (None, Some("maybe"), frozen_key)] {
        let _env = ocx_mirror_test_support::EnvRestore::set(&[
            ("OCX_BINARY_PIN", Some(script.as_str())),
            (offline_key, offline),
            (frozen_key, frozen),
            (state_key, None),
        ]);
        let error = prepare_version(
            std::slice::from_ref(&task),
            work_dir.path(),
            &reqwest::Client::new(),
            &ConcurrencyParams {
                max_downloads: 1,
                max_bundles: 1,
                compression_threads: 1,
            },
            std::sync::Arc::new(HostBuilds::default()),
        )
        .await
        .expect_err("an invalid boolean fails the run");

        assert_eq!(
            error.kind_exit_code(),
            ocx_exit::ExitCode::ConfigError,
            "{key}: {error}"
        );
        assert!(error.to_string().contains(key), "{error} must name {key}");
    }
}
