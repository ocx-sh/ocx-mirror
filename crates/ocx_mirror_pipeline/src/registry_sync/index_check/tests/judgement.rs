// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `check_source` end to end over key-signed catalogs: every cell of the
//! judgement table under `enforce` (exact error class and exit code) and
//! `warn` (exact verdict), and the `off` rows.

use chrono::{DateTime, Duration, TimeZone, Utc};
use ocx_index::IndexStore;
use tempfile::TempDir;

use super::super::*;
use super::fixture::{Key, REGISTRY, ROOT_DIGEST, catalog};
use super::source_on;

const AS_NAME: &str = "upstream";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2030, 6, 1, 0, 0, 0)
        .single()
        .expect("a valid instant")
}

fn in_days(days: i64) -> DateTime<Utc> {
    now() + Duration::days(days)
}

/// A cache root and an output tree that exists, as the run has them.
struct World {
    cache: TempDir,
    output: TempDir,
}

impl World {
    fn new() -> Self {
        Self {
            cache: TempDir::new().expect("tempdir"),
            output: TempDir::new().expect("tempdir"),
        }
    }

    async fn check(
        &self,
        source: &RegistrySource,
        catalog_bytes: &[u8],
        probe: &SignatureProbe,
    ) -> Result<UpstreamIndex, MirrorError> {
        check_source(&IndexCheckInput {
            source,
            as_name: AS_NAME,
            catalog_bytes,
            probe,
            cache_root: self.cache.path(),
            output: self.output.path(),
            now: now(),
        })
        .await
    }

    /// The served catalog path of the source, with its directories made.
    fn served_catalog(&self) -> std::path::PathBuf {
        let path = IndexStore::new(self.output.path()).source_catalog_path(AS_NAME);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        path
    }
}

/// A source on `REGISTRY` trusting `key`, at `level`.
fn trusting(key: &Key, level: IndexSignature) -> RegistrySource {
    let mut source = source_on(REGISTRY, Some(level));
    source.index_publishers = Some(key.publishers());
    source
}

/// The two modes that judge, for one signed catalog and one source shape.
struct Judged {
    enforce: Result<UpstreamIndex, MirrorError>,
    warn: Result<UpstreamIndex, MirrorError>,
}

async fn judged(world: &World, key: &Key, catalog_bytes: &[u8], bundle: Vec<u8>) -> Judged {
    let probe = SignatureProbe::Present(bundle);
    Judged {
        enforce: world
            .check(&trusting(key, IndexSignature::Enforce), catalog_bytes, &probe)
            .await,
        warn: world
            .check(&trusting(key, IndexSignature::Warn), catalog_bytes, &probe)
            .await,
    }
}

/// The verdict of a check that answered, never an error.
fn verdict(result: Result<UpstreamIndex, MirrorError>) -> UpstreamIndex {
    result.expect("the check answers with a verdict")
}

/// `enforce` fails with `kind`'s slug and exit class, `warn` answers `Refuted(kind)`.
fn assert_refuted(judged: Judged, kind: Refutation) {
    let error = judged.enforce.expect_err("enforce refuses");
    assert_eq!(error.slug(), Some(kind.slug()), "{error:?}");
    assert_eq!(error.kind_exit_code(), kind.code(), "{error:?}");
    assert_eq!(verdict(judged.warn), UpstreamIndex::Refuted(kind));
}

// ── verified ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_signature_by_a_listed_key_verifies_under_warn_and_enforce() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(10));
    let bundle = key.sign(&bytes, REGISTRY).await;

    let judged = judged(&world, &key, &bytes, bundle).await;
    for verdict in [judged.enforce, judged.warn] {
        let Ok(UpstreamIndex::Verified {
            expires,
            signer,
            root_index,
        }) = verdict
        else {
            panic!("a listed key's signature verifies: {verdict:?}");
        };
        assert_eq!(expires, in_days(10));
        assert!(signer.starts_with("key "), "{signer}");
        assert_eq!(
            root_index,
            std::collections::BTreeMap::from([("ns/pkg".to_string(), ROOT_DIGEST.to_string())]),
            "the roots come from the verified catalog bytes"
        );
    }
}

// ── absent and unreachable ──────────────────────────────────────────────────

