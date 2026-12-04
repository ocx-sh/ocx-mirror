# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The OCX Authors
"""Acceptance for SBOMs on mirrored packages (S-001..S-005, S-007, S-008).

Contract source: ``D-7``..``D-10``, ``C-001``..``C-012`` and the verification
rows ``V-01``..``V-08``, ``V-11``, ``V-12``, ``V-24`` of
``plan_signing_dogfood_mirror.md``.

Every test drives the real pipeline (plan, prepare, push) against the session's
zot registry and reads the registry back with the pinned ``ocx``. Signing is
key mode with a throwaway key made in ``tmp_path``, so the suite needs no
Sigstore stack and no Docker. The registry is the witness: a run summary
saying ``published`` proves nothing about whether an SBOM was attested.

**Where the run-time failures are read.** A version whose SBOM cannot be
produced fails per platform: ``run-summary.json`` carries the platform under
``platforms_failed`` with ``exit_code`` 65 and the error slug, and the process
exits non-zero (the run aggregates to 1 under ``on_error: continue``, so the
code asserted is the summary's). Load-time refusals and the ``pipeline sbom``
verb exit 65 themselves.

**Reds.** A case fails on the behaviour it names: an absent attestation, a
wrong document, a failure that did not happen. A flag the plan names that the
binary does not accept yet (``push --sbom-dir``, ``sign --tags``) is refused by
the CLI as an unknown argument; those cases are "red on missing flag" until
the owning pipeline lands the flag.

**YAML.** The locked test environment carries no YAML library, so the rendered
workflow is read by ``_Workflow``: the generated file is regular (two-space
nesting, one key per line), and the reader splits it into jobs, scalar keys and
``run:`` bodies, which is all the assertions need.
"""

from __future__ import annotations

import hashlib
import http.server
import json
import re
import shutil
import os
import subprocess
import tarfile
import threading
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest

from src.helpers import push_stub_ocx_package
from src.mirror_runner import MirrorRunner
from src.signed_index import Key, make_key

FIXTURES = Path(__file__).resolve().parent.parent / "fixtures" / "sbom"
PROBE = FIXTURES / "command_probe.sh"
SILENT = FIXTURES / "command_silent.sh"
INVALID = FIXTURES / "command_invalid.sh"
LOCK_READER = FIXTURES / "command_lock_reader.sh"
TWO_LINES = FIXTURES / "command_two_lines.sh"

VERSION = "1.0.0"
AMD64 = "linux/amd64"
ARM64 = "linux/arm64"
CYCLONEDX = "cyclonedx"
SPDX = "spdx"

#: The mirror refuses loopback for an upstream SBOM and a release-asset spec has no ``trusted_hosts``,
#: so the SBOM URLs name this host and ``HTTP_PROXY`` points it at the local asset server.
UPSTREAM_HOST = "sbom.upstream.test"

#: ocx's attest cap (C-004): a document over it fails the version.
SBOM_CAP_BYTES = 15 * 1024 * 1024

_PLATFORM_FILE = {AMD64: "linux-amd64", ARM64: "linux-arm64"}


def _slug(platform: str) -> str:
    return platform.replace("/", "_")


# ---------------------------------------------------------------------------
# Documents
# ---------------------------------------------------------------------------


def _cdx(marker: str, *, pad: int = 0) -> bytes:
    """A CycloneDX 1.6 document naming ``marker``, padded to ~``pad`` bytes."""
    document: dict[str, Any] = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "serialNumber": f"urn:uuid:{uuid.uuid4()}",
        "version": 1,
        "metadata": {"component": {"type": "application", "name": marker}},
    }
    if pad:
        document["metadata"]["properties"] = [{"name": "pad", "value": "A" * pad}]
    return json.dumps(document).encode()


def _spdx(marker: str) -> bytes:
    return json.dumps(
        {
            "spdxVersion": "SPDX-2.3",
            "SPDXID": "SPDXRef-DOCUMENT",
            "name": marker,
            "dataLicense": "CC0-1.0",
            "documentNamespace": f"https://example.test/{marker}/{uuid.uuid4()}",
            "creationInfo": {
                "created": "2026-01-01T00:00:00Z",
                "creators": ["Tool: fixture"],
            },
            "packages": [],
        }
    ).encode()


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# ---------------------------------------------------------------------------
# Fixtures
# ---------------------------------------------------------------------------


@dataclass
class Env:
    """One test's mirror, signer, registry and the pinned ``ocx``."""

    mirror: MirrorRunner
    ocx: Path
    registry: str
    repository: str
    key: Key
    asset_server: Any
    tmp: Path

    @property
    def target(self) -> str:
        return f"{self.registry}/{self.repository}"

    def upstream(self, path: str) -> str:
        """URL of a served asset under a public-looking host, reached through ``_UpstreamProxy``."""
        return f"http://{UPSTREAM_HOST}/{path}"


def _upstream_proxy(assets) -> http.server.HTTPServer:
    """A forward proxy answering every ``GET http://<any host>/<path>`` from the asset server."""

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            path = urllib.parse.urlparse(self.path).path
            try:
                with urllib.request.urlopen(f"{assets.base_url}{path}") as upstream:
                    status, body = upstream.status, upstream.read()
            except urllib.error.HTTPError as error:
                status, body = error.code, b""
            self.send_response(status)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args: Any) -> None:
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


@pytest.fixture()
def env(
    mirror_binary: Path,
    ocx_binary: Path,
    zot_registry: str,
    unique_mirror_repo: str,
    asset_server,
    tmp_path: Path,
) -> Iterator[Env]:
    """A mirror runner wired to a local zot, a throwaway signing key and the pinned toolchain ocx.

    ``OCX_BINARY_PIN`` names the toolchain ``ocx`` (``OCX_COMMAND``) carrying ``--sbom`` / ``attest``: an
    older one on ``PATH`` would fail on a flag and read as a mirror bug.
    """
    work = tmp_path / "mirror-work"
    work.mkdir()
    runner = MirrorRunner(mirror_binary, zot_registry, work)
    runner.env["OCX_BINARY_PIN"] = str(ocx_binary)
    runner.env["OCX_HOME"] = str(tmp_path / "ocx-home")
    runner.env["OCX_NO_PROJECT"] = "1"
    key = make_key(tmp_path / "keys")
    runner.env["MIRROR_KEY_PASSPHRASE"] = key.password
    proxy = _upstream_proxy(asset_server)
    runner.env["HTTP_PROXY"] = f"http://127.0.0.1:{proxy.server_address[1]}"
    runner.env["NO_PROXY"] = "127.0.0.1,localhost"
    yield Env(
        runner,
        ocx_binary,
        zot_registry,
        unique_mirror_repo,
        key,
        asset_server,
        tmp_path,
    )
    proxy.shutdown()


# ---------------------------------------------------------------------------
# Spec
# ---------------------------------------------------------------------------


def _sign_block(key: Key) -> str:
    return (
        "sign:\n"
        "  key:\n"
        f"    ref: file://{key.private}\n"
        "    passphrase: env://MIRROR_KEY_PASSPHRASE\n"
    )


def _command_block(script: Path, *, extra: str = "") -> str:
    # json.dumps: a Windows path's backslashes are escapes in a YAML double-quoted scalar.
    return f"sbom:\n  command: [\"sh\", {json.dumps(str(script))}]\n{extra}"


