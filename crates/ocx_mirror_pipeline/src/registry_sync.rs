// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The orchestrator: bootstrap → whole-run pre-flight → per-source copy.
//!
//! Every module below is a decision in isolation; this file is the order they
//! run in, and the order **is** the contract (C-040, C-044 of
//! `plan_registry_mirror_sync.md`).
//!
//! # The three phases, and why the split is load-bearing
//!
//! **Phase 0** creates `output:` before any cache path is derived: C-037 and
//! C-038 canonicalize it, `std::fs::canonicalize` needs it to exist, and
//! `IndexStore`'s writers create it only after `with_locks_root` is computed.
//! Without the `create_dir_all` the *first* sync against a fresh destination
//! fails having done nothing.
//!
//! **Phase 1** pre-flights **every** source before a single byte is copied.
//! Collision detection (C-015) is a whole-run property: in a per-source loop,
//! source 1 would be fully mirrored before source 2's expansion revealed the
//! clash. The same hoist makes C-018's [`MirrorError::IndexFormatUnsupported`]
//! a whole-run gate, matching its own "writes nothing" contract.
//!
//! **Phase 2** copies, per source in spec order, with up to
//! `concurrency.max_packages` packages in flight (`buffer_unordered`, outcomes
//! re-sorted into spec order for the report). C-026's memory ceiling,
//! `max_blobs × largest_blob`, holds *regardless* of that fan-out because the
//! one run-scoped `Arc<Semaphore>` this file owns gates every blob pull across
//! every package and source. A verbatim or mirror-signed source writes into a
//! staging directory that [`serve::publish_source`] swaps in and records; a
//! failure discards it.
//!
//! # The two error classes (C-040)
//!
//! The rule is a class, not a list: **only a read whose answer is not
//! authoritative aborts the run; every write failure fails its package.** Both
//! classes travel in the types themselves, so this file never enumerates
//! variants:
//!
//! - [`CopyError`] carries [`CopyError::is_whole_run_abort`] —
//!   [`tag_failure`] branches on that predicate.
//! - [`super::registry_sync::index_write`] returns
//!   [`MirrorError::ExecutionFailed`] for a refusal of *upstream* bytes and
//!   [`MirrorError::IndexWriteError`] for a *local* filesystem failure —
//!   [`write_failure`] splits on exactly that.
//! - Everything [`catalog`] returns is a source-side read that did not answer,
//!   so it propagates with `?` and aborts.
//!
//! `on_error` (and `--fail-fast`) governs the aggregating class only.

pub mod cache;
pub mod catalog;
pub mod index_check;
pub mod index_write;
pub mod plan;
pub mod report;
pub mod resign;
pub mod serve;
pub mod served_index;
pub mod stage;
pub mod subset;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::{StreamExt as _, TryStreamExt as _};
use ocx_index::Index;
use ocx_index::IndexStore;
use ocx_index::{CatalogIndex, OciIndex, OciIndexConfig, serialize_root};
use ocx_oci::{Algorithm, ClientBuilder, Digest, OciIdentifier, Reference};
use ocx_util::fs::LockedFile;
use tokio::sync::Semaphore;

use self::plan::{PackageWork, PlannedDestination, SourcePlan};
use self::report::{
    PackageOutcome, PackageReport, RegistrySyncReport, ReportedFailure, RunCounters, ServedIndexReport,
    SourceIndexReport, SourceReport, UpstreamIndexReport,
};
use self::serve::{ServedIndexPublish, VerbatimTree};
use self::served_index::{ServedIndex, ServedIndexInputs, Verdict};
use self::stage::{IndexPublishLog, OutputTarget};
use self::subset::PlatformSubset;
use crate::ocx_cli::index_sign::{IndexSigner, OcxIndexSigner};
use crate::ocx_cli::sign::resolve_sign_from_env;
use crate::options::RegistrySyncOptions;
use crate::registry_copy::{self, CopyContext, CopyError, DESCRIPTION_TAG};
use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::{IndexCopy, IndexSignature, OnError, RegistrySource, RegistrySpec};

/// Run one `registry sync` (C-044).
///
/// Returns the report even for a run with failures — the caller renders it and
/// *then* maps `has_failures()` to an exit code, so an operator sees which
/// packages failed rather than only that some did. An `Err` here is C-040's
/// whole-run abort class and there is no report to render, because the run
/// stopped before it could count anything.
///
/// # Errors
///
/// Every whole-run abort: [`MirrorError::SourceError`] (69) for a source index
/// or registry that will not answer and for an SSRF refusal,
/// [`MirrorError::IndexFormatUnsupported`] (65) for a source format this ocx
/// does not implement, [`MirrorError::SpecInvalid`] (65) for a catalog key
/// that cannot be expanded and for a destination collision,
/// [`MirrorError::IndexWriteError`] (74) for a local filesystem failure, and
/// [`MirrorError::TargetError`] (69) for a destination read with no
/// authoritative answer. An `OCX_AUTH_<slug>_{USER,TOKEN}` reference
/// (`file://`, `env://`) that cannot be resolved for a source also aborts the
/// whole run, as [`MirrorError::RegistryAuth`] (the reference error's own exit
/// code): `build_source_client` raises it per source and `ensure_source_auth`
/// per package. An unresolvable destination credential reference aborts the
/// same way: `build_destination_client` raises it before any source is copied.
/// The copy pass runs source by source, so a source-side abort can land
/// after earlier sources were copied; their output stays and no report returns.
pub async fn execute_registry_sync(
    spec: &RegistrySpec,
    options: &RegistrySyncOptions,
) -> Result<RegistrySyncReport, MirrorError> {
    // ── Phase 0 — bootstrap ─────────────────────────────────────────────────
    let bootstrapped = bootstrap(spec, options).await?;
    let (store, cache_root) = (&bootstrapped.store, &bootstrapped.cache_root);

    repair_catalogs(spec, options, store).await?;

    // A swap an earlier run left half done is completed or rolled back before
    // anything reads the served tree. A dry run writes nothing, so it only
    // says what it leaves.
    for source in &spec.sources {
        let as_name = source.as_name();
        if options.dry_run {
            if stage::interrupted_swap_pending(&spec.output, as_name).await? {
                tracing::info!(
                    "--dry-run: source '{as_name}' has a swap marker or a staging directory an earlier run left; a \
                     real run completes or removes it first"
                );
            }
        } else {
            stage::recover_interrupted_swap(&spec.output, as_name).await?;
        }
    }
    // After the recovery, so a half-done swap is settled before its catalog is
    // read; and instead of the copy, so the act never contacts a registry or signs.
    if options.adopt_served_index.is_some() {
        return adopt_served_indexes(spec, options, &bootstrapped).await;
    }

    // ── Phase 1 — pre-flight, over ALL sources ──────────────────────────────
    //
    // Announced before each source, not after: this loop is several network
    // round trips per source and writes nothing, so a silent one is
    // indistinguishable from a hang.
    let mut sources = Vec::with_capacity(spec.sources.len());
    for (position, source) in spec.sources.iter().enumerate() {
        tracing::info!(
            "[{}/{}] pre-flight source '{}'",
            position + 1,
            spec.sources.len(),
            source.as_name()
        );
        sources.push(prepare_source(spec, source, store, cache_root).await?);
    }

    // Over the union, including sources that short-circuited: a short-circuited
    // source is one already mirrored to these repositories, so dropping it lets
    // another source silently overwrite what a previous run published (C-015).
    let expansions: Vec<ocx_mirror_spec::destination::Expansion> = sources
        .iter()
        .flat_map(|prepared| plan::expansions(&prepared.plan.as_name, &prepared.plan.work))
        .collect();
    ocx_mirror_spec::destination::detect_collisions(&expansions)?;

    // ── Phase 2 — copy, per source in spec order ────────────────────────────
    copy_sources(spec, options, sources, &bootstrapped).await
}

/// Phase 0 (C-044): make `output:` exist, then derive everything keyed on it.
///
/// The `create_dir_all` is **first**, and that is the whole point of the
/// phase. [`cache::locks_dir`] canonicalizes `output:` and
/// `std::fs::canonicalize` fails on a path that does not exist, while
/// `IndexStore`'s own writers create the tree lazily on first write — long
/// after `with_locks_root` has to be computed. Without this line the *first*
/// sync against a fresh destination fails having done nothing at all, and only
/// a test that supplies a genuinely absent `output:` catches it.
///
/// Returns the cache root and lock directory with the store: phase 1 needs the
/// first for [`cache::digest_file`], a staged source builds a store over the
/// second, and deriving either twice invites disagreement about `--cache-dir`.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] (74) when the output directory cannot be
/// created or canonicalized, or the run lock is not acquired.
async fn bootstrap(spec: &RegistrySpec, options: &RegistrySyncOptions) -> Result<Bootstrapped, MirrorError> {
    tokio::fs::create_dir_all(&spec.output).await.map_err(|error| {
        MirrorError::IndexWriteError(format!(
            "cannot create the output directory '{}': {error}",
            spec.output.display()
        ))
    })?;
    let cache_root = cache::cache_root(options.cache_dir.as_deref());
    let locks_dir = cache::locks_dir(&cache_root, &spec.output).await?;
    // `with_locks_root` is mandatory and forgetting it is silent — the default
    // puts the lock directory inside the tree the operator serves and commits.
    let store = index_write::build_index_store(&spec.output, &locks_dir);
    // Held by `Bootstrapped` for the whole run, so a second run against this
    // output waits here, before it recovers, stages or reads anything.
    let run_lock = acquire_run_lock(&locks_dir, ocx_index::SOURCE_LOCK_TIMEOUT).await?;
    Ok(Bootstrapped {
        cache_root,
        locks_dir,
        store,
        _run_lock: run_lock,
    })
}

/// The exclusive lock every run holds on its output tree, from before the
/// start-of-run recovery to the end of the copy, a dry run included.
///
/// Without it two overlapping runs delete each other's live staging directory
/// (recovery removes every `.<as>.stage-*`) and one signs a half-copied tree
/// (CWE-362). The per-source locks the store takes cover one catalog write at a
/// time, not a run. The file lives beside them in the lock directory, never in
/// the served tree.
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] when the lock file cannot be created or
/// another run still holds the lock after `timeout`.
async fn acquire_run_lock(locks_dir: &Path, timeout: std::time::Duration) -> Result<LockedFile, MirrorError> {
    let path = locks_dir.join("run.lock");
    LockedFile::open_exclusive_with_timeout(&path, timeout)
        .await
        .map_err(|error| {
            MirrorError::IndexWriteError(format!(
                "cannot lock '{}' for this run, so another registry sync against the same output is probably still \
                 running: {error}",
                path.display()
            ))
        })
}

