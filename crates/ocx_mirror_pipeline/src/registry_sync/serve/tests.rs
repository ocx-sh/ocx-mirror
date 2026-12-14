// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The publish-record caller contract, once per served-index mode, and the
//! trust invariants at the writer: nothing is served verbatim or mirror-signed
//! after a refuted check, and a refused source records nothing.
//!
//! The derived modes write in place, package by package, before
//! [`publish_source`] runs, so their tests drive the real per-package commit
//! first: the last write the record must follow is the one `write_package`
//! logged, never one `publish_source` made up.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, TimeZone, Utc};
use ocx_exit::ExitCode;
use ocx_mirror_spec::{IndexSignature, RegistrySpec};
use ocx_oci::{Algorithm, Digest};

use futures::future::BoxFuture;

use super::*;
use crate::registry_sync::index_check::Refutation;
use crate::registry_sync::served_index::{Refusal, Verdict};
use crate::registry_sync::stage::PublishEvent;
use crate::registry_sync::{PublishTarget, index_write, write_package};

const BODY: &str = r#"
target:
  registry: localhost:5002
  repository: mirror
output: public
destination: "{registry}/{namespace}/{package}"
sources:
  - registry: localhost:5001
    index: https://index.example/
    as: upstream
"#;

/// An [`IndexSigner`] that records its calls and, unless told to fail, writes the
/// signature file where `ocx index sign` would.
#[derive(Default)]
struct FakeSigner {
    calls: Mutex<Vec<(PathBuf, String, u32)>>,
    fail_with: Option<i32>,
}

impl FakeSigner {
    fn calls(&self) -> Vec<(PathBuf, String, u32)> {
        self.calls.lock().expect("calls").clone()
    }
}

impl IndexSigner for FakeSigner {
    fn sign<'a>(
        &'a self,
        subtree: &'a Path,
        registry: &'a str,
        expires_in_days: u32,
    ) -> BoxFuture<'a, Result<(), MirrorError>> {
        Box::pin(async move {
            self.calls
                .lock()
                .expect("calls")
                .push((subtree.to_path_buf(), registry.to_owned(), expires_in_days));
            if let Some(code) = self.fail_with {
                return Err(MirrorError::IndexSignFailed(format!(
                    "{registry} index: ocx index sign exited with code {code}"
                )));
            }
            let catalog = subtree.join("c");
            std::fs::create_dir_all(&catalog).expect("catalog dir");
            std::fs::write(catalog.join("index.json.sigstore.json"), b"{}").expect("signature");
            Ok(())
        })
    }
}

fn expires() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0)
        .single()
        .expect("a valid instant")
}

fn verified() -> UpstreamIndex {
    UpstreamIndex::Verified {
        expires: expires(),
        signer: "signer".into(),
        root_index: BTreeMap::new(),
    }
}

fn spec(extra_source: &str, extra_top: &str) -> RegistrySpec {
    serde_yaml_ng::from_str(&format!("{BODY}{extra_source}{extra_top}")).expect("the spec parses")
}

/// One package committed through the real per-package path, which logs the
/// index write the record must follow.
async fn commit_one_package(output: &Path, locks: &Path, log: &IndexPublishLog) {
    let object = serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [{
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "digest": Algorithm::Sha256.hash(b"1.0").to_string(),
            "size": 7023,
        }],
    }))
    .expect("serialize image index");
    let content: Digest = Algorithm::Sha256.hash(&object);
    let root = ocx_index::serialize_root(&serde_json::json!({
        "repository": "oci://ghcr.io/ocx-contrib/kitware/cmake",
        "name": "cmake",
        "tags": { "1.0": { "content": content.to_string() } },
    }));
    let store = index_write::build_index_store(output, locks);
    let replaced = BTreeMap::new();
    write_package(
        &store,
        PublishTarget {
            as_name: "upstream",
            name: "kitware/cmake",
            pointer: None,
            replaced: &replaced,
            resign_publisher: None,
            log,
        },
        &root,
        None,
        &std::iter::once("1.0".to_string()).collect(),
        &BTreeMap::from([(content, object)]),
        &[],
    )
    .await
    .expect("the per-package commit");
}

/// The inputs `decide` would have been given for `spec`'s first source.
fn inputs(spec: &RegistrySpec, upstream: &UpstreamIndex) -> ServedIndexInputs {
    ServedIndexInputs::for_source(
        spec,
        &spec.sources[0],
        Verdict::from(upstream),
        IndexSignature::Warn,
        false,
    )
}

/// One output tree, its cache and the run's log.
struct Env {
    directory: tempfile::TempDir,
    output: PathBuf,
    log: IndexPublishLog,
}

