// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The mirror's error model: [`MirrorError`], its exit-code mapping
//! ([`MirrorError::kind_exit_code`], [`sign_exit_code`], [`tls_exit_code`]),
//! the `From` conversions for the local errors of the extracted crates, and
//! the `source.type: pylock` / `pypi` failure classifiers ([`pylock`],
//! [`pypi`]). Re-exported by the root as `ocx_mirror::error`.

pub mod cargo;
pub mod pylock;
pub mod pypi;

use ocx_config::tls::TlsError;
use ocx_exit::{ClassifyExitCode as _, ExitCode};

#[derive(Debug)]
#[non_exhaustive]
pub enum MirrorError {
    /// Spec file has validation errors (YAML parse, schema, regex, etc.)
    SpecInvalid(Vec<String>),
    /// Spec file could not be read from disk.
    SpecNotFound(String),
    /// Runtime error during mirror execution (download, push, verify failures).
    ExecutionFailed(Vec<String>),
    /// Error fetching upstream version information from source (GitHub, URL index).
    SourceError(String),
    /// Error reading published state from the target registry (tag list,
    /// per-tag manifests). Fail-safe counterpart to `SourceError`: a
    /// transient target read failure must abort instead of classifying
    /// published versions as absent (issue #157).
    TargetError(String),

    // ── Pipeline variants (added in test-pipeline phase) ────────────────────
    /// Content-policy violation in `mirror.yml`: hardcoded webhook URL, empty
    /// `tests:` list, bad runner label, or ambiguous shell on non-standard image.
    /// Distinct from `SpecInvalid` (which is structural/schema) — this covers
    /// mirror-author configuration choices the renderer rejects by policy.
    SpecUsageError(String),
    /// `--check` mode detected drift between `mirror.yml` and generated files.
    RendererDrift(Vec<String>),
    /// A JUNIT XML file could not be parsed or is missing required attributes.
    JunitParseError(String),
    /// `run-summary.json` is missing, malformed, or has an unrecognised schema version.
    RunSummaryError(String),
    /// `plan.json` is missing, malformed, or does not carry the data the
    /// consuming subcommand needs (e.g. a `prepare --plan` invocation against
    /// a plan without resolved assets, or a version absent from the plan).
    PlanError(String),
    /// Template render failure or write failure for a generated file.
    TemplateError(String),
    /// Discord webhook returned 5xx or the request timed out.
    WebhookUnavailable(String),
    /// Discord webhook returned 401/403 — secret rotated or misconfigured.
    WebhookPermissionDenied(String),
    /// `ocx package cascade repair` ran and findings remain on the target
    /// repository. The audit outcome, not a failure of the repair — carries
    /// the target `<registry>/<repository>`.
    CascadeUnrepaired(String),
    /// A `pylock`-sourced mirror spec could not be resolved into plan
    /// entries: no locked package matches the spec's app name, an invalid
    /// platform/variant mapping, or `ocx_python::select_wheels` found no
    /// compatible wheel. The underlying cause is malformed spec/lock content,
    /// not a transient resource — same exit class as `SpecInvalid`. Covers
    /// W2.2's single `select_wheels` call site (the plan phase); the fuller
    /// `ocx_python` error-type wiring across all `resolve_assets` call sites
    /// (`LockError`/`SelectError`/`CollisionError`/`ComposeError`) is a
    /// separate follow-up.
    PylockError(String),
    /// A `source.type: pypi` discovery failure classified as malformed
    /// input: the PyPI JSON API returned 404 (package name not found on this
    /// index). Same exit class as `PylockError`/`SpecInvalid` — a genuinely
    /// unreachable index (connection refused, timeout, 5xx, malformed JSON
    /// body) stays `SourceError` (69). See [`pypi::classify_error`].
    PypiError(String),
    /// A `source.type: cargo` refusal of malformed or unsafe index data (an
    /// unparseable line, a duplicate `vers`, a bad `dl`, an oversized or
    /// missing `.crate`). "Absent or malformed" is data: exit 65, as
    /// `PypiError`. An unreachable host stays `SourceError` (69).
    CargoError(String),
    /// A build host lacks something the mirror itself requires (`rustup` or
    /// `cargo-cyclonedx` not on `PATH`, a bad work directory). A host
    /// configuration error a retry cannot fix: exit 78.
    BuildEnvironment(String),

    // ── `registry sync` variants ────────────────────────────────────────────
    /// A write into the served index tree under `output:` failed — a root
    /// document, `c/index.json`, `config.json`, or a dispatch object.
    ///
    /// Not structurally forced: every existing variant carries a freeform
    /// `String`. It earns its own identity because the output tree is a
    /// distinct failure surface with a distinct remedy (fix the filesystem,
    /// re-run), and reusing `TemplateError` — which shares the exit code —
    /// would make the message lie about what failed.
    IndexWriteError(String),
    /// A source index declared a `config.json` `format_version` above the one
    /// `ocx_index` supports; carries the version the source declared.
    ///
    /// Its own variant because the outcome is not transient: a source on a
    /// newer format stays on it, so classifying this as `SourceError` (69)
    /// would make CI retry forever on something retry can never fix. The run
    /// writes nothing.
    IndexFormatUnsupported(u64),

    // ── Signing variants ───────────────────────────────────────────────────
    /// An `ocx package push --sign` or `ocx package sign` child failed.
    ///
    /// Carries the child's own exit code rather than a message so
    /// [`Self::kind_exit_code`] can hand it straight back (C-056): the sign
    /// taxonomy is `ocx`'s, and collapsing 75 (transient, retryable) onto 82
    /// (unsupported by the registry, forge or build) would tell an operator to
    /// fix the wrong thing.
    /// `target` names the reference — never a secret, which by construction
    /// never reaches an argv word or a message.
    SignFailed { target: String, code: i32 },
    /// A `sign:` ref names material that cannot be reached: an unset
    /// environment variable, or a file that is missing, unreadable, oversized
    /// or not UTF-8.
    ///
    /// `field` is the dotted spec field (`sign.key.passphrase`) and `source`
    /// the variable name or path — never the value (C-054), which is why this
    /// is a struct variant rather than a formatted `String`.
    SignMaterialMissing { field: String, source: String },

    // ── `dist sync` variants ────────────────────────────────────────────────
    /// The upstream `dist.json` declared a `schema` this binary cannot
    /// re-emit; carries the version the manifest declared.
    ///
    /// Its own variant for the same reason as
    /// [`Self::IndexFormatUnsupported`]: the outcome is not transient, so
    /// classifying it as `SourceError` (69) would have CI retry forever on
    /// something retry can never fix. A newer schema may reorder or re-nest
    /// what the jq-free installers parse positionally, so the run writes
    /// nothing rather than guessing.
    DistSchemaUnsupported(u64),

