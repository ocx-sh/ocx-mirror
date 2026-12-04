// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Attaching an SBOM at push.
//!
//! [`prepare_sbom`] produces and validates the document of one (version,
//! platform); a spec without `sbom:` answers "nothing" before touching a file
//! or the network, so it pushes and signs exactly what it did before. How the
//! document is then attested depends on the push leg (see [`attest_prepared`]
//! and [`crate::ocx_cli::push::append_sbom_args`]). The backfill entry point lives in
//! [`super::backfill`].

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ocx_mirror_error::MirrorError;
use ocx_mirror_source::url_index::SbomRef;
use ocx_mirror_spec::SbomConfig;
use ocx_oci::Platform;
use ocx_package::metadata::Metadata;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt as _;

pub use ocx_mirror_report::run_summary::SbomSource;

use super::command::sbom_relative_path;
use super::dependencies::{OcxDependency, merge_dependencies};
use super::minimal::{MinimalAsset, MinimalInput, MinimalWheel, generate_minimal};
use super::upstream::{MAX_SBOM_BYTES, fetch_upstream, validate_document};
use super::{SbomDocument, SbomFormat};
use crate::ocx_cli::attest::{PredicateKind, attest_args};
use crate::ocx_cli::sign::{ResolvedSign, ocx_child_env};
use crate::ocx_cli::{failure_detail, forward_ocx_env, resolve_ocx_binary};

/// What one (version, platform) push hands the attach step.
///
/// Everything the three SBOM sources and the dependency merge read is a field
/// here, so a call site never changes when a source is filled in. A call site
/// that does not know a field passes `None` or an empty list.
pub struct AttachRequest<'a> {
    /// The spec's `sbom:` block; `None` means attach nothing.
    pub config: Option<&'a SbomConfig>,
    /// The `sign:` signer every SBOM is attested with.
    pub sign: Option<&'a ResolvedSign>,
    /// Registry-qualified reference just pushed, `registry/repository:tag`.
    pub target_ref: &'a str,
    pub version: &'a str,
    /// Platform in canonical grammar.
    pub platform: &'a str,
    /// The `--sbom-dir` root holding the `sbom` job's output, when given.
    pub sbom_dir: Option<PathBuf>,
    /// The upstream SBOM the plan resolved for this platform.
    pub sbom: Option<SbomRef>,
    /// The upstream assets this platform was built from (release-asset sources).
    pub assets: Vec<MinimalAsset>,
    /// The resolved lock's wheels (PyPI sources).
    pub wheels: Vec<MinimalWheel>,
    /// The package's OCX dependencies, merged into a CycloneDX document.
    pub dependencies: Vec<OcxDependency>,
    /// The pushed manifest digest when known (backfill), `sha256:<hex>`.
    pub manifest_digest: Option<&'a str>,
    /// `metadata.timestamp` of a generated document: the build timestamp the
    /// push records. `None` stamps the current time.
    pub build_timestamp: Option<String>,
    /// The CycloneDX document a build leg left beside its bundle, already read
    /// under the size cap and checked against the leg's recorded digest. Used
    /// when no upstream document exists; it takes the place of the `--sbom-dir`
    /// file, and is validated and stamped the same way.
    pub leg_document: Option<Vec<u8>>,
}

impl<'a> AttachRequest<'a> {
    /// A request carrying only the identity of the push; every optional input
    /// is absent.
    pub fn new(
        config: Option<&'a SbomConfig>,
        sign: Option<&'a ResolvedSign>,
        target_ref: &'a str,
        version: &'a str,
        platform: &'a str,
    ) -> Self {
        Self {
            config,
            sign,
            target_ref,
            version,
            platform,
            sbom_dir: None,
            sbom: None,
            assets: Vec::new(),
            wheels: Vec::new(),
            dependencies: Vec::new(),
            manifest_digest: None,
            build_timestamp: None,
            leg_document: None,
        }
    }
}

