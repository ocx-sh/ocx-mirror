// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx-mirror package pipeline push` — aggregate JUNIT results, apply go/no-go logic,
//! call `ocx package push --cascade --format json` for passing `(V, P)` pairs,
//! and emit `run-summary.json`.

mod alias;
mod build_record;
mod bundles;
mod gating;
mod verdict;

// Glob, as in the ci renderer: the `#[path]` test modules reach this one
// through `use super::super::*;`, so a glob keeps each child's surface
// visible to them without naming items push.rs does not itself call.
use alias::*;
use build_record::{RecordCheck, run_annotations, verify_build_record};
use bundles::*;
use gating::*;
use verdict::*;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use ocx_console::DataInterface;
use ocx_package::publisher::Publisher;
use ocx_package::version::Version;

use crate::error::MirrorError;
use crate::filter::pep440_sort_key;
use crate::pipeline::ocx_cli::announce::{
    ANNOUNCE_TIMEOUT, TagSource, announce_credential_present, invoke_announce, missing_credential_hint,
};
// The `#[path]` test modules reach this through the glob; production code
// names the variable only through `missing_credential_hint`.
use super::plan::{PlanAssetEntry, PlanReport, check_plan_for_consumer};
#[cfg(test)]
use crate::pipeline::ocx_cli::announce::ENV_ANNOUNCE_TOKEN;
use crate::pipeline::ocx_cli::create::compiled_sidecar_path;
use crate::pipeline::ocx_cli::push::{PushReport, append_sbom_args, build_push_args, push_with_retry};
use crate::pipeline::ocx_cli::resolve_ocx_binary;
use crate::pipeline::ocx_cli::sign::{ResolvedSign, resolve_sign_from_env, sweep_index_tags};
use crate::pipeline::python_prepare::EnvManifest;
use crate::pipeline::python_push;
use crate::pipeline::sbom::attach::{
    AttachRequest, SbomSource, StagedSbom, build_timestamp_of, dependencies_from_file, prepare_sbom, read_asset_sha256,
};
use crate::pipeline::sbom::minimal::MinimalAsset;
use crate::run_summary::{
    AnnounceOutcome, LayerReuse, PlatformFailure, RunSummary, TestFailure, VersionStatus, VersionSummary,
};
use crate::spec::{self, AnnounceConfig, MirrorSpec};

/// `ocx-mirror package pipeline push` subcommand.
///
/// Single serial push driver. Sole writer of cascade tags in the pipeline.
///
/// Exit 0 even when some versions fail — the summary records per-version
/// outcomes. Exit 69 on registry unreachability mid-push. Exit 74 on I/O
/// failure reading JUNIT/bundles or writing the summary.
#[derive(clap::Parser)]
pub struct Push {
    /// Path to the mirror spec file.
    #[arg(long, default_value = "./mirror.yml")]
    pub spec: PathBuf,

    /// Directory containing `bundle-{V}-{platform_slug}.tar.xz` files
    /// (downloaded GHA artifacts).
    #[arg(long, required = true)]
    pub bundles_dir: PathBuf,

    /// Directory containing `junit-{V}-{platform_slug}-{container_id}.xml` files
    /// (test results from the `test` matrix).
    #[arg(long, required = true)]
    pub junit_dir: PathBuf,

    /// Path to write the `run-summary.json` output file.
    #[arg(long, required = true)]
    pub write_summary: PathBuf,

    /// Directory of the `sbom` job's documents, one CycloneDX file per
    /// version and platform (`<DIR>/<version>/<os>-<arch>.cdx.json`).
    ///
    /// Read only for a spec with `sbom.command`, as untrusted input: one path
    /// per pushed platform, never a symlink or a non-regular file, at most
    /// 15 MiB, CycloneDX only. A missing file fails that platform with exit 65.
    #[arg(long, value_name = "DIR")]
    pub sbom_dir: Option<PathBuf>,

    /// Path to the `plan.json` the run resolved, naming each platform's upstream
    /// SBOM and downloaded asset. Required for a spec with `sbom:`.
    #[arg(long, value_name = "FILE")]
    pub plan: Option<PathBuf>,

    /// Lowercase hex sha256 of the `--plan` file's bytes; a mismatch exits 65
    /// before anything is pushed. Pins the plan the build legs ran against.
    #[arg(long, value_name = "HEX", requires = "plan")]
    pub plan_sha256: Option<String>,
}

/// Per-`(V, P)` go/no-go decision after evaluating JUNIT files.
#[derive(Debug)]
enum VpDecision {
    /// All containers green for all declared tests.
    Green,
    /// At least one container failed or had a missing JUNIT.
    Red {
        platform_failure: PlatformFailure,
        test_failures: Vec<TestFailure>,
    },
}

