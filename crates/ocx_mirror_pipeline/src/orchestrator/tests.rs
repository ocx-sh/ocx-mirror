// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `orchestrator` test modules, split by concern.
//!
//! Each child reaches the parent module's private items through
//! `use super::super::*;` and the cross-module helpers through
//! `use super::support::*;`. `#[path]` resolves a module's children
//! against the directory holding its own file, so each child names its
//! own path — that keeps the corpus in `tests/` rather than beside the
//! production modules.

#[path = "tests/support.rs"]
mod support;

#[path = "tests/bin_scan.rs"]
mod bin_scan;
#[path = "tests/build.rs"]
mod build;
#[path = "tests/build_files.rs"]
mod build_files;
#[path = "tests/command_build.rs"]
mod command_build;
#[path = "tests/env_refusal.rs"]
mod env_refusal;
#[path = "tests/expected_pins.rs"]
mod expected_pins;
#[path = "tests/libc_lint.rs"]
mod libc_lint;
#[path = "tests/resume_digest.rs"]
mod resume_digest;
#[path = "tests/sbom.rs"]
mod sbom;
#[path = "tests/version_agreement.rs"]
mod version_agreement;