    // ── Signed, verbatim and re-signed mirroring ──
    //
    // Each carries the message an operator reads and nothing else; its stable
    // machine name is [`MirrorError::slug`]. Load-time spec rejections stay
    // `SpecInvalid`: these are run-time outcomes decided against upstream or
    // served state.
    /// A source filtered by `include`/`exclude` against a signed upstream index, with neither `index_sign` nor `unsigned_index: true`: the mirror would serve a rewrite the upstream signature cannot cover.
    NamedBreak(String),
    /// A source with a new rewrite key (`tags`, `platforms`, `resign`) and neither `index_sign` nor `unsigned_index: true`.
    IndexSettingRequired(String),
    /// The served tree holds a signed index and this run would publish it unsigned, or serve an unsigned verbatim copy over it.
    IndexDowngrade(String),
    /// `index_copy: verbatim` against an upstream the check did not verify and did not find unsigned.
    VerbatimUnverifiable(String),
    /// `resign:` against a source whose upstream index is not `Verified` under `enforce`: the publishers it would re-sign under are unauthenticated.
    ResignUnverified(String),
    /// After re-signing, the new signature does not verify against `resign.publisher`.
    ResignPublisherMismatch(String),
    /// The destination subject already holds so many signature-type referrers that the mirror's signature would fall outside ocx's 8-candidate verify window; clean the destination.
    ResignDestinationCrowded(String),
    /// An upstream image index over the manifest ceiling, or with more child manifests than re-signing verifies.
    ResignUpstreamTooLarge(String),
    /// Re-signing would send a registry credential to a host that is neither the source's `registry:` nor in its `trusted_hosts`.
    ResignCredentialRefused(String),
    /// Re-signing could not file a signature or attestation on the destination; `code` is the `ocx` child's own exit code, kept as [`Self::SignFailed`] keeps it. A package's failure, where `SignFailed` has no slug and ends the run.
    ResignSignFailed { target: String, code: i32 },
    /// An SBOM document is not valid CycloneDX or SPDX JSON.
    SbomInvalid(String),
    /// An SBOM document is over its size cap.
    SbomTooLarge(String),
    /// A fetched SBOM does not match its declared digest.
    SbomDigestMismatch(String),
    /// More than one SBOM candidate matches where exactly one is required.
    SbomAmbiguous(String),
    /// An `sbom.command` child failed, timed out or produced no usable file.
    SbomCommandFailed(String),
    /// An SPDX SBOM was asked to take OCX dependencies, which only a CycloneDX document can merge.
    SbomSpdxHasOcxDependencies(String),
    /// The upstream index signature is present and does not verify: bad bytes, wrong predicate or registry, malformed `expires`.
    UpstreamIndexInvalid(String),
    /// The upstream index's verified `expires` is lower than the recorded high-water mark.
    UpstreamIndexRolledBack(String),
    /// A fetched root does not match its catalog entry, or the catalog does not list it.
    RootCatalogMismatch(String),
    /// A mirror-signed source's served tree is not the one this mirror last published, so it is not signed again.
    ServedIndexUnrecognized(String),
    /// The upstream index signature could not be fetched for a reason other than 404.
    UpstreamIndexUnreachable(String),
    /// The upstream index is signed by an identity the source's signer list does not name.
    IndexSignerNotListed(String),
    /// An upstream package signature or attestation is not by a listed publisher.
    PackageSignerNotListed(String),
    /// `resign:` against an upstream root that declares no `publishers`, or a source with no signer list to verify under.
    NoUpstreamPublishers(String),
    /// The upstream index carries no signature under `index_signature: enforce`.
    UpstreamIndexSignatureAbsent(String),
    /// The upstream index signature has expired.
    UpstreamIndexExpired(String),
    /// The upstream signer list has no entry this build recognizes.
    UpstreamIndexSignersUnrecognized(String),
    /// A verbatim run did not copy every package, so the upstream index cannot be served unchanged. Aggregating class, like a failed package.
    VerbatimIncomplete(String),
    /// A `tags:` or `platforms:` subset selects no tag of a package (a near miss: the upstream offers the wanted os and architecture, differing only in `variant` or `os.features`), or no package of a source. Config class: the spec is the fix.
    SubsetSelectsNothing(String),
    /// `--repair-catalog` over a served tree that holds a signed index: regenerating the catalog would leave the signature covering bytes that no longer exist.
    RepairSignedIndex(String),
    /// `ocx index sign` over a mirror-signed source's staged index failed, timed out or could not be spawned. Aggregating class, like a failed package: the source fails and the served tree is as it was.
    IndexSignFailed(String),
    /// `--adopt-served-index` against a spec with nothing to adopt: no `index_sign`, or a verbatim source. A served tree that cannot be adopted as it is stays `ServedIndexUnrecognized`.
    AdoptServedIndexRefused(String),

    /// An `OCX_AUTH_<slug>_{USER,TOKEN}` reference (`file://`, `env://`) could
    /// not be resolved; exit code is the reference error's own classification.
    AuthReference(ocx_env::ReferenceError),
    /// The registry credential ladder (`OCX_AUTH_<slug>_*`, Docker credential
    /// store) failed; exit code is `ocx`'s own classification of the cause.
    RegistryAuth(ocx_oci::auth::AuthError),
}

impl MirrorError {
    /// Map a [`MirrorError`] variant to its [`ExitCode`].
    ///
    /// `ExecutionFailed` is intentionally fixed to `Failure (1)` because the
    /// current variant carries `Vec<String>` (stringified error messages),
    /// not a structured inner error to delegate to. Refactoring the variant
    /// to carry `anyhow::Error` is tracked as a follow-up so per-cause exit
    /// codes can be surfaced through the mirror pipeline.
    pub fn kind_exit_code(&self) -> ExitCode {
        match self {
            Self::SpecInvalid(_) => ExitCode::DataError,
            Self::SpecNotFound(_) => ExitCode::NotFound,
            Self::ExecutionFailed(_) => ExitCode::Failure,
            Self::SourceError(_) => ExitCode::Unavailable,
            Self::TargetError(_) => ExitCode::Unavailable,
            // Pipeline variants
            Self::SpecUsageError(_) => ExitCode::UsageError,
            Self::RendererDrift(_) => ExitCode::DataError,
            Self::JunitParseError(_) => ExitCode::DataError,
            Self::RunSummaryError(_) => ExitCode::DataError,
            Self::PlanError(_) => ExitCode::DataError,
            Self::TemplateError(_) => ExitCode::IoError,
            Self::WebhookUnavailable(_) => ExitCode::Unavailable,
            Self::WebhookPermissionDenied(_) => ExitCode::PermissionDenied,
            Self::CascadeUnrepaired(_) => ExitCode::DataError,
            Self::PylockError(_) => ExitCode::DataError,
            Self::PypiError(_) => ExitCode::DataError,
            Self::CargoError(_) => ExitCode::DataError,
            Self::BuildEnvironment(_) => ExitCode::ConfigError,
            // `registry sync` variants
            Self::IndexWriteError(_) => ExitCode::IoError,
            Self::IndexFormatUnsupported(_) => ExitCode::DataError,
            // Signing variants
            Self::SignFailed { code, .. } => sign_exit_code(*code),
            Self::SignMaterialMissing { .. } => ExitCode::ConfigError,
            Self::ResignSignFailed { code, .. } => sign_exit_code(*code),
            // `dist sync` variants
            Self::DistSchemaUnsupported(_) => ExitCode::DataError,
            // Signed, verbatim and re-signed mirroring
            Self::NamedBreak(_) => ExitCode::ConfigError,
            Self::IndexSettingRequired(_) => ExitCode::ConfigError,
            Self::IndexDowngrade(_) => ExitCode::ConfigError,
            Self::VerbatimUnverifiable(_) => ExitCode::ConfigError,
            Self::ResignUnverified(_) => ExitCode::ConfigError,
            Self::ResignPublisherMismatch(_) => ExitCode::ConfigError,
            Self::ResignDestinationCrowded(_) => ExitCode::ConfigError,
            Self::ResignUpstreamTooLarge(_) => ExitCode::DataError,
            Self::ResignCredentialRefused(_) => ExitCode::ConfigError,
            Self::SbomInvalid(_) => ExitCode::DataError,
            Self::SbomTooLarge(_) => ExitCode::DataError,
            Self::SbomDigestMismatch(_) => ExitCode::DataError,
            Self::SbomAmbiguous(_) => ExitCode::DataError,
            Self::SbomCommandFailed(_) => ExitCode::DataError,
            Self::SbomSpdxHasOcxDependencies(_) => ExitCode::DataError,
            Self::UpstreamIndexInvalid(_) => ExitCode::DataError,
            Self::UpstreamIndexRolledBack(_) => ExitCode::DataError,
            Self::RootCatalogMismatch(_) => ExitCode::DataError,
            Self::ServedIndexUnrecognized(_) => ExitCode::DataError,
            Self::UpstreamIndexUnreachable(_) => ExitCode::Unavailable,
            Self::IndexSignerNotListed(_) => ExitCode::PermissionDenied,
            Self::PackageSignerNotListed(_) => ExitCode::PermissionDenied,
            Self::NoUpstreamPublishers(_) => ExitCode::PermissionDenied,
            Self::UpstreamIndexSignatureAbsent(_) => ExitCode::NotFound,
            Self::UpstreamIndexExpired(_) => ExitCode::PolicyBlocked,
            Self::UpstreamIndexSignersUnrecognized(_) => ExitCode::Unsupported,
            Self::VerbatimIncomplete(_) => ExitCode::Failure,
            Self::SubsetSelectsNothing(_) => ExitCode::ConfigError,
            Self::RepairSignedIndex(_) => ExitCode::ConfigError,
            Self::AdoptServedIndexRefused(_) => ExitCode::ConfigError,
            // The message carries the child's own code; the class is the
            // generic signing failure `sign_exit_code` falls through to.
            Self::IndexSignFailed(_) => ExitCode::Failure,
            Self::AuthReference(error) => error.classify().unwrap_or(ExitCode::ConfigError),
            Self::RegistryAuth(error) => error.classify().unwrap_or(ExitCode::AuthError),
        }
    }