impl Push {
    pub async fn execute(&self, _printer: &DataInterface) -> Result<(), MirrorError> {
        // ── Load spec ────────────────────────────────────────────────────────
        let spec = spec::load_spec(&self.spec).await?;

        // Once per run, before the first push (C-054). A `sign:` naming an
        // unset variable or an unreadable file fails the whole run here, with
        // one message naming the field — rather than after N versions have
        // published and advanced their tags unsigned (S-051).
        let sign = resolve_sign_from_env(spec.sign.as_ref())?;

        // Env sources (pylock/pypi) take a parallel env-push path: env
        // packages (wheel layers + composed metadata) instead of the
        // archive/binary bundle. Mirrors `prepare.rs`'s `is_env()` dispatch —
        // prepare writes env-manifest.json (never bundle-*.tar.xz) for both,
        // so the archive loop below would silently find nothing.
        if spec.source.is_env() {
            return self.execute_pylock_push(&spec, sign.as_ref()).await;
        }

        // The plan names each platform's upstream SBOM and asset; without it a
        // spec with `sbom:` would silently fall back to the minimal generator
        // for a version that has an upstream document.
        let is_build = spec.build_kind().is_some();
        let plan = match &self.plan {
            Some(path) => {
                let plan = read_plan(path, self.plan_sha256.as_deref()).await?;
                check_plan_for_consumer(&plan, &spec)?;
                Some(plan)
            }
            None if is_build => {
                return Err(MirrorError::SpecUsageError(
                    "a build spec needs --plan plan.json: push publishes only the planned versions and platforms"
                        .into(),
                ));
            }
            None if spec.sbom.is_some() => {
                return Err(MirrorError::SpecUsageError(
                    "the spec has sbom:, so push needs --plan plan.json to find each platform's upstream SBOM".into(),
                ));
            }
            None => None,
        };

        // GHA workflow stamps the push job's html_url here so the Discord
        // embed can link push-tier successes + failures back to push logs.
        // Test-tier failures keep linking to their matrix-leg URL parsed out
        // of the JUnit `ci.job.url` property.
        let push_job_url = std::env::var("OCX_MIRROR_JOB_URL")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        // ── Enumerate declared (version, platform) pairs from the bundles dir ──
        // Bundle files are named: `bundle-{V}-{platform_slug}.tar.xz`
        let mut bundle_map = if plan.is_some() {
            // With a plan, completeness is judged against it: an absent dir is
            // zero bundles (no leg produced one), not an I/O error.
            enumerate_bundles_if_present(&self.bundles_dir).await?
        } else {
            enumerate_bundles(&self.bundles_dir).await?
        };
        if let (true, Some(plan)) = (is_build, plan.as_ref()) {
            for ignored in apply_plan_to_bundles(plan, &mut bundle_map) {
                log::warn!("[{}] Ignoring bundle {ignored}: not in the plan", spec.name);
            }
        }

        if bundle_map.is_empty() {
            log::info!("[{}] No bundles found in {}", spec.name, self.bundles_dir.display());
        }

        // ── Sort versions oldest-first (semver) ──────────────────────────────
        let mut versions: Vec<String> = bundle_map.keys().cloned().collect();
        versions.sort_by(|a, b| {
            let va = Version::parse(a);
            let vb = Version::parse(b);
            match (va, vb) {
                (Some(a), Some(b)) => a.cmp(&b),
                _ => a.cmp(b),
            }
        });

        // ── Determine platform declaration order from the spec ───────────────
        // Platform order in run-summary follows spec declaration order.
        let platform_order = spec_platform_order(&spec);

        // ── The newest version in this run (for latest-tag logic) ────────────
        // "Newest" is the last element of the semver-sorted list.
        let newest_version = versions.last().cloned();

        // Read-only registry access for the backfill cascade repair below, and
        // the one annotation set every leg of this run publishes under. Once
        // per run, not per leg: `image.created` is the wall clock when nothing
        // pins it, and a map built per push dated one version's platforms
        // seconds apart.
        let client = crate::command::package::registry_client()?;
        let publisher = Publisher::new(client);
        let annotations = crate::annotations::build_annotations(&spec.annotations);

        // ── Process each version in semver order ─────────────────────────────
        let mut version_summaries: Vec<VersionSummary> = Vec::new();

        let record_check = plan.as_ref().filter(|_| is_build).map(|plan| RecordCheck {
            spec: &spec,
            plan,
            bundles_dir: &self.bundles_dir,
        });

        for version in &versions {
            let platforms_for_version = bundle_map.get(version).cloned().unwrap_or_default();

            // Bundles are keyed by platform slug (`linux_amd64`); spec keys + the
            // `--platform` CLI arg both use slash form (`linux/amd64`). Normalise
            // to slash form here so the rest of the loop matches spec lookups
            // and downstream push invocations.
            let mut sorted_platforms: Vec<String> = platforms_for_version
                .into_iter()
                .map(|slug| slug_to_platform(&spec, &slug))
                .collect();
            sorted_platforms.sort_by_key(|p| platform_order.iter().position(|s| s == p).unwrap_or(usize::MAX));

            // ── Phase 1: decide every (V, P) pair BEFORE pushing anything ────
            //
            // Nothing is pushed while the verdict for the version is still
            // open. `--cascade` moves `latest` / `X` / `X.Y` as a side effect
            // of the push that carries it, so interleaving decide-and-push
            // let the first green platform advertise a version whose next leg
            // then went red.
            let mut platforms_failed: Vec<PlatformFailure> = Vec::new();
            let mut all_test_failures: Vec<TestFailure> = Vec::new();
            let mut ready: Vec<(String, PathBuf)> = Vec::new();
            let mut leg_sboms: HashMap<String, Vec<u8>> = HashMap::new();
            let mut leg_provenance: Vec<BTreeMap<String, String>> = Vec::new();

            for platform_str in &sorted_platforms {
                // A planned pair whose bundle never arrived fails on that,
                // whatever the JUnit says: there is nothing to push.
                let bundle_path = bundle_path_for(&self.bundles_dir, version, &platform_to_slug(platform_str));
                if !bundle_path.exists() {
                    platforms_failed.push(PlatformFailure {
                        platform: platform_str.clone(),
                        reason: "missing_bundle".to_string(),
                        failed_tests: vec![],
                        job_url: push_job_url.clone(),
                        exit_code: None,
                    });
                    continue;
                }

                // Determine expected container IDs from spec.
                let container_ids = container_ids_for_platform(&spec, platform_str);

                // Evaluate JUNIT for this (V, P) across all declared containers.
                let decision = evaluate_junit(
                    &self.junit_dir,
                    version,
                    platform_str,
                    &container_ids,
                    &test_names_for_platform(&spec, platform_str),
                )
                .await;

                match decision {
                    VpDecision::Red {
                        platform_failure,
                        test_failures,
                    } => {
                        platforms_failed.push(platform_failure);
                        all_test_failures.extend(test_failures);
                    }
                    VpDecision::Green => {
                        let Some(check) = &record_check else {
                            ready.push((platform_str.clone(), bundle_path));
                            continue;
                        };
                        match verify_build_record(check, version, platform_str, &bundle_path).await {
                            Ok(leg) => {
                                leg_sboms.extend(leg.sbom.map(|bytes| (platform_str.clone(), bytes)));
                                leg_provenance.push(leg.provenance);
                                ready.push((platform_str.clone(), bundle_path));
                            }
                            Err(fault) => {
                                log::error!(
                                    "[{}] {version}/{platform_str}: {}: {}",
                                    spec.name,
                                    fault.reason(),
                                    fault.detail()
                                );
                                platforms_failed.push(PlatformFailure {
                                    platform: platform_str.clone(),
                                    reason: fault.reason().to_string(),
                                    failed_tests: vec![],
                                    job_url: push_job_url.clone(),
                                    exit_code: None,
                                });
                            }
                        }
                    }
                }
            }

            // ── Phase 2: push, cascading only on a whole version ─────────────
            let mut platforms_pushed: Vec<String> = Vec::new();
            let mut cascade_tags: Vec<String> = Vec::new();
            let mut all_skipped_existing = platforms_failed.is_empty();
            let target_ref = format!("{}:{}", spec.target.reference(), version);
            let mut sbom_sources = BTreeMap::new();
            let annotations =
                run_annotations(&publisher, &spec, plan.as_ref(), version, &annotations, &leg_provenance).await?;
            let sbom_context = SbomContext {
                spec: &spec,
                sign: sign.as_ref(),
                sbom_dir: self.sbom_dir.as_deref(),
                plan: plan.as_ref(),
                annotations: &annotations,
            };

            for (platform_str, bundle_path) in &ready {
                // EVERY push of a whole version cascades. A cascade push merges
                // only its OWN platform into each rolling tag — `client.rs`
                // `merge_platform_into_index` retains every other platform's
                // existing entry — so giving `--cascade` to one push per version
                // leaves the other platforms stranded on the exact version tag,
                // and each alias keeps whatever the PREVIOUS version left there.
                // The condition is only about failure: nothing about this
                // version may have gone wrong, neither a test leg in phase 1 nor
                // an earlier push in this loop.
                let cascade = platforms_failed.is_empty();

                // The SBOM exists before the push: a CycloneDX document rides
                // `ocx package push --sbom`, which attests it before any tag is
                // written, so a document that fails validation or attestation
                // publishes nothing. An SPDX one is attested after the push.
                let request = sbom_context
                    .request(
                        &target_ref,
                        version,
                        platform_str,
                        bundle_path,
                        leg_sboms.remove(platform_str),
                    )
                    .await;
                let (request, staged) = match stage_sbom(request).await {
                    Ok(staged) => staged,
                    Err(error) => {
                        all_skipped_existing = false;
                        record_sbom(
                            Err(error),
                            platform_str,
                            &mut sbom_sources,
                            &mut platforms_failed,
                            &push_job_url,
                        );
                        continue;
                    }
                };

                match invoke_push(
                    &spec,
                    &annotations,
                    sign.as_ref(),
                    PushJob {
                        platform: platform_str,
                        target_ref: &target_ref,
                        bundle_path,
                        cascade,
                        sbom: staged.as_ref().and_then(StagedSbom::push_path),
                    },
                )
                .await
                {
                    Ok(report) => {
                        let status_str = report.status.as_deref().unwrap_or("pushed");
                        if status_str == "skipped_existing" {
                            // Don't flip all_skipped_existing to false
                        } else {
                            all_skipped_existing = false;
                            platforms_pushed.push(platform_str.clone());
                            cascade_tags.extend(report.cascade_tags_written);
                            record_sbom(
                                finish_sbom(staged, &request).await,
                                platform_str,
                                &mut sbom_sources,
                                &mut platforms_failed,
                                &push_job_url,
                            );
                        }
                    }
                    Err(msg) => {
                        all_skipped_existing = false;
                        log::warn!("[{}] Push failed for {}/{}: {}", spec.name, version, platform_str, msg);
                        platforms_failed.push(PlatformFailure {
                            platform: platform_str.clone(),
                            reason: "push_error".to_string(),
                            failed_tests: vec![],
                            job_url: push_job_url.clone(),
                            exit_code: None,
                        });
                    }
                }
            }

            // The platforms an earlier run published carry no cascade of their
            // own — see [`entries_awaiting_cascade`] — so the rolling tags are
            // completed from the version's merged index once its last platform
            // lands.
            if platforms_failed.is_empty() && !platforms_pushed.is_empty() {
                cascade_tags.extend(
                    cascade_backfilled_entries(&publisher, &spec, version, &platforms_pushed, &annotations).await,
                );
            }

            // The version-specific tag is always written when at least one
            // platform pushed, but `ocx package push --cascade` only reports
            // the *additional* cascade tags (X.Y, X, latest) — re-injecting
            // the explicit version keeps the embed truthful.
            if !platforms_pushed.is_empty() && !cascade_tags.iter().any(|t| t == version) {
                cascade_tags.insert(0, version.clone());
            }
            // Order-preserving full dedup: every platform of a whole version
            // cascades, so every one of their reports re-lists the same
            // hierarchy, and `Vec::dedup` only collapses *consecutive*
            // duplicates.
            //
            // The accumulation is therefore the UNION over the version's
            // platforms — "at least one platform wrote this tag", not "this tag
            // carries every platform". The two differ only when
            // `resolve_cascade_tags`, which IS platform-aware, stops one
            // platform's chain early on a blocker the others do not have. The
            // union is the right set to announce even then: the tag exists in
            // the registry, and `ocx package announce` re-fetches each one and
            // records the platforms it actually holds. Reporting the
            // intersection instead would leave a live registry tag unannounced,
            // which is the exact drift the announce exists to prevent.
            {
                let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
                cascade_tags.retain(|t| seen.insert(t.clone()));
            }

            // ── Determine version status per D12 ─────────────────────────────
            let is_newest = Some(version.as_str()) == newest_version.as_deref();
            let status = determine_status(
                &platforms_pushed,
                &platforms_failed,
                all_skipped_existing && !sorted_platforms.is_empty(),
                is_newest,
            );

            version_summaries.push(VersionSummary {
                version: version.clone(),
                status,
                platforms_pushed,
                platforms_failed,
                cascade_tags_written: cascade_tags,
                test_failures: all_test_failures,
                platforms_excluded: collect_excluded_platforms(&spec, version),
                // Archive/binary pushes have no shared-layer concept.
                layer_reuse: LayerReuse::default(),
                sbom_sources,
            });
        }

        self.finalize_run(&spec, version_summaries, push_job_url, sign.as_ref())
            .await
    }

