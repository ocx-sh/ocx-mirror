// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `--adopt-served-index` through [`execute_registry_sync`]: the act returns
//! before any registry is contacted, so it runs whole against a tempdir. Each
//! write is asserted on the record file and the served tree, never on a return
//! value alone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::super::*;
use super::options;
use crate::registry_sync::cache::ServedRecord;
use crate::registry_sync::report::AdoptionOutcome;

const AS_NAME: &str = "ocx.sh";
const SIGNED: &str = "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n";
const SECOND: &str = "second.example";
const SECOND_SOURCE: &str = "  - registry: localhost:5003\n    index: http://127.0.0.1:9\n    as: second.example\n";

struct Fixture {
    _directory: tempfile::TempDir,
    output: PathBuf,
    cache: PathBuf,
}

impl Fixture {
    /// An output tree serving `ocx.sh` with `catalog` as its `c/index.json`.
    fn serving(catalog: &[u8]) -> Self {
        let directory = tempfile::tempdir().expect("tempdir");
        let output = directory.path().join("public");
        let cache = directory.path().join("cache");
        let served = output.join(AS_NAME);
        std::fs::create_dir_all(served.join("c")).expect("c");
        std::fs::create_dir_all(served.join("p/kitware")).expect("p");
        std::fs::write(served.join("c/index.json"), catalog).expect("catalog");
        std::fs::write(served.join("p/kitware/cmake.json"), b"root with a stale tag").expect("root");
        Self {
            _directory: directory,
            output,
            cache,
        }
    }

    /// `ocx.sh`'s index lives at port 9, which nothing answers: a run that goes
    /// past the act fails at the pre-flight instead of reaching a registry.
    fn spec(&self, top: &str, source: &str) -> RegistrySpec {
        let document = format!(
            r#"
target:
  registry: localhost:5002
  repository: mirror
output: {}
destination: "{{registry}}/{{namespace}}/{{package}}"
{top}sources:
  - registry: localhost:5001
    index: http://127.0.0.1:9
    as: {AS_NAME}
{source}"#,
            self.output.display()
        );
        serde_yaml_ng::from_str(&document).expect("the test spec parses")
    }

    fn options(&self, adopt: Option<Vec<String>>, dry_run: bool) -> RegistrySyncOptions {
        let mut options = options();
        options.cache_dir = Some(self.cache.clone());
        options.adopt_served_index = adopt;
        options.dry_run = dry_run;
        options
    }

    async fn record_path(&self) -> PathBuf {
        self.record_path_of(AS_NAME).await
    }

    async fn record_path_of(&self, as_name: &str) -> PathBuf {
        cache::served_catalog_file(&self.cache, &self.output, as_name)
            .await
            .expect("record path")
    }

    async fn record(&self) -> ServedRecord {
        self.record_of(AS_NAME).await
    }

    async fn record_of(&self, as_name: &str) -> ServedRecord {
        cache::read_served_catalog(&self.record_path_of(as_name).await)
            .await
            .expect("read record")
    }

    /// A second served source `SECOND` with `catalog`; pass [`SECOND_SOURCE`] to `spec`.
    fn serve_second(&self, catalog: &[u8]) {
        let served = self.output.join(SECOND);
        std::fs::create_dir_all(served.join("c")).expect("c");
        std::fs::write(served.join("c/index.json"), catalog).expect("catalog");
    }

    /// The next run's seed check, exactly as `copy_sources` calls it.
    async fn seed_check(&self) -> Result<Option<String>, MirrorError> {
        let guard = stage::seed_guard(&ServedIndex::MirrorSigned, &self.cache, &self.output, AS_NAME).await?;
        let (target, seed) = stage::output_target(&ServedIndex::MirrorSigned, &self.output, AS_NAME, guard).await?;
        stage::discard(&target, &self.output, AS_NAME).await?;
        Ok(seed)
    }

    fn served_tree(&self) -> BTreeMap<String, Vec<u8>> {
        snapshot(&self.output.join(AS_NAME))
    }
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut queue = vec![root.to_path_buf()];
    while let Some(directory) = queue.pop() {
        for entry in std::fs::read_dir(&directory).expect("read directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                queue.push(path);
            } else {
                files.insert(path.display().to_string(), std::fs::read(&path).expect("read"));
            }
        }
    }
    files
}