/// What phase 0 derives from `output:` and `--cache-dir`.
#[derive(Debug)]
struct Bootstrapped {
    cache_root: PathBuf,
    /// Where every store of this run keeps its locks, the staged ones included.
    locks_dir: PathBuf,
    /// The store over the served tree.
    store: IndexStore,
    /// The run lock; released when the run ends and this is dropped.
    _run_lock: LockedFile,
}

/// `--repair-catalog`, over every source — **ahead of the pre-flight** (C-034).
///
/// Ahead of it, not after: a repaired `c/index.json` is what `should_skip`'s
/// third condition compares against, so repairing later would leave this run
/// re-copying every package the corrupt catalog disagreed about.
///
/// Two things the flag does *not* do:
///
/// - **Nothing at all under `--dry-run`** (C-043, S-019). `regenerate_catalog`
///   rewrites `c/index.json` wholesale, dropping every entry whose root the tree
///   lacks — the single most destructive write this binary makes into a served,
///   committed tree, and `--dry-run`'s own promise is that it writes nothing.
/// - **Nothing for a source whose subtree does not exist yet.** Repair is
///   per-source, so an absent one is not a failure of the *run*: `bootstrap`
///   creates `output:` alone, which makes absence the ordinary state of a first
///   run and of every run that adds a source. `regenerate_catalog` refuses it —
///   correctly, for `ocx index regenerate`, where a repair verb pointed at
///   nothing is a user error — and that refusal is `IndexWriteError` (74), which
///   aborts the whole run having repaired nothing, including the sources that
///   were fine.
///
/// Only the absence is tolerated: the probe fails *closed*, and every other
/// failure of the repair itself still aborts (C-040).
///
/// # Errors
///
/// [`MirrorError::IndexWriteError`] (74) for a local filesystem failure while
/// re-deriving a catalog; [`MirrorError::RepairSignedIndex`] (78) when a
/// source's served tree holds a signed index or a source is `index_copy:
/// verbatim`.
async fn repair_catalogs(
    spec: &RegistrySpec,
    options: &RegistrySyncOptions,
    store: &IndexStore,
) -> Result<(), MirrorError> {
    if !options.repair_catalog {
        return Ok(());
    }
    if options.dry_run {
        // Said, not silent: the operator asked for the repair and is not
        // getting it, and a silent skip is indistinguishable from a repair that
        // found nothing to do.
        tracing::info!("--dry-run: not repairing any catalog, because a dry run writes nothing");
        return Ok(());
    }

    // Before any source is touched: regenerating a catalog under a signature
    // leaves the signature over bytes that no longer exist, and a verbatim
    // source's catalog is the upstream's own bytes, which a repair would
    // replace with a derived one.
    for source in &spec.sources {
        let as_name = source.as_name();
        if source.index_copy == IndexCopy::Verbatim {
            return Err(MirrorError::RepairSignedIndex(format!(
                "source '{as_name}' has 'index_copy: verbatim', so its catalog is the upstream's own bytes and \
                 --repair-catalog would rewrite them; run the sync without --repair-catalog to copy the upstream \
                 index again"
            )));
        }
        if stage::served_index_signed(&spec.output, as_name).await? {
            return Err(MirrorError::RepairSignedIndex(format!(
                "source '{as_name}' serves a signed index (c/index.json.sigstore.json), and --repair-catalog would \
                 rewrite the catalog the signature covers; run a sync with 'unsigned_index: true' to drop the \
                 signature, then --repair-catalog, then sign again with 'index_sign:'"
            )));
        }
    }

    for source in &spec.sources {
        let as_name = source.as_name();
        // The subtree, derived the way `regenerate_catalog` derives it —
        // through `source_config_path`, the one public accessor that exposes
        // it. `<subtree>/config.json` always has a parent; the fallback keeps
        // the impossible branch on the fail-closed side rather than skipping.
        let config_path = store.source_config_path(as_name);
        let subtree = config_path.parent().unwrap_or(&config_path);
        // `unwrap_or(true)` deliberately: a probe that could not answer is not
        // an absence, so the repair runs and raises the real I/O failure.
        if !tokio::fs::try_exists(subtree).await.unwrap_or(true) {
            tracing::info!(
                "nothing to repair for source '{as_name}': '{}' does not exist yet",
                subtree.display()
            );
            continue;
        }

        let outcome = index_write::repair_catalog(store, as_name).await?;
        tracing::info!(
            "repaired the catalog for source '{}': {} roots, {} added, {} corrected, {} removed",
            outcome.source,
            outcome.roots,
            outcome.added.len(),
            outcome.corrected.len(),
            outcome.removed.len()
        );
    }
    Ok(())
}

/// `--adopt-served-index`: record the `c/index.json` each mirror-signed source
/// serves now as the mirror's own, so the next run's seed check accepts it.
///
/// Takes [`Bootstrapped`], so it runs under the run lock. Every source is
/// decided before the first record is written, so a refusal writes nothing; the
/// records are then written one by one, so a write failure can leave earlier
/// sources adopted, and running the act again is safe (they are recognized).
/// Never contacts a registry and never signs; a dry run writes nothing.
///
/// # Errors
///
/// [`MirrorError::AdoptServedIndexRefused`] (78) for a spec with nothing to
/// adopt: no `index_sign`, or a verbatim source.
/// [`MirrorError::ServedIndexUnrecognized`] (65) for a served tree that cannot be
/// adopted as it is: a record naming another digest under the bare flag, a
/// symlink or no catalog, or a named digest no source serves.
/// [`MirrorError::IndexWriteError`] (74) for a local filesystem failure.
async fn adopt_served_indexes(
    spec: &RegistrySpec,
    options: &RegistrySyncOptions,
    bootstrapped: &Bootstrapped,
) -> Result<RegistrySyncReport, MirrorError> {
    use self::cache::Adoption;
    use self::report::{AdoptionOutcome, ServedIndexAdoption};

    let named = options.adopt_served_index.as_deref().unwrap_or_default();
    if spec.index_sign.is_none() {
        return Err(MirrorError::AdoptServedIndexRefused(
            "the spec sets no 'index_sign:', so no source signs its served tree as a seed and there is nothing to \
             adopt; nothing was written"
                .to_owned(),
        ));
    }
    let mut decided = Vec::with_capacity(spec.sources.len());
    let mut refused = None;
    for source in &spec.sources {
        let as_name = source.as_name();
        if source.index_copy == IndexCopy::Verbatim {
            return Err(MirrorError::AdoptServedIndexRefused(format!(
                "source '{as_name}' has 'index_copy: verbatim', so its index is replaced from the upstream's bytes on \
                 every run and there is nothing to adopt; nothing was written"
            )));
        }
        // The dry run skipped the recovery, so the tree it reads may be the one a
        // real run swaps out first.
        if options.dry_run && stage::interrupted_swap_pending(&spec.output, as_name).await? {
            tracing::warn!(
                "--dry-run: source '{as_name}' has a swap an earlier run left half done; a real run completes it \
                 first, so the digest it adopts can differ from the one reported here"
            );
        }
        let record_path = cache::served_catalog_file(&bootstrapped.cache_root, &spec.output, as_name).await?;
        // Read once: these bytes are the ones hashed and recorded.
        let Some(catalog) = stage::served_catalog_for_adoption(&spec.output, as_name).await? else {
            decided.push((as_name, record_path, None, AdoptionOutcome::NothingServed));
            continue;
        };
        let digest = cache::digest_of(&catalog);
        let record = cache::read_served_catalog(&record_path).await?;
        let outcome = match cache::adoption(&record, &digest, named) {
            Adoption::AlreadyRecognized => AdoptionOutcome::AlreadyRecognized,
            Adoption::NotNamed => AdoptionOutcome::NotNamed,
            Adoption::Adopt if options.dry_run => AdoptionOutcome::WouldAdopt,
            Adoption::Adopt => AdoptionOutcome::Adopted,
            Adoption::Refuse(reason) => {
                let subtree = stage::source_dir(&spec.output, as_name);
                refused.get_or_insert(MirrorError::ServedIndexUnrecognized(format!(
                    "source '{as_name}': the served index '{}' is not the one this mirror last published ({reason}; \
                     '{}'), so the flag alone does not adopt it; nothing was written. Move '{}' out of '{}' and run \
                     again to rebuild it from the upstream. {}",
                    subtree.display(),
                    record_path.display(),
                    subtree.display(),
                    spec.output.display(),
                    stage::changed_tree_hint(&subtree, &digest, &record),
                )));
                AdoptionOutcome::AlreadyRecognized
            }
        };
        decided.push((as_name, record_path, Some(digest), outcome));
    }
    // A named digest that matches nothing is a typo or a tree that changed since
    // it was inspected; checked first because it may be the source refused above.
    if let Some(unused) = named
        .iter()
        .find(|name| !decided.iter().any(|(_, _, digest, _)| digest.as_ref() == Some(*name)))
    {
        return Err(MirrorError::ServedIndexUnrecognized(format!(
            "no source serves a catalog with digest {unused}: the served tree is not the one that was checked, so \
             nothing was adopted and nothing was written"
        )));
    }
    if let Some(error) = refused {
        return Err(error);
    }

    let mut report = RegistrySyncReport::default();
    for (as_name, record_path, digest, outcome) in decided {
        if let (AdoptionOutcome::Adopted, Some(digest)) = (outcome, &digest) {
            cache::record_served_catalog(&record_path, std::slice::from_ref(digest)).await?;
            tracing::info!("source '{as_name}': adopted the served index {digest} as this mirror's own");
        }
        report.sources.push(SourceReport {
            as_name: as_name.to_owned(),
            short_circuited: false,
            packages: Vec::new(),
            index: SourceIndexReport {
                served_index_adoption: Some(ServedIndexAdoption { outcome, digest }),
                ..SourceIndexReport::default()
            },
        });
    }
    Ok(report)
}

