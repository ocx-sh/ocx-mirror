// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `registry.yml` — the whole-registry mirror spec (`ocx-mirror registry sync`).
//!
//! A different root type from [`MirrorSpec`](crate::MirrorSpec), not a
//! variant of it: a package mirror describes one upstream tool, a registry
//! mirror describes a copy of whole index sources into a corporate registry.
//! The `kind:` discriminator that tells the two apart is read only by the
//! pre-scan ([`crate::pre_scan`]), never by this type.
//!
//! Contracts C-001…C-004 and C-006 of `plan_registry_mirror_sync.md`.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use ocx_oci::PackageRef;
use ocx_oci::Platform;
use ocx_oci::ssrf::host_is_trusted;
use serde::Deserialize;
use url::{Host, Url};

use super::Target;
use crate::SignConfig;
use crate::destination::DestinationTemplate;
use crate::glob::Glob;
use crate::validate::validate_sign_config;

/// Default in-flight blob count for one package's copy (C-003).
const DEFAULT_MAX_BLOBS: usize = 4;
/// Default packages copied at once within one source.
///
/// 4: a package's cost is dominated by round trips against two registries, and
/// four in flight covers that latency without turning a catalog sweep into
/// something a destination answers with `429`. Raise it on a link where the
/// mirror is idle waiting; the memory ceiling does not move with it.
const DEFAULT_MAX_PACKAGES: usize = 4;
/// Default reactive-retry budget per blob or manifest transfer (C-003).
const DEFAULT_MAX_RETRIES: u32 = 3;
/// Default lifetime, in days, of an index the mirror signs.
const DEFAULT_INDEX_EXPIRES_IN_DAYS: u32 = 30;
/// Longest lifetime `index_expires_in_days` accepts.
const MAX_INDEX_EXPIRES_IN_DAYS: u32 = 366;

