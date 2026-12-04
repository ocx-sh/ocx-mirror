// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::super::*;
use super::support::*;
use std::path::Path;
use tempfile::tempdir;

// ── §3.3 S3: Golden tests for ocx-mirror generate ci ──────────────────

#[test]
fn render_minimal_spec_writes_workflow() {
    // §3.3: Fixture mirror-minimal.yml → renderer produces workflow YAML.
    let dir = tempdir().unwrap();
    let result = render_fixture("mirror-minimal.yml", dir.path());
    match result {
        Ok(()) => {
            let workflow = dir.path().join(".github/workflows/mirror.yml");
            assert!(workflow.exists(), "Expected .github/workflows/mirror.yml to be written");
            let content = std::fs::read_to_string(&workflow).unwrap();
            // Generated file must have the DO-NOT-EDIT header
            assert!(
                content.contains("DO NOT EDIT"),
                "Generated workflow must contain 'DO NOT EDIT' header"
            );
            // Must install ocx via the setup-ocx action (replaces the old
            // submodule + `cargo install` pair)
            assert!(
                content.contains("uses: ocx-sh/setup-ocx@"),
                "Generated workflow must install ocx via the setup-ocx action"
            );
            // Pipeline subcommands are invoked directly — setup-ocx has
            // already activated the project toolchain onto PATH for the step.
            assert!(
                content.contains("ocx-mirror package pipeline plan"),
                "Generated workflow must invoke ocx-mirror directly (no `ocx exec --` wrapper)"
            );
            // Lock the toolchain-sourcing model: no step wraps a tool in
            // `ocx exec --` (that would pin the bootstrap ocx, breaking the
            // nested `ocx package push` resolution). Both spellings are barred:
            // `run` is the pre-0.6 name and is deleted in 0.7, so a wrapper
            // could come back under either.
            for wrapper in ["ocx exec -- ", "ocx run -- "] {
                assert!(
                    !content.contains(wrapper),
                    "Generated workflow must not wrap tools in `{wrapper}`; content:\n{content}"
                );
            }
        }
        Err(MirrorError::SpecUsageError(_)) => {
            panic!("mirror-minimal.yml should be a valid spec, got SpecUsageError");
        }
        Err(e) => {
            panic!("Unexpected error rendering minimal fixture: {e}");
        }
    }
}

// ── Zero-drift guard for the native corpus ────────────────────────────────

/// Every fixture that renders successfully and declares no `containers:`.
///
/// These stand in for the ~40 pinned mirror repositories in the wild: their
/// generated workflows are committed and guarded by `verify-generated.yml`,
/// so any renderer change that shifts a single byte turns every one of them
/// red on its next run. Adding a fixture here is deliberate friction — a new
/// native fixture needs a new golden.
const NATIVE_FIXTURES: &[&str] = &[
    "mirror-minimal.yml",
    "mirror-full-platforms.yml",
    "mirror-ghcr-announce.yml",
    "mirror-generator-source.yml",
    "mirror-two-platform-announce.yml",
    "mirror-windows-arm64.yml",
    "mirror-all-test-kinds.yml",
    "mirror-runner-labels.yml",
    "mirror-variants.yml",
    "mirror-pylock.yml",
    "mirror-pypi.yml",
    "mirror-pypi-libc.yml",
    // The `sign:` matrix (C-071). Four non-GHCR shapes — public keyless, named
    // endpoints, and the two key forms — plus the GHCR cell, whose push job
    // already carried a `permissions:` block for `id-token: write` to join.
    "mirror-sign-keyless.yml",
    "mirror-sign-keyless-endpoints.yml",
    "mirror-sign-keyless-ghcr.yml",
    "mirror-sign-key.yml",
    "mirror-sign-key-full.yml",
];

