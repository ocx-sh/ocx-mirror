# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The OCX Authors
"""Acceptance for the reference pipeline script (`fixtures/reference-pipeline.sh`), run verbatim.

Contract: `system_design_cargo_source_kind.md` § 5.2 and the two § 6 rows labelled
"§ 5.2" (the only executed proof that `plan.json` drives a non-GitHub pipeline).
The script runs through `bash` against the harness registry and the command build
kind (no Rust toolchain), with `BUILD_USER=""` and `HOST_LABELS` set to the
fixture's runner label.

The S21 row (`BUILD_USER` set) needs `sudo` to a second user, so it runs only on a host that
has one: `OCX_TEST_BUILD_USER=ocx-build` (`scripts/s21_container_check.sh` builds such a host in
a container). Every run has the probe's red twin, which drives the same probe with no build
user and `plan.json` left writable.
"""

from __future__ import annotations

import getpass
import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest

from src.build_command import VERSION, Env, failure_reasons, make_env, published_files, tags, write_spec

pytestmark = pytest.mark.requires_posix_shell

SCRIPT = Path(__file__).resolve().parent.parent / "fixtures" / "reference-pipeline.sh"
LABEL = "ubuntu-22.04"  # the runner label write_spec gives every leg
OTHER_PLATFORMS = ("darwin/arm64", "linux/arm64")  # planned next to the host; the first that is not the host goes red

# The operator-owned test step: one passing JUnit file per bundle that exists, named as push reads it.
RUN_TESTS = """#!/usr/bin/env bash
set -eu
# S21 probe, read by the tests below: who this unit is, which push credentials it sees, what it may write.
echo "S21 unit-user=$(id -un)" >&2
echo "S21 credential-vars=$(env | grep -Ec '^(GITHUB_TOKEN|OCX_AUTH_)' || true)" >&2
if (: >> "$1") 2>/dev/null; then echo "S21 plan-write=allowed" >&2; else echo "S21 plan-write=denied" >&2; fi
if [ -w . ]; then echo "S21 cwd-write=allowed" >&2; else echo "S21 cwd-write=denied" >&2; fi
for b in "$2"/bundle-*.tar.xz; do
  [ -e "$b" ] || continue
  id=$(basename "$b" .tar.xz); id=${id#bundle-}
  v=${id%%-*}; s=${id#*-}
  printf '<?xml version="1.0"?><testsuites><testsuite name="%s.%s._native_" tests="1" failures="0"><testcase name="version" classname="%s.%s._native_" time="1.0"/></testsuite></testsuites>' \
    "$v" "$s" "$v" "$s" > "$3/junit-$v-$s-_native_.xml"
done
"""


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


def run_script(
    e: Env,
    spec: Path,
    *,
    labels: str = LABEL,
    path_prefix: str = "",
    build_user: str = "",
    script: Path = SCRIPT,
) -> subprocess.CompletedProcess[str]:
    """Runs the script verbatim from the spec's directory (it finds `./mirror.yml`)."""
    cwd = spec.parent
    run_tests = cwd / "run-tests.sh"
    run_tests.write_text(RUN_TESTS)
    run_tests.chmod(0o755)  # the build user runs it too
    bin_dir = e.tmp / "bin"
    bin_dir.mkdir(exist_ok=True)
    for name, target in (("ocx-mirror", e.mirror.binary), ("ocx", e.ocx)):
        link = bin_dir / name
        if not link.exists():
            link.symlink_to(target.resolve())
    script_env = {
        **e.mirror.env,
        "PATH": f"{path_prefix}{bin_dir}{os.pathsep}{e.mirror.env['PATH']}",
        "HOST_LABELS": labels,
        "BUILD_USER": build_user,
        # Push credentials in the publishing user's environment: S21 says no unit may see them.
        "GITHUB_TOKEN": "s21-push-secret",
        "OCX_AUTH_s21_example_TOKEN": "s21-push-secret",
    }
    if build_user:
        # The build user needs its binaries and the working directory (read only); `plan.json` stays the publisher's.
        script_env["BUILD_PATH"] = f"{bin_dir}{os.pathsep}/usr/local/bin{os.pathsep}/usr/bin{os.pathsep}/bin"
        for d in (cwd, *cwd.parents):
            if d == Path(d.anchor) or d == Path.home():
                break
            d.chmod(d.stat().st_mode | 0o555)
        bin_dir.chmod(0o755)
    return subprocess.run(
        ["bash", str(script)], cwd=cwd, env=script_env, capture_output=True, text=True, encoding="utf-8", check=False
    )


def summary(spec: Path) -> dict:
    return json.loads((spec.parent / "run-summary.json").read_text())


