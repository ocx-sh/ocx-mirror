# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The OCX Authors
"""Acceptance for the `build.command` build kind, end to end (no Rust toolchain).

Contract: `adr_build_legs.md` § Validation (acceptance + Contract rows), BC2 (the
command build step) and L10 (SBOM of a command build); `docs/reference/plan-json.md`
(hand-off layout, rendering rule 9).

A `url_index` spec serves one source tarball from the harness asset server; the
recipe (`fixtures/build-command/src/recipe.sh`) installs one shell-script binary
into `$OCX_MIRROR_BUILD_OUTPUT` and, by the `sbom-mode` file next to it, writes a
CycloneDX document, a foreign one, or nothing to `$OCX_MIRROR_BUILD_SBOM`. Every
test drives plan -> prepare --platform --bundles-dir -> push against the session
zot registry and reads the registry back; signing is key mode with a throwaway key.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
import tarfile
import urllib.request
from collections.abc import Iterator
from pathlib import Path

import pytest

from src.build_command import (
    SOURCE,
    VERSION,
    Env,
    failure_reasons,
    make_env,
    make_plan,
    published_files,
    slug,
    tags,
    write_spec,
)

pytestmark = pytest.mark.requires_posix_shell

BINARY = "bin/fixture-hello"


def other_platform(host: str) -> str:
    """A planned platform next to `host`, never equal to it (a duplicate key is a spec error); the leg that goes red."""
    return next(p for p in ("darwin/arm64", "linux/amd64") if p != host)


@pytest.fixture()
def env(
    mirror_binary: Path,
    ocx_binary: Path,
    zot_registry: str,
    unique_mirror_repo: str,
    asset_server,
    tmp_path: Path,
) -> Iterator[Env]:
    yield make_env(mirror_binary, ocx_binary, zot_registry, unique_mirror_repo, asset_server, tmp_path)


# ---------------------------------------------------------------------------
# Spec, plan, prepare, push
# ---------------------------------------------------------------------------


def prepare(e: Env, spec: Path, plan: Path, platform: str, *, check: bool = True) -> subprocess.CompletedProcess[str]:
    return e.mirror.run(
        "package", "pipeline", "prepare",
        "--spec", str(spec), "--version", VERSION, "--plan", str(plan),
        "--work-dir", str(e.tmp / "work"), "--platform", platform,
        "--bundles-dir", str(e.tmp / "bundles"),
        check=check,
    )  # fmt: skip


def junit(e: Env, platforms: tuple[str, ...]) -> Path:
    directory = e.tmp / "junit"
    directory.mkdir(exist_ok=True)
    for p in platforms:
        suite = f"{VERSION}.{slug(p)}._native_"
        (directory / f"junit-{VERSION}-{slug(p)}-_native_.xml").write_text(
            f'<?xml version="1.0"?><testsuites><testsuite name="{suite}" tests="1" failures="0">'
            f'<testcase name="version" classname="{suite}" time="1.0"/></testsuite></testsuites>'
        )
    return directory


def push(e: Env, spec: Path, plan: Path, platforms: tuple[str, ...]) -> tuple[subprocess.CompletedProcess[str], dict]:
    summary = e.tmp / "run-summary.json"
    result = e.mirror.run(
        "package", "pipeline", "push",
        "--spec", str(spec), "--plan", str(plan),
        "--bundles-dir", str(e.tmp / "bundles"), "--junit-dir", str(junit(e, platforms)),
        "--write-summary", str(summary),
        check=False,
    )  # fmt: skip
    return result, (json.loads(summary.read_text()) if summary.exists() else {})


def build_all_and_push(e: Env, spec: Path, platforms: tuple[str, ...] | None = None):
    platforms = platforms or (e.host,)
    plan = make_plan(e, spec)
    for p in platforms:
        prepare(e, spec, plan, p)
    return push(e, spec, plan, platforms)


# ---------------------------------------------------------------------------
# Reading back
# ---------------------------------------------------------------------------


def sbom_documents(e: Env, platform: str) -> list[dict]:
    """CycloneDX documents attested on `platform`'s manifest (empty when none)."""
    out = e.tmp / "read-sbom.json"
    result = subprocess.run(
        [str(e.ocx), "package", "sbom", "--no-verify", "-p", platform, "--type", "cyclonedx", "-o", str(out),
         f"{e.registry}/{e.repository}:{VERSION}"],
        capture_output=True, text=True, env=e.mirror.env, check=False,
    )  # fmt: skip
    if result.returncode == 79:  # ocx: none found
        return []
    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    return [json.loads(out.read_text())]


# ---------------------------------------------------------------------------
# BC2 / L10: green
# ---------------------------------------------------------------------------


