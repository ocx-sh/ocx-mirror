"""Acceptance specs for what a tag or platform subset pushes, and what the served root names.

`test_registry_sync_subset.py` covers the spec rules of a subset; this module covers the copy
itself, under both `publish_tags` values: a platform subset pushes a new image index and walks only
the kept platform manifests, a single manifest outside `platforms:` is skipped before any push, a
dry run writes nothing, and `canonical_tags` decides which `sha256.<hex>` keep tags exist. The
served root of a mirror-signed subset names the digest of the subset image index, never the
upstream's.

Every assertion is on observable state: bytes in the destination registry (by digest and by tag),
the served tree, the exit code and the JSON report. The upstream is the key-signed harness
(`src.signed_index`); the destination is the session's `mirror` zot.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any
from collections.abc import Iterator
from uuid import uuid4

import pytest

from src.helpers import fetch_manifest, put_blob, put_manifest
from src.mirror_runner import MirrorRunner
from src.registry_spec import SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    SignedUpstream,
    WorldPackage,
    give_mirror_the_password,
    mirror_sign_block,
    report_of,
    signed_upstream,
    tree_hash,
    upstream_keys,
    upstream_world,
)
from src.static_index import TreePackage, TreeTag

SOURCE_AS = "upstream"
AMD64, ARM64 = "linux/amd64", "linux/arm64"
IMAGE_MANIFEST = "application/vnd.oci.image.manifest.v1+json"

PUBLISH = pytest.mark.parametrize("publish_tags", [True, False], ids=["tags", "digest_only"])


def keep_tag(digest: str) -> str:
    """The `sha256.<hex>` tag `canonical_tags` writes for a manifest."""
    return digest.replace(":", ".")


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


class Lab:
    """One scenario: the signed upstream (plus an optional single-manifest package), a mirror-signed sync."""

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
        self.prefix = f"push{uuid4().hex[:8]}"
        self.output = tmp_path / "public"
        self.cache = tmp_path / "cache"
        self.tree = self.output / SOURCE_AS
        give_mirror_the_password(runner, upstream.keys.mirror)

    def sync(
        self,
        *,
        publish_tags: bool,
        canonical_tags: bool = True,
        flags: tuple[str, ...] = (),
        unsigned: bool = False,
        **source: Any,
    ) -> subprocess.CompletedProcess[str]:
        """Write `registry.yml` (`source` = `SourceSpec` keywords) and run `registry sync <spec> --format json`.

        `unsigned` serves a derived unsigned index (written in place) instead of a mirror-signed one (staged).
        """
        write_registry_spec(
            self.tmp_path / "registry.yml",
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
            index_sign=None if unsigned else mirror_sign_block(self.upstream.keys.mirror),
            unsigned_index=unsigned,
            extra={"publish_tags": publish_tags, "canonical_tags": canonical_tags},
        )
        return self.runner.run(
            "registry",
            "sync",
            str(self.tmp_path / "registry.yml"),
            "--format",
            "json",
            *flags,
            check=False,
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

    def holds(self, package: str, reference: str) -> bool:
        """Whether the destination answers a manifest for `reference` (a tag or a digest)."""
        try:
            fetch_manifest(self.mirror_registry, self.repository(package), reference)
        except urllib.error.HTTPError as error:
            assert error.code == 404, f"unexpected {error.code} for {reference}"
            return False
        return True

    def destination_tags(self, package: str) -> set[str]:
        try:
            with urllib.request.urlopen(
                f"http://{self.mirror_registry}/v2/{self.repository(package)}/tags/list"
            ) as r:
                return set(json.loads(r.read()).get("tags") or [])
        except urllib.error.HTTPError as error:
            assert error.code == 404, f"unexpected {error.code} listing tags"
            return set()

    def destination_index(self, package: str, reference: str) -> dict:
        return json.loads(
            fetch_manifest(self.mirror_registry, self.repository(package), reference)[1]
        )

    # -- the served tree
    def root(self, package: str) -> dict:
        return json.loads(
            (self.tree / "p" / f"{self.upstream.name(package)}.json").read_text()
        )

    def root_exists(self, name: str) -> bool:
        return (self.tree / "p" / f"{name}.json").exists()

    def root_by_name(self, name: str) -> dict:
        return json.loads((self.tree / "p" / f"{name}.json").read_text())

    def served_content(self, package: str, tag: str) -> str:
        return self.root(package)["tags"][tag]["content"]

    def dispatch_object(self, package: str, digest: str) -> Path:
        algorithm, _, hex_digest = digest.partition(":")
        return (
            self.tree
            / "p"
            / self.upstream.name(package)
            / "o"
            / algorithm
            / f"{hex_digest}.json"
        )

    def cache_state(self) -> dict[str, str]:
        """The recorded state files and their bytes' hashes: equal before and after means nothing was recorded."""
        return {
            name: digest
            for name, digest in tree_hash(self.cache).items()
            if name.endswith((".digest", ".mark", ".served"))
        }

    def cache_records(self) -> list[str]:
        """Every state file the run recorded under the cache root (digest, mark, served-catalog record)."""
        return sorted(
            path.name
            for path in self.cache.rglob("*")
            if path.suffix in {".digest", ".mark", ".served"}
        )


