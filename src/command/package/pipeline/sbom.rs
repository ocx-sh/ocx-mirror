// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! `ocx-mirror package pipeline sbom` — run the spec's `sbom.command` over
//! extracted packages.
//!
//! Three forms, one per step of the two jobs that use it:
//!
//! - `[--spec SPEC] --bundles-dir DIR --out-dir DIR [--version V] [--plan FILE]`: the
//!   `sbom` job, over the prepared bundles.
//! - `--pull-only [--tags T[,T…]] --content-dir DIR`: backfill step 1, with
//!   registry credentials and no command run; without `--tags` every tag the
//!   target holds.
//! - `--content-dir DIR --out-dir DIR`: backfill step 2, no credentials.
//!
//! # Errors
//!
//! - [`MirrorError::SpecNotFound`] / [`MirrorError::SpecInvalid`] from
//!   `load_spec`.
//! - [`MirrorError::SpecUsageError`] (exit 64) when the spec names no
//!   `sbom.command`, when `--tags` holds a string outside the OCI tag grammar,
//!   or when the flags fit none of the three forms.
//! - [`MirrorError::SbomCommandFailed`] (exit 65) for a failed command, one line
//!   per failed (version, platform); the rest of the run still happens.
//!
//! # Layout
//!
//! The bundles form reads what `prepare` left: `bundle-<version>-<slug>.tar.xz`
//! archives (the archive IS the package content, extracted to a scratch
//! directory) and, for PyPI sources, `<version>/env-manifest.json` whose wheel
//! layers are extracted into one content directory. The pull form writes, and
//! the content form reads, `<content-dir>/<tag>/<platform>/` holding the
//! package's `content/` tree, `<platform>` being
//! [`platform_dir_name`]. Documents land at [`sbom_relative_path`].

use std::path::{Path, PathBuf};

use ocx_console::DataInterface;
use ocx_mirror_pipeline::sbom::command::{
    SbomCommandContext, parse_platform_dir_name, platform_dir_name, run_sbom_command, sbom_relative_path,
};
use ocx_oci::Platform;

use crate::command::package::pipeline::plan::PlanReport;
use crate::error::MirrorError;
use crate::pipeline::registry_copy::is_legal_oci_tag;
use crate::spec::{self, MirrorSpec};

/// `ocx-mirror package pipeline sbom` subcommand.
#[derive(clap::Parser)]
pub struct Sbom {
    /// Path to the mirror spec file
    #[arg(long, default_value = "./mirror.yml")]
    pub spec: PathBuf,

    /// Directory of prepared bundles, one per version (the `sbom` job)
    #[arg(long, value_name = "DIR", requires = "out_dir", conflicts_with_all = ["pull_only", "content_dir"])]
    pub bundles_dir: Option<PathBuf>,

    /// Directory the documents are written to, `<version>/<platform>.cdx.json`
    #[arg(long, value_name = "DIR", conflicts_with = "pull_only")]
    pub out_dir: Option<PathBuf>,

    /// Only this version's bundles
    #[arg(long, value_name = "VERSION", requires = "bundles_dir")]
    pub version: Option<String>,

    /// Plan naming the platforms that already have an upstream SBOM
    #[arg(long, value_name = "FILE", requires = "bundles_dir")]
    pub plan: Option<PathBuf>,

    /// Pull the target's packages into `--content-dir` and run no command
    #[arg(long, requires = "content_dir")]
    pub pull_only: bool,

    /// Tags to pull, comma separated; every tag the target holds when absent (with `--pull-only`)
    #[arg(long, value_delimiter = ',', value_name = "TAG", requires = "pull_only")]
    pub tags: Vec<String>,

    /// Pulled packages, `<tag>/<platform>/` (backfill)
    #[arg(long, value_name = "DIR")]
    pub content_dir: Option<PathBuf>,
}

/// Which of the three forms the flags select.
#[derive(Debug, PartialEq, Eq)]
enum Form {
    Bundles,
    Pull,
    Content,
}