impl Env {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("tempdir");
        let output = directory.path().join("public");
        std::fs::create_dir_all(&output).expect("output");
        Self {
            directory,
            output,
            log: IndexPublishLog::default(),
        }
    }

    fn cache(&self) -> PathBuf {
        self.directory.path().join("cache")
    }

    async fn served_record_path(&self) -> PathBuf {
        cache::served_catalog_file(&self.cache(), &self.output, "upstream")
            .await
            .expect("record path")
    }

    /// [`seed_signable`] plus the record a run that published it would have left.
    async fn seed_signable(&self) {
        seed_signable(&self.output);
        let digest = cache::digest_of(&catalog_listing(&["ns/keep"]));
        cache::record_served_catalog(&self.served_record_path().await, &[digest])
            .await
            .expect("record");
    }

    /// Publish `upstream`'s source into a real target for `served`: staged for
    /// verbatim and mirror-signed, in place otherwise.
    async fn publish(
        &self,
        spec: &RegistrySpec,
        served: ServedIndex,
        upstream: &UpstreamIndex,
        verbatim: Option<&VerbatimTree>,
        signer: Option<&dyn IndexSigner>,
    ) -> Result<(), MirrorError> {
        let guard = stage::seed_guard(&served, &self.cache(), &self.output, "upstream")
            .await
            .expect("the seed guard");
        let (target, seed_digest) = stage::output_target(&served, &self.output, "upstream", guard)
            .await
            .expect("the target");
        self.publish_into((&target, seed_digest), spec, served, upstream, verbatim, signer)
            .await
    }

    /// [`Self::publish`] into a target the caller chose.
    async fn publish_into(
        &self,
        (target, seed_digest): (&OutputTarget, Option<String>),
        spec: &RegistrySpec,
        served: ServedIndex,
        upstream: &UpstreamIndex,
        verbatim: Option<&VerbatimTree>,
        signer: Option<&dyn IndexSigner>,
    ) -> Result<(), MirrorError> {
        publish_source(&ServedIndexPublish {
            as_name: "upstream",
            output: &self.output,
            cache_root: &self.cache(),
            catalog_digest: "sha256:abc",
            served,
            inputs: &inputs(spec, upstream),
            upstream,
            target,
            spec,
            log: &self.log,
            source_registry: "localhost:5001",
            signer,
            verbatim,
            seed_digest,
        })
        .await
    }
}

/// Publish one source and return the result and what the run logged.
async fn publish(
    spec: &RegistrySpec,
    served: ServedIndex,
    upstream: &UpstreamIndex,
) -> (Result<(), MirrorError>, Vec<PublishEvent>) {
    publish_with(spec, served, upstream, false).await
}

/// [`publish`] after the per-package commits an in-place run has already made.
async fn publish_after_commits(
    spec: &RegistrySpec,
    served: ServedIndex,
    upstream: &UpstreamIndex,
) -> (Result<(), MirrorError>, Vec<PublishEvent>) {
    publish_with(spec, served, upstream, true).await
}

async fn publish_with(
    spec: &RegistrySpec,
    served: ServedIndex,
    upstream: &UpstreamIndex,
    commit_first: bool,
) -> (Result<(), MirrorError>, Vec<PublishEvent>) {
    let env = Env::new();
    if served == ServedIndex::MirrorSigned {
        // The stage holds the catalog the signer reads, as a real run's does.
        env.seed_signable().await;
    }
    if commit_first {
        commit_one_package(&env.output, &env.directory.path().join("locks"), &env.log).await;
    }
    let tree = upstream_tree(&["ns/keep"], true);
    let signer = FakeSigner::default();
    let result = env.publish(spec, served, upstream, Some(&tree), Some(&signer)).await;
    (result, env.log.events())
}

/// The publish-record contract: at least one index write, then exactly one record, last.
fn assert_one_record_after_the_last_write(events: &[PublishEvent], expected: Option<DateTime<Utc>>) {
    let records: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, PublishEvent::RecordPublished { .. }))
        .collect();
    assert_eq!(
        records.len(),
        1,
        "exactly one record_published per source per run: {events:?}"
    );
    assert!(
        matches!(events.last(), Some(PublishEvent::RecordPublished { verified_expires, .. }) if *verified_expires == expected),
        "the record is the last event and carries {expected:?}: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, PublishEvent::IndexWrite { .. })),
        "the record follows at least one index write: {events:?}"
    );
}

/// An in-place mode writes through the per-package commits alone: the one
/// write in the log is theirs, and `publish_source` adds the record only.
fn assert_only_the_commit_wrote(events: &[PublishEvent]) {
    let writes = events
        .iter()
        .filter(|event| matches!(event, PublishEvent::IndexWrite { .. }))
        .count();
    assert_eq!(
        writes, 1,
        "publish_source must not log writes of its own in place: {events:?}"
    );
}

#[tokio::test]
async fn verbatim_records_once_after_the_swap_with_the_verified_expiry() {
    let spec = spec("    index_copy: verbatim\n    index_signature: warn\n", "");
    let (result, events) = publish(&spec, ServedIndex::Verbatim, &verified()).await;
    result.expect("a verbatim publish succeeds");
    assert_one_record_after_the_last_write(&events, Some(expires()));
}