fn bare() -> Option<Vec<String>> {
    Some(Vec::new())
}

fn the_adoption(report: &RegistrySyncReport) -> &report::ServedIndexAdoption {
    report.sources[0]
        .index
        .served_index_adoption
        .as_ref()
        .expect("the act reports every source")
}

#[tokio::test]
async fn adopting_an_unrecorded_tree_records_its_digest_and_the_next_seed_check_accepts_it() {
    let fixture = Fixture::serving(b"catalog served");
    let digest = cache::digest_of(b"catalog served");
    let spec = fixture.spec(SIGNED, "");
    let before = fixture.served_tree();
    assert!(
        matches!(fixture.seed_check().await, Err(MirrorError::ServedIndexUnrecognized(_))),
        "fixture: without a record the seed is refused"
    );

    let report = execute_registry_sync(&spec, &fixture.options(bare(), false))
        .await
        .expect("the act adopts");

    let adoption = the_adoption(&report);
    assert_eq!(adoption.outcome, AdoptionOutcome::Adopted);
    assert_eq!(adoption.digest.as_deref(), Some(digest.as_str()));
    assert_eq!(fixture.record().await, ServedRecord::Digests(vec![digest.clone()]));
    assert_eq!(
        fixture.served_tree(),
        before,
        "the served tree is not rebuilt or touched"
    );
    assert_eq!(
        fixture.seed_check().await.expect("the adopted seed is accepted"),
        Some(digest),
        "the seed check hashes the bytes the act recorded"
    );
}

#[tokio::test]
async fn without_the_flag_a_run_adopts_nothing() {
    let fixture = Fixture::serving(b"catalog served");
    let spec = fixture.spec(SIGNED, "");

    // Fails at the pre-flight (nothing answers the index); only the record matters.
    let _ = execute_registry_sync(&spec, &fixture.options(None, false)).await;

    assert_eq!(fixture.record().await, ServedRecord::Absent, "never implicit");
    assert!(matches!(
        fixture.seed_check().await,
        Err(MirrorError::ServedIndexUnrecognized(_))
    ));
}

#[tokio::test]
async fn a_contradicting_record_is_overridden_only_by_naming_the_served_digest() {
    let fixture = Fixture::serving(b"catalog edited by hand");
    let served = cache::digest_of(b"catalog edited by hand");
    let recorded = cache::digest_of(b"catalog the mirror published");
    cache::record_served_catalog(&fixture.record_path().await, std::slice::from_ref(&recorded))
        .await
        .expect("record");
    let spec = fixture.spec(SIGNED, "");

    let error = execute_registry_sync(&spec, &fixture.options(bare(), false))
        .await
        .expect_err("the bare flag does not override a record");
    assert!(matches!(error, MirrorError::ServedIndexUnrecognized(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::DataError);
    let message = error.to_string();
    assert!(message.contains("changed after this mirror published it"), "{message}");
    assert!(message.contains(&served) && message.contains("sha256sum"), "{message}");
    assert!(
        message.contains("'--adopt-served-index=sha256:<that hex>'"),
        "{message}"
    );
    assert!(
        !message.contains(&format!("--adopt-served-index={served}")),
        "{message}"
    );
    assert!(
        message.find("Move") < message.find("sha256sum"),
        "reset first: {message}"
    );
    assert_eq!(fixture.record().await, ServedRecord::Digests(vec![recorded.clone()]));

    let other = cache::digest_of(b"some other catalog");
    let error = execute_registry_sync(&spec, &fixture.options(Some(vec![other]), false))
        .await
        .expect_err("a digest nothing serves is refused");
    assert_eq!(error.slug(), Some("served_index_unrecognized"), "{error}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::DataError);
    assert_eq!(fixture.record().await, ServedRecord::Digests(vec![recorded]));

    let report = execute_registry_sync(&spec, &fixture.options(Some(vec![served.clone()]), false))
        .await
        .expect("naming the served digest adopts it");
    assert_eq!(the_adoption(&report).outcome, AdoptionOutcome::Adopted);
    assert_eq!(fixture.record().await, ServedRecord::Digests(vec![served.clone()]));
    assert_eq!(fixture.seed_check().await.expect("accepted"), Some(served));
}

#[tokio::test]
async fn a_record_that_already_holds_the_served_digest_is_left_as_it_is() {
    let fixture = Fixture::serving(b"catalog new");
    let pending = vec![cache::digest_of(b"catalog old"), cache::digest_of(b"catalog new")];
    let path = fixture.record_path().await;
    cache::record_served_catalog(&path, &pending).await.expect("record");
    let before = std::fs::read(&path).expect("record bytes");

    let report = execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), false))
        .await
        .expect("a no-op succeeds");

    assert_eq!(the_adoption(&report).outcome, AdoptionOutcome::AlreadyRecognized);
    assert_eq!(std::fs::read(&path).expect("record bytes"), before, "not rewritten");
}

