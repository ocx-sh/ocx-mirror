// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx-mirror package pipeline sign` — sign what the target repository
//! already holds.
//!
//! The one leg of `adr_mirror_signing.md` D2 that cannot ride along with a
//! push: everything published before `sign:` reached the spec carries no
//! signature, and re-pushing to get one would rewrite digests consumers have
//! pinned. This signs the published content in place.
//!
//! Convergent and repeatable — a re-run signs only what is still unsigned, so
//! it is safe on a timer and safe to interrupt. `--force` is the deliberate
//! exception: it signs regardless, which is how a second identity joins an
//! existing signature.
//!
//! `--identity` / `--issuer` narrow what "unsigned" means to *not signed by
//! this signer*, so a subject carrying only somebody else's signature is
//! signed again — the rotation case. Both are exact matches, both must hold on
//! one candidate, and `--force` outranks both.
//!
//! The generated workflow's `backfill` job renders this command (dispatch mode
//! `backfill`); it is also an operator verb, run by hand.
//!
//! A spec with `sbom:` also backfills SBOMs (C-012): per published platform
//! manifest whose referrers hold no SBOM attestation, one is produced upstream
//! first, then from `--sbom-dir`, then minimal, and attested against
//! `repository@digest`. `--tags` narrows both passes. Without `sbom:` nothing
//! below the signature pass runs and the report is byte-identical to before.
//!
//! # Errors
//!
//! - [`MirrorError::SpecNotFound`] / [`MirrorError::SpecInvalid`] from
//!   `load_spec`.
//! - [`MirrorError::SpecUsageError`] (exit 64) when the spec carries no
//!   `sign:` block — there is nothing to sign *with*.
//! - [`MirrorError::SignMaterialMissing`] (exit 78) when a `sign:` ref names
//!   material that cannot be reached.
//! - [`MirrorError::TargetError`] (exit 69) when the target registry's tag
//!   list or a published manifest cannot be read — the backfill must never
//!   read a failed listing as "nothing to sign".
//! - [`MirrorError::SignFailed`] carrying the **worst** classified child exit
//!   among the failed rows (C-069). Every other row is still in the report.

use std::path::{Path, PathBuf};

use ocx_console::{Cell, DataInterface};
use ocx_oci::client::OciTransport;
use ocx_package::publisher::Publisher;

use crate::command::package::options::OutputFormat;
use crate::command::package::sync::list_upstream_versions_in;
use crate::error::MirrorError;
use crate::normalizer;
use crate::pipeline::ocx_cli::sign::resolve_sign_from_env;
use crate::pipeline::registry_copy::is_legal_oci_tag;
use crate::pipeline::sbom::backfill::{
    AttachAttester, SbomBackfillReport, SbomOutcome, SbomSubject, UpstreamSboms, backfill_sboms, list_existing,
    plan_sboms, sbom_subjects,
};
use crate::pipeline::sign_backfill::{
    Backfill, BatchEnvelope, BatchReport, ItemStatus, SignFilter, SkipReason, plan_targets, retain_tags, worst_exit,
};
use crate::pipeline::target_registry;
use crate::resolver;
use crate::resolver::asset_resolution::AssetResolution;
use crate::source::generator::GeneratorEnv;
use crate::spec::{self, MirrorSpec, Source};

/// `ocx-mirror package pipeline sign` subcommand.
#[derive(clap::Parser)]
pub struct Sign {
    /// Path to the mirror spec file
    #[arg(default_value = "./mirror.yml")]
    pub spec: PathBuf,

    /// Report the filter verdict per subject and sign nothing
    #[arg(long)]
    pub dry_run: bool,

    /// Sign every subject regardless of any existing signature
    #[arg(long)]
    pub force: bool,

    /// Count only signatures whose certificate identity is this exact value
    #[arg(long, value_name = "SAN")]
    pub identity: Option<String>,