/// Render every generated file for `fixture` into one comparable blob,
/// with the build-stamped header values masked.
///
/// `VERSION` bumps each release and the rev stamp changes on every commit
/// (`git_sha_short()`; the test-build placeholder is `00000000`), so both
/// are replaced by fixed tokens — masking the stamps is what lets the
/// golden assert on the parts a renderer change can actually break.
fn render_all_masked(fixture: &str) -> String {
    let dir = tempdir().unwrap();
    render_fixture(fixture, dir.path()).unwrap_or_else(|e| panic!("{fixture} must render: {e}"));

    let workflows = dir.path().join(".github/workflows");
    let mut entries: Vec<_> = std::fs::read_dir(&workflows)
        .expect("renderer must write .github/workflows")
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();

    let mut blob = String::new();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let content = std::fs::read_to_string(&path).unwrap();
        blob.push_str(&format!("===== {name} =====\n"));
        // Anchored on the header, NOT on the bare version string. The crate
        // version and `OCX_CONTAINER_CLI_TAG` are independent values that can
        // coincide — they both read 0.6.0 today — and a bare
        // `content.replace(VERSION, ..)` then masks the setup-ocx `version:`
        // pin as well, so the goldens silently stop asserting it. That is a
        // fake green the release bump walks straight into: it appears as a
        // spurious 92-line golden diff on the release commit and invites a
        // regeneration that bakes the masking in.
        blob.push_str(
            &content
                .replace(&format!("ocx-mirror v{VERSION}"), "ocx-mirror v{VERSION}")
                // Anchored too: a bare `00000000` would also mask any digest
                // that happens to contain eight zeros.
                .replace(&format!("(rev {})", git_sha_short()), "(rev {REV})"),
        );
    }
    blob
}

#[test]
fn masking_the_build_stamp_leaves_the_setup_ocx_pin_asserted() {
    // The guard on the mask. `render_all_masked` blanks the build stamp so the
    // goldens survive a release bump — but the crate version and the pinned ocx
    // CLI version are independent values that can coincide, and a mask keyed on
    // the bare version string then blanks the pin too. The goldens would still
    // match, and would no longer be asserting the one value a downstream repo
    // bootstraps from.
    let masked = render_all_masked("mirror-minimal.yml");
    assert!(
        masked.contains("ocx-mirror v{VERSION}"),
        "the build stamp must be masked, or every release bump reds the goldens"
    );
    assert!(
        masked.contains(&format!("version: \"{}\"", super::super::matrix::ocx_cli_version())),
        "the setup-ocx pin must survive masking — it is what a generated workflow bootstraps"
    );
}

/// `(fixture, golden)` for the specs with an `sbom:` block. The goldens drop
/// the `mirror-` prefix: they are the SBOM contract's own four (C-010).
const SBOM_FIXTURES: &[(&str, &str)] = &[
    ("mirror-sbom-minimal.yml", "sbom-minimal"),
    ("mirror-sbom-upstream.yml", "sbom-upstream"),
    ("mirror-sbom-command.yml", "sbom-command"),
    ("mirror-sbom-command-keyless-ghcr.yml", "sbom-command-keyless-ghcr"),
];

/// `(fixture, golden)` for the build specs: cargo, cargo with
/// `sbom.command`, cargo with a build host apart from the test host, and a
/// command build.
const BUILD_FIXTURES: &[(&str, &str)] = &[
    ("mirror-cargo.yml", "mirror-cargo"),
    ("mirror-cargo-sbom-command.yml", "mirror-cargo-sbom-command"),
    ("mirror-cargo-build-runner.yml", "mirror-cargo-build-runner"),
    ("mirror-build-command.yml", "mirror-build-command"),
];

