// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The served-index rule: given what the upstream check found and what
//! the spec asks for, what index does this source serve, if any.
//!
//! One pure function, [`decide`], so the whole table is a unit test and no
//! caller re-derives a row. It reads no file and no network: the caller
//! computes the inputs (the check's verdict, whether the served tree holds a
//! signature now, whether the run copied everything) and acts on the answer.
//! Before the table, an unreachable signature probe is placed by spec shape;
//! the load-time rejections are the validator's, not this
//! function's, and arrive here as specs that never load.

use ocx_mirror_error::MirrorError;
use ocx_mirror_spec::{IndexCopy, IndexSignature, RegistrySource, RegistrySpec};
use sha2::{Digest as _, Sha256};

use super::index_check::{Refutation, UpstreamIndex};

/// [`UpstreamIndex`] without its payload: what the table reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    Unsigned,
    UncheckedAbsent,
    UncheckedPresent,
    Refuted(Refutation),
    Unreachable,
}

impl From<&UpstreamIndex> for Verdict {
    fn from(index: &UpstreamIndex) -> Self {
        match index {
            UpstreamIndex::Verified { .. } => Self::Verified,
            UpstreamIndex::Unsigned => Self::Unsigned,
            UpstreamIndex::UncheckedAbsent => Self::UncheckedAbsent,
            UpstreamIndex::UncheckedPresent => Self::UncheckedPresent,
            UpstreamIndex::Refuted(kind) => Self::Refuted(*kind),
            UpstreamIndex::Unreachable => Self::Unreachable,
        }
    }
}

impl Verdict {
    /// *Signed upstream*: a signature is present.
    pub fn is_signed_upstream(self) -> bool {
        matches!(self, Self::Verified | Self::Refuted(_) | Self::UncheckedPresent)
    }
}

/// The served-index rule's inputs for one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServedIndexInputs {
    pub verdict: Verdict,
    /// The effective check mode.
    pub level: IndexSignature,
    /// None of the keys added by the signing work is set on this source or
    /// the spec: the shape of every spec that existed before it.
    pub today_shape: bool,
    /// `include` or `exclude` is set.
    pub filtered: bool,
    pub tags: bool,
    pub platforms: bool,
    pub resign: bool,
    pub index_sign: bool,
    pub unsigned_index: bool,
    /// `index_copy: verbatim`.
    pub verbatim: bool,
    /// The run did not copy every package and tag the upstream catalog names.
    pub incomplete: bool,
    /// The served subtree holds `c/index.json.sigstore.json` now.
    pub served_signed: bool,
}

impl ServedIndexInputs {
    /// The inputs a spec and a source fix; the run supplies the rest.
    pub fn for_source(
        spec: &RegistrySpec,
        source: &RegistrySource,
        verdict: Verdict,
        level: IndexSignature,
        served_signed: bool,
    ) -> Self {
        let tags = source.tags.is_some();
        let platforms = source.platforms.is_some();
        let resign = spec.resign.is_some();
        let index_sign = spec.index_sign.is_some();
        let verbatim = source.index_copy == IndexCopy::Verbatim;
        Self {
            verdict,
            level,
            today_shape: is_today_shape(spec, source),
            filtered: !source.include.is_empty() || !source.exclude.is_empty(),
            tags,
            platforms,
            resign,
            index_sign,
            unsigned_index: spec.unsigned_index == Some(true),
            verbatim,
            incomplete: false,
            served_signed,
        }
    }

    /// The same inputs once the copy is known to be incomplete.
    pub fn with_incomplete(self, incomplete: bool) -> Self {
        Self { incomplete, ..self }
    }

    /// *New rewrite*: `tags`, `platforms` or `resign`.
    fn new_rewrite(&self) -> bool {
        self.tags || self.platforms || self.resign
    }

    /// What rewrites the index, in the named break's vocabulary.
    fn rewrite_reasons(&self) -> Vec<&'static str> {
        let mut reasons = Vec::new();
        if self.filtered {
            reasons.push("include/exclude filter");
        }
        if self.tags {
            reasons.push("tags");
        }
        if self.platforms {
            reasons.push("platforms");
        }
        if self.resign {
            reasons.push("resign");
        }
        reasons
    }
}

/// Whether none of the keys added by the signing work is set on this source or
/// the spec: the shape of every spec that existed before it.
pub fn is_today_shape(spec: &RegistrySpec, source: &RegistrySource) -> bool {
    !source_has_new_key(source)
        && spec.resign.is_none()
        && spec.index_sign.is_none()
        && spec.unsigned_index.is_none()
        && spec.index_expires_in_days.is_none()
}