    /// Count only signatures whose certificate OIDC issuer is this exact value
    #[arg(long, value_name = "URL")]
    pub issuer: Option<String>,

    /// Only these tags, comma separated; every tag the target holds when absent
    #[arg(long, value_delimiter = ',', value_name = "TAG")]
    pub tags: Vec<String>,

    /// SBOMs the backfill `sbom` job wrote, `<tag>/<platform>.cdx.json`
    #[arg(long, value_name = "DIR")]
    pub sbom_dir: Option<PathBuf>,

    /// Output format
    #[arg(long, value_enum, default_value = "plain")]
    pub format: OutputFormat,
}

/// Refuse a `--tags` entry outside the OCI tag grammar: it reaches a registry
/// reference and a directory name.
fn validate_tags(tags: &[String]) -> Result<(), MirrorError> {
    match tags.iter().find(|tag| !is_legal_oci_tag(tag)) {
        Some(tag) => Err(MirrorError::SpecUsageError(format!(
            "--tags: '{tag}' is not a valid OCI tag"
        ))),
        None => Ok(()),
    }
}

impl Sign {
    pub async fn execute(&self, printer: &DataInterface) -> Result<(), MirrorError> {
        validate_tags(&self.tags)?;
        let spec = spec::load_spec(&self.spec).await?;

        // Refused here rather than deep in the resolver so the message names
        // the missing block, not a missing credential: a mirror with no
        // `sign:` has nothing to sign *with*, and defaulting to some ambient
        // provider would publish signatures the spec never asked for.
        let Some(sign_config) = spec.sign.as_ref() else {
            return Err(MirrorError::SpecUsageError(format!(
                "{} carries no `sign:` block, so there is no signing material to back a backfill",
                self.spec.display()
            )));
        };
        // Once per run, before the first child (C-054): a missing variable
        // fails here with one message rather than once per subject.
        let resolved = resolve_sign_from_env(Some(sign_config))?;
        let Some(resolved) = resolved else {
            return Err(MirrorError::SpecUsageError(format!(
                "{} carries no `sign:` block, so there is no signing material to back a backfill",
                self.spec.display()
            )));
        };

        let identifier = ocx_oci::OciIdentifier::from_parts(&spec.target.repository, &spec.target.registry);
        let publisher = Publisher::new(crate::command::package::registry_client()?);

        // Fail-safe, exactly as discover is (issue #157): only an
        // authoritative "repository not found" reads as an empty repository.
        // A transient listing failure that read as "nothing published" would
        // report a green no-op run over a repository full of unsigned content.
        let tags = target_registry::list_target_tags(&publisher, &identifier).await?;
        let tag_refs: Vec<&str> = tags.iter().map(String::as_str).collect();
        let mut published = target_registry::fetch_signing_subjects(&publisher, &identifier, &tag_refs).await?;

        // Before `--tags` narrows `published`: an SBOM's upstream is found by
        // the full version tag, which a request for `1.2` leaves out.
        let sboms = spec.sbom.is_some().then(|| sbom_subjects(&published, &self.tags));
        if spec.sbom.is_none() && self.sbom_dir.is_some() {
            log::warn!(
                "--sbom-dir is ignored: {} carries no `sbom:` block",
                self.spec.display()
            );
        }
        retain_tags(&mut published, &self.tags);

        let (indexes, platforms) = plan_targets(&published);

        // Over the same registry the tag list came from, so discovery
        // inherits the credential ladder and the plain-HTTP policy the copy
        // engine already resolves rather than picking its own.
        let transport = ocx_oci::client::native_transport(
            crate::pipeline::registry_copy::build_destination_client(&spec.target).await?,
            ocx_oci::auth::Auth::new(),
        );

        let report = Backfill {
            target: &spec.target,
            sign: &resolved,
            transport: transport.as_ref(),
            filter: SignFilter {
                force: self.force,
                identity: self.identity.clone(),
                issuer: self.issuer.clone(),
            },
            dry_run: self.dry_run,
            max_retries: spec.concurrency.max_retries,
        }
        .run(&indexes, &platforms)
        .await;

        let sbom_report = match (spec.sbom.as_ref(), sboms) {
            (Some(_), Some(subjects)) => Some(
                self.backfill_sbom_part(&spec, &resolved, transport.as_ref(), &publisher, &identifier, subjects)
                    .await?,
            ),
            _ => None,
        };

        report_backfill(&report, sbom_report.as_ref(), self.format, printer);
        warn_if_cancelled(&report);

        let codes: Vec<i32> = report
            .items
            .iter()
            .filter_map(|item| item.error.as_ref().map(|error| error.exit))
            .chain(sbom_report.iter().flat_map(SbomBackfillReport::failure_codes))
            .collect();
        let worst = worst_exit(&codes);
        if worst == ocx_exit::ExitCode::Success {
            return Ok(());
        }
        let mut summary = report.summary();
        if let Some(sboms) = &sbom_report {
            summary.failed += sboms.failure_codes().len();
            summary.total += sboms.rows.len();
        }
        summary.exit_code = worst as u8;
        Err(MirrorError::SignFailed {
            // The batch's own identity: the repository, and how much of it
            // failed. Never a secret — a resolved ref reaches neither an argv
            // word nor a message (C-054).
            target: format!(
                "{}/{} ({} of {} subjects)",
                spec.target.registry, spec.target.repository, summary.failed, summary.total
            ),
            code: i32::from(summary.exit_code),
        })
    }
}