def _spec(
    e: Env,
    *,
    sbom: str | None,
    platforms: tuple[str, ...] = (AMD64,),
    version_sbom: str | dict | None = None,
    extra_assets: dict[str, bytes] | None = None,
    sign: bool = True,
    dependency: str | None = None,
    name: str = "mirror.yml",
) -> Path:
    """Write a url-index spec for a one-version ``tool`` mirror and its assets.

    ``extra_assets`` are extra release assets of the version (an SBOM among
    them); ``version_sbom`` is the url-index version's ``sbom`` value (a URL
    string or a ``{url, sha256}`` dict). ``sbom`` is the raw ``sbom:`` block or
    ``None`` for a spec that never heard of SBOMs.
    """
    assets = e.asset_server
    names: dict[str, str] = {}
    for platform in platforms:
        binary = f"tool_{_slug(platform)}"
        (assets.dir / binary).write_text(f"#!/bin/sh\necho tool {platform}\n")
        names[binary] = assets.url(binary)
    for asset, data in (extra_assets or {}).items():
        (assets.dir / asset).write_bytes(data)
        names[asset] = e.upstream(asset)

    # The SBOM host is plain http: the mirror fetches it only when a sha256 pins the document.
    def _line(name: str, url: str) -> str:
        if name in (extra_assets or {}):
            pin = _sha256(extra_assets[name])
            return f'        "{name}": {{url: "{url}", sha256: "{pin}"}}'
        return f'        "{name}": "{url}"'

    asset_lines = "\n".join(_line(n, u) for n, u in names.items())
    version_sbom_yaml = ""
    if isinstance(version_sbom, str):
        pin = _sha256((assets.dir / version_sbom.rsplit("/", 1)[1]).read_bytes())
        version_sbom_yaml = f'      sbom: {{url: "{version_sbom}", sha256: "{pin}"}}\n'
    elif isinstance(version_sbom, dict):
        version_sbom_yaml = f'      sbom: {{url: "{version_sbom["url"]}", sha256: "{version_sbom["sha256"]}"}}\n'
    patterns = "\n".join(f'  "{p}":\n    - "^tool_{_slug(p)}$"' for p in platforms)
    legs = "\n".join(
        f'  "{p}":\n    runner: ubuntu-22.04\n    containers:\n      - image: ubuntu:24.04\n'
        f'    tests:\n      - name: version\n        command: "tool --version"'
        for p in platforms
    )

    metadata: dict[str, Any] = {"type": "bundle", "version": 1}
    if dependency:
        metadata["dependencies"] = [
            {"identifier": dependency, "name": "dep", "visibility": "private"}
        ]
    spec_dir = e.tmp / "spec"
    spec_dir.mkdir(exist_ok=True)
    (spec_dir / "metadata.json").write_text(json.dumps(metadata))

    spec = spec_dir / name
    spec.write_text(
        f"""name: tool
target:
  registry: "{e.registry}"
  repository: "{e.repository}"
source:
  type: url_index
  versions:
    "{VERSION}":
      assets:
{asset_lines}
{version_sbom_yaml}assets:
{patterns}
asset_type:
  type: binary
  name: tool
metadata:
  default: metadata.json
cascade: true
versions:
  min: "{VERSION}"
platforms:
{legs}
tests:
  - name: version
    command: "tool --version"
ocx_mirror:
  rev: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
{_sign_block(e.key) if sign else ""}{sbom or ""}"""
    )
    return spec


# ---------------------------------------------------------------------------
# Driving the pipeline
# ---------------------------------------------------------------------------


@dataclass
class Prepared:
    version: str
    work: Path
    plan: Path
    bundles: Path
    junit: Path


def _junit(version: str, platform: str) -> str:
    slug = _slug(platform)
    suite = f"ocx-mirror.tool.{slug}.ubuntu_24_04"
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="{suite}" tests="1" failures="0" errors="0" skipped="0"
             timestamp="2026-05-13T10:00:00Z" time="1.0">
    <properties>
      <property name="ocx.version" value="{version}"/>
      <property name="ocx.platform" value="{platform}"/>
      <property name="ocx.image" value="ubuntu:24.04"/>
    </properties>
    <testcase name="version" classname="{suite}" time="1.0"/>
  </testsuite>
</testsuites>"""


def _prepare(
    e: Env, spec: Path, platforms: tuple[str, ...] = (AMD64,), tag: str = "prepared"
) -> Prepared:
    """plan -> prepare -> flatten, exactly the layout ``push`` and ``sbom`` read."""
    work = e.tmp / tag
    junit = work / "junit"
    bundles = work / "bundles"
    junit.mkdir(parents=True)
    bundles.mkdir()
    plan = work / "plan.json"
    plan.write_text(
        e.mirror.run(
            "package", "pipeline", "plan", "--spec", str(spec), "--format", "json"
        ).stdout
    )
    version = json.loads(plan.read_text())["versions"][0]["version"]
    e.mirror.run(
        "package",
        "pipeline",
        "prepare",
        "--spec",
        str(spec),
        "--version",
        version,
        "--work-dir",
        str(work),
        "--plan",
        str(plan),
    )
    for platform in platforms:
        prepared = work / version.replace("+", "_") / _slug(platform)
        shutil.copy(
            prepared / "bundle.tar.xz",
            bundles / f"bundle-{version}-{_slug(platform)}.tar.xz",
        )
        shutil.copy(
            prepared / "metadata.json",
            bundles / f"bundle-{version}-{_slug(platform)}-metadata.json",
        )
        # The asset digest the minimal SBOM hashes: the CI matrix step ships it beside the bundle (only for a spec with `sbom:`).
        if (prepared / "bundle.asset-sha256.json").exists():
            shutil.copy(
                prepared / "bundle.asset-sha256.json",
                bundles / f"bundle-{version}-{_slug(platform)}.asset-sha256.json",
            )
        (junit / f"junit-{version}-{_slug(platform)}-ubuntu_24_04.xml").write_text(
            _junit(version, platform)
        )
    return Prepared(version, work, plan, bundles, junit)


def _push(
    e: Env,
    spec: Path,
    prepared: Prepared,
    *extra: str,
) -> tuple[subprocess.CompletedProcess[str], dict]:
    """``pipeline push`` over ``prepared``; never ``check`` (callers assert the outcome)."""
    summary_path = prepared.work / "run-summary.json"
    result = e.mirror.run(
        "package",
        "pipeline",
        "push",
        "--spec",
        str(spec),
        "--junit-dir",
        str(prepared.junit),
        "--bundles-dir",
        str(prepared.bundles),
        "--write-summary",
        str(summary_path),
        "--plan",
        str(prepared.plan),
        *extra,
        check=False,
    )
    summary = json.loads(summary_path.read_text()) if summary_path.exists() else {}
    return result, summary


def _sbom_verb(
    e: Env, spec: Path, prepared: Prepared, out: Path, *extra: str
) -> subprocess.CompletedProcess[str]:
    return e.mirror.run(
        "package",
        "pipeline",
        "sbom",
        "--spec",
        str(spec),
        "--bundles-dir",
        str(prepared.bundles),
        "--out-dir",
        str(out),
        "--version",
        prepared.version,
        "--plan",
        str(prepared.plan),
        *extra,
        check=False,
    )


def _publish(e: Env, spec: Path, platforms: tuple[str, ...] = (AMD64,), *extra: str):
    prepared = _prepare(e, spec, platforms)
    result, summary = _push(e, spec, prepared, *extra)
    return prepared, result, summary


def _failures(summary: dict) -> list[dict]:
    return summary["versions"][0]["platforms_failed"] if summary else []


# ---------------------------------------------------------------------------
# Reading the registry back
# ---------------------------------------------------------------------------


def _ocx(e: Env, *args: str) -> subprocess.CompletedProcess[str]:
    env = dict(e.mirror.env)
    return subprocess.run(
        [str(e.ocx), "--format", "json", *args],
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )


def _ref(e: Env, tag: str = VERSION) -> str:
    return f"{e.target}:{tag}"


def _attestations(e: Env, platform: str = AMD64, tag: str = VERSION) -> list[str]:
    """Kinds (``cyclonedx`` / ``spdx``) of the SBOM attestations on one platform manifest.

    ``--no-verify`` lists attached documents without checking signatures: that
    is the question "is anything attested", kept apart from "does it verify"
    (``_verify_attestation``). Exit 79 is ocx's "none found".
    """
    result = _ocx(e, "package", "sbom", "--no-verify", "-p", platform, _ref(e, tag))
    if result.returncode == 79:
        return []
    assert result.returncode == 0, (
        f"`ocx package sbom` failed unexpectedly: {result.stdout}\n{result.stderr}"
    )
    kinds = []
    for entry in json.loads(result.stdout)["attestations"]:
        predicate = entry["predicate_type"].lower()
        # Under --no-verify the listing also carries the signature bundles the
        # push wrote (predicate "https://sigstore.dev/cosign/sign/v1"); only
        # SBOM kinds count here.
        if "cyclonedx" in predicate:
            kinds.append(CYCLONEDX)
        elif "spdx" in predicate:
            kinds.append(SPDX)
    return kinds


def _document(e: Env, kind: str, platform: str = AMD64, tag: str = VERSION) -> bytes:
    """The attested document's bytes, exactly as attached."""
    out = e.tmp / f"read-{kind}-{_slug(platform)}-{uuid.uuid4().hex[:6]}"
    result = _ocx(
        e,
        "package",
        "sbom",
        "--no-verify",
        "-p",
        platform,
        "--type",
        kind,
        "-o",
        str(out),
        _ref(e, tag),
    )
    assert result.returncode == 0, (
        f"no {kind} document on {platform}: {result.stdout}\n{result.stderr}"
    )
    return out.read_bytes()


