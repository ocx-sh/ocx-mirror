// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Build records at push (adr_build_legs.md § Shared build-leg contract): each
//! planned build `(V, P)` needs a `build.json` that agrees with the plan, the
//! spec and the bundle, and the leg SBOM must match the record's digest.

use super::super::super::plan::PlanVersionKind;
use super::super::*;
use super::support::*;
use crate::pipeline::build::record::{BuildRecord, command_request_digest};
use crate::pipeline::build::{BuildStep, CommandBuild};
use crate::spec::{BuildKind, ToolchainConfig};
use tempfile::{TempDir, tempdir};

const SPEC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mirror-build-command.yml");
const VERSION: &str = "1.0.0";
const PLATFORM: &str = "linux/amd64";
const ASSET_DIGEST: &str = "sha256:abababababababababababababababababababababababababababababababab";
const BUNDLE: &[u8] = b"bundle bytes";
/// `sbom:` needs a signer; the stand-in `ocx` answers the signed push.
const SBOM_BLOCK: &str = "sbom: {}\nsign:\n  keyless: {}\n";
const SBOM: &str = r#"{"bomFormat":"CycloneDX","specVersion":"1.5","version":1,"components":[]}"#;

fn sha256_hex(bytes: &[u8]) -> String {
    ocx_oci::Algorithm::Sha256.hash(bytes).hex().to_string()
}

/// The request `prepare` makes for the fixture spec, written out by hand so the
/// test does not lean on the production rebuild it checks.
pub(super) fn expected_request(version: &str, platform: &str, digest: Option<&str>) -> String {
    command_request_digest(&CommandBuild {
        argv: ["uv", "run", "recipes/zstd.py"].map(String::from).to_vec(),
        spec_dir: PathBuf::new(),
        version: version.to_string(),
        platform: platform.to_string(),
        package: "zstd".to_string(),
        digest: digest.map(str::to_string),
        toolchain: Some(ToolchainConfig {
            project: "ocx.toml".to_string(),
            groups: vec!["build".to_string()],
        }),
        timeout_seconds: 1800,
        sbom: false,
    })
    .unwrap()
}

pub(super) fn good_record(version: &str, platform: &str, digest: Option<&str>) -> BuildRecord {
    BuildRecord {
        version: version.to_string(),
        platform: platform.to_string(),
        kind: BuildKind::Command,
        sha256: sha256_hex(BUNDLE),
        request_sha256: expected_request(version, platform, digest),
        rustc: None,
        sbom_sha256: None,
    }
}

pub(super) fn write_record(bundles: &Path, record: &BuildRecord) {
    let slug = platform_to_slug(&record.platform);
    std::fs::write(
        bundles.join(format!("bundle-{}-{slug}-build.json", record.version)),
        serde_json::to_vec(record).unwrap(),
    )
    .unwrap();
}

struct Run {
    dir: TempDir,
    bundles: TempDir,
    junit: TempDir,
    spec: PathBuf,
}

impl Run {
    /// One planned, green pair with a good record; `sbom_block` is appended to the spec.
    fn new(sbom_block: &str) -> Self {
        let run = Self {
            dir: tempdir().unwrap(),
            bundles: tempdir().unwrap(),
            junit: tempdir().unwrap(),
            spec: PathBuf::new(),
        };
        let spec = run.dir.path().join("mirror.yml");
        std::fs::write(&spec, format!("{}{sbom_block}", std::fs::read_to_string(SPEC).unwrap())).unwrap();
        std::fs::write(bundle_path_for(run.bundles.path(), VERSION, "linux_amd64"), BUNDLE).unwrap();
        write_junit(
            run.junit.path(),
            VERSION,
            "linux_amd64",
            "_native_",
            &passing_junit(VERSION, PLATFORM, "_native_"),
        );
        write_record(run.bundles.path(), &good_record(VERSION, PLATFORM, Some(ASSET_DIGEST)));
        std::fs::write(
            run.bundles
                .path()
                .join(format!("bundle-{VERSION}-linux_amd64-metadata.json")),
            r#"{"type":"bundle","version":1,"dependencies":[]}"#,
        )
        .unwrap();
        Self { spec, ..run }
    }

    fn plan(&self) -> PathBuf {
        self.plan_of(PlanVersionKind::New)
    }