#[tokio::test]
async fn a_spec_without_a_mirror_signed_source_is_refused_and_writes_nothing() {
    let fixture = Fixture::serving(b"catalog served");
    for (top, source, names) in [
        (SIGNED, "    index_copy: verbatim\n", "index_copy: verbatim"),
        ("", "", "index_sign"),
    ] {
        let error = execute_registry_sync(&fixture.spec(top, source), &fixture.options(bare(), false))
            .await
            .expect_err("nothing to adopt");
        assert!(matches!(error, MirrorError::AdoptServedIndexRefused(_)), "{error:?}");
        assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::ConfigError);
        assert!(error.to_string().contains(names), "{error}");
        assert_eq!(fixture.record().await, ServedRecord::Absent);
    }
    // The same fixture with a mirror-signed source adopts, so the refusals above
    // were not a fixture that could adopt nothing.
    execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), false))
        .await
        .expect("adopts");
    assert!(matches!(fixture.record().await, ServedRecord::Digests(_)));
}

#[tokio::test]
async fn a_dry_run_reports_the_digest_and_writes_nothing() {
    let fixture = Fixture::serving(b"catalog served");
    let before = fixture.served_tree();

    let report = execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), true))
        .await
        .expect("a dry run reports");

    let adoption = the_adoption(&report);
    assert_eq!(adoption.outcome, AdoptionOutcome::WouldAdopt);
    assert_eq!(adoption.digest, Some(cache::digest_of(b"catalog served")));
    assert_eq!(fixture.record().await, ServedRecord::Absent);
    assert!(!fixture.record_path().await.exists());
    assert_eq!(fixture.served_tree(), before);
}

#[tokio::test]
async fn nothing_served_is_nothing_to_adopt() {
    let fixture = Fixture::serving(b"unused");
    std::fs::remove_dir_all(fixture.output.join(AS_NAME)).expect("remove served tree");

    let report = execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), false))
        .await
        .expect("nothing to do is not a failure");

    assert_eq!(the_adoption(&report).outcome, AdoptionOutcome::NothingServed);
    assert_eq!(fixture.record().await, ServedRecord::Absent);
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_catalog_is_refused_and_not_followed() {
    let fixture = Fixture::serving(b"unused");
    let outside = fixture.output.parent().expect("parent").join("outside.json");
    std::fs::write(&outside, b"catalog outside the tree").expect("outside");
    let catalog = fixture.output.join(AS_NAME).join("c/index.json");
    std::fs::remove_file(&catalog).expect("remove");
    std::os::unix::fs::symlink(&outside, &catalog).expect("symlink");

    let error = execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), false))
        .await
        .expect_err("a symlinked catalog is not adopted");

    assert_eq!(error.slug(), Some("served_index_unrecognized"), "{error}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::DataError);
    assert!(error.to_string().contains("symlink"), "{error}");
    assert_eq!(fixture.record().await, ServedRecord::Absent);
}