def _verify_attestation(
    e: Env, kind: str, platform: str = AMD64
) -> subprocess.CompletedProcess[str]:
    return _ocx(
        e,
        "package",
        "verify",
        _ref(e),
        "-p",
        platform,
        "--key",
        str(e.key.public),
        "--attestation",
        "--type",
        kind,
    )


def _property(document: dict, name: str) -> str | None:
    for item in document.get("metadata", {}).get("properties", []):
        if item["name"] == name:
            return item["value"]
    return None


def _failed_with(
    result: subprocess.CompletedProcess[str], summary: dict, platform: str, slug: str
) -> dict:
    """The failure row of ``platform`` with exit 65 and ``slug``; asserts it exists.

    An empty summary means the push never ran (the CLI refused an argument),
    so the refusal is shown instead of a summary that is not there.
    """
    rows = [f for f in _failures(summary) if f["platform"] == platform]
    assert rows, (
        f"{platform} did not fail (push rc={result.returncode}); summary: {json.dumps(summary)[:500]}"
        f"\nstderr: {result.stderr.strip()[-400:]}"
    )
    assert rows[0].get("exit_code") == 65, rows[0]
    assert rows[0]["reason"] == slug, rows[0]
    return rows[0]


def _fails_65(e: Env, spec: Path) -> tuple[str, str]:
    """Run plan, prepare and push; return ``(stage, output)`` of the SBOM failure.

    An ambiguous SBOM is resolved in the plan (C-003): the version is dropped
    from ``plan.json`` and the error is logged, so nothing is prepared or
    pushed (stage ``plan``). A version that still reaches ``push`` must fail
    its platform with 65 ``sbom_ambiguous``; neither outcome passes silently.
    """
    plan = e.mirror.run(
        "package",
        "pipeline",
        "plan",
        "--spec",
        str(spec),
        "--format",
        "json",
        check=False,
    )
    if plan.returncode != 0:
        assert plan.returncode == 65, f"plan rc={plan.returncode}: {plan.stderr}"
        return "plan", plan.stdout + plan.stderr
    if not json.loads(plan.stdout)["versions"]:
        assert "ERROR" in plan.stderr, plan.stderr
        return "plan", plan.stderr
    prepared = _prepare(e, spec)
    result, summary = _push(e, spec, prepared)
    _failed_with(result, summary, AMD64, "sbom_ambiguous")
    return "push", result.stdout + result.stderr


# ---------------------------------------------------------------------------
# S-001 / V-01 - upstream SBOM through url-index
# ---------------------------------------------------------------------------


def test_url_index_sbom_is_attested_per_platform_and_equals_the_upstream_asset(
    env: Env,
) -> None:
    """S-001 / V-01 green: every platform carries the upstream document, verifiable with the signer's key.

    Byte equality, not a parsed comparison: D-10 attests an upstream document
    with no OCX dependencies untouched, and a re-serialisation would be a
    change nobody asked for.
    """
    upstream = _cdx("upstream-tool")
    env.asset_server.dir.joinpath("tool.cdx.json").write_bytes(upstream)
    spec = _spec(
        env,
        sbom="sbom: {}\n",
        platforms=(AMD64, ARM64),
        version_sbom={
            "url": env.upstream("tool.cdx.json"),
            "sha256": _sha256(upstream),
        },
    )

    _, result, summary = _publish(env, spec, (AMD64, ARM64))

    assert result.returncode == 0, result.stderr
    for platform in (AMD64, ARM64):
        assert _attestations(env, platform) == [CYCLONEDX], (
            f"{platform} carries no CycloneDX attestation"
        )
        assert _document(env, CYCLONEDX, platform) == upstream
        verified = _verify_attestation(env, CYCLONEDX, platform)
        assert verified.returncode == 0, (
            f"{platform}: {verified.stdout}\n{verified.stderr}"
        )
    assert summary["versions"][0]["sbom_sources"] == {
        AMD64: "upstream",
        ARM64: "upstream",
    }


def test_url_index_sbom_with_a_wrong_sha256_fails_the_version_and_attests_nothing(
    env: Env,
) -> None:
    """S-001 / V-01 red: the sha256 differs from the document's, so the platform fails 65.

    Same spec as the green case above with one property changed, so the only
    thing that can turn it red is the digest check.
    """
    upstream = _cdx("upstream-tool")
    env.asset_server.dir.joinpath("tool.cdx.json").write_bytes(upstream)
    spec = _spec(
        env,
        sbom="sbom: {}\n",
        version_sbom={
            "url": env.upstream("tool.cdx.json"),
            "sha256": _sha256(b"not the document"),
        },
    )

    _, result, summary = _publish(env, spec)

    _failed_with(result, summary, AMD64, "sbom_digest_mismatch")
    assert result.returncode != 0
    assert _attestations(env) == []


@pytest.mark.parametrize(
    ("document", "slug"),
    [
        pytest.param(
            _cdx("big", pad=SBOM_CAP_BYTES + 1024), "sbom_too_large", id="over-15-MiB"
        ),
        pytest.param(
            b'{"hello": "world"}', "sbom_invalid", id="neither-cyclonedx-nor-spdx"
        ),
    ],
)
def test_an_unusable_upstream_sbom_fails_the_platform_with_65(
    env: Env, document: bytes, slug: str
) -> None:
    """S-001 / V-01: a document over the cap or in no accepted format fails 65 and nothing is attested."""
    env.asset_server.dir.joinpath("tool.cdx.json").write_bytes(document)
    spec = _spec(
        env, sbom="sbom: {}\n", version_sbom=env.upstream("tool.cdx.json")
    )

    _, result, summary = _publish(env, spec)

    _failed_with(result, summary, AMD64, slug)
    assert result.returncode != 0
    assert _attestations(env) == []


def test_an_upstream_spdx_document_is_attested_as_spdx(env: Env) -> None:
    """S-001 / V-01 green pair of the 'neither format' red: SPDX 2.x is accepted and attested unchanged."""
    upstream = _spdx("upstream-tool")
    env.asset_server.dir.joinpath("tool.spdx.json").write_bytes(upstream)
    spec = _spec(
        env, sbom="sbom: {}\n", version_sbom=env.upstream("tool.spdx.json")
    )

    _, result, _ = _publish(env, spec)

    assert result.returncode == 0, result.stderr
    assert _attestations(env) == [SPDX]
    assert _document(env, SPDX) == upstream


# ---------------------------------------------------------------------------
# S-002 / V-02 - upstream SBOM through `sbom.assets`
# ---------------------------------------------------------------------------

_ASSET_SBOMS = {
    "sbom-amd64.cdx.json": _cdx("for-amd64"),
    "sbom-arm64.cdx.json": _cdx("for-arm64"),
}
_DEFAULT_ONLY = "sbom:\n  assets:\n    default: ['^sbom-amd64\\.cdx\\.json$']\n"
_WITH_OVERRIDE = (
    _DEFAULT_ONLY + "    platforms:\n      linux/arm64: ['^sbom-arm64\\.cdx\\.json$']\n"
)


def test_a_platform_override_gives_each_platform_its_own_upstream_document(
    env: Env,
) -> None:
    """S-002 / V-02 green: `sbom.assets.platforms` replaces `default` for that platform."""
    spec = _spec(
        env, sbom=_WITH_OVERRIDE, platforms=(AMD64, ARM64), extra_assets=_ASSET_SBOMS
    )

    _, result, _ = _publish(env, spec, (AMD64, ARM64))

    assert result.returncode == 0, result.stderr
    assert _document(env, CYCLONEDX, AMD64) == _ASSET_SBOMS["sbom-amd64.cdx.json"]
    assert _document(env, CYCLONEDX, ARM64) == _ASSET_SBOMS["sbom-arm64.cdx.json"]


def test_without_the_override_arm64_carries_the_default_document(env: Env) -> None:
    """S-002 / V-02 red: with `default` alone, arm64 gets the amd64 document, not its own asset.

    This is the half that shows the green case's comparison can fail: the
    arm64 asset exists, and its bytes are asserted not to be what was attached.
    """
    spec = _spec(
        env, sbom=_DEFAULT_ONLY, platforms=(AMD64, ARM64), extra_assets=_ASSET_SBOMS
    )

    _, result, _ = _publish(env, spec, (AMD64, ARM64))

    assert result.returncode == 0, result.stderr
    arm64 = _document(env, CYCLONEDX, ARM64)
    assert arm64 == _ASSET_SBOMS["sbom-amd64.cdx.json"]
    assert arm64 != _ASSET_SBOMS["sbom-arm64.cdx.json"]


