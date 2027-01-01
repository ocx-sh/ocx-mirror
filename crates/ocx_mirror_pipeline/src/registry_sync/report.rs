// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The run report and its two renderings (C-042, and the output half of
//! C-043).
//!
//! Follows the local `OutputFormat` + free `report_*` function convention
//! rather than a `Printable` impl — no `Printable` trait is reachable from this
//! crate, it lives in `ocx_cli`.

use ocx_console::{Cell, DataInterface, human_bytes};
use serde::Serialize;

use super::served_index::ServedIndex;
use crate::options::OutputFormat;

/// What the run did, at per-source and per-package granularity (C-042).
#[derive(Debug, Default, Serialize)]
pub struct RegistrySyncReport {
    pub sources: Vec<SourceReport>,
    pub counters: RunCounters,
    /// Bytes a real run would transfer — `Some` only under `--dry-run`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_bytes: Option<u64>,
    /// The first package failure that carries a slug, as the error itself: the
    /// process exits with its code under fail-fast. Not part of the report.
    #[serde(skip)]
    pub first_package_error: Option<ocx_mirror_error::MirrorError>,
}

/// One source's slice of the run.
#[derive(Debug, Serialize)]
pub struct SourceReport {
    /// The source's `as:` value — its output subtree and `{registry}`
    /// expansion.
    pub as_name: String,
    /// Whether this source's whole pass was skipped by the short-circuit.
    pub short_circuited: bool,
    pub packages: Vec<PackageReport>,
    /// What the upstream check found and what the source now serves.
    #[serde(flatten)]
    pub index: SourceIndexReport,
}

/// One package's outcome.
#[derive(Debug, Serialize)]
pub struct PackageReport {
    /// The catalog key — the logical `<ns>/<pkg>` name.
    pub name: String,
    pub outcome: PackageOutcome,
    /// The failure message for [`PackageOutcome::Failed`], the reason for
    /// [`PackageOutcome::Excluded`], absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Tags the platform subset skipped; omitted at zero, so a run that skips
    /// none serializes as before.
    #[serde(skip_serializing_if = "is_zero")]
    pub tags_skipped: usize,
    /// What the signature sweeps carried for this package (C-064).
    #[serde(flatten)]
    pub signatures: SignatureCounts,
    /// Re-signing and the package's own failure class.
    #[serde(flatten)]
    pub resign: ResignReport,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// A failure's exit code and stable slug, as the report carries them.
///
/// Each failing package records its own; the process exit code is decided
/// separately from `on_error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReportedFailure {
    pub code: u8,
    pub slug: &'static str,
}

impl ReportedFailure {
    /// The code and slug of `error`, when it is one of the outcomes that
    /// carry a slug.
    pub fn of(error: &ocx_mirror_error::MirrorError) -> Option<Self> {
        Some(Self {
            code: error.kind_exit_code() as u8,
            slug: error.slug()?,
        })
    }
}

/// The package-level half of the signing report.
///
/// Both fields are omitted at their default, so a run that re-signs nothing
/// and fails no package on a slugged class serializes exactly as it did before
/// they existed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResignReport {
    /// The package's platform manifests were re-signed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resigned: bool,
    /// This package's own failure code and slug.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ReportedFailure>,
}

/// What the upstream index check found for one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamIndexReport {
    Verified,
    Unsigned,
    UncheckedPresent,
    UncheckedAbsent,
    /// A signature is present and did not verify; a warning where the output
    /// is derived unsigned, a failure otherwise.
    Refuted(ReportedFailure),
    /// The signature could not be fetched.
    Unreachable,
}

impl UpstreamIndexReport {
    fn label(&self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unsigned => "unsigned",
            Self::UncheckedPresent => "unchecked_present",
            Self::UncheckedAbsent => "unchecked_absent",
            Self::Refuted(_) => "refuted",
            Self::Unreachable => "unreachable",
        }
    }
}

impl Serialize for UpstreamIndexReport {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        match self {
            Self::Refuted(failure) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("refuted", failure)?;
                map.end()
            }
            other => serializer.serialize_str(other.label()),
        }
    }
}

/// What a source serves after the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServedIndexReport {
    Verbatim,
    MirrorSigned,
    DerivedUnsigned,
    /// Decided before any write; the served tree is as it was.
    Refused,
    /// Nothing was written (short-circuit, or an incomplete verbatim run).
    Unchanged,
}

impl ServedIndexReport {
    fn label(self) -> &'static str {
        match self {
            Self::Verbatim => "verbatim",
            Self::MirrorSigned => "mirror_signed",
            Self::DerivedUnsigned => "derived_unsigned",
            Self::Refused => "refused",
            Self::Unchanged => "unchanged",
        }
    }
}