#[tokio::test]
async fn the_act_waits_for_the_run_lock_another_run_holds() {
    let fixture = Fixture::serving(b"catalog served");
    let spec = fixture.spec(SIGNED, "");
    let options = fixture.options(bare(), false);
    let locks = cache::locks_dir(&fixture.cache, &fixture.output).await.expect("locks");
    let held = acquire_run_lock(&locks, std::time::Duration::from_secs(1))
        .await
        .expect("the other run locks");

    // Not spawned: the run's future is not `Send`. Polled here instead.
    let act = execute_registry_sync(&spec, &options);
    tokio::pin!(act);
    tokio::time::timeout(std::time::Duration::from_millis(400), &mut act)
        .await
        .expect_err("the act waits while another run holds the lock");
    assert_eq!(
        fixture.record().await,
        ServedRecord::Absent,
        "nothing is written under another run's lock"
    );

    drop(held);
    act.await.expect("the act adopts once the lock is free");
    assert!(matches!(fixture.record().await, ServedRecord::Digests(_)));
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_source_or_catalog_directory_is_refused_and_not_followed() {
    for link in [AS_NAME.to_owned(), format!("{AS_NAME}/c")] {
        let fixture = Fixture::serving(b"catalog served");
        let real = fixture.output.parent().expect("parent").join("real");
        std::fs::rename(fixture.output.join(&link), &real).expect("move the directory out");
        std::os::unix::fs::symlink(&real, fixture.output.join(&link)).expect("symlink");

        let error = execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), false))
            .await
            .expect_err("a symlinked directory is not followed");

        assert_eq!(error.slug(), Some("served_index_unrecognized"), "{link}: {error}");
        assert!(error.to_string().contains("symlink"), "{link}: {error}");
        assert_eq!(fixture.record().await, ServedRecord::Absent, "{link}");
    }
}

#[tokio::test]
async fn a_named_digest_adopts_only_the_source_that_serves_it() {
    let fixture = Fixture::serving(b"catalog unrecorded");
    fixture.serve_second(b"catalog changed");
    let changed = cache::digest_of(b"catalog changed");
    let second_record = fixture.record_path_of(SECOND).await;
    cache::record_served_catalog(&second_record, &[cache::digest_of(b"catalog published")])
        .await
        .expect("record");
    let spec = fixture.spec(SIGNED, SECOND_SOURCE);

    let report = execute_registry_sync(&spec, &fixture.options(Some(vec![changed.clone()]), false))
        .await
        .expect("the named source is adopted");

    let outcomes: Vec<_> = report
        .sources
        .iter()
        .map(|source| (source.as_name.as_str(), the_outcome(source)))
        .collect();
    assert_eq!(
        outcomes,
        [(AS_NAME, AdoptionOutcome::NotNamed), (SECOND, AdoptionOutcome::Adopted)]
    );
    assert_eq!(
        fixture.record().await,
        ServedRecord::Absent,
        "a source with no record is not adopted unseen by another source's digest"
    );
    assert_eq!(fixture.record_of(SECOND).await, ServedRecord::Digests(vec![changed]));
}

#[tokio::test]
async fn a_refusal_of_a_later_source_writes_no_record_for_an_earlier_one() {
    for (top, second) in [
        (SIGNED, SECOND_SOURCE.to_owned()),
        (SIGNED, format!("{SECOND_SOURCE}    index_copy: verbatim\n")),
    ] {
        let fixture = Fixture::serving(b"catalog adoptable");
        fixture.serve_second(b"catalog changed");
        cache::record_served_catalog(
            &fixture.record_path_of(SECOND).await,
            &[cache::digest_of(b"catalog published")],
        )
        .await
        .expect("record");

        execute_registry_sync(&fixture.spec(top, &second), &fixture.options(bare(), false))
            .await
            .expect_err("the second source is refused");

        assert_eq!(fixture.record().await, ServedRecord::Absent, "{second}");
    }
}

fn the_outcome(source: &SourceReport) -> AdoptionOutcome {
    source
        .index
        .served_index_adoption
        .as_ref()
        .expect("the act reports every source")
        .outcome
}

#[tokio::test]
async fn a_damaged_record_is_named_as_the_record_not_the_tree() {
    let fixture = Fixture::serving(b"catalog served");
    std::fs::create_dir_all(fixture.record_path().await.parent().expect("parent")).expect("dir");
    std::fs::write(fixture.record_path().await, b"torn").expect("damaged record");

    let error = execute_registry_sync(&fixture.spec(SIGNED, ""), &fixture.options(bare(), false))
        .await
        .expect_err("a damaged record is not overridden by the bare flag");

    let message = error.to_string();
    assert!(message.contains("record is damaged"), "{message}");
    assert!(!message.contains("changed after"), "{message}");
    assert!(
        message.contains("'--adopt-served-index=sha256:<that hex>'"),
        "{message}"
    );
    assert_eq!(std::fs::read(fixture.record_path().await).expect("record"), b"torn");
}