/// Which candidate documents exist for one (version, platform).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Available {
    pub upstream: bool,
    pub command: bool,
}

/// The selection order: upstream, then the `--sbom-dir` file the command
/// wrote, then the minimal generator.
pub fn select_source(available: Available) -> SbomSource {
    if available.upstream {
        SbomSource::Upstream
    } else if available.command {
        SbomSource::Command
    } else {
        SbomSource::Generated
    }
}

/// The pinned OCX dependencies of a package, as the SBOM names them. A
/// published [`Metadata`] pins every dependency by digest.
pub fn dependencies_of(metadata: &Metadata) -> Vec<OcxDependency> {
    metadata
        .dependencies()
        .iter()
        .map(|dependency| OcxDependency {
            repository: format!(
                "{}/{}",
                dependency.identifier.registry(),
                dependency.identifier.repository()
            ),
            digest: dependency.identifier.digest().to_string(),
        })
        .collect()
}

/// The dependencies of the compiled metadata file at `path` (the sidecar beside
/// a bundle, or an env package's `metadata.json`).
///
/// # Errors
///
/// [`MirrorError::ExecutionFailed`] when the file cannot be read or parsed:
/// the push would fail on the same file, so an SBOM must not silently omit
/// the dependencies.
pub async fn dependencies_from_file(path: &Path) -> Result<Vec<OcxDependency>, MirrorError> {
    let unusable =
        |reason: String| MirrorError::ExecutionFailed(vec![format!("sbom: metadata {}: {reason}", path.display())]);
    let json = tokio::fs::read_to_string(path)
        .await
        .map_err(|error| unusable(error.to_string()))?;
    let metadata: Metadata = serde_json::from_str(&json).map_err(|error| unusable(error.to_string()))?;
    Ok(dependencies_of(&metadata))
}

/// Cap on the asset-hash file: one hex digest in a small JSON object.
const ASSET_SHA256_FILE_CAP: usize = 4096;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetSha256File {
    sha256: String,
}

/// The file beside a bundle holding the sha256 of the asset it was built from:
/// `bundle-V-slug.tar.xz` becomes `bundle-V-slug.asset-sha256.json`. A file of
/// its own, so the compiled `metadata.json` stays exactly what `ocx package
/// create` wrote.
pub fn asset_sha256_path(bundle_path: &Path) -> PathBuf {
    let name = bundle_path.file_name().and_then(|n| n.to_str()).unwrap_or("bundle");
    let stem = name.strip_suffix(".tar.xz").unwrap_or(name);
    bundle_path.with_file_name(format!("{stem}.asset-sha256.json"))
}

/// Record the downloaded asset's sha256 beside the bundle.
///
/// # Errors
///
/// [`MirrorError::ExecutionFailed`] when the file cannot be written.
pub async fn record_asset_sha256(bundle_path: &Path, sha256: &str) -> Result<(), MirrorError> {
    let path = asset_sha256_path(bundle_path);
    let bytes = serde_json::to_vec(&AssetSha256File {
        sha256: sha256.to_string(),
    })
    .map_err(|error| MirrorError::ExecutionFailed(vec![format!("{}: {error}", path.display())]))?;
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|error| MirrorError::ExecutionFailed(vec![format!("{}: {error}", path.display())]))
}

