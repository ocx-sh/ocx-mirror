# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The OCX Authors
"""The spec examples of `docs/build-from-source.md` load: each page embeds its fixture verbatim.

The page includes `tests/fixtures/docs-build-from-source-*.yml` with `--8<--`, so the file that
`package validate` accepts here is the text the reader copies. The zstd spec names
`metadata/zstd.json` next to itself, so the test stages that file beside a copy.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path

import pytest

from src.helpers import PROJECT_ROOT
from src.mirror_runner import MirrorRunner

FIXTURES = PROJECT_ROOT / "tests" / "fixtures"


@pytest.mark.parametrize("name", ["docs-build-from-source-zstd.yml", "docs-build-from-source-cargo.yml"])
def test_a_build_from_source_example_spec_passes_validate(mirror: MirrorRunner, tmp_path: Path, name: str) -> None:
    spec = tmp_path / "mirror.yml"
    shutil.copy(FIXTURES / name, spec)
    (tmp_path / "metadata").mkdir()
    (tmp_path / "metadata" / "zstd.json").write_text(json.dumps({"type": "bundle", "version": 1}))

    result = mirror.run("package", "validate", str(spec), check=False)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