def test_two_assets_matching_sbom_assets_fail_the_platform_naming_both(
    env: Env,
) -> None:
    """S-002 / V-02: a regex matching two release assets is ambiguous: 65, both names in the message."""
    spec = _spec(
        env,
        sbom="sbom:\n  assets:\n    default: ['^sbom-.*\\.cdx\\.json$']\n",
        extra_assets=_ASSET_SBOMS,
    )

    stage, output = _fails_65(env, spec)

    assert "sbom-amd64.cdx.json" in output and "sbom-arm64.cdx.json" in output, output
    if stage == "push":
        assert _attestations(env) == []


def test_a_url_index_sbom_and_an_sbom_assets_match_for_one_platform_fail_65(
    env: Env,
) -> None:
    """S-002 / V-02: two upstream SBOMs for one platform is an error, never a pick."""
    spec = _spec(
        env,
        sbom=_DEFAULT_ONLY,
        extra_assets=_ASSET_SBOMS,
        version_sbom=env.upstream("sbom-amd64.cdx.json"),
    )

    stage, output = _fails_65(env, spec)

    assert "two upstream SBOMs" in output, output
    if stage == "push":
        assert _attestations(env) == []


def test_a_windows_path_survives_the_spec_block_and_the_probe_document(tmp_path: Path) -> None:
    """Backslashes are escapes in a YAML double-quoted scalar and in JSON: both writers must escape them."""
    windows_path = Path("D:\\a\\_temp\\command_probe.sh")
    block = _command_block(windows_path)
    # YAML's double-quoted scalar takes JSON's escapes, so a JSON parse is the Linux-side proxy for the YAML parse.
    command = json.loads(block.split("command: ", 1)[1].splitlines()[0])
    assert command == ["sh", str(windows_path)]

    tricky = 'D:\\a\\_temp\\"lock"'
    # The probe echoes OCX_MIRROR_SBOM_LOCK verbatim as `probe:lock`. The environment is inherited so the
    # child starts on Windows too (a bare PATH drops SYSTEMROOT, which Git for Windows' sh can need).
    out = tmp_path / "probe.cdx.json"
    subprocess.run(
        ["sh", str(PROBE)],
        env={
            **os.environ,
            "OCX_MIRROR_SBOM_OUTPUT": str(out),
            "OCX_MIRROR_SBOM_LOCK": tricky,
        },
        check=True,
    )
    document = json.loads(out.read_text())
    assert _property(document, "probe:lock") == tricky


# ---------------------------------------------------------------------------
# S-003 / V-03, V-04, V-05 - SBOM from a command
# ---------------------------------------------------------------------------


def _out_document(out: Path, prepared: Prepared, platform: str = AMD64) -> Path:
    # The directory is the prepared (build-stamped) version, not the source version.
    return out / prepared.version / f"{_PLATFORM_FILE[platform]}.cdx.json"


def test_the_sbom_verb_runs_the_command_per_platform_into_the_out_dir(env: Env) -> None:
    """S-003 / V-03: `pipeline sbom` writes `<out>/<version>/<os>-<arch>.cdx.json` for every bundle.

    The `<os>-<arch>` file name is the plan's C-006 layout: the branch's help says
    only `<version>/<platform>.cdx.json` and builds no path in code yet.
    """
    spec = _spec(env, sbom=_command_block(PROBE), platforms=(AMD64, ARM64))
    prepared = _prepare(env, spec, (AMD64, ARM64))
    out = env.tmp / "sbom-out"

    result = _sbom_verb(env, spec, prepared, out)

    assert result.returncode == 0, result.stderr
    for platform in (AMD64, ARM64):
        document = json.loads(_out_document(out, prepared, platform).read_text())
        assert document["bomFormat"] == "CycloneDX"
        assert _property(document, "probe:platform") == platform


def test_a_command_sbom_is_attested_by_the_push_with_source_command(env: Env) -> None:
    """S-003 / V-03: sbom verb, then `push --sbom-dir` -> attested, verifies, `ocx-mirror:sbom-source = command`.

    The source property is written by the push, not by the command (C-009): the
    probe script never writes it.
    """
    spec = _spec(env, sbom=_command_block(PROBE))
    prepared = _prepare(env, spec)
    out = env.tmp / "sbom-out"
    assert _sbom_verb(env, spec, prepared, out).returncode == 0

    result, summary = _push(env, spec, prepared, "--sbom-dir", str(out))

    assert result.returncode == 0, result.stderr
    assert _attestations(env) == [CYCLONEDX]
    document = json.loads(_document(env, CYCLONEDX))
    assert _property(document, "ocx-mirror:sbom-source") == "command"
    assert _property(document, "probe:platform") == AMD64, (
        "the command's own properties are kept"
    )
    assert _verify_attestation(env, CYCLONEDX).returncode == 0
    assert summary["versions"][0]["sbom_sources"] == {AMD64: "command"}


def test_the_sbom_verb_hands_the_command_a_lock_path_that_opens_from_its_cwd(
    env: Env,
) -> None:
    """The CI step passes `--plan plan.json`, `--bundles-dir` and `--out-dir` relative; the command runs in the content dir.

    An env (PyPI) leg carries the plan's `pylock`, resolved against the plan's
    directory. A relative path reaching the child resolves against ITS cwd and
    does not exist there.
    """
    spec = _spec(env, sbom=_command_block(LOCK_READER))
    prepared = _prepare(env, spec)
    work = prepared.work
    (work / "locks").mkdir()
    (work / "locks" / "pylock.tool.toml").write_text("lock-version = '1.0'\n")
    plan = json.loads(prepared.plan.read_text())
    plan["versions"][0]["pylock"] = "locks/pylock.tool.toml"
    prepared.plan.write_text(json.dumps(plan))

    env_bundles = work / "env-bundles"
    version_dir = env_bundles / prepared.version
    version_dir.mkdir(parents=True)
    (version_dir / "metadata.json").write_text("{}")
    payload = version_dir / "payload.txt"
    payload.write_text("x")
    with tarfile.open(version_dir / "layer.tar.gz", "w:gz") as layer:
        layer.add(payload, arcname="payload.txt")
    (version_dir / "env-manifest.json").write_text(
        json.dumps(
            {
                "version": prepared.version,
                "envs": [
                    {
                        "platform_slug": _slug(AMD64),
                        "platform": AMD64,
                        "metadata_path": "metadata.json",
                        "layers": [
                            {
                                "wheel_repository": "pkg/wheel",
                                "digest": "sha256:" + "0" * 64,
                                "path": "layer.tar.gz",
                                "package_name": "pkg",
                                "wheel_sha256": "0" * 64,
                            }
                        ],
                    }
                ],
            }
        )
    )

    cwd = env.mirror.temp_dir

    def relative(path: Path) -> str:
        return os.path.relpath(path, cwd)

    result = env.mirror.run(
        "package",
        "pipeline",
        "sbom",
        "--spec",
        str(spec),
        "--bundles-dir",
        relative(env_bundles),
        "--out-dir",
        relative(work / "sbom-rel"),
        "--version",
        prepared.version,
        "--plan",
        relative(prepared.plan),
        check=False,
    )

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    assert _out_document(work / "sbom-rel", prepared).is_file()


def test_a_failed_sbom_command_reports_the_last_stderr_line(env: Env) -> None:
    """The failure summary is one line but keeps the decisive end of the stderr tail, not its first progress line."""
    spec = _spec(env, sbom=_command_block(TWO_LINES))
    prepared = _prepare(env, spec)

    result = _sbom_verb(env, spec, prepared, env.tmp / "sbom-out")

    assert result.returncode != 0, f"{result.stdout}\n{result.stderr}"
    assert "decisive: the generator failed here" in result.stderr, result.stderr


def test_a_command_that_writes_no_document_fails_65_and_writes_nothing(
    env: Env,
) -> None:
    """S-003 / V-04 red: exit 0 and no file is a failed run, with the message the plan names."""
    spec = _spec(env, sbom=_command_block(SILENT))
    prepared = _prepare(env, spec)
    out = env.tmp / "sbom-out"

    result = _sbom_verb(env, spec, prepared, out)

    assert result.returncode == 65, f"{result.stdout}\n{result.stderr}"
    assert "wrote no document" in result.stderr, result.stderr
    assert not _out_document(out, prepared).exists()


