"""Acceptance specs for tag, platform and package subsets of `ocx-mirror registry sync`.

A subset rewrites the index the mirror serves, so it needs an index setting: the mirror's own
signature (`index_sign`) or `unsigned_index: true`. The upstream is the harness's key-signed
index (`src.signed_index`); the destination is the session's `mirror` zot.

Row references (`S-0NN`, `V-NN`, `C-NNN`) point at `plan_signing_dogfood_mirror.md` in ocx.
Every assertion is on observable state: bytes in the destination registry, files in the served
tree, the exit code, the JSON report. Never on a log line, apart from the one message the plan
quotes (C-110).
"""

from __future__ import annotations

import contextlib
import json
import subprocess
import urllib.error
import urllib.request
from collections.abc import Iterator
from pathlib import Path
from typing import Any
from uuid import uuid4

import pytest

from src.helpers import fetch_manifest
from src.mirror_runner import MirrorRunner
from src.registry_spec import SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    CATALOG,
    SIGNATURE,
    IndexServer,
    SignedUpstream,
    give_mirror_the_password,
    mirror_sign_block,
    report_of,
    signed_upstream,
    upstream_keys,
    upstream_world,
    verify_package,
)

SOURCE_AS = "upstream"
INDEX_MEDIA_TYPE = "application/vnd.oci.image.index.v1+json"


# ---------------------------------------------------------------------------
# Fixtures and helpers
# ---------------------------------------------------------------------------


@pytest.fixture()
def sync(mirror_binary: Path, registry: str, tmp_path: Path) -> MirrorRunner:
    """`ocx-mirror` with its cache under `tmp_path`, so no short-circuit state leaks between tests."""
    work_dir = tmp_path / "run"
    work_dir.mkdir()
    runner = MirrorRunner(mirror_binary, registry, work_dir)
    runner.env["XDG_CACHE_HOME"] = str(tmp_path / "cache")
    return runner


class Run:
    """One `registry sync` scenario: a spec over the signed upstream, run any number of times."""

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
        # A destination prefix of its own: the session's packages have fixed names, so a shared
        # prefix would carry one test's tags into the next.
        self.prefix = f"sub{uuid4().hex[:8]}"
        self.output = tmp_path / "public"
        self.spec = tmp_path / "registry.yml"
        self.tree = self.output / SOURCE_AS

    def sync(
        self, *, flags: tuple[str, ...] = (), **spec: Any
    ) -> subprocess.CompletedProcess[str]:
        """Write `registry.yml` (`spec` = `write_registry_spec` keywords; `tags`/`platforms`/`include`/
        `index_signature`/`index_publishers` go to the source) and run `registry sync <spec> --format json`."""
        source = {
            key: spec.pop(key)
            for key in (
                "tags",
                "platforms",
                "include",
                "index_signature",
                "index_publishers",
            )
            if key in spec
        }
        write_registry_spec(
            self.spec,
            target_registry=self.mirror_registry,
            target_repository=self.prefix,
            output=self.output,
            sources=[
                SourceSpec(
                    registry=self.upstream.registry,
                    index=self.upstream.url,
                    as_name=SOURCE_AS,
                    trusted_hosts=["127.0.0.1", "localhost"],
                    **source,
                )
            ],
            **spec,
        )
        return self.runner.run(
            "registry", "sync", str(self.spec), "--format", "json", *flags, check=False
        )

    # -- the upstream's side
    def upstream_digest(self, package: str, tag: str) -> str:
        tags = {
            t.name: t.content_digest
            for t in self.upstream.world.packages[package].tree.tags
        }
        return tags[tag]

    def platform_digest(self, package: str, tag: str, platform: str) -> str:
        return self.upstream.world.packages[package].platform_digests[(tag, platform)]

    # -- the destination's side
    def repository(self, package: str) -> str:
        return f"{self.prefix}/{self.upstream.name(package)}"

    def destination_tags(self, package: str) -> set[str]:
        try:
            with urllib.request.urlopen(
                f"http://{self.mirror_registry}/v2/{self.repository(package)}/tags/list"
            ) as r:
                return set(json.loads(r.read()).get("tags") or [])
        except urllib.error.HTTPError as error:
            assert error.code == 404, (
                f"unexpected {error.code} listing {self.repository(package)}"
            )
            return set()

    def destination_index(self, package: str, tag: str) -> tuple[str, dict]:
        digest, body = fetch_manifest(
            self.mirror_registry, self.repository(package), tag
        )
        return digest, json.loads(body)

    def referrers_of(self, package: str, digest: str) -> list[dict]:
        url = f"http://{self.mirror_registry}/v2/{self.repository(package)}/referrers/{digest}"
        try:
            with urllib.request.urlopen(url) as response:
                return json.loads(response.read()).get("manifests", [])
        except urllib.error.HTTPError as error:
            assert error.code == 404, f"unexpected {error.code} from {url}"
            return []

    # -- the served tree
    def served_tags(self, package: str) -> set[str]:
        root = json.loads(
            (self.tree / "p" / f"{self.upstream.name(package)}.json").read_text()
        )
        return set(root["tags"])


