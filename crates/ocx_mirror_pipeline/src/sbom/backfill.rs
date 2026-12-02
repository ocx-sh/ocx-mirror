// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Backfilling an SBOM for what is already published, on top of
//! [`super::attach`].
//!
//! The decisions are pure and sit apart from the registry and the `ocx`
//! child: [`sbom_subjects`] and [`plan_sboms`] pick what is missing,
//! [`backfill_sboms`] drives an injected [`SbomAttester`] over the plan.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use ocx_mirror_error::MirrorError;
use ocx_mirror_source::url_index::SbomRef;
use ocx_mirror_spec::{BuildTimestampFormat, SbomConfig, Target};
use ocx_oci::client::OciTransport;
use ocx_oci::referrer::media_types::ANNOTATION_BUNDLE_PREDICATE_TYPE;
use ocx_oci::{Descriptor, Digest, OciIdentifier, Platform, native};
use ocx_package::publisher::Publisher;
use ocx_package::version::Version;

use super::attach::{AttachRequest, SbomSource, attest_prepared, build_timestamp_of, dependencies_of, prepare_sbom};
use super::dependencies::OcxDependency;
use crate::ocx_cli::sign::ResolvedSign;
use crate::sign_backfill::PublishedTag;
use crate::target_registry::fetch_published_record;

/// `predicateType` of a CycloneDX attestation.
pub const CYCLONEDX_PREDICATE: &str = "https://cyclonedx.org/bom";
/// `predicateType` of an SPDX attestation.
pub const SPDX_PREDICATE: &str = "https://spdx.dev/Document";

/// The upstream SBOMs discovery resolved, keyed by (published tag, platform),
/// and the versions whose SBOM reference it refused, keyed by published tag.
///
/// Both maps share one key rule, set by `build_timestamp`: under `none` the key
/// is the exact tag; under a stamp every published build part is the mirror's
/// own push time, which discovery (run now) cannot reproduce, so the key drops it.
#[derive(Debug)]
pub struct UpstreamSboms {
    stamped: bool,
    found: HashMap<(String, String), SbomRef>,
    /// The resolver's refusal message: such a version attests nothing, as in `plan`.
    refused: HashMap<String, String>,
    /// (tag, platform) keys two different upstream documents landed on: attesting
    /// either could be the wrong one, so these rows fail like a refusal.
    conflicted: HashSet<(String, String)>,
}

impl UpstreamSboms {
    pub fn new(build_timestamp: &BuildTimestampFormat) -> Self {
        Self {
            stamped: *build_timestamp != BuildTimestampFormat::None,
            found: HashMap::new(),
            refused: HashMap::new(),
            conflicted: HashSet::new(),
        }
    }

    /// `tag` is any spelling of the version; under a stamp its build part is ignored.
    pub fn insert(&mut self, (tag, platform): (String, String), sbom: SbomRef) {
        let key = (self.key_of(&tag), platform);
        match self.found.get(&key) {
            Some(existing) if *existing != sbom => {
                self.conflicted.insert(key);
            }
            _ => {
                self.found.insert(key, sbom);
            }
        }
    }

    pub fn refuse(&mut self, tag: String, message: String) {
        self.refused.insert(self.key_of(&tag), message);
    }

    /// A tag the version parser cannot read is its own key.
    fn key_of(&self, tag: &str) -> String {
        if !self.stamped {
            return tag.to_string();
        }
        Version::parse(tag).map_or_else(|| tag.to_string(), |v| ocx_mirror_spec::strip_build(&v).to_string())
    }
}

/// One published platform manifest an SBOM can be attested to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomSubject {
    /// Every tag whose index holds this manifest: the upstream lookup tries each.
    pub tags: Vec<String>,
    /// The subset the operator asked for (all of them without `--tags`).
    pub scoped_tags: Vec<String>,
    pub platform: Platform,
    pub digest: Digest,
    /// `predicateType` of every attestation the registry lists for the subject.
    pub predicate_types: Vec<String>,
}