/// The `registry.yml` root document (C-001).
///
/// `target` is shared verbatim with [`MirrorSpec`](crate::MirrorSpec) —
/// same registry + repository pair, same meaning. `destination` is the
/// per-package repository template (C-011); `output` is the directory the
/// servable index tree is written into.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrySpec {
    /// Destination registry and the repository prefix every copied package
    /// lands under. The prefix is a containment boundary, not a hint (C-013).
    pub target: Target,

    /// Directory the servable index tree is written into. Each source gets
    /// its own `<output>/<as>/` subtree (`config.json`, `c/`, `p/`).
    pub output: PathBuf,

    /// Destination repository template over `{registry}`, `{namespace}`,
    /// `{package}`, `{upstream_host}` and `{upstream_repository}` — plain
    /// substitution, no template engine (C-011).
    ///
    /// The last two name the upstream reference the package's root points at,
    /// and exist for [`Self::rewrite_pointers`]`: false`: a client then reaches
    /// the copy through ocx's `[mirrors]` map, which asks the mirror for
    /// `<path_prefix>/<upstream repository>` and nothing else. A destination
    /// that does not end in the upstream repository is unreachable through
    /// every prefix an operator could configure.
    pub destination: String,

    /// Whether the mirrored index points at [`Self::target`], or keeps the
    /// `repository` pointer the source published.
    ///
    /// **Default `false`** — preserve. The mirrored root then names the
    /// upstream host, and clients reach the copy through ocx's own
    /// `[mirrors."<host>"]` map, which rewrites transport only: package
    /// identity, digests and cache keys stay keyed upstream. That is the
    /// deployment an artifact-manager remote already implements, and it is why
    /// this is the default rather than the opt-in.
    ///
    /// `true` restores the self-describing tree: every root points at
    /// `target`, and a client needs no `[mirrors]` entry at all — at the cost
    /// of re-homing every package onto the corporate host.
    ///
    /// It governs **only** the published pointer. `target`, `destination` and
    /// the expansion template decide where the artifacts land under either
    /// value; keeping that path reachable through the client's `[mirrors]`
    /// prefix is the operator's job, and
    /// [`mirror_path_mismatch`](crate::destination::mirror_path_mismatch)
    /// warns when it provably is not.
    #[serde(default)]
    pub rewrite_pointers: bool,

    /// Whether the copy creates the upstream tag set at the destination, or
    /// pushes the content and leaves it untagged.
    ///
    /// **Default `true`.** A client resolving through the mirrored index never
    /// reads a destination tag — the index root maps every tag to a `content`
    /// digest and the pull is by digest — so the tags exist for the humans and
    /// the tools that address the registry directly, and to keep the content
    /// referenced.
    ///
    /// That second job is the reason this defaults on and is not merely a
    /// performance knob. An untagged manifest is unreferenced, and a registry
    /// is free to garbage-collect it: zot does by default, and an Artifactory
    /// cleanup policy can be configured to. Turning this off on such a
    /// destination publishes an index naming content the registry may delete
    /// underneath it.
    ///
    /// Turn it off when the destination keeps untagged manifests and the tag
    /// set is large: one tag is one `PUT`, and an ocx package routinely
    /// carries two or three cascade tags per version.
    #[serde(default = "default_publish_tags")]
    pub publish_tags: bool,

    /// Whether every copied manifest also gets its own `sha256.<hex>` tag at
    /// the destination — the frozen legacy spelling of ocx's keep tag, which
    /// `ocx_package` still classifies as reserved. See `push_canonical_tag` for why
    /// the mirror does not follow ocx 0.6.0's `__ocx.keep.<alg>-<hex>` rename.
    ///
    /// **Default `true`.** These are ocx's registry-side deletion safety net:
    /// a manifest tagged after its own digest cannot be orphaned by a stray
    /// delete of a rolling or cascade tag, so a digest a lock pins stays
    /// reachable. They are *reserved* tags, filtered out of an index root's
    /// `tags{}`, so nothing in the published tag set names them and a mirror
    /// copying that set faithfully would create none of them —
    /// `ghcr.io/ocx-sh/ocx/cli` carries 54 against 21 version tags.
    ///
    /// Turning it off saves one `PUT` per distinct manifest but leaves every
    /// platform manifest at the destination reachable only through the index
    /// naming it — so a registry garbage collector that sweeps untagged
    /// manifests can reclaim one a lock still pins. Pair `false` with
    /// [`Self::publish_tags`] `false` only on a destination you know keeps
    /// untagged manifests.
    #[serde(default = "default_canonical_tags")]
    pub canonical_tags: bool,

    /// What a per-package failure does to the rest of the run. Governs
    /// per-package failures only; a non-authoritative destination read aborts
    /// the run under either value (C-040).
    #[serde(default)]
    pub on_error: OnError,

    /// The index sources copied by this spec, in the order they are processed.
    pub sources: Vec<RegistrySource>,

    #[serde(default)]
    pub concurrency: RegistryConcurrency,

    /// Opt-in re-signing of every copied package. Absent = copy-over.
    #[serde(default)]
    pub resign: Option<ResignConfig>,

    /// The mirror signs every index it derives, for every source of the spec.
    /// Same shape and rules as `mirror.yml`'s `sign:`.
    #[serde(default)]
    pub index_sign: Option<SignConfig>,

    /// Lifetime passed to `ocx index sign --expires-in <DURATION>`, `1..=366`.
    /// Read it through [`Self::index_expires_in_days`]; the field stays an
    /// `Option` so a value given without `index_sign` is detectable.
    #[serde(default)]
    pub index_expires_in_days: Option<u32>,

    /// Publish a rewritten index unsigned even when the upstream's was signed.
    /// An `Option` so a spelled-out `false` stays a present key: presence, not
    /// value, makes a spec carry a new key (C-104).
    #[serde(default, deserialize_with = "present_bool")]
    pub unsigned_index: Option<bool>,
}

/// A present key is a bool: `null` is refused instead of read as absent.
fn present_bool<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(deserializer).map(Some)
}

/// `resign:` — re-sign with the mirror's own identity.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResignConfig {
    /// The mirror's signing identity, the `mirror.yml` `sign:` shape.
    pub sign: SignConfig,

    /// The `publishers` entry appended to each root, in the index's own
    /// vocabulary. Keyless identity is a property of the CI run and cannot be
    /// derived offline, so the operator states it. Classified at load time by
    /// `ocx_trust::parse_publishers`.
    pub publisher: serde_json::Value,
}

/// Upstream index check mode, the client's `index_signature` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexSignature {
    Off,
    Warn,
    Enforce,
}