/// One source after pre-flight — everything phase 2 needs, fetched once.
struct PreparedSource<'spec> {
    source: &'spec RegistrySource,
    plan: SourcePlan,
    /// The pre-flighted index-tree HTTP client (C-016). One per source: it
    /// carries that source's `trusted_hosts` exemptions.
    index_client: reqwest::Client,
    /// The catalog as fetched, byte for byte: what verbatim mode serves.
    catalog_bytes: Vec<u8>,
    /// The upstream signature as fetched; `Some` iff the probe found one.
    signature: Option<Vec<u8>>,
    /// The destination's own `c/index.json`, read **before** any write.
    ///
    /// Deliberately not re-read per package: `should_skip` consults one entry
    /// per package and each package is visited once, so the only entries this
    /// snapshot can be stale about are ones no later comparison reads.
    local_catalog: CatalogIndex,
    /// The source catalog as fetched; the root check compares each root to it.
    catalog: ocx_index::CatalogDocument,
    /// What the upstream index check found. [`index_check::UpstreamIndex::UncheckedAbsent`]
    /// while [`Self::check_failure`] is set, which phase 2 acts on first.
    upstream: index_check::UpstreamIndex,
    /// The source failure the check ended in (`enforce`, a rollback). Phase 2
    /// takes it, so the failure is reported where every other source failure
    /// is, after the pre-flight of every source has finished.
    check_failure: Option<MirrorError>,
    /// The effective check mode, `index_signature` with its default applied.
    level: IndexSignature,
    /// Where this source's index writes and publish record are observed.
    publish_log: IndexPublishLog,
}

/// Phase 1 for one source: client → `config.json` → catalog → plan (C-044).
///
/// Network work only; the filtering and expansion it feeds are pure, which is
/// what lets the whole pre-flight finish for every source before a byte moves.
async fn prepare_source<'spec>(
    spec: &RegistrySpec,
    source: &'spec RegistrySource,
    store: &IndexStore,
    cache_root: &Path,
) -> Result<PreparedSource<'spec>, MirrorError> {
    let as_name = source.as_name();
    let index_client = catalog::build_source_index_client(&source.index, &source.trusted_hosts).await?;

    // C-018's format gate fires here, in phase 1 — so a source declaring a
    // version this ocx cannot read refuses the WHOLE run before any other
    // source has been touched. The document's *bytes* are deliberately
    // dropped: `write_config_json` takes none, because `name_segments` is a
    // fleet-wide name-grammar declaration and copying an upstream's would let
    // it change how every client resolves names against this mirror.
    catalog::fetch_source_config(&index_client, &source.index).await?;
    let (catalog_bytes, catalog_document) = catalog::fetch_source_catalog(&index_client, &source.index).await?;
    // Over the raw bytes, never a re-serialization: the short-circuit compares
    // this against what a previous run recorded, and a round trip through
    // `CatalogDocument` would change the digest of an unchanged source.
    let catalog_digest = Algorithm::Sha256.hash(&catalog_bytes).to_string();

    // The signature probe and the check ride on the catalog just fetched, and
    // both precede every write and the short-circuit.
    let probe = index_check::probe_signature(&index_client, &source.index).await;
    let level = index_check::effective_mode(source);
    let upstream = index_check::check_source(&index_check::IndexCheckInput {
        source,
        as_name,
        catalog_bytes: &catalog_bytes,
        probe: &probe,
        cache_root,
        output: &spec.output,
        now: chrono::Utc::now(),
    })
    .await;
    let (upstream, check_failure) = match upstream {
        Ok(upstream) => (upstream, None),
        Err(error) => (index_check::UpstreamIndex::UncheckedAbsent, Some(error)),
    };
    // Part of the short-circuit key, so a changed mode or a re-signed upstream
    // is never short-circuited past; empty for today's spec shape.
    let signing = served_index::signing_fingerprint(
        spec,
        source,
        level,
        match &probe {
            index_check::SignatureProbe::Present(bytes) => Some(bytes.as_slice()),
            _ => None,
        },
    );
    let short_circuit_key = plan::short_circuit_key(&catalog_digest, &signing);

    let digest_path = cache::digest_file(cache_root, &spec.output, as_name).await?;
    let recorded_digest = cache::read_recorded_digest(&digest_path).await?;
    let local_catalog = store
        .read_source_catalog(as_name)
        .await
        .map_err(|error| {
            MirrorError::IndexWriteError(format!(
                "cannot read the mirrored catalog for source '{as_name}': {error}"
            ))
        })?
        .unwrap_or_default();

    let plan = plan::plan_source(
        spec,
        source,
        as_name,
        &catalog_document.packages,
        &short_circuit_key,
        recorded_digest.as_deref(),
        &local_catalog,
    )?;

    Ok(PreparedSource {
        source,
        plan,
        index_client,
        catalog_bytes,
        signature: match probe {
            index_check::SignatureProbe::Present(bytes) => Some(bytes),
            _ => None,
        },
        local_catalog,
        catalog: catalog_document,
        upstream,
        check_failure,
        level,
        publish_log: IndexPublishLog::default(),
    })
}

