// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! SBOM production for `sbom:` mirrors: fetch or generate one CycloneDX or SPDX
//! document per (version, platform), then attest it with the `sign:` signer.
//!
//! `upstream` fetches the upstream's own document, `command` runs `sbom.command`,
//! `minimal` generates one, `dependencies` adds the OCX dependency components,
//! `attach` attests at push and `backfill` attests what is already published. A
//! spec without `sbom:` reaches none of them: the one call site,
//! [`attach::attach_sbom`], answers "no SBOM" first.

pub mod attach;
pub mod backfill;
pub mod command;
pub mod dependencies;
pub mod minimal;
pub mod upstream;

/// The two SBOM formats the mirror attests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbomFormat {
    CycloneDx,
    Spdx,
}

/// A validated SBOM document: the bytes exactly as they will be attested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomDocument {
    pub format: SbomFormat,
    pub bytes: Vec<u8>,
}