/// How a source's index is served.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexCopy {
    /// The key is absent: rebuilt from what was copied, as `Derived`. Kept apart
    /// from `Derived` because a spelled-out `derived` is a present key, and
    /// presence is what makes a source carry a new key (C-104).
    #[default]
    #[serde(skip_deserializing)]
    Unset,
    /// Rebuilt from what was copied (today's behaviour).
    Derived,
    /// The upstream's index, byte for byte.
    Verbatim,
}

impl RegistrySpec {
    /// The signed-index lifetime in days: the configured value, else 30.
    pub fn index_expires_in_days(&self) -> u32 {
        self.index_expires_in_days.unwrap_or(DEFAULT_INDEX_EXPIRES_IN_DAYS)
    }

    /// Every validation rule of C-006, one message per violated rule.
    ///
    /// Returns an empty vector for a valid spec; the caller maps a non-empty
    /// one to [`MirrorError::SpecInvalid`](ocx_mirror_error::MirrorError::SpecInvalid)
    /// (exit 65). Reports every violation rather than the first, so an
    /// operator fixes one spec once.
    ///
    /// `spec_path` is accepted so this reads exactly like
    /// [`MirrorSpec::validate`](crate::MirrorSpec::validate) at every
    /// call site — the loader and `tests/registry_spec_validation.rs` drive
    /// both the same way. It is deliberately unread: no rule below is
    /// path-relative, and nothing on disk is opened.
    pub fn validate(&self, _spec_path: &Path) -> Vec<String> {
        let mut errors = Vec::new();

        if self.sources.is_empty() {
            errors.push("sources: at least one source is required".to_string());
        }

        // Zero is not "unlimited" for either: one would size a permit pool
        // nothing can ever acquire, the other a stream width that polls
        // nothing. Both hang rather than fail, which is the worst way for a
        // typo to present.
        if self.concurrency.max_blobs == 0 {
            errors.push("concurrency.max_blobs: must be at least 1".to_string());
        }
        if self.concurrency.max_packages == 0 {
            errors.push("concurrency.max_packages: must be at least 1".to_string());
        }

        self.validate_target(&mut errors);
        self.validate_destination(&mut errors);
        self.validate_sources(&mut errors);
        self.validate_signing(&mut errors);

        if self.output.as_os_str().is_empty() {
            errors.push("output: a directory to write the index tree into is required".to_string());
        }

        errors
    }

    /// The destination prefix, refused rather than normalised.
    ///
    /// Same doctrine as
    /// [`physical_repository`](crate::destination::physical_repository):
    /// `target.repository` is the containment boundary every copied package
    /// lands under, so a prefix the OCI grammar would reject must fail here,
    /// at spec load, rather than half way through a multi-hour copy.
    fn validate_target(&self, errors: &mut Vec<String>) {
        if let Err(error) = PackageRef::validate_repository(&self.target.repository) {
            errors.push(format!(
                "target.repository: '{}' is not a legal OCI repository path: {}",
                self.target.repository, error.kind
            ));
            // The registry check below parses the composed `registry/repository`,
            // so a bad repository would surface twice, the second time against a
            // field that is not at fault.
            return;
        }

        // Checked on the composed reference because that is the string every
        // consumer parses, and because a registry carrying a path segment
        // (`ghcr.io/ocx-contrib`) parses perfectly well — it just silently
        // moves that segment into the repository, which is why the parsed
        // registry has to be compared back against the configured one.
        match PackageRef::parse_with_default_registry(&self.target.reference(), &self.target.registry) {
            Ok(identifier) if identifier.registry() == self.target.registry => {}
            Ok(identifier) => errors.push(format!(
                "target.registry: '{}' is not a bare registry host — '{}' parses with registry '{}'",
                self.target.registry,
                self.target.reference(),
                identifier.registry()
            )),
            Err(error) => errors.push(format!(
                "target.registry: '{}' does not form a parseable reference with target.repository: {}",
                self.target.registry, error.kind
            )),
        }
    }

