// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The re-signing decisions, over a scripted [`Backend`]: what is verified, by
//! which digest, and what each outcome refuses. The registry-backed backend is
//! covered by `test/tests/test_registry_sync_resign.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use chrono::Utc;
use serde_json::{Value, json};

use super::*;
use crate::registry_copy::PlatformFilter;

/// The identity `resign.publisher` names in these tests, and the one the fake's
/// destination signs as.
const MIRROR: &str = "mirror@example.org";

fn digest(byte: u8) -> Digest {
    Digest::Sha256(format!("{byte:064x}"))
}

/// A well-formed keyless entry, so `parse_publishers` classifies it usable.
fn publisher(identity: &str) -> Value {
    json!({"kind": "keyless", "identity": identity, "oidc_issuer": "https://issuer.example"})
}

fn root_with(publishers: Option<Value>) -> Vec<u8> {
    let mut root = json!({"tags": {}});
    if let Some(publishers) = publishers {
        root["publishers"] = publishers;
    }
    serde_json::to_vec(&root).expect("a literal root serializes")
}

fn verified() -> UpstreamIndex {
    UpstreamIndex::Verified {
        expires: Utc::now(),
        signer: "signer".into(),
        root_index: BTreeMap::new(),
    }
}

fn sbom(kind: PredicateKind, predicate: &str) -> VerifiedSbom {
    VerifiedSbom {
        kind,
        predicate: predicate.as_bytes().to_vec(),
    }
}

/// A registry that answers from a script and writes down every call.
#[derive(Default)]
struct Fake {
    manifests: Vec<Digest>,
    /// Source digests whose signatures do not verify; the rest do.
    unsigned: BTreeSet<Digest>,
    /// Source SBOM answers; a digest not named has none.
    sboms: BTreeMap<Digest, SbomVerdict>,
    referrers: BTreeMap<Digest, usize>,
    /// Signature referrers each destination digest holds; one when not named.
    destination_referrers: BTreeMap<Digest, usize>,
    /// The identities that signed every source manifest; the destination holds
    /// the same signatures, copied verbatim.
    source_signers: Vec<String>,
    /// Destination digests that already carry a signature of the mirror's.
    already_ours: BTreeSet<Digest>,
    /// What every refusal says, when it is not the default.
    reason: Option<String>,
    sign_fails: bool,
    /// Destination digests whose mirror signature never verifies, even once signed.
    unverifiable_after_sign: BTreeSet<Digest>,
    /// The self-check refuses because the verifier ran out of scan budget.
    truncated_after_sign: bool,
    /// The first destination check already stops at the verifier's scan budget.
    truncated_before_sign: bool,
    /// The source signature check stops at the verifier's scan budget.
    truncated_at_source: bool,
    /// SBOMs the destination already holds under the mirror's own policy.
    destination_sboms: BTreeMap<Digest, Vec<VerifiedSbom>>,
    calls: Mutex<Vec<String>>,
}

impl Fake {
    fn with(manifests: &[Digest]) -> Self {
        Self {
            manifests: manifests.to_vec(),
            source_signers: vec!["a@b".to_string()],
            ..Self::default()
        }
    }

    fn note(&self, call: String) {
        self.calls.lock().expect("a test mutex").push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("a test mutex").clone()
    }

    fn reason(&self, default: &str) -> String {
        self.reason.clone().unwrap_or_else(|| default.to_string())
    }

    fn calls_starting(&self, prefix: &str) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| call.starts_with(prefix))
            .collect()
    }
}

/// Whether any of `signers` is one `policy` names: what the real verifier
/// decides from a certificate, so a policy-dependent decision is observable.
fn names_a_signer(policy: &CompiledPolicy, signers: &[String]) -> bool {
    signers.iter().any(|signer| {
        policy.backends.iter().any(|backend| {
            matches!(backend, ocx_trust::PolicyBackend::Keyless(keyless)
                if keyless.identity.as_ref().is_some_and(|rule| rule.matches(signer)))
        })
    })
}

impl Backend for Fake {
    async fn platform_manifests(&self) -> Result<Vec<Digest>, MirrorError> {
        self.note("platform_manifests".into());
        Ok(self.manifests.clone())
    }

    async fn signature_referrers(&self, subject: &Digest) -> usize {
        self.note(format!("referrers {subject}"));
        self.referrers.get(subject).copied().unwrap_or(1)
    }

