// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The served-index table, row by row, then the whole input space.
//!
//! The oracle in [`oracle`] is the plan's table written as one condition per
//! row, not as the early-return chain `decide` is, so a reordered or dropped
//! `if` in `decide` turns the exhaustive test red instead of being mirrored by
//! it.

use std::collections::{BTreeMap, BTreeSet};

use ocx_exit::ExitCode;
use ocx_mirror_spec::{IndexSignature, RegistrySpec};

use super::*;

const STALE: Refutation = Refutation::SignerNotListed;

fn base() -> ServedIndexInputs {
    ServedIndexInputs {
        verdict: Verdict::Unsigned,
        level: IndexSignature::Warn,
        today_shape: true,
        filtered: false,
        tags: false,
        platforms: false,
        resign: false,
        index_sign: false,
        unsigned_index: false,
        verbatim: false,
        incomplete: false,
        served_signed: false,
    }
}

/// Opt-in shape: some new key is set, so the shape is not today's.
fn opted_in(input: ServedIndexInputs) -> ServedIndexInputs {
    ServedIndexInputs {
        today_shape: false,
        ..input
    }
}

fn refused(refusal: Refusal) -> ServedIndex {
    ServedIndex::Refused(refusal)
}

// ── Pre-table ───────────────────────────────────────────────────────────────

#[test]
fn an_unreachable_probe_in_todays_shape_warns_and_proceeds_as_today() {
    let input = ServedIndexInputs {
        verdict: Verdict::Unreachable,
        ..base()
    };
    assert_eq!(decide(&input), ServedIndex::DerivedUnsignedUnreachable);
    // Filtered too: the named break fires only when the signature's presence is established.
    assert_eq!(
        decide(&ServedIndexInputs {
            filtered: true,
            ..input
        }),
        ServedIndex::DerivedUnsignedUnreachable
    );
}

#[test]
fn an_unreachable_probe_with_any_new_key_refuses_with_69_before_the_table() {
    for input in [
        ServedIndexInputs {
            index_sign: true,
            ..base()
        },
        ServedIndexInputs {
            unsigned_index: true,
            ..base()
        },
        ServedIndexInputs { tags: true, ..base() },
        ServedIndexInputs {
            verbatim: true,
            ..base()
        },
        ServedIndexInputs {
            level: IndexSignature::Enforce,
            ..base()
        },
    ] {
        let input = ServedIndexInputs {
            verdict: Verdict::Unreachable,
            today_shape: false,
            ..input
        };
        assert_eq!(decide(&input), refused(Refusal::Unreachable), "{input:?}");
    }
}

#[test]
fn an_unreachable_probe_in_todays_shape_still_meets_the_downgrade_guard() {
    let input = ServedIndexInputs {
        verdict: Verdict::Unreachable,
        served_signed: true,
        ..base()
    };
    assert_eq!(decide(&input), refused(Refusal::DerivedDowngrade));
}

// ── One test per row ────────────────────────────────────────────────────────

#[test]
fn row_0_a_refuted_upstream_is_refused_when_the_output_would_be_mirror_signed() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Refuted(STALE),
        index_sign: true,
        ..base()
    });
    assert_eq!(decide(&input), refused(Refusal::Refuted(STALE)));
}

#[test]
fn row_0_a_refuted_upstream_is_refused_when_the_output_would_be_verbatim() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Refuted(Refutation::Expired),
        verbatim: true,
        ..base()
    });
    assert_eq!(decide(&input), refused(Refusal::Refuted(Refutation::Expired)));
}

#[test]
fn row_0_does_not_apply_to_a_derived_unsigned_output() {
    // Under `warn` with today's output a refuted signature is a warning.
    let input = ServedIndexInputs {
        verdict: Verdict::Refuted(STALE),
        ..base()
    };
    assert_eq!(decide(&input), ServedIndex::DerivedUnsigned);
}

#[test]
fn row_1_index_sign_is_mirror_signed() {
    for verdict in [Verdict::Verified, Verdict::Unsigned, Verdict::UncheckedAbsent] {
        let input = opted_in(ServedIndexInputs {
            verdict,
            index_sign: true,
            served_signed: true,
            ..base()
        });
        assert_eq!(decide(&input), ServedIndex::MirrorSigned, "{verdict:?}");
    }
}

#[test]
fn row_2_a_signed_served_tree_is_not_replaced_by_an_unsigned_verbatim_copy() {
    for verdict in [Verdict::Unsigned, Verdict::UncheckedAbsent] {
        let input = opted_in(ServedIndexInputs {
            verdict,
            verbatim: true,
            served_signed: true,
            ..base()
        });
        assert_eq!(decide(&input), refused(Refusal::VerbatimDowngrade), "{verdict:?}");
    }
}