    fn validate_destination(&self, errors: &mut Vec<String>) {
        let template = match DestinationTemplate::parse(&self.destination) {
            Ok(template) => template,
            Err(error) => {
                errors.push(format!("destination: {error}"));
                return;
            }
        };

        // With one source every package is already distinguished by its own
        // catalog key. With two, `{registry}` is the only thing keeping two
        // sources' same-named packages apart — without it every such pair
        // reaches C-015 as a collision instead of being impossible by
        // construction.
        // `{upstream_repository}` answers the same requirement differently:
        // the destination is then keyed by upstream identity, so two sources
        // meeting on one repository named the same upstream package and the
        // second copy is a duplicate rather than an overwrite.
        if self.sources.len() > 1 && !template.uses_registry() && !template.uses_upstream_repository() {
            errors.push(format!(
                "destination: '{}' must contain {{registry}} or {{upstream_repository}} when the spec lists \
                 more than one source, or two sources publishing the same package name land on one repository",
                self.destination
            ));
        }
    }

    /// The rules over `resign`, `index_sign`, `index_expires_in_days`,
    /// `unsigned_index` and the per-source signing keys. Raised as
    /// [`MirrorError::SpecInvalid`](ocx_mirror_error::MirrorError::SpecInvalid)
    /// (65) with every other `registry.yml` rule, not a second exit code.
    fn validate_signing(&self, errors: &mut Vec<String>) {
        for (field, sign) in [
            ("resign.sign", self.resign.as_ref().map(|r| &r.sign)),
            ("index_sign", self.index_sign.as_ref()),
        ] {
            if let Some(Err(error)) = sign.map(validate_sign_config) {
                errors.push(format!("{field}: {error}"));
            }
        }

        if let Some(days) = self.index_expires_in_days {
            if !(1..=MAX_INDEX_EXPIRES_IN_DAYS).contains(&days) {
                errors.push(format!(
                    "index_expires_in_days: {days} is out of range, expected 1..={MAX_INDEX_EXPIRES_IN_DAYS}"
                ));
            }
            if self.index_sign.is_none() {
                errors.push("index_expires_in_days: needs `index_sign:`, which is what signs the index".to_string());
            }
        }

        if self.index_sign.is_some() && self.unsigned_index == Some(true) {
            errors.push("index_sign: contradicts `unsigned_index: true`; set one".to_string());
        }

        if let Some(resign) = &self.resign {
            let set = ocx_trust::parse_publishers(&serde_json::Value::Array(vec![resign.publisher.clone()]));
            match set.entries.first() {
                Some(ocx_trust::PublisherEntry::Usable(_)) => {}
                Some(ocx_trust::PublisherEntry::Unrecognised { reason, .. })
                | Some(ocx_trust::PublisherEntry::Invalid { reason, .. }) => {
                    errors.push(format!("resign.publisher: not a usable publishers entry: {reason}"));
                }
                None => errors.push("resign.publisher: not a usable publishers entry".to_string()),
            }
            for (index, source) in self.sources.iter().enumerate() {
                if source.index_signature != Some(IndexSignature::Enforce) {
                    errors.push(format!(
                        "sources[{index}].index_signature: `resign:` needs `enforce` on every source, because \
                         the publishers it re-signs under come from upstream roots that only a verified \
                         upstream index authenticates"
                    ));
                }
            }
        }

        for (index, source) in self.sources.iter().enumerate() {
            self.validate_source_subsets(index, source, errors);
            Self::validate_index_publishers(index, source, errors);
            Self::validate_signer_list_present(index, source, errors);
            if source.index_copy == IndexCopy::Verbatim {
                self.validate_verbatim(index, source, errors);
            }
        }
    }

    fn validate_source_subsets(&self, index: usize, source: &RegistrySource, errors: &mut Vec<String>) {
        for (field, values) in [("tags", &source.tags), ("platforms", &source.platforms)] {
            if values.as_ref().is_some_and(Vec::is_empty) {
                errors.push(format!(
                    "sources[{index}].{field}: an empty list selects nothing; omit the key to select everything"
                ));
            }
        }
        for (position, pattern) in source.tags.iter().flatten().enumerate() {
            if let Err(error) = Glob::compile(pattern) {
                errors.push(format!("sources[{index}].tags[{position}]: {error}"));
            }
        }
        for (position, platform) in source.platforms.iter().flatten().enumerate() {
            if platform.parse::<Platform>().is_err() {
                errors.push(format!(
                    "sources[{index}].platforms[{position}]: '{platform}' is not a platform (for example linux/amd64)"
                ));
            }
        }
    }