    fn plan_of(&self, kind: PlanVersionKind) -> PathBuf {
        let entry = super::super::super::plan::PlanVersionEntry {
            version: VERSION.to_string(),
            platforms: vec![PLATFORM.to_string()],
            kind,
            source_version: VERSION.to_string(),
            assets: vec![super::super::super::plan::PlanAssetEntry {
                platform: PLATFORM.to_string(),
                asset_name: "zstd-1.0.0.tar.gz".to_string(),
                url: "https://example.com/zstd-1.0.0.tar.gz".parse().unwrap(),
                digest: Some(ASSET_DIGEST.to_string()),
                sbom: None,
            }],
            ..Default::default()
        };
        let spec: MirrorSpec = serde_yaml_ng::from_str(&std::fs::read_to_string(&self.spec).unwrap()).unwrap();
        let mut versions = vec![entry];
        super::super::super::plan::stamp_entry_facts(&spec, &mut versions);
        let plan = PlanReport {
            schema_version: 5,
            has_new: true,
            has_drift: false,
            versions,
            target: "ocx.sh/zstd".to_string(),
            ocx_mirror_rev: None,
            legs: super::super::super::plan::build_legs(&spec),
            versions_resolved: Default::default(),
        };
        let path = self.dir.path().join("plan.json");
        std::fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        path
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }

    fn summary(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.dir.path().join("run-summary.json")).unwrap()).unwrap()
    }

    fn reason(&self) -> Option<String> {
        self.summary()["versions"][0]["platforms_failed"][0]["reason"]
            .as_str()
            .map(str::to_string)
    }

    #[cfg(unix)]
    fn push(&self) -> Result<(), MirrorError> {
        self.push_kind(PlanVersionKind::New, None)
    }

    /// Push with the plan entry of class `kind`; `insecure_registry` names the
    /// plain-HTTP registry the spec's target points at, if any.
    #[cfg(unix)]
    fn push_kind(&self, kind: PlanVersionKind, insecure_registry: Option<&str>) -> Result<(), MirrorError> {
        let _env_lock = job_url_env_lock();
        let script = fake_ocx_logging_push(self.dir.path(), &self.dir.path().join("log"));
        // SAFETY: test-only process env, serialised by `job_url_env_lock`.
        unsafe { std::env::set_var("OCX_BINARY_PIN", &script) };
        if let Some(host) = insecure_registry {
            // SAFETY: same lock.
            unsafe { std::env::set_var("OCX_INSECURE_REGISTRIES", host) };
        }
        let cmd = Push {
            spec: self.spec.clone(),
            bundles_dir: self.bundles.path().to_path_buf(),
            junit_dir: self.junit.path().to_path_buf(),
            write_summary: self.dir.path().join("run-summary.json"),
            sbom_dir: None,
            plan: Some(self.plan_of(kind)),
            plan_sha256: None,
        };
        let printer = ocx_console::DataInterface::new(ocx_console::Printer::new(false, false));
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async { cmd.execute(&printer).await });
        // SAFETY: cleanup, same lock.
        unsafe {
            std::env::remove_var("OCX_BINARY_PIN");
            std::env::remove_var("OCX_INSECURE_REGISTRIES");
        }
        result
    }

    fn record_file(&self) -> PathBuf {
        self.bundles
            .path()
            .join(format!("bundle-{VERSION}-linux_amd64-build.json"))
    }

    fn rewrite(&self, edit: impl FnOnce(&mut BuildRecord)) {
        let mut record = good_record(VERSION, PLATFORM, Some(ASSET_DIGEST));
        edit(&mut record);
        std::fs::write(self.record_file(), serde_json::to_vec(&record).unwrap()).unwrap();
    }
}

#[cfg(unix)]
fn assert_withheld(run: &Run, reason: &str) {
    assert!(run.push().is_err(), "{reason}: the run must fail");
    assert_eq!(run.reason().as_deref(), Some(reason), "{}", run.summary());
    assert!(!run.log().contains("--cascade"), "cascade withheld: {}", run.log());
    assert!(!run.log().contains("package push"), "nothing pushed: {}", run.log());
}