def test_a_command_that_writes_invalid_cyclonedx_fails_65(env: Env) -> None:
    """S-003 / V-05 red: a document that is not CycloneDX 1.5-1.7 fails the run, naming the format."""
    spec = _spec(env, sbom=_command_block(INVALID))
    prepared = _prepare(env, spec)
    out = env.tmp / "sbom-out"

    result = _sbom_verb(env, spec, prepared, out)

    assert result.returncode == 65, f"{result.stdout}\n{result.stderr}"
    assert "not CycloneDX 1.5–1.7 JSON" in result.stderr, result.stderr


def test_a_push_without_the_command_output_fails_65_and_never_attests_a_minimal_sbom(
    env: Env,
) -> None:
    """S-003 / C-009 / V-04: a spec with `sbom.command` and an empty `--sbom-dir` broke the job contract.

    The registry is asked: a fall-through to the minimal generator (docket 7)
    would leave a CycloneDX attestation here.
    """
    spec = _spec(env, sbom=_command_block(PROBE))
    prepared = _prepare(env, spec)
    empty = env.tmp / "sbom-empty"
    empty.mkdir()

    result, summary = _push(env, spec, prepared, "--sbom-dir", str(empty))

    _failed_with(result, summary, AMD64, "sbom_command_failed")
    assert result.returncode != 0
    assert _attestations(env) == []


def test_a_push_refuses_an_invalid_document_from_the_sbom_dir(env: Env) -> None:
    """S-003 / C-009 / V-05: the `--sbom-dir` file is untrusted input; invalid CycloneDX fails 65, nothing attested."""
    spec = _spec(env, sbom=_command_block(PROBE))
    prepared = _prepare(env, spec)
    sbom_dir = env.tmp / "sbom-bad"
    (sbom_dir / prepared.version).mkdir(parents=True)
    (sbom_dir / prepared.version / "linux-amd64.cdx.json").write_text('{"hello": "world"}')

    result, summary = _push(env, spec, prepared, "--sbom-dir", str(sbom_dir))

    _failed_with(result, summary, AMD64, "sbom_invalid")
    assert result.returncode != 0
    assert _attestations(env) == []


def test_the_command_sees_only_the_allowlisted_environment_and_the_six_variables(
    env: Env,
) -> None:
    """S-003 / C-005: no token reaches the command; the OCX_MIRROR_SBOM_* variables name this bundle.

    The mirror process is given secret-looking variables; the probe reports
    the names it can see. `HOME` must not be the caller's (a credential file
    there would be reachable), and OUTPUT must not exist yet.
    """
    for name in ("GITHUB_TOKEN", "OCX_AUTH_ZOT_TOKEN", "SENTINEL_SECRET"):
        env.mirror.env[name] = "sentinel-must-not-leak"
    spec = _spec(env, sbom=_command_block(PROBE))
    prepared = _prepare(env, spec)
    out = env.tmp / "sbom-out"

    result = _sbom_verb(env, spec, prepared, out)

    assert result.returncode == 0, result.stderr
    document = json.loads(_out_document(out, prepared).read_text())
    seen = {
        item["name"].removeprefix("probe:"): item["value"]
        for item in document["metadata"]["properties"]
    }
    assert seen["leaked"] == "", f"the command could read: {seen['leaked']}"
    assert seen["home"] != env.mirror.env["HOME"]
    assert seen["package"] == env.target
    assert seen["version"] == prepared.version
    assert seen["platform"] == AMD64
    assert seen["lock"] == "<unset>", "OCX_MIRROR_SBOM_LOCK is for PyPI sources only"
    assert Path(seen["output"]).is_absolute()
    assert seen["output-existed-before"] == "no"
    assert Path(seen["content"]).is_absolute()
    assert Path(seen["cwd"]).resolve() == Path(seen["content"]).resolve(), (
        "the working directory is the extracted package content"
    )


def test_the_env_probe_reports_a_leaked_variable(tmp_path: Path) -> None:
    """S-003 / C-005 harness proof: the probe can see a leak, so a clean report above means something."""
    out = tmp_path / "out.cdx.json"
    subprocess.run(
        ["sh", str(PROBE)],
        env={
            "PATH": "/usr/bin:/bin",
            "GITHUB_TOKEN": "x",
            "OCX_MIRROR_SBOM_OUTPUT": str(out),
        },
        check=True,
    )
    properties = json.loads(out.read_text())["metadata"]["properties"]
    assert {"name": "probe:leaked", "value": "GITHUB_TOKEN,"} in properties


# ---------------------------------------------------------------------------
# S-004 / V-06 - the minimal generator
# ---------------------------------------------------------------------------


def test_the_minimal_sbom_names_ocx_mirror_and_hashes_the_assets(env: Env) -> None:
    """S-004 / V-06 green: `sbom: {}` -> generated document, producer ocx-mirror, asset SHA-256 components."""
    spec = _spec(env, sbom="sbom: {}\n")
    asset_hash = _sha256((env.asset_server.dir / "tool_linux_amd64").read_bytes())

    _, result, summary = _publish(env, spec)

    assert result.returncode == 0, result.stderr
    assert _attestations(env) == [CYCLONEDX]
    document = json.loads(_document(env, CYCLONEDX))
    tool_names = [c["name"] for c in document["metadata"]["tools"]["components"]]
    assert "ocx-mirror" in tool_names, document["metadata"]
    assert _property(document, "ocx-mirror:sbom-source") == "generated"
    hashes = [
        h["content"]
        for c in document["components"]
        for h in c.get("hashes", [])
        if h["alg"] == "SHA-256"
    ]
    assert asset_hash in hashes, (
        f"no component carries the asset's SHA-256 {asset_hash}: {document['components']}"
    )
    assert _verify_attestation(env, CYCLONEDX).returncode == 0
    assert summary["versions"][0]["sbom_sources"] == {AMD64: "generated"}


def test_an_sbom_block_without_sign_is_refused_at_load_with_65(env: Env) -> None:
    """S-004 / V-06 red: `sbom:` needs a `sign:` block, because every SBOM is attested with that signer."""
    spec = _spec(env, sbom="sbom: {}\n", sign=False)

    result = env.mirror.run("package", "validate", str(spec), check=False)

    assert result.returncode == 65, f"{result.stdout}\n{result.stderr}"
    assert "sbom: needs a sign: block" in result.stderr, result.stderr


def test_the_same_spec_with_a_sign_block_validates(env: Env) -> None:
    """S-004 / V-06 green pair: adding `sign:` to the refused spec is the only change, and it loads."""
    spec = _spec(env, sbom="sbom: {}\n", sign=True)

    result = env.mirror.run("package", "validate", str(spec), check=False)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"


# ---------------------------------------------------------------------------
# S-005 / V-08 - OCX dependencies
# ---------------------------------------------------------------------------


def _dependency(e: Env) -> tuple[str, str]:
    """Push a stub dependency; return ``(tag reference, leaf manifest digest)``."""
    repository = f"deps/dep-{uuid.uuid4().hex[:8]}"
    push_stub_ocx_package(
        e.ocx, e.registry, f"{repository}:1.0", e.tmp / "dep", platform=AMD64
    )
    request = urllib.request.Request(
        f"http://{e.registry}/v2/{repository}/manifests/1.0",
        headers={"Accept": "application/vnd.oci.image.index.v1+json"},
    )
    with urllib.request.urlopen(request) as response:
        digest = json.load(response)["manifests"][0]["digest"]
    return f"{e.registry}/{repository}:1.0", digest


def test_an_ocx_dependency_is_listed_by_digest_with_no_nested_sbom(env: Env) -> None:
    """S-005 / V-08 green: the SBOM names the dependency as `pkg:oci/...@sha256:...` with a `dependencies` edge."""
    reference, leaf = _dependency(env)
    spec = _spec(env, sbom="sbom: {}\n", dependency=reference)

    _, result, _ = _publish(env, spec)

    assert result.returncode == 0, result.stderr
    document = json.loads(_document(env, CYCLONEDX))
    components = [
        c for c in document["components"] if c.get("purl", "").startswith("pkg:oci/")
    ]
    assert len(components) == 1, document["components"]
    component = components[0]
    # purl percent-encodes the colon of the digest algorithm.
    assert f"@{leaf.replace(':', '%3A')}" in component["purl"], component
    assert (
        "repository_url=" in component["purl"]
        and reference.split(":")[0] in component["purl"]
    )
    assert "components" not in component, "a dependency's own SBOM is never embedded"
    edges = [
        d
        for d in document["dependencies"]
        if component["bom-ref"] in d.get("dependsOn", [])
    ]
    assert edges, (
        f"no dependencies edge points at {component['bom-ref']}: {document['dependencies']}"
    )