impl SbomSubject {
    /// Whether an SBOM attestation is already attached.
    pub fn has_sbom(&self) -> bool {
        self.predicate_types
            .iter()
            .any(|kind| kind == CYCLONEDX_PREDICATE || kind == SPDX_PREDICATE)
    }

    /// The in-scope tag naming this subject's files and its version: the most
    /// specific one that parses as a version, since the cascade tags (`1`,
    /// `1.2`) say less than the full version tag.
    pub fn dir_tag(&self) -> &str {
        // shortcut: dots stand in for specificity; a variant tag like `slim-3.13`
        // ranks by its own dots, which only matters between tags of one digest.
        self.scoped_tags
            .iter()
            .max_by_key(|tag| (Version::parse(tag).is_some(), tag.matches('.').count()))
            .map_or("", String::as_str)
    }
}

/// The platform manifests under the in-scope tags (every tag when `wanted` is
/// empty), one subject per manifest digest. A bare manifest has no platform and
/// is not a subject.
pub fn sbom_subjects(published: &[PublishedTag], wanted: &[String]) -> Vec<SbomSubject> {
    let in_scope = |tag: &str| wanted.is_empty() || wanted.iter().any(|wanted| wanted == tag);
    let mut by_digest: BTreeMap<Digest, SbomSubject> = BTreeMap::new();
    for entry in published {
        for (platform, child) in &entry.children {
            let subject = by_digest.entry(child.clone()).or_insert_with(|| SbomSubject {
                tags: Vec::new(),
                scoped_tags: Vec::new(),
                platform: platform.clone(),
                digest: child.clone(),
                predicate_types: Vec::new(),
            });
            subject.tags.push(entry.tag.clone());
            if in_scope(&entry.tag) {
                subject.scoped_tags.push(entry.tag.clone());
            }
        }
    }
    let mut subjects: Vec<SbomSubject> = by_digest
        .into_values()
        .filter(|subject| !subject.scoped_tags.is_empty())
        .collect();
    for subject in &mut subjects {
        for tags in [&mut subject.tags, &mut subject.scoped_tags] {
            tags.sort();
            tags.dedup();
        }
    }
    subjects.sort_by(|left, right| {
        left.dir_tag()
            .cmp(right.dir_tag())
            .then_with(|| left.platform.to_string().cmp(&right.platform.to_string()))
    });
    subjects
}

/// The `predicateType` annotation of each referrer descriptor.
///
/// Read off the listing, not the bundle: like the signature listing this is a
/// presence check that verifies nothing, and a forged annotation can only make
/// the backfill skip a subject it could not have trusted anyway.
pub fn predicate_types_of(descriptors: &[Descriptor]) -> Vec<String> {
    descriptors
        .iter()
        .filter_map(|descriptor| descriptor.annotations.as_ref()?.get(ANNOTATION_BUNDLE_PREDICATE_TYPE))
        .cloned()
        .collect()
}

/// Fill [`SbomSubject::predicate_types`] from the registry.
///
/// # Errors
///
/// [`MirrorError::TargetError`] when a listing fails: "could not look" must
/// never read as "no SBOM", or a transient error would attest a second one.
pub async fn list_existing(
    transport: &dyn OciTransport,
    target: &Target,
    subjects: &mut [SbomSubject],
) -> Result<(), MirrorError> {
    for subject in subjects {
        let image = native::Reference::with_digest(
            target.registry.clone(),
            target.repository.clone(),
            subject.digest.to_string(),
        );
        // The same referrers listing the signature backfill reads, unfiltered
        // by artifact type: a signed attestation wears the signature one.
        let listing = transport
            .list_referrers_with_fallback(&image, &subject.digest, None)
            .await
            .map_err(|error| {
                MirrorError::TargetError(format!("cannot list attestations for {}: {error}", subject.digest))
            })?;
        subject.predicate_types = predicate_types_of(&listing.descriptors);
    }
    Ok(())
}

