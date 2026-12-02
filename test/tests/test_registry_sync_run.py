"""Acceptance specs for run-level behaviour of `ocx-mirror registry sync` with signing.

What one source's failure does to the others in the run (`on_error: continue` against `fail_fast`),
what a dry run leaves behind, what a second run skips, and which re-signing failures end the whole
run (a tool that does not answer) against which fail one package (a verdict from the tool).

Every assertion is on observable state: the exit code, the JSON report, the destination registry,
the served tree and the cache root. The upstream is the key-signed harness (`src.signed_index`).
"""

from __future__ import annotations

import json
import stat
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Literal
from uuid import uuid4

import pytest

from src.mirror_runner import MirrorRunner
from src.registry_spec import OnError, SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    CATALOG,
    SIGNATURE,
    SignedUpstream,
    give_mirror_the_password,
    mirror_sign_block,
    report_of,
    signed_upstream,
    tree_hash,
    upstream_keys,
    upstream_world,
    verify_package,
)

LOOPBACK = ["127.0.0.1", "localhost"]
PACKAGES = ("a", "b")


def outcome(result: subprocess.CompletedProcess[str]) -> str:
    return f"rc={result.returncode}\n--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"


class Lab:
    """A signed upstream, a runner with a private cache, one output tree and a destination prefix."""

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
        self.cache = tmp_path / "cache"
        self.prefix = f"run{uuid4().hex[:8]}"
        give_mirror_the_password(runner, upstream.keys.mirror)

    # -- running
    def source(self, as_name: str, **kwargs: Any) -> SourceSpec:
        return SourceSpec(
            registry=kwargs.pop("registry", self.upstream.registry),
            index=self.upstream.url,
            as_name=as_name,
            trusted_hosts=list(LOOPBACK),
            **kwargs,
        )

    def sync(
        self,
        sources: list[SourceSpec],
        *,
        on_error: OnError = "continue",
        resign: bool = False,
        index: Literal["signed", "unsigned"] = "signed",
        flags: tuple[str, ...] = (),
        **spec: Any,
    ) -> subprocess.CompletedProcess[str]:
        keys = self.upstream.keys
        if resign:
            spec["resign"] = {
                "sign": mirror_sign_block(keys.mirror),
                "publisher": keys.mirror.entry,
            }
        if index == "signed":
            spec["index_sign"] = mirror_sign_block(keys.mirror)
        else:
            spec["unsigned_index"] = True
        write_registry_spec(
            self.tmp_path / "registry.yml",
            target_registry=self.mirror_registry,
            target_repository=self.prefix,
            output=self.output,
            on_error=on_error,
            sources=sources,
            # two sources need `{registry}` (the `as:` name) to keep their packages apart
            destination="{registry}/{namespace}/{package}",
            **spec,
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

    def resigning_source(self, as_name: str) -> SourceSpec:
        """A source `resign:` accepts: `enforce` against the upstream key."""
        return self.source(
            as_name,
            index_signature="enforce",
            index_publishers=[self.upstream.keys.upstream.entry],
        )

    def change_upstream(self) -> None:
        """A renewed upstream catalog: the next run cannot short-circuit."""
        self.upstream.resign(expires_in_days=90)

    # -- the destination's side
    def repository(self, as_name: str, package: str) -> str:
        return f"{self.prefix}/{as_name}/{self.upstream.name(package)}"

    def tags(self, as_name: str, package: str) -> set[str]:
        try:
            with urllib.request.urlopen(
                f"http://{self.mirror_registry}/v2/{self.repository(as_name, package)}/tags/list"
            ) as r:
                return set(json.loads(r.read()).get("tags") or [])
        except urllib.error.HTTPError as error:
            assert error.code == 404, f"unexpected {error.code} listing tags"
            return set()

    def referrer_count(self, as_name: str, package: str, platform_digest: str) -> int:
        url = f"http://{self.mirror_registry}/v2/{self.repository(as_name, package)}/referrers/{platform_digest}"
        try:
            with urllib.request.urlopen(url) as response:
                return len(json.loads(response.read()).get("manifests", []))
        except urllib.error.HTTPError as error:
            assert error.code == 404, f"unexpected {error.code} from {url}"
            return 0

    def mirror_signed(self, as_name: str, package: str = "a") -> bool:
        """Whether every platform manifest of `package` at the destination verifies under the mirror key."""
        keys = self.upstream.keys
        return all(
            verify_package(
                self.upstream.ocx_binary,
                self.tmp_path / "verify-home",
                registry=self.mirror_registry,
                reference=f"{self.repository(as_name, package)}@{digest}",
                key=keys.mirror,
            ).returncode
            == 0
            for digest in self.upstream.world.packages[package].platform_digests.values()
        )

    def mirror_referrers(self, as_name: str) -> dict[tuple[str, str, str], int]:
        """Referrer count of every upstream platform manifest of the synced packages, per (package, tag, platform)."""
        counts: dict[tuple[str, str, str], int] = {}
        for package in PACKAGES:
            for (tag, platform), digest in self.upstream.world.packages[
                package
            ].platform_digests.items():
                counts[(package, tag, platform)] = self.referrer_count(
                    as_name, package, digest
                )
        return counts

    # -- the served tree and the cache
    def served(self, as_name: str) -> Path:
        return self.output / as_name

    def served_files(self, as_name: str) -> dict[str, str]:
        tree = self.served(as_name)
        return tree_hash(tree) if tree.exists() else {}

    def cache_records(self) -> list[str]:
        """State files the run recorded under the cache root (digest, mark, served-catalog record)."""
        return sorted(
            path.name
            for path in self.cache.rglob("*")
            if path.suffix in {".digest", ".mark", ".served"}
        )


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


def source_report(result: subprocess.CompletedProcess[str], as_name: str) -> dict:
    return next(
        source
        for source in report_of(result)["sources"]
        if source["as_name"] == as_name
    )


def packages_of(source: dict) -> dict[str, dict]:
    return {package["name"]: package for package in source["packages"]}


# ---------------------------------------------------------------------------
# One source fails to sign; another source of the run
# ---------------------------------------------------------------------------

#: `ocx index sign` takes the registry as clients spell it and refuses a zero-padded port, so only the source that names it fails to sign.
def unsignable_registry(upstream: SignedUpstream) -> str:
    host, port = upstream.registry.rsplit(":", 1)
    return f"{host}:0{port}"


def test_one_source_that_fails_to_sign_does_not_stop_the_next_source_under_continue(
    lab: Lab,
) -> None:
    """Exit 1; the failing source reports `index_sign_failed` and serves nothing; the other signs and serves its tree."""
    bad = lab.source("bad", registry=unsignable_registry(lab.upstream))
    good = lab.source("good")
    result = lab.sync([bad, good])
    assert result.returncode == 1, outcome(result)
    failed = source_report(result, "bad")
    assert failed["failure"] == {"code": 1, "slug": "index_sign_failed"}, outcome(result)
    assert lab.served_files("bad") == {}, "no served byte for the source that did not sign"
    healthy = source_report(result, "good")
    assert "failure" not in healthy, outcome(result)
    assert healthy["served_index"] == "mirror_signed"
    assert (lab.served("good") / SIGNATURE).is_file()
    assert lab.tags("good", "a") >= {"1.0.0", "2.0.0"}


def test_the_same_two_sources_both_sign_when_both_registries_are_spelled_as_clients_spell_them(
    lab: Lab,
) -> None:
    """Red twin: only the registry spelling differs; exit 0 and both sources serve a signed tree."""
    result = lab.sync([lab.source("bad"), lab.source("good")])
    assert result.returncode == 0, outcome(result)
    for as_name in ("bad", "good"):
        assert (lab.served(as_name) / SIGNATURE).is_file()
        assert "failure" not in source_report(result, as_name)


def test_one_source_that_fails_to_sign_ends_the_run_under_fail_fast_before_the_next_source(
    lab: Lab,
) -> None:
    """`fail_fast` twin of the continue case: the process exits with the source's code and the second source is not served."""
    bad = lab.source("bad", registry=unsignable_registry(lab.upstream))
    result = lab.sync([bad, lab.source("good")], on_error="fail_fast")
    assert result.returncode == 1, outcome(result)
    assert lab.served_files("good") == {}, outcome(result)
    assert lab.tags("good", "a") == set(), outcome(result)


# ---------------------------------------------------------------------------
# A refused source lets the run continue
# ---------------------------------------------------------------------------


def refused_and_accepted(lab: Lab) -> list[SourceSpec]:
    """Two sources over one upstream: `refused` lists only the wrong key under `enforce`, `accepted` the right one."""
    keys = lab.upstream.keys
    return [
        lab.source(
            "refused",
            index_signature="enforce",
            index_publishers=[keys.other.entry],
        ),
        lab.source(
            "accepted",
            index_signature="enforce",
            index_publishers=[keys.upstream.entry],
        ),
    ]


def test_a_refused_source_fails_alone_and_the_run_continues_under_continue(
    lab: Lab,
) -> None:
    """`on_error: continue`: exit 1, the refused source's own 65 in the report and nothing written; the other source is served."""
    result = lab.sync(refused_and_accepted(lab), index="unsigned")
    assert result.returncode == 1, outcome(result)
    refused = source_report(result, "refused")
    assert refused["failure"]["code"] == 65, outcome(result)
    assert refused["served_index"] == "refused", outcome(result)
    assert lab.served_files("refused") == {}
    assert lab.tags("refused", "a") == set()
    accepted = source_report(result, "accepted")
    assert "failure" not in accepted, outcome(result)
    assert accepted["upstream_index"] == "verified"
    assert (lab.served("accepted") / CATALOG).is_file()
    assert lab.tags("accepted", "a") >= {"1.0.0", "2.0.0"}


def test_a_refused_source_ends_the_run_under_fail_fast_with_its_own_code(
    lab: Lab,
) -> None:
    """`fail_fast` twin: the process exits 65 and the accepted source after it is not served."""
    result = lab.sync(refused_and_accepted(lab), index="unsigned", on_error="fail_fast")
    assert result.returncode == 65, outcome(result)
    assert lab.served_files("accepted") == {}, outcome(result)
    assert lab.tags("accepted", "a") == set(), outcome(result)


# ---------------------------------------------------------------------------
# Dry run
# ---------------------------------------------------------------------------


def test_a_dry_run_with_signing_creates_nothing_and_the_real_run_after_it_writes_everything(
    lab: Lab,
) -> None:
    """`--dry-run` over `resign` and `index_sign`: no registry write, no served file, no cache record; then the real run does all three."""
    sources = [lab.resigning_source("only")]
    dry = lab.sync(sources, resign=True, flags=("--dry-run",))
    assert dry.returncode == 0, outcome(dry)
    for package in PACKAGES:
        assert lab.tags("only", package) == set(), outcome(dry)
    assert lab.served_files("only") == {}, outcome(dry)
    assert not lab.output.exists() or tree_hash(lab.output) == {}, outcome(dry)
    assert lab.cache_records() == [], outcome(dry)

    real = lab.sync(sources, resign=True)
    assert real.returncode == 0, outcome(real)
    assert lab.tags("only", "a") >= {"1.0.0", "2.0.0"}
    assert (lab.served("only") / SIGNATURE).is_file()
    assert lab.cache_records() != []
    assert lab.mirror_signed("only"), "re-signing filed the mirror's signatures"


# ---------------------------------------------------------------------------
# A second run skips what an earlier run already re-signed
# ---------------------------------------------------------------------------


def test_a_second_resign_run_skips_the_packages_the_first_run_resigned_and_files_no_new_referrer(
    lab: Lab,
) -> None:
    """Report: `skipped`, no `resigned`; the destination's referrer counts do not move."""
    sources = [lab.resigning_source("only")]
    first = lab.sync(sources, resign=True)
    assert first.returncode == 0, outcome(first)
    assert all(
        row["outcome"] == "copied" and row.get("resigned") is True
        for row in source_report(first, "only")["packages"]
    ), outcome(first)
    referrers = lab.mirror_referrers("only")
    assert lab.mirror_signed("only")

    lab.change_upstream()  # not a short circuit: the packages are judged one by one
    second = lab.sync(sources, resign=True)
    assert second.returncode == 0, outcome(second)
    report = source_report(second, "only")
    assert report["short_circuited"] is False, outcome(second)
    rows = packages_of(report)
    assert {name: rows[name]["outcome"] for name in rows} == {
        lab.upstream.name(package): "skipped" for package in PACKAGES
    }, outcome(second)
    assert not any(row.get("resigned") for row in rows.values()), outcome(second)
    assert lab.mirror_referrers("only") == referrers


def test_a_package_mirrored_before_resign_was_switched_on_is_copied_and_resigned_by_the_next_run(
    lab: Lab,
) -> None:
    """Red twin: the first run had no `resign:`, so the second is not a skip; it signs and reports `resigned`."""
    sources = [lab.resigning_source("only")]
    first = lab.sync(sources)
    assert first.returncode == 0, outcome(first)
    assert not lab.mirror_signed("only"), "the upstream's signatures are copied, the mirror's do not exist yet"

    lab.change_upstream()
    second = lab.sync(sources, resign=True)
    assert second.returncode == 0, outcome(second)
    rows = packages_of(source_report(second, "only"))
    assert all(
        row["outcome"] != "skipped" and row.get("resigned") is True
        for row in rows.values()
    ), outcome(second)
    assert lab.mirror_signed("only")


# ---------------------------------------------------------------------------
# The re-signing tool: one that does not answer ends the run, a verdict fails one package
# ---------------------------------------------------------------------------


def pin_ocx(lab: Lab, tmp_path: Path, kind: Literal["missing", "exits_1"]) -> None:
    """Point the mirror's `ocx` child (`OCX_BINARY_PIN`) at a path that does not exist, or at a tool that exits 1."""
    path = tmp_path / "no-such-ocx"
    if kind == "exits_1":
        path = tmp_path / "failing-ocx"
        path.write_text("#!/bin/sh\necho 'refusing to sign' >&2\nexit 1\n")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
    lab.runner.env["OCX_BINARY_PIN"] = str(path)


posix_only = pytest.mark.skipif(
    sys.platform == "win32", reason="the stand-in `ocx` is a shell script"
)


@posix_only
@pytest.mark.parametrize("on_error", ["continue", "fail_fast"])
def test_a_missing_ocx_binary_during_resigning_aborts_the_run_with_69_whatever_on_error_says(
    lab: Lab, tmp_path: Path, on_error: OnError
) -> None:
    """The tool never answered: the run ends with 69 and no package row says it was re-signed; the later source is not served."""
    pin_ocx(lab, tmp_path, "missing")
    sources = [lab.resigning_source("first"), lab.resigning_source("second")]
    result = lab.sync(sources, resign=True, index="unsigned", on_error=on_error)
    assert result.returncode == 69, outcome(result)
    assert "signing" in result.stderr + result.stdout, outcome(result)
    assert lab.served_files("second") == {}, outcome(result)
    assert lab.tags("second", "a") == set(), outcome(result)


@posix_only
def test_a_resign_tool_that_exits_with_a_verdict_fails_each_package_and_the_run_goes_on(
    lab: Lab, tmp_path: Path
) -> None:
    """Red twin: the tool answers (exit 1), so it is a package failure with a slug (exit 1 under continue), and the next source runs."""
    pin_ocx(lab, tmp_path, "exits_1")
    sources = [lab.resigning_source("first"), lab.resigning_source("second")]
    result = lab.sync(sources, resign=True, index="unsigned")
    assert result.returncode == 1, outcome(result)
    for as_name in ("first", "second"):
        rows = packages_of(source_report(result, as_name))
        assert rows, f"{as_name} was reached\n{outcome(result)}"
        assert all(
            row["outcome"] == "failed"
            and row.get("failure", {}).get("slug") == "resign_sign_failed"
            for row in rows.values()
        ), outcome(result)
