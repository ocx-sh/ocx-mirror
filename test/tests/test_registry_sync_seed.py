"""Acceptance specs for the seed trust anchor of a mirror-signed source (`index_sign`).

A mirror-signed run seeds its stage from the served tree and signs the result as its own. The
mirror therefore records the digest of the catalog it signed (`<cache>/registry-sync/<hash>/<as>.served`)
and refuses a served tree that no longer matches: exit 65, slug `served_index_unrecognized`, nothing
signed and nothing written. The operator's way out is to move `<output>/<as>` away and run again.

Every assertion is on observable state: the exit code, the JSON report, the served tree's bytes and
the record file. Upstream signatures are `ocx index sign --key`, so no Sigstore stack is involved.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
from pathlib import Path
from typing import Literal

import pytest

from src.mirror_runner import MirrorRunner
from src.registry_spec import OnError, SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    CATALOG,
    SIGNATURE,
    SignedUpstream,
    give_mirror_the_password,
    high_water_mark_file,
    mirror_sign_block,
    report_of,
    signed_upstream,
    tree_hash,
    upstream_keys,
    upstream_world,
)

SOURCE_AS = "upstream"
SLUG = "served_index_unrecognized"
#: The refusal's message; the slug travels in the report, which a run that ends on the refusal does not print.
NOT_PUBLISHED = "is not the one this mirror last published"

Tamper = Literal["root_and_catalog", "catalog"]


def outcome(result: subprocess.CompletedProcess[str]) -> str:
    return f"rc={result.returncode}\n--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"


class Lab:
    """A mirror-signed source over the signed upstream, with a private cache and output tree."""

    def __init__(
        self,
        runner: MirrorRunner,
        upstream: SignedUpstream,
        mirror_registry: str,
        tmp_path: Path,
    ) -> None:
        self.runner = runner
        self.upstream = upstream
        self.mirror_registry = mirror_registry
        self.tmp_path = tmp_path
        self.output = tmp_path / "public"
        self.cache_root = tmp_path / "cache" / "ocx-mirror"
        self.served = self.output / SOURCE_AS
        give_mirror_the_password(runner, upstream.keys.mirror)

    @property
    def record(self) -> Path:
        """The served-catalog record, beside the rollback mark."""
        mark = high_water_mark_file(self.cache_root, self.output, SOURCE_AS)
        return mark.with_name(f"{SOURCE_AS}.served")

    def sync(
        self,
        *,
        on_error: OnError = "fail_fast",
        flags: tuple[str, ...] = (),
        expires_in_days: int | None = None,
    ) -> subprocess.CompletedProcess[str]:
        spec = self.tmp_path / "registry.yml"
        write_registry_spec(
            spec,
            target_registry=self.mirror_registry,
            target_repository="seed",
            output=self.output,
            on_error=on_error,
            sources=[
                SourceSpec(
                    registry=self.upstream.registry,
                    index=self.upstream.url,
                    as_name=SOURCE_AS,
                    trusted_hosts=["127.0.0.1", "localhost"],
                )
            ],
            index_sign=mirror_sign_block(self.upstream.keys.mirror),
            index_expires_in_days=expires_in_days,
        )
        return self.runner.run(
            "registry", "sync", str(spec), "--format", "json", *flags, check=False
        )

    def change_upstream(self) -> None:
        """A renewed upstream catalog: the next run cannot short-circuit."""
        self.upstream.resign(expires_in_days=90)

    def output_listing(self) -> list[str]:
        """Names directly under `output:`: the served subtree and any stage or marker a run left."""
        return sorted(path.name for path in self.output.iterdir())

    def tamper(self, how: Tamper) -> None:
        """Edit the served tree the way someone with write access to `output:` would, leaving it self-consistent."""
        catalog_path = self.served / CATALOG
        if how == "root_and_catalog":
            package = self.upstream.name("a")
            root_path = self.served / "p" / f"{package}.json"
            root = json.loads(root_path.read_text())
            root["tags"]["9.9.9"] = dict(root["tags"]["1.0.0"])
            body = json.dumps(root, sort_keys=True, separators=(",", ":")).encode()
            root_path.write_bytes(body)
            catalog = json.loads(catalog_path.read_text())
            catalog["packages"][package] = f"sha256:{hashlib.sha256(body).hexdigest()}"
            catalog_path.write_text(
                json.dumps(catalog, sort_keys=True, separators=(",", ":"))
            )
        else:
            catalog_path.write_bytes(catalog_path.read_bytes() + b"\n")


@pytest.fixture()
def lab(
    mirror_binary: Path,
    registry: str,
    mirror_registry: str,
    signed_upstream: SignedUpstream,  # noqa: F811
    tmp_path: Path,
) -> Lab:
    work = tmp_path / "run"
    work.mkdir()
    runner = MirrorRunner(mirror_binary, registry, work)
    runner.env["XDG_CACHE_HOME"] = str(tmp_path / "cache")
    return Lab(runner, signed_upstream, mirror_registry, tmp_path)


TAMPERS = pytest.mark.parametrize("how", ["root_and_catalog", "catalog"])


# ---------------------------------------------------------------------------
# Refused: the served tree is not the one the mirror last signed
# ---------------------------------------------------------------------------


@TAMPERS
def test_a_served_tree_edited_between_two_runs_is_refused_with_65_and_nothing_is_signed_or_written(
    lab: Lab, how: Tamper
) -> None:
    """Exit 65, slug `served_index_unrecognized`; the tampered tree, the record and `output:` stay byte for byte."""
    first = lab.sync()
    assert first.returncode == 0, outcome(first)
    lab.tamper(how)
    lab.change_upstream()
    tree_before, record_before = tree_hash(lab.served), lab.record.read_bytes()
    listing_before = lab.output_listing()

    refused = lab.sync()
    assert refused.returncode == 65, outcome(refused)
    assert NOT_PUBLISHED in refused.stdout + refused.stderr, outcome(refused)
    assert tree_hash(lab.served) == tree_before, "no byte of the served tree changed"
    assert lab.record.read_bytes() == record_before, "the record was not rewritten"
    assert lab.output_listing() == listing_before, "no stage or marker was left"


def test_a_refused_seed_fails_only_its_source_under_continue_with_the_slug_in_the_report(
    lab: Lab,
) -> None:
    """`on_error: continue`: process exit 1, the source's own `failure` is 65 with the slug, `served_index` is `refused`."""
    first = lab.sync()
    assert first.returncode == 0, outcome(first)
    lab.tamper("catalog")
    lab.change_upstream()
    result = lab.sync(on_error="continue")
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert source["failure"] == {"code": 65, "slug": SLUG}, outcome(result)
    assert source["served_index"] == "refused", outcome(result)