#[test]
fn row_3_verbatim_is_served_for_a_verified_or_unsigned_upstream() {
    for verdict in [Verdict::Verified, Verdict::Unsigned] {
        let input = opted_in(ServedIndexInputs {
            verdict,
            verbatim: true,
            served_signed: verdict == Verdict::Verified,
            ..base()
        });
        assert_eq!(decide(&input), ServedIndex::Verbatim, "{verdict:?}");
    }
}

#[test]
fn row_3_an_incomplete_verbatim_run_leaves_the_tree_and_fails() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Verified,
        verbatim: true,
        incomplete: true,
        ..base()
    });
    assert_eq!(decide(&input), ServedIndex::VerbatimIncomplete);
}

#[test]
fn row_3_verbatim_without_a_verified_or_unsigned_verdict_is_refused() {
    for verdict in [Verdict::UncheckedAbsent, Verdict::UncheckedPresent] {
        let input = opted_in(ServedIndexInputs {
            verdict,
            level: IndexSignature::Off,
            verbatim: true,
            ..base()
        });
        assert_eq!(decide(&input), refused(Refusal::VerbatimUnverifiable), "{verdict:?}");
    }
}

#[test]
fn row_4_unsigned_index_is_derived_unsigned_even_against_a_signed_upstream_and_tree() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Verified,
        unsigned_index: true,
        tags: true,
        filtered: true,
        served_signed: true,
        ..base()
    });
    assert_eq!(decide(&input), ServedIndex::DerivedUnsigned);
}

#[test]
fn row_5_a_new_rewrite_key_without_an_index_setting_is_refused() {
    for input in [
        ServedIndexInputs { tags: true, ..base() },
        ServedIndexInputs {
            platforms: true,
            ..base()
        },
    ] {
        let input = opted_in(input);
        assert_eq!(decide(&input), refused(Refusal::IndexSettingRequired), "{input:?}");
    }
    // `resign` needs a verified, enforced upstream first, then row 5.
    let input = opted_in(ServedIndexInputs {
        resign: true,
        verdict: Verdict::Verified,
        level: IndexSignature::Enforce,
        ..base()
    });
    assert_eq!(decide(&input), refused(Refusal::IndexSettingRequired));
}

#[test]
fn row_6_the_named_break_is_a_filter_against_a_signed_upstream() {
    for verdict in [Verdict::Verified, Verdict::Refuted(STALE), Verdict::UncheckedPresent] {
        let input = ServedIndexInputs {
            verdict,
            filtered: true,
            ..base()
        };
        assert_eq!(decide(&input), refused(Refusal::NamedBreak), "{verdict:?}");
    }
}

#[test]
fn row_6_does_not_apply_against_an_unsigned_upstream() {
    for verdict in [Verdict::Unsigned, Verdict::UncheckedAbsent] {
        let input = ServedIndexInputs {
            verdict,
            filtered: true,
            ..base()
        };
        assert_eq!(decide(&input), ServedIndex::DerivedUnsigned, "{verdict:?}");
    }
}

#[test]
fn row_7_a_signed_served_tree_is_not_replaced_by_an_unsigned_derived_index() {
    let input = ServedIndexInputs {
        served_signed: true,
        ..base()
    };
    assert_eq!(decide(&input), refused(Refusal::DerivedDowngrade));
}

#[test]
fn row_8_an_unfiltered_derived_spec_is_today_even_against_a_signed_upstream() {
    for verdict in [
        Verdict::Verified,
        Verdict::Unsigned,
        Verdict::UncheckedAbsent,
        Verdict::UncheckedPresent,
        Verdict::Refuted(STALE),
    ] {
        let input = ServedIndexInputs { verdict, ..base() };
        assert_eq!(decide(&input), ServedIndex::DerivedUnsigned, "{verdict:?}");
    }
}

// ── `enforce` ───────────────────────────────────────────────────────────────

#[test]
fn enforce_refuses_every_verdict_that_is_not_a_verified_signature() {
    for (verdict, refusal) in [
        (Verdict::Unsigned, Refusal::NotVerified),
        (Verdict::UncheckedAbsent, Refusal::NotVerified),
        (Verdict::UncheckedPresent, Refusal::NotVerified),
        (Verdict::Refuted(STALE), Refusal::Refuted(STALE)),
    ] {
        let input = opted_in(ServedIndexInputs {
            verdict,
            level: IndexSignature::Enforce,
            ..base()
        });
        assert_eq!(decide(&input), refused(refusal), "{verdict:?}");
    }
    let verified = opted_in(ServedIndexInputs {
        verdict: Verdict::Verified,
        level: IndexSignature::Enforce,
        ..base()
    });
    assert_eq!(decide(&verified), ServedIndex::DerivedUnsigned);
}