/// The sha256 `prepare` recorded beside the bundle, read as untrusted input:
/// never a link or a non-regular file, capped while reading, exactly one field
/// holding a 64-digit hex string. `None` when no file exists (a bundle from an
/// older prepare).
///
/// # Errors
///
/// [`MirrorError::SbomInvalid`] for a file that exists and breaks any of those.
pub async fn read_asset_sha256(bundle_path: &Path) -> Result<Option<String>, MirrorError> {
    let path = asset_sha256_path(bundle_path);
    let invalid = |reason: String| MirrorError::SbomInvalid(format!("asset hash file {}: {reason}", path.display()));
    let before = match tokio::fs::symlink_metadata(&path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(invalid(error.to_string())),
    };
    if !before.is_file() {
        return Err(invalid("not a regular file (a link or a directory)".into()));
    }
    let opened = {
        let target = path.clone();
        tokio::task::spawn_blocking(move || ocx_util::fs::open_regular(&target))
            .await
            .map_err(|error| invalid(error.to_string()))?
    };
    let Some((file, _)) = opened.map_err(|error| invalid(error.to_string()))? else {
        return Err(invalid("not a regular file (a link or a directory)".into()));
    };
    let mut bytes = Vec::new();
    tokio::fs::File::from_std(file)
        .take(ASSET_SHA256_FILE_CAP as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| invalid(error.to_string()))?;
    if bytes.len() > ASSET_SHA256_FILE_CAP {
        return Err(invalid(format!("larger than {ASSET_SHA256_FILE_CAP} bytes")));
    }
    let parsed: AssetSha256File = serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
    if parsed.sha256.len() != 64 || !parsed.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("sha256 is not 64 hex digits".into()));
    }
    Ok(Some(parsed.sha256))
}

/// The build timestamp the push records: the run's pinned `image.created`
/// annotation, which GitHub Actions sets.
pub fn build_timestamp_of(annotations: &BTreeMap<String, String>) -> Option<String> {
    annotations.get(ocx_oci::annotations::CREATED).cloned()
}

/// A document ready to attest, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSbom {
    pub document: SbomDocument,
    pub source: SbomSource,
}

/// Produce and validate the SBOM of one (version, platform): upstream, else
/// the `--sbom-dir` file, else minimal; OCX dependencies merged last.
/// `None` for a spec without `sbom:`.
///
/// # Errors
///
/// The `Sbom*` variants (exit 65) of the version that failed.
pub async fn prepare_sbom(request: &AttachRequest<'_>) -> Result<Option<PreparedSbom>, MirrorError> {
    // The release-asset spec carries no `trusted_hosts`, so no internal host is exempt.
    prepare_with(request, |url, sha256| async move {
        fetch_upstream(&[], &url, sha256.as_deref()).await
    })
    .await
}