/// Phase 2 (C-044): every source in spec order; within a source, up to
/// `concurrency.max_packages` packages at once (`fail_fast` forces one), with
/// the outcomes re-sorted into catalog order for the report.
async fn copy_sources(
    spec: &RegistrySpec,
    options: &RegistrySyncOptions,
    mut sources: Vec<PreparedSource<'_>>,
    bootstrapped: &Bootstrapped,
) -> Result<RegistrySyncReport, MirrorError> {
    // Run-scoped, all three. The semaphore because C-026's memory ceiling is
    // `max_blobs × largest_blob` only while one pool covers the whole run;
    // `mounted_from` because a blob already at the destination is mountable
    // from whichever repository holds it, whatever source put it there; and
    // `mount_warnings` because the suppression is worthless if it resets.
    let blob_semaphore = Arc::new(Semaphore::new(spec.concurrency.max_blobs));
    let mounted_from = Arc::default();
    let mount_warnings = Arc::default();
    let carried_referrers = Arc::default();
    let accepted_writes = Arc::default();
    // One credential resolver for the run: clones share the `Arc<RwLock>` cache
    // (`ensure_source_auth`), so a physical host resolved once is not resolved
    // again by a later package naming the same host.
    let source_auth = ocx_oci::auth::Auth::new();
    // One destination client for the run: `native::Client` clones share the
    // token cache, so per-source clones re-use the destination's bearer token
    // instead of re-running the challenge per source.
    let destination_client = registry_copy::build_destination_client(&spec.target).await?;

    // `--fail-fast` overrides the spec rather than combining with it (C-045),
    // and there is no flag that turns `fail_fast:` back off.
    let fail_fast = options.fail_fast || spec.on_error == OnError::FailFast;

    // Resolved at the first source that serves a mirror-signed index, so a run
    // that publishes none needs no signing material.
    let mut signer: Option<OcxIndexSigner> = None;

    let mut report = RegistrySyncReport::default();
    let mut missing: Vec<(Digest, u64)> = Vec::new();

    'sources: for prepared in &mut sources {
        let check_failure = prepared.check_failure.take();
        let prepared: &PreparedSource<'_> = prepared;
        let mut source_report = SourceReport {
            as_name: prepared.plan.as_name.clone(),
            short_circuited: prepared.plan.short_circuited,
            packages: Vec::new(),
            index: SourceIndexReport::default(),
        };

        // The decision precedes the short-circuit, and precedes every write: a
        // source that fails or is refused here leaves the registry and the
        // served tree as they were, whether or not its catalog changed.
        // `--dry-run` decides too, because a dry run that hides the failure a
        // real run would hit is worthless.
        let as_name = prepared.plan.as_name.as_str();
        // A source failure follows the package rule: fail-fast ends the run
        // with the source's own code, otherwise the source is reported failed
        // and the run goes on.
        if let Some(error) = check_failure {
            // A failure without a slug is not a verdict about the source's
            // index (a filesystem error reading the publish record), so it
            // aborts the run like any other local failure.
            if error.slug().is_none() {
                return Err(error);
            }
            tracing::error!("source '{as_name}' failed its index check: {error}");
            source_report.index = refused_source_report(failed_check_report(&error), &error);
            report.sources.push(source_report);
            // Fail-fast ends the run here, but through the report: it keeps the
            // error for the exit code, as a failed package does.
            if fail_fast {
                report.first_package_error.get_or_insert(error);
                break 'sources;
            }
            continue;
        }
        source_report.index.upstream_index = Some(upstream_report(&prepared.upstream));
        let served_signed = stage::served_index_signed(&spec.output, as_name).await?;
        let served_inputs = ServedIndexInputs::for_source(
            spec,
            prepared.source,
            Verdict::from(&prepared.upstream),
            prepared.level,
            served_signed,
        );
        let mut served = served_index::decide(&served_inputs);
        if let ServedIndex::Refused(refusal) = served {
            let error = refusal.into_error(as_name, &served_inputs);
            tracing::error!("source '{as_name}' refused: {error}");
            source_report.index = refused_source_report(Some(upstream_report(&prepared.upstream)), &error);
            report.sources.push(source_report);
            if fail_fast {
                report.first_package_error.get_or_insert(error);
                break 'sources;
            }
            continue;
        }
        // A mirror-signed source whose signature is missing or nears its end is
        // signed again even when nothing upstream changed, and so is a verbatim
        // source whose served tree lacks the signature the upstream carries; a
        // source in today's spec shape never asks.
        if prepared.plan.short_circuited {
            let signature_usable = served_signed && stage::served_signature_usable(&spec.output, as_name).await;
            let signature_missing = served_signature_missing(served, signature_usable, prepared.signature.is_some());
            if signature_missing && served_signed {
                tracing::warn!(
                    "source '{as_name}': the served signature c/index.json.sigstore.json is not a readable \
                     signature bundle; signing the index again"
                );
            }
            let renew = signature_missing
                || (served == ServedIndex::MirrorSigned
                    && stage::renewal_due(&spec.output, as_name, chrono::Utc::now(), spec.index_expires_in_days())
                        .await?);
            if renew {
                tracing::info!(
                    "source '{as_name}': nothing changed upstream, writing the index again because its served \
                     signature is missing or lapses soon"
                );
                source_report.short_circuited = false;
            } else {
                source_report.index.served_index = Some(ServedIndexReport::Unchanged);
                let mut stop_run = false;
                // A short-circuit skips the copy phase, so an `include` / `exclude` that now leaves no package
                // must still fail the subset source here; a source without `tags` / `platforms` gets `None`.
                if prepared.plan.work.is_empty()
                    && !options.dry_run
                    && let Some(error) = subset::source_selects_nothing(prepared.source, as_name, [])
                {
                    source_report.index.failure = ReportedFailure::of(&error);
                    source_report.index.failure_detail = Some(error.to_string());
                    tracing::error!("source '{as_name}': {error}");
                    if fail_fast {
                        report.first_package_error.get_or_insert(error);
                        stop_run = true;
                    }
                }
                report.sources.push(source_report);
                if stop_run {
                    break 'sources;
                }
                continue;
            }
        }
        if served == ServedIndex::DerivedUnsignedUnreachable {
            tracing::warn!(
                "source '{as_name}': the signature of the upstream index could not be fetched, so whether it is \
                 signed is unknown; syncing as before"
            );
        }
        // Ahead of anything this source writes or stages, so material that
        // cannot be read ends the run before it touches the tree. A dry run
        // resolves it too, to say what a real run would hit, and signs nothing.
        resolve_index_signer(spec, served, &mut signer)?;
        // Built ahead of anything the source's run writes or stages: past the
        // stage only the copy block below can abort, and it discards the stage
        // on its way out.
        let context = CopyContext {
            source_index: source_read_seam(&prepared.source.trusted_hosts),
            source_client: registry_copy::build_source_client(prepared.source).await?,
            source_auth: source_auth.clone(),
            destination_client: destination_client.clone(),
            blob_semaphore: Arc::clone(&blob_semaphore),
            max_retries: spec.concurrency.max_retries,
            canonical_tags: spec.canonical_tags,
            mounted_from: Arc::clone(&mounted_from),
            mount_warnings: Arc::clone(&mount_warnings),
            // Over the same client the rest of the destination goes through,
            // so it inherits the timeouts and the plain-HTTP policy
            // `build_destination_client` resolved rather than picking its own.
            destination_transport: ocx_oci::client::native_transport(
                destination_client.clone(),
                ocx_oci::auth::Auth::new(),
            ),
            // Per source rather than per run only because `CopyContext` is:
            // one destination registry per run, so every source's probe would
            // reach the same verdict, and the extra request is one per source.
            referrer_destination: tokio::sync::OnceCell::new(),
            carried_referrers: Arc::clone(&carried_referrers),
            accepted_writes: Arc::clone(&accepted_writes),
        };

        // No window serves a new catalog beside an old signature.
        let signature_removed = served_signed
            && matches!(
                served,
                ServedIndex::DerivedUnsigned | ServedIndex::DerivedUnsignedUnreachable
            )
            && !options.dry_run;
        if signature_removed {
            stage::remove_stale_signature(&spec.output, as_name).await?;
        }

        // A dry run writes nothing, so it never stages; it only says whether a
        // real run would refuse the served tree as a seed.
        let seed_guard = stage::seed_guard(&served, &bootstrapped.cache_root, &spec.output, as_name).await?;
        let staged = if options.dry_run {
            match &seed_guard {
                Some(guard) => {
                    stage::check_served_seed(&spec.output, as_name, guard).map(|()| (OutputTarget::InPlace, None))
                }
                None => Ok((OutputTarget::InPlace, None)),
            }
        } else {
            stage::output_target(&served, &spec.output, as_name, seed_guard).await
        };
        let (target, seed_digest) = match staged {
            Ok(staged) => staged,
            // A verdict on this source's served tree, like a refused index: the
            // source fails and the run goes on unless it is fail-fast.
            Err(error @ MirrorError::ServedIndexUnrecognized(_)) => {
                tracing::error!("source '{as_name}' refused its served tree as a seed: {error}");
                source_report.index = refused_source_report(Some(upstream_report(&prepared.upstream)), &error);
                report.sources.push(source_report);
                if fail_fast {
                    report.first_package_error.get_or_insert(error);
                    break 'sources;
                }
                continue;
            }
            Err(error) => return Err(error),
        };
        // A staged source writes its packages into the stage, through a store
        // that shares this run's lock directory.
        let staged_store;
        let source_store = match &target {
            OutputTarget::InPlace => &bootstrapped.store,
            OutputTarget::Staging(_) => {
                staged_store = index_write::build_index_store(target.write_root(&spec.output), &bootstrapped.locks_dir);
                &staged_store
            }
        };

        let mut source_failed = false;
        let package_count = prepared.plan.work.len();
        // `fail_fast` promises that nothing after the first failure is copied,
        // and no fan-out can keep that promise: whatever is in flight has
        // already been sent. Width 1 *is* the promise, so the flag chooses the
        // sequential path rather than being checked inside a concurrent one.
        let width = if fail_fast { 1 } else { spec.concurrency.max_packages };

        // One block, so every `?` of the copy leaves through the arm below,
        // which discards the stage: no abort after the stage exists can leave
        // it behind, and the served tree is as it was.
        let copied: Result<(Vec<PackageOutcomeRow>, bool), MirrorError> = async {
            let mut outcomes: Vec<PackageOutcomeRow> = Vec::new();
            let mut stopped_early = false;
            if width == 1 {
                for (position, package) in prepared.plan.work.iter().enumerate() {
                    let row = copy_one_package(
                        spec,
                        options,
                        prepared,
                        package,
                        source_store,
                        &context,
                        Progress {
                            position,
                            count: package_count,
                        },
                    )
                    .await?;
                    let failed = matches!(row.step, PackageStep::Failed(_));
                    outcomes.push(row);
                    if failed && fail_fast {
                        stopped_early = true;
                        break;
                    }
                }
            } else {
                // `buffer_unordered`, not `buffered`: `buffered` holds a slot for a
                // package that finished but has not been yielded, so on the ordinary
                // incremental sweep — where most packages short-circuit in one root
                // fetch and a few copy for minutes — the finished skips pin the head
                // slots and the effective width collapses toward 1, which is the one
                // workload `max_packages` exists to speed up. Completion-order
                // yielding is fine because the fold sorts on `position` below; a
                // package's cost is round trips against two registries, and this
                // moves no memory ceiling, because the blob pool above is run-scoped.
                outcomes = futures::stream::iter(prepared.plan.work.iter().enumerate().map(|(position, package)| {
                    let context = &context;
                    async move {
                        copy_one_package(
                            spec,
                            options,
                            prepared,
                            package,
                            source_store,
                            context,
                            Progress {
                                position,
                                count: package_count,
                            },
                        )
                        .await
                    }
                }))
                .buffer_unordered(width)
                .try_collect()
                .await?;
                // Completion order → catalog order, so the report reads the way the
                // catalog does regardless of which package finished first.
                outcomes.sort_by_key(|row| row.position);
            }
            Ok((outcomes, stopped_early))
        }
        .await;
        let (outcomes, mut stopped_early) = match copied {
            Ok(copied) => copied,
            Err(error) => {
                discard_stage(&target, &spec.output, as_name).await;
                return Err(error);
            }
        };

        // Every root the copy fetched, for the verbatim tree: only a verbatim
        // source's packages carry one.
        let mut roots = BTreeMap::new();
        for mut row in outcomes {
            source_failed |= matches!(row.step, PackageStep::Failed(_));
            if let Some(root) = row.tally.root.take() {
                roots.insert(row.name.clone(), root);
            }
            missing.extend(row.tally.missing);
            // Catalog order, so under fail-fast it is the package that stopped the run.
            if let Some(error) = row.tally.error.take() {
                report.first_package_error.get_or_insert(error);
            }
            let mut package = package_report(&row.name, row.step, row.tally.stats);
            package.resign = row.tally.resign;
            package.tags_skipped = row.tally.tags_skipped;
            source_report.packages.push(package);
        }

        // Row 3's incomplete case is known only now, after the copy and before
        // any index write.
        if source_failed || stopped_early {
            served = served_index::decide(&served_inputs.with_incomplete(true));
        }
        // A staged source that failed is discarded below, so its served tree
        // is untouched; an in-place one wrote as it went.
        source_report.index.served_index = Some(if source_failed && matches!(target, OutputTarget::Staging(_)) {
            ServedIndexReport::Unchanged
        } else {
            served_report(served)
        });
        if served == ServedIndex::VerbatimIncomplete {
            let failed = source_report
                .packages
                .iter()
                .filter(|package| package.outcome == PackageOutcome::Failed)
                .count();
            let error = served_index::verbatim_incomplete_error(as_name, failed);
            source_report.index.failure = ReportedFailure::of(&error);
            source_report.index.failure_detail = Some(error.to_string());
        }

        // A subset that left every package of the source nothing publishes nothing:
        // the stage is discarded below, and an in-place source has written no package
        // (an empty package returns before `write_package`, and `publish_source`
        // below does not run for a failed source). A dry run leaves the platform
        // subset unevaluated, so it never gets here.
        if !stopped_early && !options.dry_run {
            let packages = source_report
                .packages
                .iter()
                .map(|package| (package.outcome, package.resign.failure.map(|failure| failure.slug)));
            if let Some(error) = subset::source_selects_nothing(prepared.source, as_name, packages) {
                source_failed = true;
                // The removal above is not undone: the tree now serves its catalog unsigned.
                source_report.index.served_index = Some(if signature_removed {
                    ServedIndexReport::DerivedUnsigned
                } else {
                    ServedIndexReport::Unchanged
                });
                source_report.index.failure = ReportedFailure::of(&error);
                source_report.index.failure_detail = Some(error.to_string());
                tracing::error!("source '{as_name}': {error}");
                // The stop below discards the stage and pushes the report.
                if fail_fast {
                    report.first_package_error.get_or_insert(error);
                    stopped_early = true;
                }
            }
        }

        // Nothing is published for a source with a failure, and a failure that
        // stopped the run (`stopped_early`) is one of them.
        if source_failed {
            discard_stage(&target, &spec.output, as_name).await;
        }
        if stopped_early {
            report.sources.push(source_report);
            break 'sources;
        }

        // C-039: the recorded digest means "a fully successful run mirrored
        // this exact catalog", so a failed source records nothing and the next
        // run re-compares. Per source, and never under `--dry-run` (C-043). The
        // writer swaps a staged tree in and records once, after its last write
        // (C-112).
        if !source_failed && !options.dry_run {
            let verbatim = (served == ServedIndex::Verbatim).then(|| VerbatimTree {
                catalog: prepared.catalog_bytes.clone(),
                signature: prepared.signature.clone(),
                roots,
            });
            let published = serve::publish_source(&ServedIndexPublish {
                as_name,
                output: &spec.output,
                cache_root: &bootstrapped.cache_root,
                catalog_digest: &prepared.plan.cache_record,
                served,
                inputs: &served_inputs,
                upstream: &prepared.upstream,
                target: &target,
                spec,
                log: &prepared.publish_log,
                source_registry: &prepared.source.registry,
                signer: signer.as_ref().map(|signer| signer as &dyn IndexSigner),
                verbatim: verbatim.as_ref(),
                seed_digest,
            })
            .await;
            if let Err(error) = published {
                // The writer discarded the stage; a slugged failure is a
                // verdict on this source's index. One without a slug (a local
                // write, a signer that did not run) aborts, as the check's does:
                // `has_failures` reads the slug, so a source failure without one
                // would exit 0.
                if error.slug().is_none() {
                    return Err(error);
                }
                tracing::error!("source '{as_name}' could not publish its index: {error}");
                source_report.index.served_index = Some(ServedIndexReport::Unchanged);
                source_report.index.failure = ReportedFailure::of(&error);
                source_report.index.failure_detail = Some(error.to_string());
                if fail_fast {
                    report.first_package_error.get_or_insert(error);
                }
            }
        }
        report.sources.push(source_report);
        // Nothing after the source that failed is touched under fail-fast.
        if fail_fast && report.first_package_error.is_some() {
            break 'sources;
        }
    }

    report.counters = counters(&report.sources);
    if options.dry_run {
        // De-duplicated across the whole run, not per package: a blob two
        // packages share is uploaded once and mounted thereafter.
        report.estimated_bytes = Some(plan::dry_run_byte_estimate(&missing));
    }
    Ok(report)
}

