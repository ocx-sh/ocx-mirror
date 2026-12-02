"""Acceptance scenarios for re-signing during `ocx-mirror registry sync` (`resign:`).

Specification for plan_signing_dogfood_mirror C-109, D-11, D-14 and the error taxonomy: a package
is verified against its upstream root's `publishers`, copied, then signed (manifests) and
re-attested (SBOMs) with the mirror's key, and the mirror's entry is appended to the root.
Every assertion is on observable state: the process exit code, the JSON report, what the
destination registry holds (checked with the pinned `ocx package verify --key`) and the served tree.

The upstream is the key-signed harness (`src.signed_index`); the mirror key never signs the
upstream, so a mirror signature at the destination can only come from the run under test.
"""

from __future__ import annotations

import json
import subprocess
import urllib.error
import uuid
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

import pytest

from src.helpers import fetch_manifest
from src.mirror_runner import MirrorRunner
from src.registry_spec import OnError, SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    PLATFORMS,
    IndexServer,
    Key,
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
TAGS = ("1.0.0", "2.0.0")


@pytest.fixture()
def sync(mirror_binary: Path, registry: str, tmp_path: Path) -> MirrorRunner:
    work = tmp_path / "run"
    work.mkdir()
    runner = MirrorRunner(mirror_binary, registry, work)
    runner.env["XDG_CACHE_HOME"] = str(tmp_path / "cache")
    return runner


@dataclass(slots=True)
class Run:
    result: subprocess.CompletedProcess[str]
    tree: Path  # the served subtree of the one source
    prefix: str  # destination repository prefix, unique per run
    spec: Path

    @property
    def report(self) -> dict:
        """The JSON report; read lazily, so a run refused at load (no report) fails only where one is needed."""
        return report_of(self.result)

    @property
    def packages(self) -> dict[str, dict]:
        return {
            package["name"]: package
            for package in self.report["sources"][0]["packages"]
        }

    def package(self, name: str) -> dict:
        """The report row of `name`; its absence is the assertion that fails (the source stopped before any package)."""
        assert name in self.packages, (
            f"no report row for {name}\n{outcome(self.result)}"
        )
        return self.packages[name]


def outcome(result: subprocess.CompletedProcess[str]) -> str:
    return f"rc={result.returncode}\n--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"


def sync_resigning(
    sync: MirrorRunner,
    upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
    *,
    packages: tuple[str, ...] = ("a", "b"),
    sign_key: Key | None = None,
    publisher: dict | None = None,
    index_signature: Literal["off", "warn", "enforce"] | None = "enforce",
    on_error: OnError = "continue",
    flags: tuple[str, ...] = (),
) -> Run:
    """Publish `packages` upstream, then `registry sync` with `resign:` (mirror key unless told) and `index_sign:`."""
    keys = upstream.keys
    signer = sign_key or keys.mirror
    upstream.publish(packages)
    give_mirror_the_password(sync, signer)
    prefix = f"mirror-{uuid.uuid4().hex[:8]}"
    spec = tmp_path / "registry.yml"
    write_registry_spec(
        spec,
        target_registry=mirror_registry,
        target_repository=prefix,
        output=tmp_path / "public",
        on_error=on_error,
        sources=[
            SourceSpec(
                registry=upstream.registry,
                index=upstream.url,
                as_name=SOURCE_AS,
                trusted_hosts=["127.0.0.1", "localhost"],
                index_signature=index_signature,
                index_publishers=[keys.upstream.entry],
            )
        ],
        resign={
            "sign": mirror_sign_block(signer),
            "publisher": publisher or keys.mirror.entry,
        },
        index_sign=mirror_sign_block(keys.mirror),
    )
    result = sync.run(
        "registry", "sync", str(spec), "--format", "json", *flags, check=False
    )
    return Run(result, tmp_path / "public" / SOURCE_AS, prefix, spec)


def destination(run: Run, upstream: SignedUpstream, package: str) -> str:
    return f"{run.prefix}/{upstream.name(package)}"