impl Sbom {
    fn form(&self) -> Result<Form, MirrorError> {
        match (
            self.bundles_dir.is_some(),
            self.pull_only,
            self.content_dir.is_some() && self.out_dir.is_some(),
        ) {
            (true, false, false) => Ok(Form::Bundles),
            (false, true, false) => Ok(Form::Pull),
            (false, false, true) => Ok(Form::Content),
            _ => Err(MirrorError::SpecUsageError(
                "pass --bundles-dir with --out-dir, or --pull-only with --tags and --content-dir, or --content-dir with --out-dir"
                    .to_string(),
            )),
        }
    }

    pub async fn execute(&self, _printer: &DataInterface) -> Result<(), MirrorError> {
        let spec = spec::load_spec(&self.spec).await?;
        let Some(sbom) = spec.sbom.as_ref().filter(|sbom| sbom.command.is_some()) else {
            return Err(MirrorError::SpecUsageError(format!(
                "{} names no sbom.command",
                self.spec.display()
            )));
        };
        // Tags reach a registry URL and a directory name; refuse before use.
        if let Some(tag) = self.tags.iter().find(|tag| !is_legal_oci_tag(tag)) {
            return Err(MirrorError::SpecUsageError(format!(
                "--tags: '{tag}' is not a valid OCI tag"
            )));
        }
        let content_dir = self.content_dir.as_deref().unwrap_or(Path::new("."));
        match self.form()? {
            Form::Bundles => self.run_bundles(&spec, sbom).await,
            Form::Pull => pull_tags(&spec, &self.tags, content_dir).await,
            Form::Content => {
                let (legs, refused) = content_legs(content_dir).await;
                let mut outcome = run_legs(sbom, &spec.target.reference(), legs, &self.out_dir()?).await;
                outcome.failures.extend(refused);
                finish(outcome)
            }
        }
    }

    fn out_dir(&self) -> Result<PathBuf, MirrorError> {
        let out = self.out_dir.as_deref().unwrap_or(Path::new("."));
        std::path::absolute(out).map_err(|error| MirrorError::SpecUsageError(format!("--out-dir: {error}")))
    }

    async fn run_bundles(&self, spec: &MirrorSpec, sbom: &spec::SbomConfig) -> Result<(), MirrorError> {
        let bundles_dir = self.bundles_dir.as_deref().unwrap_or(Path::new("."));
        let plan = match &self.plan {
            Some(path) => Some(read_plan(path).await?),
            None => None,
        };
        let plan_dir = self.plan.as_deref().and_then(Path::parent).unwrap_or(Path::new("."));
        let mut legs = bundle_legs(spec, bundles_dir, plan.as_ref(), plan_dir).await?;
        if let Some(version) = &self.version {
            let wanted = version.replace('+', "_");
            legs.retain(|leg| leg.version.replace('+', "_") == wanted);
        }
        // Checked before the plan filter: a bundle the plan skips as upstream still matched.
        if legs.is_empty() {
            return Err(MirrorError::SbomCommandFailed(format!(
                "no bundle found in {} (version filter: {}); expected files named bundle-<version>-<platform>.tar.xz",
                bundles_dir.display(),
                self.version.as_deref().map_or("none".to_string(), |v| format!("'{v}'")),
            )));
        }
        legs.retain(|leg| !has_upstream_sbom(plan.as_ref(), leg));
        finish(run_legs(sbom, &spec.target.reference(), legs, &self.out_dir()?).await)
    }
}

/// One (version, platform) the command runs for.
#[derive(Debug)]
struct Leg {
    version: String,
    platform: Platform,
    source: Source,
    lock: Option<PathBuf>,
}

/// Where a leg's package content comes from.
#[derive(Debug)]
enum Source {
    /// A `prepare` bundle archive, extracted to scratch first.
    Archive(PathBuf),
    /// PyPI wheel layers, extracted into one scratch directory.
    Layers(Vec<PathBuf>),
    /// An already extracted tree (backfill).
    Tree(PathBuf),
}

/// What a run did: documents written and one line per failed leg.
#[derive(Debug, Default)]
struct Outcome {
    written: usize,
    failures: Vec<String>,
}

fn finish(outcome: Outcome) -> Result<(), MirrorError> {
    println!("{} SBOM(s) written, {} failed", outcome.written, outcome.failures.len());
    if outcome.failures.is_empty() {
        Ok(())
    } else {
        Err(MirrorError::SbomCommandFailed(outcome.failures.join("\n")))
    }
}