impl From<&ServedIndex> for ServedIndexReport {
    fn from(served: &ServedIndex) -> Self {
        match served {
            ServedIndex::MirrorSigned => Self::MirrorSigned,
            ServedIndex::Verbatim => Self::Verbatim,
            ServedIndex::VerbatimIncomplete => Self::Unchanged,
            ServedIndex::DerivedUnsigned | ServedIndex::DerivedUnsignedUnreachable => Self::DerivedUnsigned,
            ServedIndex::Refused(_) => Self::Refused,
        }
    }
}

/// The source-level half of the signing report. A field is omitted until set; a run sets
/// `upstream_index` and `served_index` on every source, so each source's JSON gains both
/// (additive), and `failure` and `failure_detail` appear only for a failed source.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct SourceIndexReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_index: Option<UpstreamIndexReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_index: Option<ServedIndexReport>,
    /// The source failed before or after its copy (a refusal, an incomplete
    /// verbatim run): its own exit code and slug.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ReportedFailure>,
    /// The failure's message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_detail: Option<String>,
    /// What `--adopt-served-index` did; set only by that act.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_index_adoption: Option<ServedIndexAdoption>,
}

/// One source's outcome under `--adopt-served-index`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServedIndexAdoption {
    pub outcome: AdoptionOutcome,
    /// The digest of the served `c/index.json`; absent when nothing is served.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdoptionOutcome {
    /// The digest is now the record.
    Adopted,
    /// `--dry-run`: a real run would record the digest.
    WouldAdopt,
    /// The record already held the digest; nothing was written.
    AlreadyRecognized,
    /// The source serves no tree yet; nothing to adopt.
    NothingServed,
    /// Digests were named and this source serves none of them; not adopted.
    NotNamed,
}

/// The three signature counters C-064 carries into both renderings.
///
/// A struct rather than three fields on [`PackageReport`] so the plain table
/// and the JSON payload cannot drift apart on which three they mean, and
/// `#[serde(flatten)]`ed so the JSON shape stays flat for whatever parses it.
///
/// **Zeros are emitted, never omitted.** "No signatures carried" and "this
/// mirror does not carry signatures" are different facts, and a field that
/// disappears at zero makes them indistinguishable to a script.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SignatureCounts {
    /// Referrer manifests carried across.
    pub referrers_copied: usize,
    /// Cosign tags carried across.
    pub cosign_tags_copied: usize,
    /// Cosign tags the destination already held at a different digest, so
    /// they were skipped rather than overwritten.
    pub cosign_tag_conflicts: usize,
}

/// What happened to one package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageOutcome {
    /// Content transferred and the root written.
    Copied,
    /// Already present at the destination with matching tag→digest pairs.
    Skipped,
    /// An aggregating failure; the run continues under `on_error: continue`.
    Failed,
    /// The `tags:` or `platforms:` subset leaves the package no tag, and the
    /// upstream offers nothing near what the subset names: the operator's
    /// exclusion. Nothing was written for it.
    Excluded,
}

impl PackageOutcome {
    /// The plain-text table label — the same spelling
    /// `#[serde(rename_all = "snake_case")]` gives it in JSON, so the two
    /// renderings agree.
    fn label(self) -> &'static str {
        match self {
            PackageOutcome::Copied => "copied",
            PackageOutcome::Skipped => "skipped",
            PackageOutcome::Failed => "failed",
            PackageOutcome::Excluded => "excluded",
        }
    }
}

/// The run counters the summary line and the JSON report both carry.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RunCounters {
    pub total: usize,
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    /// Packages the subset excluded; omitted at zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub excluded: usize,
}

impl RegistrySyncReport {
    /// The summary line, verbatim shape:
    /// `"N total, M copied, K skipped, J failed"`, with `", E excluded"` appended
    /// only when a subset excluded a package.
    ///
    /// **A no-op run is never silent** — it prints the same line with
    /// `0 copied`, because silence is indistinguishable from "did not run" in
    /// a CI log.
    pub fn summary_line(&self) -> String {
        let RunCounters {
            total,
            copied,
            skipped,
            failed,
            excluded,
        } = self.counters;
        let line = format!("{total} total, {copied} copied, {skipped} skipped, {failed} failed");
        if excluded > 0 {
            format!("{line}, {excluded} excluded")
        } else {
            line
        }
    }

    /// Whether the run must exit non-zero.
    pub fn has_failures(&self) -> bool {
        self.counters.failed > 0 || self.sources.iter().any(|source| source.index.failure.is_some())
    }
}