/// The writer raises the rollback mark, not only the digest: the mark file holds the verified expiry.
#[tokio::test]
async fn a_verified_publish_raises_the_rollback_mark_as_well_as_the_digest() {
    let spec = spec("    index_copy: verbatim\n    index_signature: warn\n", "");
    let env = Env::new();
    let tree = upstream_tree(&["ns/keep"], true);
    env.publish(&spec, ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect("a verbatim publish succeeds");
    let cache = env.directory.path().join("cache");
    let mark = cache::mark_file(&cache, &env.output, "upstream")
        .await
        .expect("mark path");
    assert_eq!(
        std::fs::read_to_string(mark).expect("the mark was written").trim(),
        expires().to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
    );
    let digest = cache::digest_file(&cache, &env.output, "upstream")
        .await
        .expect("digest path");
    assert_eq!(
        std::fs::read_to_string(digest).expect("the digest was written").trim(),
        "sha256:abc"
    );
}

#[tokio::test]
async fn verbatim_of_an_unsigned_upstream_records_no_expiry() {
    let spec = spec("    index_copy: verbatim\n    index_signature: warn\n", "");
    let (result, events) = publish(&spec, ServedIndex::Verbatim, &UpstreamIndex::Unsigned).await;
    result.expect("a verbatim publish succeeds");
    assert_one_record_after_the_last_write(&events, None);
}

#[tokio::test]
async fn mirror_signed_records_once_after_the_swap_with_the_verified_expiry() {
    let spec = spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n");
    let (result, events) = publish(&spec, ServedIndex::MirrorSigned, &verified()).await;
    result.expect("a mirror-signed publish succeeds");
    assert_one_record_after_the_last_write(&events, Some(expires()));
}

#[tokio::test]
async fn derived_unsigned_records_once_after_the_last_catalog_commit() {
    let (result, events) = publish_after_commits(&spec("", ""), ServedIndex::DerivedUnsigned, &verified()).await;
    result.expect("a derived publish succeeds");
    // A `Verified` upstream still raises the mark in this mode.
    assert_only_the_commit_wrote(&events);
    assert_one_record_after_the_last_write(&events, Some(expires()));
}

#[tokio::test]
async fn derived_unsigned_of_an_unchecked_upstream_records_no_expiry() {
    let (result, events) = publish_after_commits(
        &spec("", ""),
        ServedIndex::DerivedUnsigned,
        &UpstreamIndex::UncheckedAbsent,
    )
    .await;
    result.expect("a derived publish succeeds");
    assert_only_the_commit_wrote(&events);
    assert_one_record_after_the_last_write(&events, None);
}

#[tokio::test]
async fn unsigned_index_true_records_once_after_the_last_catalog_commit() {
    let spec = spec("", "unsigned_index: true\n");
    let (result, events) = publish_after_commits(&spec, ServedIndex::DerivedUnsigned, &verified()).await;
    result.expect("an unsigned_index publish succeeds");
    assert_only_the_commit_wrote(&events);
    assert_one_record_after_the_last_write(&events, Some(expires()));
}

#[tokio::test]
async fn a_refused_source_writes_nothing_records_nothing_and_returns_its_refusal() {
    let (result, events) = publish(
        &spec("    include: [\"a*\"]\n", ""),
        ServedIndex::Refused(Refusal::NamedBreak),
        &verified(),
    )
    .await;
    let error = result.expect_err("a refused source is a failure");
    assert_eq!(error.kind_exit_code(), ExitCode::ConfigError);
    assert_eq!(events, vec![], "nothing is written or recorded for a refused source");
}

#[tokio::test]
async fn an_incomplete_verbatim_run_writes_nothing_records_nothing_and_exits_1() {
    let spec = spec("    index_copy: verbatim\n    index_signature: warn\n", "");
    let (result, events) = publish(&spec, ServedIndex::VerbatimIncomplete, &verified()).await;
    let error = result.expect_err("an incomplete verbatim run fails");
    assert_eq!(error.kind_exit_code(), ExitCode::Failure);
    assert_eq!(events, vec![]);
}

#[tokio::test]
async fn nothing_is_served_verbatim_or_mirror_signed_after_a_refuted_check() {
    // Defence in depth behind `decide`: even handed a verbatim or mirror-signed
    // mode with a refuted upstream, the writer serves nothing.
    let refuted = UpstreamIndex::Refuted(Refutation::SignerNotListed);
    let cases = [
        (
            spec("    index_copy: verbatim\n    index_signature: warn\n", ""),
            ServedIndex::Verbatim,
        ),
        (
            spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n"),
            ServedIndex::MirrorSigned,
        ),
    ];
    for (spec, served) in cases {
        let (result, events) = publish(&spec, served, &refuted).await;
        assert!(result.is_err(), "{served:?} after a refuted check must fail");
        assert_eq!(events, vec![], "{served:?} wrote or recorded after a refuted check");
    }
}

#[tokio::test]
async fn nothing_is_served_verbatim_or_mirror_signed_after_an_unrun_check() {
    for upstream in [UpstreamIndex::Unreachable, UpstreamIndex::UncheckedPresent] {
        let spec = spec("    index_copy: verbatim\n    index_signature: warn\n", "");
        let (result, events) = publish(&spec, ServedIndex::Verbatim, &upstream).await;
        assert!(result.is_err(), "verbatim after {upstream:?} must fail");
        assert_eq!(events, vec![], "verbatim wrote or recorded after {upstream:?}");
    }
}

#[tokio::test]
async fn the_default_warn_only_path_writes_no_signature_file() {
    // Today's output: derived and unsigned. Whatever the body does, the served
    // tree must not gain `c/index.json.sigstore.json`.
    let env = Env::new();
    env.publish(
        &spec("", ""),
        ServedIndex::DerivedUnsigned,
        &UpstreamIndex::UncheckedAbsent,
        None,
        None,
    )
    .await
    .expect("a derived publish succeeds");
    assert!(
        !env.output
            .join("upstream")
            .join("c")
            .join("index.json.sigstore.json")
            .exists(),
        "a derived-unsigned source never gets a signature file"
    );
}

// ── mirror_sign ─────────────────────────────────────────────────────────────

/// A [`ServedIndexPublish`] for `mirror_sign` over a staging target.
fn sign_input<'a>(
    stage: &'a Path,
    spec: &'a RegistrySpec,
    upstream: &'a UpstreamIndex,
    target: &'a OutputTarget,
    log: &'a IndexPublishLog,
    signer: Option<&'a dyn IndexSigner>,
    inputs: &'a ServedIndexInputs,
) -> ServedIndexPublish<'a> {
    ServedIndexPublish {
        as_name: "upstream",
        output: stage,
        cache_root: stage,
        catalog_digest: "sha256:abc",
        served: ServedIndex::MirrorSigned,
        inputs,
        upstream,
        target,
        spec,
        log,
        source_registry: "localhost:5001",
        signer,
        verbatim: None,
        seed_digest: None,
    }
}