/// One package's result as the fold below consumes it.
///
/// Carries its catalog `position` because the concurrent path yields in
/// completion order (`buffer_unordered`), and the report must read back in
/// catalog order — the fold sorts on this. The dry-run `missing` list is per
/// package rather than one shared `Vec`: with packages in flight together there
/// is no shared `&mut` to write into, and folding after the sort keeps the
/// estimate independent of which package finished first.
struct PackageOutcomeRow {
    /// Index into `prepared.plan.work` — the catalog order to restore.
    position: usize,
    /// The catalog key.
    name: String,
    /// What the pass did.
    step: PackageStep,
    /// Everything the pass accumulated besides its outcome.
    tally: PackageTally,
}

/// What one package's pass accumulates alongside its [`PackageStep`].
///
/// One sink rather than two out-parameters: both are filled by the same walk
/// over the same tags and read together at the same place, and threading them
/// separately is what pushed `sync_package` past the argument ceiling.
#[derive(Default)]
struct PackageTally {
    /// Descriptors a `--dry-run` measured for this package (C-043).
    missing: Vec<(Digest, u64)>,
    /// What the copy moved, including the three signature counters C-064
    /// carries all the way into both report renderings.
    stats: registry_copy::CopyStats,
    /// Whether the package was re-signed, and its own failure class.
    resign: report::ResignReport,
    /// The upstream root as fetched and held to the catalog, kept only for a
    /// verbatim source — whose index serves it byte for byte — and for every
    /// such package, a skipped one included.
    root: Option<Vec<u8>>,
    /// The slugged failure behind [`PackageStep::Failed`], kept for the exit code.
    error: Option<MirrorError>,
    /// Tags `platforms:` skipped.
    tags_skipped: usize,
}

/// One package's copy, with the progress line that announces it.
///
/// Extracted from the loop so the sequential and concurrent paths run the
/// same body — the only difference between them is how many are in flight.
/// Where a package sits in its source's work list — `position` of `count`,
/// zero-based — carried as one value because the two are always passed and read
/// together (the progress line, and the report re-sort key).
#[derive(Clone, Copy)]
struct Progress {
    position: usize,
    count: usize,
}

async fn copy_one_package(
    spec: &RegistrySpec,
    options: &RegistrySyncOptions,
    prepared: &PreparedSource<'_>,
    package: &PackageWork,
    store: &IndexStore,
    context: &CopyContext,
    progress: Progress,
) -> Result<PackageOutcomeRow, MirrorError> {
    // Before the copy, not after it: the existing per-tag line at
    // `tag_failure` reports a package that already finished, and a
    // multi-gigabyte one spends its whole transfer between the two.
    // `package.name` is `{:?}`: it is a catalog key straight off the source's
    // index, and under a `{upstream_*}` template it never reaches the OCI
    // grammar guard, so a key carrying a newline or an escape would otherwise
    // forge lines in the CI log an operator reads (CWE-117).
    tracing::info!(
        "[{}/{}] {}/{:?}",
        progress.position + 1,
        progress.count,
        prepared.plan.as_name,
        package.name
    );
    let mut tally = PackageTally::default();
    let step = sync_package(spec, options, prepared, package, store, context, &mut tally).await?;
    Ok(PackageOutcomeRow {
        position: progress.position,
        name: package.name.clone(),
        step,
        tally,
    })
}

/// What one package's pass did.
enum PackageStep {
    /// Content transferred (or, under `--dry-run`, measured) and the root
    /// written.
    Copied,
    /// Already at the destination with matching tag→digest pairs (C-032).
    Skipped,
    /// The `tags:` or `platforms:` subset left the package no tag this run and
    /// the upstream offers nothing near what `platforms:` names. Nothing was
    /// written for it; the message says why.
    Excluded(String),
    /// One or more aggregating failures; the message names each.
    Failed(String),
}

/// Parses an index root's `repository` pointer (`oci://host/path`), mapping
/// the refusal into `ocx_index`'s own [`ocx_index::error::Error::MalformedPhysicalRef`]
/// so it composes with [`ocx_index::IndexStore::read_root_uncatalogued`]'s
/// `repository_check` closure contract — the same mapping `ocx_index` applies
/// to its own root reads, reproduced here because that helper is crate-private.
fn parse_repository_pointer(value: &str) -> ocx_index::error::Result<OciIdentifier> {
    OciIdentifier::parse_repository_pointer(value).map_err(|_| ocx_index::error::Error::MalformedPhysicalRef {
        value: value.to_string(),
    })
}