@pytest.fixture()
def run(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,  # noqa: F811
    mirror_registry: str,
    tmp_path: Path,
) -> Run:
    return Run(sync, signed_upstream, mirror_registry, tmp_path)


def outcome(result: subprocess.CompletedProcess[str]) -> str:
    quiet = [
        line
        for line in result.stderr.splitlines()
        if " blob " not in line and "pulling" not in line
    ]
    return (
        f"rc={result.returncode}\n--- stdout ---\n{result.stdout}\n--- stderr ---\n"
        + "\n".join(quiet[-12:])
    )


@contextlib.contextmanager
def served(tree: Path) -> Iterator[IndexServer]:
    """The mirror's served tree over loopback HTTP, as a client would read it."""
    server = IndexServer(tree)
    try:
        yield server
    finally:
        server.stop()


def index_setting(request_param: str, run: Run) -> dict[str, object]:
    """The `registry.yml` keys of one index setting: the mirror's key, or unsigned on purpose."""
    if request_param == "mirror_signed":
        give_mirror_the_password(run.runner, run.upstream.keys.mirror)
        return {"index_sign": mirror_sign_block(run.upstream.keys.mirror)}
    return {"unsigned_index": True}


SETTINGS = pytest.mark.parametrize("setting", ["mirror_signed", "unsigned"])


# ---------------------------------------------------------------------------
# V-17 / S-011: tag and package subsets copy byte for byte
# ---------------------------------------------------------------------------


@SETTINGS
def test_a_tag_subset_copies_only_matching_tags_and_keeps_each_image_index_byte_for_byte(
    run: Run, setting: str
) -> None:
    """V-17, S-011: `tags: ["1.*"]` copies 1.0.0 of every package, lists only it, digest == upstream's."""
    result = run.sync(tags=["1.*"], **index_setting(setting, run))
    assert result.returncode == 0, outcome(result)
    for package in ("a", "b"):
        assert "1.0.0" in run.destination_tags(package), outcome(result)
        assert "2.0.0" not in run.destination_tags(package), outcome(result)
        digest, index = run.destination_index(package, "1.0.0")
        assert digest == run.upstream_digest(package, "1.0.0"), outcome(result)
        assert len(index["manifests"]) == 2
        assert run.served_tags(package) == {"1.0.0"}


@SETTINGS
def test_a_package_subset_copies_only_the_included_package_byte_for_byte(
    run: Run, setting: str
) -> None:
    """V-17, S-011: `include` naming package `a` copies `a` alone, every tag at the upstream digest."""
    result = run.sync(include=[run.upstream.name("a")], **index_setting(setting, run))
    assert result.returncode == 0, outcome(result)
    assert run.destination_tags("b") == set(), outcome(result)
    for tag in ("1.0.0", "2.0.0"):
        digest, _ = run.destination_index("a", tag)
        assert digest == run.upstream_digest("a", tag), outcome(result)
    assert not (run.tree / "p" / f"{run.upstream.name('b')}.json").exists()


def test_a_platform_subset_changes_the_image_index_digest_and_keeps_one_descriptor(
    run: Run,
) -> None:
    """V-17 (red pair), C-103: the same tag under `platforms` has a new digest, one descriptor, still an image index."""
    result = run.sync(platforms=["linux/amd64"], **index_setting("mirror_signed", run))
    assert result.returncode == 0, outcome(result)
    digest, index = run.destination_index("a", "1.0.0")
    assert digest != run.upstream_digest("a", "1.0.0"), outcome(result)
    assert index["mediaType"] == INDEX_MEDIA_TYPE
    assert [m["digest"] for m in index["manifests"]] == [
        run.platform_digest("a", "1.0.0", "linux/amd64")
    ]
    assert index["manifests"][0]["platform"]["architecture"] == "amd64"
    # the root's tag follows the rewritten image index
    root = json.loads((run.tree / "p" / f"{run.upstream.name('a')}.json").read_text())
    assert root["tags"]["1.0.0"]["content"] == digest


# ---------------------------------------------------------------------------
# V-16: a platform subset keeps the per-platform signatures verifiable
# ---------------------------------------------------------------------------