#[tokio::test]
async fn mirror_sign_signs_the_staged_subtree_for_the_source_registry() {
    let directory = tempfile::tempdir().expect("tempdir");
    let output = directory.path().join("public");
    let stage = directory.path().join(".upstream.stage-x");
    let spec = spec(
        "",
        "index_sign:\n  key: env://MIRROR_SIGNING_KEY\nindex_expires_in_days: 14\n",
    );
    let target = OutputTarget::Staging(stage.clone());
    let signer = FakeSigner::default();
    let log = IndexPublishLog::default();
    let upstream = verified();
    let inputs = inputs(&spec, &upstream);
    mirror_sign(&sign_input(
        &output,
        &spec,
        &upstream,
        &target,
        &log,
        Some(&signer),
        &inputs,
    ))
    .await
    .expect("the staged subtree signs");
    assert_eq!(
        signer.calls(),
        vec![(stage.join("upstream"), "localhost:5001".to_owned(), 14)],
        "the signer gets the staged subtree, the source registry and the spec's days"
    );
    assert!(stage.join("upstream/c/index.json.sigstore.json").exists());
    assert_eq!(log.events(), vec![], "signing alone logs no write and no record");
}

#[tokio::test]
async fn mirror_sign_uses_the_default_expiry_when_the_spec_names_none() {
    let directory = tempfile::tempdir().expect("tempdir");
    let spec = spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n");
    let target = OutputTarget::Staging(directory.path().join("stage"));
    let signer = FakeSigner::default();
    let upstream = verified();
    let inputs = inputs(&spec, &upstream);
    mirror_sign(&sign_input(
        directory.path(),
        &spec,
        &upstream,
        &target,
        &IndexPublishLog::default(),
        Some(&signer),
        &inputs,
    ))
    .await
    .expect("signs");
    assert_eq!(signer.calls()[0].2, spec.index_expires_in_days());
}

#[tokio::test]
async fn mirror_sign_refuses_after_a_refuted_upstream_and_runs_nothing() {
    let directory = tempfile::tempdir().expect("tempdir");
    let spec = spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n");
    let target = OutputTarget::Staging(directory.path().join("stage"));
    let signer = FakeSigner::default();
    let refuted = UpstreamIndex::Refuted(Refutation::SignerNotListed);
    let inputs = inputs(&spec, &refuted);
    let error = mirror_sign(&sign_input(
        directory.path(),
        &spec,
        &refuted,
        &target,
        &IndexPublishLog::default(),
        Some(&signer),
        &inputs,
    ))
    .await
    .expect_err("a refuted upstream is never signed over");
    assert_eq!(error.kind_exit_code(), Refutation::SignerNotListed.code());
    assert_eq!(signer.calls(), vec![], "nothing ran");
}

#[tokio::test]
async fn mirror_sign_propagates_a_failing_signer_and_without_one_fails_unrun() {
    let directory = tempfile::tempdir().expect("tempdir");
    let spec = spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n");
    let target = OutputTarget::Staging(directory.path().join("stage"));
    let log = IndexPublishLog::default();
    let failing = FakeSigner {
        fail_with: Some(75),
        ..FakeSigner::default()
    };
    let upstream = verified();
    let inputs = inputs(&spec, &upstream);
    let error = mirror_sign(&sign_input(
        directory.path(),
        &spec,
        &upstream,
        &target,
        &log,
        Some(&failing),
        &inputs,
    ))
    .await
    .expect_err("a failing signer fails the source");
    assert_eq!(error.slug(), Some("index_sign_failed"));
    assert_eq!(error.kind_exit_code(), ExitCode::Failure);
    let error = mirror_sign(&sign_input(
        directory.path(),
        &spec,
        &upstream,
        &target,
        &log,
        None,
        &inputs,
    ))
    .await
    .expect_err("no signer is a failure");
    assert_eq!(error.kind_exit_code(), ExitCode::UsageError);
}

// ── verbatim: bytes, completeness, rollback ─────────────────────────────────

/// Bytes a re-serialization would change (odd spacing, a trailing newline), so a
/// byte-for-byte comparison cannot pass by accident.
fn root_bytes(name: &str) -> Vec<u8> {
    format!("{{  \"repository\": \"oci://ghcr.io/ocx-contrib/{name}\",\n \"name\": \"{name}\", \"tags\": {{}} }}\n")
        .into_bytes()
}

/// An upstream tree listing `keys`, the catalog entries being the roots' digests.
fn upstream_tree(keys: &[&str], signed: bool) -> VerbatimTree {
    let roots: BTreeMap<String, Vec<u8>> = keys.iter().map(|key| ((*key).to_owned(), root_bytes(key))).collect();
    let packages: Vec<String> = roots
        .iter()
        .map(|(key, bytes)| format!("\"{key}\":\"{}\"", Algorithm::Sha256.hash(bytes)))
        .collect();
    VerbatimTree {
        catalog: format!(
            "{{ \"format_version\": 1,\n  \"packages\": {{ {} }},\n  \"expires_at\": \"2027-03-01T00:00:00Z\" }}\n",
            packages.join(", ")
        )
        .into_bytes(),
        signature: signed.then(|| b"{\"upstream\": \"signature\"}\n".to_vec()),
        roots,
    }
}

fn verbatim_spec() -> RegistrySpec {
    spec("    index_copy: verbatim\n    index_signature: warn\n", "")
}

/// Every file under `dir`, relative path to bytes; a directory is its own entry.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in std::fs::read_dir(dir).expect("list") {
            let path = entry.expect("entry").path();
            let relative = path.strip_prefix(root).expect("under root").to_path_buf();
            if path.is_dir() {
                out.insert(relative, None);
                walk(root, &path, out);
            } else {
                out.insert(relative, Some(std::fs::read(&path).expect("read")));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn put(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, bytes).expect("write");
}

