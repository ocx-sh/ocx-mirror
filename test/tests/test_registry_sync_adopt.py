"""Acceptance specs for `registry sync --adopt-served-index`.

A mirror-signed source refuses a served tree it has no record of (exit 65, `served_index_unrecognized`).
The first `index_sign` over a tree an earlier derived run built is exactly that case. The adoption act
records the served catalog's digest without rebuilding the tree, so the next run signs on top of it and
keeps every tag, including one the upstream no longer lists. Upstream signatures are `ocx index sign
--key`, so no Sigstore stack is involved.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
from pathlib import Path

import pytest

from src.mirror_runner import MirrorRunner
from src.registry_spec import SourceSpec, write_registry_spec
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
FLAG = "--adopt-served-index"
#: The tag the upstream drops after the derived run; the served tree keeps it.
DROPPED = "2.0.0"


def outcome(result: subprocess.CompletedProcess[str]) -> str:
    return f"rc={result.returncode}\n--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"


class Lab:
    """One source over the signed upstream, synced first derived (no `index_sign`), then mirror-signed."""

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
        self.package = upstream.name("a")
        give_mirror_the_password(runner, upstream.keys.mirror)

    @property
    def record(self) -> Path:
        mark = high_water_mark_file(self.cache_root, self.output, SOURCE_AS)
        return mark.with_name(f"{SOURCE_AS}.served")

    def sync(
        self, *flags: str, signed: bool = True, json_report: bool = True
    ) -> subprocess.CompletedProcess[str]:
        spec = self.tmp_path / "registry.yml"
        write_registry_spec(
            spec,
            target_registry=self.mirror_registry,
            target_repository="adopt",
            output=self.output,
            # The refusal's own code reaches the exit status only under fail-fast.
            on_error="fail_fast",
            sources=[
                SourceSpec(
                    registry=self.upstream.registry,
                    index=self.upstream.url,
                    as_name=SOURCE_AS,
                    trusted_hosts=["127.0.0.1", "localhost"],
                )
            ],
            index_sign=mirror_sign_block(self.upstream.keys.mirror) if signed else None,
        )
        format_flags = ("--format", "json") if json_report else ()
        return self.runner.run(
            "registry", "sync", str(spec), *format_flags, *flags, check=False
        )

    def served_tags(self) -> set[str]:
        root = json.loads((self.served / "p" / f"{self.package}.json").read_text())
        return set(root["tags"])

    def served_digest(self) -> str:
        return (
            f"sha256:{hashlib.sha256((self.served / CATALOG).read_bytes()).hexdigest()}"
        )

    def drop_upstream_tag(self, tag: str) -> None:
        """The upstream stops listing `tag`: its root and catalog entry are rewritten and signed again."""
        root_path = self.upstream.dir / "p" / f"{self.package}.json"
        root = json.loads(root_path.read_text())
        del root["tags"][tag]
        body = json.dumps(root, sort_keys=True, separators=(",", ":")).encode()
        root_path.write_bytes(body)
        catalog = json.loads(self.upstream.catalog_path.read_text())
        catalog["packages"][self.package] = f"sha256:{hashlib.sha256(body).hexdigest()}"
        self.upstream.catalog_path.write_text(
            json.dumps(catalog, sort_keys=True, separators=(",", ":"))
        )
        self.upstream.resign()

    def derived_tree_the_upstream_has_moved_past(self) -> None:
        """A derived run serves both tags; then the upstream drops one."""
        derived = self.sync(signed=False)
        assert derived.returncode == 0, outcome(derived)
        assert not (self.served / SIGNATURE).exists(), (
            "fixture: the first run is derived, unsigned"
        )
        assert DROPPED in self.served_tags(), "fixture: the derived run served the tag"
        self.drop_upstream_tag(DROPPED)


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


def test_the_first_index_sign_over_a_derived_tree_is_refused_naming_the_adoption_act(
    lab: Lab,
) -> None:
    """Red twin: without the act the switch exits 65, names the flag, and writes nothing."""
    lab.derived_tree_the_upstream_has_moved_past()
    before = tree_hash(lab.served)

    refused = lab.sync()

    assert refused.returncode == 65, outcome(refused)
    assert f"'{FLAG}'" in refused.stdout + refused.stderr, outcome(refused)
    assert tree_hash(lab.served) == before
    assert not lab.record.exists()


def test_adopting_the_derived_tree_keeps_its_tag_history_through_the_next_signed_run(
    lab: Lab,
) -> None:
    """The act prints and records the digest, rebuilds nothing; the next run without it signs and keeps the dropped tag."""
    lab.derived_tree_the_upstream_has_moved_past()
    before, digest = tree_hash(lab.served), lab.served_digest()

    dry = lab.sync(FLAG, "--dry-run")
    assert dry.returncode == 0, outcome(dry)
    assert report_of(dry)["sources"][0]["served_index_adoption"] == {
        "outcome": "would_adopt",
        "digest": digest,
    }, outcome(dry)
    assert not lab.record.exists(), "a dry run writes no record"

    adopted = lab.sync(FLAG, json_report=False)
    assert adopted.returncode == 0, outcome(adopted)
    assert f"{SOURCE_AS}: adopted served index {digest}" in adopted.stdout, outcome(
        adopted
    )
    assert lab.record.read_text() == f"{digest}\n"
    assert tree_hash(lab.served) == before, "the act rebuilds and signs nothing"

    signed = lab.sync()
    assert signed.returncode == 0, outcome(signed)
    assert report_of(signed)["sources"][0]["served_index"] == "mirror_signed", outcome(
        signed
    )
    assert (lab.served / SIGNATURE).is_file()
    assert DROPPED in lab.served_tags(), (
        "the tag the upstream no longer lists stays served"
    )
    assert lab.record.read_text() == f"{lab.served_digest()}\n", (
        "the record follows the signed catalog"
    )

    again = lab.sync(FLAG)
    assert again.returncode == 0, outcome(again)
    assert (
        report_of(again)["sources"][0]["served_index_adoption"]["outcome"]
        == "already_recognized"
    )


def test_a_tree_changed_after_publishing_needs_the_operators_own_digest_to_adopt(
    lab: Lab,
) -> None:
    """Bare flag over a changed tree: 65, reset first, digest only to compare; the operator's own sha256 then adopts."""
    lab.derived_tree_the_upstream_has_moved_past()
    assert lab.sync(FLAG).returncode == 0
    published = lab.sync()
    assert published.returncode == 0, outcome(published)
    record_before = lab.record.read_bytes()
    catalog = lab.served / CATALOG
    catalog.write_bytes(catalog.read_bytes() + b"\n")
    own_digest = f"sha256:{hashlib.sha256(catalog.read_bytes()).hexdigest()}"

    refused = lab.sync(FLAG)
    message = refused.stdout + refused.stderr
    assert refused.returncode == 65, outcome(refused)
    assert "changed after this mirror published it" in message, outcome(refused)
    assert "sha256sum" in message and own_digest in message, outcome(refused)
    assert f"{FLAG}={own_digest}" not in message, "no ready-to-paste override"
    assert message.index("Move") < message.index("sha256sum"), "the reset comes first"
    assert lab.record.read_bytes() == record_before

    adopted = lab.sync(f"{FLAG}={own_digest}")
    assert adopted.returncode == 0, outcome(adopted)
    assert report_of(adopted)["sources"][0]["served_index_adoption"] == {
        "outcome": "adopted",
        "digest": own_digest,
    }, outcome(adopted)
    assert lab.record.read_text() == f"{own_digest}\n"