    /// The stable machine name of a signed, verbatim or re-signed mirroring
    /// outcome, as the `--format json` report carries it beside the exit code.
    /// `None` for every other variant: those have no slug and the report omits
    /// one.
    pub fn slug(&self) -> Option<&'static str> {
        match self {
            Self::NamedBreak(_) => Some("named_break"),
            Self::IndexSettingRequired(_) => Some("index_setting_required"),
            Self::IndexDowngrade(_) => Some("index_downgrade"),
            Self::VerbatimUnverifiable(_) => Some("verbatim_unverifiable"),
            Self::ResignUnverified(_) => Some("resign_unverified"),
            Self::ResignPublisherMismatch(_) => Some("resign_publisher_mismatch"),
            Self::ResignDestinationCrowded(_) => Some("resign_destination_crowded"),
            Self::ResignUpstreamTooLarge(_) => Some("resign_upstream_too_large"),
            Self::ResignCredentialRefused(_) => Some("resign_credential_refused"),
            Self::ResignSignFailed { .. } => Some("resign_sign_failed"),
            Self::SbomInvalid(_) => Some("sbom_invalid"),
            Self::SbomTooLarge(_) => Some("sbom_too_large"),
            Self::SbomDigestMismatch(_) => Some("sbom_digest_mismatch"),
            Self::SbomAmbiguous(_) => Some("sbom_ambiguous"),
            Self::SbomCommandFailed(_) => Some("sbom_command_failed"),
            Self::SbomSpdxHasOcxDependencies(_) => Some("sbom_spdx_ocx_dependencies"),
            Self::UpstreamIndexInvalid(_) => Some("upstream_index_invalid"),
            Self::UpstreamIndexRolledBack(_) => Some("upstream_index_rolled_back"),
            Self::RootCatalogMismatch(_) => Some("root_catalog_mismatch"),
            Self::ServedIndexUnrecognized(_) => Some("served_index_unrecognized"),
            Self::UpstreamIndexUnreachable(_) => Some("upstream_index_unreachable"),
            Self::IndexSignerNotListed(_) => Some("index_signer_not_listed"),
            Self::PackageSignerNotListed(_) => Some("package_signer_not_listed"),
            Self::NoUpstreamPublishers(_) => Some("no_upstream_publishers"),
            Self::UpstreamIndexSignatureAbsent(_) => Some("upstream_index_signature_absent"),
            Self::UpstreamIndexExpired(_) => Some("upstream_index_expired"),
            Self::UpstreamIndexSignersUnrecognized(_) => Some("upstream_index_signers_unrecognized"),
            Self::VerbatimIncomplete(_) => Some("verbatim_incomplete"),
            Self::SubsetSelectsNothing(_) => Some("subset_selects_nothing"),
            Self::RepairSignedIndex(_) => Some("repair_signed_index"),
            Self::AdoptServedIndexRefused(_) => Some("adopt_served_index_refused"),
            Self::IndexSignFailed(_) => Some("index_sign_failed"),
            Self::CargoError(_) => Some("cargo_error"),
            Self::BuildEnvironment(_) => Some("build_environment"),
            Self::SpecInvalid(_)
            | Self::SpecNotFound(_)
            | Self::ExecutionFailed(_)
            | Self::SourceError(_)
            | Self::TargetError(_)
            | Self::SpecUsageError(_)
            | Self::RendererDrift(_)
            | Self::JunitParseError(_)
            | Self::RunSummaryError(_)
            | Self::PlanError(_)
            | Self::TemplateError(_)
            | Self::WebhookUnavailable(_)
            | Self::WebhookPermissionDenied(_)
            | Self::CascadeUnrepaired(_)
            | Self::PylockError(_)
            | Self::PypiError(_)
            | Self::IndexWriteError(_)
            | Self::IndexFormatUnsupported(_)
            | Self::SignFailed { .. }
            | Self::SignMaterialMissing { .. }
            | Self::DistSchemaUnsupported(_)
            | Self::AuthReference(_)
            | Self::RegistryAuth(_) => None,
        }
    }
}

/// An `ocx` child's exit code, classified through `ocx`'s own taxonomy (C-056).
///
/// Written out rather than derived: `ExitCode` has no `TryFrom<u8>`, and a
/// blanket transmute would invent variants for the codes it deliberately leaves
/// unclaimed. Anything unrecognised — including 0, which a failing child cannot
/// have produced — falls through to `Failure`, so a newer `ocx` allocating a
/// code this binary predates degrades to 1 rather than to a wrong meaning.
pub fn sign_exit_code(code: i32) -> ExitCode {
    match code {
        c if c == ExitCode::UsageError as i32 => ExitCode::UsageError,
        c if c == ExitCode::DataError as i32 => ExitCode::DataError,
        c if c == ExitCode::Unavailable as i32 => ExitCode::Unavailable,
        c if c == ExitCode::IoError as i32 => ExitCode::IoError,
        c if c == ExitCode::TempFail as i32 => ExitCode::TempFail,
        c if c == ExitCode::PermissionDenied as i32 => ExitCode::PermissionDenied,
        c if c == ExitCode::ConfigError as i32 => ExitCode::ConfigError,
        c if c == ExitCode::NotFound as i32 => ExitCode::NotFound,
        c if c == ExitCode::AuthError as i32 => ExitCode::AuthError,
        c if c == ExitCode::PolicyBlocked as i32 => ExitCode::PolicyBlocked,
        c if c == ExitCode::Unsupported as i32 => ExitCode::Unsupported,
        _ => ExitCode::Failure,
    }
}