@pytest.fixture()
def lab(
    mirror_binary: Path,
    registry: str,
    signed_upstream: SignedUpstream,  # noqa: F811
    mirror_registry: str,
    tmp_path: Path,
) -> Lab:
    work = tmp_path / "run"
    work.mkdir()
    runner = MirrorRunner(mirror_binary, registry, work)
    runner.env["XDG_CACHE_HOME"] = str(tmp_path / "cache")
    return Lab(runner, signed_upstream, mirror_registry, tmp_path)


def _single_manifest(registry: str, platform: str) -> tuple[WorldPackage, str]:
    """An upstream package whose only tag is one image manifest (no image index) for `platform`."""
    suffix = uuid4().hex[:8]
    name = f"harness/{suffix}-single"
    os_name, architecture = platform.split("/")
    config = json.dumps(
        {
            "os": os_name,
            "architecture": architecture,
            "config": {},
            "rootfs": {"type": "layers", "diff_ids": []},
        }
    ).encode()
    config_digest, config_size = put_blob(registry, name, config)
    layer_digest, layer_size = put_blob(registry, name, f"layer-{suffix}".encode())
    body = json.dumps(
        {
            "schemaVersion": 2,
            "mediaType": IMAGE_MANIFEST,
            "config": {
                "mediaType": "application/vnd.oci.image.config.v1+json",
                "digest": config_digest,
                "size": config_size,
            },
            "layers": [
                {
                    "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
                    "digest": layer_digest,
                    "size": layer_size,
                }
            ],
        },
        sort_keys=True,
    ).encode()
    digest = put_manifest(registry, name, "1.0.0", body, IMAGE_MANIFEST)
    assert digest == f"sha256:{hashlib.sha256(body).hexdigest()}"
    package = WorldPackage(
        name=name,
        tree=TreePackage(
            name=name,
            physical_repository=f"oci://{registry}/{name}",
            tags=[TreeTag("1.0.0", digest)],
            dispatch_objects={digest: body},
        ),
        publishers=None,
        platform_digests={},
    )
    return package, digest


@pytest.fixture()
def single_for(
    lab: Lab,
) -> Iterator[Any]:
    """`single_for(platform)` adds a single-manifest package `single` to the upstream world and publishes it beside `a`."""
    added: list[str] = []

    def add(platform: str) -> str:
        package, digest = _single_manifest(lab.upstream.registry, platform)
        lab.upstream.world.packages["single"] = package
        added.append("single")
        lab.upstream.publish(("a", "single"))
        return digest

    yield add
    for key in added:
        lab.upstream.world.packages.pop(key, None)


# ---------------------------------------------------------------------------
# A platform subset that keeps some of the image index
# ---------------------------------------------------------------------------


@PUBLISH
def test_a_partial_platform_subset_pushes_a_new_image_index_and_walks_only_the_kept_platform(
    lab: Lab, publish_tags: bool
) -> None:
    """The kept platform manifest and the subset image index land; the dropped platform and the upstream index do not."""
    result = lab.sync(publish_tags=publish_tags, platforms=[AMD64])
    assert result.returncode == 0, outcome(result)
    upstream_index = lab.upstream_digest("a", "1.0.0")
    kept = lab.platform_digest("a", "1.0.0", AMD64)
    dropped = lab.platform_digest("a", "1.0.0", ARM64)
    subset = lab.served_content("a", "1.0.0")
    assert subset != upstream_index, "the served root names the subset, not the upstream index"
    index = lab.destination_index("a", subset)
    assert [m["digest"] for m in index["manifests"]] == [kept]
    assert lab.holds("a", kept)
    assert not lab.holds("a", dropped), "the dropped platform is never walked"
    assert not lab.holds("a", upstream_index), "the upstream index is never pushed"
    assert lab.dispatch_object("a", subset).read_bytes() == fetch_manifest(
        lab.mirror_registry, lab.repository("a"), subset
    )[1], "the served dispatch object is the pushed subset index"
    # `publish_tags` decides whether the tag exists, nothing else
    assert ("1.0.0" in lab.destination_tags("a")) is publish_tags
    if publish_tags:
        assert fetch_manifest(lab.mirror_registry, lab.repository("a"), "1.0.0")[0] == subset