    /// Run-level flags, `run-summary.json`, the single index announce, and the
    /// exit verdict — everything both push paths do once every version has
    /// been decided.
    ///
    /// Shared rather than duplicated because the announce is the part a second
    /// copy would silently drift on: an env mirror that published a version and
    /// did not announce it leaves the index behind the registry with nothing
    /// failing.
    async fn finalize_run(
        &self,
        spec: &MirrorSpec,
        version_summaries: Vec<VersionSummary>,
        push_job_url: Option<String>,
        sign: Option<&ResolvedSign>,
    ) -> Result<(), MirrorError> {
        // ── Compute run-level flags ───────────────────────────────────────────
        let any_red = version_summaries
            .iter()
            .any(|vs| matches!(vs.status, VersionStatus::Failed | VersionStatus::Partial));
        let any_new_green = version_summaries.iter().any(|vs| {
            matches!(vs.status, VersionStatus::Published | VersionStatus::Partial) && !vs.platforms_pushed.is_empty()
        });

        // ── Build and write run-summary.json ─────────────────────────────────
        let run_url = std::env::var("GITHUB_SERVER_URL")
            .ok()
            .and_then(|server| {
                let repo = std::env::var("GITHUB_REPOSITORY").ok()?;
                let run_id = std::env::var("GITHUB_RUN_ID").ok()?;
                Some(format!("{server}/{repo}/actions/runs/{run_id}"))
            })
            .unwrap_or_else(|| "https://github.com/actions/runs/unknown".to_string());

        let mut summary = RunSummary {
            schema_version: 1,
            mirror: spec.name.clone(),
            target: format!("{}/{}", spec.target.registry, spec.target.repository),
            run_url,
            push_job_url,
            source_url: compute_source_url(&spec.source),
            logo_url: compute_logo_url(),
            versions: version_summaries,
            // Pre-announce placeholder, overwritten below by the real outcome.
            // Its PRESENCE is the signal: an absent key means "this mirror has
            // no `announce:` block", so writing `None` here would have made a
            // run killed mid-announce — a reclaimed runner, a cancelled
            // backfill — read as a mirror that never opted in, with a dozen
            // images live in GHCR and the index knowing about none of them.
            announce: spec.announce.as_ref().map(|config| AnnounceOutcome::Interrupted {
                package: config.package.clone(),
            }),
            any_red,
            any_new_green,
        };

        // Durable record first, announce second. The announce below does
        // unbounded network work; a run killed during it must still leave
        // behind the record of everything that *did* publish. Written after it,
        // the file would never exist — the artifact upload would find nothing,
        // the notify gate would evaluate false, and a dozen live images would
        // go unannounced *and* unreported.
        write_run_summary(&self.write_summary, &summary).await?;

        // ── Sign the indexes this run wrote (D2, C-058) ──────────────────────
        //
        // `push --sign` signed each platform manifest as it landed; an image
        // index is only whole once its last platform is in, so the indexes are
        // signed here, from the tag set the run published. Before the announce
        // deliberately: the index entry the announce curates should not point
        // at a tag whose signature this run then failed to write.
        //
        // Held rather than returned: the announce below still has to run, and
        // its own outcome still has to reach the summary. The sweep's exit code
        // is surfaced at the end, ahead of the aggregated push failures,
        // because it names something the operator fixes (identity, Rekor,
        // registry) rather than a per-platform test result.
        let sweep_result = sign_run_indexes(
            sign,
            spec,
            &summary.versions,
            &self.write_summary.with_extension("sign-tags"),
        )
        .await;

        // One announce per run, after every version has been pushed — never
        // one per version or per platform. Concurrent announces on the same
        // package are a race the index singleflight exists to survive; there
        // is no reason to generate one from inside a single run.
        let credential_present = spec.announce.as_ref().is_some_and(announce_credential_present);
        summary.announce = run_announce(
            spec.announce.as_ref(),
            &summary.versions,
            &self.write_summary.with_extension("announce-tags"),
            credential_present,
            &resolve_ocx_binary().unwrap_or_else(|_| PathBuf::from("ocx")),
        )
        .await;

        if summary.announce.is_some() {
            write_run_summary(&self.write_summary, &summary).await?;
        }

        log::info!(
            "[{}] Run summary written to {} (any_red={}, any_new_green={})",
            spec.name,
            self.write_summary.display(),
            summary.any_red,
            summary.any_new_green,
        );

        // The sweep's verdict, ahead of the aggregation below and after the
        // summary write: an index this run could not sign is a failure whose
        // exit code the operator acts on, and it must not be flattened into
        // the generic `ExecutionFailed` (1) that a red test leg produces.
        sweep_result?;

        // Fail the push job whenever any (V, P) pair was red — even when
        // other platforms published successfully. Per-platform publication
        // happens inline in the loop above, so greens are already in the
        // registry; this exit code surfaces the partial failure to the
        // pipeline and to the maintainer. The notify step still runs because
        // the workflow gates `notify` on the push job's outputs
        // (`any_red` / `any_new_green`), not its `success()` status, and the
        // `summarise` step uses `if: always()` to write outputs even when this
        // call returns Err.
        let mut failures: Vec<String> = Vec::new();
        if summary.any_red {
            failures.push(if summary.any_new_green {
                format!(
                    "partial run across {} version(s): some platforms failed — see run-summary.json",
                    summary.versions.len(),
                )
            } else {
                format!(
                    "all platforms failed across {} version(s); no package published — see run-summary.json",
                    summary.versions.len(),
                )
            });
        }
        // A failed announce fails the job, on the same reasoning as `any_red`
        // directly above: the images ARE in the registry, and the exit code is
        // how a partial outcome reaches the pipeline and the maintainer. Left
        // green, an expired `OCX_ANNOUNCE_TOKEN` keeps every nightly passing
        // while the index drifts arbitrarily far behind the registry, and no
        // scheduled-run alert ever fires because nothing failed.
        //
        // `SkippedNoCredential` deliberately does not: a mirror without the
        // secret is a valid configuration (forks, test repos). It stays visible
        // through the summary, the `announce` job output and the Index row.
        if let Some(AnnounceOutcome::Failed { package, error }) = &summary.announce {
            failures.push(format!(
                "index announce for {package} failed: {error} — the registry is ahead of the index",
            ));
        }
        if !failures.is_empty() {
            return Err(MirrorError::ExecutionFailed(failures));
        }

        Ok(())
    }