// ── First match wins ────────────────────────────────────────────────────────

#[test]
fn row_0_wins_over_row_1_and_row_3() {
    let signed = opted_in(ServedIndexInputs {
        verdict: Verdict::Refuted(STALE),
        index_sign: true,
        unsigned_index: false,
        ..base()
    });
    assert_eq!(decide(&signed), refused(Refusal::Refuted(STALE)));
}

#[test]
fn row_1_wins_over_the_downgrade_guards_and_the_named_break() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Verified,
        index_sign: true,
        filtered: true,
        tags: true,
        served_signed: true,
        ..base()
    });
    assert_eq!(decide(&input), ServedIndex::MirrorSigned);
}

#[test]
fn row_2_wins_over_row_3() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Unsigned,
        verbatim: true,
        served_signed: true,
        incomplete: true,
        ..base()
    });
    assert_eq!(decide(&input), refused(Refusal::VerbatimDowngrade));
}

#[test]
fn row_4_wins_over_rows_5_6_and_7() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Verified,
        unsigned_index: true,
        platforms: true,
        filtered: true,
        served_signed: true,
        ..base()
    });
    assert_eq!(decide(&input), ServedIndex::DerivedUnsigned);
}

#[test]
fn row_5_wins_over_row_6_and_row_7() {
    let input = opted_in(ServedIndexInputs {
        verdict: Verdict::Verified,
        tags: true,
        filtered: true,
        served_signed: true,
        ..base()
    });
    assert_eq!(decide(&input), refused(Refusal::IndexSettingRequired));
}

#[test]
fn row_6_wins_over_row_7() {
    let input = ServedIndexInputs {
        verdict: Verdict::Verified,
        filtered: true,
        served_signed: true,
        ..base()
    };
    assert_eq!(decide(&input), refused(Refusal::NamedBreak));
}

// ── Trust invariants decide alone proves ────────────────────────────────────

/// Every input the structure admits, whether or not the check can produce it.
fn every_input() -> Vec<ServedIndexInputs> {
    let verdicts = [
        Verdict::Verified,
        Verdict::Unsigned,
        Verdict::UncheckedAbsent,
        Verdict::UncheckedPresent,
        Verdict::Refuted(STALE),
        Verdict::Unreachable,
    ];
    let levels = [IndexSignature::Off, IndexSignature::Warn, IndexSignature::Enforce];
    let mut all = Vec::new();
    for bits in 0u32..(1 << 9) {
        let flag = |n: u32| bits & (1 << n) != 0;
        for verdict in verdicts {
            for level in levels {
                for today_shape in [true, false] {
                    // Today's shape sets none of the new keys; the flag and the
                    // keys come from one spec, so they cannot disagree.
                    let new_key = flag(1) || flag(2) || flag(3) || flag(4) || flag(5) || flag(6);
                    if today_shape && new_key {
                        continue;
                    }
                    all.push(ServedIndexInputs {
                        verdict,
                        level,
                        today_shape,
                        filtered: flag(0),
                        tags: flag(1),
                        platforms: flag(2),
                        resign: flag(3),
                        index_sign: flag(4),
                        unsigned_index: flag(5),
                        verbatim: flag(6),
                        incomplete: flag(7),
                        served_signed: flag(8),
                    });
                }
            }
        }
    }
    all
}

#[test]
fn nothing_is_served_verbatim_mirror_signed_or_resigned_after_a_refuted_or_unrun_check() {
    let mut served_after_a_bad_check = 0;
    for input in every_input() {
        let served = decide(&input);
        let carries_upstream_trust = matches!(
            served,
            ServedIndex::Verbatim | ServedIndex::VerbatimIncomplete | ServedIndex::MirrorSigned
        );
        match input.verdict {
            // A refuted check never reaches an opt-in output.
            Verdict::Refuted(_) if input.index_sign || input.verbatim => {
                assert_eq!(served, refused(Refusal::Refuted(STALE)), "{input:?}");
            }
            // An unreachable probe never reaches one either: today's shape
            // falls to derived unsigned, anything else is 69.
            Verdict::Unreachable => {
                assert!(!carries_upstream_trust, "{input:?} -> {served:?}");
                served_after_a_bad_check += 1;
            }
            _ => {}
        }
        // Verbatim serves only what verified or was found unsigned.
        if matches!(served, ServedIndex::Verbatim | ServedIndex::VerbatimIncomplete) {
            assert!(
                matches!(input.verdict, Verdict::Verified | Verdict::Unsigned),
                "{input:?} -> {served:?}"
            );
        }
    }
    assert!(
        served_after_a_bad_check > 0,
        "the sweep must reach the unreachable verdict"
    );
}