def test_an_upstream_spdx_sbom_with_ocx_dependencies_fails_65_naming_sbom_command(
    env: Env,
) -> None:
    """S-005 / V-08 red: SPDX cannot carry the dependency components, so the platform fails 65 and names the fix."""
    reference, _ = _dependency(env)
    env.asset_server.dir.joinpath("tool.spdx.json").write_bytes(_spdx("upstream"))
    spec = _spec(
        env,
        sbom="sbom: {}\n",
        dependency=reference,
        version_sbom=env.upstream("tool.spdx.json"),
    )

    _, result, summary = _publish(env, spec)

    _failed_with(result, summary, AMD64, "sbom_spdx_ocx_dependencies")
    assert _attestations(env) == []


# ---------------------------------------------------------------------------
# S-007 / V-11, V-12 - one workflow with backfill; `pipeline sign` backfills SBOMs
# ---------------------------------------------------------------------------


class _Workflow:
    """Just enough of a generated workflow to assert on its structure (no YAML library is locked).

    The generator emits two-space nesting with one key per line: jobs sit at
    indent 2, a job's own keys at indent 4. ``if:`` may be a single line or a
    ``>-`` folded scalar; both read back as one whitespace-normalised string.
    """

    def __init__(self, text: str) -> None:
        self.text = text
        self.lines = text.splitlines()
        self.jobs: dict[str, list[str]] = {}
        start = next(i for i, line in enumerate(self.lines) if line == "jobs:")
        name = None
        for line in self.lines[start + 1 :]:
            if re.fullmatch(r"  [A-Za-z0-9_-]+:", line):
                name = line.strip().removesuffix(":")
                self.jobs[name] = []
            elif name is not None:
                self.jobs[name].append(line)

    @property
    def dispatch_inputs(self) -> list[str]:
        """Names under `on.workflow_dispatch.inputs`."""
        names, inside = [], False
        for line in self.lines[
            : next(i for i, l in enumerate(self.lines) if l == "jobs:")
        ]:
            if line.startswith("    inputs:"):
                inside = True
            elif inside and re.fullmatch(r"      [a-z_]+:", line):
                names.append(line.strip().removesuffix(":"))
            elif inside and line and not line.startswith("      "):
                break
        return names

    def condition(self, job: str) -> str | None:
        lines = self.jobs[job]
        for i, line in enumerate(lines):
            if line.startswith("    if:"):
                value = line.split(":", 1)[1].strip()
                if value in (">-", ">", "|"):
                    folded = []
                    for follow in lines[i + 1 :]:
                        if follow.startswith("      "):
                            folded.append(follow.strip())
                        else:
                            break
                    value = " ".join(folded)
                value = re.sub(r"\s+", " ", value)
                # `test.if` carries `!cancelled()`, a status function, so the
                # renderer wraps it in `${{ }}` (adr_cargo_source_kind.md, v1 step 0).
                if value.startswith("${{") and value.endswith("}}"):
                    value = value[3:-2].strip()
                return value
        return None

    def scalar(self, job: str, key: str) -> str | None:
        for line in self.jobs[job]:
            if line.startswith(f"    {key}:"):
                return line.split(":", 1)[1].strip()
        return None

    def permissions(self, job: str) -> list[str]:
        """The job's `permissions:` entries as `key: value` strings (block or flow form)."""
        lines = self.jobs[job]
        for i, line in enumerate(lines):
            if not line.startswith("    permissions:"):
                continue
            inline = line.split(":", 1)[1].strip()
            if inline.startswith("{"):
                return [
                    entry.strip()
                    for entry in inline.strip("{} ").split(",")
                    if entry.strip()
                ]
            entries = []
            for follow in lines[i + 1 :]:
                if not follow.startswith("      "):
                    break
                entries.append(follow.strip())
            return entries
        return []

    def block(self, job: str) -> str:
        return "\n".join(self.jobs[job])

    def run_bodies(self, job: str) -> list[str]:
        """Every `run:` script of a job, as one string each."""
        bodies, lines = [], self.jobs[job]
        for i, line in enumerate(lines):
            match = re.match(r"(\s*)(?:- )?run:\s*(.*)$", line)
            if not match:
                continue
            indent, inline = len(match.group(1)), match.group(2)
            if inline not in ("|", "|-", ">", ">-"):
                bodies.append(inline)
                continue
            body = []
            for follow in lines[i + 1 :]:
                if follow.strip() and len(follow) - len(follow.lstrip()) <= indent:
                    break
                body.append(follow)
            assert any(b.strip() for b in body), (
                f"{job}: empty `run:` body read at line {i}"
            )
            bodies.append("\n".join(body))
        return bodies


def _generate_ci(e: Env, spec: Path, *extra: str) -> subprocess.CompletedProcess[str]:
    """``generate ci`` rooted at the spec's own directory.

    ``--repo-root`` is explicit: without it the root is the nearest git root
    above the spec, which on a host with a repository in a parent of the pytest
    temp directory writes the workflows outside the test's sandbox.
    """
    return subprocess.run(
        [
            str(e.mirror.binary),
            "package",
            "pipeline",
            "generate",
            "ci",
            "--spec",
            str(spec),
            "--repo-root",
            str(spec.parent),
            *extra,
        ],
        capture_output=True,
        text=True,
        cwd=str(e.tmp),
        check=False,
    )


def _render(e: Env, spec: Path) -> _Workflow:
    result = _generate_ci(e, spec)
    assert result.returncode == 0, f"generate ci failed: {result.stderr}"
    return _Workflow((spec.parent / ".github" / "workflows" / "mirror.yml").read_text())


_BACKFILL_IF = "github.event_name == 'workflow_dispatch' && inputs.mode == 'backfill'"
_MIRROR_GUARD = "inputs.mode != 'backfill'"


_EXPR_TOKEN = re.compile(
    r"\s*(?:(?P<str>'(?:[^']|'')*')|(?P<op>==|!=|&&|\|\||[!()])|(?P<name>[A-Za-z_][\w.]*(?:\(\))?))"
)


def _eval_expression(expression: str, context: dict[str, str | bool]) -> bool:
    """Evaluate the GitHub expression subset the guards use.

    `==`, `!=` (case-insensitive string compare, as GitHub does), `&&`, `||`, `!`,
    parentheses, string literals, dotted context names and zero-argument calls
    (`always()`, read from the context under that spelling). A name missing from
    the context raises: a name GitHub leaves empty for the modelled event is
    declared in the context with value ``""``. Anything else raises, so a guard that grows past the subset
    fails loudly instead of being read wrongly.
    """
    tokens: list[tuple[str, str]] = []
    position = 0
    while position < len(expression.rstrip()):
        match = _EXPR_TOKEN.match(expression, position)
        if match is None:
            raise ValueError(f"unsupported expression at {position}: {expression!r}")
        kind = match.lastgroup or ""
        tokens.append((kind, match.group(kind)))
        position = match.end()
    cursor = 0

    def peek() -> str | None:
        return tokens[cursor][1] if cursor < len(tokens) else None

    def take() -> tuple[str, str]:
        nonlocal cursor
        cursor += 1
        return tokens[cursor - 1]

    def operand() -> str | bool:
        kind, text = take()
        if kind == "str":
            return text[1:-1].replace("''", "'")
        if kind == "name":
            if text not in context:
                raise ValueError(f"unknown name {text!r} in {expression!r}")
            return context[text]
        if text == "!":
            return not operand()
        if text == "(":
            value = disjunction()
            if take()[1] != ")":
                raise ValueError(f"unbalanced parentheses: {expression!r}")
            return value
        raise ValueError(f"unexpected {text!r} in {expression!r}")

    def comparison() -> str | bool:
        left = operand()
        while peek() in ("==", "!="):
            operator = take()[1]
            equal = str(left).lower() == str(operand()).lower()
            left = equal if operator == "==" else not equal
        return left

    def conjunction() -> str | bool:
        left = comparison()
        while peek() == "&&":
            take()
            right = comparison()
            left = bool(left) and bool(right)
        return left

    def disjunction() -> str | bool:
        left = conjunction()
        while peek() == "||":
            take()
            right = conjunction()
            left = bool(left) or bool(right)
        return left

    result = disjunction()
    if cursor != len(tokens):
        raise ValueError(f"trailing tokens in {expression!r}")
    return bool(result)