/// Compare `fixture`'s rendering with `tests/golden/<golden>.txt`, or rewrite
/// the golden under `UPDATE_GOLDEN`.
fn assert_matches_golden(fixture: &str, golden: &str) {
    let golden_dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden"));
    let rendered = render_all_masked(fixture);
    let golden_path = golden_dir.join(format!("{golden}.txt"));

    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_dir).unwrap();
        std::fs::write(&golden_path, &rendered).unwrap();
        return;
    }

    let expected = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
        panic!(
            "missing golden {} for {fixture} ({e}); regenerate with UPDATE_GOLDEN=1",
            golden_path.display()
        )
    });
    assert_eq!(
        rendered, expected,
        "{fixture} drifted from its golden — every pinned mirror repo \
         rendering a native spec would see this change"
    );
}

#[test]
fn native_specs_render_byte_identically_to_their_goldens() {
    // The single assertion that protects the pinned mirror corpus: a spec
    // without `containers:` must render exactly the bytes it renders today.
    // Regenerate deliberately with `UPDATE_GOLDEN=1 cargo test -p ocx-mirror`
    // and read the diff before committing it.
    for fixture in NATIVE_FIXTURES {
        assert_matches_golden(fixture, fixture.trim_end_matches(".yml"));
    }
}

#[test]
fn sbom_specs_render_byte_identically_to_their_goldens() {
    for (fixture, golden) in SBOM_FIXTURES {
        assert_matches_golden(fixture, golden);
    }
}

#[test]
fn build_specs_render_byte_identically_to_their_goldens() {
    for (fixture, golden) in BUILD_FIXTURES {
        assert_matches_golden(fixture, golden);
    }
}

/// The lines of the `mirror.yml` section from the `  <from>:` job key up to
/// the `  <to>:` job key.
fn jobs_between<'a>(blob: &'a str, from: &str, to: &str) -> &'a str {
    let workflow = blob
        .split("===== mirror.yml =====\n")
        .nth(1)
        .expect("mirror.yml section");
    let end = workflow
        .find(&format!("\n  {to}:\n"))
        .unwrap_or_else(|| panic!("no job {to}"));
    // Last match before `to`: `on.push` shares the job key's spelling.
    let start = workflow[..end]
        .rfind(&format!("\n  {from}:\n"))
        .unwrap_or_else(|| panic!("no job {from}"));
    &workflow[start..end]
}

#[test]
fn build_goldens_hold_the_prepare_and_test_invariants() {
    // The build job holds no secret, installs no toolchain
    // itself, flattens nothing, and runs on the unit's build host; the test
    // job survives a failed unit.
    for (fixture, _) in BUILD_FIXTURES {
        let blob = render_all_masked(fixture);
        let prepare = jobs_between(&blob, "prepare", "test");
        assert!(!prepare.contains("secrets."), "{fixture}: prepare must hold no secret");
        assert!(!prepare.contains("flatten"), "{fixture}: prepare must not flatten");
        assert!(
            !prepare.contains("rustup"),
            "{fixture}: prepare must not install a toolchain"
        );
        assert!(
            prepare.contains("runs-on: ${{ matrix.runner }}"),
            "{fixture}: prepare must run on the unit's build host"
        );
        // Push downloads each unit by exact name, never by pattern.
        let push = jobs_between(&blob, "push", "notify");
        assert!(
            !push.contains("pattern: bundle-"),
            "{fixture}: push must not download by pattern"
        );
        assert!(
            push.contains(r#"--name "${NAME}""#),
            "{fixture}: push must download by exact name"
        );
        let workflow = blob.split("===== mirror.yml =====\n").nth(1).unwrap();
        let test = &workflow[workflow.find("\n  test:\n").unwrap()..];
        assert!(
            test.contains("!cancelled()"),
            "{fixture}: test must survive a failed unit"
        );
    }
}

#[test]
fn unit_artifact_names_keep_the_jq_interpolation() {
    // The exact-name download builds `bundle-<version>-<slug>` with
    // jq string interpolation; losing the backslashes names a literal artifact.
    let blob = render_all_masked("mirror-cargo-sbom-command.yml");
    assert!(blob.contains(r#""bundle-\(.version)-\(.platform_slug)""#));
}