impl Sign {
    /// List, plan and attest the missing SBOMs.
    ///
    /// The upstream lookup crawls the source, so it runs only when something is
    /// missing: a converged repository costs registry reads and nothing else.
    async fn backfill_sbom_part(
        &self,
        spec: &MirrorSpec,
        resolved: &crate::pipeline::ocx_cli::sign::ResolvedSign,
        transport: &dyn OciTransport,
        publisher: &Publisher,
        identifier: &ocx_oci::OciIdentifier,
        mut subjects: Vec<SbomSubject>,
    ) -> Result<SbomBackfillReport, MirrorError> {
        let Some(config) = spec.sbom.as_ref() else {
            return Ok(SbomBackfillReport::default());
        };
        list_existing(transport, &spec.target, &mut subjects).await?;
        let plan = plan_sboms(&subjects, self.force);
        let upstream = if plan.attest.is_empty() {
            UpstreamSboms::new(&spec.build_timestamp)
        } else {
            upstream_sboms(spec, &self.spec).await?
        };
        let attester = AttachAttester {
            config,
            sign: resolved,
            target: &spec.target,
            publisher,
            identifier,
            sbom_dir: self.sbom_dir.clone(),
        };
        Ok(backfill_sboms(&plan, &upstream, self.dry_run, &attester).await)
    }
}