/// Classify the one error [`ocx_mirror_http::install_extra_roots`] can raise, under
/// `ocx`'s own C-010 codes.
///
/// A copy of `impl ClassifyExitCode for TlsError`
/// (`external/ocx/crates/ocx_cli/src/exit/ocx_config.rs`), not a call into it:
/// classification is a CLI concern upstream, so the impl lives in the `ocx`
/// *application* crate and linking it for this one call dragged the whole
/// Starlark host into this binary. The upstream impl is total — every arm
/// returns `Some` — so this reproduces it exactly on every input.
///
/// C-010: a file the operator named that this process could not use as given
/// is 74 (`Unreadable`, and `TooLarge` from a file — parity with
/// `[sigstore."<authority>"]`'s `trust_resolve.rs`); content refused from a file is
/// the file's data being wrong, 65; the same refusal from inline text (the env
/// value, `extra_ca_certs_pem`) is the configuration itself being wrong, 78.
///
/// Exhaustive with no wildcard on purpose: `TlsError` is not
/// `#[non_exhaustive]`, so an upstream variant added at the next submodule
/// bump is a compile error here rather than a silent fallthrough. A *changed
/// code* on an existing arm is what the compiler cannot catch — that is what
/// `tls_error_codes_match_ocx` below is for.
pub fn tls_exit_code(error: &TlsError) -> ExitCode {
    match error {
        TlsError::Unreadable { .. } => ExitCode::IoError,
        TlsError::TooLarge { origin, .. } if origin.is_file() => ExitCode::IoError,
        TlsError::TooLarge { .. } => ExitCode::ConfigError,
        TlsError::NotACertificate { origin, .. }
        | TlsError::Empty { origin }
        | TlsError::Malformed { origin, .. }
        | TlsError::Truncated { origin, .. } => {
            if origin.is_file() {
                ExitCode::DataError
            } else {
                ExitCode::ConfigError
            }
        }
    }
}