#[test]
fn resign_requires_enforce_and_a_verified_upstream() {
    let mut proceeded = 0;
    for input in every_input().into_iter().filter(|input| input.resign) {
        let served = decide(&input);
        if !matches!(served, ServedIndex::Refused(_)) {
            proceeded += 1;
            assert_eq!(input.verdict, Verdict::Verified, "{input:?} -> {served:?}");
            assert_eq!(input.level, IndexSignature::Enforce, "{input:?} -> {served:?}");
        }
    }
    assert!(
        proceeded > 0,
        "some resign input must be served, or the check proves nothing"
    );
}

#[test]
fn the_default_warn_only_path_serves_todays_derived_unsigned_index() {
    // Today's spec shape, any verdict the check can yield under `warn`/`off`,
    // an unfiltered source and an unsigned served tree: derived unsigned, the
    // output the mirror always wrote, and never a signature.
    for verdict in [
        Verdict::Verified,
        Verdict::Unsigned,
        Verdict::UncheckedAbsent,
        Verdict::UncheckedPresent,
        Verdict::Refuted(STALE),
        Verdict::Unreachable,
    ] {
        let input = ServedIndexInputs { verdict, ..base() };
        let served = decide(&input);
        assert!(
            matches!(
                served,
                ServedIndex::DerivedUnsigned | ServedIndex::DerivedUnsignedUnreachable
            ),
            "{verdict:?} -> {served:?}"
        );
    }
}

// ── The refusals' errors ────────────────────────────────────────────────────

#[test]
fn refusals_map_to_the_d14_exit_classes() {
    let input = opted_in(ServedIndexInputs { tags: true, ..base() });
    let table = [
        (Refusal::Unreachable, ExitCode::Unavailable),
        (
            Refusal::Refuted(Refutation::SignerNotListed),
            ExitCode::PermissionDenied,
        ),
        (Refusal::Refuted(Refutation::Expired), ExitCode::PolicyBlocked),
        (Refusal::Refuted(Refutation::Unrecognized), ExitCode::Unsupported),
        (Refusal::Refuted(Refutation::Invalid), ExitCode::DataError),
        (Refusal::Refuted(Refutation::RolledBack), ExitCode::DataError),
        (Refusal::NotVerified, ExitCode::NotFound),
        (Refusal::ResignUnverified, ExitCode::ConfigError),
        (Refusal::VerbatimDowngrade, ExitCode::ConfigError),
        (Refusal::VerbatimUnverifiable, ExitCode::ConfigError),
        (Refusal::IndexSettingRequired, ExitCode::ConfigError),
        (Refusal::NamedBreak, ExitCode::ConfigError),
        (Refusal::DerivedDowngrade, ExitCode::ConfigError),
    ];
    for (refusal, code) in table {
        assert_eq!(refusal.into_error("up", &input).kind_exit_code(), code, "{refusal:?}");
    }
}

#[test]
fn a_refuted_refusal_names_what_was_refuted_not_a_failed_verification() {
    let input = base();
    for (kind, phrase, slug) in [
        (Refutation::Expired, "has expired", "upstream_index_expired"),
        (
            Refutation::RolledBack,
            "rolled back below the expiry",
            "upstream_index_rolled_back",
        ),
        (
            Refutation::SignerNotListed,
            "signer the source does not list",
            "index_signer_not_listed",
        ),
        (Refutation::Invalid, "does not verify", "upstream_index_invalid"),
    ] {
        let error = Refusal::Refuted(kind).into_error("up", &input);
        assert!(error.to_string().contains(phrase), "{kind:?}: {error}");
        assert_eq!(error.slug(), Some(slug), "the slug is the contract");
    }
}

#[test]
fn the_named_break_message_is_c110_verbatim() {
    let input = ServedIndexInputs {
        verdict: Verdict::Verified,
        filtered: true,
        ..base()
    };
    let error = Refusal::NamedBreak.into_error("up", &input);
    assert_eq!(
        error.to_string(),
        "registry sync: source 'up' serves a signed index (c/index.json.sigstore.json), and this sync rewrites it \
         (include/exclude filter), so the upstream signature cannot cover what the mirror serves. Add 'index_sign:' \
         to sign the mirror's index, or 'unsigned_index: true' to publish it unsigned."
    );
}