    /// Env-push path for `source.type: pylock`/`pypi` specs — the parallel to
    /// the archive/binary path in [`execute`](Self::execute).
    ///
    /// Reads `{bundles_dir}/{version}/env-manifest.json` per version (written
    /// by `python_prepare::prepare_env_version`), evaluates JUnit go/no-go per
    /// `(version, wheels key)` with the same `evaluate_junit`
    /// AND-across-containers logic as the archive loop, and pushes each green
    /// leg via `ocx package push` with the ordered wheel layers as positional
    /// args (each carrying a `:from=<wheel_repository>` mount tail) and the
    /// composed `metadata.json` via `-m`.
    ///
    /// Shared wheel layers (Decision D): before each leg's push,
    /// `python_push::register_wheel_layers` registers any not-yet-published
    /// wheel with the target registry, so the leg's own push can
    /// cross-repository mount it instead of re-uploading. Registration
    /// failures are warn-only; a miss falls back to a full upload, so the push
    /// always succeeds either way.
    async fn execute_pylock_push(&self, spec: &MirrorSpec, sign: Option<&ResolvedSign>) -> Result<(), MirrorError> {
        let push_job_url = std::env::var("OCX_MIRROR_JOB_URL")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        let mut manifests = python_push::enumerate_env_manifests(&self.bundles_dir)
            .await
            .map_err(MirrorError::TemplateError)?;

        if manifests.is_empty() {
            log::info!(
                "[{}] No env manifests found in {}",
                spec.name,
                self.bundles_dir.display()
            );
        }

        manifests.sort_by_key(|manifest: &EnvManifest| pep440_sort_key(&manifest.version));

        let platform_order = spec_platform_order(spec);
        let newest_version = manifests.last().map(|manifest| manifest.version.clone());

        // One assembled annotation set for the whole run, as in [`execute`]:
        // every env leg and every wheel registration of this run publishes
        // under it.
        let annotations = crate::annotations::build_annotations(&spec.annotations);

        let mut version_summaries: Vec<VersionSummary> = Vec::new();

        // Read-only registry access for the wheel-registration tag-exists
        // check (Decision D, shared wheel layers). `registered_wheels` dedupes
        // `wheel_repository:wheel_sha256` pairs across the whole run so a
        // wheel shared by multiple legs is checked/pushed at most once.
        let client = crate::command::package::registry_client()?;
        let publisher = Publisher::new(client);
        let mut registered_wheels: std::collections::HashSet<String> = std::collections::HashSet::new();

        for manifest in &manifests {
            let version = &manifest.version;

            // Spec lookups are keyed by BASE os/arch — an env entry's full
            // wheels-key platform (`linux/amd64+libc.glibc`) would miss the
            // `platforms:` map silently. Same-base entries tiebreak on the
            // full key string for determinism.
            let mut sorted_envs: Vec<_> = manifest.envs.iter().collect();
            sorted_envs.sort_by_key(|env| {
                (
                    platform_order
                        .iter()
                        .position(|p| p == base_platform_str(&env.platform))
                        .unwrap_or(usize::MAX),
                    env.platform.clone(),
                )
            });

            // ── Phase 1: decide EVERY entry of the version before pushing ────
            //
            // Same hazard, and same remedy, as the archive loop in
            // [`execute`]: `--cascade` moves `latest` / `X` / `X.Y` as a side
            // effect of the push that carries it, and the `:latest` alias
            // below does it explicitly, so deciding and pushing entry by entry
            // let a green glibc leg advertise a version whose musl leg had not
            // been looked at yet. `announce_tag_union` depends on the
            // resulting invariant: a rolling alias can never reach a partial
            // version.
            let mut platforms_failed: Vec<PlatformFailure> = Vec::new();
            let mut all_test_failures: Vec<TestFailure> = Vec::new();
            let mut ready: Vec<&crate::pipeline::python_prepare::EnvEntry> = Vec::new();

            for env_entry in &sorted_envs {
                let platform_str = &env_entry.platform;
                let base_platform = base_platform_str(platform_str);
                let libc = entry_libc_feature(platform_str);
                let container_ids = gating_container_ids_for_entry(spec, base_platform, libc);

                // Fail closed: an entry whose declared libc no test leg covers
                // (e.g. a `+libc.musl` key on a platform with only glibc
                // containers) must red, not silently push untested.
                let decision = if container_ids.is_empty() {
                    VpDecision::Red {
                        platform_failure: PlatformFailure {
                            platform: platform_str.clone(),
                            reason: "no_libc_compatible_test_leg".to_string(),
                            failed_tests: vec![],
                            job_url: push_job_url.clone(),
                            exit_code: None,
                        },
                        test_failures: vec![TestFailure {
                            version: version.to_string(),
                            platform: platform_str.clone(),
                            container: "_missing_".to_string(),
                            test: "<junit>".to_string(),
                            message: format!(
                                "no container of platform '{base_platform}' covers libc '{}'",
                                libc.unwrap_or("<none>")
                            ),
                        }],
                    }
                } else {
                    // The JUnit files a `+libc.*` entry gates on are named by
                    // its BASE platform (CI matrix legs are per base platform);
                    // the libc discrimination is carried by `container_ids`,
                    // which `gating_container_ids_for_entry` already filtered.
                    // `evaluate_junit` takes the SLASH form and slugs it itself.
                    evaluate_junit(
                        &self.junit_dir,
                        version,
                        base_platform,
                        &container_ids,
                        &test_names_for_platform(spec, base_platform),
                    )
                    .await
                };

                match decision {
                    VpDecision::Red {
                        mut platform_failure,
                        mut test_failures,
                    } => {
                        // `evaluate_junit` names failures by the base platform;
                        // re-stamp the FULL wheels key on the platform failure
                        // AND on every test failure, so a dual-libc red is
                        // attributable to the right entry in run-summary.json
                        // instead of collapsing both entries onto `linux/amd64`.
                        platform_failure.platform = platform_str.clone();
                        for failure in &mut test_failures {
                            failure.platform = platform_str.clone();
                        }
                        platforms_failed.push(platform_failure);
                        all_test_failures.extend(test_failures);
                    }
                    VpDecision::Green => ready.push(env_entry),
                }
            }

            // ── Phase 2: push the greens, cascading only on a whole version ──
            let mut platforms_pushed: Vec<String> = Vec::new();
            let mut pushed_entries: Vec<&crate::pipeline::python_prepare::EnvEntry> = Vec::new();
            let mut cascade_tags: Vec<String> = Vec::new();
            let mut all_skipped_existing = platforms_failed.is_empty();
            let mut layer_reuse = LayerReuse::default();
            let mut sbom_sources = BTreeMap::new();
            let target_ref = format!("{}:{}", spec.target.reference(), version);
            // ocx cascade derives rolling tags by parsing the version as
            // X.Y.Z; a PEP 440 version ocx cannot parse (e.g. pycowsay's
            // `0.0.0.2`) is pushed as the primary tag only, without cascade.
            let version_is_cascadable = Version::parse(version).is_some();

            for env_entry in &ready {
                let platform_str = &env_entry.platform;
                // Nothing about this version may have gone wrong — neither a
                // test leg in phase 1 nor an earlier push in this loop — or
                // the rolling aliases stay where the previous version left them.
                let cascade = version_is_cascadable && platforms_failed.is_empty();

                // Register any not-yet-published wheel layers so this leg's
                // push can `:from=` mount them instead of re-uploading
                // (Decision D). Failures are warn-only inside
                // `register_wheel_layers` — never abort here.
                python_push::register_wheel_layers(
                    &publisher,
                    &spec.target.registry,
                    platform_str,
                    &env_entry.layers,
                    &annotations,
                    &mut registered_wheels,
                )
                .await;

                // Same order as the archive leg: the SBOM before the push, so
                // `--sbom` attests it ahead of any tag.
                let request = python_push::env_sbom_request(
                    spec.sbom.as_ref(),
                    sign,
                    self.sbom_dir.as_deref(),
                    &target_ref,
                    version,
                    env_entry,
                    &annotations,
                )
                .await;
                let (request, staged) = match stage_sbom(request).await {
                    Ok(staged) => staged,
                    Err(error) => {
                        all_skipped_existing = false;
                        record_sbom(
                            Err(error),
                            platform_str,
                            &mut sbom_sources,
                            &mut platforms_failed,
                            &push_job_url,
                        );
                        continue;
                    }
                };

                let push_result = python_push::invoke_env_push(
                    spec,
                    platform_str,
                    &target_ref,
                    &env_entry.metadata_path,
                    &env_entry.layers,
                    &annotations,
                    cascade,
                    sign,
                    staged.as_ref().and_then(StagedSbom::push_path),
                )
                .await;

                match push_result {
                    Ok(report) => {
                        let status_str = report.status.as_deref().unwrap_or("pushed");
                        if status_str == "skipped_existing" {
                            // Don't flip all_skipped_existing to false
                        } else {
                            all_skipped_existing = false;
                            layer_reuse.mounted += report.layers.mounted;
                            layer_reuse.uploaded += report.layers.uploaded;
                            layer_reuse.verified += report.layers.verified;
                            platforms_pushed.push(platform_str.clone());
                            pushed_entries.push(env_entry);
                            cascade_tags.extend(report.cascade_tags_written);
                            record_sbom(
                                finish_sbom(staged, &request).await,
                                platform_str,
                                &mut sbom_sources,
                                &mut platforms_failed,
                                &push_job_url,
                            );
                        }
                    }
                    Err(msg) => {
                        all_skipped_existing = false;
                        log::warn!(
                            "[{}] Env push failed for {}/{}: {}",
                            spec.name,
                            version,
                            platform_str,
                            msg
                        );
                        platforms_failed.push(PlatformFailure {
                            platform: platform_str.clone(),
                            reason: "push_error".to_string(),
                            failed_tests: vec![],
                            job_url: push_job_url.clone(),
                            exit_code: None,
                        });
                    }
                }
            }

            // ── Phase 2b: the entries an earlier run published ───────────────
            //
            // Phase 2 gave `--cascade` to every leg of this run, which covers a
            // version published in one run and not one completed across two —
            // see [`entries_awaiting_cascade`]. Only reachable for a cascadable
            // version: `plan::build_env_plan_entries` cannot dedup a version
            // `ocx_package::version::Version` refuses to parse, so a non-semver version
            // re-publishes every platform on every run and never splits.
            if version_is_cascadable && platforms_failed.is_empty() && !platforms_pushed.is_empty() {
                cascade_tags.extend(
                    cascade_backfilled_entries(&publisher, spec, version, &platforms_pushed, &annotations).await,
                );
            }

            // ── Phase 3: `:latest` for a version ocx cannot cascade ──────────
            //
            // After the whole version, never inside phase 2: the alias is a
            // rolling tag by another name, so it is bound by the same rule —
            // it may only move onto a version every one of whose entries
            // landed.
            if !version_is_cascadable
                && Some(version.as_str()) == newest_version.as_deref()
                && platforms_failed.is_empty()
                && !pushed_entries.is_empty()
                && run_newest_is_registry_newest(&publisher, spec, version).await
            {
                for env_entry in &pushed_entries {
                    if alias_newest_as_latest(spec, env_entry, &env_entry.platform, version, &annotations).await
                        && !cascade_tags.iter().any(|t| t == "latest")
                    {
                        cascade_tags.push("latest".to_string());
                    }
                }
            }

            if !platforms_pushed.is_empty() && !cascade_tags.iter().any(|t| t == version) {
                cascade_tags.insert(0, version.clone());
            }
            {
                let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
                cascade_tags.retain(|t| seen.insert(t.clone()));
            }

            let is_newest = Some(version.as_str()) == newest_version.as_deref();
            let status = determine_status(
                &platforms_pushed,
                &platforms_failed,
                all_skipped_existing && !sorted_envs.is_empty(),
                is_newest,
            );

            version_summaries.push(VersionSummary {
                version: version.clone(),
                status,
                platforms_pushed,
                platforms_failed,
                cascade_tags_written: cascade_tags,
                test_failures: all_test_failures,
                platforms_excluded: collect_excluded_platforms(spec, version),
                layer_reuse,
                sbom_sources,
            });
        }

        self.finalize_run(spec, version_summaries, push_job_url, sign).await
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

// ── Backfill cascade repair ──────────────────────────────────────────────────

/// One platform's push: where it goes and what rides along.
struct PushJob<'a> {
    platform: &'a str,
    target_ref: &'a str,
    bundle_path: &'a Path,
    cascade: bool,
    /// The staged CycloneDX document `ocx package push --sbom` attests.
    sbom: Option<&'a Path>,
}

/// Invoke `ocx package push [--cascade] -p {platform} -i {target_ref} {bundle} --format json`
/// as a subprocess and parse the JSON output, retrying transient failures up to
/// `concurrency.max_retries` times.
///
/// `annotations` is the run's map, built once by the caller — never assembled
/// here, so every leg of a version carries the same `image.created`.
///
/// Returns the parsed `PushReport` on success, or a descriptive error string
/// on subprocess failure (caller records as `push_error` without aborting).
async fn invoke_push(
    spec: &MirrorSpec,
    annotations: &std::collections::BTreeMap<String, String>,
    sign: Option<&ResolvedSign>,
    job: PushJob<'_>,
) -> Result<PushReport, String> {
    let PushJob {
        platform,
        target_ref,
        bundle_path,
        cascade,
        sbom,
    } = job;
    let ocx_binary = resolve_ocx_binary()?;

    let bundle = bundle_path
        .to_str()
        .ok_or_else(|| format!("bundle path is not valid UTF-8: {}", bundle_path.display()))?;
    let mut args = build_push_args(platform, target_ref, &[bundle], None, annotations, cascade, sign)?;
    if let Some(file) = sbom {
        append_sbom_args(&mut args, file)?;
    }

    push_with_retry(
        &ocx_binary,
        &args,
        spec.concurrency.max_retries,
        &spec.name,
        target_ref,
        platform,
        sign,
    )
    .await
}

/// Everything the archive leg needs to build one platform's [`AttachRequest`].
struct SbomContext<'a> {
    spec: &'a MirrorSpec,
    sign: Option<&'a ResolvedSign>,
    sbom_dir: Option<&'a Path>,
    plan: Option<&'a PlanReport>,
    annotations: &'a BTreeMap<String, String>,
}