def test_a_platform_subset_keeps_each_signature_and_attestation_of_the_copied_platform_verifiable(
    run: Run, tmp_path: Path
) -> None:
    """V-16, S-011: the copied platform's signature and CycloneDX attestation verify against the upstream key."""
    result = run.sync(platforms=["linux/amd64"], **index_setting("mirror_signed", run))
    assert result.returncode == 0, outcome(result)
    key = run.upstream.keys.upstream
    ocx = run.upstream.ocx_binary
    for package in ("a", "b"):
        for tag in ("1.0.0", "2.0.0"):
            reference = f"{run.repository(package)}@{run.platform_digest(package, tag, 'linux/amd64')}"
            for attestation in (False, True):
                verified = verify_package(
                    ocx,
                    tmp_path / "verify",
                    registry=run.mirror_registry,
                    reference=reference,
                    key=key,
                    attestation=attestation,
                )
                assert verified.returncode == 0, (
                    f"{package}:{tag} attestation={attestation}\n{outcome(verified)}"
                )


def test_a_platform_subset_carries_no_upstream_image_index_signature_to_the_destination(
    run: Run,
) -> None:
    """V-16: nothing at the destination is attached to the rewritten image index (its upstream subject is gone)."""
    result = run.sync(platforms=["linux/amd64"], **index_setting("mirror_signed", run))
    assert result.returncode == 0, outcome(result)
    digest, _ = run.destination_index("a", "1.0.0")
    assert digest != run.upstream_digest("a", "1.0.0"), outcome(result)
    assert run.referrers_of("a", digest) == []
    assert run.referrers_of("a", run.upstream_digest("a", "1.0.0")) == []


# ---------------------------------------------------------------------------
# C-102: tags narrowed or widened between runs
# ---------------------------------------------------------------------------


def test_widening_tags_copies_the_new_tags_and_narrowing_them_keeps_earlier_tags_listed(
    run: Run,
) -> None:
    """C-102, M-SUBSET edge: a widened `tags` copies the new tag; a narrowed one still lists earlier tags."""
    setting = {"unsigned_index": True}
    first = run.sync(tags=["1.*"], **setting)
    assert first.returncode == 0, outcome(first)
    assert run.destination_tags("a") >= {"1.0.0"}
    assert "2.0.0" not in run.destination_tags("a"), outcome(first)

    widened = run.sync(tags=["*"], **setting)
    assert widened.returncode == 0, outcome(widened)
    assert {"1.0.0", "2.0.0"} <= run.destination_tags("a"), outcome(widened)
    assert run.served_tags("a") == {"1.0.0", "2.0.0"}

    narrowed = run.sync(tags=["2.*"], **setting)
    assert narrowed.returncode == 0, outcome(narrowed)
    assert run.served_tags("a") == {"1.0.0", "2.0.0"}, outcome(narrowed)
    assert {"1.0.0", "2.0.0"} <= run.destination_tags("a")
    assert run.destination_index("a", "1.0.0")[0] == run.upstream_digest("a", "1.0.0")


# ---------------------------------------------------------------------------
# V-21 / S-011: a subset with no index setting is refused, whatever the upstream
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "upstream_signed", [True, False], ids=["signed_upstream", "unsigned_upstream"]
)
@pytest.mark.parametrize(
    "subset",
    [{"tags": ["1.*"]}, {"platforms": ["linux/amd64"]}],
    ids=["tags", "platforms"],
)
def test_a_tag_or_platform_subset_without_an_index_setting_is_refused_with_exit_78(
    run: Run, subset: dict[str, list[str]], upstream_signed: bool
) -> None:
    """V-21, S-011, C-110: exit 78 with the 'always rewrites the index' message; nothing served, nothing copied."""
    run.upstream.publish(sign=upstream_signed)
    result = run.sync(on_error="fail_fast", **subset)
    assert result.returncode == 78, outcome(result)
    assert "always rewrites the index" in result.stdout + result.stderr, outcome(result)
    assert "index_sign" in result.stdout + result.stderr, "the message names the remedy"
    assert not (run.tree / CATALOG).exists(), outcome(result)
    assert run.destination_tags("a") == set(), outcome(result)
    assert run.destination_tags("b") == set(), outcome(result)


def test_resign_without_an_index_setting_is_refused_with_exit_78(run: Run) -> None:
    """S-011, D-2: `resign` rewrites the index, so it needs `index_sign` or `unsigned_index` too, whatever the upstream.

    The upstream stays signed: `resign` needs `enforce` on every source (load, 65), which an
    unsigned upstream would refuse with 79 before the index rule applies.
    """
    keys = run.upstream.keys
    give_mirror_the_password(run.runner, keys.mirror)
    result = run.sync(
        on_error="fail_fast",
        index_signature="enforce",
        index_publishers=[keys.upstream.entry],
        resign={"sign": mirror_sign_block(keys.mirror), "publisher": keys.mirror.entry},
    )
    assert result.returncode == 78, outcome(result)
    assert "always rewrites the index" in result.stdout + result.stderr, outcome(result)
    assert not (run.tree / CATALOG).exists(), outcome(result)
    assert run.destination_tags("a") == set(), outcome(result)