/// Mirror one package (C-044's phase 2 body).
///
/// The write order is C-030's visibility guarantee and is not negotiable:
/// dispatch objects → description objects → merge → rewrite → open the
/// transaction → root → commit → prune → `config.json`. `root exists ⇒ its
/// objects exist` (the README/logo its `desc` names included, C-048), the prune
/// after the commit so no published root ever names an object it removed, and
/// `config.json` after the commit because it re-acquires the same source lock
/// rather than inheriting the transaction's — the inverted order
/// self-deadlocks.
///
/// # Errors
///
/// Only C-040's whole-run abort class. An aggregating failure comes back as
/// [`PackageStep::Failed`].
async fn sync_package(
    spec: &RegistrySpec,
    options: &RegistrySyncOptions,
    prepared: &PreparedSource<'_>,
    package: &PackageWork,
    store: &IndexStore,
    context: &CopyContext,
    tally: &mut PackageTally,
) -> Result<PackageStep, MirrorError> {
    let as_name = &prepared.plan.as_name;
    let source = prepared.source;

    let (root_bytes, source_root) =
        catalog::fetch_source_root(&prepared.index_client, &source.index, &package.name).await?;
    // The root is held to the catalog entry before anything else reads it. A
    // failure with a slug is this package's, anything else aborts.
    if let Err(error) = catalog::check_fetched_root(&catalog::RootCheck {
        catalog: &prepared.catalog,
        level: prepared.level,
        package: &package.name,
        root_bytes: &root_bytes,
        today_shape: served_index::is_today_shape(spec, source),
    }) {
        return package_failure(error, tally);
    }
    // Ahead of the skip decision: a verbatim index serves the roots of the
    // packages this run skipped as well.
    if source.index_copy == IndexCopy::Verbatim {
        tally.root = Some(root_bytes.clone());
    }
    // C-017, before any registry request for this package.
    catalog::validate_root_host(&source_root, &source.trusted_hosts, &ocx_oci::ssrf::proxy_rules()).await?;

    // `read_root_uncatalogued`, never `read_root`: the latter opens its own
    // `begin_catalog_transaction` on a straddle, which self-deadlocks against
    // the one this function is about to take.
    //
    // `Ok(None)` (a first publish) and `Err` are **not** collapsed (C-047):
    // reading a corrupt root as "absent" would degrade the tag union to this
    // run's confirmed set and delete every tag a previous run mirrored.
    let local_root = match store
        .read_root_uncatalogued(as_name, &package.name, |root| {
            parse_repository_pointer(&root.repository).map(|_| ())
        })
        .await
    {
        Ok(local_root) => local_root,
        Err(error) => {
            return Ok(PackageStep::Failed(format!(
                "cannot read the mirrored root document: {error}"
            )));
        }
    };

    // Only the selected tags decide a skip, so a narrowed `tags:` does not
    // re-copy forever and a widened one copies the new tags.
    let selected_root = subset::selected_root(source, &source_root);
    // A package mirrored before `resign:` was set, or one whose signing never finished, names
    // only the upstream's publishers and would otherwise pass the skip: never re-signed.
    let resign_done = spec.resign.as_ref().is_none_or(|resign| {
        local_root
            .as_ref()
            .is_some_and(|read| resign::names_publisher(&read.bytes, &resign.publisher))
    });
    // shortcut: a `platforms:` source re-walks every run, because the local root names the subset's
    // digests and the upstream's cannot be compared with them; the copy is idempotent and checks
    // blob existence, so the cost is the registry reads, not a re-push. Upgrade: record the upstream
    // content a subset was cut from.
    // An empty selection is never "current": `should_skip` compares it with nothing and would pass,
    // and the package must reach the empty-package verdict instead.
    let current = source.platforms.is_none()
        && !(source.tags.is_some() && selected_root.tags.is_empty())
        && index_write::should_skip(
            &package.name,
            &root_bytes,
            &selected_root,
            local_root.as_ref(),
            &prepared.local_catalog,
            spec.resign.as_ref().map(|resign| &resign.publisher),
        );
    if resign_done && current {
        return Ok(PackageStep::Skipped);
    }

    let destination_root = local_root.as_ref().map(|read| read.bytes.as_slice());

    // Re-parsed rather than threaded out of `validate_root_host`, so that
    // function stays the single SSRF guard on this path instead of doubling as
    // an accessor.
    let source_location = OciIdentifier::parse_repository_pointer(&source_root.repository).map_err(|error| {
        MirrorError::SourceError(format!(
            "source root for '{}' has an unusable repository pointer: {error}",
            package.name
        ))
    })?;
    let source_registry = source_location.registry().to_string();
    let source_repository = source_location.repository().to_string();

    // A `{upstream_host}`/`{upstream_repository}` template expands here and
    // nowhere else — the plan phase holds the catalog key alone, and this is
    // the first line at which the upstream reference exists. Its refusal is one
    // package's failure (C-040): an upstream pointer that cannot be composed
    // into a path is that upstream's fault, not the spec's, and aborting would
    // let any source end a whole run.
    let destination = match &package.destination {
        PlannedDestination::Resolved(resolved) => resolved.clone(),
        PlannedDestination::FromUpstream => {
            let upstream = ocx_mirror_spec::destination::Upstream {
                host: &source_registry,
                repository: &source_repository,
            };
            match plan::resolve_upstream(spec, as_name, &package.name, upstream) {
                Ok(resolved) => resolved,
                // `resolve_upstream` composes the upstream reference into a path
                // and reaches no registry or disk, so every failure it can
                // return is that one pointer's fault — a per-package failure
                // (C-040), never a run abort. Classified by the call rather than
                // the variant so a future change to its error type cannot
                // silently promote one bad root into a whole-run abort.
                Err(MirrorError::SpecInvalid(messages)) => return Ok(PackageStep::Failed(messages.join("; "))),
                Err(other) => return Ok(PackageStep::Failed(other.to_string())),
            }
        }
    };

    if let Some(pointer) = destination.pointer.as_deref() {
        index_write::warn_on_pointer_drift(destination_root, &package.name, pointer);
    }

    // Seed the source client for the host the pointer names, before the first
    // request addressed to it. `build_source_client` seeded the *logical*
    // `registry:`; everything below dials this one. A real credential is
    // resolved only for a host the operator named — the source's `registry:`
    // or a `trusted_hosts` entry — because the physical host comes from the
    // upstream root and a lookalike could otherwise slug-collide onto the
    // operator's credential (see `ensure_source_auth`).
    let credentialed_hosts: Vec<&str> = std::iter::once(source.registry.as_str())
        .chain(source.trusted_hosts.iter().map(String::as_str))
        .collect();
    registry_copy::ensure_source_auth(context, &source_registry, &credentialed_hosts).await?;

    // The mirror image of the drift warning above, and mutually exclusive with
    // it: under a rewrite the published pointer is ours and drift is the risk,
    // under preserve it is upstream's and reachability is. Placed here rather
    // than in the plan phase because the upstream repository only exists once
    // the root has been fetched — plan time sees the catalog key alone.
    if destination.pointer.is_none() {
        ocx_mirror_spec::destination::warn_on_mirror_path_mismatch(
            &package.name,
            &source_registry,
            &source_repository,
            &destination.physical_repository,
        );
    }

    // The README/logo the root's `desc` names, from the source tree — **before
    // a single blob moves**, so a root naming an object the tree does not
    // serve fails its package here, for a few KB, rather than after a
    // multi-gigabyte copy it would then refuse to publish. A root published
    // without the objects it names is the dangling reference the catalog
    // refuses (ocx-mirror#68/#69), so on a refusal nothing is written to the
    // tree at all and the next ordinary run retries. Deliberately ahead of the
    // `--dry-run` split too: it is a read, and a dry run that reports the
    // failure a real run would hit is the one worth having.
    //
    // Two classes (C-040), told apart by variant the way `write_failure` does:
    // `ExecutionFailed` is the source's own bytes refusing to validate — one
    // package's failure, never the run's — and anything else is a read that
    // did not answer, which aborts.
    let description_objects =
        match catalog::fetch_description_objects(&prepared.index_client, &source.index, &package.name, &root_bytes)
            .await
        {
            Ok(objects) => objects,
            Err(MirrorError::ExecutionFailed(messages)) => {
                return Ok(PackageStep::Failed(format!(
                    "description objects: {}",
                    messages.join("; ")
                )));
            }
            Err(other) => return Err(other),
        };

    let mut confirmed = BTreeSet::new();
    let mut objects: BTreeMap<Digest, Vec<u8>> = BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    // Tags whose content is a platform-subset image index, tag -> its digest;
    // the root is written pointing at these.
    let mut replaced: BTreeMap<String, Digest> = BTreeMap::new();
    // Upstream content already copied, -> the digest `objects` holds it under:
    // its own, or the subset index's that replaced it.
    let mut held: BTreeMap<Digest, Digest> = BTreeMap::new();

    let policy = if spec.publish_tags {
        registry_copy::TagPolicy::Publish
    } else {
        registry_copy::TagPolicy::DigestOnly
    };

    // Before any destination write: nothing is copied for a package whose
    // upstream does not verify. A failure with a slug is the
    // package's; anything else did not answer and aborts.
    let resign_request = spec.resign.as_ref().map(|resign| resign::ResignRequest {
        resign,
        upstream: &prepared.upstream,
        root_bytes: &root_bytes,
        package: &package.name,
        tags: &source_root.tags,
        source,
        source_registry: &source_registry,
        source_repository: &source_repository,
        destination_repository: &destination.physical_repository,
        destination_registry: &spec.target.registry,
        context,
    });
    let resign_plan = match &resign_request {
        None => None,
        Some(request) => match resign::verify_before_copy(request).await {
            Ok(plan) => plan,
            Err(error) => return package_failure(error, tally),
        },
    };

    // Nothing to re-sign (no platform manifest to verify) leaves the root never naming the
    // publisher, so `resign_done` can never turn true for it. A package otherwise current has
    // nothing the mirror could sign: it is done, not re-copied every run.
    if current && resign_request.is_some() && resign_plan.is_none() {
        return Ok(PackageStep::Skipped);
    }

    // What `platforms:` leaves of each tag's image index for the copy to walk.
    let platform_filter = subset::platform_filter(source)?;
    // What the subset left out, for the verdict on a package it leaves nothing.
    let mut unselected = 0usize;
    let mut skipped_offered: Vec<ocx_oci::Platform> = Vec::new();

    for entry in registry_copy::tag_copy_plan(&source_root.tags) {
        if !subset::is_selected(source, &entry.tag) {
            unselected += 1;
            continue;
        }
        let source_reference =
            Reference::with_tag(source_registry.clone(), source_repository.clone(), entry.tag.clone());
        let destination_reference = policy.address(
            &spec.target.registry,
            &destination.physical_repository,
            &entry.tag,
            &entry.content,
        );

        // Before the dry-run split, so an estimate leaves out what the copy
        // would skip too.
        match subset::skip_before_copy(source, &source_reference, &entry.content, context).await {
            Ok(Some(skip)) => {
                tracing::warn!("skipped {:?} tag {:?}: {}", package.name, entry.tag, skip.reason);
                tally.tags_skipped += 1;
                skipped_offered.extend(skip.offered);
                continue;
            }
            Err(error) => {
                failures.push(format!("tag {:?}: {error}", entry.tag));
                continue;
            }
            Ok(None) => {}
        }

        if options.dry_run {
            match registry_copy::missing_descriptors_for(
                &source_reference,
                &destination_reference,
                &entry.content,
                context,
                &platform_filter,
            )
            .await
            {
                Ok(descriptors) => tally.missing.extend(descriptors),
                Err(error) => failures.push(tag_failure(&entry.tag, error)?),
            }
            continue;
        }

        // `objects` holds one verified manifest body per distinct digest it was
        // published under, so a hit means an earlier tag of this package already
        // brought every byte this one names over. All that is left is to point
        // the tag at it — and under `DigestOnly` not even that. A subset
        // replaced the earlier tag's content, so this one's root points there too.
        if let Some((digest, bytes)) = already_copied(&held, &objects, &entry.content) {
            let tagged = match policy {
                registry_copy::TagPolicy::Publish => {
                    registry_copy::tag_manifest(&destination_reference, bytes, context).await
                }
                registry_copy::TagPolicy::DigestOnly => Ok(()),
            };
            match tagged {
                Ok(()) => {
                    tracing::info!(
                        "copied {:?} tag {:?}: content already copied for an earlier tag",
                        package.name,
                        entry.tag
                    );
                    if *digest != entry.content {
                        replaced.insert(entry.tag.clone(), digest.clone());
                    }
                    confirmed.insert(entry.tag.clone());
                }
                Err(error) => failures.push(tag_failure(&entry.tag, error)?),
            }
            continue;
        }

        let copied = registry_copy::copy_manifest_tree(
            &source_reference,
            &destination_reference,
            &entry.content,
            context,
            &platform_filter,
        )
        .await;
        // A platform subset replaces the tag's content with the image index it
        // pushed, or drops the tag.
        let upstream_content = entry.content.clone();
        let (entry, copied) = match copied {
            Ok((stats, bytes)) => {
                match subset::subset_platforms(source, &entry, &bytes, &destination_reference, context).await {
                    Ok(PlatformSubset::Unchanged) => (entry, Ok((stats, bytes))),
                    Ok(PlatformSubset::Replaced { content, object }) => {
                        replaced.insert(entry.tag.clone(), content.clone());
                        (registry_copy::TagCopyPlan { content, ..entry }, Ok((stats, object)))
                    }
                    Ok(PlatformSubset::Skipped(skip)) => {
                        tracing::warn!("skipped {:?} tag {:?}: {}", package.name, entry.tag, skip.reason);
                        tally.tags_skipped += 1;
                        skipped_offered.extend(skip.offered);
                        continue;
                    }
                    Err(error) => {
                        failures.push(format!("tag {:?}: {error}", entry.tag));
                        continue;
                    }
                }
            }
            Err(error) => (entry, Err(error)),
        };
        record_tag(
            &package.name,
            &entry,
            copied,
            &mut confirmed,
            &mut objects,
            &mut failures,
            &mut tally.stats,
        )?;
        // Only a tag that joined the confirmed set landed its content.
        if confirmed.contains(&entry.tag) {
            held.insert(upstream_content, entry.content.clone());
        }
    }

    if options.dry_run {
        // C-043 writes nothing at all — no objects, no root, no catalog entry,
        // no cache digest.
        return Ok(finish(failures));
    }

    // The subset left the package no tag: nothing is signed, described or written
    // for it, so a root an earlier run served stays as it is. A near miss is the
    // filter's fault and fails the package; anything else is the operator's exclusion.
    // A source that sets neither key mirrors a tagless package as it always did.
    if confirmed.is_empty() && failures.is_empty() && (source.tags.is_some() || source.platforms.is_some()) {
        return match subset::classify_empty(&package.name, source, &platform_filter, &skipped_offered, unselected) {
            subset::EmptyPackage::NearMiss(error) => package_failure(error, tally),
            subset::EmptyPackage::Excluded(reason) => Ok(PackageStep::Excluded(reason)),
        };
    }

    // Sign the copy, then prove the signature verifies as
    // `resign.publisher` before the root names that publisher.
    if let (Some(request), Some(plan)) = (&resign_request, &resign_plan) {
        // Only what a confirmed tag pushed: the plan covers every selected tag, and a
        // tag the copy skipped or failed has nothing on the destination to sign.
        let pushed = held
            .values()
            .filter_map(|digest| objects.get(digest).map(|bytes| (digest, bytes.as_slice())));
        let confirmed_plan = resign::retain_confirmed(plan.clone(), pushed, &platform_filter);
        match resign::sign_after_copy(request, &confirmed_plan).await {
            Ok(outcome) => tally.resign.resigned = outcome.signed > 0,
            Err(error) => return package_failure(error, tally),
        }
    }

    if let Err(error) = registry_copy::copy_description(
        &Reference::with_tag(source_registry, source_repository, DESCRIPTION_TAG.to_string()),
        &Reference::with_tag(
            spec.target.registry.clone(),
            destination.physical_repository.clone(),
            DESCRIPTION_TAG.to_string(),
        ),
        policy,
        context,
    )
    .await
    {
        failures.push(tag_failure(DESCRIPTION_TAG, error)?);
    }

    // Nothing landed and nothing was published before, so there is no root to
    // write that would not be a lie: an empty `tags{}` root advertises a
    // package the mirror does not hold, and it satisfies `should_skip`'s
    // conditions 1 and 3 forever after. The next ordinary run retries.
    if !failures.is_empty() && confirmed.is_empty() && local_root.is_none() {
        return Ok(finish(failures));
    }

    if let Err(error) = write_package(
        store,
        PublishTarget {
            as_name,
            name: &package.name,
            pointer: destination.pointer.as_deref(),
            log: &prepared.publish_log,
            replaced: &replaced,
            // Only a package that was verified and re-signed names the
            // mirror's publisher.
            resign_publisher: resign_plan
                .as_ref()
                .and(spec.resign.as_ref())
                .map(|resign| &resign.publisher),
        },
        &root_bytes,
        destination_root,
        &confirmed,
        &objects,
        &description_objects,
    )
    .await
    {
        failures.push(write_failure(error)?);
    }

    Ok(finish(failures))
}