impl SbomContext<'_> {
    /// The request for one archive platform: the plan's upstream SBOM ref and
    /// downloaded asset (its sha256 is the one `prepare` recorded beside the bundle, else
    /// the plan's declared digest; with neither the asset is left out), and the
    /// OCX dependencies the compiled sidecar pins by digest.
    ///
    /// A spec without `sbom:` gets the bare request and reads nothing.
    async fn request<'r>(
        &'r self,
        target_ref: &'r str,
        version: &'r str,
        platform: &'r str,
        bundle_path: &Path,
        leg_document: Option<Vec<u8>>,
    ) -> Result<AttachRequest<'r>, MirrorError> {
        let mut request = AttachRequest::new(self.spec.sbom.as_ref(), self.sign, target_ref, version, platform);
        if self.spec.sbom.is_none() {
            return Ok(request);
        }
        request.sbom_dir = self.sbom_dir.map(Path::to_path_buf);
        request.leg_document = leg_document;
        request.build_timestamp = build_timestamp_of(self.annotations);
        request.dependencies = dependencies_from_file(&compiled_sidecar_path(bundle_path)).await?;
        if let Some(asset) = self.plan.and_then(|plan| plan_asset(plan, version, platform)) {
            request.sbom = asset.sbom.clone();
            // The hash of the bytes `prepare` downloaded; the publisher's declared
            // digest (which prepare already enforced) only when an older bundle
            // recorded none.
            let recorded = read_asset_sha256(bundle_path).await?;
            let declared = asset
                .digest
                .as_deref()
                .and_then(|digest| digest.strip_prefix("sha256:"))
                .map(str::to_string);
            if let Some(sha256) = recorded.or(declared) {
                request.assets.push(MinimalAsset {
                    url: asset.url.to_string(),
                    sha256,
                });
            }
        }
        Ok(request)
    }
}