def test_the_command_build_runs_validate_check_plan_prepare_push_and_publishes_the_installed_binary(env: Env) -> None:
    """BC2 / L10: validate, plan, prepare and push exit 0, `build.json` says `command`, the recipe's binary is in the published package."""
    spec = write_spec(env)
    assert env.mirror.run("package", "validate", str(spec)).returncode == 0
    plan = make_plan(env, spec)
    entry = json.loads(plan.read_text())["versions"][0]
    assert entry["platforms"] == [env.host] and "cargo" not in entry

    assert prepare(env, spec, plan, env.host).returncode == 0
    record = json.loads((env.tmp / "bundles" / f"bundle-{VERSION}-{slug(env.host)}-build.json").read_text())
    assert record["kind"] == "command" and "rustc" not in record

    result, summary = push(env, spec, plan, (env.host,))

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    assert summary["versions"][0]["status"] == "published", summary
    assert BINARY in published_files(env, env.host)
    assert {VERSION, "1", "latest"} <= tags(env)


# ---------------------------------------------------------------------------
# BC2: a red leg
# ---------------------------------------------------------------------------


def test_check_plans_a_command_build_spec_and_exits_zero(env: Env) -> None:
    """BC2: `package check` plans a command build (the sync refusal text says so) and exits 0."""
    spec = write_spec(env)

    assert env.mirror.run("package", "check", str(spec), check=False).returncode == 0


def test_a_recipe_failing_on_one_platform_records_missing_bundle_and_withholds_the_cascade(env: Env) -> None:
    """BC2 / G7 red leg: the recipe exits 3 on one planned platform -> prepare 1, push `missing_bundle`, partial, no cascade."""
    other = other_platform(env.host)
    spec = write_spec(env, platforms=(env.host, other), override={other: "echo recipe-broke >&2; exit 3"})
    plan = make_plan(env, spec)
    assert prepare(env, spec, plan, env.host).returncode == 0

    red = prepare(env, spec, plan, other, check=False)
    result, summary = push(env, spec, plan, (env.host, other))

    assert red.returncode == 1 and "recipe-broke" in red.stderr, red.stderr
    assert not (env.tmp / "bundles" / f"bundle-{VERSION}-{slug(other)}.tar.xz").exists()
    assert result.returncode == 1, result.stdout
    row = summary["versions"][0]
    assert row["status"] == "partial" and row["platforms_pushed"] == [env.host], row
    assert failure_reasons(summary) == {other: "missing_bundle"}
    published = tags(env)
    assert VERSION in published and not published & {"1", "latest"}, f"cascade ran for a partial version: {published}"


# ---------------------------------------------------------------------------
# L10: the SBOM of a command build
# ---------------------------------------------------------------------------


def test_a_cyclonedx_file_the_recipe_writes_is_attested_as_the_package_sbom(env: Env) -> None:
    """L10: the document at `OCX_MIRROR_BUILD_SBOM` is attested, not the minimal one."""
    spec = write_spec(env, sbom=True, sbom_mode="cyclonedx")

    result, _ = build_all_and_push(env, spec)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    [document] = sbom_documents(env, env.host)
    assert [c["name"] for c in document["components"]] == ["fixture-hello"], document


def test_a_recipe_that_writes_no_sbom_gets_the_minimal_document_naming_the_source(env: Env) -> None:
    """L10: `sbom: {}` and no file -> the minimal document, carrying the fetched source's sha256."""
    spec = write_spec(env, sbom=True, sbom_mode="none")
    source_hash = hashlib.sha256((env.assets.dir / SOURCE).read_bytes()).hexdigest()

    result, _ = build_all_and_push(env, spec)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    [document] = sbom_documents(env, env.host)
    hashes = [h["content"] for c in document["components"] for h in c.get("hashes", [])]
    assert source_hash in hashes, document["components"]


def test_a_non_cyclonedx_sbom_file_fails_the_leg_and_publishes_nothing(env: Env) -> None:
    """L10 / BC2: an SPDX document at `OCX_MIRROR_BUILD_SBOM` fails the task (1) with no bundle and no publish."""
    spec = write_spec(env, sbom=True, sbom_mode="other")
    plan = make_plan(env, spec)

    red = prepare(env, spec, plan, env.host, check=False)
    result, summary = push(env, spec, plan, (env.host,))

    assert red.returncode == 1, red.stderr
    assert "cyclonedx" in red.stderr.lower(), red.stderr
    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {env.host: "missing_bundle"}
    assert tags(env) is None


# ---------------------------------------------------------------------------
# Contract: a toolchain the build needs is not on the leg when nothing activates it
# ---------------------------------------------------------------------------


def test_a_recipe_needing_a_build_group_tool_fails_on_the_leg_when_nothing_activates_it(env: Env) -> None:
    """Contract: `build.toolchain` unactivated -> the recipe's tool is absent, prepare fails (1), push `missing_bundle`, nothing published."""
    spec = write_spec(env, toolchain=True, command="[sh, -c, ocx-mirror-fixture-build-only-tool]")
    plan = make_plan(env, spec)
    assert json.loads(plan.read_text())["versions"][0]["build"]["requires"] == ["toolchain"]

    red = prepare(env, spec, plan, env.host, check=False)
    result, summary = push(env, spec, plan, (env.host,))

    assert red.returncode == 1, red.stderr
    assert "ocx-mirror-fixture-build-only-tool" in red.stderr, red.stderr
    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {env.host: "missing_bundle"}
    assert tags(env) is None
