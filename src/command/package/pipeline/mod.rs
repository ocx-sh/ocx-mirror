// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx-mirror package pipeline` subcommand group.
//!
//! Eleven subcommands implement the pre-publish multi-runner test pipeline:
//!
//! | Subcommand | GHA job | Purpose |
//! |---|---|---|
//! | `generate ci` | (local) | Render workflow + support scripts |
//! | `plan` | `discover` | Compute versions needing work |
//! | `prepare` | `prepare` | Download, verify, bundle one version |
//! | `push` | `push` | Aggregate JUNIT results, publish passing (V, P) pairs |
//! | `notify` | `notify` | Post Discord webhook summary |
//! | `describe` | `describe` | Publish catalog metadata (README + logo) to the registry |
//! | `announce` | `announce` | Announce every tag the registry holds into the index (dispatch, or on a timer via `announce.schedule`) |
//! | `patch` | (none) | Republish published metadata against the existing layers (CLI-only) |
//! | `cascade` | `cascade` | Repair broken rolling aliases and announce what moved (dispatch, or on a timer via `cascade.schedule`) |
//! | `sign` | (none) | Sign every published subject the target repository holds unsigned (CLI-only) |
//! | `sbom` | `sbom` | Run the spec's `sbom.command` over prepared or pulled packages |

pub mod announce;
pub mod cascade;
pub mod describe;
pub mod generate;
pub mod notify;
pub mod patch;
pub mod plan;
pub mod prepare;
pub mod push;
pub mod sbom;
pub mod sign;

use ocx_console::DataInterface;

use crate::error::MirrorError;

/// Dispatcher for `ocx-mirror package pipeline <subcommand>`.
#[derive(clap::Subcommand)]
pub enum PipelineCommand {
    /// Generate CI workflow files from a mirror spec.
    #[command(subcommand)]
    Generate(generate::GenerateCommand),

    /// Compute which versions need work (side-effect-free, used by GHA `discover` job).
    Plan(plan::PlanCmd),

    /// Download, verify, and bundle one version across all declared platforms.
    Prepare(prepare::Prepare),

    /// Aggregate JUNIT results and publish passing platform packages.
    Push(push::Push),

    /// Post a Discord webhook notification from `run-summary.json`.
    Notify(notify::Notify),

    /// Publish catalog metadata (README + logo) to the registry.
    Describe(describe::Describe),

    /// Announce every tag the registry currently holds into the index.
    Announce(announce::Announce),

    /// Republish the metadata of already-published versions, reusing their
    /// layers.
    Patch(patch::Patch),

    /// Repair the target repository's rolling-tag cascade.
    Cascade(cascade::Cascade),

    /// Sign every published subject that does not already carry a signature.
    Sign(sign::Sign),

    /// Run the spec's `sbom.command` and write one CycloneDX document per
    /// (version, platform).
    Sbom(sbom::Sbom),
}

impl PipelineCommand {
    pub fn apply_format(&mut self, global: crate::pipeline::options::OutputFormat) {
        use crate::pipeline::options::OutputFormat;
        match self {
            // `plan` has a default of its own (JSON under GitHub Actions), so
            // an explicit root `--format plain` also switches that off.
            Self::Plan(cmd) => {
                cmd.format = match (cmd.format, global) {
                    (Some(OutputFormat::Json), _) | (_, OutputFormat::Json) => Some(OutputFormat::Json),
                    (_, OutputFormat::Plain) => Some(cmd.format.unwrap_or(OutputFormat::Plain)),
                };
            }
            Self::Sign(cmd) => cmd.format = crate::command::with_global(cmd.format, global),
            // `generate ci --format` is parsed but read by nothing.
            Self::Generate(_)
            | Self::Prepare(_)
            | Self::Push(_)
            | Self::Notify(_)
            | Self::Describe(_)
            | Self::Announce(_)
            | Self::Patch(_)
            | Self::Cascade(_)
            | Self::Sbom(_) => {}
        }
    }

    pub async fn execute(&self, printer: &DataInterface) -> Result<(), MirrorError> {
        match self {
            Self::Generate(cmd) => match cmd {
                generate::GenerateCommand::Ci(ci) => ci.execute(printer).await,
            },
            Self::Plan(cmd) => cmd.execute(printer).await,
            Self::Prepare(cmd) => cmd.execute(printer).await,
            Self::Push(cmd) => cmd.execute(printer).await,
            Self::Notify(cmd) => cmd.execute(printer).await,
            Self::Describe(cmd) => cmd.execute(printer).await,
            Self::Announce(cmd) => cmd.execute(printer).await,
            Self::Patch(cmd) => cmd.execute(printer).await,
            Self::Cascade(cmd) => cmd.execute(printer).await,
            Self::Sign(cmd) => cmd.execute(printer).await,
            Self::Sbom(cmd) => cmd.execute(printer).await,
        }
    }
}