/// Run the command for every leg, continuing past a failure.
async fn run_legs(sbom: &spec::SbomConfig, package: &str, legs: Vec<Leg>, out_root: &Path) -> Outcome {
    let mut outcome = Outcome::default();
    let scratch_root = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(error) => {
            outcome
                .failures
                .push(format!("could not create a scratch directory: {error}"));
            return outcome;
        }
    };
    for (index, leg) in legs.into_iter().enumerate() {
        let name = format!("{} {}", leg.version, leg.platform);
        match run_leg(
            sbom,
            package,
            &leg,
            out_root,
            &scratch_root.path().join(index.to_string()),
        )
        .await
        {
            Ok(()) => outcome.written += 1,
            Err(message) => outcome.failures.push(format!("{name}: {message}")),
        }
    }
    outcome
}

async fn run_leg(
    sbom: &spec::SbomConfig,
    package: &str,
    leg: &Leg,
    out_root: &Path,
    work: &Path,
) -> Result<(), String> {
    let relative = sbom_relative_path(&leg.version, &leg.platform)
        .ok_or_else(|| "the version is not a path-safe tag".to_string())?;
    let content = match &leg.source {
        Source::Tree(tree) => std::path::absolute(tree).map_err(|error| error.to_string())?,
        Source::Archive(archive) => extract_into(std::slice::from_ref(archive), work).await?,
        Source::Layers(layers) => extract_into(layers, work).await?,
    };
    let context = SbomCommandContext {
        content,
        output: out_root.join(relative),
        package: package.to_string(),
        version: leg.version.clone(),
        platform: leg.platform.to_string(),
        lock: leg.lock.clone(),
        scratch: work.join("scratch"),
    };
    run_sbom_command(sbom, &context).await.map(drop).map_err(|error| {
        // The failure lines are joined under one `SBOM:` prefix by `finish`.
        let message = match error {
            MirrorError::SbomCommandFailed(message) => message,
            other => other.to_string(),
        };
        message.lines().next().unwrap_or_default().to_string()
    })
}

async fn extract_into(archives: &[PathBuf], work: &Path) -> Result<PathBuf, String> {
    let content = work.join("content");
    tokio::fs::create_dir_all(&content)
        .await
        .map_err(|error| format!("could not create {}: {error}", content.display()))?;
    for archive in archives {
        ocx_util::archive::Archive::extract(archive, &content)
            .await
            .map_err(|error| format!("could not extract {}: {error}", archive.display()))?;
    }
    Ok(content)
}

async fn read_plan(path: &Path) -> Result<PlanReport, MirrorError> {
    let text = tokio::fs::read_to_string(path)
        .await
        .map_err(|error| MirrorError::PlanError(format!("failed to read plan file '{}': {error}", path.display())))?;
    serde_json::from_str(&text)
        .map_err(|error| MirrorError::PlanError(format!("failed to parse plan file '{}': {error}", path.display())))
}

/// Whether the plan recorded an upstream SBOM for this leg's platform.
fn has_upstream_sbom(plan: Option<&PlanReport>, leg: &Leg) -> bool {
    plan.is_some_and(|plan| {
        plan.versions
            .iter()
            .filter(|entry| entry.version == leg.version)
            .flat_map(|entry| &entry.assets)
            .any(|asset| {
                asset.sbom.is_some()
                    && asset
                        .platform
                        .parse::<Platform>()
                        .is_ok_and(|platform| platform == leg.platform)
            })
    })
}