/// What [`plan_sboms`] decided.
#[derive(Debug)]
pub struct SbomPlan<'a> {
    pub attest: Vec<&'a SbomSubject>,
    /// Subjects that already carried an SBOM when listed.
    pub present: usize,
}

/// The subjects to attest: those without an SBOM, or all of them with `force`.
pub fn plan_sboms(subjects: &[SbomSubject], force: bool) -> SbomPlan<'_> {
    SbomPlan {
        attest: subjects.iter().filter(|subject| force || !subject.has_sbom()).collect(),
        present: subjects.iter().filter(|subject| subject.has_sbom()).count(),
    }
}

/// The upstream SBOM of a subject: the first of its tags discovery resolved one for.
pub fn upstream_for(subject: &SbomSubject, upstream: &UpstreamSboms) -> Option<SbomRef> {
    let platform = subject.platform.to_string();
    subject
        .tags
        .iter()
        .find_map(|tag| upstream.found.get(&(upstream.key_of(tag), platform.clone())))
        .cloned()
}

/// The resolver's refusal of the subject's version, or the ambiguity of its
/// upstream document, if discovery found either. The message names no URL.
fn refusal_for(subject: &SbomSubject, upstream: &UpstreamSboms) -> Option<MirrorError> {
    let platform = subject.platform.to_string();
    subject.tags.iter().find_map(|tag| {
        let key = upstream.key_of(tag);
        if let Some(message) = upstream.refused.get(&key) {
            return Some(MirrorError::SbomAmbiguous(message.clone()));
        }
        upstream.conflicted.contains(&(key, platform.clone())).then(|| {
            MirrorError::SbomAmbiguous("the upstream lists different SBOM documents for this version".to_string())
        })
    })
}

/// One attestation to make.
#[derive(Debug)]
pub struct AttestJob<'a> {
    pub subject: &'a SbomSubject,
    pub upstream: Option<SbomRef>,
}

/// Produces the SBOM of a job and attests it. Injected so the plan is testable
/// without a registry or an `ocx` child.
pub trait SbomAttester {
    fn attest(&self, job: &AttestJob<'_>) -> impl Future<Output = Result<SbomSource, MirrorError>>;
}

/// What happened to one planned subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SbomOutcome {
    Attested(SbomSource),
    /// `--dry-run`: nothing was produced or attested.
    WouldAttest,
    Failed {
        exit: i32,
    },
}

/// One planned subject and its outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomRow {
    pub tag: String,
    pub platform: String,
    pub digest: String,
    pub outcome: SbomOutcome,
}

/// What a backfill run found, for the `pipeline sign` report.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SbomBackfillReport {
    /// Subjects that already carried an SBOM when listed.
    pub present: usize,
    pub rows: Vec<SbomRow>,
}

impl SbomBackfillReport {
    pub fn attested(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| matches!(row.outcome, SbomOutcome::Attested(_)))
            .count()
    }

    /// The child exit codes of the failed rows.
    pub fn failure_codes(&self) -> Vec<i32> {
        self.rows
            .iter()
            .filter_map(|row| match row.outcome {
                SbomOutcome::Failed { exit } => Some(exit),
                _ => None,
            })
            .collect()
    }
}