@PUBLISH
def test_a_platform_subset_that_keeps_every_platform_serves_the_upstream_digest(
    lab: Lab, publish_tags: bool
) -> None:
    """Red twin of the partial subset: all descriptors match, so the upstream index stands and both platforms land."""
    result = lab.sync(publish_tags=publish_tags, platforms=[AMD64, ARM64])
    assert result.returncode == 0, outcome(result)
    upstream_index = lab.upstream_digest("a", "1.0.0")
    assert lab.served_content("a", "1.0.0") == upstream_index
    assert lab.holds("a", upstream_index)
    for platform in (AMD64, ARM64):
        assert lab.holds("a", lab.platform_digest("a", "1.0.0", platform))
    assert keep_tag(upstream_index) in lab.destination_tags("a")
    assert ("1.0.0" in lab.destination_tags("a")) is publish_tags


@PUBLISH
def test_a_platform_subset_that_no_package_offers_excludes_every_package_and_fails_the_source(
    lab: Lab, publish_tags: bool
) -> None:
    """`platforms:` names a platform no package offers: every package is `excluded` (the operator's exclusion, no
    near miss), and the source fails `subset_selects_nothing` (78). Nothing is pushed, written or recorded."""
    result = lab.sync(publish_tags=publish_tags, platforms=["windows/amd64"])
    assert result.returncode == 1, outcome(result)
    report = report_of(result)
    source = report["sources"][0]
    assert {row["outcome"] for row in source["packages"]} == {"excluded"}, outcome(result)
    assert all("windows/amd64" in row["detail"] for row in source["packages"]), outcome(result)
    assert all("tags_skipped" in row for row in source["packages"]), outcome(result)
    assert source["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(result)
    assert source["served_index"] == "unchanged", outcome(result)
    assert report["counters"]["excluded"] == len(source["packages"]) == 2, outcome(result)
    for package in ("a", "b"):
        assert lab.destination_tags(package) == set(), outcome(result)
        assert not lab.holds(package, lab.upstream_digest(package, "1.0.0"))
        assert not lab.holds(package, lab.platform_digest(package, "1.0.0", AMD64))
    assert not lab.output.exists() or tree_hash(lab.output) == {}, outcome(result)
    assert lab.cache_records() == [], outcome(result)


def test_a_subset_source_whose_include_leaves_no_package_fails_the_source(lab: Lab) -> None:
    """`include:` matches no package: the plan holds no package row, and a source with `platforms:` still fails
    `subset_selects_nothing` (78) rather than publishing nothing in silence."""
    result = lab.sync(publish_tags=True, platforms=[AMD64], include=["nomatch*"])
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert source["packages"] == [], outcome(result)
    assert source["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(result)


def test_a_subset_source_with_no_package_row_fails_on_a_signature_renewal_run_and_writes_nothing(lab: Lab) -> None:
    """A recorded mirror-signed source short-circuits (`include` is not in the record), and its unusable signature
    makes the run a renewal. With no package row it still fails `subset_selects_nothing`, and neither the served
    tree nor the recorded state (rollback mark included) changes."""
    verified = {"index_publishers": [lab.upstream.keys.upstream.entry]}  # a verified upstream raises the mark
    for _ in range(2):  # the second run records the state the third run short-circuits on
        first = lab.sync(publish_tags=True, platforms=[AMD64], **verified)
        assert first.returncode == 0, outcome(first)
    (lab.tree / "c" / "index.json.sigstore.json").write_text("{}")  # an unusable signature forces the renewal
    tree_before, cache_before = tree_hash(lab.output), lab.cache_state()
    assert any(name.endswith(".mark") for name in cache_before), cache_before

    result = lab.sync(publish_tags=True, platforms=[AMD64], include=["nomatch*"], **verified)
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert source["packages"] == [], outcome(result)
    assert source["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(result)
    assert tree_hash(lab.output) == tree_before, "the served tree is byte-identical"
    assert lab.cache_state() == cache_before, "the recorded state and the rollback mark are byte-identical"


def test_a_subset_source_whose_include_now_leaves_no_package_fails_on_a_short_circuited_run(lab: Lab) -> None:
    """A recorded, current tree short-circuits (`include` is not in the record, no renewal due). Narrowing `include`
    so no package remains must still fail `subset_selects_nothing`, and neither the served tree nor the recorded
    state changes."""
    verified = {"index_publishers": [lab.upstream.keys.upstream.entry]}
    for _ in range(2):  # the second run records the state the third run short-circuits on
        first = lab.sync(publish_tags=True, platforms=[AMD64], **verified)
        assert first.returncode == 0, outcome(first)
    tree_before, cache_before = tree_hash(lab.output), lab.cache_state()

    result = lab.sync(publish_tags=True, platforms=[AMD64], include=["nomatch*"], **verified)
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert source["packages"] == [], outcome(result)
    assert source["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(result)
    assert source["served_index"] == "unchanged", outcome(result)
    assert tree_hash(lab.output) == tree_before, "the served tree is byte-identical"
    assert lab.cache_state() == cache_before, "the recorded state is byte-identical"


@PUBLISH
def test_a_tag_glob_and_a_platform_subset_together_push_the_subset_of_the_selected_tag_only(
    lab: Lab, publish_tags: bool
) -> None:
    """`tags` selects 2.0.0, `platforms` narrows it: 1.0.0 is never walked, 2.0.0's root names the subset index."""
    result = lab.sync(publish_tags=publish_tags, tags=["2.*"], platforms=[ARM64])
    assert result.returncode == 0, outcome(result)
    assert not lab.holds("a", lab.upstream_digest("a", "1.0.0"))
    assert not lab.holds("a", lab.platform_digest("a", "1.0.0", ARM64))
    subset = lab.served_content("a", "2.0.0")
    assert subset != lab.upstream_digest("a", "2.0.0")
    assert [m["digest"] for m in lab.destination_index("a", subset)["manifests"]] == [
        lab.platform_digest("a", "2.0.0", ARM64)
    ]
    assert set(lab.root("a")["tags"]) == {"2.0.0"}


# ---------------------------------------------------------------------------
# A single manifest outside the subset
# ---------------------------------------------------------------------------


@PUBLISH
def test_a_single_manifest_outside_the_platform_subset_is_skipped_before_anything_is_pushed(
    lab: Lab, single_for: Any, publish_tags: bool
) -> None:
    """The manifest declares linux/arm64, `platforms:` lists amd64: not pushed, not tagged, not served. It is no near
    miss (another architecture), so the package is `excluded` and the run, which still copies `a`, exits 0."""
    digest = single_for(ARM64)
    result = lab.sync(publish_tags=publish_tags, platforms=[AMD64])
    assert result.returncode == 0, outcome(result)
    assert not lab.holds("single", digest), outcome(result)
    assert lab.destination_tags("single") == set(), outcome(result)
    root = lab.tree / "p" / f"{lab.upstream.name('single')}.json"
    assert not root.exists(), outcome(result)
    rows = {row["name"]: row for row in report_of(result)["sources"][0]["packages"]}
    single = rows[lab.upstream.name("single")]
    assert single["outcome"] == "excluded", outcome(result)
    assert single["tags_skipped"] == 1, outcome(result)
    assert "linux/arm64" in single["detail"], outcome(result)
    assert rows[lab.upstream.name("a")]["outcome"] == "copied", outcome(result)
    assert "tags_skipped" not in rows[lab.upstream.name("a")], outcome(result)
    assert lab.holds("a", lab.platform_digest("a", "1.0.0", AMD64)), (
        "the package beside it still syncs"
    )


@PUBLISH
def test_a_single_manifest_inside_the_platform_subset_is_pushed_but_its_root_is_refused_as_not_an_image_index(
    lab: Lab, single_for: Any, publish_tags: bool
) -> None:
    """Twin of the skip: `platforms:` lists the manifest's own platform, so it is pushed (unchanged), then the root write
    refuses a dispatch object that is not an image index; that package fails, the one beside it syncs.

    The refusal is existing behaviour of the root writer, not of the subset: a tag whose content is a
    single manifest cannot be served, whatever `platforms:` says.
    """
    digest = single_for(ARM64)
    result = lab.sync(publish_tags=publish_tags, platforms=[ARM64])
    assert result.returncode == 1, outcome(result)
    assert lab.holds("single", digest), outcome(result)
    rows = {row["name"]: row for row in report_of(result)["sources"][0]["packages"]}
    single = rows[lab.upstream.name("single")]
    assert single["outcome"] == "failed", outcome(result)
    assert "not an OCI image index" in single["detail"], outcome(result)
    assert rows[lab.upstream.name("a")]["outcome"] == "copied", outcome(result)


# ---------------------------------------------------------------------------
# canonical_tags: the keep tags of the subset index and of the kept platform
# ---------------------------------------------------------------------------


@PUBLISH
@pytest.mark.parametrize("canonical_tags", [True, False], ids=["keep_tags", "no_keep_tags"])
def test_the_canonical_tags_setting_decides_the_keep_tags_of_a_platform_subset(
    lab: Lab, publish_tags: bool, canonical_tags: bool
) -> None:
    """`sha256.<hex>` exists for the subset index and the kept platform manifest exactly when `canonical_tags` is on."""
    result = lab.sync(
        publish_tags=publish_tags, canonical_tags=canonical_tags, platforms=[AMD64]
    )
    assert result.returncode == 0, outcome(result)
    subset = lab.served_content("a", "1.0.0")
    kept = lab.platform_digest("a", "1.0.0", AMD64)
    tags = lab.destination_tags("a")
    assert (keep_tag(subset) in tags) is canonical_tags, f"subset keep tag; tags={tags}"
    assert (keep_tag(kept) in tags) is canonical_tags, f"platform keep tag; tags={tags}"
    # the content is reachable by digest whatever the tags say
    assert lab.holds("a", subset)
    assert lab.holds("a", kept)
    if not publish_tags and not canonical_tags:
        assert tags == set(), "nothing is tagged at all"


# ---------------------------------------------------------------------------
# Dry run
# ---------------------------------------------------------------------------


@PUBLISH
def test_a_dry_run_of_a_platform_subset_pushes_and_serves_nothing_and_the_real_run_after_it_does(
    lab: Lab, publish_tags: bool
) -> None:
    """`--dry-run` leaves registry, served tree and cache empty; the same spec without it then writes all three."""
    kept = lab.platform_digest("a", "1.0.0", AMD64)
    dry = lab.sync(publish_tags=publish_tags, platforms=[AMD64], flags=("--dry-run",))
    assert dry.returncode == 0, outcome(dry)
    assert report_of(dry).get("estimated_bytes") is not None, outcome(dry)
    for package in ("a", "b"):
        assert lab.destination_tags(package) == set(), outcome(dry)
    assert not lab.holds("a", kept), outcome(dry)
    assert not lab.output.exists() or tree_hash(lab.output) == {}, outcome(dry)
    assert lab.cache_records() == [], outcome(dry)

    real = lab.sync(publish_tags=publish_tags, platforms=[AMD64])
    assert real.returncode == 0, outcome(real)
    assert lab.holds("a", kept), "the dry run left nothing that makes the real run skip"
    assert (lab.tree / "c" / "index.json").is_file()


# ---------------------------------------------------------------------------
# An upstream whose entries carry os.features: the filter must name them
# ---------------------------------------------------------------------------

GLIBC = "linux/amd64+libc.glibc"
GLIBC_ARM = "linux/arm64+libc.glibc"
SERVED = pytest.mark.parametrize(
    "unsigned", [False, True], ids=["mirror_signed_staged", "unsigned_in_place"]
)


def glibc_lab(lab: Lab) -> Lab:
    """Publish the `glibc` package alone: every platform entry is stamped `libc.glibc`."""
    lab.upstream.publish(("glibc",))
    return lab


@SERVED
def test_a_platform_filter_that_omits_the_entries_os_features_fails_the_package_and_the_source_and_leaves_the_served_tree(
    lab: Lab, unsigned: bool
) -> None:
    """The E1 shape: `platforms: [linux/amd64]` against entries stamped `libc.glibc` selects no tag. The package fails
    `subset_selects_nothing` naming the entries, so does the source; nothing reaches the destination, and a tree an
    earlier run served stays byte-identical, records included."""
    glibc_lab(lab)
    good = lab.sync(publish_tags=True, unsigned=unsigned, platforms=[GLIBC])
    assert good.returncode == 0, outcome(good)
    tree_before, cache_before = tree_hash(lab.output), lab.cache_state()
    assert cache_before, "the matching run recorded its digest"
    tags_before = lab.destination_tags("glibc")

    bad = lab.sync(publish_tags=True, unsigned=unsigned, platforms=[AMD64])
    assert bad.returncode == 1, outcome(bad)
    source = report_of(bad)["sources"][0]
    (package,) = source["packages"]
    assert package["outcome"] == "failed", outcome(bad)
    assert package["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(bad)
    assert GLIBC in package["detail"] and GLIBC_ARM in package["detail"], outcome(bad)
    assert package["detail"].index(GLIBC) < package["detail"].index(GLIBC_ARM), "sorted"
    assert "platforms: [linux/amd64] selects no tag" in package["detail"], outcome(bad)
    assert package["tags_skipped"] == 2, outcome(bad)
    assert source["failure"] == {"code": 78, "slug": "subset_selects_nothing"}, outcome(bad)
    assert source["served_index"] == "unchanged", outcome(bad)
    assert report_of(bad)["counters"]["failed"] == 1, outcome(bad)
    assert tree_hash(lab.output) == tree_before, "the served tree is byte-identical"
    assert lab.cache_state() == cache_before, "nothing was recorded"
    assert lab.destination_tags("glibc") == tags_before, "nothing new reached the destination"


@SERVED
def test_a_near_miss_package_fails_the_run_with_78_under_fail_fast(lab: Lab, unsigned: bool) -> None:
    """Under `--fail-fast` the package's own code is the exit code, and nothing is pushed or served."""
    glibc_lab(lab)
    result = lab.sync(publish_tags=True, unsigned=unsigned, flags=("--fail-fast",), platforms=[AMD64])
    assert result.returncode == 78, outcome(result)
    assert lab.destination_tags("glibc") == set(), outcome(result)
    assert not lab.output.exists() or tree_hash(lab.output) == {}, outcome(result)
    assert lab.cache_records() == [], outcome(result)


def test_an_excluded_only_source_exits_78_under_fail_fast(lab: Lab) -> None:
    """No package is a near miss, so each is `excluded` and the source verdict ends the run with its own code."""
    result = lab.sync(publish_tags=True, flags=("--fail-fast",), platforms=["windows/amd64"])
    assert result.returncode == 78, outcome(result)
    assert not lab.output.exists() or tree_hash(lab.output) == {}, outcome(result)


@SERVED
def test_a_platform_filter_that_names_the_entries_os_features_copies_the_package(
    lab: Lab, unsigned: bool
) -> None:
    """Green twin of the E1 shape: `linux/amd64+libc.glibc` selects the stamped entry. `1.0.0` lands as a subset index;
    `2.0.0` has no amd64 entry, is skipped and counted, and the package still copies."""
    glibc_lab(lab)
    result = lab.sync(publish_tags=True, unsigned=unsigned, platforms=[GLIBC])
    assert result.returncode == 0, outcome(result)
    source = report_of(result)["sources"][0]
    (package,) = source["packages"]
    assert package["outcome"] == "copied", outcome(result)
    assert package["tags_skipped"] == 1, outcome(result)
    assert "failure" not in source, outcome(result)
    assert set(lab.root("glibc")["tags"]) == {"1.0.0"}, outcome(result)
    subset = lab.served_content("glibc", "1.0.0")
    assert subset != lab.upstream_digest("glibc", "1.0.0"), "the root names the subset index"
    assert [m["digest"] for m in lab.destination_index("glibc", subset)["manifests"]] == [
        lab.platform_digest("glibc", "1.0.0", GLIBC)
    ]


def test_a_run_that_skips_no_tag_reports_no_skipped_tags_and_no_exclusions(lab: Lab) -> None:
    """Both platforms named: every tag lands, so neither `tags_skipped` nor `counters.excluded` is serialized."""
    glibc_lab(lab)
    result = lab.sync(publish_tags=True, platforms=[GLIBC, GLIBC_ARM])
    assert result.returncode == 0, outcome(result)
    report = report_of(result)
    (package,) = report["sources"][0]["packages"]
    assert package["outcome"] == "copied", outcome(result)
    assert "tags_skipped" not in package, outcome(result)
    assert "excluded" not in report["counters"], outcome(result)
    assert set(lab.root("glibc")["tags"]) == {"1.0.0", "2.0.0"}, outcome(result)


def test_a_tag_filter_that_selects_no_tag_excludes_the_package_and_fails_the_source(lab: Lab) -> None:
    """`tags:` matching none of the tags is no near miss: the package is `excluded` with the filter in its detail."""
    result = lab.sync(publish_tags=True, tags=["9.*"])
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert {row["outcome"] for row in source["packages"]} == {"excluded"}, outcome(result)
    assert all("tags: [9.*]" in row["detail"] for row in source["packages"]), outcome(result)
    assert source["failure"]["slug"] == "subset_selects_nothing", outcome(result)
    assert not lab.output.exists() or tree_hash(lab.output) == {}, outcome(result)


def test_no_package_with_zero_confirmed_tags_is_reported_copied(lab: Lab, single_for: Any) -> None:
    """The report never says `copied` for a package whose subset confirmed no tag: here one copies, one is excluded."""
    single_for(ARM64)
    result = lab.sync(publish_tags=True, platforms=[AMD64])
    assert result.returncode == 0, outcome(result)
    for row in report_of(result)["sources"][0]["packages"]:
        name = row["name"]
        if row["outcome"] == "copied":
            assert lab.root_exists(name) and lab.root_by_name(name)["tags"], outcome(result)
        else:
            assert row["outcome"] == "excluded", outcome(result)
            assert not lab.root_exists(name), outcome(result)


# ---------------------------------------------------------------------------
# What the source report says when the subset leaves nothing to publish
# ---------------------------------------------------------------------------


def test_a_failed_package_beside_an_excluded_one_is_not_reported_as_an_empty_selection(
    lab: Lab, single_for: Any
) -> None:
    """`broken` selects `linux/amd64` and fails to copy; `single` (arm64 only) is excluded. The failed package may have
    landed writes, so the source keeps its ordinary failure instead of `subset_selects_nothing` / "tree unchanged"."""
    single_for(ARM64)
    lab.upstream.publish(("broken", "single"))
    result = lab.sync(publish_tags=True, unsigned=True, platforms=[AMD64])
    assert result.returncode != 0, outcome(result)
    source = report_of(result)["sources"][0]
    assert {row["outcome"] for row in source["packages"]} == {"failed", "excluded"}, outcome(result)
    assert source.get("failure", {}).get("slug") != "subset_selects_nothing", outcome(result)
    assert "unchanged" not in source.get("failure_detail", ""), outcome(result)


def test_a_tag_filter_that_matches_nothing_fails_the_source_over_an_existing_tree(lab: Lab) -> None:
    """A tree an earlier run served names `1.0.0`; narrowing `tags:` to a glob that matches nothing must not read as
    "already current" (an empty selection vacuously equals the local root): the packages are `excluded`, the source
    fails `subset_selects_nothing`, and the served tree stays byte-identical."""
    first = lab.sync(publish_tags=True, tags=["1.0.0"])
    assert first.returncode == 0, outcome(first)
    tree_before = tree_hash(lab.output)

    result = lab.sync(publish_tags=True, tags=["9.*"])
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert {row["outcome"] for row in source["packages"]} == {"excluded"}, outcome(result)
    assert source["failure"]["slug"] == "subset_selects_nothing", outcome(result)
    assert tree_hash(lab.output) == tree_before, "the served tree is byte-identical"


def test_an_empty_selection_that_removed_the_mirror_signature_does_not_report_an_unchanged_index(
    lab: Lab,
) -> None:
    """Switching a mirror-signed tree to `unsigned_index: true` removes the live signature before any package runs. When
    the subset then selects nothing, the report must not say `served_index: unchanged`."""
    first = lab.sync(publish_tags=True, platforms=[AMD64])
    assert first.returncode == 0, outcome(first)
    signature = lab.tree / "c" / "index.json.sigstore.json"
    assert signature.is_file(), "the first run served a mirror-signed index"

    result = lab.sync(publish_tags=True, unsigned=True, tags=["9.*"])
    assert result.returncode == 1, outcome(result)
    source = report_of(result)["sources"][0]
    assert source["failure"]["slug"] == "subset_selects_nothing", outcome(result)
    assert not signature.exists(), outcome(result)
    assert source["served_index"] == "derived_unsigned", outcome(result)