/// The digest and body a package already holds for `content`, an upstream
/// digest: the content itself, or the platform-subset index that replaced it.
fn already_copied<'a>(
    held: &'a BTreeMap<Digest, Digest>,
    objects: &'a BTreeMap<Digest, Vec<u8>>,
    content: &Digest,
) -> Option<(&'a Digest, &'a [u8])> {
    let digest = held.get(content)?;
    Some((digest, objects.get(digest)?.as_slice()))
}

/// Fold one tag's copy result into the confirmed set, the dispatch objects and
/// the failure list — **the only place C-047's `confirmed` gains a member**.
///
/// The whole of C-047's wiring is the one branch below: a tag joins
/// `confirmed` on `Ok` and on nothing else. Hand [`index_write::merge_root_tags`]
/// the source root's `tags{}` instead of this set and every one of WP-11's
/// unit tests still passes, while a partial run publishes tags whose content
/// was never copied — and the next run's union makes that permanent. It is
/// extracted rather than left inline in the loop precisely so the branch is
/// reachable from a test without a registry.
///
/// `objects` is keyed by digest, so two tags pointing at the same dispatch
/// object write it once.
///
/// Both `package` and `entry.tag` are `{:?}`-formatted (CWE-117): the key is a
/// catalog key and the tag comes straight out of the same upstream root's
/// `tags{}`, and neither has passed a charset guard on the way into a log an
/// operator reads.
///
/// # Errors
///
/// C-040's whole-run abort class, via [`tag_failure`].
fn record_tag(
    package: &str,
    entry: &registry_copy::TagCopyPlan,
    copied: Result<(registry_copy::CopyStats, Vec<u8>), CopyError>,
    confirmed: &mut BTreeSet<String>,
    objects: &mut BTreeMap<Digest, Vec<u8>>,
    failures: &mut Vec<String>,
    totals: &mut registry_copy::CopyStats,
) -> Result<(), MirrorError> {
    match copied {
        Ok((stats, bytes)) => {
            tracing::info!(
                "copied {package:?} tag {:?}: {} manifest(s), {} blob(s) skipped, {} mounted, {} uploaded \
                 ({} bytes), {} referrer(s), {} cosign tag(s), {} cosign tag conflict(s)",
                entry.tag,
                stats.manifests,
                stats.blobs_skipped,
                stats.blobs_mounted,
                stats.blobs_uploaded,
                stats.bytes_uploaded,
                stats.referrers_copied,
                stats.cosign_tags_copied,
                stats.cosign_tag_conflicts
            );
            totals.merge(stats);
            confirmed.insert(entry.tag.clone());
            objects.insert(entry.content.clone(), bytes);
        }
        Err(error) => failures.push(tag_failure(&entry.tag, error)?),
    }
    Ok(())
}

/// Which subtree, which package, and the pointer its root must carry — the
/// identity half of one publish.
///
/// A struct rather than three parameters: [`write_package`] already carries
/// four byte-level arguments, and these three travel together everywhere.
struct PublishTarget<'a> {
    /// The source's `as:` value — its output subtree.
    as_name: &'a str,
    /// The catalog key.
    name: &'a str,
    /// The `oci://` pointer to write, or `None` to republish the source's own.
    pointer: Option<&'a str>,
    /// Tags whose content a platform subset replaced, tag -> new digest.
    replaced: &'a BTreeMap<String, Digest>,
    /// The `publishers` entry to append to the root, or `None`.
    resign_publisher: Option<&'a serde_json::Value>,
    /// Told of the catalog commit, the index write the publish record follows.
    log: &'a IndexPublishLog,
}

/// The index-tree writes for one package, in C-030's order.
///
/// # Errors
///
/// [`MirrorError::ExecutionFailed`] for a refusal of upstream bytes
/// (aggregating) and [`MirrorError::IndexWriteError`] for a local filesystem
/// failure (whole-run abort) — [`write_failure`] is what tells them apart.
async fn write_package(
    store: &IndexStore,
    target: PublishTarget<'_>,
    root_bytes: &[u8],
    destination_root: Option<&[u8]>,
    confirmed: &BTreeSet<String>,
    objects: &BTreeMap<Digest, Vec<u8>>,
    description_objects: &[catalog::DescriptionObject],
) -> Result<(), MirrorError> {
    // First, unconditionally: `root exists ⇒ its dispatch objects exist`
    // (C-033), and the README/logo its `desc` names with them. Content-addressed
    // and idempotent, so the ordering is free.
    //
    // `objects` by reference, never rebuilt into a `Vec` of pairs: it holds one
    // verified manifest body per distinct `content` digest for the whole
    // package, and copying it to change container shape would double the one
    // buffer that sits outside C-026's `max_blobs × largest_blob` ceiling —
    // for a callee that only iterates it.
    let as_name = target.as_name;
    index_write::write_dispatch_objects(store, as_name, target.name, objects).await?;
    index_write::write_description_objects(store, as_name, target.name, description_objects).await?;

    // `Value` end to end so forward-compat fields ride through both sides
    // (C-047), then one key mutated (C-028).
    let source_value: serde_json::Value = serde_json::from_slice(root_bytes)
        .map_err(|error| MirrorError::ExecutionFailed(vec![format!("source root is not valid JSON: {error}")]))?;
    let mut merged = index_write::merge_root_tags(&source_value, destination_root, confirmed)?;
    index_write::override_tag_contents(&mut merged, target.replaced)?;
    resign::append_publisher(&mut merged, target.resign_publisher);
    // `None` is `rewrite_pointers: false`, and the serialized merge *is* the
    // document to publish: `merge_root_tags` works over `Value` end to end, so
    // the source's own `repository` has already ridden through verbatim
    // alongside every forward-compat field. Preserving is the absence of the
    // mutation, never a second mutation writing the upstream value back.
    let serialized = serialize_root(&merged);
    let rewritten = match target.pointer {
        Some(pointer) => index_write::rewrite_root(&serialized, pointer)?,
        None => serialized,
    };

    // Opened only now: upstream's contract is that every network round trip
    // happens before the catalog lock is taken, and the transaction is per
    // package so each becomes visible atomically on its own.
    let mut transaction = store.begin_catalog_transaction(as_name).await.map_err(|error| {
        MirrorError::IndexWriteError(format!("cannot open the catalog transaction for '{as_name}': {error}"))
    })?;
    index_write::write_root(&mut transaction, target.name, &rewritten).await?;
    transaction.commit().await.map_err(|error| {
        MirrorError::IndexWriteError(format!("cannot commit the catalog for source '{as_name}': {error}"))
    })?;
    target.log.push(stage::PublishEvent::IndexWrite {
        as_name: as_name.to_string(),
    });

    // After the commit: the published root now names exactly the description
    // objects written above, so anything else under `o/` that is not a
    // dispatch object is a previous description's leftovers (ocx-mirror#71).
    let named: Vec<Digest> = description_objects.iter().map(|object| object.digest.clone()).collect();
    index_write::prune_description_objects(store, as_name, target.name, &named).await?;

    // After the commit, never before: this re-acquires the same source lock
    // rather than inheriting the transaction's, so the inverted order
    // self-deadlocks (C-031). Write-if-absent, so the per-package call is a
    // lock plus a stat after the source's first package.
    index_write::write_config_json(store, as_name).await
}