/// Attest an SBOM for every planned subject, continuing past a failure.
///
/// Sequential, like the signature pass: every attestation writes a referrer to
/// one repository. With `dry_run` the attester is never called.
pub async fn backfill_sboms<A: SbomAttester>(
    plan: &SbomPlan<'_>,
    upstream: &UpstreamSboms,
    dry_run: bool,
    attester: &A,
) -> SbomBackfillReport {
    let mut report = SbomBackfillReport {
        present: plan.present,
        rows: Vec::new(),
    };
    for subject in &plan.attest {
        let result = if let Some(refusal) = refusal_for(subject, upstream) {
            // Never falls back to a generated document: the upstream has one we refuse.
            Some(Err(refusal))
        } else if dry_run {
            None
        } else {
            let job = AttestJob {
                subject,
                upstream: upstream_for(subject, upstream),
            };
            Some(attester.attest(&job).await)
        };
        let outcome = match result {
            None => SbomOutcome::WouldAttest,
            Some(Ok(source)) => SbomOutcome::Attested(source),
            Some(Err(error)) => {
                log::warn!("[sbom] {} {}: {error}", subject.dir_tag(), subject.platform);
                SbomOutcome::Failed {
                    exit: match error {
                        MirrorError::SignFailed { code, .. } => code,
                        other => i32::from(other.kind_exit_code() as u8),
                    },
                }
            }
        };
        report.rows.push(SbomRow {
            tag: subject.dir_tag().to_string(),
            platform: subject.platform.to_string(),
            digest: subject.digest.to_string(),
            outcome,
        });
    }
    report
}

/// The production attester: [`super::attach`]'s source order, then `ocx
/// package attest` against `repository@digest`.
pub struct AttachAttester<'a> {
    pub config: &'a SbomConfig,
    pub sign: &'a ResolvedSign,
    pub target: &'a Target,
    pub publisher: &'a Publisher,
    pub identifier: &'a OciIdentifier,
    pub sbom_dir: Option<PathBuf>,
}

impl SbomAttester for AttachAttester<'_> {
    async fn attest(&self, job: &AttestJob<'_>) -> Result<SbomSource, MirrorError> {
        let target_ref = format!("{}@{}", self.target.reference(), job.subject.digest);
        let platform = job.subject.platform.to_string();
        // The package's own record, read as push read the compiled sidecar:
        // the same `dependencies_of`, the same timestamp annotation.
        let record = fetch_published_record(
            self.publisher,
            self.identifier,
            &format!("{} {}", job.subject.dir_tag(), job.subject.platform),
            &job.subject.digest,
        )
        .await?;
        let request = attach_request(
            self.config,
            self.sign,
            &target_ref,
            &platform,
            job,
            self.sbom_dir.clone(),
            Recorded {
                dependencies: dependencies_of(&record.metadata),
                build_timestamp: build_timestamp_of(&record.annotations),
            },
        );
        let prepared = prepare_sbom(&request)
            .await?
            .ok_or_else(|| MirrorError::SbomInvalid("sbom: the spec carries no sbom block".into()))?;
        attest_prepared(&request, &prepared).await?;
        Ok(prepared.source)
    }
}

/// What the published manifest records for its SBOM.
#[derive(Debug, Default)]
pub struct Recorded {
    pub dependencies: Vec<OcxDependency>,
    /// The push's `image.created` annotation; `None` stamps the current time.
    pub build_timestamp: Option<String>,
}

/// The request `prepare_sbom` and `attest_prepared` take for one job.
///
/// `target_ref` is `registry/repository@digest`, never a tag: a tag moved since
/// the listing would attach the SBOM to another manifest (W-5). Without OCX
/// dependencies and timestamp are the published manifest's own record.
pub fn attach_request<'a>(
    config: &'a SbomConfig,
    sign: &'a ResolvedSign,
    target_ref: &'a str,
    platform: &'a str,
    job: &'a AttestJob<'a>,
    sbom_dir: Option<PathBuf>,
    recorded: Recorded,
) -> AttachRequest<'a> {
    let mut request = AttachRequest::new(Some(config), Some(sign), target_ref, job.subject.dir_tag(), platform);
    request.sbom_dir = sbom_dir;
    request.sbom = job.upstream.clone();
    request.dependencies = recorded.dependencies;
    request.build_timestamp = recorded.build_timestamp;
    request.manifest_digest = Some(target_ref.rsplit_once('@').map_or(target_ref, |(_, digest)| digest));
    request
}

#[cfg(test)]
#[path = "backfill/tests.rs"]
mod tests;