/// A served tree from an earlier run: two listed-before packages, one with an
/// object, and a signature.
fn seed_served(output: &Path) {
    put(output, "upstream/config.json", b"{\"format_version\":1}");
    put(output, "upstream/c/index.json", b"old catalog");
    put(output, "upstream/c/index.json.sigstore.json", b"old signature");
    put(output, "upstream/p/ns/keep.json", b"old keep root");
    put(output, "upstream/p/ns/keep/o/sha256/aa.json", b"keep object");
    put(output, "upstream/p/ns/gone.json", b"gone root");
    put(output, "upstream/p/ns/gone/o/sha256/bb.json", b"gone object");
    put(output, "upstream/p/lonely/pkg.json", b"lonely root");
}

fn no_stage_left(output: &Path) {
    let left: Vec<_> = std::fs::read_dir(output)
        .expect("list")
        .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".stage-") || name.ends_with(".swap"))
        .collect();
    assert!(left.is_empty(), "staging leftovers: {left:?}");
}

#[tokio::test]
async fn verbatim_serves_the_upstream_catalog_signature_and_roots_byte_for_byte() {
    let env = Env::new();
    seed_served(&env.output);
    let tree = upstream_tree(&["ns/keep", "other/new"], true);
    env.publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect("a complete verbatim publish succeeds");

    let served = env.output.join("upstream");
    assert_eq!(
        std::fs::read(served.join("c/index.json")).expect("catalog"),
        tree.catalog
    );
    assert_eq!(
        std::fs::read(served.join("c/index.json.sigstore.json")).expect("signature"),
        tree.signature.clone().expect("signed")
    );
    for (key, bytes) in &tree.roots {
        assert_eq!(
            std::fs::read(served.join(format!("p/{key}.json"))).expect("root"),
            *bytes
        );
    }
    let config = std::fs::read_to_string(served.join("config.json")).expect("config.json");
    assert!(
        config.contains("format_version"),
        "config.json is the mirror's own: {config}"
    );
    // The listed package keeps its objects; the unlisted ones are gone with their directories.
    assert!(served.join("p/ns/keep/o/sha256/aa.json").exists());
    assert!(!served.join("p/ns/gone.json").exists() && !served.join("p/ns/gone").exists());
    assert!(
        !served.join("p/lonely").exists(),
        "an emptied namespace directory goes too"
    );
    no_stage_left(&env.output);
    assert_eq!(
        env.log.events().last(),
        Some(&PublishEvent::RecordPublished {
            as_name: "upstream".into(),
            verified_expires: Some(expires()),
        })
    );
}

#[tokio::test]
async fn verbatim_of_an_unsigned_upstream_serves_no_signature() {
    let env = Env::new();
    seed_served(&env.output);
    let tree = upstream_tree(&["ns/keep"], false);
    env.publish(
        &verbatim_spec(),
        ServedIndex::Verbatim,
        &UpstreamIndex::Unsigned,
        Some(&tree),
        None,
    )
    .await
    .expect("an unsigned verbatim publish succeeds");
    let served = env.output.join("upstream");
    assert_eq!(
        std::fs::read(served.join("c/index.json")).expect("catalog"),
        tree.catalog
    );
    assert!(!served.join("c/index.json.sigstore.json").exists());
}

#[tokio::test]
async fn verbatim_with_a_root_that_does_not_match_its_catalog_entry_changes_nothing() {
    let env = Env::new();
    seed_served(&env.output);
    let before = snapshot(&env.output);
    let mut tree = upstream_tree(&["ns/keep", "other/new"], true);
    tree.roots.insert("other/new".into(), b"tampered".to_vec());
    let error = env
        .publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect_err("a root that does not match the catalog is refused");
    assert_eq!(error.kind_exit_code(), ExitCode::Failure);
    assert_eq!(snapshot(&env.output), before, "the served tree is byte-identical");
    assert_eq!(env.log.events(), vec![], "no write and no record");

    tree.roots.remove("other/new");
    env.publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect_err("a root the catalog lists and the run did not fetch is refused too");
    assert_eq!(snapshot(&env.output), before);
}

#[tokio::test]
async fn verbatim_serves_an_upstream_that_expires_within_a_week_with_a_warning() {
    let env = Env::new();
    let soon = UpstreamIndex::Verified {
        expires: Utc::now() + chrono::Duration::days(2),
        signer: "signer".into(),
        root_index: BTreeMap::new(),
    };
    let tree = upstream_tree(&["ns/keep"], true);
    env.publish(&verbatim_spec(), ServedIndex::Verbatim, &soon, Some(&tree), None)
        .await
        .expect("a near expiry warns, never fails");
    assert!(env.output.join("upstream/c/index.json").exists());
}

#[tokio::test]
async fn a_failing_signer_leaves_the_served_tree_untouched_and_records_nothing() {
    let env = Env::new();
    env.seed_signable().await;
    let before = snapshot(&env.output);
    let spec = spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n");
    let failing = FakeSigner {
        fail_with: Some(75),
        ..FakeSigner::default()
    };
    let error = env
        .publish(&spec, ServedIndex::MirrorSigned, &verified(), None, Some(&failing))
        .await
        .expect_err("a failing signer fails the source");
    assert_eq!(error.slug(), Some("index_sign_failed"));
    assert_eq!(failing.calls().len(), 1, "the signer ran on the staged tree");
    assert_eq!(
        snapshot(&env.output),
        before,
        "the served tree is byte-identical, no stage left"
    );
    assert_eq!(env.log.events(), vec![]);
}

// ── What a mirror-signed stage must hold before it is signed ────────────────

