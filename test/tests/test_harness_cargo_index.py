"""Harness self-test of the local https cargo index (no mirror binary involved)."""

from __future__ import annotations

import json
import os
import ssl
import subprocess
import tarfile
import urllib.request
from pathlib import Path

import pytest

from src.cargo_index import index_path


def _get(server, path: str) -> bytes:
    ctx = ssl.create_default_context(cafile=str(server.ca))
    ctx.verify_flags |= ssl.VERIFY_X509_STRICT  # the Python 3.13+ default, set so older Pythons check it too
    with urllib.request.urlopen(f"{server.base_url}{path}", context=ctx) as resp:
        return resp.read()


def test_index_path_follows_the_cargo_prefix_rules() -> None:
    assert [index_path(n) for n in ("a", "ab", "abc", "abcd", "fixture-tool")] == [
        "1/a",
        "2/ab",
        "3/a/abc",
        "ab/cd/abcd",
        "fi/xt/fixture-tool",
    ]


def test_config_index_line_and_crate_are_served_over_https_with_the_ca(
    cargo_index,
) -> None:
    config = json.loads(_get(cargo_index, "/config.json"))
    assert config["dl"] == f"{cargo_index.base_url}/dl/{{crate}}/{{version}}/download"

    lines = [json.loads(line) for line in _get(cargo_index, "/fi/xt/fixture-tool").decode().splitlines()]
    assert [(line["vers"], line["yanked"]) for line in lines] == [
        ("0.0.9", True),
        ("0.1.0", False),
        ("0.2.0", False),
    ]
    assert lines[1]["deps"][0]["name"] == "fixture-dep"

    crate = _get(cargo_index, "/dl/fixture-tool/0.1.0/download")
    assert crate == cargo_index.crate("fixture-tool", "0.1.0").data
    assert "GET /config.json" in cargo_index.requests


@pytest.mark.requires_rust_toolchain()
def test_cargo_fetch_locked_resolves_the_dependency_from_the_local_index(cargo_index, tmp_path: Path) -> None:
    crate = cargo_index.crate("fixture-tool", "0.1.0")
    (tmp_path / "crate.tgz").write_bytes(crate.data)
    with tarfile.open(tmp_path / "crate.tgz") as tar:
        tar.extractall(tmp_path / "src", filter="data")
    env = {
        **cargo_index.cargo_home(tmp_path / "home"),
        "PATH": os.environ["PATH"],
        "HOME": os.environ["HOME"],
    }

    result = subprocess.run(
        ["cargo", "fetch", "--locked"],
        check=False,
        cwd=tmp_path / "src" / "fixture-tool-0.1.0",
        env=env,
        capture_output=True,
        text=True,
    )

    assert result.returncode == 0, result.stderr
    assert any("/dl/fixture-dep/0.1.0/download" in r for r in cargo_index.requests)