/// Render the report — a table plus the summary line for
/// [`OutputFormat::Plain`], `serde_json::to_string_pretty` for
/// [`OutputFormat::Json`].
pub fn report_registry_sync(report: &RegistrySyncReport, format: OutputFormat, printer: &DataInterface) {
    match format {
        OutputFormat::Json => match serde_json::to_string_pretty(report) {
            Ok(json) => println!("{json}"),
            // Dropping this silently emits **nothing at all** under
            // `--format json`, and a run whose packages all succeeded then
            // exits 0 — indistinguishable, to whatever parses the output, from
            // a run that produced no packages. Every field here serializes
            // infallibly today; the branch exists so that stops being an
            // unstated assumption the moment one does not.
            Err(error) => tracing::error!("cannot render the run report as JSON: {error}"),
        },
        OutputFormat::Plain => {
            // Per-source granularity the package table below cannot show: a
            // short-circuited source contributes zero package rows by
            // construction (C-039), which would otherwise be indistinguishable
            // from "matched nothing" — state it explicitly instead.
            for source in &report.sources {
                if source.short_circuited {
                    println!("{}: unchanged since the last run — nothing to compare", source.as_name);
                }
                // One line per source with the two index values; every source the
                // sync loop reports sets them, so the guard only spares a hand-built report.
                if source.index.upstream_index.is_some() || source.index.served_index.is_some() {
                    println!(
                        "{}: upstream index {}, served index {}",
                        source.as_name,
                        source
                            .index
                            .upstream_index
                            .as_ref()
                            .map_or("-", UpstreamIndexReport::label),
                        source.index.served_index.map_or("-", ServedIndexReport::label),
                    );
                }
                if let Some(adoption) = &source.index.served_index_adoption {
                    let digest = adoption.digest.as_deref().unwrap_or("-");
                    match adoption.outcome {
                        AdoptionOutcome::Adopted => println!("{}: adopted served index {digest}", source.as_name),
                        AdoptionOutcome::WouldAdopt => {
                            println!("{}: would adopt served index {digest} (dry run)", source.as_name);
                        }
                        AdoptionOutcome::AlreadyRecognized => {
                            println!("{}: served index {digest} is already recognized", source.as_name);
                        }
                        AdoptionOutcome::NothingServed => {
                            println!("{}: nothing served, nothing to adopt", source.as_name)
                        }
                        AdoptionOutcome::NotNamed => println!(
                            "{}: served index {digest} is not one of the named digests; not adopted",
                            source.as_name
                        ),
                    }
                }
                if let (Some(failure), Some(detail)) = (&source.index.failure, &source.index.failure_detail) {
                    println!(
                        "{}: failed ({}, exit {}): {detail}",
                        source.as_name, failure.slug, failure.code
                    );
                }
            }

            let mut sources = Vec::new();
            let mut names = Vec::new();
            let mut outcomes = Vec::new();
            let mut referrers = Vec::new();
            let mut cosign_tags = Vec::new();
            let mut conflicts = Vec::new();
            let mut details = Vec::new();

            for source in &report.sources {
                for package in &source.packages {
                    sources.push(source.as_name.clone());
                    names.push(package.name.clone());
                    outcomes.push(package.outcome.label().to_string());
                    referrers.push(package.signatures.referrers_copied.to_string());
                    cosign_tags.push(package.signatures.cosign_tags_copied.to_string());
                    conflicts.push(package.signatures.cosign_tag_conflicts.to_string());
                    details.push(package.detail.clone().unwrap_or_default());
                }
            }

            // A run that matched nothing — or a fully short-circuited re-run,
            // S-002 — has zero package rows. An empty table (header, no data)
            // reads as broken output, not "nothing changed"; skip it and let
            // the summary line below be the explanation.
            if !names.is_empty() {
                printer.print_table(
                    &[
                        "Source".into(),
                        "Package".into(),
                        "Outcome".into(),
                        "Referrers".into(),
                        "Cosign tags".into(),
                        "Conflicts".into(),
                        "Detail".into(),
                    ],
                    &[sources, names, outcomes, referrers, cosign_tags, conflicts, details]
                        .map(|c| c.into_iter().map(Cell::from).collect::<Vec<_>>()),
                );
                println!("---");
            }

            println!("{}", report.summary_line());

            // C-043's output half. JSON keeps the raw integer via
            // `estimated_bytes`'s own `Serialize` — this plain rendering is
            // the one place `human_bytes` applies.
            if let Some(bytes) = report.estimated_bytes {
                println!("estimated transfer: {}", human_bytes(bytes));
            }
        }
    }
}

#[cfg(test)]
#[path = "report/tests.rs"]
mod tests;