/// The upstream SBOM of every (published tag, platform) the source still lists,
/// resolved the way `pipeline plan` resolves it (C-003).
///
/// A failed crawl is an error, not an empty map: reading it as "nothing
/// upstream" would attest a generated SBOM where the upstream has one, and a
/// converged run never replaces it. A version no longer listed is simply absent
/// and falls through to the next source; a version whose SBOM reference the
/// resolver refuses is carried as refused and its rows fail. Env sources (`pylock`, `pypi`) have no
/// per-platform asset and resolve nothing here.
async fn upstream_sboms(spec: &MirrorSpec, spec_path: &Path) -> Result<UpstreamSboms, MirrorError> {
    let mut found = UpstreamSboms::new(&spec.build_timestamp);
    if matches!(spec.source, Source::Pylock { .. } | Source::Pypi { .. }) {
        return Ok(found);
    }
    let spec_dir = spec_path.parent().unwrap_or(Path::new("."));
    // The signing job holds the key and the OIDC token; a `generator:` is spec-pointed code.
    let upstream_versions = list_upstream_versions_in(spec, spec_dir, GeneratorEnv::Isolated).await?;
    let build_ts = normalizer::build_timestamp(&spec.build_timestamp);
    let sbom_patterns = spec
        .sbom
        .as_ref()
        .and_then(|sbom| sbom.assets.as_ref())
        .map(|assets| assets.compiled())
        .transpose()
        .map_err(|error| MirrorError::SpecInvalid(vec![error]))?
        .unwrap_or_default();

    for variant in spec.effective_variants() {
        let patterns = variant
            .assets
            .compiled()
            .map_err(|error| MirrorError::SpecInvalid(vec![error]))?;
        for version_info in &upstream_versions {
            let AssetResolution::Resolved(platforms) = resolver::resolve_assets(version_info, &patterns) else {
                continue;
            };
            let Ok(normalized) = normalizer::normalize_version(&version_info.version, &build_ts) else {
                continue;
            };
            let mut platforms: Vec<_> = platforms
                .into_iter()
                .filter(|asset| spec.platform_applies(&version_info.version, &asset.platform.to_string()))
                .collect();
            if let Err(message) = resolver::resolve_sboms(version_info, &mut platforms, &sbom_patterns) {
                // Fails this version only, as in `plan`: its backfill rows fail, not fall through.
                log::error!("[{}] {}", spec.name, MirrorError::SbomAmbiguous(message.clone()));
                found.refuse(tag_of(variant.name.as_deref(), normalized), message);
                continue;
            }
            let tag = tag_of(variant.name.as_deref(), normalized);
            for asset in platforms {
                if let Some(sbom) = asset.sbom {
                    found.insert((tag.clone(), asset.platform.to_string()), sbom);
                }
            }
        }
    }
    Ok(found)
}

fn tag_of(variant: Option<&str>, normalized: String) -> String {
    match variant {
        Some(name) => format!("{name}-{normalized}"),
        None => normalized,
    }
}

/// The `--format json` document: the pinned envelope, plus the two SBOM
/// counters only when the spec has `sbom:` (an absent field, not a zero, so a
/// consumer of the old shape sees no change).
#[derive(serde::Serialize)]
struct SbomAwareEnvelope<'a> {
    #[serde(flatten)]
    base: BatchEnvelope<'a>,
    sboms_attested: usize,
    sboms_present: usize,
}

fn render_json(report: &BatchReport, sboms: Option<&SbomBackfillReport>) -> serde_json::Result<String> {
    match sboms {
        None => serde_json::to_string_pretty(&report.envelope()),
        Some(sboms) => serde_json::to_string_pretty(&SbomAwareEnvelope {
            base: report.envelope(),
            sboms_attested: sboms.attested(),
            sboms_present: sboms.present,
        }),
    }
}

/// One plain line per planned SBOM, and the counters.
fn print_sboms(sboms: &SbomBackfillReport) {
    for row in &sboms.rows {
        let outcome = match &row.outcome {
            SbomOutcome::Attested(source) => format!("attested ({source:?})").to_lowercase(),
            SbomOutcome::WouldAttest => "would attest".to_string(),
            SbomOutcome::Failed { exit } => format!("failed (exit {exit})"),
        };
        println!("sbom {} {} {}: {outcome}", row.tag, row.platform, row.digest);
    }
    let would = sboms
        .rows
        .iter()
        .filter(|row| row.outcome == SbomOutcome::WouldAttest)
        .count();
    println!(
        "{} sboms attested, {} present, {} would attest, {} failed",
        sboms.attested(),
        sboms.present,
        would,
        sboms.failure_codes().len()
    );
}