async fn prepare_with<F, Fut>(request: &AttachRequest<'_>, fetch: F) -> Result<Option<PreparedSbom>, MirrorError>
where
    F: Fn(String, Option<String>) -> Fut,
    Fut: Future<Output = Result<SbomDocument, MirrorError>>,
{
    let Some(config) = request.config else {
        return Ok(None);
    };
    // The file is read only when a command was promised and nothing upstream
    // supplies the document: a spec without `sbom.command` has no `sbom` job,
    // so there is nothing in `--sbom-dir` it may trust.
    let (command_bytes, origin) = match (&request.sbom, &request.leg_document, config.command.is_some()) {
        (None, Some(bytes), _) => (Some(bytes.clone()), "written by the build"),
        (None, None, true) => (Some(read_command_document(request).await?), "written by the sbom job"),
        _ => (None, ""),
    };
    let (document, source) = match select_source(Available {
        upstream: request.sbom.is_some(),
        command: command_bytes.is_some(),
    }) {
        SbomSource::Upstream => {
            let upstream = request.sbom.as_ref().expect("selected because present");
            let document = fetch(upstream.url().to_string(), upstream.digest().map(str::to_string)).await?;
            (document, SbomSource::Upstream)
        }
        SbomSource::Command => {
            let bytes = command_bytes.expect("selected because present");
            let document = validate_document(bytes, origin)?;
            if document.format != SbomFormat::CycloneDx {
                return Err(MirrorError::SbomInvalid(format!(
                    "sbom for {} {} is not CycloneDX: the document {origin} must be CycloneDX JSON",
                    request.version, request.platform
                )));
            }
            (stamp_command_source(document)?, SbomSource::Command)
        }
        SbomSource::Generated => (generate(request)?, SbomSource::Generated),
    };
    let document = merge_dependencies(document, &request.dependencies)?;
    Ok(Some(PreparedSbom { document, source }))
}

fn generate(request: &AttachRequest<'_>) -> Result<SbomDocument, MirrorError> {
    generate_minimal(&MinimalInput {
        repository: repository_of(request.target_ref).to_string(),
        version: request.version.to_string(),
        manifest_digest: request.manifest_digest.map(str::to_string),
        build_timestamp: request
            .build_timestamp
            .clone()
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        assets: request.assets.clone(),
        wheels: request.wheels.clone(),
    })
}

/// `registry/repository` of a `registry/repository:tag` reference; a port in
/// the registry is not a tag.
fn repository_of(reference: &str) -> &str {
    let name_start = reference.rfind('/').map_or(0, |slash| slash + 1);
    match reference[name_start..].find(['@', ':']) {
        Some(end) => &reference[..name_start + end],
        None => reference,
    }
}

/// The `--sbom-dir` document of this (version, platform), read as untrusted
/// input: that one path only, never a link or a non-regular file, capped while
/// reading.
///
/// Absence is the failure: the spec promised a command, so a missing file means
/// the job contract was broken, and nothing falls through to the minimal
/// generator.
async fn read_command_document(request: &AttachRequest<'_>) -> Result<Vec<u8>, MirrorError> {
    let failed = |reason: String| {
        MirrorError::SbomCommandFailed(format!("{reason} for {} {}", request.version, request.platform))
    };
    let Some(root) = &request.sbom_dir else {
        return Err(failed(
            "the spec names sbom.command, whose output reaches this verb only through --sbom-dir, and this run has none"
                .into(),
        ));
    };
    let platform: Platform = request
        .platform
        .parse()
        .map_err(|error| failed(format!("unparseable platform ({error})")))?;
    let relative = sbom_relative_path(request.version, &platform)
        .ok_or_else(|| failed("the version cannot name a file, so the sbom job wrote no document".into()))?;
    let path = root.join(relative);
    let not_regular = || {
        MirrorError::SbomInvalid(format!(
            "sbom document {} is not a regular file (a link or a directory)",
            path.display()
        ))
    };
    let before = match tokio::fs::symlink_metadata(&path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(failed("the sbom job wrote no document".into()));
        }
        Err(error) => return Err(failed(format!("could not inspect {}: {error}", path.display()))),
    };
    if !before.is_file() {
        return Err(not_regular());
    }
    // `open_regular` follows links, so a swap between the check above and this
    // open is caught by comparing the opened file's identity with the checked one.
    let opened = {
        let target = path.clone();
        tokio::task::spawn_blocking(move || ocx_util::fs::open_regular(&target))
            .await
            .map_err(|error| failed(format!("could not read {}: {error}", path.display())))?
    };
    let Some((file, metadata)) =
        opened.map_err(|error| failed(format!("could not read {}: {error}", path.display())))?
    else {
        return Err(not_regular());
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if (metadata.dev(), metadata.ino()) != (before.dev(), before.ino()) {
            return Err(MirrorError::SbomInvalid(format!(
                "sbom document {} changed while it was opened",
                path.display()
            )));
        }
    }
    #[cfg(not(unix))]
    let _ = metadata;
    let mut bytes = Vec::new();
    tokio::fs::File::from_std(file)
        .take(MAX_SBOM_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| failed(format!("could not read {}: {error}", path.display())))?;
    if bytes.len() > MAX_SBOM_BYTES {
        return Err(MirrorError::SbomTooLarge(format!(
            "sbom too large: {} exceeds {MAX_SBOM_BYTES} bytes",
            path.display()
        )));
    }
    Ok(bytes)
}