#[test]
fn the_new_key_message_is_c110_verbatim_for_tags_platforms_and_resign() {
    for (input, reasons) in [
        (
            ServedIndexInputs {
                tags: true,
                platforms: true,
                ..opted_in(base())
            },
            "tags, platforms",
        ),
        (
            ServedIndexInputs {
                resign: true,
                ..opted_in(base())
            },
            "resign",
        ),
    ] {
        let error = Refusal::IndexSettingRequired.into_error("up", &input);
        assert_eq!(
            error.to_string(),
            format!(
                "registry sync: source 'up' ({reasons}) always rewrites the index, so the upstream signature cannot \
                 cover what the mirror serves. Add 'index_sign:' to sign the mirror's index, or 'unsigned_index: \
                 true' to publish it unsigned."
            )
        );
    }
}

#[test]
fn a_signed_upstream_under_off_with_a_filter_is_the_named_break() {
    for verdict in [Verdict::UncheckedPresent, Verdict::Verified] {
        let input = ServedIndexInputs {
            verdict,
            level: IndexSignature::Off,
            filtered: true,
            ..base()
        };
        assert_eq!(decide(&input), refused(Refusal::NamedBreak), "{verdict:?}");
    }
}

#[test]
fn the_derived_downgrade_message_names_the_opt_out() {
    let error = Refusal::DerivedDowngrade.into_error("up", &base());
    assert!(
        error
            .to_string()
            .contains("set 'unsigned_index: true' to do that on purpose")
    );
}

#[test]
fn the_incomplete_verbatim_error_is_in_the_aggregating_class_and_says_what_was_left() {
    let error = verbatim_incomplete_error("up", 3);
    assert_eq!(error.kind_exit_code(), ExitCode::Failure);
    assert!(error.to_string().contains("3 packages failed"));
    assert!(error.to_string().contains("the served index was left as it was"));
}

#[test]
fn the_verdict_follows_the_check_and_signed_upstream_means_a_signature_is_present() {
    let verified = UpstreamIndex::Verified {
        expires: chrono::DateTime::UNIX_EPOCH,
        signer: "s".into(),
        root_index: BTreeMap::new(),
    };
    let table = [
        (&verified, Verdict::Verified, true),
        (&UpstreamIndex::Unsigned, Verdict::Unsigned, false),
        (&UpstreamIndex::UncheckedAbsent, Verdict::UncheckedAbsent, false),
        (&UpstreamIndex::UncheckedPresent, Verdict::UncheckedPresent, true),
        (&UpstreamIndex::Refuted(STALE), Verdict::Refuted(STALE), true),
        (&UpstreamIndex::Unreachable, Verdict::Unreachable, false),
    ];
    for (index, verdict, signed) in table {
        assert_eq!(Verdict::from(index), verdict);
        assert_eq!(verdict.is_signed_upstream(), signed, "{verdict:?}");
        assert_eq!(index.is_signed_upstream(), signed, "{verdict:?}");
    }
}

// ── The exhaustive sweep ────────────────────────────────────────────────────

/// How a combination ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// The real spec validator refuses the spec, so no run starts.
    LoadRejected,
    Decided(ServedIndex),
}

/// The rows of the table as conditions, each independent of the others, in table
/// order. `decide` must agree with the first one that holds.
mod oracle {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Row {
        PreUnreachableNewKey,
        EnforceUnverified,
        R0,
        ResignGuard,
        R1,
        R2,
        R3,
        R4,
        R5,
        R6,
        R7,
        R8,
    }