def test_the_script_runs_green_and_publishes_every_planned_pair(env: Env) -> None:
    """§ 5.2 green: `BUILD_USER=""`, every planned pair pushed, exit 0, the built binary in the package."""
    spec = write_spec(env)

    result = run_script(env, spec)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    assert summary(spec)["versions"][0]["status"] == "published"
    assert "bin/fixture-hello" in published_files(env, env.host)
    assert {VERSION, "1", "latest"} <= tags(env)


def test_a_unit_forced_red_is_reported_red_and_publishes_nothing_for_that_unit(env: Env) -> None:
    """§ 5.2 red: one platform's recipe fails -> push still runs, `missing_bundle`, exit non-zero, no cascade."""
    other = next(p for p in OTHER_PLATFORMS if p != env.host)  # a duplicate platform key makes the plan fail (rc 65)
    spec = write_spec(env, platforms=(env.host, other), override={other: "echo recipe-broke >&2; exit 3"})

    result = run_script(env, spec)

    assert result.returncode != 0, f"{result.stdout}\n{result.stderr}"
    row = summary(spec)["versions"][0]
    assert row["status"] == "partial" and row["platforms_pushed"] == [env.host], row
    assert failure_reasons(summary(spec)) == {other: "missing_bundle"}
    published = tags(env)
    assert VERSION in published and not published & {"1", "latest"}, published
    assert not (spec.parent / "bundles" / f"bundle-1.0.0-{other.replace('/', '_')}.tar.xz").exists()


def test_a_host_missing_a_planned_label_exits_64_naming_the_platform_and_label_before_any_unit_runs(env: Env) -> None:
    """§ 5.2 labels: `HOST_LABELS` lacks the leg's runner label -> exit 64, named on stderr, nothing built or pushed."""
    spec = write_spec(env)

    result = run_script(env, spec, labels="some-other-runner")

    assert result.returncode == 64, f"{result.stdout}\n{result.stderr}"
    assert f"{env.host} needs runner label {LABEL}" in result.stderr, result.stderr
    assert not (spec.parent / "work").exists() and not (spec.parent / "bundles").exists()
    assert tags(env) is None


def test_a_failing_jq_exits_65_and_is_not_read_as_nothing_new(env: Env) -> None:
    """R2-04: a `jq` that cannot read the plan must fail the run, never exit 0 as "no new versions"."""
    spec = write_spec(env)
    shim = env.tmp / "failing-jq"
    shim.mkdir()
    (shim / "jq").write_text("#!/bin/sh\necho jq-broke >&2\nexit 5\n")
    (shim / "jq").chmod(0o755)

    result = run_script(env, spec, path_prefix=f"{shim}{os.pathsep}")

    assert result.returncode == 65, f"{result.stdout}\n{result.stderr}"
    assert "jq-broke" in result.stderr, result.stderr
    assert tags(env) is None


def probe(result: subprocess.CompletedProcess[str]) -> dict[str, str]:
    lines = (l.removeprefix("S21 ") for l in result.stderr.splitlines() if l.startswith("S21 "))
    return dict(l.split("=", 1) for l in lines)


def test_the_s21_probe_goes_red_with_no_build_user_and_a_writable_plan(env: Env, tmp_path: Path) -> None:
    """S21 red twin: the same probe sees the publisher, its credentials and a writable `plan.json`."""
    spec = write_spec(env)
    weakened = tmp_path / "weakened.sh"
    text = SCRIPT.read_text()
    assert "chmod 0444 plan.json" in text, "the mutation must land"
    weakened.write_text(text.replace("chmod 0444 plan.json", "true"))

    result = run_script(env, spec, script=weakened)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    seen = probe(result)
    assert seen["unit-user"] == getpass.getuser(), seen
    assert int(seen["credential-vars"]) == 2, seen
    assert seen["plan-write"] == "allowed" and seen["cwd-write"] == "allowed", seen


# Collected only on a host that has the build user, so no lane counts it as a skip.
if os.environ.get("OCX_TEST_BUILD_USER"):
    def test_s21_units_run_as_the_build_user_without_push_credentials_and_cannot_write_plan_json(env: Env) -> None:
        """S21 green: every unit is the build user, sees no push credential, writes neither `plan.json` nor its directory."""
        build_user = os.environ["OCX_TEST_BUILD_USER"]
        assert build_user != getpass.getuser()
        spec = write_spec(env)

        result = run_script(env, spec, build_user=build_user)

        assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
        assert probe(result) == {
            "unit-user": build_user,
            "credential-vars": "0",
            "plan-write": "denied",
            "cwd-write": "denied",
        }, result.stderr
        assert "s21-push-secret" not in result.stdout + result.stderr
        assert (spec.parent / "plan.json").stat().st_mode & 0o222 == 0
        assert summary(spec)["versions"][0]["status"] == "published"