def test_a_platform_subset_no_tag_carries_excludes_the_packages_and_fails_the_source(
    run: Run,
) -> None:
    """C-103, decision 8: `platforms` that no tag carries copies nothing. No package is a near miss, so each is
    `excluded`; the source then fails `subset_selects_nothing` (78, exit 1 under `continue`)."""
    result = run.sync(platforms=["windows/amd64"], **index_setting("unsigned", run))
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert {row["outcome"] for row in source["packages"]} == {"excluded"}, outcome(result)
    assert source["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(result)
    assert run.destination_tags("a") == set(), outcome(result)
    assert run.destination_tags("b") == set(), outcome(result)


# ---------------------------------------------------------------------------
# V-22 / S-012: a subset signed by the mirror
# ---------------------------------------------------------------------------


def test_a_subset_with_index_sign_serves_a_catalog_signed_by_the_mirror_key(
    run: Run, tmp_path: Path
) -> None:
    """V-22, S-012: the served catalog carries the signature; `enforce` accepts the mirror's key, 65 for the upstream's."""
    keys = run.upstream.keys
    result = run.sync(tags=["1.*"], **index_setting("mirror_signed", run))
    assert result.returncode == 0, outcome(result)
    assert (run.tree / SIGNATURE).is_file(), outcome(result)
    with served(run.tree) as server:
        accepted = run.upstream.client_check(
            publishers=[keys.mirror.entry], index_url=server.base_url
        )
        assert accepted.returncode == 0, outcome(accepted)
        refused = run.upstream.client_check(
            publishers=[keys.upstream.entry], index_url=server.base_url
        )
        # 65, not 77: a catalog signed by an unlisted *key* is `Invalid` to `judge_catalog`; the plan's
        # 77 (publisher mismatch) is for keyless signers and is covered in e2e-mirror.
        assert refused.returncode == 65, outcome(refused)


# ---------------------------------------------------------------------------
# V-23 / S-014 (subset half): unsigned on purpose
# ---------------------------------------------------------------------------


def test_a_subset_with_unsigned_index_is_served_without_a_signature_although_the_upstream_is_signed(
    run: Run,
) -> None:
    """V-23, S-014: no signature file; a client warns under `warn`, accepts under `off`, refuses under `enforce`."""
    assert run.upstream.signature_path.is_file(), "the upstream is signed"
    result = run.sync(tags=["1.*"], unsigned_index=True)
    assert result.returncode == 0, outcome(result)
    assert (run.tree / CATALOG).is_file(), outcome(result)
    assert not (run.tree / SIGNATURE).exists(), outcome(result)
    with served(run.tree) as server:
        enforce = run.upstream.client_check(mode="enforce", index_url=server.base_url)
        assert enforce.returncode == 79, (
            f"an unsigned tree is refused under enforce\n{outcome(enforce)}"
        )
        warn = run.upstream.client_check(mode="warn", index_url=server.base_url)
        assert warn.returncode == 0, outcome(warn)
        assert "serves no catalog signature" in warn.stderr, (
            f"warn says the signature is missing\n{outcome(warn)}"
        )
        off = run.upstream.client_check(mode="off", index_url=server.base_url)
        assert off.returncode == 0, outcome(off)
        assert "catalog signature" not in off.stderr, (
            f"off says nothing about it\n{outcome(off)}"
        )


# ---------------------------------------------------------------------------
# Load time (exit 65): the subset values the spec refuses
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("subset", "refused"),
    [
        ({"tags": ["1.*"]}, False),
        ({"platforms": ["linux/amd64"]}, False),
        ({"tags": []}, True),
        ({"platforms": []}, True),
        ({"tags": ["1.**"]}, True),
        ({"tags": ["1.?"]}, True),
        ({"tags": ["{1,2}.0.0"]}, True),
        ({"platforms": ["linux/nonsense"]}, True),
    ],
    ids=[
        "tags-ok",
        "platforms-ok",
        "tags-empty",
        "platforms-empty",
        "tags-double-star",
        "tags-question",
        "tags-brace",
        "platform-unparsable",
    ],
)
def test_the_spec_refuses_unusable_subset_values_at_load_with_exit_65(
    run: Run, subset: dict[str, list[str]], refused: bool
) -> None:
    """C-101, W-2, W-8: an empty list, a glob outside the grammar and an unparsable platform exit 65 at load."""
    result = run.sync(flags=("--dry-run",), unsigned_index=True, **subset)
    if refused:
        assert result.returncode == 65, outcome(result)
        assert not (run.tree / CATALOG).exists()
    else:
        assert result.returncode == 0, f"the valid control loads\n{outcome(result)}"