/// A catalog listing `keys`, each entry the digest of `root_bytes(key)`.
fn catalog_listing(keys: &[&str]) -> Vec<u8> {
    upstream_tree(keys, false).catalog
}

/// A served tree whose catalog and roots agree: what an earlier run left.
fn seed_signable(output: &Path) {
    put(output, "upstream/config.json", b"{\"format_version\":1}");
    put(output, "upstream/c/index.json", &catalog_listing(&["ns/keep"]));
    put(output, "upstream/c/index.json.sigstore.json", b"old signature");
    put(output, "upstream/p/ns/keep.json", &root_bytes("ns/keep"));
    put(output, "upstream/p/ns/keep/o/sha256/aa.json", b"keep object");
}

fn mirror_signed_spec() -> RegistrySpec {
    spec("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n")
}

/// Publish the tree under `env` mirror-signed and return the error, asserting
/// the signer never ran and the served tree is as it was.
async fn refused_before_signing(env: &Env) -> MirrorError {
    let before = snapshot(&env.output);
    let signer = FakeSigner::default();
    let error = env
        .publish(
            &mirror_signed_spec(),
            ServedIndex::MirrorSigned,
            &verified(),
            None,
            Some(&signer),
        )
        .await
        .expect_err("the stage is not signed");
    assert_eq!(signer.calls(), vec![], "nothing was signed");
    assert_eq!(
        snapshot(&env.output),
        before,
        "the served tree is byte-identical, no stage left"
    );
    assert_eq!(env.log.events(), vec![]);
    error
}

#[tokio::test]
async fn a_seed_that_agrees_with_its_catalog_is_signed() {
    let env = Env::new();
    env.seed_signable().await;
    // An object directory without its root is a failed copy's leftover, not a root.
    put(&env.output, "upstream/p/ns/orphan/o/sha256/bb.json", b"orphan object");
    let signer = FakeSigner::default();
    env.publish(
        &mirror_signed_spec(),
        ServedIndex::MirrorSigned,
        &verified(),
        None,
        Some(&signer),
    )
    .await
    .expect("a consistent seed signs");
    assert_eq!(signer.calls().len(), 1);
}

#[tokio::test]
async fn a_seeded_root_that_no_longer_matches_its_catalog_entry_is_not_signed_over() {
    let env = Env::new();
    env.seed_signable().await;
    put(&env.output, "upstream/p/ns/keep.json", b"tampered");
    let error = refused_before_signing(&env).await;
    assert_eq!(error.slug(), Some("root_catalog_mismatch"), "{error}");
    assert!(error.to_string().contains("does not match"), "{error}");
}

#[tokio::test]
async fn a_listed_package_whose_root_is_missing_from_the_seed_is_not_signed_over() {
    let env = Env::new();
    env.seed_signable().await;
    std::fs::remove_file(env.output.join("upstream/p/ns/keep.json")).expect("remove the root");
    let error = refused_before_signing(&env).await;
    assert_eq!(error.slug(), Some("root_catalog_mismatch"), "{error}");
    assert!(error.to_string().contains("is missing"), "{error}");
}

#[tokio::test]
async fn a_root_on_disk_that_the_seeded_catalog_does_not_list_is_not_signed_over() {
    let env = Env::new();
    env.seed_signable().await;
    put(&env.output, "upstream/p/ns/extra.json", &root_bytes("ns/extra"));
    let error = refused_before_signing(&env).await;
    assert_eq!(error.slug(), Some("root_catalog_mismatch"), "{error}");
    assert!(error.to_string().contains("not listed"), "{error}");
}

#[tokio::test]
async fn a_seeded_catalog_that_is_not_a_catalog_is_not_signed_over() {
    let env = Env::new();
    env.seed_signable().await;
    put(&env.output, "upstream/c/index.json", b"not json");
    // The record follows the edit, so the check that fires is the staged-tree one.
    cache::record_served_catalog(&env.served_record_path().await, &[cache::digest_of(b"not json")])
        .await
        .expect("record");
    let error = refused_before_signing(&env).await;
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
}

// ── Catalog keys ────────────────────────────────────────────────────────────

#[test]
fn a_catalog_key_is_a_plain_repository_path_or_it_is_refused() {
    for good in ["pkg", "ns/pkg", "a/b/c", "ns/pkg-1.2_x"] {
        check_catalog_key("up", good).unwrap_or_else(|error| panic!("{good:?}: {error}"));
    }
    for bad in [
        "", "/a", "a/", "a//b", "a/./b", "a/../b", "..", "../a", "a\\b", "C:x", "a:b", "a\nb", "a\0b",
        // A colon past the first segment is no drive prefix, so only the segment rule refuses it.
        "ns/a:b", "ns/C:x",
    ] {
        assert!(check_catalog_key("up", bad).is_err(), "{bad:?} must be refused");
    }
}

#[tokio::test]
async fn a_verbatim_catalog_key_that_is_not_its_own_normal_form_writes_nothing() {
    let env = Env::new();
    seed_served(&env.output);
    let before = snapshot(&env.output);
    // `a/../b` resolves to `b`, inside the tree, and so passes a containment check alone.
    let tree = upstream_tree(&["a/../b"], true);
    let error = env
        .publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect_err("the key is refused");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
    assert!(error.to_string().contains("not a repository path"), "{error}");
    assert_eq!(snapshot(&env.output), before);
    assert_eq!(env.log.events(), vec![]);
}

// ── Writer guards ───────────────────────────────────────────────────────────