#[cfg(unix)]
#[test]
fn a_fully_planned_green_build_cascades() {
    let run = Run::new("");
    run.push().unwrap();
    assert!(run.log().contains("--cascade"), "{}", run.log());
    let summary = run.summary();
    assert_eq!(summary["versions"][0]["platforms_pushed"][0], PLATFORM);
    assert!(
        summary["versions"][0]["platforms_failed"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn an_absent_record_is_build_record_missing() {
    let run = Run::new("");
    std::fs::remove_file(run.record_file()).unwrap();
    assert_withheld(&run, "build_record_missing");
}

#[cfg(unix)]
#[test]
fn an_unparseable_record_is_build_record_missing() {
    let run = Run::new("");
    for bytes in [&b"not json"[..], br#"{"unexpected":1}"#] {
        std::fs::write(run.record_file(), bytes).unwrap();
        assert_withheld(&run, "build_record_missing");
    }
}

#[cfg(unix)]
#[test]
fn a_wrong_version_is_a_mismatch() {
    let run = Run::new("");
    run.rewrite(|r| r.version = "2.0.0".to_string());
    assert_withheld(&run, "build_record_mismatch");
}

#[cfg(unix)]
#[test]
fn a_wrong_platform_or_kind_is_a_mismatch() {
    let run = Run::new("");
    run.rewrite(|r| r.platform = "linux/arm64".to_string());
    assert_withheld(&run, "build_record_mismatch");
    run.rewrite(|r| r.kind = BuildKind::Cargo);
    assert_withheld(&run, "build_record_mismatch");
}

#[cfg(unix)]
#[test]
fn a_wrong_request_digest_is_a_mismatch() {
    let run = Run::new("");
    run.rewrite(|r| r.request_sha256 = "0".repeat(64));
    assert_withheld(&run, "build_record_mismatch");
    // A record made for a plan without the asset digest is stale against this plan.
    run.rewrite(|r| r.request_sha256 = expected_request(VERSION, PLATFORM, None));
    assert_withheld(&run, "build_record_mismatch");
}

#[cfg(unix)]
#[test]
fn a_wrong_bundle_digest_or_a_stray_rustc_is_a_mismatch() {
    let run = Run::new("");
    run.rewrite(|r| r.sha256 = "0".repeat(64));
    assert_withheld(&run, "build_record_mismatch");
    run.rewrite(|r| r.rustc = Some("rustc 1.80.0".to_string()));
    assert_withheld(&run, "build_record_mismatch");
}

#[cfg(unix)]
#[test]
fn a_leg_sbom_that_disagrees_with_the_record_is_a_mismatch() {
    let run = Run::new(SBOM_BLOCK);
    let file = run
        .bundles
        .path()
        .join(format!("bundle-{VERSION}-linux_amd64.cdx.json"));
    std::fs::write(&file, SBOM).unwrap();
    // File without a digest in the record.
    assert_withheld(&run, "build_record_mismatch");
    // Digest of other bytes.
    run.rewrite(|r| r.sbom_sha256 = Some(sha256_hex(b"other")));
    assert_withheld(&run, "build_record_mismatch");
    // Digest without a file.
    std::fs::remove_file(&file).unwrap();
    run.rewrite(|r| r.sbom_sha256 = Some(sha256_hex(SBOM.as_bytes())));
    assert_withheld(&run, "build_record_mismatch");
}

#[cfg(unix)]
#[test]
fn a_leg_sbom_matching_the_record_is_attested() {
    let run = Run::new(SBOM_BLOCK);
    std::fs::write(
        run.bundles
            .path()
            .join(format!("bundle-{VERSION}-linux_amd64.cdx.json")),
        SBOM,
    )
    .unwrap();
    run.rewrite(|r| r.sbom_sha256 = Some(sha256_hex(SBOM.as_bytes())));
    let result = run.push();
    assert!(result.is_ok(), "{result:?} {} {}", run.summary(), run.log());
    assert!(run.log().contains(" --sbom "), "{}", run.log());
    assert_eq!(run.summary()["versions"][0]["sbom_sources"][PLATFORM], "command");
}

#[cfg(unix)]
#[test]
fn a_command_build_without_an_sbom_file_gets_the_minimal_document() {
    let run = Run::new(SBOM_BLOCK);
    let result = run.push();
    assert!(result.is_ok(), "{result:?} {} {}", run.summary(), run.log());
    assert!(run.log().contains(" --sbom "), "{}", run.log());
    assert_eq!(run.summary()["versions"][0]["sbom_sources"][PLATFORM], "generated");
}

#[test]
fn the_rebuilt_request_equals_the_one_prepare_makes() {
    let run = Run::new("");
    let plan: PlanReport = serde_json::from_slice(&std::fs::read(run.plan()).unwrap()).unwrap();
    let spec = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(crate::spec::load_spec(&run.spec))
        .unwrap();
    let step = build_record::build_step(&spec, &plan, VERSION, PLATFORM).unwrap();
    assert!(matches!(step, BuildStep::Command(_)));
    assert_eq!(
        crate::pipeline::build::record::request_digest(&step).unwrap(),
        expected_request(VERSION, PLATFORM, Some(ASSET_DIGEST))
    );
}

/// Prepare writes `request_sha256` from its step and push recomputes it from the
/// plan: the two steps of one entry and platform must be equal, whatever the kind.
fn assert_prepare_and_push_agree(spec: &crate::spec::MirrorSpec, entry: super::super::super::plan::PlanVersionEntry) {
    let tasks = crate::command::package::pipeline::prepare::tasks_from_entry(spec, Path::new("."), &entry)
        .expect("prepare builds tasks");
    assert!(!tasks.is_empty());
    let plan = PlanReport {
        schema_version: 5,
        has_new: true,
        has_drift: false,
        versions: vec![entry.clone()],
        target: "ocx.sh/t".to_string(),
        ocx_mirror_rev: None,
        legs: Default::default(),
        versions_resolved: Default::default(),
    };
    for task in tasks {
        let prepared = task.build.expect("a build spec makes a build task");
        let pushed = build_record::build_step(spec, &plan, &entry.version, &task.platform.to_string()).unwrap();
        assert_eq!(strip_spec_dir(prepared.clone()), strip_spec_dir(pushed.clone()));
        assert_eq!(
            crate::pipeline::build::record::request_digest(&prepared).unwrap(),
            crate::pipeline::build::record::request_digest(&pushed).unwrap()
        );
    }
}

/// `spec_dir` is where prepare runs the command; push has no such directory and
/// the digest ignores it.
fn strip_spec_dir(step: BuildStep) -> BuildStep {
    match step {
        BuildStep::Command(command) => BuildStep::Command(CommandBuild {
            spec_dir: PathBuf::new(),
            ..command
        }),
        other => other,
    }
}

fn asset(platform: &str, name: &str, digest: Option<&str>) -> super::super::super::plan::PlanAssetEntry {
    super::super::super::plan::PlanAssetEntry {
        platform: platform.to_string(),
        asset_name: name.to_string(),
        url: format!("https://example.com/{name}").parse().unwrap(),
        digest: digest.map(str::to_string),
        sbom: None,
    }
}

fn build_marker() -> Option<super::super::super::plan::PlanVersionBuild> {
    Some(super::super::super::plan::PlanVersionBuild {
        timeout_seconds: 1800,
        requires: Vec::new(),
    })
}

#[test]
fn prepare_and_push_derive_the_same_command_step() {
    let spec = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(crate::spec::load_spec(Path::new(SPEC)))
        .unwrap();
    let entry = super::super::super::plan::PlanVersionEntry {
        version: VERSION.to_string(),
        platforms: vec![PLATFORM.to_string(), "linux/arm64".to_string()],
        source_version: VERSION.to_string(),
        assets: vec![
            asset(PLATFORM, "zstd-1.0.0.tar.gz", Some(ASSET_DIGEST)),
            asset("linux/arm64", "zstd-1.0.0.tar.gz", None),
        ],
        build: build_marker(),
        ..Default::default()
    };
    assert_prepare_and_push_agree(&spec, entry);
}

#[test]
fn prepare_and_push_derive_the_same_cargo_step() {
    let spec: crate::spec::MirrorSpec = serde_yaml_ng::from_str(
        r#"
name: tool
target: {registry: ocx.sh, repository: tool}
source: {type: cargo}
build_timestamp: none
cargo: {features: [extra]}
build: {timeout_seconds: 900, toolchain: {project: ocx.toml, groups: [build, extra]}}
sbom: {}
tests: [{name: v, command: tool --version}]
platforms:
  linux/amd64: {runner: ubuntu-24.04}
  linux/arm64+libc.musl: {runner: ubuntu-24.04-arm}
"#,
    )
    .unwrap();
    let digest = format!("sha256:{}", "01".repeat(32));
    let entry = super::super::super::plan::PlanVersionEntry {
        version: "1.2.3".to_string(),
        platforms: vec!["linux/amd64".to_string(), "linux/arm64+libc.musl".to_string()],
        source_version: "1.2.3".to_string(),
        assets: vec![
            asset("linux/amd64", "tool-1.2.3.crate", Some(&digest)),
            asset("linux/arm64+libc.musl", "tool-1.2.3.crate", Some(&digest)),
        ],
        build: build_marker(),
        cargo: Some(super::super::super::plan::PlanCargo {
            crate_name: "tool".to_string(),
            version: "1.2.3".to_string(),
            index: "https://index.crates.io/".to_string(),
            channel: "stable".to_string(),
            channel_origin: "default".to_string(),
            features: vec!["extra".to_string()],
            no_default_features: false,
            bins: vec!["tool".to_string()],
        }),
        ..Default::default()
    };
    assert_prepare_and_push_agree(&spec, entry);
}

#[cfg(unix)]
#[test]
fn the_push_argv_carries_the_provenance_overlay_after_the_spec_annotations() {
    let run = Run::new("annotations:\n  org.example.note: hello\n");
    run.push().unwrap();
    let log = run.log();
    let note = log.find("org.example.note=hello").expect(&log);
    let kind = log.find("sh.ocx.mirror.build.kind=command").expect(&log);
    let rev = log.find("sh.ocx.mirror.rev=").expect(&log);
    assert!(note < kind && note < rev, "overlay follows the spec's own keys: {log}");
}

#[test]
fn a_cargo_leg_claims_every_cargo_key_with_the_adr_formats() {
    use crate::pipeline::build::CargoBuild;
    use ocx_mirror_source::cargo::{BinName, CargoFeature, CrateName, RustChannel};
    let step = BuildStep::Cargo(CargoBuild {
        crate_name: CrateName::try_from("ripgrep").unwrap(),
        version: "14.1.0".to_string(),
        index: "https://index.crates.io/".parse().unwrap(),
        crate_url: "https://static.crates.io/ripgrep.crate".parse().unwrap(),
        digest: ASSET_DIGEST.to_string(),
        channel: RustChannel::try_from("stable").unwrap(),
        features: vec![
            CargoFeature::try_from("pcre2").unwrap(),
            CargoFeature::try_from("simd").unwrap(),
        ],
        no_default_features: true,
        bins: vec![BinName::try_from("rg").unwrap()],
        triple: "x86_64-unknown-linux-gnu".to_string(),
        timeout_seconds: 1,
        sbom: false,
        toolchain: None,
    });
    let claims = build_record::leg_provenance(&step, Some("rustc 1.80.0 (abc 2024-07-01)"));
    let get = |key: &str| claims[&format!("sh.ocx.mirror.{key}")].as_str();
    assert_eq!(get("build.kind"), "cargo");
    assert_eq!(get("cargo.crate"), "ripgrep");
    assert_eq!(get("cargo.version"), "14.1.0");
    assert_eq!(get("cargo.cksum"), ASSET_DIGEST);
    assert_eq!(get("cargo.features"), "pcre2,simd");
    assert_eq!(get("cargo.no-default-features"), "true");
    assert_eq!(get("cargo.channel"), "stable");
    assert_eq!(get("cargo.rustc"), "rustc 1.80.0 (abc 2024-07-01)");
    assert!(claims.contains_key("sh.ocx.mirror.rev"));
}

/// A plain-HTTP registry that answers every manifest request with an image
/// index carrying `annotations`, and everything else with 404. Returns its
/// `host:port`.
#[cfg(unix)]
fn registry_with_index_annotations(annotations: serde_json::Value) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let body = serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [],
        "annotations": annotations,
    }))
    .unwrap();
    let digest = ocx_oci::Algorithm::Sha256.hash(&body).to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let head = String::from_utf8_lossy(&request[..read]);
            let response = if head.starts_with("GET /v2/zstd/manifests/") {
                let mut response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.oci.image.index.v1+json\r\nDocker-Content-Digest: {digest}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                response.extend_from_slice(&body);
                response
            } else {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            };
            let _ = stream.write_all(&response);
        }
    });
    host
}