#[tokio::test]
async fn an_absent_signature_is_79_unsigned_or_unchecked_by_mode() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(10));
    let probe = SignatureProbe::Absent;

    let error = world
        .check(&trusting(&key, IndexSignature::Enforce), &bytes, &probe)
        .await
        .expect_err("enforce refuses an absent signature");
    assert!(
        matches!(error, MirrorError::UpstreamIndexSignatureAbsent(_)),
        "{error:?}"
    );
    assert_eq!(error.kind_exit_code() as u8, 79);
    assert_eq!(
        verdict(world.check(&trusting(&key, IndexSignature::Warn), &bytes, &probe).await),
        UpstreamIndex::Unsigned
    );
    assert_eq!(
        verdict(world.check(&trusting(&key, IndexSignature::Off), &bytes, &probe).await),
        UpstreamIndex::UncheckedAbsent
    );
}

#[tokio::test]
async fn an_unreachable_signature_is_unreachable_in_every_mode() {
    let world = World::new();
    let key = Key::generate();
    for level in [IndexSignature::Enforce, IndexSignature::Warn, IndexSignature::Off] {
        assert_eq!(
            verdict(
                world
                    .check(
                        &trusting(&key, level),
                        &catalog(in_days(10)),
                        &SignatureProbe::Unreachable
                    )
                    .await
            ),
            UpstreamIndex::Unreachable,
            "{level:?}"
        );
    }
}

// ── off ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn off_never_judges_a_present_signature_nor_reads_the_mark() {
    let world = World::new();
    let key = Key::generate();
    // A mark that would refuse under any other mode, and bytes that are no signature.
    let mark = cache::mark_file(world.cache.path(), world.output.path(), AS_NAME)
        .await
        .expect("mark path");
    std::fs::create_dir_all(mark.parent().expect("a parent")).expect("mkdir");
    std::fs::write(&mark, "torn").expect("write");
    let probe = SignatureProbe::Present(b"not a bundle".to_vec());
    assert_eq!(
        verdict(
            world
                .check(&trusting(&key, IndexSignature::Off), &catalog(in_days(10)), &probe)
                .await
        ),
        UpstreamIndex::UncheckedPresent
    );
}

// ── refutations ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn bytes_that_are_not_a_bundle_are_invalid() {
    let world = World::new();
    let key = Key::generate();
    assert_refuted(
        judged(&world, &key, &catalog(in_days(10)), b"not a bundle".to_vec()).await,
        Refutation::Invalid,
    );
}

#[tokio::test]
async fn a_signature_over_other_bytes_is_invalid() {
    let world = World::new();
    let key = Key::generate();
    let signed = catalog(in_days(10));
    let bundle = key.sign(&signed, REGISTRY).await;
    assert_refuted(
        judged(&world, &key, &catalog(in_days(11)), bundle).await,
        Refutation::Invalid,
    );
}

#[tokio::test]
async fn a_bundle_over_the_cap_is_invalid_never_absent() {
    let world = World::new();
    let key = Key::generate();
    assert_refuted(
        judged(&world, &key, &catalog(in_days(10)), vec![b'x'; SIGNATURE_BYTES_CAP + 1]).await,
        Refutation::Invalid,
    );
}

#[tokio::test]
async fn a_signature_for_another_registry_is_invalid() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(10));
    let bundle = key.sign(&bytes, "other.example").await;
    assert_refuted(judged(&world, &key, &bytes, bundle).await, Refutation::Invalid);
}

#[tokio::test]
async fn an_expires_more_than_400_days_ahead_is_invalid() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(401));
    let bundle = key.sign(&bytes, REGISTRY).await;
    assert_refuted(judged(&world, &key, &bytes, bundle).await, Refutation::Invalid);
}

#[tokio::test]
async fn a_signed_body_that_is_not_a_catalog_is_invalid() {
    let world = World::new();
    let key = Key::generate();
    let bytes = br#"{"packages":{},"expires_at":"2030-06-11T00:00:00Z"}"#.to_vec();
    let bundle = key.sign(&bytes, REGISTRY).await;
    assert_refuted(judged(&world, &key, &bytes, bundle).await, Refutation::Invalid);
}

/// A key entry has no identity to mismatch, so a genuine signature by a key
/// the list does not name fails verification like any bad signature does; ocx's
/// own client answers the same. Only a keyless entry can be a mismatch.
#[tokio::test]
async fn a_signature_by_a_key_that_is_not_listed_is_invalid() {
    let world = World::new();
    let listed = Key::generate();
    let signer = Key::generate();
    let bytes = catalog(in_days(10));
    let bundle = signer.sign(&bytes, REGISTRY).await;
    assert_refuted(judged(&world, &listed, &bytes, bundle).await, Refutation::Invalid);
}