/// Every bundle `prepare` left under `bundles_dir`.
async fn bundle_legs(
    spec: &MirrorSpec,
    bundles_dir: &Path,
    plan: Option<&PlanReport>,
    plan_dir: &Path,
) -> Result<Vec<Leg>, MirrorError> {
    // The platform keys the bundle slugs can name: the spec's, plus the plan's.
    let mut platforms: Vec<(String, Platform)> = Vec::new();
    let keys = spec
        .platforms
        .iter()
        .flat_map(|platforms| platforms.keys().cloned())
        .chain(
            plan.iter()
                .flat_map(|plan| &plan.versions)
                .flat_map(|entry| entry.assets.iter().map(|asset| asset.platform.clone())),
        );
    for key in keys {
        if let Ok(platform) = key.parse::<Platform>() {
            platforms.push((spec::platform_key_slug(&key), platform));
        }
    }

    let mut legs = Vec::new();
    let mut entries = tokio::fs::read_dir(bundles_dir)
        .await
        .map_err(|error| MirrorError::SpecUsageError(format!("--bundles-dir {}: {error}", bundles_dir.display())))?;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name
            .strip_prefix("bundle-")
            .and_then(|name| name.strip_suffix(".tar.xz"))
        else {
            continue;
        };
        // The longest slug wins, so `linux_amd64_libc.musl` is never read as `linux_amd64`.
        let found = platforms
            .iter()
            .filter_map(|(slug, platform)| {
                let version = stem.strip_suffix(slug.as_str())?.strip_suffix('-')?;
                Some((slug.len(), version, platform))
            })
            .max_by_key(|(len, ..)| *len);
        if let Some((_, version, platform)) = found {
            legs.push(Leg {
                version: version.to_string(),
                platform: platform.clone(),
                source: Source::Archive(entry.path()),
                lock: None,
            });
        }
    }

    let manifests = ocx_mirror_pipeline::python_push::enumerate_env_manifests(bundles_dir)
        .await
        .map_err(|error| MirrorError::SbomCommandFailed(format!("could not read the env bundles: {error}")))?;
    for manifest in manifests {
        let lock = plan
            .and_then(|plan| plan.versions.iter().find(|entry| entry.version == manifest.version))
            .and_then(|entry| entry.pylock.as_deref())
            .map(|path| plan_dir.join(path))
            .filter(|path| path.is_file());
        for env in manifest.envs {
            let Ok(platform) = env.platform.parse::<Platform>() else {
                continue;
            };
            legs.push(Leg {
                version: manifest.version.clone(),
                platform,
                source: Source::Layers(env.layers.iter().map(|layer| layer.path.clone()).collect()),
                lock: lock.clone(),
            });
        }
    }
    legs.sort_by(|a, b| (&a.version, a.platform.to_string()).cmp(&(&b.version, b.platform.to_string())));
    Ok(legs)
}

/// The legs of a pulled `<tag>/<platform>/` tree, and one line per entry refused.
///
/// Names read from disk are untrusted: an entry that is not a real directory
/// or whose name is outside the tag or platform grammar is refused, never a
/// path the command or the output root is built from.
async fn content_legs(content_dir: &Path) -> (Vec<Leg>, Vec<String>) {
    let mut legs = Vec::new();
    let mut refused = Vec::new();
    for (tag, tag_path) in child_dirs(content_dir, &mut refused, is_legal_oci_tag).await {
        let platforms = child_dirs(&tag_path, &mut refused, |name| parse_platform_dir_name(name).is_some()).await;
        for (name, path) in platforms {
            if let Some(platform) = parse_platform_dir_name(&name) {
                legs.push(Leg {
                    version: tag.clone(),
                    platform,
                    source: Source::Tree(path),
                    lock: None,
                });
            }
        }
    }
    (legs, refused)
}

/// The real (not linked) subdirectories of `dir` whose name passes `grammar`,
/// sorted; every other entry adds a line to `refused`.
async fn child_dirs(dir: &Path, refused: &mut Vec<String>, grammar: impl Fn(&str) -> bool) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(error) => {
            refused.push(format!("{}: {error}", dir.display()));
            return found;
        }
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().await.is_ok_and(|kind| kind.is_dir());
        if is_dir && grammar(&name) {
            found.push((name, entry.path()));
        } else {
            refused.push(format!(
                "{}: refused, not a package directory name",
                entry.path().display()
            ));
        }
    }
    found.sort();
    found
}

/// The directory a pulled package goes to, and the `ocx` argv that pulls it.
fn pull_plan(content_dir: &Path, reference: &str, tag: &str, platform: &Platform) -> (PathBuf, Vec<String>) {
    let argv = ["--format", "json", "--remote", "package", "pull", "-p"]
        .map(String::from)
        .into_iter()
        .chain([platform.to_string(), format!("{reference}:{tag}")])
        .collect();
    (content_dir.join(tag).join(platform_dir_name(platform)), argv)
}

