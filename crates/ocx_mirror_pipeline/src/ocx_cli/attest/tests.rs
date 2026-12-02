// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `attest_args`: the `ocx package attest` argv for both predicate kinds and
//! both signing modes, and the absence of any secret from it.

use std::collections::BTreeMap;
use std::ffi::OsString;

use ocx_mirror_spec::{KeyConfig, KeyFullConfig, KeylessConfig, Ref, SignConfig};

use super::*;
use crate::ocx_cli::sign::resolve_sign;

const TOKEN: &str = "tok-SECRET-1234";
const PASSPHRASE: &str = "pass-SECRET-5678";

fn resolved(config: &SignConfig) -> ResolvedSign {
    let env: BTreeMap<&str, &str> = [("TOK", TOKEN), ("PASS", PASSPHRASE), ("MIRROR_KEY", "key-pem")].into();
    resolve_sign(config, &|name| env.get(name).map(OsString::from), &|_| {
        Err(std::io::Error::other("no files"))
    })
    .expect("fixture resolves")
}

fn keyless() -> ResolvedSign {
    resolved(&SignConfig {
        keyless: Some(KeylessConfig {
            fulcio: None,
            rekor: None,
            identity_token: Some(Ref::Env("TOK".into())),
        }),
        key: None,
    })
}

fn key() -> ResolvedSign {
    resolved(&SignConfig {
        keyless: None,
        key: Some(KeyConfig::Full(KeyFullConfig {
            reference: Ref::Env("MIRROR_KEY".into()),
            passphrase: Some(Ref::Env("PASS".into())),
            rekor: None,
        })),
    })
}

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

const HEAD: [&str; 6] = ["--format", "json", "--remote", "package", "attest", "--type"];

#[test]
fn keyless_argv_for_cyclonedx() {
    let args = strings(&attest_args(
        "ghcr.io/o/r:1",
        Path::new("/tmp/sbom.json"),
        PredicateKind::CycloneDx,
        &keyless(),
    ));
    let mut want: Vec<&str> = HEAD.to_vec();
    want.extend([
        "cyclonedx",
        "--predicate",
        "/tmp/sbom.json",
        "--fulcio-url",
        "https://fulcio.sigstore.dev",
        "--rekor-url",
        "https://rekor.sigstore.dev",
        "ghcr.io/o/r:1",
    ]);
    assert_eq!(args, want);
}

#[test]
fn keyless_argv_for_spdx_differs_only_in_the_type() {
    let cyclone = strings(&attest_args("t", Path::new("p"), PredicateKind::CycloneDx, &keyless()));
    let spdx = strings(&attest_args("t", Path::new("p"), PredicateKind::Spdx, &keyless()));
    assert_eq!(spdx[6], "spdx");
    assert_eq!(cyclone[..6], spdx[..6]);
    assert_eq!(cyclone[7..], spdx[7..]);
}

#[test]
fn key_argv_for_both_kinds_carries_key_and_no_rekor_upload() {
    for (kind, alias) in [(PredicateKind::CycloneDx, "cyclonedx"), (PredicateKind::Spdx, "spdx")] {
        let args = strings(&attest_args("ghcr.io/o/r:1", Path::new("/p.json"), kind, &key()));
        let mut want: Vec<&str> = HEAD.to_vec();
        want.extend([
            alias,
            "--predicate",
            "/p.json",
            "--key",
            "env://MIRROR_KEY",
            "--no-rekor-upload",
            "ghcr.io/o/r:1",
        ]);
        assert_eq!(args, want);
    }
}

#[test]
fn no_secret_value_appears_in_any_argv() {
    for sign in [keyless(), key()] {
        for kind in [PredicateKind::CycloneDx, PredicateKind::Spdx] {
            let joined = strings(&attest_args("ghcr.io/o/r:1", Path::new("/p.json"), kind, &sign)).join(" ");
            assert!(!joined.contains(TOKEN), "identity token leaked into argv");
            assert!(!joined.contains(PASSPHRASE), "key passphrase leaked into argv");
        }
    }
}