#[tokio::test]
async fn a_keyless_entry_of_an_instance_with_no_local_table_is_signer_not_listed() {
    // The host's `config.toml` supplies the instance tables, so the test pins it to none:
    // no user or `$OCX_HOME` tier is read and no table exists for the named instance.
    let _lock = ocx_mirror_test_support::OCX_ENV_LOCK.lock().await;
    let home = TempDir::new().expect("tempdir");
    let _env = ocx_mirror_test_support::EnvRestore::set(&[
        ("OCX_NO_CONFIG", Some("1")),
        ("OCX_HOME", home.path().to_str()),
        ("OCX_CONFIG", None),
    ]);

    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(10));
    let probe = SignatureProbe::Present(key.sign(&bytes, REGISTRY).await);
    let list = serde_json::json!([{
        "kind": "keyless",
        "identity": "me",
        "oidc_issuer": "https://token.actions.githubusercontent.com",
        "sigstore": "localhost:5555",
    }]);
    let mut enforce = source_on(REGISTRY, Some(IndexSignature::Enforce));
    enforce.index_publishers = Some(list.clone());
    let mut warn = source_on(REGISTRY, Some(IndexSignature::Warn));
    warn.index_publishers = Some(list);
    assert_refuted(
        Judged {
            enforce: world.check(&enforce, &bytes, &probe).await,
            warn: world.check(&warn, &bytes, &probe).await,
        },
        Refutation::SignerNotListed,
    );
}

#[tokio::test]
async fn a_signer_list_with_no_entry_this_build_knows_is_unrecognized() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(10));
    let probe = SignatureProbe::Present(key.sign(&bytes, REGISTRY).await);
    let mut enforce = source_on(REGISTRY, Some(IndexSignature::Enforce));
    enforce.index_publishers = Some(serde_json::json!([{ "kind": "a-future-kind" }]));
    let mut warn = source_on(REGISTRY, Some(IndexSignature::Warn));
    warn.index_publishers = enforce.index_publishers.clone();
    assert_refuted(
        Judged {
            enforce: world.check(&enforce, &bytes, &probe).await,
            warn: world.check(&warn, &bytes, &probe).await,
        },
        Refutation::Unrecognized,
    );
}

/// Load refuses `warn` and `enforce` with no signer list; past it, a list with no entry
/// is the 82 above, never a bad signature (65 `upstream_index_invalid`).
#[tokio::test]
async fn a_signed_upstream_with_no_signer_list_is_unrecognized_not_invalid() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(10));
    let probe = SignatureProbe::Present(key.sign(&bytes, REGISTRY).await);
    assert_refuted(
        Judged {
            enforce: world
                .check(&source_on(REGISTRY, Some(IndexSignature::Enforce)), &bytes, &probe)
                .await,
            warn: world
                .check(&source_on(REGISTRY, Some(IndexSignature::Warn)), &bytes, &probe)
                .await,
        },
        Refutation::Unrecognized,
    );
}

#[tokio::test]
async fn an_expired_signature_is_expired() {
    let world = World::new();
    let key = Key::generate();
    let bytes = catalog(in_days(-1));
    let bundle = key.sign(&bytes, REGISTRY).await;
    assert_refuted(judged(&world, &key, &bytes, bundle).await, Refutation::Expired);
}

// ── rollback ────────────────────────────────────────────────────────────────

/// Publish `expires` as the mark of the source, as a finished run does.
async fn publish(world: &World, expires: DateTime<Utc>) {
    cache::record_published(
        world.cache.path(),
        world.output.path(),
        AS_NAME,
        "digest",
        Some(expires),
    )
    .await
    .expect("record");
}

#[tokio::test]
async fn an_expires_below_a_mark_a_run_raised_is_a_rollback() {
    let world = World::new();
    let key = Key::generate();
    publish(&world, in_days(20)).await;
    let bytes = catalog(in_days(10));
    let bundle = key.sign(&bytes, REGISTRY).await;
    assert_refuted(judged(&world, &key, &bytes, bundle).await, Refutation::RolledBack);
}

#[tokio::test]
async fn an_expires_equal_to_or_above_the_mark_verifies() {
    let world = World::new();
    let key = Key::generate();
    publish(&world, in_days(10)).await;
    for days in [10, 11] {
        let bytes = catalog(in_days(days));
        let bundle = key.sign(&bytes, REGISTRY).await;
        let judged = judged(&world, &key, &bytes, bundle).await;
        assert!(matches!(judged.enforce, Ok(UpstreamIndex::Verified { .. })), "{days}");
        assert!(matches!(judged.warn, Ok(UpstreamIndex::Verified { .. })), "{days}");
    }
}