/// A run whose spec targets `registry` instead of the fixture's.
#[cfg(unix)]
fn run_targeting(registry: &str) -> Run {
    let run = Run::new("");
    let text = std::fs::read_to_string(&run.spec).unwrap();
    assert!(text.contains("registry: ocx.sh"), "the fixture names its registry");
    std::fs::write(
        &run.spec,
        text.replace("registry: ocx.sh", &format!("registry: {registry}")),
    )
    .unwrap();
    run
}

#[cfg(unix)]
#[test]
fn a_backfill_leg_disagreeing_with_the_published_index_is_mixed_on_the_push_argv() {
    let host = registry_with_index_annotations(serde_json::json!({"sh.ocx.mirror.rev": "0.0.1+earlier-run"}));
    let run = run_targeting(&host);
    run.push_kind(PlanVersionKind::BackfillPartial, Some(&host)).unwrap();
    let log = run.log();
    assert!(log.contains("sh.ocx.mirror.rev=mixed"), "{log}");
    // The other claims the earlier run did not make are not folded in as agreement.
    assert!(log.contains("sh.ocx.mirror.build.kind=mixed"), "{log}");
}

#[cfg(unix)]
#[test]
fn a_new_version_never_reads_the_published_index_and_keeps_the_leg_claims() {
    let host = registry_with_index_annotations(serde_json::json!({"sh.ocx.mirror.rev": "0.0.1+earlier-run"}));
    let run = run_targeting(&host);
    run.push_kind(PlanVersionKind::New, Some(&host)).unwrap();
    let log = run.log();
    assert!(!log.contains("=mixed"), "{log}");
    assert!(log.contains("sh.ocx.mirror.build.kind=command"), "{log}");
}