    /// `index_publishers` is a list of `publishers` entries, each one an object.
    /// What an entry means is judged when the check runs; the shape is checked
    /// here so a scalar or a list of scalars fails at load, not mid-run.
    fn validate_index_publishers(index: usize, source: &RegistrySource, errors: &mut Vec<String>) {
        let Some(publishers) = &source.index_publishers else {
            return;
        };
        match publishers.as_array() {
            None => errors.push(format!(
                "sources[{index}].index_publishers: must be a list of publisher entries (objects)"
            )),
            Some(entries) => {
                for (position, entry) in entries.iter().enumerate() {
                    if !entry.is_object() {
                        errors.push(format!(
                            "sources[{index}].index_publishers[{position}]: must be a publisher entry (an object)"
                        ));
                    }
                }
            }
        }
    }

    /// The checks that verify an upstream index need a signer list: the
    /// source's own `index_publishers`, or the built-in list of its registry.
    /// An explicit `index_signature: warn` or `enforce`, and `index_copy:
    /// verbatim`, with neither ask for a check that cannot run, so they fail at load.
    fn validate_signer_list_present(index: usize, source: &RegistrySource, errors: &mut Vec<String>) {
        // An empty list is no list: it verifies nothing.
        let listed = source
            .index_publishers
            .as_ref()
            .is_some_and(|list| !list.as_array().is_some_and(Vec::is_empty));
        if listed || ocx_trust::built_in_index_publishers(&source.registry).is_some() {
            return;
        }
        let refused = match source.index_signature {
            Some(IndexSignature::Enforce) => Some(("index_signature", "enforce")),
            Some(IndexSignature::Warn) => Some(("index_signature", "warn")),
            Some(IndexSignature::Off) | None => None,
        };
        let verbatim = (source.index_copy == IndexCopy::Verbatim).then_some(("index_copy", "verbatim"));
        for (field, setting) in refused.into_iter().chain(verbatim) {
            // `off` is no fix for verbatim, which refuses `off` on its own.
            let fix = if field == "index_signature" {
                "add `index_publishers`, or set `index_signature: off`"
            } else {
                "add `index_publishers` to the source"
            };
            errors.push(format!(
                "sources[{index}].{field}: `{setting}` needs a signer list to verify the upstream index, and \
                 registry '{}' has no built-in one; {fix}",
                source.registry
            ));
        }
    }

    /// `index_copy: verbatim` serves the upstream's index byte for byte, so
    /// anything that rewrites the index, or writes a second signature beside
    /// it, or leaves nothing to check the signature with, is refused.
    fn validate_verbatim(&self, index: usize, source: &RegistrySource, errors: &mut Vec<String>) {
        let mut conflicts = Vec::new();
        if !source.include.is_empty() {
            conflicts.push("include");
        }
        if !source.exclude.is_empty() {
            conflicts.push("exclude");
        }
        if source.tags.is_some() {
            conflicts.push("tags");
        }
        if source.platforms.is_some() {
            conflicts.push("platforms");
        }
        if self.rewrite_pointers {
            conflicts.push("rewrite_pointers: true");
        }
        if self.resign.is_some() {
            conflicts.push("resign");
        }
        if self.unsigned_index == Some(true) {
            conflicts.push("unsigned_index: true");
        }
        if self.index_sign.is_some() {
            conflicts.push("index_sign");
        }
        if source.index_signature == Some(IndexSignature::Off) {
            conflicts.push("index_signature: off");
        }
        for conflict in conflicts {
            errors.push(format!(
                "sources[{index}].index_copy: `verbatim` cannot combine with `{conflict}`: the upstream's \
                 signature must still cover the index served and be checkable"
            ));
        }
    }

    fn validate_sources(&self, errors: &mut Vec<String>) {
        let mut claimed: HashMap<&str, usize> = HashMap::new();

        for (index, source) in self.sources.iter().enumerate() {
            let name = source.as_name();

            if let Some(reason) = as_name_error(name) {
                errors.push(format!(
                    "sources[{index}].as: '{name}' is not a legal OCI path component ({reason}); \
                     set `as:` to a name usable as one path segment"
                ));
            }

            if let Some(first) = claimed.insert(name, index) {
                errors.push(format!(
                    "sources[{index}].as: '{name}' is already used by sources[{first}] — each source needs its \
                     own `as:`, which names both its output subtree and its {{registry}} expansion"
                ));
            }

            if let Some(reason) = index_transport_error(&source.index, &source.trusted_hosts) {
                errors.push(format!("sources[{index}].index: {reason}"));
            }

            for (field, patterns) in [("include", &source.include), ("exclude", &source.exclude)] {
                for (pattern_index, pattern) in patterns.iter().enumerate() {
                    if let Err(error) = Glob::compile(pattern) {
                        errors.push(format!("sources[{index}].{field}[{pattern_index}]: {error}"));
                    }
                }
            }
        }
    }
}