# GitHub leaves `inputs.*` empty on a schedule event, so the context declares it empty.
_SCHEDULE = {"github.event_name": "schedule", "inputs.mode": ""}
_MIRROR_DISPATCH = {"github.event_name": "workflow_dispatch", "inputs.mode": "mirror"}
_BACKFILL_DISPATCH = {
    "github.event_name": "workflow_dispatch",
    "inputs.mode": "backfill",
}


def test_the_guard_evaluator_separates_true_from_false() -> None:
    """V-11: the evaluator reaches both verdicts, so a green guard test below is not vacuous."""
    expression = "a == 'x' && !(b == 'y' || c != 'z')"
    assert _eval_expression(expression, {"a": "X", "b": "", "c": "z"}) is True
    assert _eval_expression(expression, {"a": "x", "b": "y", "c": "z"}) is False
    assert _eval_expression(expression, {"a": "nope", "b": "", "c": "z"}) is False
    # The backfill job's guard without a schedule clause is what a dropped event check looks like.
    assert _eval_expression("inputs.mode == 'backfill'", _SCHEDULE) is False
    with pytest.raises(ValueError):
        _eval_expression("contains(a, 'b')", {})
    with pytest.raises(ValueError, match="unknown name 'typo'"):
        _eval_expression("typo == 'x'", {"a": "x"})
    assert _eval_expression("inputs.mode == 'x'", {"inputs.mode": ""}) is False
    assert _eval_expression("always() && a == 'x'", {"always()": True, "a": "x"}) is True
    assert _eval_expression("always()", {"always()": False}) is False


def test_the_rendered_guards_evaluate_per_trigger(env: Env) -> None:
    """V-11 (render): scheduled and `mode: mirror` runs mirror and skip backfill; `mode: backfill` is the reverse."""
    workflow = _render(env, _spec(env, sbom=_command_block(PROBE)))

    # Dependency inputs the rendered conditions read, set to the "work to do" values.
    deps: dict[str, str | bool] = {
        "always()": True,
        "cancelled()": False,
        "needs.discover.outputs.has_new": "true",
        "needs.push.outputs.any_new_green": "true",
        "needs.push.outputs.any_red": "true",
    }
    assert "sbom" in workflow.jobs, (
        f"mirror.yml: job `sbom` missing from the rendered workflow: {list(workflow.jobs)}"
    )
    evaluated = 0
    for name in ("discover", "prepare", "test", "push", "notify", "sbom"):
        if name not in workflow.jobs:
            continue
        condition = workflow.condition(name)
        assert condition is not None, name
        assert _eval_expression(condition, {**deps, **_SCHEDULE}) is True, name
        assert _eval_expression(condition, {**deps, **_MIRROR_DISPATCH}) is True, name
        assert _eval_expression(condition, {**deps, **_BACKFILL_DISPATCH}) is False, name
        evaluated += 1
    assert evaluated, list(workflow.jobs)
    for name in ("backfill", "backfill-pull", "backfill-sbom"):
        condition = workflow.condition(name)
        assert condition is not None, name
        assert _eval_expression(condition, _SCHEDULE) is False, name
        assert _eval_expression(condition, _MIRROR_DISPATCH) is False, name
        assert _eval_expression(condition, _BACKFILL_DISPATCH) is True, name


def test_generate_ci_with_sbom_renders_the_dispatch_inputs_and_guards_every_job(
    env: Env,
) -> None:
    """S-007 / V-11 render half: `mode`/`tags`/`dry_run`, every existing job guarded (parenthesised), backfill jobs guarded."""
    workflow = _render(env, _spec(env, sbom=_command_block(PROBE)))

    assert workflow.dispatch_inputs == ["mode", "tags", "dry_run"]
    existing = [
        name
        for name in ("discover", "prepare", "test", "push", "notify")
        if name in workflow.jobs
    ]
    assert existing, (
        f"the renderer produced none of the known jobs: {list(workflow.jobs)}"
    )
    for name in existing:
        condition = workflow.condition(name)
        assert condition is not None and condition.endswith(_MIRROR_GUARD), (
            f"{name}: {condition!r}"
        )
        before = condition.removesuffix(_MIRROR_GUARD).removesuffix(" && ")
        # `test` additionally leads with the status function (same ADR step).
        if name == "test":
            assert before.startswith("!cancelled() && "), f"{name}: {condition!r}"
            before = before.removeprefix("!cancelled() && ")
        if before:
            assert _wraps_whole(before), (
                f"{name}: the old condition is not parenthesised: {condition!r}"
            )
    backfill = [name for name in workflow.jobs if name.startswith("backfill")]
    assert {"backfill", "backfill-sbom"} <= set(backfill), list(workflow.jobs)
    for name in backfill:
        assert workflow.condition(name) == _BACKFILL_IF, (
            f"{name}: {workflow.condition(name)!r}"
        )
    assert workflow.scalar("backfill", "environment") == "backfill"


def test_a_spec_without_sbom_renders_no_dispatch_inputs_and_no_backfill(
    env: Env,
) -> None:
    """S-007 / S-008 / V-24: no `sbom:` -> no inputs, no guard, no backfill or sbom job; the drift check accepts it."""
    spec = _spec(env, sbom=None)

    workflow = _render(env, spec)

    assert workflow.dispatch_inputs == []
    assert "inputs.mode" not in workflow.text
    assert not [
        name for name in workflow.jobs if name.startswith("backfill") or name == "sbom"
    ]
    check = _generate_ci(env, spec, "--check")
    assert check.returncode == 0, (
        f"--check reports drift on a freshly generated spec: {check.stderr}"
    )


def test_adding_an_sbom_block_changes_the_rendered_workflow(env: Env) -> None:
    """V-24 red-reachable: the no-`sbom:` render above is an unchanged render, so it must differ once `sbom:` is added."""
    plain = _render(env, _spec(env, sbom=None, name="plain.yml"))
    with_sbom = _render(env, _spec(env, sbom="sbom: {}\n", name="with-sbom.yml"))

    assert plain.text != with_sbom.text
    assert "inputs.mode" in with_sbom.text


def test_inputs_reach_a_script_only_through_env(env: Env) -> None:
    """S-007 / V-11: `inputs.*` in a `run:` body would be script injection from a dispatch input."""
    workflow = _render(env, _spec(env, sbom=_command_block(PROBE)))

    assert {"backfill", "backfill-pull", "backfill-sbom"} <= set(workflow.jobs), list(
        workflow.jobs
    )
    for name in workflow.jobs:
        for body in workflow.run_bodies(name):
            assert "inputs." not in body, (
                f"{name}: an input is interpolated into a script:\n{body}"
            )
    for name in ("backfill-pull", "backfill"):
        block = workflow.block(name)
        assert re.search(r"^\s+TAGS: \$\{\{ inputs\.tags \}\}$", block, re.MULTILINE), (
            f"{name}: TAGS is not an env entry"
        )


def test_the_sbom_job_exists_only_with_sbom_command_and_holds_no_secrets(
    env: Env,
) -> None:
    """S-007 / V-12 (render): `sbom` job iff `sbom.command`; `contents: read`, no `id-token`, no secrets."""
    with_command = _render(
        env, _spec(env, sbom=_command_block(PROBE), name="command.yml")
    )
    without_command = _render(env, _spec(env, sbom="sbom: {}\n", name="minimal.yml"))

    assert "sbom" in with_command.jobs
    assert "sbom" not in without_command.jobs
    assert "backfill-sbom" not in without_command.jobs
    block = with_command.block("sbom")
    assert with_command.permissions("sbom") == ["contents: read"], (
        with_command.permissions("sbom")
    )
    assert "id-token" not in block and "secrets." not in block
    assert "persist-credentials: false" in block


def _publish_unsigned_sbom(e: Env) -> None:
    """Publish ``VERSION`` through a spec that has `sign:` but no `sbom:`: signed, no SBOM."""
    _, result, _ = _publish(e, _spec(e, sbom=None, name="publish.yml"))
    assert result.returncode == 0, result.stderr
    assert _attestations(e) == [], (
        "the setup must start with no SBOM attestation, or the backfill proves nothing"
    )


def _sign_backfill(e: Env, spec: Path, *extra: str) -> subprocess.CompletedProcess[str]:
    return e.mirror.run(
        "package",
        "pipeline",
        "sign",
        str(spec),
        "--format",
        "json",
        *extra,
        check=False,
    )