/// Drop every `ocx-mirror:*` property a command wrote and set the one the push
/// owns: the producer never gets to say where its own document came from.
fn stamp_command_source(document: SbomDocument) -> Result<SbomDocument, MirrorError> {
    let invalid = |reason: &str| MirrorError::SbomInvalid(format!("sbom document cannot be stamped: {reason}"));
    let mut value: Value = serde_json::from_slice(&document.bytes).map_err(|error| invalid(&error.to_string()))?;
    let metadata = value
        .as_object_mut()
        .ok_or_else(|| invalid("not a JSON object"))?
        .entry("metadata")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| invalid("metadata is not an object"))?;
    let properties = metadata
        .entry("properties")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("metadata.properties is not an array"))?;
    properties.retain(|property| {
        !property
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.starts_with("ocx-mirror:"))
    });
    properties.push(json!({"name": "ocx-mirror:sbom-source", "value": "command"}));
    let bytes = serde_json::to_vec(&value).map_err(|error| invalid(&error.to_string()))?;
    Ok(SbomDocument {
        format: SbomFormat::CycloneDx,
        bytes,
    })
}

/// A prepared document and, for CycloneDX, the temp file `ocx package push
/// --sbom` reads; dropped, the file is removed.
///
/// Which attestation path a leg takes: a leg that pushes through the `ocx
/// package push` subprocess hands a CycloneDX document over with `--sbom` (ocx
/// attests before it writes any tag, so a failed attestation publishes
/// nothing) and attests SPDX after the push, because `--sbom` always uses the
/// CycloneDX predicate type.
pub struct StagedSbom {
    pub prepared: PreparedSbom,
    file: Option<tempfile::NamedTempFile>,
}

impl StagedSbom {
    /// Stage a CycloneDX document for `--sbom`; SPDX stays unstaged.
    ///
    /// # Errors
    ///
    /// [`MirrorError::ExecutionFailed`] when the file cannot be written.
    pub fn stage(prepared: PreparedSbom) -> Result<Self, MirrorError> {
        let file = match prepared.document.format {
            SbomFormat::CycloneDx => Some(stage_document(&prepared.document)?),
            SbomFormat::Spdx => None,
        };
        Ok(Self { prepared, file })
    }

    /// The file for `ocx package push --sbom`, when the push can attest it.
    pub fn push_path(&self) -> Option<&Path> {
        self.file.as_ref().map(tempfile::NamedTempFile::path)
    }

    /// After a push that did not skip: the source attested. A staged document
    /// was attested by the push itself; an SPDX one is attested now.
    ///
    /// # Errors
    ///
    /// [`MirrorError::SignFailed`] from the attest child of an SPDX document.
    pub async fn finish_after_push(self, request: &AttachRequest<'_>) -> Result<SbomSource, MirrorError> {
        if self.file.is_none() {
            attest_prepared(request, &self.prepared).await?;
        }
        Ok(self.prepared.source)
    }
}

/// Prepare and attest after the push, for the legs that cannot hand the
/// document to `ocx package push --sbom`.
///
/// # Errors
///
/// The `Sbom*` variants, or [`MirrorError::SignFailed`] from the attest child.
pub async fn attach_sbom(request: &AttachRequest<'_>) -> Result<Option<SbomSource>, MirrorError> {
    let Some(prepared) = prepare_sbom(request).await? else {
        return Ok(None);
    };
    attest_prepared(request, &prepared).await?;
    Ok(Some(prepared.source))
}

/// Bound on one `ocx package attest` child, the same backstop `sign` uses.
const ATTEST_TIMEOUT: Duration = Duration::from_secs(900);