/// The plan's resolved asset of one (version tag, platform).
fn plan_asset<'a>(plan: &'a PlanReport, version: &str, platform: &str) -> Option<&'a PlanAssetEntry> {
    plan.versions
        .iter()
        .filter(|entry| entry.version == version)
        .flat_map(|entry| &entry.assets)
        .find(|asset| asset.platform == platform)
}

async fn read_plan(path: &Path, expected_sha256: Option<&str>) -> Result<PlanReport, MirrorError> {
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| MirrorError::PlanError(format!("failed to read plan file '{}': {e}", path.display())))?;
    if let Some(expected) = expected_sha256 {
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(MirrorError::PlanError(
                "--plan-sha256 must be 64 hexadecimal characters".into(),
            ));
        }
        let actual = ocx_oci::Algorithm::Sha256.hash(&bytes).to_string();
        let actual = actual.strip_prefix("sha256:").unwrap_or(&actual).to_string();
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(MirrorError::PlanError(format!(
                "plan file '{}' does not match --plan-sha256 (got {actual})",
                path.display()
            )));
        }
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| MirrorError::PlanError(format!("failed to parse plan file '{}': {e}", path.display())))
}

/// Produce and validate the platform's SBOM before its push; the request comes
/// back with the staged document so the push and the closing attestation see
/// the same one. `None` for a spec without `sbom:`.
async fn stage_sbom<'r>(
    request: Result<AttachRequest<'r>, MirrorError>,
) -> Result<(AttachRequest<'r>, Option<StagedSbom>), MirrorError> {
    let request = request?;
    let staged = prepare_sbom(&request).await?.map(StagedSbom::stage).transpose()?;
    Ok((request, staged))
}