/// The index base URL's host as `guard_destination` and `trusted_hosts:`
/// spell it — **unbracketed** for an IPv6 literal.
///
/// [`Url::host_str`] hands back a bracketed `[::1]` for an IPv6 authority,
/// which `guard_destination` parses as neither an IP literal nor a DNS name:
/// it would fail closed, but a `trusted_hosts: ["::1"]` entry could never open
/// it again either. Shared with [`RegistrySpec::validate`]'s transport rule
/// (C-006) so the host the spec judges is the host the pre-flight judges — two
/// spellings would mean a `trusted_hosts` entry that exempts one check and not
/// the other.
pub fn index_host(url: &Url) -> Option<String> {
    match url.host()? {
        Host::Domain(domain) => Some(domain.to_string()),
        Host::Ipv4(address) => Some(address.to_string()),
        Host::Ipv6(address) => Some(address.to_string()),
    }
}

/// Why a source's `index:` may not be fetched over the scheme it declares, or
/// `None` (C-006).
///
/// **`https`, unless the host appears in that source's `trusted_hosts`.** The
/// index tree is the mirror's *control plane*: `c/index.json` and the roots
/// name every package, `content` digest and `repository` a run will copy, so an
/// on-path attacker — in scope per the threat model — rewrites the whole plan
/// by editing one plaintext response. Digest verification cannot save it,
/// because the digests come out of the same tampered document.
/// `pipeline::registry_sync::catalog::build_source_index_client` already
/// refuses a *redirect* downgrade; this is the same rule applied to the
/// configured scheme, which nothing else inspects.
///
/// The exemption is `trusted_hosts` rather than a flag of its own because it is
/// the same escape hatch, judged on the same host spelling ([`index_host`]),
/// that already opens an RFC1918 corporate index and the acceptance harness's
/// `http://localhost:5001` past the SSRF floor. One list, one decision.
///
/// A URL that does not parse, or carries no host, is deliberately **not** this
/// rule's refusal: `validate_index_base_host` (in
/// `ocx_mirror_pipeline::registry_sync::catalog`) refuses it before the first
/// fetch, and reporting one defect twice against two fields helps nobody.
fn index_transport_error(index: &str, trusted_hosts: &[String]) -> Option<String> {
    let url = Url::parse(index).ok()?;
    if url.scheme() == "https" {
        return None;
    }

    let host = index_host(&url)?;
    if host_is_trusted(&host, trusted_hosts) {
        return None;
    }

    Some(format!(
        "'{}' is a plaintext transport, and this source's index is the control plane naming every \
         package and digest the run copies; use https, or add '{host}' to this source's \
         `trusted_hosts:`",
        url.scheme()
    ))
}

/// Why `as_name` cannot serve as one OCI path component, or `None`.
///
/// `as:` is both the served subtree name under `output:` and the `{registry}`
/// expansion, so it has to survive as a single path segment. A `:` is the
/// trap — copying `registry: localhost:5001` into `as:` is the obvious thing
/// to do and produces a value no repository path can hold — while a `.`
/// (`ocx.sh`, `ghcr.io`) is perfectly legal.
fn as_name_error(as_name: &str) -> Option<String> {
    if as_name.contains('/') {
        return Some("a path separator makes it more than one component".to_string());
    }
    PackageRef::validate_repository(as_name)
        .err()
        .map(|error| error.kind.to_string())
}