    pub fn rows(i: &ServedIndexInputs) -> Vec<(Row, ServedIndex)> {
        let signed = i.verdict.is_signed_upstream();
        let refuted = match i.verdict {
            Verdict::Refuted(code) => Some(code),
            _ => None,
        };
        let unreachable = i.verdict == Verdict::Unreachable;
        let mut rows = Vec::new();
        let mut row = |holds: bool, name: Row, served: ServedIndex| {
            if holds {
                rows.push((name, served));
            }
        };
        row(
            unreachable && !i.today_shape,
            Row::PreUnreachableNewKey,
            ServedIndex::Refused(Refusal::Unreachable),
        );
        row(
            i.level == IndexSignature::Enforce && !unreachable && i.verdict != Verdict::Verified,
            Row::EnforceUnverified,
            ServedIndex::Refused(match refuted {
                Some(kind) => Refusal::Refuted(kind),
                None => Refusal::NotVerified,
            }),
        );
        row(
            refuted.is_some() && (i.index_sign || i.verbatim),
            Row::R0,
            ServedIndex::Refused(Refusal::Refuted(refuted.unwrap_or(STALE))),
        );
        row(
            i.resign && !(i.verdict == Verdict::Verified && i.level == IndexSignature::Enforce),
            Row::ResignGuard,
            ServedIndex::Refused(Refusal::ResignUnverified),
        );
        row(i.index_sign, Row::R1, ServedIndex::MirrorSigned);
        row(
            i.verbatim && !signed && i.served_signed,
            Row::R2,
            ServedIndex::Refused(Refusal::VerbatimDowngrade),
        );
        row(
            i.verbatim,
            Row::R3,
            if !matches!(i.verdict, Verdict::Verified | Verdict::Unsigned) {
                ServedIndex::Refused(Refusal::VerbatimUnverifiable)
            } else if i.incomplete {
                ServedIndex::VerbatimIncomplete
            } else {
                ServedIndex::Verbatim
            },
        );
        row(i.unsigned_index, Row::R4, ServedIndex::DerivedUnsigned);
        row(
            i.tags || i.platforms || i.resign,
            Row::R5,
            ServedIndex::Refused(Refusal::IndexSettingRequired),
        );
        row(signed && i.filtered, Row::R6, ServedIndex::Refused(Refusal::NamedBreak));
        row(
            i.served_signed,
            Row::R7,
            ServedIndex::Refused(Refusal::DerivedDowngrade),
        );
        row(
            true,
            Row::R8,
            if unreachable {
                ServedIndex::DerivedUnsignedUnreachable
            } else {
                ServedIndex::DerivedUnsigned
            },
        );
        rows
    }
}

/// One spec per combination of the keys that can reject a load or change a row.
struct SpecCombo {
    filtered: bool,
    tags: bool,
    platforms: bool,
    verbatim: bool,
    rewrite_pointers: bool,
    unsigned_index: bool,
    index_sign: bool,
    resign: bool,
    /// The source names its own `index_publishers`; `localhost:5001` has no
    /// built-in list, and `enforce` or `verbatim` without one never loads.
    signer_list: bool,
    /// The explicit `index_signature`, `None` for unset.
    level: Option<IndexSignature>,
}

const KEY: &str = "  key: env://MIRROR_SIGNING_KEY\n";
const PUBLISHER: &str =
    "  publisher:\n    kind: keyless\n    oidc_issuer: https://issuer.example\n    identity: ci@mirror.example\n";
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

impl SpecCombo {
    fn spec(&self) -> RegistrySpec {
        let mut yaml = BODY.to_string();
        if self.filtered {
            yaml.push_str("    include: [\"a*\"]\n");
        }
        if self.tags {
            yaml.push_str("    tags: [\"3.*\"]\n");
        }
        if self.platforms {
            yaml.push_str("    platforms: [linux/amd64]\n");
        }
        if self.verbatim {
            yaml.push_str("    index_copy: verbatim\n");
        }
        if self.signer_list {
            yaml.push_str("    index_publishers:\n      - kind: keyless\n        oidc_issuer: https://issuer.example\n        identity: ci@upstream.example\n");
        }
        match self.level {
            Some(IndexSignature::Off) => yaml.push_str("    index_signature: off\n"),
            Some(IndexSignature::Warn) => yaml.push_str("    index_signature: warn\n"),
            Some(IndexSignature::Enforce) => yaml.push_str("    index_signature: enforce\n"),
            None => {}
        }
        if self.rewrite_pointers {
            yaml.push_str("rewrite_pointers: true\n");
        }
        if self.unsigned_index {
            yaml.push_str("unsigned_index: true\n");
        }
        if self.index_sign {
            yaml.push_str(&format!("index_sign:\n{KEY}"));
        }
        if self.resign {
            yaml.push_str(&format!("resign:\n  sign:\n  {KEY}{PUBLISHER}"));
        }
        serde_yaml_ng::from_str(&yaml).unwrap_or_else(|error| panic!("this combination must parse: {error}\n{yaml}"))
    }
}