/// After a push that wrote the platform: the source attested, attesting an
/// SPDX document now (a CycloneDX one rode the push).
async fn finish_sbom(
    staged: Option<StagedSbom>,
    request: &AttachRequest<'_>,
) -> Result<Option<SbomSource>, MirrorError> {
    match staged {
        Some(staged) => staged.finish_after_push(request).await.map(Some),
        None => Ok(None),
    }
}

/// Record the SBOM outcome of one pushed platform: its source on success, a
/// failure row when the attach failed. The platform itself is already
/// published, so the failure is how a missing SBOM stays visible. The row
/// carries the error's own slug as its reason and its exit code (65 for every
/// `Sbom*` error), so a bad SBOM is not read as a generic push failure.
fn record_sbom(
    outcome: Result<Option<SbomSource>, MirrorError>,
    platform: &str,
    sources: &mut BTreeMap<String, SbomSource>,
    failed: &mut Vec<PlatformFailure>,
    job_url: &Option<String>,
) {
    match outcome {
        Ok(Some(source)) => {
            sources.insert(platform.to_string(), source);
        }
        Ok(None) => {}
        Err(error) => {
            log::error!("SBOM for {platform} not attested: {error}");
            failed.push(PlatformFailure {
                platform: platform.to_string(),
                reason: error.slug().unwrap_or("sbom_error").to_string(),
                failed_tests: vec![],
                job_url: job_url.clone(),
                exit_code: Some(error.kind_exit_code() as u8),
            });
        }
    }
}

/// Derive the upstream project homepage from a mirror spec's `source:` block.
///
/// `github_release` → `https://github.com/{owner}/{repo}`. `url_index`,
/// `pylock` and `pypi` have no canonical homepage to infer here (a generated
/// JSON index, a committed lock file, or a package name whose PyPI project
/// page needs the mirror's `name` as a fallback this function does not
/// receive), so we return `None` and let the notify embed render without an
/// author link in that case.
fn compute_source_url(source: &spec::Source) -> Option<String> {
    match source {
        spec::Source::GithubRelease { owner, repo, .. } => Some(format!("https://github.com/{owner}/{repo}")),
        spec::Source::UrlIndex(_)
        | spec::Source::Pylock { .. }
        | spec::Source::Pypi { .. }
        | spec::Source::Cargo { .. } => None,
    }
}