/// Whether the source itself sets a key added by the signing work: the half of
/// [`is_today_shape`] that needs no spec.
pub fn source_has_new_key(source: &RegistrySource) -> bool {
    source.index_signature.is_some()
        || source.index_publishers.is_some()
        || source.index_copy != IndexCopy::Unset
        || source.tags.is_some()
        || source.platforms.is_some()
}

/// The part of the short-circuit key that tracks what the run serves: the
/// effective mode, every signing key of the spec and the digest of the
/// upstream signature, so a changed mode or a re-signed upstream is never
/// short-circuited past.
///
/// Empty for today's spec shape, so a record written before the signing keys
/// existed still matches. `upstream_signature` is the probe's body when the
/// signature is present.
pub fn signing_fingerprint(
    spec: &RegistrySpec,
    source: &RegistrySource,
    level: IndexSignature,
    upstream_signature: Option<&[u8]>,
) -> String {
    if is_today_shape(spec, source) {
        return String::new();
    }
    // shortcut: the keys are hashed through their `Debug` text, which is not a
    // stable format; a toolchain that changes it costs one extra comparison
    // pass, never a skipped one.
    let signature = upstream_signature.map(|bytes| hex::encode(Sha256::digest(bytes)));
    let text = format!(
        "level={level:?};copy={:?};tags={:?};platforms={:?};publishers={:?};resign={:?};index_sign={:?};\
         unsigned={:?};expiry={:?};signature={signature:?}",
        source.index_copy,
        source.tags,
        source.platforms,
        source.index_publishers,
        spec.resign,
        spec.index_sign,
        spec.unsigned_index,
        spec.index_expires_in_days,
    );
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Why a source serves nothing, decided before any registry write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The signature probe was unreachable and the spec carries a new key.
    Unreachable,
    /// The upstream signature is refuted and either the output would carry or
    /// vouch for the upstream's index (row 0) or `enforce` is in force.
    Refuted(Refutation),
    /// `enforce` without a verified upstream signature: the check turns every
    /// such verdict into a source failure before this rule runs, so this is
    /// the defence in depth that makes the rule refuse the same way.
    NotVerified,
    /// `resign` without a `Verified` upstream under `enforce`.
    ResignUnverified,
    /// Row 2: a signed served tree, an unsigned upstream, `index_copy: verbatim`.
    VerbatimDowngrade,
    /// Row 3: `index_copy: verbatim` against an upstream that was neither
    /// verified nor found unsigned.
    VerbatimUnverifiable,
    /// Row 5: a new rewrite key without `index_sign` or `unsigned_index`.
    IndexSettingRequired,
    /// Row 6: the named break.
    NamedBreak,
    /// Row 7: a signed served tree and an unsigned derived index.
    DerivedDowngrade,
}

/// What a source serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServedIndex {
    /// Row 1: derived, then signed by the mirror.
    MirrorSigned,
    /// Row 3: the upstream's index, byte for byte.
    Verbatim,
    /// Row 3, run incomplete: the served subtree stays as it was, exit 1.
    VerbatimIncomplete,
    /// Rows 4 and 8: derived, unsigned, today's behaviour.
    DerivedUnsigned,
    /// Row 8 after an unreachable probe in today's spec shape: as
    /// [`Self::DerivedUnsigned`], plus a warning that the signature's presence
    /// could not be established.
    DerivedUnsignedUnreachable,
    /// Nothing is written.
    Refused(Refusal),
}