#[tokio::test]
async fn a_mark_that_cannot_be_read_refuses_as_a_rollback() {
    let world = World::new();
    let key = Key::generate();
    publish(&world, in_days(5)).await;
    let mark = cache::mark_file(world.cache.path(), world.output.path(), AS_NAME)
        .await
        .expect("mark path");
    std::fs::write(&mark, "garbage").expect("write");
    let bytes = catalog(in_days(10));
    let bundle = key.sign(&bytes, REGISTRY).await;
    assert_refuted(judged(&world, &key, &bytes, bundle).await, Refutation::RolledBack);
}

// ── the verbatim floor ──────────────────────────────────────────────────────

async fn verbatim(
    world: &World,
    key: &Key,
    level: IndexSignature,
    offered_days: i64,
) -> Result<UpstreamIndex, MirrorError> {
    let mut source = trusting(key, level);
    source.index_copy = IndexCopy::Verbatim;
    let bytes = catalog(in_days(offered_days));
    let bundle = key.sign(&bytes, REGISTRY).await;
    world.check(&source, &bytes, &SignatureProbe::Present(bundle)).await
}

fn write_served(world: &World, bytes: &[u8]) {
    std::fs::write(world.served_catalog(), bytes).expect("write the served catalog");
}

#[tokio::test]
async fn a_verbatim_source_refuses_an_expires_below_the_served_catalog_with_no_mark() {
    let world = World::new();
    let key = Key::generate();
    write_served(&world, &catalog(in_days(20)));
    let error = verbatim(&world, &key, IndexSignature::Enforce, 10)
        .await
        .expect_err("a fresh runner still refuses a rollback below what it serves");
    assert_eq!(error.slug(), Some("upstream_index_rolled_back"));
    assert_eq!(
        verdict(verbatim(&world, &key, IndexSignature::Warn, 10).await),
        UpstreamIndex::Refuted(Refutation::RolledBack)
    );
}

#[tokio::test]
async fn a_verbatim_source_accepts_an_expires_at_or_above_the_served_catalog() {
    let world = World::new();
    let key = Key::generate();
    write_served(&world, &catalog(in_days(10)));
    for days in [10, 12] {
        assert!(
            matches!(
                verbatim(&world, &key, IndexSignature::Enforce, days).await,
                Ok(UpstreamIndex::Verified { .. })
            ),
            "{days}"
        );
    }
}

#[tokio::test]
async fn a_verbatim_source_with_no_served_catalog_has_no_floor() {
    let world = World::new();
    let key = Key::generate();
    assert!(matches!(
        verbatim(&world, &key, IndexSignature::Enforce, 10).await,
        Ok(UpstreamIndex::Verified { .. })
    ));
}

#[tokio::test]
async fn a_verbatim_source_with_an_unparsable_served_catalog_fails_closed() {
    let world = World::new();
    let key = Key::generate();
    write_served(&world, b"{ torn");
    let error = verbatim(&world, &key, IndexSignature::Enforce, 10)
        .await
        .expect_err("a served catalog that cannot be read is not a missing one");
    assert_eq!(error.slug(), Some("upstream_index_rolled_back"));
    assert_eq!(
        verdict(verbatim(&world, &key, IndexSignature::Warn, 10).await),
        UpstreamIndex::Refuted(Refutation::RolledBack)
    );
}

#[tokio::test]
async fn a_served_catalog_with_no_expires_makes_no_floor() {
    // A derived tree before the switch to verbatim names no expiry to hold.
    let world = World::new();
    let key = Key::generate();
    write_served(&world, br#"{"format_version":1,"packages":{}}"#);
    assert!(matches!(
        verbatim(&world, &key, IndexSignature::Enforce, 10).await,
        Ok(UpstreamIndex::Verified { .. })
    ));
}

#[tokio::test]
async fn a_derived_source_ignores_the_served_catalog() {
    let world = World::new();
    let key = Key::generate();
    write_served(&world, &catalog(in_days(20)));
    let bytes = catalog(in_days(10));
    let bundle = key.sign(&bytes, REGISTRY).await;
    let source = trusting(&key, IndexSignature::Enforce);
    assert!(matches!(
        world.check(&source, &bytes, &SignatureProbe::Present(bundle)).await,
        Ok(UpstreamIndex::Verified { .. })
    ));
}