/// Render the report — a table plus the summary line for
/// [`OutputFormat::Plain`], the pinned envelope for [`OutputFormat::Json`].
///
/// Under `--format json` stdout carries the envelope and nothing else
/// (CLI-02): the per-row narration below is the *other* rendering, not a
/// preamble to this one.
fn report_backfill(
    report: &BatchReport,
    sboms: Option<&SbomBackfillReport>,
    format: OutputFormat,
    printer: &DataInterface,
) {
    match format {
        OutputFormat::Json => match render_json(report, sboms) {
            Ok(json) => println!("{json}"),
            // Said, not swallowed: emitting nothing under `--format json` is
            // indistinguishable to a parser from a run that considered no
            // subjects, and an all-skipped run exits 0 either way.
            Err(error) => log::error!("cannot render the backfill report as JSON: {error}"),
        },
        OutputFormat::Plain => {
            if !report.items.is_empty() {
                let mut tags = Vec::new();
                let mut platforms = Vec::new();
                let mut statuses = Vec::new();
                let mut details = Vec::new();

                for item in &report.items {
                    tags.push(item.tag.clone());
                    // unwrap_or_default: an index row has no platform; the cell is blank.
                    platforms.push(item.platform.clone().unwrap_or_default());
                    statuses.push(status_label(item.status).to_string());
                    details.push(detail(item));
                }

                printer.print_table(
                    &["Tag".into(), "Platform".into(), "Status".into(), "Detail".into()],
                    &[tags, platforms, statuses, details].map(|c| c.into_iter().map(Cell::from).collect::<Vec<_>>()),
                );
                println!("---");
            }

            // Printed even for an empty run: silence is indistinguishable from
            // "did not run" in a CI log, and a repository whose every subject
            // is already signed is the ordinary steady state.
            let summary = report.summary();
            println!(
                "{} total, {} signed, {} skipped, {} failed",
                summary.total, summary.succeeded, summary.skipped, summary.failed
            );
            if let Some(sboms) = sboms {
                print_sboms(sboms);
            }
        }
    }
}

/// Say on stderr that the run was interrupted, and how much it never reached.
///
/// An interrupted pass that hit no failures exits **0** — the pinned table has
/// no cancellation code and PKG-24 forbids inventing one — so `summary.status`
/// is the only place the interruption appears, and a plain-text user never
/// sees it. Without this line the run claims success to everyone not parsing
/// `--format json`.
///
/// `eprintln!` rather than a `log` macro on purpose: this must not be
/// suppressible by `--log-level`, and it must reach the same terminal the
/// operator just pressed Ctrl-C in. It is not part of the `--format json`
/// payload either way — that is stdout, and this is not (CLI-01, CLI-02).
fn warn_if_cancelled(report: &BatchReport) {
    let unattempted = report
        .items
        .iter()
        .filter(|item| item.reason == Some(SkipReason::Cancelled))
        .count();
    if unattempted == 0 {
        return;
    }
    eprintln!(
        "warning: interrupted — {unattempted} of {} subjects were never attempted; \
         re-run to sign them (this pass signed only what it reached)",
        report.items.len()
    );
}

/// The plain-table label — the same spelling `#[serde(rename_all)]` gives it
/// in JSON, so the two renderings cannot drift.
fn status_label(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Succeeded => "succeeded",
        ItemStatus::Failed => "failed",
        ItemStatus::Skipped => "skipped",
    }
}

/// The `Detail` column: why a row was skipped, or what its failure was.
fn detail(item: &crate::pipeline::sign_backfill::ItemReport) -> String {
    if let Some(error) = item.error.as_ref() {
        return format!("exit {}", error.exit);
    }
    match item.reason {
        Some(SkipReason::AlreadySigned) => "already signed".to_string(),
        Some(SkipReason::DryRun) => "would sign".to_string(),
        Some(SkipReason::Cancelled) => "not attempted (interrupted)".to_string(),
        None => item.subject.clone(),
    }
}

#[cfg(test)]
#[path = "sign/tests.rs"]
mod tests;