#[tokio::test]
async fn verbatim_and_mirror_signed_refuse_the_served_tree_as_their_target() {
    for (spec, served, tree) in [
        (
            verbatim_spec(),
            ServedIndex::Verbatim,
            Some(upstream_tree(&["ns/keep"], true)),
        ),
        (mirror_signed_spec(), ServedIndex::MirrorSigned, None),
    ] {
        let env = Env::new();
        env.seed_signable().await;
        let before = snapshot(&env.output);
        let signer = FakeSigner::default();
        let error = env
            .publish_into(
                (&OutputTarget::InPlace, None),
                &spec,
                served,
                &verified(),
                tree.as_ref(),
                Some(&signer),
            )
            .await
            .expect_err("an in-place target is refused");
        assert!(
            matches!(error, MirrorError::IndexWriteError(_)),
            "{served:?}: {error:?}"
        );
        assert_eq!(signer.calls(), vec![], "{served:?} signed in place");
        assert_eq!(snapshot(&env.output), before, "{served:?} wrote the served tree");
        assert_eq!(env.log.events(), vec![]);
    }
}

#[tokio::test]
async fn a_verified_verbatim_upstream_without_signature_bytes_never_deletes_the_served_signature() {
    let env = Env::new();
    seed_served(&env.output);
    let before = snapshot(&env.output);
    let tree = upstream_tree(&["ns/keep"], false);
    let error = env
        .publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect_err("a verified index is served with its signature or not at all");
    assert!(matches!(error, MirrorError::IndexWriteError(_)), "{error:?}");
    assert_eq!(snapshot(&env.output), before, "the served signature survives");
    assert!(env.output.join("upstream/c/index.json.sigstore.json").exists());
}

// ── What the writers record and write ───────────────────────────────────────

#[tokio::test]
async fn the_recorded_short_circuit_digest_is_the_one_the_caller_handed_in_for_every_mode() {
    for (spec, served, tree) in [
        (
            verbatim_spec(),
            ServedIndex::Verbatim,
            Some(upstream_tree(&["ns/keep"], true)),
        ),
        (mirror_signed_spec(), ServedIndex::MirrorSigned, None),
    ] {
        let env = Env::new();
        if served == ServedIndex::MirrorSigned {
            env.seed_signable().await;
        }
        let signer = FakeSigner::default();
        env.publish(&spec, served, &verified(), tree.as_ref(), Some(&signer))
            .await
            .expect("publishes");
        let path = cache::digest_file(&env.directory.path().join("cache"), &env.output, "upstream")
            .await
            .expect("digest path");
        assert_eq!(
            cache::read_recorded_digest(&path).await.expect("readable").as_deref(),
            Some("sha256:abc"),
            "{served:?} records what the next run compares against"
        );
    }
}

#[test]
fn an_upstream_expiring_within_a_week_is_warned_about_and_one_beyond_is_not() {
    let now = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).single().expect("instant");
    let in_days = |days| now + chrono::Duration::days(days);
    let warning = expiry_warning("up", in_days(2), now).expect("2 days left warns");
    assert!(warning.contains("'up'") && warning.contains("in 2 days"), "{warning}");
    assert!(
        expiry_warning("up", now + chrono::Duration::days(6) + chrono::Duration::hours(23), now).is_some(),
        "6 whole days left warns"
    );
    assert!(
        expiry_warning("up", in_days(7), now).is_none(),
        "exactly a week does not"
    );
    assert!(expiry_warning("up", in_days(30), now).is_none());
    let lapsed = expiry_warning("up", in_days(-3), now).expect("already past warns");
    assert!(lapsed.contains("in 0 hours"), "never a negative count: {lapsed}");
}

#[test]
fn the_expiry_warning_rounds_up_and_counts_hours_under_a_day() {
    let now = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).single().expect("instant");
    let left = |duration| expiry_warning("up", now + duration, now).expect("warns");
    // A day of lifetime read back a little later is a day, not zero.
    let one_day = left(chrono::Duration::days(1) - chrono::Duration::minutes(1));
    assert!(one_day.contains("in 1 day;"), "{one_day}");
    let almost = left(chrono::Duration::days(7) - chrono::Duration::minutes(1));
    assert!(almost.contains("in 7 days"), "{almost}");
    let hours = left(chrono::Duration::hours(22) + chrono::Duration::minutes(30));
    assert!(hours.contains("in 23 hours"), "{hours}");
    let hour = left(chrono::Duration::minutes(5));
    assert!(hour.contains("in 1 hour;"), "{hour}");
}

#[tokio::test]
async fn verbatim_writes_the_mirrors_own_config_json_never_one_of_the_upstreams() {
    // What `write_config_json` writes for an empty tree, the one source of
    // `config.json` in every mode.
    let scratch = tempfile::tempdir().expect("tempdir");
    write_config_json(
        &build_index_store(scratch.path(), &scratch.path().join("locks")),
        "upstream",
    )
    .await
    .expect("the mirror's own config.json");
    let own = std::fs::read(scratch.path().join("upstream/config.json")).expect("config.json");

    let env = Env::new();
    let tree = upstream_tree(&["ns/keep"], true);
    env.publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect("publishes");
    assert_eq!(
        std::fs::read(env.output.join("upstream/config.json")).expect("config.json"),
        own,
        "a fresh tree gets write_config_json's bytes and no document the verbatim tree carries"
    );

    // Write-if-absent: a `config.json` the operator already serves, with
    // `name_segments` of their own, is kept, never replaced from either side.
    let env = Env::new();
    let authored = br#"{"format_version":1,"name_segments":2}"#;
    put(&env.output, "upstream/config.json", authored);
    env.publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect("publishes");
    assert_eq!(
        std::fs::read(env.output.join("upstream/config.json")).expect("config.json"),
        authored
    );
}

// ── The record of what this mirror last published ───────────────────────────