/// The ocx read seam for one source's registry (C-022's manifest fetches).
///
/// Built with a bare [`ClientBuilder`] rather than through `registry_client`,
/// because `registry_client` installs the `OCX_MIRRORS` map via `.mirrors(…)`:
/// a client-side mirror rewrite
/// would dial a host other than the one [`catalog::validate_root_host`] just
/// approved, which is the SSRF check defeated by configuration. (Before ocx
/// v0.6.0 the same map arrived via `ClientBuilder::from_env`, now deleted —
/// the hazard moved call sites, it did not go away.) The guard
/// itself is `ssrf_guard` — resolve → validate → **pin** — so the approved
/// address cannot rebind before the socket opens either.
fn source_read_seam(trusted_hosts: &[String]) -> Index {
    let client = ClientBuilder::new()
        .plain_http_registries(crate::registry_copy::insecure_registries())
        .ssrf_guard(trusted_hosts.to_vec())
        .extra_roots(ocx_mirror_http::extra_roots().clone())
        .build();
    Index::from_remote(OciIndex::new(OciIndexConfig { client }))
}

/// A package failure that carries a slug, or the abort it is not.
///
/// A failure with a slug is one package's: it is reported with its own code and
/// slug and the run goes on. Anything else is a read that did not answer.
fn package_failure(error: MirrorError, tally: &mut PackageTally) -> Result<PackageStep, MirrorError> {
    match ReportedFailure::of(&error) {
        Some(failure) => {
            tally.resign.failure = Some(failure);
            let step = PackageStep::Failed(error.to_string());
            tally.error = Some(error);
            Ok(step)
        }
        None => Err(error),
    }
}

/// Whether the served tree lacks a signature it must carry, which a
/// short-circuit must not paper over: a mirror-signed source always carries
/// one, a verbatim source carries the upstream's when the upstream has one. A
/// file that is not a readable bundle counts as missing.
fn served_signature_missing(served: ServedIndex, served_signature_usable: bool, upstream_signed: bool) -> bool {
    !served_signature_usable
        && match served {
            ServedIndex::MirrorSigned => true,
            ServedIndex::Verbatim => upstream_signed,
            _ => false,
        }
}

/// Resolve `index_sign:` into `signer` once a source serves a mirror-signed
/// index; every other mode leaves it alone, so no token is read for it.
///
/// # Errors
///
/// [`MirrorError::SignMaterialMissing`] when a ref names material that cannot
/// be reached.
fn resolve_index_signer(
    spec: &RegistrySpec,
    served: ServedIndex,
    signer: &mut Option<OcxIndexSigner>,
) -> Result<(), MirrorError> {
    if served == ServedIndex::MirrorSigned && signer.is_none() {
        *signer = resolve_sign_from_env(spec.index_sign.as_ref())?.map(OcxIndexSigner::new);
    }
    Ok(())
}

/// What a source that failed before its copy reports: the upstream's verdict
/// when the check produced one, `refused`, and the failure's own code and slug.
fn refused_source_report(upstream: Option<UpstreamIndexReport>, error: &MirrorError) -> SourceIndexReport {
    SourceIndexReport {
        upstream_index: upstream,
        served_index: Some(ServedIndexReport::Refused),
        failure: ReportedFailure::of(error),
        failure_detail: Some(error.to_string()),
        served_index_adoption: None,
    }
}

/// The upstream verdict a failed check implies, for the report of the source
/// it ended: a refutation keeps its own code and slug, an unreachable
/// signature is `unreachable`, an absent one `unsigned`. `None` for a failure
/// that says nothing about the upstream's signature, such as a local read.
fn failed_check_report(error: &MirrorError) -> Option<UpstreamIndexReport> {
    match error {
        MirrorError::UpstreamIndexInvalid(_)
        | MirrorError::UpstreamIndexRolledBack(_)
        | MirrorError::IndexSignerNotListed(_)
        | MirrorError::UpstreamIndexExpired(_)
        | MirrorError::UpstreamIndexSignersUnrecognized(_) => {
            ReportedFailure::of(error).map(UpstreamIndexReport::Refuted)
        }
        MirrorError::UpstreamIndexUnreachable(_) => Some(UpstreamIndexReport::Unreachable),
        MirrorError::UpstreamIndexSignatureAbsent(_) => Some(UpstreamIndexReport::Unsigned),
        _ => None,
    }
}

/// [`UpstreamIndexReport`] for a verdict.
fn upstream_report(upstream: &index_check::UpstreamIndex) -> UpstreamIndexReport {
    use index_check::UpstreamIndex;
    match upstream {
        UpstreamIndex::Verified { .. } => UpstreamIndexReport::Verified,
        UpstreamIndex::Unsigned => UpstreamIndexReport::Unsigned,
        UpstreamIndex::UncheckedAbsent => UpstreamIndexReport::UncheckedAbsent,
        UpstreamIndex::UncheckedPresent => UpstreamIndexReport::UncheckedPresent,
        UpstreamIndex::Refuted(kind) => UpstreamIndexReport::Refuted(ReportedFailure {
            code: kind.code() as u8,
            slug: kind.slug(),
        }),
        UpstreamIndex::Unreachable => UpstreamIndexReport::Unreachable,
    }
}

/// What a source's decided mode reports as the index it serves (C-111).
fn served_report(served: ServedIndex) -> ServedIndexReport {
    match served {
        ServedIndex::Verbatim => ServedIndexReport::Verbatim,
        ServedIndex::MirrorSigned => ServedIndexReport::MirrorSigned,
        ServedIndex::DerivedUnsigned | ServedIndex::DerivedUnsignedUnreachable => ServedIndexReport::DerivedUnsigned,
        ServedIndex::VerbatimIncomplete => ServedIndexReport::Unchanged,
        ServedIndex::Refused(_) => ServedIndexReport::Refused,
    }
}

/// Remove a source's staging directory after a run that will not publish it.
///
/// A failed removal is logged and not raised: the source's own outcome is what
/// the run reports, and the next run's recovery removes a leftover stage.
async fn discard_stage(target: &OutputTarget, output: &Path, as_name: &str) {
    if let Err(error) = stage::discard(target, output, as_name).await {
        tracing::warn!("source '{as_name}': {error}");
    }
}

/// [`PackageStep::Copied`] for a clean pass, [`PackageStep::Failed`] carrying
/// every message otherwise.
fn finish(failures: Vec<String>) -> PackageStep {
    if failures.is_empty() {
        PackageStep::Copied
    } else {
        PackageStep::Failed(failures.join("; "))
    }
}

/// Classify a copy failure (C-040), prefixed with the tag it happened on.
///
/// Branches on [`CopyError::is_whole_run_abort`] — the predicate, never a
/// variant list, which would drift from C-040's table. The inner
/// [`MirrorError`] is propagated **verbatim**: re-wrapping it would change the
/// exit code of an abort that is not a destination-read failure.
///
/// **The tag is `{:?}`-formatted, never bare** (CWE-117). It comes straight out
/// of an upstream root's `tags{}` and passes no charset guard, and this string
/// is the one that becomes [`PackageReport::detail`] — which an operator reads
/// twice over, once in a CI log and once through `print_table` on their own
/// terminal. Escaping here rather than at either rendering site is what covers
/// both, and it stays necessary after the tag grammar is validated upstream:
/// a rejected tag's rejection message still names it.
///
/// [`PackageReport::detail`]: report::PackageReport::detail
///
/// # Errors
///
/// The whole-run abort class.
fn tag_failure(tag: &str, error: CopyError) -> Result<String, MirrorError> {
    if !error.is_whole_run_abort() {
        return Ok(format!("tag {tag:?}: {error}"));
    }
    match error {
        CopyError::Abort(inner) => Err(inner),
        // `is_whole_run_abort` answered yes, so this arm is reachable only if
        // `CopyError` grows a second aborting variant. Fail closed — the
        // alternative silently demotes a new abort to a package failure.
        other => Err(MirrorError::TargetError(other.to_string())),
    }
}

/// Split an index-write failure into C-040's two classes.
///
/// `index_write` encodes the class in the variant it chooses:
/// [`MirrorError::ExecutionFailed`] is its refusal of **upstream** bytes (a
/// root that is not an object, a `content` pointer that is not an image
/// index), which must fail one package — otherwise any upstream could deny a
/// 121-package mirror by publishing one malformed root. Everything else is
/// local and there is no meaningful way to continue writing a tree that cannot
/// be written.
///
/// # Errors
///
/// The whole-run abort class.
fn write_failure(error: MirrorError) -> Result<String, MirrorError> {
    match error {
        MirrorError::ExecutionFailed(messages) => Ok(messages.join("; ")),
        other => Err(other),
    }
}

/// One report row for a finished package.
fn package_report(name: &str, step: PackageStep, stats: registry_copy::CopyStats) -> PackageReport {
    let (outcome, detail) = match step {
        PackageStep::Copied => (PackageOutcome::Copied, None),
        PackageStep::Skipped => (PackageOutcome::Skipped, None),
        PackageStep::Excluded(reason) => (PackageOutcome::Excluded, Some(reason)),
        PackageStep::Failed(detail) => (PackageOutcome::Failed, Some(detail)),
    };
    PackageReport {
        name: name.to_string(),
        outcome,
        detail,
        tags_skipped: 0,
        signatures: report::SignatureCounts {
            referrers_copied: stats.referrers_copied,
            cosign_tags_copied: stats.cosign_tags_copied,
            cosign_tag_conflicts: stats.cosign_tag_conflicts,
        },
        resign: report::ResignReport::default(),
    }
}

/// The run counters, derived from the rows rather than incremented alongside
/// them — two tallies of the same thing drift.
fn counters(sources: &[SourceReport]) -> RunCounters {
    let mut counters = RunCounters::default();
    for source in sources {
        for package in &source.packages {
            counters.total += 1;
            match package.outcome {
                PackageOutcome::Copied => counters.copied += 1,
                PackageOutcome::Skipped => counters.skipped += 1,
                PackageOutcome::Failed => counters.failed += 1,
                PackageOutcome::Excluded => counters.excluded += 1,
            }
        }
    }
    counters
}

#[cfg(test)]
#[path = "registry_sync/tests.rs"]
mod tests;