/// Attest `prepared` against the platform manifest of `request.target_ref`
/// with `ocx package attest`, after the push.
///
/// # Errors
///
/// [`MirrorError::SbomInvalid`] without a `sign:` signer;
/// [`MirrorError::SignFailed`] carrying the child's own exit code.
pub async fn attest_prepared(request: &AttachRequest<'_>, prepared: &PreparedSbom) -> Result<(), MirrorError> {
    let sign = request.sign.ok_or_else(|| {
        MirrorError::SbomInvalid(
            "sbom: needs a sign: block, because the mirror attests every SBOM with that signer".into(),
        )
    })?;
    let file = stage_document(&prepared.document)?;
    let kind = match prepared.document.format {
        SbomFormat::CycloneDx => PredicateKind::CycloneDx,
        SbomFormat::Spdx => PredicateKind::Spdx,
    };
    let args = platform_attest_args(request.target_ref, request.platform, file.path(), kind, sign);
    let sign_failed = |code: ocx_exit::ExitCode| MirrorError::SignFailed {
        target: request.target_ref.to_string(),
        code: code as i32,
    };
    let ocx_binary = resolve_ocx_binary().map_err(|error| {
        log::warn!("[sbom] {error}");
        sign_failed(ocx_exit::ExitCode::Unavailable)
    })?;
    let mut cmd = tokio::process::Command::new(ocx_binary);
    cmd.args(&args);
    forward_ocx_env(&mut cmd);
    ocx_child_env(&mut cmd, Some(sign));
    cmd.kill_on_drop(true);
    let output = match tokio::time::timeout(ATTEST_TIMEOUT, cmd.output()).await {
        Err(_) => {
            log::warn!("[sbom] attest of {} timed out", request.target_ref);
            return Err(sign_failed(ocx_exit::ExitCode::TempFail));
        }
        Ok(Err(error)) => {
            log::warn!("[sbom] failed to spawn ocx: {error}");
            return Err(sign_failed(ocx_exit::ExitCode::Unavailable));
        }
        Ok(Ok(output)) => output,
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr); // LOSSY-OK: display
        let stdout = String::from_utf8_lossy(&output.stdout); // LOSSY-OK: display
        log::warn!(
            "[sbom] attest of {}: {}",
            request.target_ref,
            failure_detail(&stderr, &stdout)
        );
        return Err(MirrorError::SignFailed {
            target: request.target_ref.to_string(),
            code: output.status.code().unwrap_or(ocx_exit::ExitCode::Failure as i32),
        });
    }
    Ok(())
}

/// The `ocx package attest` argv for one platform manifest.
///
/// [`attest_args`] takes no platform, and a tag that resolves to an image index
/// would be attested as the index; `-p` narrows into the platform manifest, as
/// `ocx package sign -p` does for the signature. A digest target already names
/// one manifest and gets no `-p`, as `sign` does for a digest-only subject.
pub fn platform_attest_args(
    target: &str,
    platform: &str,
    predicate: &Path,
    kind: PredicateKind,
    sign: &ResolvedSign,
) -> Vec<OsString> {
    let mut args = attest_args(target, predicate, kind, sign);
    if target.contains('@') {
        return args;
    }
    let after_attest = args
        .iter()
        .position(|word| word == "attest")
        .map_or(args.len(), |at| at + 1);
    args.splice(after_attest..after_attest, ["-p".into(), platform.into()]);
    args
}

/// Write `document` to a temp file an `ocx` child reads; dropped, it is removed.
///
/// # Errors
///
/// [`MirrorError::ExecutionFailed`] when the file cannot be written.
pub fn stage_document(document: &SbomDocument) -> Result<tempfile::NamedTempFile, MirrorError> {
    use std::io::Write as _;
    let stage =
        |error: std::io::Error| MirrorError::ExecutionFailed(vec![format!("could not stage the sbom: {error}")]);
    let mut file = tempfile::Builder::new()
        .prefix("ocx-mirror-sbom-")
        .suffix(".json")
        .tempfile()
        .map_err(stage)?;
    file.write_all(&document.bytes).map_err(stage)?;
    file.flush().map_err(stage)?;
    Ok(file)
}

#[cfg(test)]
#[path = "attach/tests.rs"]
mod tests;