#[test]
fn every_combination_of_the_input_space_lands_on_exactly_one_outcome() {
    let levels = [
        None,
        Some(IndexSignature::Off),
        Some(IndexSignature::Warn),
        Some(IndexSignature::Enforce),
    ];
    let verdicts = [
        Verdict::Verified,
        Verdict::Unsigned,
        Verdict::UncheckedAbsent,
        Verdict::UncheckedPresent,
        Verdict::Refuted(STALE),
        Verdict::Unreachable,
    ];

    let mut first_rows: BTreeSet<oracle::Row> = BTreeSet::new();
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut by_row: BTreeMap<oracle::Row, usize> = BTreeMap::new();

    for bits in 0u32..(1 << 9) {
        let flag = |n: u32| bits & (1 << n) != 0;
        for level in levels {
            let combo = SpecCombo {
                filtered: flag(0),
                tags: flag(1),
                platforms: flag(2),
                verbatim: flag(3),
                rewrite_pointers: flag(4),
                unsigned_index: flag(5),
                index_sign: flag(6),
                resign: flag(7),
                signer_list: flag(8),
                level,
            };
            let spec = combo.spec();
            // The real validator, not a copy of its rules.
            let rejected = !spec.validate(std::path::Path::new("registry.yml")).is_empty();
            // An unset level resolves to `warn` with a signer list (a built-in
            // list or `index_publishers`) and to `off` without one.
            let effective_levels: Vec<IndexSignature> = match level {
                Some(level) => vec![level],
                None => vec![IndexSignature::Off, IndexSignature::Warn],
            };

            for effective in effective_levels {
                for verdict in verdicts {
                    for served_signed in [false, true] {
                        for incomplete in [false, true] {
                            let outcome = if rejected {
                                Outcome::LoadRejected
                            } else {
                                let input = ServedIndexInputs::for_source(
                                    &spec,
                                    &spec.sources[0],
                                    verdict,
                                    effective,
                                    served_signed,
                                )
                                .with_incomplete(incomplete);
                                let decided = decide(&input);
                                let rows = oracle::rows(&input);
                                let (first, expected) = rows.first().copied().expect("row 8 always holds");
                                assert_eq!(decided, expected, "first matching row {first:?} for {input:?}");
                                first_rows.insert(first);
                                *by_row.entry(first).or_default() += 1;
                                // `incomplete` matters to a verbatim outcome and nothing else.
                                if !matches!(decided, ServedIndex::Verbatim | ServedIndex::VerbatimIncomplete) {
                                    assert_eq!(
                                        decide(&input.with_incomplete(!incomplete)),
                                        decided,
                                        "incomplete changed a non-verbatim outcome: {input:?}"
                                    );
                                }
                                Outcome::Decided(decided)
                            };
                            let key = match outcome {
                                Outcome::LoadRejected => "load_rejected",
                                Outcome::Decided(ServedIndex::Refused(_)) => "refused",
                                Outcome::Decided(_) => "served",
                            };
                            *counts.entry(key).or_default() += 1;
                        }
                    }
                }
            }
        }
    }

    // Every outcome class is populated, or the sweep proves nothing.
    for class in ["load_rejected", "refused", "served"] {
        assert!(counts.get(class).copied().unwrap_or(0) > 0, "{class}: {counts:?}");
    }
    // Every row of the table is the first match for at least one reachable
    // input, so no row is dead or shadowed.
    for row in [
        oracle::Row::PreUnreachableNewKey,
        oracle::Row::EnforceUnverified,
        oracle::Row::R0,
        oracle::Row::R1,
        oracle::Row::R2,
        oracle::Row::R3,
        oracle::Row::R4,
        oracle::Row::R5,
        oracle::Row::R6,
        oracle::Row::R7,
        oracle::Row::R8,
    ] {
        assert!(
            first_rows.contains(&row),
            "no reachable input lands on {row:?}: {by_row:?}"
        );
    }
    // `resign` is only loadable with `enforce`, where a `Verified` verdict is
    // all that can arrive, so the guard is defence in depth and never first.
    assert!(
        !first_rows.contains(&oracle::Row::ResignGuard),
        "the resign guard became reachable from a loadable spec: {by_row:?}"
    );
}

#[test]
fn the_real_validator_refuses_the_combinations_the_table_assumes_cannot_load() {
    // The sweep above counts load rejections as outcomes; pin the ones it
    // leans on most so a validator that stopped refusing them cannot hide
    // behind a table row.
    let base = SpecCombo {
        filtered: false,
        tags: false,
        platforms: false,
        verbatim: false,
        rewrite_pointers: false,
        unsigned_index: false,
        index_sign: false,
        resign: false,
        signer_list: false,
        level: None,
    };
    let rejected = |combo: SpecCombo| !combo.spec().validate(std::path::Path::new("registry.yml")).is_empty();
    assert!(rejected(SpecCombo {
        verbatim: true,
        tags: true,
        ..base
    }));
    assert!(rejected(SpecCombo {
        verbatim: true,
        level: Some(IndexSignature::Off),
        ..base
    }));
    assert!(rejected(SpecCombo {
        resign: true,
        level: Some(IndexSignature::Warn),
        ..base
    }));
    assert!(rejected(SpecCombo {
        verbatim: true,
        level: Some(IndexSignature::Warn),
        ..base
    }));
    assert!(!rejected(SpecCombo {
        verbatim: true,
        level: Some(IndexSignature::Warn),
        signer_list: true,
        ..base
    }));
}

