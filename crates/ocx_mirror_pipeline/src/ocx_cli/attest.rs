// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The `ocx package attest` argv.
//!
//! Pure, like [`super::sign`]'s builders: the signer's flags come from the
//! [`ResolvedSign`] the run resolved once, so an attestation is signed against
//! the same endpoints and key as every other signature this mirror files. The
//! secrets (`OCX_IDENTITY_TOKEN`, `OCX_KEY_PASSWORD`) never appear here; the
//! spawning caller applies them to the child's environment with
//! [`super::sign::ocx_child_env`].

use std::ffi::OsString;
use std::path::Path;

use super::sign::ResolvedSign;

/// The SBOM predicate formats `ocx package attest --type` takes as aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredicateKind {
    CycloneDx,
    Spdx,
}

impl PredicateKind {
    fn alias(self) -> &'static str {
        match self {
            Self::CycloneDx => "cyclonedx",
            Self::Spdx => "spdx",
        }
    }
}

/// The argv for one `ocx package attest` child.
///
/// `target` is the registry-qualified reference (the shape
/// [`super::sign`]'s single-reference sign takes). `--remote` is kept for the
/// reason `sign` documents: attest what the registry holds now, not a stale
/// local pin.
pub fn attest_args(target: &str, predicate: &Path, kind: PredicateKind, sign: &ResolvedSign) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--format", "json", "--remote", "package", "attest", "--type"]
        .iter()
        .map(OsString::from)
        .collect();
    args.push(kind.alias().into());
    args.push("--predicate".into());
    args.push(predicate.as_os_str().to_owned());
    args.extend(sign.flags().iter().map(OsString::from));
    args.push(target.into());
    args
}

#[cfg(test)]
#[path = "attest/tests.rs"]
mod tests;