/// Backfill step 1: pull every platform of every tag into `<content_dir>/<tag>/<platform>/`.
async fn pull_tags(spec: &MirrorSpec, tags: &[String], content_dir: &Path) -> Result<(), MirrorError> {
    let identifier = ocx_oci::OciIdentifier::from_parts(&spec.target.repository, &spec.target.registry);
    let publisher = ocx_package::publisher::Publisher::new(crate::command::package::registry_client()?);
    let reference = spec.target.reference();
    let ocx = ocx_mirror_pipeline::ocx_cli::resolve_ocx_binary().map_err(MirrorError::SbomCommandFailed)?;
    let mut outcome = Outcome::default();
    let listed = if tags.is_empty() {
        crate::pipeline::target_registry::list_target_tags(&publisher, &identifier).await?
    } else {
        Vec::new()
    };
    for tag in &select_tags(tags, listed) {
        let manifest = publisher
            .client()
            .fetch_manifest(&identifier.clone_with_tag(tag.clone()))
            .await;
        let platforms: Vec<Platform> = match manifest {
            Ok((_, ocx_oci::Manifest::ImageIndex(index))) => index
                .manifests
                .iter()
                .filter_map(|entry| Platform::try_from(entry.platform.clone()?).ok())
                .collect(),
            Ok(_) => Vec::new(),
            Err(error) => {
                outcome
                    .failures
                    .push(format!("{tag}: could not read the manifest: {error}"));
                continue;
            }
        };
        for platform in platforms {
            let (destination, argv) = pull_plan(content_dir, &reference, tag, &platform);
            match pull_one(&ocx, &argv, &destination).await {
                Ok(()) => outcome.written += 1,
                Err(message) => outcome.failures.push(format!("{tag} {platform}: {message}")),
            }
        }
    }
    println!(
        "{} package(s) pulled, {} failed",
        outcome.written,
        outcome.failures.len()
    );
    if outcome.failures.is_empty() {
        Ok(())
    } else {
        Err(MirrorError::SbomCommandFailed(outcome.failures.join("\n")))
    }
}

/// The requested tags, or, when none were asked for, every listed tag the
/// grammar allows (a registry may list tags no directory name should carry).
fn select_tags(requested: &[String], listed: Vec<String>) -> Vec<String> {
    if requested.is_empty() {
        listed.into_iter().filter(|tag| is_legal_oci_tag(tag)).collect()
    } else {
        requested.to_vec()
    }
}

/// The `package pull` report version this command reads.
const PULL_REPORT_VERSION: u32 = 2;

/// The part of `ocx --format json package pull` this reads: one row per
/// requested package, each with its package root.
#[derive(serde::Deserialize)]
struct PullReport {
    items: Vec<PullRow>,
}

#[derive(serde::Deserialize)]
struct PullRow {
    path: PathBuf,
}

async fn pull_one(ocx: &Path, argv: &[String], destination: &Path) -> Result<(), String> {
    let mut command = tokio::process::Command::new(ocx);
    command.args(argv).kill_on_drop(true);
    ocx_mirror_pipeline::ocx_cli::forward_ocx_env(&mut command);
    ocx_mirror_pipeline::ocx_cli::sign::ocx_child_env(&mut command, None);
    let output = command
        .output()
        .await
        .map_err(|error| format!("failed to spawn ocx: {error}"))?;
    if !output.status.success() {
        let (stderr, stdout) = (
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout),
        );
        return Err(format!(
            "ocx package pull exited {}: {}",
            output.status,
            ocx_mirror_pipeline::ocx_cli::failure_detail(&stderr, &stdout)
        ));
    }
    let report: PullReport = ocx_mirror_pipeline::ocx_cli::decode_report(
        &String::from_utf8_lossy(&output.stdout),
        "package pull",
        PULL_REPORT_VERSION,
    )
    .map_err(|error| format!("unreadable pull report: {error}"))?;
    let root = report
        .items
        .first()
        .map(|row| row.path.as_path())
        .ok_or("the pull report names no package root")?;
    let (source, destination) = (root.join("content"), destination.to_path_buf());
    tokio::task::spawn_blocking(move || copy_tree(&source, &destination))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("could not copy the package content: {error}"))
}

/// Copy a tree, keeping links as links (a package may carry them).
fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "sbom/tests.rs"]
mod tests;