#[test]
fn todays_shape_is_a_spec_with_none_of_the_new_keys() {
    let combo = |tags: bool, level: Option<IndexSignature>| SpecCombo {
        filtered: true,
        tags,
        platforms: false,
        verbatim: false,
        rewrite_pointers: true,
        unsigned_index: false,
        index_sign: false,
        resign: false,
        signer_list: false,
        level,
    };
    for (tags, level, today) in [
        (false, None, true),
        (true, None, false),
        (false, Some(IndexSignature::Warn), false),
    ] {
        let spec = combo(tags, level).spec();
        let input =
            ServedIndexInputs::for_source(&spec, &spec.sources[0], Verdict::Unsigned, IndexSignature::Off, false);
        assert_eq!(input.today_shape, today, "tags={tags} level={level:?}");
        // `include` and `rewrite_pointers: true` are today's keys.
        assert!(input.filtered);
    }
}

// ── The short-circuit's signing fingerprint ─────────────────────────────────

fn spec_from(source_extra: &str, top_extra: &str) -> RegistrySpec {
    serde_yaml_ng::from_str(&format!("{BODY}{source_extra}{top_extra}")).expect("the spec parses")
}

fn fingerprint(spec: &RegistrySpec, level: IndexSignature, signature: Option<&[u8]>) -> String {
    signing_fingerprint(spec, &spec.sources[0], level, signature)
}

#[test]
fn todays_spec_shape_has_an_empty_fingerprint_whatever_the_upstream_signs() {
    let spec = spec_from("", "");
    for level in [IndexSignature::Off, IndexSignature::Warn] {
        assert_eq!(fingerprint(&spec, level, None), "");
        assert_eq!(fingerprint(&spec, level, Some(b"a signature")), "");
    }
}

#[test]
fn every_new_key_changes_the_fingerprint() {
    let today = fingerprint(&spec_from("", ""), IndexSignature::Off, None);
    let publishers = "    index_publishers:\n      - kind: keyless\n        identity: up@example.com\n";
    let cases = [
        spec_from("    tags: [\"3.*\"]\n", ""),
        spec_from("    platforms: [linux/amd64]\n", ""),
        spec_from("    index_signature: warn\n", ""),
        spec_from(publishers, ""),
        spec_from("    index_copy: verbatim\n    index_signature: warn\n", ""),
        spec_from("", "unsigned_index: true\n"),
        spec_from("", "index_sign:\n  key: env://MIRROR_SIGNING_KEY\n"),
        spec_from(
            "",
            "index_sign:\n  key: env://MIRROR_SIGNING_KEY\nindex_expires_in_days: 7\n",
        ),
    ];
    let mut seen = BTreeSet::from([today]);
    for spec in &cases {
        let printed = fingerprint(spec, IndexSignature::Warn, None);
        assert!(!printed.is_empty(), "a new key must leave a fingerprint");
        assert!(seen.insert(printed), "two different specs share a fingerprint");
    }
}

#[test]
fn the_effective_mode_is_part_of_the_fingerprint() {
    let spec = spec_from("    tags: [\"3.*\"]\n", "");
    let [off, warn, enforce] = [IndexSignature::Off, IndexSignature::Warn, IndexSignature::Enforce]
        .map(|level| fingerprint(&spec, level, None));
    assert!(off != warn && warn != enforce && off != enforce);
}

#[test]
fn a_changed_upstream_signature_changes_the_fingerprint_of_a_new_key_source() {
    let spec = spec_from("    tags: [\"3.*\"]\n", "");
    let unsigned = fingerprint(&spec, IndexSignature::Warn, None);
    let first = fingerprint(&spec, IndexSignature::Warn, Some(b"signature one"));
    let second = fingerprint(&spec, IndexSignature::Warn, Some(b"signature two"));
    assert!(unsigned != first && first != second && unsigned != second);
    assert_eq!(
        first,
        fingerprint(&spec, IndexSignature::Warn, Some(b"signature one")),
        "the same signature, the same fingerprint"
    );
}

// ── A new key is a key that is present, whatever its value ──────────────────

#[test]
fn a_key_set_to_its_default_value_is_still_a_new_key() {
    for (source_extra, top_extra) in [("    index_copy: derived\n", ""), ("", "unsigned_index: false\n")] {
        let spec = spec_from(source_extra, top_extra);
        assert!(
            !is_today_shape(&spec, &spec.sources[0]),
            "{source_extra}{top_extra} names a new key"
        );
        assert!(
            !fingerprint(&spec, IndexSignature::Warn, None).is_empty(),
            "{source_extra}{top_extra} leaves a fingerprint"
        );
    }
    let spec = spec_from("", "");
    assert!(is_today_shape(&spec, &spec.sources[0]));
}