impl std::fmt::Display for MirrorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SpecInvalid(errors) => {
                writeln!(f, "invalid mirror spec:")?;
                for error in errors {
                    writeln!(f, "  - {error}")?;
                }
                Ok(())
            }
            Self::SpecNotFound(path) => write!(f, "mirror spec not found: {path}"),
            Self::ExecutionFailed(errors) => {
                writeln!(f, "mirror execution failed:")?;
                for error in errors {
                    writeln!(f, "  - {error}")?;
                }
                Ok(())
            }
            Self::SourceError(msg) => write!(f, "source error: {msg}"),
            Self::TargetError(msg) => write!(f, "target registry error: {msg}"),
            // Pipeline variants — lowercase, no trailing punctuation (quality-rust-errors.md)
            Self::SpecUsageError(msg) => write!(f, "mirror spec usage error: {msg}"),
            Self::RendererDrift(paths) => {
                writeln!(f, "renderer drift detected:")?;
                for path in paths {
                    writeln!(f, "  - {path}")?;
                }
                Ok(())
            }
            Self::JunitParseError(msg) => write!(f, "JUNIT parse error: {msg}"),
            Self::RunSummaryError(msg) => write!(f, "run-summary error: {msg}"),
            Self::PlanError(msg) => write!(f, "plan error: {msg}"),
            Self::TemplateError(msg) => write!(f, "template error: {msg}"),
            Self::WebhookUnavailable(msg) => write!(f, "webhook unavailable: {msg}"),
            Self::WebhookPermissionDenied(msg) => write!(f, "webhook permission denied: {msg}"),
            Self::CascadeUnrepaired(target) => write!(f, "cascade findings remain for {target}"),
            Self::PylockError(msg) => write!(f, "pylock error: {msg}"),
            Self::PypiError(msg) => write!(f, "pypi error: {msg}"),
            Self::CargoError(msg) => write!(f, "cargo error: {msg}"),
            Self::BuildEnvironment(msg) => write!(f, "build environment error: {msg}"),
            // `registry sync` variants
            Self::IndexWriteError(msg) => write!(f, "index write error: {msg}"),
            Self::IndexFormatUnsupported(version) => {
                write!(f, "unsupported source index format_version: {version}")
            }
            // Signing variants
            Self::SignFailed { target, code } => write!(f, "signing {target} failed with exit code {code}"),
            Self::SignMaterialMissing { field, source } => {
                write!(f, "signing material for {field} is unreachable: {source}")
            }
            // `dist sync` variants
            Self::DistSchemaUnsupported(schema) => {
                write!(f, "unsupported dist.json schema: {schema}")
            }
            // Signed, verbatim and re-signed mirroring
            Self::NamedBreak(msg) => write!(f, "registry sync: {msg}"),
            Self::IndexSettingRequired(msg) => write!(f, "registry sync: {msg}"),
            Self::IndexDowngrade(msg) => write!(f, "registry sync: {msg}"),
            Self::VerbatimUnverifiable(msg) => write!(f, "registry sync: {msg}"),
            Self::ResignUnverified(msg) => write!(f, "registry sync: {msg}"),
            Self::ResignPublisherMismatch(msg) => write!(f, "re-signing: {msg}"),
            Self::ResignDestinationCrowded(msg) => write!(f, "re-signing: {msg}"),
            Self::ResignUpstreamTooLarge(msg) => write!(f, "re-signing: {msg}"),
            Self::ResignCredentialRefused(msg) => write!(f, "re-signing: {msg}"),
            Self::ResignSignFailed { target, code } => {
                write!(f, "re-signing: signing {target} failed with exit code {code}")
            }
            Self::SbomInvalid(msg) => write!(f, "SBOM: {msg}"),
            Self::SbomTooLarge(msg) => write!(f, "SBOM: {msg}"),
            Self::SbomDigestMismatch(msg) => write!(f, "SBOM: {msg}"),
            Self::SbomAmbiguous(msg) => write!(f, "SBOM: {msg}"),
            Self::SbomCommandFailed(msg) => write!(f, "SBOM: {msg}"),
            Self::SbomSpdxHasOcxDependencies(msg) => write!(f, "SBOM: {msg}"),
            Self::UpstreamIndexInvalid(msg) => write!(f, "upstream index: {msg}"),
            Self::UpstreamIndexRolledBack(msg) => write!(f, "upstream index: {msg}"),
            Self::RootCatalogMismatch(msg) => write!(f, "upstream index: {msg}"),
            Self::ServedIndexUnrecognized(msg) => write!(f, "registry sync: {msg}"),
            Self::UpstreamIndexUnreachable(msg) => write!(f, "upstream index: {msg}"),
            Self::IndexSignerNotListed(msg) => write!(f, "upstream index: {msg}"),
            Self::PackageSignerNotListed(msg) => write!(f, "re-signing: {msg}"),
            Self::NoUpstreamPublishers(msg) => write!(f, "re-signing: {msg}"),
            Self::UpstreamIndexSignatureAbsent(msg) => write!(f, "upstream index: {msg}"),
            Self::UpstreamIndexExpired(msg) => write!(f, "upstream index: {msg}"),
            Self::UpstreamIndexSignersUnrecognized(msg) => write!(f, "upstream index: {msg}"),
            Self::VerbatimIncomplete(msg) => write!(f, "registry sync: {msg}"),
            Self::SubsetSelectsNothing(msg) => write!(f, "registry sync: {msg}"),
            Self::RepairSignedIndex(msg) => write!(f, "registry sync: {msg}"),
            Self::AdoptServedIndexRefused(msg) => write!(f, "registry sync: {msg}"),
            Self::IndexSignFailed(msg) => write!(f, "index signing: {msg}"),
            Self::AuthReference(error) => write!(f, "{error}"),
            Self::RegistryAuth(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for MirrorError {}

// ── Local errors of the extracted crates (adr_bazel_crate_split.md § C3, E2) ──
//
// Each maps back to the variant the code constructed before the split, with
// the same inner message, so `Display` and the exit code are unchanged.

impl From<ocx_mirror_http::HttpError> for MirrorError {
    fn from(error: ocx_mirror_http::HttpError) -> Self {
        use ocx_mirror_http::HttpError;
        match error {
            HttpError::ClientBuild(message) => Self::ExecutionFailed(vec![message]),
            HttpError::Source(message) | HttpError::TooLarge(message) => Self::SourceError(message),
        }
    }
}

impl From<ocx_oci::auth::AuthError> for MirrorError {
    fn from(error: ocx_oci::auth::AuthError) -> Self {
        Self::RegistryAuth(error)
    }
}

impl From<ocx_mirror_http::auth::AuthError> for MirrorError {
    fn from(error: ocx_mirror_http::auth::AuthError) -> Self {
        match error {
            ocx_mirror_http::auth::AuthError::Usage(message) => Self::SpecUsageError(message),
            ocx_mirror_http::auth::AuthError::Reference(error) => Self::AuthReference(error),
        }
    }
}

impl From<ocx_mirror_source::github_release::GithubClientError> for MirrorError {
    fn from(error: ocx_mirror_source::github_release::GithubClientError) -> Self {
        match error {
            ocx_mirror_source::github_release::GithubClientError::ClientBuild(message) => {
                Self::ExecutionFailed(vec![message])
            }
        }
    }
}

impl From<ocx_mirror_report::junit::JunitError> for MirrorError {
    fn from(error: ocx_mirror_report::junit::JunitError) -> Self {
        match error {
            ocx_mirror_report::junit::JunitError::Parse(message) => Self::JunitParseError(message),
        }
    }
}

impl From<ocx_mirror_report::discord::WebhookError> for MirrorError {
    fn from(error: ocx_mirror_report::discord::WebhookError) -> Self {
        use ocx_mirror_report::discord::WebhookError;
        match error {
            WebhookError::Unavailable(message) => Self::WebhookUnavailable(message),
            WebhookError::PermissionDenied(message) => Self::WebhookPermissionDenied(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_mirroring_variants_map_to_their_exit_classes() {
        // One row per signed-mirroring variant,
        // so a variant moved to another class turns this red.
        let table: Vec<(MirrorError, ExitCode, &str)> = vec![
            (
                MirrorError::NamedBreak("x".into()),
                ExitCode::ConfigError,
                "named_break",
            ),
            (
                MirrorError::IndexSettingRequired("x".into()),
                ExitCode::ConfigError,
                "index_setting_required",
            ),
            (
                MirrorError::IndexDowngrade("x".into()),
                ExitCode::ConfigError,
                "index_downgrade",
            ),
            (
                MirrorError::VerbatimUnverifiable("x".into()),
                ExitCode::ConfigError,
                "verbatim_unverifiable",
            ),
            (
                MirrorError::ResignUnverified("x".into()),
                ExitCode::ConfigError,
                "resign_unverified",
            ),
            (
                MirrorError::ResignPublisherMismatch("x".into()),
                ExitCode::ConfigError,
                "resign_publisher_mismatch",
            ),
            (
                MirrorError::ResignDestinationCrowded("x".into()),
                ExitCode::ConfigError,
                "resign_destination_crowded",
            ),
            (
                MirrorError::ResignUpstreamTooLarge("x".into()),
                ExitCode::DataError,
                "resign_upstream_too_large",
            ),
            (
                MirrorError::ResignCredentialRefused("x".into()),
                ExitCode::ConfigError,
                "resign_credential_refused",
            ),
            (
                MirrorError::ResignSignFailed {
                    target: "x".into(),
                    code: 75,
                },
                ExitCode::TempFail,
                "resign_sign_failed",
            ),
            (
                MirrorError::SbomInvalid("x".into()),
                ExitCode::DataError,
                "sbom_invalid",
            ),
            (
                MirrorError::SbomTooLarge("x".into()),
                ExitCode::DataError,
                "sbom_too_large",
            ),
            (
                MirrorError::SbomDigestMismatch("x".into()),
                ExitCode::DataError,
                "sbom_digest_mismatch",
            ),
            (
                MirrorError::SbomAmbiguous("x".into()),
                ExitCode::DataError,
                "sbom_ambiguous",
            ),
            (
                MirrorError::SbomCommandFailed("x".into()),
                ExitCode::DataError,
                "sbom_command_failed",
            ),
            (
                MirrorError::SbomSpdxHasOcxDependencies("x".into()),
                ExitCode::DataError,
                "sbom_spdx_ocx_dependencies",
            ),
            (
                MirrorError::UpstreamIndexInvalid("x".into()),
                ExitCode::DataError,
                "upstream_index_invalid",
            ),
            (
                MirrorError::UpstreamIndexRolledBack("x".into()),
                ExitCode::DataError,
                "upstream_index_rolled_back",
            ),
            (
                MirrorError::RootCatalogMismatch("x".into()),
                ExitCode::DataError,
                "root_catalog_mismatch",
            ),
            (
                MirrorError::ServedIndexUnrecognized("x".into()),
                ExitCode::DataError,
                "served_index_unrecognized",
            ),
            (
                MirrorError::UpstreamIndexUnreachable("x".into()),
                ExitCode::Unavailable,
                "upstream_index_unreachable",
            ),
            (
                MirrorError::IndexSignerNotListed("x".into()),
                ExitCode::PermissionDenied,
                "index_signer_not_listed",
            ),
            (
                MirrorError::PackageSignerNotListed("x".into()),
                ExitCode::PermissionDenied,
                "package_signer_not_listed",
            ),
            (
                MirrorError::NoUpstreamPublishers("x".into()),
                ExitCode::PermissionDenied,
                "no_upstream_publishers",
            ),
            (
                MirrorError::UpstreamIndexSignatureAbsent("x".into()),
                ExitCode::NotFound,
                "upstream_index_signature_absent",
            ),
            (
                MirrorError::UpstreamIndexExpired("x".into()),
                ExitCode::PolicyBlocked,
                "upstream_index_expired",
            ),
            (
                MirrorError::UpstreamIndexSignersUnrecognized("x".into()),
                ExitCode::Unsupported,
                "upstream_index_signers_unrecognized",
            ),
            (
                MirrorError::VerbatimIncomplete("x".into()),
                ExitCode::Failure,
                "verbatim_incomplete",
            ),
            (
                MirrorError::SubsetSelectsNothing("x".into()),
                ExitCode::ConfigError,
                "subset_selects_nothing",
            ),
            (
                MirrorError::RepairSignedIndex("x".into()),
                ExitCode::ConfigError,
                "repair_signed_index",
            ),
            (
                MirrorError::IndexSignFailed("x".into()),
                ExitCode::Failure,
                "index_sign_failed",
            ),
            (
                MirrorError::AdoptServedIndexRefused("x".into()),
                ExitCode::ConfigError,
                "adopt_served_index_refused",
            ),
        ];
        for (error, code, slug) in table {
            assert_eq!(error.kind_exit_code(), code, "{slug}");
            assert_eq!(error.slug(), Some(slug));
        }
    }

    #[test]
    fn signed_mirroring_exit_codes_are_the_numbers_the_plan_names() {
        // The numeric classes of the taxonomy table, independent of the enum names.
        assert_eq!(MirrorError::NamedBreak(String::new()).kind_exit_code() as u8, 78);
        assert_eq!(
            MirrorError::UpstreamIndexInvalid(String::new()).kind_exit_code() as u8,
            65
        );
        assert_eq!(
            MirrorError::UpstreamIndexUnreachable(String::new()).kind_exit_code() as u8,
            69
        );
        assert_eq!(
            MirrorError::IndexSignerNotListed(String::new()).kind_exit_code() as u8,
            77
        );
        assert_eq!(
            MirrorError::UpstreamIndexSignatureAbsent(String::new()).kind_exit_code() as u8,
            79
        );
        assert_eq!(
            MirrorError::UpstreamIndexExpired(String::new()).kind_exit_code() as u8,
            81
        );
        assert_eq!(
            MirrorError::UpstreamIndexSignersUnrecognized(String::new()).kind_exit_code() as u8,
            82
        );
        assert_eq!(MirrorError::VerbatimIncomplete(String::new()).kind_exit_code() as u8, 1);
        assert_eq!(
            MirrorError::SubsetSelectsNothing(String::new()).kind_exit_code() as u8,
            78
        );
        assert_eq!(MirrorError::RepairSignedIndex(String::new()).kind_exit_code() as u8, 78);
        assert_eq!(
            MirrorError::AdoptServedIndexRefused(String::new()).kind_exit_code() as u8,
            78
        );
    }

    #[test]
    fn the_new_slugs_are_unique_and_older_variants_have_none() {
        let slugs = [
            MirrorError::NamedBreak(String::new()).slug(),
            MirrorError::IndexSettingRequired(String::new()).slug(),
            MirrorError::IndexDowngrade(String::new()).slug(),
            MirrorError::VerbatimUnverifiable(String::new()).slug(),
            MirrorError::ResignUnverified(String::new()).slug(),
            MirrorError::ResignPublisherMismatch(String::new()).slug(),
            MirrorError::ResignDestinationCrowded(String::new()).slug(),
            MirrorError::ResignUpstreamTooLarge(String::new()).slug(),
            MirrorError::ResignCredentialRefused(String::new()).slug(),
            MirrorError::ResignSignFailed {
                target: String::new(),
                code: 1,
            }
            .slug(),
            MirrorError::SbomInvalid(String::new()).slug(),
            MirrorError::SbomTooLarge(String::new()).slug(),
            MirrorError::SbomDigestMismatch(String::new()).slug(),
            MirrorError::SbomAmbiguous(String::new()).slug(),
            MirrorError::SbomCommandFailed(String::new()).slug(),
            MirrorError::SbomSpdxHasOcxDependencies(String::new()).slug(),
            MirrorError::UpstreamIndexInvalid(String::new()).slug(),
            MirrorError::UpstreamIndexRolledBack(String::new()).slug(),
            MirrorError::RootCatalogMismatch(String::new()).slug(),
            MirrorError::ServedIndexUnrecognized(String::new()).slug(),
            MirrorError::UpstreamIndexUnreachable(String::new()).slug(),
            MirrorError::IndexSignerNotListed(String::new()).slug(),
            MirrorError::PackageSignerNotListed(String::new()).slug(),
            MirrorError::NoUpstreamPublishers(String::new()).slug(),
            MirrorError::UpstreamIndexSignatureAbsent(String::new()).slug(),
            MirrorError::UpstreamIndexExpired(String::new()).slug(),
            MirrorError::UpstreamIndexSignersUnrecognized(String::new()).slug(),
            MirrorError::VerbatimIncomplete(String::new()).slug(),
            MirrorError::RepairSignedIndex(String::new()).slug(),
            MirrorError::SubsetSelectsNothing(String::new()).slug(),
            MirrorError::IndexSignFailed(String::new()).slug(),
            MirrorError::AdoptServedIndexRefused(String::new()).slug(),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for slug in slugs {
            let slug = slug.expect("every signed-mirroring variant has a slug");
            assert!(seen.insert(slug), "duplicate slug {slug}");
        }
        assert_eq!(MirrorError::SourceError(String::new()).slug(), None);
        assert_eq!(MirrorError::SpecInvalid(vec![]).slug(), None);
    }

    #[test]
    fn a_signed_mirroring_message_names_its_area() {
        let error = MirrorError::NamedBreak("source 'a' serves a signed index".into());
        assert_eq!(error.to_string(), "registry sync: source 'a' serves a signed index");
    }

    #[test]
    fn spec_invalid_maps_to_data_error() {
        // Plan taxonomy: SpecInvalid → DataError (65) — spec content is malformed input.
        let err = MirrorError::SpecInvalid(vec!["invalid field 'foo'".into()]);
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    #[test]
    fn spec_not_found_maps_to_not_found() {
        // Plan taxonomy: SpecNotFound → NotFound (79) — spec file absent from disk.
        let err = MirrorError::SpecNotFound("mirror-cmake.yml".into());
        assert_eq!(err.kind_exit_code(), ExitCode::NotFound);
    }

    #[test]
    fn execution_failed_maps_to_failure() {
        // Plan taxonomy: ExecutionFailed → Failure (1).
        // Divergence from per-cause classification: the variant carries Vec<String>
        // (stringified error messages), not a structured inner error to delegate to.
        // Refactoring the variant to carry structured errors is a follow-up.
        let err = MirrorError::ExecutionFailed(vec!["download failed for cmake 3.28".into()]);
        assert_eq!(err.kind_exit_code(), ExitCode::Failure);
    }

    #[test]
    fn source_error_maps_to_unavailable() {
        // Plan taxonomy: SourceError → Unavailable (69) — upstream source unreachable.
        let err = MirrorError::SourceError("GitHub API returned 503".into());
        assert_eq!(err.kind_exit_code(), ExitCode::Unavailable);
    }

    #[test]
    fn plan_error_maps_to_data_error() {
        // Issue #160: PlanError → DataError (65) — plan.json input is malformed
        // or lacks resolved assets; same class as RunSummaryError.
        let err = MirrorError::PlanError("version '1.2.3' not present in plan".into());
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    #[test]
    fn cascade_unrepaired_maps_to_data_error() {
        // 65 is `ocx package cascade repair`'s own "findings remain" code, and
        // this variant exists to carry it through unchanged — a dispatch that
        // reported a broken cascade must not read as the tool failing (1).
        let err = MirrorError::CascadeUnrepaired("ghcr.io/ocx-sh/cmake".into());
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    #[test]
    fn pylock_error_maps_to_data_error() {
        // W2.2: select_wheels failures (no compatible wheel) surface via
        // PylockError → DataError (65) — malformed lock/spec content, not a
        // transient resource.
        let err = MirrorError::PylockError("no compatible wheel for 'numpy' on linux/amd64".into());
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    #[test]
    fn pypi_error_maps_to_data_error() {
        // plan_python_mirror_v2 W1.A1: a 404 from the PyPI JSON API (unknown
        // package name) is malformed input, not a transient resource — same
        // exit class as PylockError.
        let err = MirrorError::PypiError("package 'nonexistent' not found (404)".into());
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    #[test]
    fn index_write_error_maps_to_io_error() {
        // C-041: a failed write into the served `output:` tree is an I/O
        // failure (74), not a data one — the bytes were fine, the filesystem
        // refused them. It does not reuse `TemplateError` (also 74) because
        // the two name different remedies to the operator.
        let err = MirrorError::IndexWriteError("failed to write ./public/ocx.sh/c/index.json".into());
        assert_eq!(err.kind_exit_code(), ExitCode::IoError);
    }

    #[test]
    fn index_format_unsupported_maps_to_data_error() {
        // C-041: a source declaring a newer index format is malformed input
        // for this ocx (65), never `SourceError` (69) — 69 reads as transient
        // and would have CI retry forever on something retry cannot fix.
        let err = MirrorError::IndexFormatUnsupported(2);
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    /// C-056: the child's own sign taxonomy is carried through unchanged.
    ///
    /// Table rather than one assertion per code, because the failure this
    /// stops is a *collapse* — every arm answering `Failure` passes any
    /// single-code test written for a code that happens to be unmapped, and
    /// the operator then reads "the tool failed" for a Rekor outage, a
    /// registry with no Referrers API, and a key backend that was never built.
    #[test]
    fn a_failed_sign_carries_the_child_exit_code() {
        let cases = [
            (82, ExitCode::Unsupported),
            (81, ExitCode::PolicyBlocked),
            (80, ExitCode::AuthError),
            (77, ExitCode::PermissionDenied),
            (78, ExitCode::ConfigError),
            (75, ExitCode::TempFail),
            (65, ExitCode::DataError),
            (64, ExitCode::UsageError),
            // 83-87 are retired for good (`ocx_exit::RETIRED`): an `ocx` that
            // still answers one is older than this build and reads as 1.
            (83, ExitCode::Failure),
            // Unrecognised — including a code a newer `ocx` may allocate —
            // degrades to 1 rather than to a wrong meaning.
            (0xFF, ExitCode::Failure),
            // 0 cannot come from a failing child; it must not read as success.
            (0, ExitCode::Failure),
        ];

        for (code, expected) in cases {
            let error = MirrorError::SignFailed {
                target: "ghcr.io/ocx-sh/shfmt:3.8.0".into(),
                code,
            };
            assert_eq!(error.kind_exit_code(), expected, "exit code {code}");
        }
    }

    /// The reference is named and nothing else is: the two secret-class values
    /// never reach this variant, so there is nothing here to redact.
    #[test]
    fn a_failed_sign_names_the_reference_and_the_code() {
        let rendered = MirrorError::SignFailed {
            target: "ghcr.io/ocx-sh/shfmt:3.8.0".into(),
            code: 75,
        }
        .to_string();
        assert!(rendered.contains("ghcr.io/ocx-sh/shfmt:3.8.0"), "got: {rendered}");
        assert!(rendered.contains("75"), "got: {rendered}");
    }

    /// C-054/C-055: the message names the field and the variable, and 78 sends
    /// the operator to the runner's configuration rather than to the spec's
    /// syntax (65) or to a generic failure (1).
    #[test]
    fn missing_sign_material_maps_to_config_error() {
        let error = MirrorError::SignMaterialMissing {
            field: "sign.keyless.identity_token".into(),
            source: "environment variable SIGSTORE_ID_TOKEN is not set".into(),
        };
        assert_eq!(error.kind_exit_code(), ExitCode::ConfigError);
        let rendered = error.to_string();
        assert!(rendered.contains("sign.keyless.identity_token"), "got: {rendered}");
        assert!(rendered.contains("SIGSTORE_ID_TOKEN"), "got: {rendered}");
    }

    #[test]
    fn target_error_maps_to_unavailable() {
        // Issue #157: TargetError → Unavailable (69) — target registry read
        // failed; the plan aborts instead of re-flagging published versions.
        let err = MirrorError::TargetError("registry returned 503".into());
        assert_eq!(err.kind_exit_code(), ExitCode::Unavailable);
    }

    fn env_unset() -> ocx_env::ReferenceError {
        ocx_env::ReferenceError::EnvTargetUnset {
            variable: "OCX_AUTH_ref_example_TOKEN".into(),
            target: "MISSING_TARGET".into(),
        }
    }

    /// An `env://` target that is unset is `IoError (74)`, not the
    /// `ConfigError` fallback: the code is the reference error's own.
    #[test]
    fn auth_reference_unreadable_maps_to_io_error() {
        let err = MirrorError::AuthReference(env_unset());
        assert_eq!(err.kind_exit_code(), ExitCode::IoError);
        let rendered = err.to_string();
        assert!(rendered.contains("OCX_AUTH_ref_example_TOKEN"), "got: {rendered}");
        assert!(rendered.contains("MISSING_TARGET"), "got: {rendered}");
    }

    /// A reference the grammar refuses is `ConfigError (78)`.
    #[test]
    fn auth_reference_invalid_maps_to_config_error() {
        let inner = ocx_env::ReferenceError::EnvSelfReference {
            variable: "OCX_AUTH_ref_example_TOKEN".into(),
        };
        let err = MirrorError::AuthReference(inner.clone());
        assert_eq!(err.kind_exit_code(), ExitCode::ConfigError);
        assert_eq!(err.to_string(), inner.to_string());
    }

    fn file_too_large() -> ocx_env::ReferenceError {
        ocx_env::ReferenceError::FileTooLarge {
            variable: "OCX_AUTH_ref_example_TOKEN".into(),
            path: "/run/secrets/token".into(),
            cap: 65536,
        }
    }

    /// A file too large for a secret is `DataError (65)`: neither the
    /// `ConfigError` fallback nor `IoError`, so only delegation yields it.
    #[test]
    fn auth_reference_too_large_delegates_to_data_error() {
        let err = MirrorError::AuthReference(file_too_large());
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    /// Same through the `ocx_oci` auth ladder's `RegistryAuth` arm.
    #[test]
    fn registry_auth_reference_too_large_delegates_to_data_error() {
        let err: MirrorError = ocx_oci::auth::AuthError::Reference(file_too_large()).into();
        assert!(matches!(err, MirrorError::RegistryAuth(_)), "got: {err:?}");
        assert_eq!(err.kind_exit_code(), ExitCode::DataError);
    }

    #[test]
    fn registry_auth_maps_to_the_cause_exit_code() {
        use ocx_oci::auth::AuthError;

        let rejected = MirrorError::RegistryAuth(AuthError::LoginRejected {
            registry: "ghcr.io".into(),
        });
        assert_eq!(rejected.kind_exit_code(), ExitCode::AuthError);
        assert!(rejected.to_string().contains("ghcr.io"), "got: {rejected}");

        let invalid = MirrorError::RegistryAuth(AuthError::InvalidType("bogus".into()));
        assert_eq!(invalid.kind_exit_code(), ExitCode::ConfigError);
        assert!(invalid.to_string().contains("bogus"), "got: {invalid}");
    }

    #[test]
    fn registry_auth_reference_delegates_to_the_reference_code() {
        let err: MirrorError = ocx_oci::auth::AuthError::Reference(env_unset()).into();
        assert!(matches!(err, MirrorError::RegistryAuth(_)), "got: {err:?}");
        assert_eq!(err.kind_exit_code(), ExitCode::IoError);
    }

    #[test]
    fn http_auth_reference_converts_to_auth_reference() {
        let local = ocx_mirror_http::auth::AuthError::Reference(env_unset());
        let err: MirrorError = local.clone().into();
        assert!(matches!(err, MirrorError::AuthReference(_)), "got: {err:?}");
        assert_eq!(err.kind_exit_code(), ExitCode::IoError);
        assert_eq!(err.to_string(), local.to_string());
    }

    #[test]
    fn http_auth_usage_converts_to_spec_usage_error() {
        let err: MirrorError = ocx_mirror_http::auth::AuthError::Usage("half-configured".into()).into();
        assert!(
            matches!(&err, MirrorError::SpecUsageError(m) if m == "half-configured"),
            "got: {err:?}"
        );
        assert_eq!(err.kind_exit_code(), ExitCode::UsageError);
    }

    /// E2/E3 identity table: every local error of an extracted crate converts
    /// to the variant it replaced, renders the same bytes through it, keeps
    /// its exit code, and is a leaf (no `source()` link would change a
    /// `{err:#}` render in an `anyhow` chain).
    #[test]
    fn local_errors_convert_to_the_variant_they_replaced() {
        use ocx_mirror_http::HttpError;
        use ocx_mirror_http::auth::AuthError;
        use ocx_mirror_report::discord::WebhookError;
        use ocx_mirror_report::junit::JunitError;
        use ocx_mirror_source::github_release::GithubClientError;

        fn check<E>(local: E, expected: ExitCode, is_variant: fn(&MirrorError) -> bool)
        where
            E: std::error::Error + Clone + Into<MirrorError>,
        {
            assert!(local.source().is_none(), "{local:?} must be a leaf");
            let mirror: MirrorError = local.clone().into();
            assert!(is_variant(&mirror), "{local:?} converted to {mirror:?}");
            assert_eq!(mirror.to_string(), local.to_string(), "{local:?}");
            assert_eq!(mirror.kind_exit_code(), expected, "{local:?}");
        }

        check(
            HttpError::ClientBuild("m".into()),
            ExitCode::Failure,
            |e| matches!(e, MirrorError::ExecutionFailed(m) if m == &["m"]),
        );
        check(
            HttpError::Source("m".into()),
            ExitCode::Unavailable,
            |e| matches!(e, MirrorError::SourceError(m) if m == "m"),
        );
        check(
            HttpError::TooLarge("m".into()),
            ExitCode::Unavailable,
            |e| matches!(e, MirrorError::SourceError(m) if m == "m"),
        );
        check(
            AuthError::Usage("m".into()),
            ExitCode::UsageError,
            |e| matches!(e, MirrorError::SpecUsageError(m) if m == "m"),
        );
        check(
            GithubClientError::ClientBuild("m".into()),
            ExitCode::Failure,
            |e| matches!(e, MirrorError::ExecutionFailed(m) if m == &["m"]),
        );
        check(
            JunitError::Parse("m".into()),
            ExitCode::DataError,
            |e| matches!(e, MirrorError::JunitParseError(m) if m == "m"),
        );
        check(
            WebhookError::Unavailable("m".into()),
            ExitCode::Unavailable,
            |e| matches!(e, MirrorError::WebhookUnavailable(m) if m == "m"),
        );
        check(
            WebhookError::PermissionDenied("m".into()),
            ExitCode::PermissionDenied,
            |e| matches!(e, MirrorError::WebhookPermissionDenied(m) if m == "m"),
        );
    }

    /// The drift alarm for [`tls_exit_code`], which duplicates
    /// `impl ClassifyExitCode for TlsError` upstream.
    ///
    /// A *new* upstream variant is already a compile error (the match has no
    /// wildcard and `TlsError` is not `#[non_exhaustive]`). A *changed code*
    /// on an existing arm is not, and this table is the only thing that would
    /// notice it at the next submodule bump. Every variant is constructed, and
    /// the two whose code turns on the origin are constructed both ways.
    #[test]
    fn tls_error_codes_match_ocx() {
        use ocx_config::tls::ExtraRootsSource;

        let file = || ExtraRootsSource::EnvPath("/etc/ocx/ca.pem".into());
        let inline = || ExtraRootsSource::Env;

        let cases: Vec<(TlsError, ExitCode)> = vec![
            (
                TlsError::Unreadable {
                    origin: file(),
                    io: std::io::Error::from(std::io::ErrorKind::NotFound),
                },
                ExitCode::IoError,
            ),
            (
                TlsError::TooLarge {
                    origin: file(),
                    bytes: 1,
                },
                ExitCode::IoError,
            ),
            (
                TlsError::TooLarge {
                    origin: inline(),
                    bytes: 1,
                },
                ExitCode::ConfigError,
            ),
            (
                TlsError::NotACertificate {
                    origin: file(),
                    tag: "PRIVATE KEY".into(),
                },
                ExitCode::DataError,
            ),
            (
                TlsError::NotACertificate {
                    origin: inline(),
                    tag: "PRIVATE KEY".into(),
                },
                ExitCode::ConfigError,
            ),
            (TlsError::Empty { origin: file() }, ExitCode::DataError),
            (TlsError::Empty { origin: inline() }, ExitCode::ConfigError),
            (
                TlsError::Malformed {
                    origin: file(),
                    index: Some(0),
                },
                ExitCode::DataError,
            ),
            (
                TlsError::Malformed {
                    origin: inline(),
                    index: None,
                },
                ExitCode::ConfigError,
            ),
            (
                TlsError::Truncated {
                    origin: file(),
                    index: 0,
                },
                ExitCode::DataError,
            ),
            (
                TlsError::Truncated {
                    origin: inline(),
                    index: 0,
                },
                ExitCode::ConfigError,
            ),
        ];

        for (error, expected) in cases {
            assert_eq!(tls_exit_code(&error), expected, "{error:?}");
        }
    }
}

#[cfg(test)]
mod cargo_variant_tests {
    use super::*;

    #[test]
    fn cargo_error_is_65_and_build_environment_is_78() {
        assert_eq!(
            MirrorError::CargoError("x".into()).kind_exit_code(),
            ExitCode::DataError
        );
        assert_eq!(
            MirrorError::BuildEnvironment("x".into()).kind_exit_code(),
            ExitCode::ConfigError
        );
        assert_eq!(MirrorError::CargoError("x".into()).slug(), Some("cargo_error"));
        assert_eq!(
            MirrorError::BuildEnvironment("x".into()).slug(),
            Some("build_environment")
        );
    }
}