def test_a_dry_run_refuses_a_tampered_seed_and_accepts_an_untouched_one(
    lab: Lab,
) -> None:
    """The dry run's read-only seed check: 65 for the edited tree, 0 for the same tree before the edit."""
    first = lab.sync()
    assert first.returncode == 0, outcome(first)
    lab.change_upstream()
    clean = lab.sync(flags=("--dry-run",))
    assert clean.returncode == 0, f"the untouched seed passes\n{outcome(clean)}"
    lab.tamper("catalog")
    refused = lab.sync(flags=("--dry-run",))
    assert refused.returncode == 65, outcome(refused)
    assert NOT_PUBLISHED in refused.stdout + refused.stderr, outcome(refused)


# ---------------------------------------------------------------------------
# Green twin and the reset path
# ---------------------------------------------------------------------------


def test_an_untouched_served_tree_is_signed_again_after_the_upstream_changes(
    lab: Lab,
) -> None:
    """Red twin of the refusals: the same two runs with no edit exit 0 and record the new catalog."""
    first = lab.sync()
    assert first.returncode == 0, outcome(first)
    record_before = lab.record.read_bytes()
    catalog_before = (lab.served / CATALOG).read_bytes()
    lab.change_upstream()
    # The served `expires` is the mirror's own (now + days, whole seconds), not the upstream's, so two
    # runs in one second sign identical bytes; a different lifetime makes the new signing observable.
    second = lab.sync(expires_in_days=60)
    assert second.returncode == 0, outcome(second)
    assert (lab.served / CATALOG).read_bytes() != catalog_before
    assert lab.record.read_bytes() != record_before, "the record follows the new catalog"
    assert (lab.served / SIGNATURE).is_file()


def test_moving_the_served_subtree_away_lets_the_next_run_rebuild_and_record_a_new_tree(
    lab: Lab,
) -> None:
    """The documented reset: after a refusal, `<output>/<as>` moved away and run again exits 0 with a new record."""
    first = lab.sync()
    assert first.returncode == 0, outcome(first)
    lab.tamper("root_and_catalog")
    lab.change_upstream()
    record_before = lab.record.read_bytes()
    assert lab.sync().returncode == 65

    moved = lab.tmp_path / "moved-away"
    lab.served.rename(moved)
    # a different lifetime: the record follows the signed `expires`, which is whole-second resolution
    rebuilt = lab.sync(expires_in_days=60)
    assert rebuilt.returncode == 0, outcome(rebuilt)
    assert (lab.served / SIGNATURE).is_file()
    assert lab.record.read_bytes() != record_before, "a new served record was written"
    package = lab.upstream.name("a")
    root = json.loads((lab.served / "p" / f"{package}.json").read_text())
    assert "9.9.9" not in root["tags"], "the rebuilt tree comes from the upstream, not from the edit"
    assert "9.9.9" in json.loads((moved / "p" / f"{package}.json").read_text())["tags"]