#[tokio::test]
async fn a_mirror_signed_publish_records_the_digest_of_the_published_catalog() {
    let env = Env::new();
    env.seed_signable().await;
    let signer = FakeSigner::default();
    env.publish(
        &mirror_signed_spec(),
        ServedIndex::MirrorSigned,
        &verified(),
        None,
        Some(&signer),
    )
    .await
    .expect("a recorded seed signs");
    let served = std::fs::read(env.output.join("upstream/c/index.json")).expect("served catalog");
    assert_eq!(
        std::fs::read_to_string(env.served_record_path().await).expect("record"),
        format!("{}\n", cache::digest_of(&served)),
        "one settled line, the digest of what is now served"
    );
}

#[tokio::test]
async fn a_verbatim_publish_records_the_digest_of_the_upstream_catalog() {
    let env = Env::new();
    let tree = upstream_tree(&["ns/keep"], true);
    env.publish(&verbatim_spec(), ServedIndex::Verbatim, &verified(), Some(&tree), None)
        .await
        .expect("publishes");
    assert_eq!(
        std::fs::read_to_string(env.served_record_path().await).expect("record"),
        format!("{}\n", cache::digest_of(&tree.catalog)),
        "a later switch to mirror-signed finds its seed recognized"
    );
}

#[tokio::test]
async fn a_failed_sign_leaves_the_record_byte_identical() {
    let env = Env::new();
    env.seed_signable().await;
    let path = env.served_record_path().await;
    let before = std::fs::read(&path).expect("record");
    let failing = FakeSigner {
        fail_with: Some(75),
        ..FakeSigner::default()
    };
    env.publish(
        &mirror_signed_spec(),
        ServedIndex::MirrorSigned,
        &verified(),
        None,
        Some(&failing),
    )
    .await
    .expect_err("a failing signer fails the source");
    assert_eq!(std::fs::read(&path).expect("record"), before);
}

#[tokio::test]
async fn an_unrecorded_served_tree_is_not_signed_by_the_publish_path() {
    let env = Env::new();
    seed_signable(&env.output);
    let signer = FakeSigner::default();
    let guard = stage::seed_guard(&ServedIndex::MirrorSigned, &env.cache(), &env.output, "upstream")
        .await
        .expect("guard");
    let error = stage::output_target(&ServedIndex::MirrorSigned, &env.output, "upstream", guard)
        .await
        .expect_err("no record, no stage");
    assert_eq!(error.slug(), Some("served_index_unrecognized"));
    assert_eq!(signer.calls(), vec![]);
}

#[tokio::test]
async fn an_in_place_publish_forgets_the_record() {
    let env = Env::new();
    env.seed_signable().await;
    let path = env.served_record_path().await;
    assert!(path.exists());
    let (spec, upstream) = (spec("", ""), UpstreamIndex::UncheckedAbsent);
    env.publish(&spec, ServedIndex::DerivedUnsigned, &upstream, None, None)
        .await
        .expect("a derived publish succeeds");
    assert!(!path.exists(), "an unsigned tree must not stay recognized");
}

/// One run that stages, announces the new catalog and stops before the swap.
async fn failed_swap_run(env: &Env, catalog: &[u8]) -> Vec<String> {
    let (spec, upstream) = (mirror_signed_spec(), verified());
    let guard = stage::seed_guard(&ServedIndex::MirrorSigned, &env.cache(), &env.output, "upstream")
        .await
        .expect("guard");
    let (target, seed_digest) = stage::output_target(&ServedIndex::MirrorSigned, &env.output, "upstream", guard)
        .await
        .expect("the target");
    let staged = IndexStore::new(target.write_root(&env.output)).source_catalog_path("upstream");
    std::fs::create_dir_all(staged.parent().expect("catalog dir")).expect("catalog dir");
    std::fs::write(&staged, catalog).expect("staged catalog");
    let (cache, inputs) = (env.cache(), inputs(&spec, &upstream));
    let publish = ServedIndexPublish {
        cache_root: &cache,
        ..sign_input(&env.output, &spec, &upstream, &target, &env.log, None, &inputs)
    };
    let publish = ServedIndexPublish { seed_digest, ..publish };
    announce_staged_catalog(&publish).await.expect("announced");
    match cache::read_served_catalog(&env.served_record_path().await)
        .await
        .expect("record")
    {
        cache::ServedRecord::Digests(digests) => digests,
        other => panic!("expected digests, got {other:?}"),
    }
}

#[tokio::test]
async fn the_pending_record_holds_the_seed_and_the_new_digest_however_many_swaps_fail() {
    let env = Env::new();
    env.seed_signable().await;
    let seed = cache::digest_of(&catalog_listing(&["ns/keep"]));

    let first = failed_swap_run(&env, b"catalog one").await;
    assert_eq!(first, [seed.clone(), cache::digest_of(b"catalog one")]);
    let second = failed_swap_run(&env, b"catalog two").await;
    assert_eq!(
        second,
        [seed, cache::digest_of(b"catalog two")],
        "the failed first run's digest is not carried over"
    );
}

#[tokio::test]
async fn after_a_reset_the_pending_record_holds_only_the_new_digest() {
    let env = Env::new();
    env.seed_signable().await;
    failed_swap_run(&env, b"catalog one").await;
    // The operator moved the served tree out: nothing is seeded any more.
    std::fs::remove_dir_all(env.output.join("upstream")).expect("reset");

    let after = failed_swap_run(&env, b"catalog two").await;
    assert_eq!(after, [cache::digest_of(b"catalog two")]);
}

#[cfg(unix)]
#[test]
fn an_atomic_write_is_world_readable() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("up/p/root.json");
    write_atomically(&path, b"{}").expect("write");
    let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o644, "tempfile's private 0600 must not reach the served tree");
}