/// One upstream index source (C-002).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrySource {
    /// The OCI registry the source's content is pulled from.
    pub registry: String,

    /// Base URL of the source's published index tree — the document root that
    /// serves `config.json`, `c/index.json` and `p/<ns>/<pkg>.json`.
    pub index: String,

    /// Subtree name under `output:` **and** the `{registry}` expansion. Falls
    /// back to `registry` verbatim, never slugified (see [`Self::as_name`]).
    ///
    /// Immutable after first publish: it is both the served subtree name and
    /// the destination repository segment, so renaming it re-homes every
    /// destination repository *and* breaks every consumer pointing
    /// `[registries]` at `<output>/<as>`.
    #[serde(rename = "as")]
    pub as_name: Option<String>,

    /// Package-name globs selecting what to copy. Empty selects everything.
    #[serde(default)]
    pub include: Vec<String>,

    /// Package-name globs vetoing what to copy. An exclude beats an include
    /// unconditionally (C-010).
    #[serde(default)]
    pub exclude: Vec<String>,

    /// Hosts exempted from the SSRF floor for this source, modelled on
    /// `announce`'s field of the same name. Not optional polish: a corporate
    /// registry on an RFC1918 address is refused without it, which is the
    /// motivating deployment.
    #[serde(default)]
    pub trusted_hosts: Vec<String>,

    /// Tag subset: a tag is copied when any glob matches (`*` only, the
    /// `include:` grammar). Absent = every tag.
    #[serde(default)]
    pub tags: Option<Vec<String>>,

    /// Platform subset, canonical strings such as `linux/amd64`. Absent =
    /// every platform.
    #[serde(default)]
    pub platforms: Option<Vec<String>>,

    /// The upstream index check. Absent = unset; the run computes the
    /// default (`warn` when a signer list exists, else `off`).
    #[serde(default)]
    pub index_signature: Option<IndexSignature>,

    /// Who may sign the upstream index: a `publishers` array in the index's
    /// own vocabulary, classified when the check runs.
    #[serde(default)]
    pub index_publishers: Option<serde_json::Value>,

    /// Whether this source's index is rebuilt or served as the upstream's.
    #[serde(default)]
    pub index_copy: IndexCopy,
}

impl RegistrySource {
    /// The subtree name and `{registry}` expansion for this source — `as:` if
    /// set, otherwise `registry` **verbatim**.
    ///
    /// Never slugified: the value is a served path segment operators point
    /// `[registries]` at, so it must read back exactly as written.
    pub fn as_name(&self) -> &str {
        self.as_name.as_deref().unwrap_or(&self.registry)
    }
}

/// Copy-concurrency knobs for `registry sync` (C-003).
///
/// Deliberately **not** [`ConcurrencyConfig`](crate::ConcurrencyConfig):
/// that type's `max_downloads` defaults to 8 and three of its five knobs have
/// no meaning on this path.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryConcurrency {
    /// Blobs in flight for one package. Peak resident memory is
    /// `max_blobs × largest_blob`, because the copy buffers each blob whole
    /// to verify its digest before the first byte is pushed.
    #[serde(default = "default_max_blobs")]
    pub max_blobs: usize,

    /// Packages copied at once within one source.
    ///
    /// Does **not** move the memory ceiling: the blob pool is run-scoped, so
    /// `max_blobs × largest_blob` holds whatever this is. What it multiplies
    /// is round trips in flight, which is the point — most of a package's
    /// wall-clock is latency against the two registries, not bandwidth.
    ///
    /// Forced to 1 under `fail_fast`, which promises that nothing after the
    /// first failure is copied; that promise and a fan-out cannot both hold.
    #[serde(default = "default_max_packages")]
    pub max_packages: usize,

    /// Extra attempts after a reactive 429 / `Retry-After`. No proactive rate
    /// limiting.
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
}

impl Default for RegistryConcurrency {
    fn default() -> Self {
        Self {
            max_blobs: DEFAULT_MAX_BLOBS,
            max_packages: DEFAULT_MAX_PACKAGES,
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }
}

fn default_publish_tags() -> bool {
    true
}

fn default_canonical_tags() -> bool {
    true
}

fn default_max_packages() -> usize {
    DEFAULT_MAX_PACKAGES
}

fn default_max_blobs() -> usize {
    DEFAULT_MAX_BLOBS
}

fn default_max_retries() -> u32 {
    DEFAULT_MAX_RETRIES
}

/// What a per-package failure does to the rest of the run (C-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OnError {
    /// Count the failure, report it, keep going. The run still exits non-zero.
    #[default]
    Continue,
    /// Abort at the first per-package failure.
    FailFast,
}

#[cfg(test)]
#[path = "registry/tests.rs"]
mod tests;