#[test]
fn a_cargo_record_whose_rustc_line_carries_a_control_byte_is_a_mismatch() {
    use super::super::build_record::{RecordCheck, RecordFault, verify_build_record};
    let spec: crate::spec::MirrorSpec = serde_yaml_ng::from_str(
        r#"
name: tool
target: {registry: ocx.sh, repository: tool}
source: {type: cargo}
build_timestamp: none
tests: [{name: v, command: tool --version}]
platforms:
  linux/amd64: {runner: ubuntu-24.04}
"#,
    )
    .unwrap();
    let digest = format!("sha256:{}", "01".repeat(32));
    let mut versions = vec![super::super::super::plan::PlanVersionEntry {
        version: "1.2.3".to_string(),
        platforms: vec![PLATFORM.to_string()],
        kind: PlanVersionKind::New,
        source_version: "1.2.3".to_string(),
        assets: vec![asset(PLATFORM, "tool-1.2.3.crate", Some(&digest))],
        cargo: Some(super::super::super::plan::PlanCargo {
            crate_name: "tool".to_string(),
            version: "1.2.3".to_string(),
            index: "https://index.crates.io/".to_string(),
            channel: "stable".to_string(),
            channel_origin: "default".to_string(),
            features: vec![],
            no_default_features: false,
            bins: vec!["tool".to_string()],
        }),
        ..Default::default()
    }];
    super::super::super::plan::stamp_entry_facts(&spec, &mut versions);
    let plan = PlanReport {
        schema_version: 5,
        has_new: true,
        has_drift: false,
        versions,
        target: "ocx.sh/tool".to_string(),
        ocx_mirror_rev: None,
        legs: super::super::super::plan::build_legs(&spec),
        versions_resolved: Default::default(),
    };
    let step = super::super::build_record::build_step(&spec, &plan, "1.2.3", PLATFORM).unwrap();
    let bundles = tempdir().unwrap();
    let bundle = bundles.path().join("bundle.tar.xz");
    std::fs::write(&bundle, BUNDLE).unwrap();
    let check = RecordCheck {
        spec: &spec,
        plan: &plan,
        bundles_dir: bundles.path(),
    };
    let verdict = |rustc: &str| {
        let record = BuildRecord {
            version: "1.2.3".to_string(),
            platform: PLATFORM.to_string(),
            kind: BuildKind::Cargo,
            sha256: sha256_hex(BUNDLE),
            request_sha256: crate::pipeline::build::record::request_digest(&step).unwrap(),
            rustc: Some(rustc.to_string()),
            sbom_sha256: None,
        };
        write_record(bundles.path(), &record);
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(verify_build_record(&check, "1.2.3", PLATFORM, &bundle))
    };

    verdict("rustc 1.80.0 (abc 2024-07-01)").unwrap();
    match verdict("rustc 1.80.0\x07 (abc 2024-07-01)") {
        Err(RecordFault::Mismatch(detail)) => assert!(detail.contains("valid rustc line"), "{detail}"),
        other => panic!("expected a mismatch, got {:?}", other.map(|_| ())),
    }
}