def _wraps_whole(text: str) -> bool:
    """True when one outer parenthesis pair encloses all of ``text``."""
    if not (text.startswith("(") and text.endswith(")")):
        return False
    depth = 0
    for i, ch in enumerate(text):
        depth += (ch == "(") - (ch == ")")
        if depth == 0 and i < len(text) - 1:
            return False
    return depth == 0


def test_wraps_whole_self_check() -> None:
    assert _wraps_whole("(a || b)")
    assert _wraps_whole("(f(a) || b)")
    assert not _wraps_whole("(a) || (b)")
    assert not _wraps_whole("(a) || (b) && inputs.mode != 'backfill'")


def _report_count(result: subprocess.CompletedProcess[str], key: str) -> int:
    """``key`` from the `--format json` envelope, at its top level or under `summary`.

    The plan names the two fields (C-012) without saying which object holds
    them; both places are read so the case pins the field, not the nesting.
    """
    envelope = json.loads(result.stdout)
    # The branch names the run-summary field `sbom_sources` where the plan says `sbom_source`.
    value = envelope.get(key, envelope.get("summary", {}).get(key))
    assert value is not None, (
        f"{key} is in neither the envelope nor its summary: {result.stdout[:400]}"
    )
    return value


def test_pipeline_sign_attests_a_missing_sbom_and_a_rerun_attests_nothing(
    env: Env,
) -> None:
    """S-007 / V-12 green: `sign --tags` with `sbom:` attests the missing SBOM; the re-run is convergent."""
    _publish_unsigned_sbom(env)
    spec = _spec(env, sbom="sbom: {}\n", name="backfill.yml")

    first = _sign_backfill(env, spec, "--tags", VERSION)
    assert first.returncode == 0, f"{first.stdout}\n{first.stderr}"
    assert _attestations(env) == [CYCLONEDX]
    document = json.loads(_document(env, CYCLONEDX))
    assert _property(document, "ocx-mirror:sbom-source") == "generated"
    assert _report_count(first, "sboms_attested") == 1, first.stdout

    second = _sign_backfill(env, spec, "--tags", VERSION)
    assert second.returncode == 0, f"{second.stdout}\n{second.stderr}"
    assert _attestations(env) == [CYCLONEDX], "a re-run added another attestation"
    assert _report_count(second, "sboms_attested") == 0, second.stdout
    assert _report_count(second, "sboms_present") == 1, second.stdout


def test_pipeline_sign_attests_a_command_sbom_from_the_sbom_dir(env: Env) -> None:
    """S-007 / V-12: backfill uses the `--sbom-dir` document when the spec has `sbom.command` (C-012 order)."""
    _publish_unsigned_sbom(env)
    spec = _spec(env, sbom=_command_block(PROBE), name="backfill.yml")
    sbom_dir = env.tmp / "backfill-sbom"
    (sbom_dir / VERSION).mkdir(parents=True)
    (sbom_dir / VERSION / "linux-amd64.cdx.json").write_bytes(_cdx("from-command"))

    result = _sign_backfill(env, spec, "--tags", VERSION, "--sbom-dir", str(sbom_dir))

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    document = json.loads(_document(env, CYCLONEDX))
    assert document["metadata"]["component"]["name"] == "from-command"
    assert _property(document, "ocx-mirror:sbom-source") == "command"


def test_pipeline_sign_dry_run_attests_nothing(env: Env) -> None:
    """S-007 / V-12 red: `--dry-run` reports and writes nothing (the registry is asked)."""
    _publish_unsigned_sbom(env)
    spec = _spec(env, sbom="sbom: {}\n", name="backfill.yml")

    result = _sign_backfill(env, spec, "--tags", VERSION, "--dry-run")

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    assert _attestations(env) == []


# ---------------------------------------------------------------------------
# S-008 / V-24 - a spec without `sbom:` behaves as before
# ---------------------------------------------------------------------------


def test_a_push_without_an_sbom_block_attests_no_sbom_and_reports_none(
    env: Env,
) -> None:
    """S-008 / V-24 mirror half: no `sbom:` -> no SBOM attestation, and the run summary has no `sbom_sources`."""
    _, result, summary = _publish(env, _spec(env, sbom=None))

    assert result.returncode == 0, result.stderr
    assert summary["versions"][0]["platforms_pushed"] == [AMD64]
    assert _attestations(env) == []
    assert "sbom_sources" not in summary["versions"][0]


def test_a_push_with_an_sbom_block_attests_one_where_the_spec_without_it_attests_none(
    env: Env,
) -> None:
    """S-008 / V-24 red-reachable: the same push with `sbom: {}` does attest, so the 'none' above is not vacuous."""
    _, result, _ = _publish(env, _spec(env, sbom="sbom: {}\n"))

    assert result.returncode == 0, result.stderr
    assert _attestations(env) == [CYCLONEDX]


# ---------------------------------------------------------------------------
# The command runner's edges: failure lines, stdout, signals
# ---------------------------------------------------------------------------


def _write_script(e: Env, name: str, body: str) -> Path:
    script = e.tmp / name
    script.write_text("#!/bin/sh\n" + body)
    return script


def test_a_failed_leg_line_carries_one_sbom_prefix_and_the_output_hint(env: Env) -> None:
    """The `pipeline sbom` failure line reads `SBOM: <v> <platform>: <reason>`, with no second `SBOM:`."""
    spec = _spec(env, sbom=_command_block(SILENT))
    prepared = _prepare(env, spec)

    result = _sbom_verb(env, spec, prepared, env.tmp / "sbom-out")

    assert result.returncode == 65, f"{result.stdout}\n{result.stderr}"
    assert ": SBOM:" not in result.stderr, result.stderr
    assert "OCX_MIRROR_SBOM_OUTPUT" in result.stderr, result.stderr


def test_a_command_stdout_never_reaches_the_report_stream(env: Env) -> None:
    """`package sync --format json` keeps stdout for the report; the command's own stdout goes to stderr."""
    script = _write_script(
        env,
        "noisy.sh",
        f"echo COMMAND-STDOUT-NOISE\nprintf '%s' '{_cdx('noisy').decode()}' > \"$OCX_MIRROR_SBOM_OUTPUT\"\n",
    )
    spec = _spec(env, sbom=_command_block(script))

    result = env.mirror.run(
        "package", "sync", str(spec), "--work-dir", str(env.tmp / "sync"), "--format", "json", check=False
    )

    assert "COMMAND-STDOUT-NOISE" not in result.stdout, result.stdout[:300]
    json.loads(result.stdout)
    assert "COMMAND-STDOUT-NOISE" in result.stderr, result.stderr[-300:]


@pytest.mark.skipif(os.name != "posix", reason="signals")
@pytest.mark.parametrize(("signal_name", "code"), [("SIGINT", 130), ("SIGTERM", 143)])
def test_a_signal_to_the_mirror_kills_the_command_and_exits_as_the_signal_would(
    env: Env, signal_name: str, code: int
) -> None:
    """The command runs in its own process group: a signal to the mirror must take it down too."""
    import signal
    import time

    pid_file = env.tmp / "command.pid"
    script = _write_script(env, "hang.sh", f"echo $$ > '{pid_file}'\nexec sleep 300\n")
    spec = _spec(env, sbom=_command_block(script))
    process = subprocess.Popen(
        [str(env.mirror.binary), "package", "sync", str(spec), "--work-dir", str(env.tmp / "sync")],
        env=env.mirror.env,
        cwd=str(env.mirror.temp_dir),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        deadline = time.monotonic() + 120
        while not pid_file.exists() or not pid_file.read_text().strip():
            assert process.poll() is None, "the mirror ended before the command started"
            assert time.monotonic() < deadline, "the command never started"
            time.sleep(0.1)
        command_pid = int(pid_file.read_text())
        process.send_signal(getattr(signal, signal_name))
        returncode = process.wait(timeout=15)
        assert returncode in (code, -getattr(signal, signal_name)), returncode
        assert returncode == code, f"the mirror must exit {code}, got {returncode}"
        for _ in range(60):
            if not Path(f"/proc/{command_pid}").exists():
                break
            time.sleep(0.1)
        else:
            pytest.fail(f"the command {command_pid} survived {signal_name}")
    finally:
        if process.poll() is None:
            process.kill()
        # A surviving command must not outlive the test either way.
        if pid_file.exists() and pid_file.read_text().strip():
            try:
                os.kill(int(pid_file.read_text()), signal.SIGKILL)
            except ProcessLookupError:
                pass