def has_signer(
    upstream: SignedUpstream,
    home: Path,
    mirror_registry: str,
    run: Run,
    package: str,
    tag: str,
    platform: str,
    key: Key,
    *,
    attestation: bool = False,
) -> bool:
    """Whether the destination platform manifest carries a signature (or SBOM attestation) of `key`."""
    digest = upstream.world.packages[package].platform_digests[(tag, platform)]
    result = verify_package(
        upstream.ocx_binary,
        home,
        registry=mirror_registry,
        reference=f"{destination(run, upstream, package)}@{digest}",
        key=key,
        attestation=attestation,
    )
    return result.returncode == 0


def tag_absent(registry: str, repository: str, tag: str) -> bool:
    try:
        fetch_manifest(registry, repository, tag)
    except urllib.error.HTTPError as error:
        return error.code == 404
    return False


def root_of(run: Run, upstream: SignedUpstream, package: str) -> dict:
    return json.loads((run.tree / "p" / f"{upstream.name(package)}.json").read_text())


# ---------------------------------------------------------------------------
# S-015 green: verify, copy, sign, attest, append
# ---------------------------------------------------------------------------


def test_resign_adds_the_mirror_signature_beside_the_upstream_one_on_every_platform_manifest(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, V-19: each copied platform manifest verifies with the mirror key alone and keeps the upstream signature."""
    run = sync_resigning(sync, signed_upstream, mirror_registry, tmp_path)
    assert run.result.returncode == 0, outcome(run.result)
    keys = signed_upstream.keys
    home = tmp_path / "verify-home"
    for package in ("a", "b"):
        for tag in TAGS:
            for platform in PLATFORMS:
                where = f"{package} {tag} {platform}"
                assert has_signer(
                    signed_upstream,
                    home,
                    mirror_registry,
                    run,
                    package,
                    tag,
                    platform,
                    keys.mirror,
                ), where
                assert has_signer(
                    signed_upstream,
                    home,
                    mirror_registry,
                    run,
                    package,
                    tag,
                    platform,
                    keys.upstream,
                ), where


def test_resign_attaches_a_mirror_signed_copy_of_each_sbom_attestation(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, V-19: the CycloneDX attestation verifies with the mirror key and with the upstream key."""
    run = sync_resigning(sync, signed_upstream, mirror_registry, tmp_path)
    assert run.result.returncode == 0, outcome(run.result)
    keys = signed_upstream.keys
    home = tmp_path / "verify-home"
    for package in ("a", "b"):
        for platform in PLATFORMS:
            where = f"{package} 1.0.0 {platform}"
            assert has_signer(
                signed_upstream,
                home,
                mirror_registry,
                run,
                package,
                "1.0.0",
                platform,
                keys.mirror,
                attestation=True,
            ), where
            assert has_signer(
                signed_upstream,
                home,
                mirror_registry,
                run,
                package,
                "1.0.0",
                platform,
                keys.upstream,
                attestation=True,
            ), where


def test_resign_appends_the_mirror_entry_to_each_served_root_keeping_the_upstream_entries_first(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, C-109 step 5: `publishers` = upstream entries then the mirror entry."""
    run = sync_resigning(sync, signed_upstream, mirror_registry, tmp_path)
    assert run.result.returncode == 0, outcome(run.result)
    keys = signed_upstream.keys
    for package in ("a", "b"):
        assert root_of(run, signed_upstream, package)["publishers"] == [
            keys.upstream.entry,
            keys.mirror.entry,
        ]


def test_resign_reports_each_package_resigned_and_the_upstream_index_verified(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, C-111: `resigned: true` per package; the source's upstream index is `verified`."""
    run = sync_resigning(sync, signed_upstream, mirror_registry, tmp_path)
    assert run.result.returncode == 0, outcome(run.result)
    assert run.report["sources"][0]["upstream_index"] == "verified"
    packages = run.packages
    assert {
        name: packages[name].get("resigned")
        for name in map(signed_upstream.name, ("a", "b"))
    } == {
        signed_upstream.name("a"): True,
        signed_upstream.name("b"): True,
    }


def test_a_client_naming_only_the_mirror_key_accepts_the_served_index_under_enforce(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, V-19: the index_sign'd tree verifies under the mirror's key and not under the upstream's."""
    run = sync_resigning(sync, signed_upstream, mirror_registry, tmp_path)
    assert run.result.returncode == 0, outcome(run.result)
    server = IndexServer(run.tree)
    try:
        accepted = signed_upstream.client_check(
            publishers=[signed_upstream.keys.mirror.entry], index_url=server.base_url
        )
        refused = signed_upstream.client_check(index_url=server.base_url)
    finally:
        server.stop()
    assert accepted.returncode == 0, accepted.stderr
    assert refused.returncode != 0, (
        "the upstream key must not verify what the mirror signed"
    )


def test_resign_refuses_a_publisher_equal_to_an_upstream_entry_and_copies_nothing(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """Edge (plan, edge cases): `resign.publisher` equal to an upstream signer is refused, never appended twice.

    A mirror signature made with the upstream's own key cannot be told apart from the upstream's, so
    the package fails 78 `resign_publisher_mismatch` and nothing is copied; process exit is 1 under
    `continue`. The red twin is `test_resign_adds_the_mirror_signature_beside_the_upstream_one_...`,
    which differs only in naming the mirror's own key.
    """
    keys = signed_upstream.keys
    run = sync_resigning(
        sync,
        signed_upstream,
        mirror_registry,
        tmp_path,
        sign_key=keys.upstream,
        publisher=keys.upstream.entry,
    )
    assert run.result.returncode == 1, outcome(run.result)
    for package in ("a", "b"):
        failed = run.package(signed_upstream.name(package))
        assert failed["outcome"] == "failed", outcome(run.result)
        assert failed.get("failure") == {
            "code": 78,
            "slug": "resign_publisher_mismatch",
        }, outcome(run.result)
        assert "also matches an upstream signer" in failed["detail"], failed["detail"]
        assert tag_absent(
            mirror_registry, destination(run, signed_upstream, package), "1.0.0"
        ), "a refused package must not be copied"


# ---------------------------------------------------------------------------
# V-18 reds: nothing is signed that was not verified
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("bad", "slug"),
    [("other", "package_signer_not_listed"), ("nopub", "no_upstream_publishers")],
)
def test_a_package_that_cannot_be_verified_fails_77_and_is_not_copied_while_a_good_one_is_resigned(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
    bad: str,
    slug: str,
) -> None:
    """S-015, V-18, D-14: per-package 77 in the report, process exit 1 under `continue`, the good package re-signed."""
    run = sync_resigning(
        sync, signed_upstream, mirror_registry, tmp_path, packages=("a", bad)
    )
    assert run.result.returncode == 1, outcome(run.result)
    failed = run.package(signed_upstream.name(bad))
    assert failed["outcome"] == "failed", outcome(run.result)
    assert failed.get("failure") == {"code": 77, "slug": slug}, outcome(run.result)
    assert tag_absent(
        mirror_registry, destination(run, signed_upstream, bad), "1.0.0"
    ), "a refused package must not be copied"
    keys = signed_upstream.keys
    good = run.package(signed_upstream.name("a"))
    assert good.get("resigned") is True, outcome(run.result)
    assert has_signer(
        signed_upstream,
        tmp_path / "verify-home",
        mirror_registry,
        run,
        "a",
        "1.0.0",
        PLATFORMS[0],
        keys.mirror,
    )


@pytest.mark.parametrize("bad", ["other", "nopub"])
def test_a_package_that_cannot_be_verified_exits_77_under_fail_fast(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
    bad: str,
) -> None:
    """S-015, V-18, D-14: `fail_fast` makes the process exit with the package's own code."""
    run = sync_resigning(
        sync,
        signed_upstream,
        mirror_registry,
        tmp_path,
        packages=(bad,),
        on_error="fail_fast",
    )
    assert run.result.returncode == 77, outcome(run.result)
    assert tag_absent(mirror_registry, destination(run, signed_upstream, bad), "1.0.0")


def test_a_package_with_an_attestation_that_does_not_verify_fails_77_and_is_not_copied(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, C-109 step 3: one SBOM attestation by an unlisted signer fails the package, though its signatures verify."""
    run = sync_resigning(
        sync, signed_upstream, mirror_registry, tmp_path, packages=("a", "badsbom")
    )
    assert run.result.returncode == 1, outcome(run.result)
    failed = run.package(signed_upstream.name("badsbom"))
    assert failed["outcome"] == "failed", outcome(run.result)
    assert failed.get("failure", {}).get("code") == 77, outcome(run.result)
    assert tag_absent(
        mirror_registry, destination(run, signed_upstream, "badsbom"), "1.0.0"
    )
    assert run.package(signed_upstream.name("a")).get("resigned") is True, (
        "the clean package beside it is re-signed"
    )


@pytest.mark.parametrize("index_signature", ["warn", None])
def test_resign_with_a_source_not_at_enforce_is_refused_at_load_with_65(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
    index_signature: Literal["off", "warn", "enforce"] | None,
) -> None:
    """S-015, D-11, V-18: `resign:` needs `enforce` on every source (load time, before any request)."""
    run = sync_resigning(
        sync,
        signed_upstream,
        mirror_registry,
        tmp_path,
        index_signature=index_signature,
    )
    assert run.result.returncode == 65, outcome(run.result)
    assert "enforce" in run.result.stderr, outcome(run.result)


def test_a_resign_publisher_that_is_not_the_signing_identity_fails_78(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
) -> None:
    """S-015, C-109 step 6: the mirror key signs, `resign.publisher` names the other key."""
    run = sync_resigning(
        sync,
        signed_upstream,
        mirror_registry,
        tmp_path,
        packages=("a",),
        publisher=signed_upstream.keys.other.entry,
        on_error="fail_fast",
    )
    assert run.result.returncode == 78, outcome(run.result)
    assert (
        "resign.publisher does not match the identity that signed"
        in run.result.stderr + run.result.stdout
    )
    failed = run.package(signed_upstream.name("a"))
    assert failed.get("failure", {}).get("slug") == "resign_publisher_mismatch", (
        outcome(run.result)
    )


# ---------------------------------------------------------------------------
# Trust invariant: nothing is re-signed after a refuted upstream check
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("on_error", ["continue", "fail_fast"])
def test_a_tampered_upstream_catalog_fails_the_source_and_nothing_is_signed_or_copied(
    sync: MirrorRunner,
    signed_upstream: SignedUpstream,
    mirror_registry: str,
    tmp_path: Path,
    on_error: OnError,
) -> None:
    """S-015, D-11: a catalog that no longer matches its signature fails the source (65 under `enforce`); no write follows.

    A source failure follows the package rule (D-14): under `continue` the source is reported failed
    and the process exits 1; under `fail_fast` the run ends with the source's own code 65 and, being a
    whole-run abort, renders no report.
    """
    signed_upstream.publish(("a",))
    signed_upstream.tamper_catalog()
    keys = signed_upstream.keys
    prefix = f"mirror-{uuid.uuid4().hex[:8]}"
    give_mirror_the_password(sync, keys.mirror)
    spec = tmp_path / "registry.yml"
    write_registry_spec(
        spec,
        target_registry=mirror_registry,
        target_repository=prefix,
        output=tmp_path / "public",
        on_error=on_error,
        sources=[
            SourceSpec(
                registry=signed_upstream.registry,
                index=signed_upstream.url,
                as_name=SOURCE_AS,
                trusted_hosts=["127.0.0.1", "localhost"],
                index_signature="enforce",
                index_publishers=[keys.upstream.entry],
            )
        ],
        resign={"sign": mirror_sign_block(keys.mirror), "publisher": keys.mirror.entry},
        index_sign=mirror_sign_block(keys.mirror),
    )
    result = sync.run("registry", "sync", str(spec), "--format", "json", check=False)
    if on_error == "fail_fast":
        assert result.returncode == 65, outcome(result)
    else:
        assert result.returncode == 1, outcome(result)
        failure = report_of(result)["sources"][0]["failure"]
        assert failure["code"] == 65, outcome(result)
    repository = f"{prefix}/{signed_upstream.name('a')}"
    for tag in TAGS:
        assert tag_absent(mirror_registry, repository, tag), (
            "a refuted source must write nothing"
        )