/// The served-index table, first matching row wins. See the module docs for
/// what runs before it.
pub fn decide(input: &ServedIndexInputs) -> ServedIndex {
    let verdict = input.verdict;

    // Unreachable is placed by spec shape before the table: today's shape warns
    // and proceeds as if no signature were present, since the named break
    // fires only when presence is established; any new key is 69.
    let unreachable_proceeds = verdict == Verdict::Unreachable;
    if unreachable_proceeds && !input.today_shape {
        return ServedIndex::Refused(Refusal::Unreachable);
    }
    let signed_upstream = verdict.is_signed_upstream();

    // `enforce` serves nothing but a verified signature. The check fails the
    // source itself, so this only keeps the rule consistent with it.
    if input.level == IndexSignature::Enforce && !matches!(verdict, Verdict::Verified | Verdict::Unreachable) {
        return ServedIndex::Refused(match verdict {
            Verdict::Refuted(kind) => Refusal::Refuted(kind),
            _ => Refusal::NotVerified,
        });
    }
    // Row 0: never republish a refuted index in an opt-in mode.
    if let Verdict::Refuted(kind) = verdict
        && (input.index_sign || input.verbatim)
    {
        return ServedIndex::Refused(Refusal::Refuted(kind));
    }
    // The publishers `resign` verifies under come from upstream roots
    // that only a verified catalog authenticates.
    if input.resign && !(verdict == Verdict::Verified && input.level == IndexSignature::Enforce) {
        return ServedIndex::Refused(Refusal::ResignUnverified);
    }
    // Row 1.
    if input.index_sign {
        return ServedIndex::MirrorSigned;
    }
    // Row 2: the downgrade guard, verbatim form.
    if input.verbatim && !signed_upstream && input.served_signed {
        return ServedIndex::Refused(Refusal::VerbatimDowngrade);
    }
    // Row 3.
    if input.verbatim {
        if !matches!(verdict, Verdict::Verified | Verdict::Unsigned) {
            return ServedIndex::Refused(Refusal::VerbatimUnverifiable);
        }
        return if input.incomplete {
            ServedIndex::VerbatimIncomplete
        } else {
            ServedIndex::Verbatim
        };
    }
    // Row 4.
    if input.unsigned_index {
        return ServedIndex::DerivedUnsigned;
    }
    // Row 5.
    if input.new_rewrite() {
        return ServedIndex::Refused(Refusal::IndexSettingRequired);
    }
    // Row 6: the named break.
    if signed_upstream && input.filtered {
        return ServedIndex::Refused(Refusal::NamedBreak);
    }
    // Row 7: the downgrade guard, derived form.
    if input.served_signed {
        return ServedIndex::Refused(Refusal::DerivedDowngrade);
    }
    // Row 8.
    if unreachable_proceeds {
        ServedIndex::DerivedUnsignedUnreachable
    } else {
        ServedIndex::DerivedUnsigned
    }
}

impl Refusal {
    /// The source failure this refusal is, with the operator's remedy in the
    /// message. `as_name` is the source's `as:`.
    pub fn into_error(self, as_name: &str, input: &ServedIndexInputs) -> MirrorError {
        let remedy = "Add 'index_sign:' to sign the mirror's index, or 'unsigned_index: true' to publish it unsigned.";
        match self {
            Self::Unreachable => MirrorError::UpstreamIndexUnreachable(format!(
                "source '{as_name}': the signature of the upstream index (c/index.json.sigstore.json) could not be \
                 fetched, so whether it is signed is unknown; nothing was written"
            )),
            Self::Refuted(kind) => kind.error(format!(
                "source '{as_name}': the upstream index signature {}; nothing was written",
                kind.describe()
            )),
            Self::NotVerified => MirrorError::UpstreamIndexSignatureAbsent(format!(
                "source '{as_name}': 'index_signature: enforce' needs an upstream index signature that verifies, \
                 and this run found none; nothing was written"
            )),
            Self::ResignUnverified => MirrorError::ResignUnverified(format!(
                "source '{as_name}': 'resign:' needs 'index_signature: enforce' and a verified upstream index, \
                 because the publishers it re-signs under come from upstream roots"
            )),
            Self::VerbatimDowngrade => MirrorError::IndexDowngrade(format!(
                "the served index of '{as_name}' is signed and the upstream's is not, so a verbatim copy would \
                 publish it unsigned"
            )),
            Self::VerbatimUnverifiable => MirrorError::VerbatimUnverifiable(format!(
                "source '{as_name}': 'index_copy: verbatim' needs an upstream index that verified or is unsigned"
            )),
            Self::IndexSettingRequired => MirrorError::IndexSettingRequired(format!(
                "source '{as_name}' ({}) always rewrites the index, so the upstream signature cannot cover what \
                 the mirror serves. {remedy}",
                input.rewrite_reasons().join(", ")
            )),
            Self::NamedBreak => MirrorError::NamedBreak(format!(
                "source '{as_name}' serves a signed index (c/index.json.sigstore.json), and this sync rewrites it \
                 ({}), so the upstream signature cannot cover what the mirror serves. {remedy}",
                input.rewrite_reasons().join(", ")
            )),
            Self::DerivedDowngrade => MirrorError::IndexDowngrade(format!(
                "the served index of '{as_name}' is signed and this run would publish it unsigned; set \
                 'unsigned_index: true' to do that on purpose"
            )),
        }
    }
}

/// The error a verbatim run that did not copy everything fails with (row 3,
/// incomplete). The served subtree is left as it was.
pub fn verbatim_incomplete_error(as_name: &str, failed_packages: usize) -> MirrorError {
    MirrorError::VerbatimIncomplete(format!(
        "source '{as_name}': {failed_packages} packages failed, so the upstream index cannot be served unchanged; \
         the served index was left as it was"
    ))
}

#[cfg(test)]
#[path = "served_index/tests.rs"]
mod tests;