/// Commit-pinned `logo.png` URL for the running GHA workflow.
///
/// Convention: the mirror's repo carries `logo.png` at the root. Pinning to
/// the commit SHA (rather than `main`) keeps the embed thumbnail working
/// before the file lands on the default branch.
fn compute_logo_url() -> Option<String> {
    let repo = std::env::var("GITHUB_REPOSITORY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let sha = std::env::var("GITHUB_SHA").ok().filter(|s| !s.trim().is_empty())?;
    Some(format!("https://raw.githubusercontent.com/{repo}/{sha}/logo.png"))
}

/// Tags this run should announce: the union of `cascade_tags_written` across
/// every version that actually published, in run order, deduped.
///
/// This announces exactly what the registry received, and nothing is filtered
/// out here. It can be, because a rolling alias can no longer reach a partial
/// version in the first place: the phase-2 loop in [`Push::execute`] gives
/// `--cascade` to every push of a whole version and to none of a version any
/// part of which failed, so a
/// `Partial` version's `cascade_tags_written` only ever holds its exact
/// `X.Y.Z`. Filtering aliases *here* was a protection that could not work —
/// `--tags-file` is additive, and `ocx package announce` re-observes every tag
/// already curated on the entry, so an alias an earlier run committed is
/// re-fetched from the registry and re-committed against whatever it points at
/// now. Withholding an alias only ever blocks its first addition, and every
/// established mirror already has all of them.
///
/// Deduping is load-bearing, not cosmetic — each platform's push report
/// re-lists the same cascade hierarchy, and consecutive versions share the
/// rolling tags.
///
/// A version that only skipped-existing or only failed contributes nothing:
/// its tags are either already announced or were never written.
fn announce_tag_union(versions: &[VersionSummary]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    versions
        .iter()
        .filter(|vs| {
            matches!(vs.status, VersionStatus::Published | VersionStatus::Partial) && !vs.platforms_pushed.is_empty()
        })
        .flat_map(|vs| vs.cascade_tags_written.iter())
        .filter(|tag| seen.insert((*tag).clone()))
        .cloned()
        .collect()
}

/// Make this run's single index announce.
///
/// Returns `None` only when there is no `announce:` block at all. A configured
/// mirror that published nothing still reports
/// [`AnnounceOutcome::NothingToAnnounce`] — the two states have very different
/// fixes, and conflating them makes an owner who just added `announce:` to an
/// already-complete mirror read permanent silence as success.
///
/// Never returns `Err`: an announce failure is recorded in the run summary and
/// leaves the push exit code alone, because the packages are already in the
/// registry either way.
///
/// `token` is the resolved `OCX_ANNOUNCE_TOKEN` and `ocx_binary` the `ocx` to
/// drive — both passed in rather than read here so tests can exercise the
/// subprocess boundary without mutating process environment.
async fn run_announce(
    config: Option<&AnnounceConfig>,
    versions: &[VersionSummary],
    tags_file: &Path,
    credential_present: bool,
    ocx_binary: &Path,
) -> Option<AnnounceOutcome> {
    let config = config?;
    let tags = announce_tag_union(versions);
    if tags.is_empty() {
        log::info!("[announce] {} — nothing new to announce in this run", config.package);
        return Some(AnnounceOutcome::NothingToAnnounce {
            package: config.package.clone(),
        });
    }

    if !credential_present {
        // A mirror repo without a credential is a valid configuration, so this
        // degrades rather than failing. It must still be visible: a run that
        // pushed and then did not announce cannot read like one that did.
        println!(
            "::notice title=Index announce skipped::No announce credential ({}) — \
             {} published {} tag(s) but the index was not updated.",
            missing_credential_hint(config),
            config.package,
            tags.len()
        );
        return Some(AnnounceOutcome::SkippedNoCredential {
            package: config.package.clone(),
        });
    }

    let source = TagSource::File {
        path: tags_file,
        tags: &tags,
    };
    match invoke_announce(config, &source, None, ocx_binary, ANNOUNCE_TIMEOUT).await {
        // `unchanged` with no pull request is the no-op: the index already
        // carried every tag this run published. Recording it as `announced`
        // is what let a run that did nothing read as one that curated tags.
        Ok(report) if report.status == "unchanged" && report.pull_request_url.is_none() => {
            log::info!("[announce] {} — index already current, nothing changed", config.package);
            Some(AnnounceOutcome::AlreadyCurrent {
                package: config.package.clone(),
            })
        }
        Ok(report) => {
            log::info!(
                "[announce] {} → {} ({} tag(s), {})",
                config.package,
                config.index_repo,
                tags.len(),
                report.pull_request_url.as_deref().unwrap_or("no pull request reported"),
            );
            Some(AnnounceOutcome::Announced {
                package: config.package.clone(),
                tags,
                pull_request_url: report.pull_request_url,
            })
        }
        Err(error) => {
            log::warn!("[announce] {} failed: {error}", config.package);
            println!("::warning title=Index announce failed::{}: {error}", config.package);
            Some(AnnounceOutcome::Failed {
                package: config.package.clone(),
                error,
            })
        }
    }
}

/// Sign the image index behind every tag this run published (C-058).
///
/// A no-op without `sign:`, and a no-op when the run published nothing —
/// `ocx package sign --tags-file` over an empty file has nothing to act on and
/// the child would only cost a process.
///
/// The tag set is [`announce_tag_union`]'s: exactly the tags this run wrote,
/// deduped, which is also the set whose indexes it moved. Written to its own
/// file rather than shared with the announce's, so neither writer can be
/// reading a list the other is mid-write on.
///
/// # Errors
/// [`MirrorError::SignFailed`] carrying the child's own exit code, so a Rekor
/// outage (75) stays distinguishable from a missing identity (78) and from a
/// registry without a Referrers API (82).
async fn sign_run_indexes(
    sign: Option<&ResolvedSign>,
    spec: &MirrorSpec,
    versions: &[VersionSummary],
    tags_file: &Path,
) -> Result<(), MirrorError> {
    sweep_index_tags(sign, &announce_tag_union(versions), &spec.target.reference(), tags_file).await
}

/// Write a [`RunSummary`] to the given path as pretty-printed JSON.
async fn write_run_summary(path: &Path, summary: &RunSummary) -> Result<(), MirrorError> {
    let json = serde_json::to_string_pretty(summary)
        .map_err(|e| MirrorError::RunSummaryError(format!("failed to serialize run-summary: {e}")))?;

    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| {
            MirrorError::TemplateError(format!("failed to create summary directory {}: {e}", parent.display()))
        })?;
    }

    tokio::fs::write(path, &json)
        .await
        .map_err(|e| MirrorError::TemplateError(format!("failed to write run-summary to {}: {e}", path.display())))?;

    Ok(())
}

#[cfg(test)]
#[path = "push/tests.rs"]
mod tests;

/// [`enumerate_bundles`] where a missing directory means no bundles.
async fn enumerate_bundles_if_present(dir: &Path) -> Result<HashMap<String, Vec<String>>, MirrorError> {
    if !tokio::fs::try_exists(dir).await.unwrap_or(false) {
        return Ok(HashMap::new());
    }
    enumerate_bundles(dir).await
}

/// Restrict the bundles to the plan's non-drift `(version, platform)` pairs and
/// add every planned pair, so one without a bundle surfaces as
/// `missing_bundle`. Returns each dropped unplanned bundle as `version/slug`,
/// for the caller to warn about.
fn apply_plan_to_bundles(plan: &PlanReport, bundle_map: &mut HashMap<String, Vec<String>>) -> Vec<String> {
    let mut planned: HashMap<String, Vec<String>> = HashMap::new();
    for entry in plan
        .versions
        .iter()
        .filter(|e| !matches!(e.kind, super::plan::PlanVersionKind::MetadataDrift))
    {
        planned
            .entry(entry.version.clone())
            .or_default()
            .extend(entry.platforms.iter().map(|p| platform_to_slug(p)));
    }
    let mut ignored: Vec<String> = bundle_map
        .iter()
        .flat_map(|(version, slugs)| slugs.iter().map(move |slug| (version, slug)))
        .filter(|(version, slug)| !planned.get(*version).is_some_and(|p| p.contains(slug)))
        .map(|(version, slug)| format!("{version}/{slug}"))
        .collect();
    ignored.sort();
    *bundle_map = planned;
    ignored
}
