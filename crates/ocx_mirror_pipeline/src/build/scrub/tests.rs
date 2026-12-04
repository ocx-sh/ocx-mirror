// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The shared child-environment scrub (`adr_build_legs.md`, "Shared parts of C5";
//! design § 6). Values are dummies.

use super::*;

fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

fn names(env: &[(OsString, OsString)]) -> BTreeSet<String> {
    env.iter().map(|(k, _)| k.to_string_lossy().into_owned()).collect()
}

fn none() -> BTreeSet<String> {
    BTreeSet::new()
}

fn base() -> Vec<(OsString, OsString)> {
    env(&[
        ("GH_TOKEN", "dummy"),
        ("GITHUB_ENV", "dummy"),
        ("CI_REPOSITORY_URL", "dummy"),
        ("COSIGN_KEY", "dummy"),
        ("MY_SECRET", "dummy"),
        ("DB_PASSWORD", "dummy"),
        ("OCX_AUTH_X_TOKEN", "dummy"),
        ("SIGN_K", "dummy"),
        ("CARGO_REGISTRIES_X_TOKEN", "dummy"),
        ("CARGO_REGISTRIES_X_CREDENTIAL_PROVIDER", "dummy"),
        ("CARGO_REGISTRY_TOKEN", "dummy"),
        ("PATH", "/bin"),
    ])
}

#[test]
fn strict_removes_every_credential_including_registry_token() {
    let sign: BTreeSet<String> = ["SIGN_K".to_owned()].into();
    let out = names(&scrub_env(base(), &sign, ScrubProfile::Strict));
    assert_eq!(out, ["PATH".to_owned()].into());
}

#[test]
fn fetch_keeps_only_cargo_registry_credentials() {
    let sign: BTreeSet<String> = ["SIGN_K".to_owned()].into();
    let out = names(&scrub_env(base(), &sign, ScrubProfile::CargoFetch));
    let want: BTreeSet<String> = [
        "PATH",
        "CARGO_REGISTRIES_X_TOKEN",
        "CARGO_REGISTRIES_X_CREDENTIAL_PROVIDER",
    ]
    .map(String::from)
    .into();
    assert_eq!(out, want);
}

#[test]
fn fetch_exception_does_not_cover_a_sign_named_registry_token() {
    let sign: BTreeSet<String> = ["CARGO_REGISTRIES_X_TOKEN".to_owned()].into();
    let out = names(&scrub_env(
        env(&[("CARGO_REGISTRIES_X_TOKEN", "dummy"), ("PATH", "/bin")]),
        &sign,
        ScrubProfile::CargoFetch,
    ));
    assert_eq!(out, ["PATH".to_owned()].into());
}

#[test]
fn every_ocx_credential_key_and_auth_env_target_is_removed() {
    let mut pairs: Vec<(String, String)> = ocx_env::credential_keys()
        .map(|k| (k.to_owned(), "dummy".to_owned()))
        .collect();
    assert!(!pairs.is_empty());
    pairs.push(("OCX_AUTH_Y_TOKEN".into(), "env://REAL_CRED".into()));
    pairs.push(("REAL_CRED".into(), "dummy".into()));
    pairs.push(("KEEP".into(), "1".into()));
    let input: Vec<(OsString, OsString)> = pairs.into_iter().map(|(k, v)| (k.into(), v.into())).collect();
    for profile in [ScrubProfile::Strict, ScrubProfile::CargoFetch] {
        let out = names(&scrub_env(input.clone(), &none(), profile));
        assert_eq!(out, ["KEEP".to_owned()].into(), "{profile:?}");
    }
}

#[test]
fn auth_file_reference_target_is_not_an_env_name() {
    let out = names(&scrub_env(
        env(&[("OCX_AUTH_Z_TOKEN", "file:///x"), ("x", "1")]),
        &none(),
        ScrubProfile::Strict,
    ));
    assert_eq!(out, ["x".to_owned()].into());
}

#[test]
fn cross_build_variables_survive_every_profile() {
    let keep = [
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER",
        "CC_aarch64_unknown_linux_gnu",
        "AR_aarch64_unknown_linux_gnu",
        "CC",
        "CFLAGS",
    ];
    let input = env(&keep.map(|k| (k, "v")));
    for profile in [ScrubProfile::Strict, ScrubProfile::CargoFetch] {
        let out = names(&scrub_env(input.clone(), &none(), profile));
        assert_eq!(out, keep.map(String::from).into(), "{profile:?}");
    }
}

#[test]
fn command_build_profile_has_no_fetch_exception() {
    // A command build always scrubs with `Strict`: the registry token goes too.
    let out = scrub_env(
        env(&[("CARGO_REGISTRIES_X_TOKEN", "dummy")]),
        &none(),
        ScrubProfile::Strict,
    );
    assert!(out.is_empty());
}

#[test]
fn name_match_ignores_case() {
    let out = scrub_env(env(&[("gh_token", "dummy")]), &none(), ScrubProfile::Strict);
    assert!(out.is_empty());
}

#[test]
fn common_credential_names_and_suffixes_are_removed_in_every_profile() {
    let secrets = [
        "AWS_SECRET_ACCESS_KEY",
        "DOCKER_AUTH_CONFIG",
        "NETRC",
        "STRIPE_API_KEY",
        "DB_PASSWD",
        "GCP_CREDENTIALS",
    ];
    let mut input = env(&secrets.map(|k| (k, "dummy")));
    input.extend(env(&[("PATH", "/bin")]));
    for profile in [ScrubProfile::Strict, ScrubProfile::CargoFetch] {
        let out = names(&scrub_env(input.clone(), &none(), profile));
        assert_eq!(out, ["PATH".to_owned()].into(), "{profile:?}");
    }
}
