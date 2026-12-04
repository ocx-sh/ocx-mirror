# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The OCX Authors
"""Shared pieces of the command-build acceptance modules: the spec fixture, plan, read-back."""

from __future__ import annotations

import hashlib
import io
import json
import shutil
import tarfile
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path

from src.helpers import fetch_manifest
from src.mirror_runner import MirrorRunner
from src.runner import current_platform
from src.signed_index import Key, make_key

FIXTURE_SRC = Path(__file__).resolve().parent.parent / "fixtures" / "build-command" / "src"
VERSION = "1.0.0"
SOURCE = f"src-{VERSION}.tar.gz"


def slug(platform: str) -> str:
    return platform.replace("/", "_")


@dataclass
class Env:
    mirror: MirrorRunner
    ocx: Path
    registry: str
    repository: str
    key: Key
    assets: object
    tmp: Path
    host: str



def make_env(mirror_binary: Path, ocx_binary: Path, zot_registry: str, repository: str, asset_server, tmp_path: Path) -> Env:
    work = tmp_path / "mirror-cwd"
    work.mkdir()
    runner = MirrorRunner(mirror_binary, zot_registry, work)
    runner.env["OCX_BINARY_PIN"] = str(ocx_binary)
    runner.env["OCX_HOME"] = str(tmp_path / "ocx-home")
    runner.env["OCX_NO_PROJECT"] = "1"
    key = make_key(tmp_path / "keys")
    runner.env["MIRROR_KEY_PASSPHRASE"] = key.password
    return Env(runner, ocx_binary, zot_registry, repository, key, asset_server, tmp_path, current_platform())


def write_spec(
    e: Env,
    *,
    sbom_mode: str = "none",
    sbom: bool = False,
    platforms: tuple[str, ...] | None = None,
    override: dict[str, str] | None = None,
    command: str | None = None,
    toolchain: bool = False,
    build_timestamp: str = "none",
) -> Path:
    """A command-build spec; the recipe fixture and its `sbom-mode` sit beside it.

    `override` maps a platform to a shell snippet that replaces `build.command` there
    (`platforms.<p>.build.command`). `command` replaces the top-level argv.
    """
    platforms = platforms or (e.host,)
    spec_dir = e.tmp / "spec"
    shutil.copytree(FIXTURE_SRC, spec_dir / "src", dirs_exist_ok=True)
    (spec_dir / "src" / "sbom-mode").write_text(sbom_mode)
    (spec_dir / "metadata.json").write_text(json.dumps({"type": "bundle", "version": 1}))
    if toolchain:
        (spec_dir / "ocx.toml").write_text("[group.build.tools]\n")

    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        body = b"source of the fixture\n"
        info = tarfile.TarInfo("README")
        info.size = len(body)
        tar.addfile(info, io.BytesIO(body))
    (e.assets.dir / SOURCE).write_bytes(buf.getvalue())
    digest = hashlib.sha256(buf.getvalue()).hexdigest()

    patterns = "".join(f'  "{p}": [\'^src-1\\.0\\.0\\.tar\\.gz$\']\n' for p in platforms)
    legs = ""
    for p in platforms:
        legs += f"  {p}:\n    runner: ubuntu-22.04\n"
        if override and p in override:
            legs += f"    build:\n      command: [sh, -c, {json.dumps(override[p])}]\n"
    argv = command or "[sh, src/recipe.sh]"
    tool = "  toolchain: { project: ocx.toml, groups: [build] }\n" if toolchain else ""
    sign = (
        f"sign:\n  key:\n    ref: file://{e.key.private}\n    passphrase: env://MIRROR_KEY_PASSPHRASE\n"
        if sbom
        else ""
    )
    spec = spec_dir / "mirror.yml"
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
        "{SOURCE}": {{url: "{e.assets.url(SOURCE)}", sha256: "{digest}"}}
assets:
{patterns}asset_type: {{ type: archive }}
build:
  command: {argv}
{tool}metadata:
  default: metadata.json
cascade: true
build_timestamp: {build_timestamp}
versions:
  min: "{VERSION}"
tests:
  - name: version
    command: "fixture-hello"
platforms:
{legs}ocx_mirror:
  rev: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
{sign}{"sbom: {}" if sbom else ""}
"""
    )
    return spec


def make_plan(e: Env, spec: Path) -> Path:
    plan = e.tmp / "plan.json"
    plan.write_text(e.mirror.run("package", "pipeline", "plan", "--spec", str(spec), "--format", "json").stdout)
    return plan



def tags(e: Env) -> set[str] | None:
    try:
        with urllib.request.urlopen(f"http://{e.registry}/v2/{e.repository}/tags/list") as resp:
            return set(json.load(resp)["tags"] or [])
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise


def published_files(e: Env, platform: str) -> list[str]:
    """File names inside the layer of `platform`'s published manifest."""
    _, body = fetch_manifest(e.registry, e.repository, VERSION)
    osname, arch = platform.split("/")
    entry = next(
        m for m in json.loads(body)["manifests"] if (m["platform"]["os"], m["platform"]["architecture"]) == (osname, arch)
    )
    _, manifest = fetch_manifest(e.registry, e.repository, entry["digest"])
    names: list[str] = []
    for layer in json.loads(manifest)["layers"]:
        with urllib.request.urlopen(f"http://{e.registry}/v2/{e.repository}/blobs/{layer['digest']}") as resp:
            data = resp.read()
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:*") as tar:
            names += [m.name.removeprefix("./") for m in tar.getmembers()]
    return names

def failure_reasons(summary: dict) -> dict[str, str]:
    return {f["platform"]: f["reason"] for v in summary["versions"] for f in v["platforms_failed"]}