    async fn verify_signature(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<Verdict, MirrorError> {
        self.note(format!("verify_signature {subject}"));
        if self.truncated_at_source {
            return Ok(Verdict::Truncated("signature candidate limit reached".into()));
        }
        Ok(
            if !self.unsigned.contains(subject) && names_a_signer(policy, &self.source_signers) {
                Verdict::Verified
            } else {
                Verdict::Refused(self.reason("identity mismatch"))
            },
        )
    }

    async fn verify_sboms(&self, subject: &Digest, _policy: &CompiledPolicy) -> Result<SbomVerdict, MirrorError> {
        self.note(format!("verify_sboms {subject}"));
        Ok(self
            .sboms
            .get(subject)
            .cloned()
            .unwrap_or_else(|| SbomVerdict::Verified(Vec::new())))
    }

    async fn destination_sboms(
        &self,
        subject: &Digest,
        _policy: &CompiledPolicy,
    ) -> Result<Vec<VerifiedSbom>, MirrorError> {
        self.note(format!("destination_sboms {subject}"));
        Ok(self.destination_sboms.get(subject).cloned().unwrap_or_default())
    }

    async fn verify_destination(&self, subject: &Digest, policy: &CompiledPolicy) -> Result<Verdict, MirrorError> {
        self.note(format!("verify_destination {subject}"));
        if self.truncated_before_sign && self.calls_starting("sign ").is_empty() {
            return Ok(Verdict::Truncated("signature candidate limit reached".into()));
        }
        let mut signers = self.source_signers.clone();
        if self.already_ours.contains(subject) || !self.calls_starting("sign ").is_empty() {
            signers.push(MIRROR.to_string());
        }
        if self.unverifiable_after_sign.contains(subject) {
            signers.retain(|signer| signer != MIRROR);
        }
        if self.truncated_after_sign && !self.calls_starting("sign ").is_empty() {
            return Ok(Verdict::Truncated("signature candidate limit reached".into()));
        }
        Ok(if names_a_signer(policy, &signers) {
            Verdict::Verified
        } else {
            Verdict::Refused(self.reason("no signature"))
        })
    }

    async fn destination_signature_referrers(&self, subject: &Digest) -> Result<usize, MirrorError> {
        self.note(format!("destination_referrers {subject}"));
        Ok(self.destination_referrers.get(subject).copied().unwrap_or(1))
    }

    async fn sign(&self, subjects: &[Digest]) -> Result<(), MirrorError> {
        let listed: Vec<String> = subjects.iter().map(ToString::to_string).collect();
        self.note(format!("sign {}", listed.join(",")));
        if self.sign_fails {
            return Err(MirrorError::SignFailed {
                target: "destination".into(),
                code: 1,
            });
        }
        Ok(())
    }

    async fn attest(&self, subject: &Digest, sbom: &VerifiedSbom) -> Result<(), MirrorError> {
        self.note(format!("attest {subject} {:?}", sbom.kind));
        Ok(())
    }
}

async fn verify(fake: &Fake, upstream: &UpstreamIndex, root: &[u8]) -> Result<Option<ResignPlan>, MirrorError> {
    verify_all(fake, upstream, root, "ns/pkg", &publisher(MIRROR)).await
}

fn plan_of(manifests: &[Digest], sboms: &[(usize, VerifiedSbom)]) -> ResignPlan {
    ResignPlan {
        publishers: json!([publisher("upstream@example.org")]),
        platforms: manifests
            .iter()
            .enumerate()
            .map(|(index, digest)| VerifiedSubject {
                digest: digest.clone(),
                sboms: sboms
                    .iter()
                    .filter(|(at, _)| *at == index)
                    .map(|(_, sbom)| sbom.clone())
                    .collect(),
            })
            .collect(),
    }
}

// ── verify_before_copy ──────────────────────────────────────────────────────

#[tokio::test]
async fn a_listed_signer_yields_a_plan_naming_each_verified_digest() {
    let manifests = [digest(1), digest(2)];
    let fake = Fake::with(&manifests);
    let publishers = json!([publisher("a@b")]);

    let plan = verify(&fake, &verified(), &root_with(Some(publishers.clone())))
        .await
        .expect("both signatures verify")
        .expect("something is to be re-signed");

    assert_eq!(plan.publishers, publishers);
    let planned: Vec<&Digest> = plan.platforms.iter().map(|subject| &subject.digest).collect();
    assert_eq!(planned, manifests.iter().collect::<Vec<_>>());
}

#[tokio::test]
async fn every_signature_is_verified_by_the_digest_the_copy_will_push() {
    let manifests = [digest(1), digest(2)];
    let fake = Fake::with(&manifests);

    verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect("verifies");

    // Spelled by digest, never a tag: a tag in the call would be a subject the
    // copy might not push. Each digest is read twice, under the upstream's
    // publishers and under the mirror's alone.
    assert_eq!(
        fake.calls_starting("verify_signature"),
        manifests
            .iter()
            .flat_map(|manifest| std::iter::repeat_n(format!("verify_signature {manifest}"), 2))
            .collect::<Vec<_>>()
    );
    assert_eq!(fake.calls_starting("verify_sboms").len(), 2);
}

#[tokio::test]
async fn an_unlisted_signer_fails_the_package_with_77_naming_the_digest() {
    let manifests = [digest(1), digest(2)];
    let mut fake = Fake::with(&manifests);
    fake.unsigned.insert(manifests[1].clone());

    let error = verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect_err("the second manifest is not signed by a listed publisher");

    assert!(matches!(error, MirrorError::PackageSignerNotListed(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::PermissionDenied);
    let message = error.to_string();
    assert!(message.contains(&manifests[1].to_string()), "{message}");
    assert!(message.contains("ns/pkg"), "{message}");
}

#[tokio::test]
async fn a_source_check_cut_short_by_the_verifiers_budget_is_not_a_verified_signature() {
    let fake = Fake {
        truncated_at_source: true,
        ..Fake::with(&[digest(1)])
    };

    let error = verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect_err("a scan that ended without a match verified nothing");

    assert!(matches!(error, MirrorError::PackageSignerNotListed(_)), "{error:?}");
    assert!(fake.calls_starting("sign ").is_empty());
}

#[tokio::test]
async fn an_sbom_attestation_that_does_not_verify_fails_the_package_with_77() {
    let mut fake = Fake::with(&[digest(1)]);
    fake.sboms
        .insert(digest(1), SbomVerdict::Refused("signature invalid".into()));

    let error = verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect_err("an unverifiable SBOM stops the package");

    assert!(matches!(error, MirrorError::PackageSignerNotListed(_)), "{error:?}");
    assert!(error.to_string().contains("SBOM"), "{error}");
}

#[tokio::test]
async fn a_verified_sbom_is_carried_into_the_plan_with_its_kind_and_bytes() {
    let mut fake = Fake::with(&[digest(1)]);
    let cyclonedx = sbom(PredicateKind::CycloneDx, r#"{"bomFormat":"CycloneDX"}"#);
    fake.sboms
        .insert(digest(1), SbomVerdict::Verified(vec![cyclonedx.clone()]));

    let plan = verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect("verifies")
        .expect("a plan");

    assert_eq!(plan.platforms[0].sboms, vec![cyclonedx]);
}

#[tokio::test]
async fn a_root_without_publishers_fails_with_77_before_anything_is_read() {
    let absent = root_with(None);
    let empty = root_with(Some(json!([])));
    for (label, root) in [("absent", absent), ("empty", empty)] {
        let fake = Fake::with(&[digest(1)]);

        let error = verify(&fake, &verified(), &root).await.expect_err(label);

        assert!(
            matches!(error, MirrorError::NoUpstreamPublishers(_)),
            "{label}: {error:?}"
        );
        assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::PermissionDenied, "{label}");
        assert!(
            error
                .to_string()
                .contains("no publishers declared upstream; re-signing verifies before it signs"),
            "{label}: {error}"
        );
        assert!(
            fake.calls().is_empty(),
            "{label}: nothing is read first: {:?}",
            fake.calls()
        );
    }
}

#[tokio::test]
async fn publishers_that_name_no_usable_signer_fail_with_77() {
    // `parse_publishers` calls an unknown kind "unrecognised", and a list of
    // nothing else compiles to no policy at all.
    let root = root_with(Some(json!([{"kind": "from-the-future"}])));
    let fake = Fake::with(&[digest(1)]);

    let error = verify(&fake, &verified(), &root).await.expect_err("no usable entry");

    assert!(matches!(error, MirrorError::NoUpstreamPublishers(_)), "{error:?}");
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
}

#[tokio::test]
async fn an_upstream_index_that_is_not_verified_is_refused_before_anything_is_read() {
    let unverified = [
        UpstreamIndex::Unsigned,
        UpstreamIndex::UncheckedAbsent,
        UpstreamIndex::UncheckedPresent,
        UpstreamIndex::Unreachable,
        UpstreamIndex::Refuted(super::super::index_check::Refutation::Invalid),
    ];
    for upstream in unverified {
        let fake = Fake::with(&[digest(1)]);

        let error = verify(&fake, &upstream, &root_with(Some(json!([publisher("a@b")]))))
            .await
            .expect_err("publishers of an unauthenticated root are not trusted");

        assert!(
            matches!(error, MirrorError::ResignUnverified(_)),
            "{upstream:?}: {error:?}"
        );
        assert!(fake.calls().is_empty(), "{upstream:?}: {:?}", fake.calls());
    }
}

#[tokio::test]
async fn nothing_to_copy_means_nothing_to_re_sign() {
    let fake = Fake::with(&[]);

    let plan = verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect("nothing fails");

    assert_eq!(plan, None);
}

#[tokio::test]
async fn a_crowded_manifest_is_asked_about_and_not_refused() {
    let mut fake = Fake::with(&[digest(1)]);
    fake.referrers.insert(digest(1), 8);

    let plan = verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect("crowding warns, it does not fail");

    assert!(plan.is_some());
    assert_eq!(fake.calls_starting("referrers").len(), 1);
}

#[test]
fn seven_signature_referrers_is_crowded_and_six_is_not() {
    assert!(is_crowded(7));
    assert!(is_crowded(8));
    assert!(!is_crowded(6));
}

// ── sign_after_copy ─────────────────────────────────────────────────────────

#[tokio::test]
async fn every_unsigned_destination_manifest_is_signed_in_one_batch_by_digest() {
    let manifests = [digest(1), digest(2)];
    let fake = Fake::default();
    let plan = plan_of(&manifests, &[]);

    let outcome = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect("signs and the self-check passes");

    assert_eq!(outcome.signed, 2);
    assert_eq!(
        fake.calls_starting("sign "),
        vec![format!("sign {},{}", manifests[0], manifests[1])]
    );
}

#[tokio::test]
async fn a_manifest_that_already_carries_the_mirrors_signature_is_not_signed_again() {
    let manifests = [digest(1), digest(2)];
    let mut fake = Fake::default();
    fake.already_ours.insert(manifests[0].clone());
    let plan = plan_of(
        &manifests,
        &[
            (0, sbom(PredicateKind::Spdx, "{}")),
            (1, sbom(PredicateKind::CycloneDx, "{}")),
        ],
    );

    let outcome = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect("signs");

    // A re-run adds to nothing: each extra signature is a slot of the eight
    // candidates ocx's verifier inspects (ocx-sh/ocx#403).
    assert_eq!(fake.calls_starting("sign "), vec![format!("sign {}", manifests[1])]);
    assert_eq!(
        fake.calls_starting("attest "),
        vec![format!("attest {} CycloneDx", manifests[1])]
    );
    // Counts what this run signed, not what it found finished.
    assert_eq!(outcome.signed, 1);
}

/// A failed run's retry must not pile attestations up: keyless bundles differ every time, so a
/// repeat would add a referrer per run until the destination is crowded for good.
#[tokio::test]
async fn an_sbom_the_destination_already_holds_under_the_mirrors_policy_is_not_attested_again() {
    let manifests = [digest(1)];
    let mut fake = Fake::default();
    fake.destination_sboms.insert(
        manifests[0].clone(),
        vec![sbom(PredicateKind::CycloneDx, r#"{"a": 1}"#)],
    );
    let plan = plan_of(
        &manifests,
        &[
            (0, sbom(PredicateKind::CycloneDx, r#"{"a":1}"#)),
            (0, sbom(PredicateKind::Spdx, "{}")),
        ],
    );

    sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect("signs");

    // The held one matches by document, not by byte layout; the other is new.
    assert_eq!(
        fake.calls_starting("attest "),
        vec![format!("attest {} Spdx", manifests[0])]
    );
    assert_eq!(fake.calls_starting("sign ").len(), 1, "the signature still goes on");
}

#[tokio::test]
async fn each_verified_sbom_is_re_attested_on_its_own_digest_before_the_signature_is_filed() {
    let manifests = [digest(1), digest(2)];
    let fake = Fake::default();
    let plan = plan_of(
        &manifests,
        &[
            (0, sbom(PredicateKind::CycloneDx, "{}")),
            (1, sbom(PredicateKind::Spdx, "{}")),
        ],
    );

    sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect("signs");

    let calls = fake.calls();
    let attested: Vec<&String> = calls.iter().filter(|call| call.starts_with("attest ")).collect();
    assert_eq!(
        attested,
        vec![
            &format!("attest {} CycloneDx", manifests[0]),
            &format!("attest {} Spdx", manifests[1]),
        ]
    );
    // The signature is the marker that a manifest is finished, so it goes last:
    // a run that stopped between the two redoes the attestation, never skips it.
    let signed_at = calls.iter().position(|call| call.starts_with("sign ")).expect("signed");
    let last_attest = calls
        .iter()
        .rposition(|call| call.starts_with("attest "))
        .expect("attested");
    assert!(last_attest < signed_at, "{calls:?}");
}

#[tokio::test]
async fn a_new_signature_that_does_not_verify_as_the_publisher_fails_with_78() {
    let fake = Fake::default();
    let plan = plan_of(&[digest(1)], &[]);

    // The fake signs as `MIRROR`, which the named publisher is not.
    let error = sign_all(&fake, &plan, &publisher("someone-else@example.org"), "ns/pkg")
        .await
        .expect_err("the self-check refuses");

    assert!(matches!(error, MirrorError::ResignPublisherMismatch(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::ConfigError);
    assert!(
        error
            .to_string()
            .contains("resign.publisher does not match the identity that signed"),
        "{error}"
    );
}

#[tokio::test]
async fn a_failed_signature_ends_the_step_before_the_self_check() {
    let fake = Fake {
        sign_fails: true,
        ..Fake::default()
    };
    let plan = plan_of(&[digest(1)], &[]);

    let error = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect_err("signing failed");

    assert!(
        matches!(error, MirrorError::ResignSignFailed { code: 1, .. }),
        "a failed signature is the package's, with the child's code: {error:?}"
    );
    assert_eq!(error.slug(), Some("resign_sign_failed"));
    // One check up front for the skip, none after the failed batch.
    assert_eq!(fake.calls_starting("verify_destination").len(), 1);
}

/// A child that answered with a verdict fails the package; a tool that did not answer ends the run.
#[test]
fn only_a_childs_own_verdict_is_the_packages_failure() {
    for code in [1, 79, 82] {
        let error = resign_failure(MirrorError::SignFailed {
            target: "t".into(),
            code,
        });
        assert!(
            matches!(error, MirrorError::ResignSignFailed { code: c, .. } if c == code),
            "{code}: {error:?}"
        );
    }
    // Not found / spawn failure, the temp-file write and the timeout: the codes
    // the runner synthesises when no child answered.
    for code in [
        ocx_exit::ExitCode::Unavailable as i32,
        ocx_exit::ExitCode::IoError as i32,
        ocx_exit::ExitCode::TempFail as i32,
    ] {
        let error = resign_failure(MirrorError::SignFailed {
            target: "t".into(),
            code,
        });
        assert!(matches!(error, MirrorError::SignFailed { .. }), "{code}: {error:?}");
        assert_eq!(error.slug(), None, "{code}: it ends the run, it is not a package slug");
    }
}

#[tokio::test]
async fn every_platform_signed_this_run_must_verify_as_the_publisher() {
    let fake = Fake {
        unverifiable_after_sign: BTreeSet::from([digest(2)]),
        ..Fake::default()
    };
    let plan = plan_of(&[digest(1), digest(2)], &[]);

    let error = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect_err("the second platform does not verify");

    let MirrorError::ResignPublisherMismatch(message) = &error else {
        panic!("{error:?}");
    };
    assert!(message.contains(&digest(2).to_string()), "{message}");
}

#[tokio::test]
async fn a_destination_whose_scan_already_ends_at_the_budget_is_refused_before_any_signature_or_attestation() {
    let fake = Fake {
        truncated_before_sign: true,
        ..Fake::default()
    };
    let plan = plan_of(&[digest(1)], &[(0, sbom(PredicateKind::Spdx, "p"))]);

    let error = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect_err("the scan ended before the mirror's signature");

    assert!(matches!(error, MirrorError::ResignDestinationCrowded(_)), "{error:?}");
    assert!(fake.calls_starting("sign ").is_empty(), "{:?}", fake.calls());
    assert!(fake.calls_starting("attest ").is_empty(), "{:?}", fake.calls());
}

#[tokio::test]
async fn a_self_check_cut_short_by_the_verifiers_budget_is_a_crowded_destination() {
    let fake = Fake {
        truncated_after_sign: true,
        ..Fake::default()
    };
    let plan = plan_of(&[digest(1)], &[]);

    let error = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect_err("the verifier never reached the signature");

    assert_eq!(error.slug(), Some("resign_destination_crowded"), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("without a matching signature"), "{message}");
    assert!(
        message.contains("too many signatures") && message.contains("does not match"),
        "both causes are named: {message}"
    );
}

#[tokio::test]
async fn an_unusable_publisher_cannot_pass_the_self_check() {
    let fake = Fake::default();
    let plan = plan_of(&[digest(1)], &[]);

    let error = sign_all(&fake, &plan, &json!({"kind": "from-the-future"}), "ns/pkg")
        .await
        .expect_err("a publisher nothing can verify under");

    assert!(matches!(error, MirrorError::ResignPublisherMismatch(_)), "{error:?}");
    assert!(fake.calls_starting("sign ").is_empty(), "nothing is signed first");
}

#[tokio::test]
async fn a_publisher_that_also_matches_an_upstream_signer_is_refused_with_78_before_any_copy() {
    let fake = Fake::with(&[digest(1)]);
    let root = root_with(Some(json!([publisher("a@b")])));

    // `a@b` signed upstream, so a signature of the mirror's under that identity
    // could not be told from the copied one.
    let error = verify_all(&fake, &verified(), &root, "ns/pkg", &publisher("a@b"))
        .await
        .expect_err("the self-check could pass on the upstream's signature");

    assert!(matches!(error, MirrorError::ResignPublisherMismatch(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::ConfigError);
    assert!(error.to_string().contains("upstream signer"), "{error}");
    assert!(error.to_string().contains(&digest(1).to_string()), "{error}");
}

#[tokio::test]
async fn a_distinct_publisher_is_checked_against_the_source_and_passes() {
    let fake = Fake::with(&[digest(1)]);

    verify(&fake, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect("the mirror's identity is not an upstream signer");

    // Once under the upstream's publishers, once under the mirror's alone.
    assert_eq!(fake.calls_starting("verify_signature").len(), 2);
}

#[tokio::test]
async fn a_refusal_reason_from_upstream_data_cannot_forge_a_log_line() {
    let hostile = "x\nWARN forged\u{1b}[31m".to_string();

    let mut signature = Fake::with(&[digest(1)]);
    signature.unsigned.insert(digest(1));
    signature.reason = Some(hostile.clone());
    let error = verify(&signature, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect_err("refused");

    let mut sbom = Fake::with(&[digest(1)]);
    sbom.sboms.insert(digest(1), SbomVerdict::Refused(hostile.clone()));
    let sbom_error = verify(&sbom, &verified(), &root_with(Some(json!([publisher("a@b")]))))
        .await
        .expect_err("refused");

    let destination = Fake {
        reason: Some(hostile),
        ..Fake::default()
    };
    let self_check = sign_all(
        &destination,
        &plan_of(&[digest(1)], &[]),
        &publisher("someone@else"),
        "ns/pkg",
    )
    .await
    .expect_err("the self-check refuses");

    for error in [error, sbom_error, self_check] {
        let message = error.to_string();
        assert!(!message.contains('\n') && !message.contains('\u{1b}'), "{message:?}");
        assert!(message.contains("forged"), "the reason is still shown: {message:?}");
    }
}

#[test]
fn a_package_past_the_manifest_ceiling_or_the_child_cap_is_refused_with_65() {
    use crate::registry_copy::MANIFEST_FETCH_CEILING;

    within_limits("index", MANIFEST_FETCH_CEILING, MAX_PLATFORM_MANIFESTS).expect("both at the limit");

    for (bytes, children) in [(MANIFEST_FETCH_CEILING + 1, 1), (1, MAX_PLATFORM_MANIFESTS + 1)] {
        let error = within_limits("index", bytes, children).expect_err("past a limit");
        assert!(matches!(error, MirrorError::ResignUpstreamTooLarge(_)), "{error:?}");
        assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::DataError);
        assert_eq!(error.slug(), Some("resign_upstream_too_large"));
    }
}

// ── The destination's signature window ──────────────────────────────────────

#[tokio::test]
async fn a_destination_manifest_with_eight_signatures_fails_once_instead_of_signing_a_ninth() {
    let mut fake = Fake::default();
    fake.destination_referrers.insert(digest(1), 8);
    let plan = plan_of(&[digest(1)], &[(0, sbom(PredicateKind::Spdx, "{}"))]);

    let error = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect_err("the mirror's signature would fall outside the verifier's window");

    assert!(matches!(error, MirrorError::ResignDestinationCrowded(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::ConfigError);
    assert_eq!(error.slug(), Some("resign_destination_crowded"));
    assert!(error.to_string().contains("window"), "{error}");
    assert!(fake.calls_starting("sign ").is_empty() && fake.calls_starting("attest ").is_empty());
}

#[tokio::test]
async fn six_held_signatures_and_one_sbom_attestation_still_fit_the_window() {
    let mut fake = Fake::default();
    fake.destination_referrers.insert(digest(1), 6);
    let plan = plan_of(&[digest(1)], &[(0, sbom(PredicateKind::Spdx, "{}"))]);

    let outcome = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect("the attestation is the seventh and the signature the eighth");

    assert_eq!(outcome.signed, 1);
}

#[tokio::test]
async fn a_destination_manifest_with_seven_signatures_still_takes_the_mirrors() {
    let mut fake = Fake::default();
    fake.destination_referrers.insert(digest(1), 7);

    let outcome = sign_all(&fake, &plan_of(&[digest(1)], &[]), &publisher(MIRROR), "ns/pkg")
        .await
        .expect("the eighth signature is still inside the window");

    assert_eq!(outcome.signed, 1);
}

#[tokio::test]
async fn the_self_check_reads_a_manifest_the_mirror_just_signed() {
    let manifests = [digest(1), digest(2)];
    let mut fake = Fake::default();
    fake.already_ours.insert(manifests[0].clone());

    sign_all(&fake, &plan_of(&manifests, &[]), &publisher(MIRROR), "ns/pkg")
        .await
        .expect("signs");

    let checks = fake.calls_starting("verify_destination");
    assert_eq!(
        checks.last(),
        Some(&format!("verify_destination {}", manifests[1])),
        "{checks:?}"
    );
}

// ── append_publisher ────────────────────────────────────────────────────────

#[test]
fn the_publisher_is_appended_after_the_upstream_entries() {
    let mut root = json!({"publishers": [publisher("up1@x"), publisher("up2@x")], "tags": {}});

    append_publisher(&mut root, Some(&publisher("mirror@x")));

    assert_eq!(
        root["publishers"],
        json!([publisher("up1@x"), publisher("up2@x"), publisher("mirror@x")])
    );
    assert_eq!(root["tags"], json!({}));
}

#[test]
fn an_equal_entry_is_not_appended_twice() {
    let mut root = json!({"publishers": [publisher("mirror@x")]});

    append_publisher(&mut root, Some(&publisher("mirror@x")));

    assert_eq!(root["publishers"], json!([publisher("mirror@x")]));
}

#[test]
fn no_publisher_leaves_the_root_as_it_is() {
    let mut root = json!({"publishers": [publisher("up@x")]});
    let before = root.clone();

    append_publisher(&mut root, None);

    assert_eq!(root, before);
}

#[test]
fn a_root_names_the_mirror_publisher_only_once_it_was_appended() {
    let mirror = publisher(MIRROR);
    let upstream_only = root_with(Some(json!([publisher("up@x")])));
    let resigned = root_with(Some(json!([publisher("up@x"), mirror.clone()])));

    assert!(!names_publisher(&upstream_only, &mirror), "a root never re-signed");
    assert!(!names_publisher(&root_with(None), &mirror), "a root with no publishers");
    assert!(!names_publisher(b"not json", &mirror), "an unreadable root");
    assert!(names_publisher(&resigned, &mirror), "a re-signed root");
}

#[test]
fn a_root_without_publishers_stays_without() {
    for mut root in [json!({"tags": {}}), json!({"publishers": "not-a-list"})] {
        let before = root.clone();

        append_publisher(&mut root, Some(&publisher("mirror@x")));

        assert_eq!(root, before);
    }
}

// ── What the copy pushes ────────────────────────────────────────────────────

fn index_of(children: &[(&Digest, Option<&str>)]) -> ocx_oci::Manifest {
    let manifests: Vec<Value> = children
        .iter()
        .map(|(digest, platform)| {
            let mut entry = json!({
                "mediaType": "application/vnd.oci.image.manifest.v1+json",
                "digest": digest.to_string(),
                "size": 2,
            });
            if let Some((os, architecture)) = platform.and_then(|platform| platform.split_once('/')) {
                entry["platform"] = json!({"os": os, "architecture": architecture});
            }
            entry
        })
        .collect();
    serde_json::from_value(json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": manifests,
    }))
    .expect("a literal index parses")
}

#[test]
fn every_platform_child_of_an_index_is_a_subject_and_a_platformless_entry_is_not() {
    let (amd64, arm64, referrer) = (digest(1), digest(2), digest(3));
    let manifest = index_of(&[
        (&amd64, Some("linux/amd64")),
        (&arm64, Some("linux/arm64")),
        (&referrer, None),
    ]);

    let subjects = platform_children(&manifest, &digest(9), &PlatformFilter::All);

    assert_eq!(subjects, vec![amd64, arm64]);
}

#[test]
fn a_platform_subset_keeps_only_the_children_it_names() {
    let (amd64, arm64) = (digest(1), digest(2));
    let manifest = index_of(&[(&amd64, Some("linux/amd64")), (&arm64, Some("linux/arm64"))]);
    let wanted = PlatformFilter::Only(vec!["linux/arm64".parse().expect("a platform")]);

    let subjects = platform_children(&manifest, &digest(9), &wanted);

    assert_eq!(subjects, vec![arm64]);
}

#[test]
fn only_the_manifests_a_confirmed_tag_pushed_stay_in_the_plan() {
    let (amd64, arm64, skipped) = (digest(1), digest(2), digest(3));
    let (kept_index, skipped_index) = (digest(8), digest(9));
    let plan = plan_of(&[amd64.clone(), arm64.clone(), skipped.clone()], &[]);
    let kept = serde_json::to_vec(&index_of(&[
        (&amd64, Some("linux/amd64")),
        (&arm64, Some("linux/arm64")),
    ]))
    .expect("an index serializes");

    let narrowed = retain_confirmed(plan.clone(), [(&kept_index, kept.as_slice())], &PlatformFilter::All);

    let digests: Vec<&Digest> = narrowed.platforms.iter().map(|subject| &subject.digest).collect();
    assert_eq!(
        digests,
        vec![&amd64, &arm64],
        "the skipped tag's manifest is not signed"
    );
    assert_eq!(narrowed.publishers, plan.publishers);
    let none = retain_confirmed(plan, [(&skipped_index, &b"not json"[..])], &PlatformFilter::All);
    assert!(none.platforms.is_empty(), "no confirmed tag, nothing to sign");
}

#[test]
fn a_single_manifest_is_its_own_subject() {
    let manifest: ocx_oci::Manifest = serde_json::from_value(json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": {"mediaType": "application/vnd.oci.image.config.v1+json", "digest": digest(5).to_string(), "size": 2},
        "layers": [],
    }))
    .expect("a literal manifest parses");
    let content = digest(7);

    assert_eq!(
        platform_children(&manifest, &content, &PlatformFilter::All),
        vec![content]
    );
}

#[test]
fn the_predicate_types_of_an_sbom_map_to_the_attest_kinds_and_nothing_else_does() {
    assert_eq!(
        predicate_kind("https://cyclonedx.org/bom"),
        Some(PredicateKind::CycloneDx)
    );
    assert_eq!(predicate_kind("https://spdx.dev/Document"), Some(PredicateKind::Spdx));
    assert_eq!(predicate_kind("https://slsa.dev/provenance/v0.2"), None);
}

// ── The live backend's pure parts ───────────────────────────────────────────

#[test]
fn the_self_check_reads_the_transparency_log_the_mirror_signs_under() {
    let flags: Vec<String> = ["--fulcio-url", "https://f", "--rekor-url", "https://rekor.internal"]
        .map(String::from)
        .to_vec();

    assert_eq!(live::rekor_flag(&flags), Some("https://rekor.internal"));
    assert_eq!(live::rekor_flag(&["--no-rekor-upload".to_string()]), None);
}

#[test]
fn a_verification_that_says_no_is_a_refusal_and_one_that_could_not_look_aborts() {
    use ocx_sign::verify::{VerifyError, VerifyErrorKind};
    let package = ocx_oci::PackageRef::parse(
        "example.com/pkg@sha256:0000000000000000000000000000000000000000000000000000000000000000",
    )
    .expect("a literal reference");
    let error = |kind| VerifyError::new(package.clone(), kind);

    for kind in [
        VerifyErrorKind::IdentityMismatch,
        VerifyErrorKind::NoSignaturesFound,
        VerifyErrorKind::SignatureInvalid,
    ] {
        let reason = live::refusal(&error(kind), live::Side::Source).expect("a refusal is an answer");
        assert!(!reason.is_empty());
    }
    let unreachable = live::refusal(&error(VerifyErrorKind::TransparencyLogUnavailable), live::Side::Source)
        .expect_err("a log that did not answer proves nothing either way");
    assert!(matches!(unreachable, MirrorError::SourceError(_)), "{unreachable:?}");
    let destination = live::refusal(
        &error(VerifyErrorKind::TransparencyLogUnavailable),
        live::Side::Destination,
    )
    .expect_err("same at the destination");
    assert!(matches!(destination, MirrorError::TargetError(_)), "{destination:?}");
}

#[test]
fn the_verify_state_dir_is_private_and_not_a_name_another_user_can_guess() {
    let first = live::private_state_dir().expect("a state dir");
    let second = live::private_state_dir().expect("a second state dir");

    assert_ne!(first.path(), second.path());
    let guessable = std::env::temp_dir().join(format!("ocx-mirror-verify-{}", std::process::id()));
    assert_ne!(first.path(), guessable);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(first.path()).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }
}

#[test]
fn a_host_the_operator_did_not_name_never_gets_a_resolved_credential() {
    let credential = ocx_oci::native::Auth::Basic("user".into(), "token".into());
    let allowed = ["registry.corp.example.com"];

    // `to_slug` maps both hosts to one `OCX_AUTH_*` key.
    assert!(live::credential_leaks(
        "registry-corp-example.com",
        &allowed,
        &credential
    ));
    assert!(!live::credential_leaks(
        "registry.corp.example.com",
        &allowed,
        &credential
    ));
    assert!(!live::credential_leaks(
        "registry-corp-example.com",
        &allowed,
        &ocx_oci::native::Auth::Anonymous
    ));
}

#[test]
fn a_refused_credential_has_its_own_slug_and_says_what_happened() {
    let credential = ocx_oci::native::Auth::Basic("user".into(), "token".into());
    let error = live::refuse_leaked_credential(
        "ns/pkg",
        "other.example.com",
        &["registry.corp.example.com"],
        &credential,
    )
    .expect_err("a credential must not go to an unlisted host");

    assert!(matches!(error, MirrorError::ResignCredentialRefused(_)), "{error:?}");
    assert_eq!(error.kind_exit_code(), ocx_exit::ExitCode::ConfigError);
    assert_eq!(error.slug(), Some("resign_credential_refused"));
    assert!(error.to_string().contains("trusted_hosts"), "{error}");
    live::refuse_leaked_credential(
        "ns/pkg",
        "registry.corp.example.com",
        &["registry.corp.example.com"],
        &credential,
    )
    .expect("a listed host is allowed");
}

#[test]
fn a_transport_failure_that_wraps_an_auth_denial_is_could_not_look_not_a_refusal() {
    use ocx_oci::client::error::ClientError;
    use ocx_sign::verify::{VerifyError, VerifyErrorKind};
    let package = ocx_oci::PackageRef::parse(
        "example.com/pkg@sha256:0000000000000000000000000000000000000000000000000000000000000000",
    )
    .expect("a literal reference");
    let denied = || {
        VerifyError::new(
            package.clone(),
            VerifyErrorKind::Internal(Box::new(ClientError::Authentication("403".into()))),
        )
    };

    let source = live::refusal(&denied(), live::Side::Source).expect_err("an auth denial proves nothing");
    let destination = live::refusal(&denied(), live::Side::Destination).expect_err("same at the destination");

    assert!(matches!(source, MirrorError::SourceError(_)), "{source:?}");
    assert!(matches!(destination, MirrorError::TargetError(_)), "{destination:?}");
}

// ── What the verifier charges against its window ────────────────────────────

fn referrer(artifact_type: Option<&str>, annotations: &[(&str, &str)]) -> ocx_oci::Descriptor {
    ocx_oci::Descriptor {
        media_type: "application/vnd.oci.image.manifest.v1+json".into(),
        digest: digest(9).to_string(),
        size: 1,
        urls: None,
        annotations: (!annotations.is_empty()).then(|| {
            annotations
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        }),
        artifact_type: artifact_type.map(str::to_string),
    }
}

const BUNDLE: &str = "application/vnd.dev.sigstore.bundle.v0.3+json";
const COSIGN_SIGN: &str = "https://sigstore.dev/cosign/sign/v1";

fn hinted(content: &str, predicate: &str) -> ocx_oci::Descriptor {
    referrer(
        Some(BUNDLE),
        &[
            ("dev.sigstore.bundle.content", content),
            ("dev.sigstore.bundle.predicateType", predicate),
        ],
    )
}

#[test]
fn hinted_attestations_are_not_charged_against_the_signature_window() {
    // The live shape of ghcr.io/ocx-sh/e2e-package@sha256:2115c425…: three
    // signatures and three CycloneDX attestations, all DSSE bundles.
    let mut listing = vec![hinted("dsse-envelope", COSIGN_SIGN); 3];
    listing.extend(vec![hinted("dsse-envelope", "https://cyclonedx.org/bom"); 3]);

    assert_eq!(live::count_charged_referrers(&listing), 3);
}

#[test]
fn only_bundles_hinted_as_signatures_are_charged() {
    let listing = vec![
        referrer(Some(BUNDLE), &[]),
        referrer(None, &[]),
        hinted("dsse-envelope", COSIGN_SIGN),
    ];

    assert_eq!(live::count_charged_referrers(&listing), 1);
}

#[test]
fn eight_unhinted_bundles_do_not_crowd_the_destination() {
    // Genuine attestations whose listing carries no annotations: the verifier
    // spends no signature slot on them once it reads their predicates, so the
    // descriptor count must not refuse on them; the post-sign self-check decides.
    let listing = vec![referrer(Some(BUNDLE), &[]); 8];

    assert_eq!(live::count_charged_referrers(&listing), 0);
}

#[test]
fn a_bundle_hinted_as_something_other_than_a_dsse_envelope_is_not_charged() {
    assert_eq!(
        live::count_charged_referrers(&[hinted("message-signature", COSIGN_SIGN)]),
        0
    );
}

#[test]
fn a_cosign_tag_is_not_charged_here() {
    // Verified through the simple-signing path, outside the bundle cap.
    let cosign_signature = referrer(Some("application/vnd.dev.cosign.artifact.sig.v1+json"), &[]);

    assert_eq!(live::count_charged_referrers(&[cosign_signature]), 0);
}

#[tokio::test]
async fn three_signatures_beside_three_attestations_still_take_the_mirrors_signature() {
    // The charged count the live backend reports for the listing above is 3.
    let mut fake = Fake::default();
    fake.destination_referrers.insert(digest(1), 3);
    let sboms: Vec<_> = (0..3)
        .map(|n| (0, sbom(PredicateKind::Spdx, &format!("{{\"n\":{n}}}"))))
        .collect();

    let outcome = sign_all(&fake, &plan_of(&[digest(1)], &sboms), &publisher(MIRROR), "ns/pkg")
        .await
        .expect("three charged candidates leave the mirror's signature inside the window");

    assert_eq!(outcome.signed, 1);
}

#[tokio::test]
async fn the_mirrors_own_attestations_are_not_charged_either() {
    let mut fake = Fake::default();
    fake.destination_referrers.insert(digest(1), 7);
    let plan = plan_of(&[digest(1)], &[(0, sbom(PredicateKind::Spdx, "{}"))]);

    let outcome = sign_all(&fake, &plan, &publisher(MIRROR), "ns/pkg")
        .await
        .expect("seven charged plus the signature is the eighth");

    assert_eq!(outcome.signed, 1);
}

// ── Classifying what the verifier ended on ──────────────────────────────────

fn verify_error(kind: ocx_sign::verify::VerifyErrorKind) -> ocx_sign::verify::VerifyError {
    let package = ocx_oci::PackageRef::parse(
        "example.com/pkg@sha256:0000000000000000000000000000000000000000000000000000000000000000",
    )
    .expect("a literal reference");
    ocx_sign::verify::VerifyError::new(package, kind)
}

fn budget_stops() -> [ocx_sign::verify::VerifyErrorKind; 3] {
    use ocx_sign::verify::VerifyErrorKind as Kind;
    [
        Kind::CandidateLimitExhausted { unexamined: 3 },
        Kind::TooManyAttestations { limit: 32 },
        Kind::AttestationBudgetExhausted { limit: 65_536 },
    ]
}

#[test]
fn each_budget_stop_is_a_truncation_and_a_mismatch_is_not() {
    use ocx_sign::verify::VerifyErrorKind as Kind;
    for kind in budget_stops() {
        assert!(live::is_truncation(&kind), "{kind:?}");
    }
    for kind in [Kind::IdentityMismatch, Kind::NoSignaturesFound, Kind::SignatureInvalid] {
        assert!(!live::is_truncation(&kind), "{kind:?}");
    }
}

#[test]
fn a_budget_stop_at_the_destination_is_truncated_and_at_the_source_is_a_refusal() {
    for (destination, source) in budget_stops().into_iter().zip(budget_stops()) {
        let at_destination = live::verdict_of(Err(verify_error(destination)), live::Side::Destination);
        assert!(
            matches!(at_destination, Ok(Verdict::Truncated(_))),
            "{at_destination:?}"
        );
        let at_source = live::verdict_of(Err(verify_error(source)), live::Side::Source);
        assert!(matches!(at_source, Ok(Verdict::Refused(_))), "{at_source:?}");
    }
}

#[test]
fn a_mismatch_at_the_destination_is_a_refusal_not_a_truncation() {
    let verdict = live::verdict_of(
        Err(verify_error(ocx_sign::verify::VerifyErrorKind::IdentityMismatch)),
        live::Side::Destination,
    );
    assert!(matches!(verdict, Ok(Verdict::Refused(_))), "{verdict:?}");
    assert!(matches!(
        live::verdict_of(Ok(()), live::Side::Destination),
        Ok(Verdict::Verified)
    ));
}
