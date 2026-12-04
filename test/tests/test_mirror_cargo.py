"""Acceptance tests for the `source.type: cargo` build kind, end to end.

Design: `.claude/artifacts/system_design_cargo_source_kind.md` § 6 (the acceptance
rows named per test below). Every test drives the real `ocx-mirror` binary, the real
`rustup` + `cargo` on the host (linux only, marker `requires_rust_toolchain`), the
harness registry and a local HTTPS sparse cargo index (`src/cargo_index.py`) that
serves the crates under `fixtures/cargo/`. No upstream is reached.

One plan -> prepare chain is shared by the module (`chain` fixture): a cargo build
is the slow part, and most rows only differ in what they do to its outputs, which
they copy first. The module-scoped chain is never mutated.

Runs on the host platform only: a foreign `--target` needs a rust-std target the
runner does not carry, so the one-platform rows stand in for the multi-platform
ones where the design needs two (a planned platform that is never prepared is the
"red leg").
"""

from __future__ import annotations

import copy
import hashlib
import json
import lzma
import os
import shutil
import subprocess
import tarfile
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from uuid import uuid4

import pytest

from src.cargo_index import CargoIndexServer, have_openssl
from src.helpers import fetch_manifest
from src.mirror_runner import MirrorRunner
from src.runner import current_platform
from src.signed_index import Key, make_key

pytestmark = pytest.mark.requires_rust_toolchain()

OTHER = "darwin/arm64"  # planned, never built here: the leg that stays red
CRATE = "fixture-tool"
VERSION = "0.2.0"


def _slug(platform: str) -> str:
    return platform.replace("/", "_")


@pytest.fixture(scope="module", autouse=True)
def _toolchain_current(rust_toolchain_current: None) -> None:
    """Every test here runs `prepare`, which installs the toolchain: make that a no-op first."""


@pytest.fixture(scope="module")
def host() -> str:
    return current_platform()


# ---------------------------------------------------------------------------
# Specs, plans and the shared chain
# ---------------------------------------------------------------------------


def write_spec(
    directory: Path,
    *,
    registry: str,
    repo: str,
    index: str,
    platforms: tuple[str, ...],
    crate: str = CRATE,
    cargo: str = "",
    build: str = "",
    min_version: str | None = VERSION,
    libc_lint: bool = False,
) -> Path:
    """A cargo mirror spec against the harness registry and the local index."""
    directory.mkdir(parents=True, exist_ok=True)
    legs = "".join(f"  {p}:\n    runner: ubuntu-latest\n" for p in platforms)
    floor = f'versions:\n  min: "{min_version}"\n' if min_version else ""
    spec = directory / "mirror.yml"
    spec.write_text(
        f"""name: {repo}
target:
  registry: "{registry}"
  repository: "{repo}"
source:
  type: cargo
  crate: {crate}
  index: "{index}"
{cargo}{build}libc_lint: {str(libc_lint).lower()}
cascade: true
build_timestamp: none
{floor}tests:
  - name: version
    command: "{crate} --version"
platforms:
{legs}"""
    )
    return spec


def passing_junit(version: str, platform: str) -> str:
    """What a green native test leg uploads (`_native_`: a platform with no containers)."""
    suite = f"{version}.{_slug(platform)}._native_"
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="{suite}" tests="1" failures="0">
    <testcase name="version" classname="{suite}" time="1.0"/>
  </testsuite>
</testsuites>"""


def write_junit(directory: Path, version: str, platform: str) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    (directory / f"junit-{version}-{_slug(platform)}-_native_.xml").write_text(passing_junit(version, platform))


def make_plan(m: MirrorRunner, spec: Path, out: Path) -> tuple[Path, str]:
    """`pipeline plan` -> (plan.json, its sha256)."""
    result = m.run("package", "pipeline", "plan", "--spec", str(spec), "--format", "json")
    out.write_text(result.stdout)
    return out, hashlib.sha256(out.read_bytes()).hexdigest()


def prepare(
    m: MirrorRunner,
    spec: Path,
    plan: Path,
    version: str,
    work: Path,
    *platforms: str,
    bundles: Path | None = None,
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    args = [
        "package", "pipeline", "prepare",
        "--spec", str(spec),
        "--version", version,
        "--plan", str(plan),
        "--work-dir", str(work),
    ]  # fmt: skip
    for p in platforms:
        args += ["--platform", p]
    if bundles is not None:
        args += ["--bundles-dir", str(bundles)]
    return m.run(*args, check=check)


def push(
    m: MirrorRunner,
    spec: Path,
    bundles: Path,
    junit: Path,
    summary: Path,
    *extra: str,
) -> tuple[subprocess.CompletedProcess[str], dict]:
    result = m.run(
        "package", "pipeline", "push",
        "--spec", str(spec),
        "--bundles-dir", str(bundles),
        "--junit-dir", str(junit),
        "--write-summary", str(summary),
        *extra,
        check=False,
    )  # fmt: skip
    return result, (json.loads(summary.read_text()) if summary.exists() else {})


def registry_tags(registry: str, repo: str) -> set[str] | None:
    """Tags of `repo`, or None when the repository does not exist at all."""
    try:
        with urllib.request.urlopen(f"http://{registry}/v2/{repo}/tags/list") as resp:
            return set(json.load(resp)["tags"] or [])
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise


def failure_reasons(summary: dict) -> dict[str, str]:
    """`{platform: reason}` of every failed platform of every version in the run summary."""
    return {f["platform"]: f["reason"] for v in summary["versions"] for f in v["platforms_failed"]}


def index_annotations(registry: str, repo: str, tag: str) -> dict[str, str]:
    _, body = fetch_manifest(registry, repo, tag)
    return json.loads(body).get("annotations", {})


@dataclass
class Chain:
    """One cargo version through discover and prepare, on the host platform."""

    mirror: MirrorRunner
    server: CargoIndexServer
    registry: str
    root: Path
    spec: Path
    plan: Path
    plan_sha256: str
    version: str
    platform: str
    work: Path
    bundles: Path
    prepare_result: subprocess.CompletedProcess[str]

    @property
    def slug(self) -> str:
        return _slug(self.platform)

    def runner(self) -> MirrorRunner:
        """An independent copy of the runner whose env a test may edit."""
        clone = copy.copy(self.mirror)
        clone.env = dict(self.mirror.env)
        return clone

    def spec_for(self, repo: str, *, platforms: tuple[str, ...] | None = None, **kwargs) -> Path:
        """A fresh spec file for the chain's crate, publishing into `repo`."""
        return write_spec(
            self.root / f"spec-{repo}",
            registry=self.registry,
            repo=repo,
            index=self.server.index_url,
            platforms=platforms or (self.platform,),
            **kwargs,
        )

    def copy_bundles(self, dest: Path) -> Path:
        shutil.copytree(self.bundles, dest)
        return dest


def new_runner(mirror_binary: Path, registry: str, server: CargoIndexServer, root: Path) -> MirrorRunner:
    work = root / "mirror-cwd"
    work.mkdir(parents=True, exist_ok=True)
    m = MirrorRunner(mirror_binary, registry, work)
    m.env.update(server.cargo_home(root / "cargo-home"))
    return m


def build_chain(
    root: Path, m: MirrorRunner, server: CargoIndexServer, registry: str, host: str, *, build: str = ""
) -> Chain:
    """plan -> prepare of the fixture crate on `host`; `build` is extra top-level spec YAML."""
    repo = f"m_{uuid4().hex[:8]}_cargo"
    spec = write_spec(
        root / "spec", registry=registry, repo=repo, index=server.index_url, platforms=(host,), build=build
    )
    plan, sha = make_plan(m, spec, root / "plan.json")
    version = json.loads(plan.read_text())["versions"][0]["version"]
    work, bundles = root / "work", root / "bundles"
    result = prepare(m, spec, plan, version, work, host, bundles=bundles)
    return Chain(m, server, registry, root, spec, plan, sha, version, host, work, bundles, result)


@pytest.fixture(scope="module")
def chain(
    tmp_path_factory: pytest.TempPathFactory, mirror_binary: Path, registry: str, host: str
) -> Chain:
    if not have_openssl():
        pytest.skip("`openssl` is not on PATH: the cargo index needs a throwaway CA")
    root = tmp_path_factory.mktemp("cargo-chain")
    server = CargoIndexServer(root / "index")
    try:
        yield build_chain(root, new_runner(mirror_binary, registry, server, root), server, registry, host)
    finally:
        server.close()


@pytest.fixture(scope="module")
def pushed(chain: Chain) -> dict:
    """`pipeline push` of the chain: the green run that publishes and cascades."""
    junit = chain.root / "junit"
    write_junit(junit, chain.version, chain.platform)
    result, summary = push(
        chain.mirror, chain.spec, chain.bundles, junit, chain.root / "run-summary.json",
        "--plan", str(chain.plan), "--plan-sha256", chain.plan_sha256,
    )  # fmt: skip
    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    return summary


def repo_of(spec: Path) -> str:
    return next(line.split('"')[1] for line in spec.read_text().splitlines() if line.startswith("  repository:"))


# ---------------------------------------------------------------------------
# C2-C6: the whole chain on the fixture crate
# ---------------------------------------------------------------------------


def test_validate_check_plan_prepare_push_exit_zero_and_the_version_is_cascaded(
    chain: Chain, pushed: dict
) -> None:
    """C2-C6: `validate`, `check`, `plan`, `prepare`, `push` over the fixture crate each exit 0."""
    m = chain.runner()
    assert m.run("package", "validate", str(chain.spec)).returncode == 0
    assert m.run("package", "check", str(chain.spec)).returncode == 0

    plan = json.loads(chain.plan.read_text())
    assert plan["schema_version"] == 5
    entry = plan["versions"][0]
    assert entry["version"] == VERSION and entry["platforms"] == [chain.platform]
    assert entry["cargo"]["crate"] == CRATE and entry["cargo"]["bins"] == [CRATE]
    assert entry["build"]["timeout_seconds"] > 0
    assert chain.prepare_result.returncode == 0

    published = pushed["versions"][0]
    assert published["status"] == "published", published
    assert published["platforms_pushed"] == [chain.platform]
    assert published["cascade_tags_written"] == [VERSION, "0.2", "0", "latest"]
    assert registry_tags(chain.registry, repo_of(chain.spec)) >= set(published["cascade_tags_written"])


# ---------------------------------------------------------------------------
# C2: plan refusals
# ---------------------------------------------------------------------------


def test_plan_of_a_lib_only_crate_exits_65(chain: Chain) -> None:
    """C2 bins: a crate with no binary target is refused at plan with 65 (stderr says it has no bin targets)."""
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_lib", crate="fixture-dep", min_version=None)

    result = chain.runner().run("package", "pipeline", "plan", "--spec", str(spec), "--format", "json", check=False)

    assert result.returncode == 65, result.stderr
    assert "no bin targets" in result.stderr, result.stderr


def test_plan_of_a_bare_linux_key_with_the_libc_lint_on_exits_65(chain: Chain, host: str) -> None:
    """Issue 132: a bare Linux key builds glibc, so the spec is refused at load, before any build."""
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_bare", platforms=(host,), libc_lint=True)

    result = chain.runner().run("package", "pipeline", "plan", "--spec", str(spec), "--format", "json", check=False)

    assert result.returncode == 65, result.stderr
    assert "+libc.glibc" in result.stderr, result.stderr


def test_a_glibc_keyed_linux_build_passes_package_creation_with_the_libc_lint_on(
    chain: Chain, host: str, tmp_path: Path
) -> None:
    """Issue 132: the `+libc.glibc` key with the lint on plans, builds and bundles."""
    key = f"{host}+libc.glibc"
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_glibc", platforms=(key,), libc_lint=True)
    plan, _ = make_plan(chain.runner(), spec, tmp_path / "plan.json")
    version = json.loads(plan.read_text())["versions"][0]["version"]
    bundles = tmp_path / "bundles"

    result = prepare(chain.runner(), spec, plan, version, tmp_path / "w", key, bundles=bundles)

    assert result.returncode == 0, result.stderr
    assert list(bundles.glob("bundle-*.tar.xz")), sorted(p.name for p in bundles.iterdir())


# ---------------------------------------------------------------------------
# C4: prepare surface
# ---------------------------------------------------------------------------


def test_prepare_without_platform_exits_64_and_names_the_build(chain: Chain, tmp_path: Path) -> None:
    """C4 / C3: a build entry prepared with no `--platform` (what a v4 renderer emits) -> 64."""
    result = prepare(chain.runner(), chain.spec, chain.plan, chain.version, tmp_path / "w", check=False)

    assert result.returncode == 64, result.stderr
    assert "versions[].build" in result.stderr, result.stderr
    assert not (tmp_path / "w").exists() or not any((tmp_path / "w").iterdir())


def test_prepare_with_an_unknown_platform_exits_64(chain: Chain, tmp_path: Path) -> None:
    """C4 / C3: a `--platform` outside `spec.platforms` -> 64."""
    result = prepare(chain.runner(), chain.spec, chain.plan, chain.version, tmp_path / "w", "freebsd/amd64", check=False)

    assert result.returncode == 64, result.stderr
    assert "freebsd/amd64" in result.stderr, result.stderr


def test_prepare_of_a_build_spec_without_a_plan_and_without_platform_exits_64(
    chain: Chain, tmp_path: Path
) -> None:
    """C4: a spec with a build, run without a plan and without `--platform` -> 64 naming `versions[].build`."""
    result = chain.runner().run(
        "package", "pipeline", "prepare",
        "--spec", str(chain.spec),
        "--version", chain.version,
        "--work-dir", str(tmp_path / "w"),
        check=False,
    )  # fmt: skip

    assert result.returncode == 64, result.stderr
    assert "versions[].build" in result.stderr, result.stderr


def test_prepare_of_an_archive_spec_with_platform_builds_only_that_bundle(
    mirror: MirrorRunner, pipeline_spec: Path, asset_server, tmp_path: Path
) -> None:
    """C4: an archive `prepare --platform linux/amd64` bundles only that platform; `manifest.json` lists only it."""
    (asset_server.dir / "shfmt_v3.7.0_linux_arm64").write_text("#!/bin/sh\necho v3.7.0\n")
    text = pipeline_spec.read_text()
    text = text.replace(
        '        "shfmt_v3.7.0_linux_amd64":',
        f'        "shfmt_v3.7.0_linux_arm64": "{asset_server.url("shfmt_v3.7.0_linux_arm64")}"\n'
        '        "shfmt_v3.7.0_linux_amd64":',
    )
    text = text.replace(
        'assets:\n  linux/amd64:\n    - "shfmt_v.*_linux_amd64$"\n',
        'assets:\n  linux/amd64:\n    - "shfmt_v.*_linux_amd64$"\n  linux/arm64:\n    - "shfmt_v.*_linux_arm64$"\n',
    )
    text = text.replace(
        "platforms:\n  linux/amd64:",
        "platforms:\n  linux/arm64:\n    runner: ubuntu-22.04\n  linux/amd64:",
    )
    pipeline_spec.write_text(text)
    plan = tmp_path / "plan.json"
    plan.write_text(
        mirror.run("package", "pipeline", "plan", "--spec", str(pipeline_spec), "--format", "json").stdout
    )
    version = json.loads(plan.read_text())["versions"][0]["version"]
    assert sorted(json.loads(plan.read_text())["versions"][0]["platforms"]) == ["linux/amd64", "linux/arm64"]

    result = prepare(mirror, pipeline_spec, plan, version, tmp_path / "w", "linux/amd64")

    manifest = json.loads(Path(result.stdout.strip()).read_text())
    assert [b["platform_slug"] for b in manifest["bundles"]] == ["linux_amd64"]
    version_dir = tmp_path / "w" / version
    assert (version_dir / "linux_amd64" / "bundle.tar.xz").exists()
    assert not (version_dir / "linux_arm64").exists()


def test_bundles_dir_holds_the_bundle_its_metadata_and_the_build_record(chain: Chain) -> None:
    """C4: `--bundles-dir` after a cargo prepare without `sbom:` -> exactly three files per task."""
    v, s = chain.version, chain.slug

    assert sorted(p.name for p in chain.bundles.iterdir()) == [
        f"bundle-{v}-{s}-build.json",
        f"bundle-{v}-{s}-metadata.json",
        f"bundle-{v}-{s}.tar.xz",
    ]
    record = json.loads((chain.bundles / f"bundle-{v}-{s}-build.json").read_text())
    assert record["version"] == v and record["platform"] == chain.platform and record["kind"] == "cargo"
    assert record["sha256"] == hashlib.sha256((chain.bundles / f"bundle-{v}-{s}.tar.xz").read_bytes()).hexdigest()
    assert record["rustc"].startswith("rustc ")


def test_bundle_content_has_exactly_the_planned_bins_and_no_install_receipts(chain: Chain, tmp_path: Path) -> None:
    """C5: built `content/` carries no `.crates.toml` / `.crates2.json`, and `bin/` equals the plan's `bins`."""
    bundle = chain.bundles / f"bundle-{chain.version}-{chain.slug}.tar.xz"
    with lzma.open(bundle) as xz, tarfile.open(fileobj=xz) as tar:
        names = [m.name.removeprefix("./") for m in tar.getmembers()]

    assert not [n for n in names if n.rsplit("/", 1)[-1] in (".crates.toml", ".crates2.json")], names
    bins = sorted(n.rsplit("/", 1)[-1] for n in names if "/bin/" in f"/{n}" and not n.endswith("/bin"))
    assert bins == [CRATE], names


def test_a_second_prepare_rebuilds_and_removes_the_previous_outputs(chain: Chain, tmp_path: Path) -> None:
    """C4 / S22: no resume. Stale files of the first prepare are deleted and the build runs again."""
    work = tmp_path / "work"
    shutil.copytree(chain.work, work)
    task_dir = work / chain.version / chain.slug
    assert (task_dir / "build.json").exists() and (task_dir / "bundle.tar.xz").exists()
    (task_dir / "bundle.cdx.json").write_text("stale")
    (task_dir / "source").mkdir(exist_ok=True)
    (task_dir / "source" / "stale.txt").write_text("stale")
    downloads = f"GET /dl/{CRATE}/{chain.version}/download"
    before = chain.server.requests.count(downloads)

    prepare(chain.runner(), chain.spec, chain.plan, chain.version, work, chain.platform)

    assert chain.server.requests.count(downloads) == before + 1, "the second prepare did not fetch the .crate again"
    assert not (task_dir / "bundle.cdx.json").exists()
    assert not (task_dir / "source").exists()
    assert (task_dir / "build.json").exists() and (task_dir / "bundle.tar.xz").exists()


@pytest.mark.parametrize("marker", ["Cargo.toml", ".cargo/config.toml"])
def test_prepare_with_a_work_dir_below_a_cargo_project_exits_78(chain: Chain, tmp_path: Path, marker: str) -> None:
    """C4: a `--work-dir` under a directory holding `Cargo.toml` (or `.cargo/config.toml`) -> 78 naming the path."""
    project = tmp_path / "project"
    (project / marker).parent.mkdir(parents=True)
    (project / marker).write_text("")
    work = project / "work"
    m = chain.runner()
    m.env.update(chain.server.cargo_home(tmp_path / "fresh-cargo-home"))  # an empty cache: a spawned cargo must download the dependency
    before = len(chain.server.requests)

    result = prepare(m, chain.spec, chain.plan, chain.version, work, chain.platform, check=False)

    assert result.returncode == 78, result.stderr
    assert str(project) in result.stderr, result.stderr
    assert not (work / chain.version / chain.slug / "source").exists(), "a child was spawned"
    # cargo's own dependency fetch is the first child: the refusal comes before it
    assert not any("/dl/fixture-dep/" in r for r in chain.server.requests[before:]), "cargo was spawned"


# ---------------------------------------------------------------------------
# C5: build environment and failures
# ---------------------------------------------------------------------------


def test_prepare_without_rustup_on_path_exits_78(chain: Chain, tmp_path: Path) -> None:
    """C5: `PATH` without `rustup` -> 78."""
    m = chain.runner()
    m.env["PATH"] = str(tmp_path / "empty-bin")
    (tmp_path / "empty-bin").mkdir()

    result = prepare(m, chain.spec, chain.plan, chain.version, tmp_path / "w", chain.platform, check=False)

    assert result.returncode == 78, result.stderr
    assert "rustup" in result.stderr, result.stderr


def _plan_and_prepare_crate(chain: Chain, tmp_path: Path, crate: str, **spec_kwargs) -> tuple[subprocess.CompletedProcess[str], Path]:
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_{crate.split('-')[1]}", crate=crate, min_version=None, **spec_kwargs)
    m = chain.runner()
    plan, _ = make_plan(m, spec, tmp_path / "plan.json")
    version = json.loads(plan.read_text())["versions"][0]["version"]
    bundles = tmp_path / "bundles"
    result = prepare(m, spec, plan, version, tmp_path / "w", chain.platform, bundles=bundles, check=False)
    return result, bundles


def test_a_compile_failure_exits_1_with_the_prefixed_cargo_tail(chain: Chain, tmp_path: Path) -> None:
    """C5: a crate that fails to compile -> 1, the error carries the `cargo| ` tail; nothing reaches `--bundles-dir`."""
    result, bundles = _plan_and_prepare_crate(chain, tmp_path, "fixture-broken")

    assert result.returncode == 1, result.stderr
    assert "cargo| " in result.stderr, result.stderr
    assert "deliberate compile failure" in result.stderr, result.stderr
    assert not bundles.exists() or not any(bundles.iterdir())


def test_a_build_past_the_timeout_exits_1_and_names_the_timeout(chain: Chain, tmp_path: Path) -> None:
    """C5: `build.timeout_seconds: 60` against a build script that sleeps for ten minutes -> 1 after about a minute."""
    result, bundles = _plan_and_prepare_crate(
        chain, tmp_path, "fixture-slow", build="build:\n  timeout_seconds: 60\n"
    )

    assert result.returncode == 1, result.stderr
    assert "timed out after 60 s" in result.stderr, result.stderr
    assert not bundles.exists() or not any(bundles.iterdir())


# ---------------------------------------------------------------------------
# C6: push
# ---------------------------------------------------------------------------


def _push_copy(
    chain: Chain, tmp_path: Path, *extra: str, plan: Path | None = None, spec: Path | None = None
) -> tuple[subprocess.CompletedProcess[str], dict, Path, str]:
    """Push a private copy of the chain's bundles into a fresh repository; returns the repo name too."""
    spec = spec or chain.spec_for(f"m_{uuid4().hex[:8]}_push")
    junit = tmp_path / "junit"
    write_junit(junit, chain.version, chain.platform)
    bundles = tmp_path / "bundles"
    if not bundles.exists():
        chain.copy_bundles(bundles)
    result, summary = push(
        chain.runner(), spec, bundles, junit, tmp_path / "run-summary.json",
        "--plan", str(plan or chain.plan), "--plan-sha256", chain.plan_sha256, *extra,
    )  # fmt: skip
    return result, summary, bundles, repo_of(spec)


def test_push_without_a_plan_exits_64(chain: Chain, tmp_path: Path) -> None:
    """C6: a cargo `push` without `--plan` -> 64, before any registry call."""
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_noplan")
    write_junit(tmp_path / "junit", chain.version, chain.platform)

    result, _ = push(chain.runner(), spec, chain.bundles, tmp_path / "junit", tmp_path / "s.json")

    assert result.returncode == 64, result.stderr
    assert registry_tags(chain.registry, repo_of(spec)) is None


def test_push_with_the_sha256_of_another_file_exits_65_before_any_registry_call(chain: Chain, tmp_path: Path) -> None:
    """C6: a `--plan-sha256` that is not the plan's -> 65; nothing is published."""
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_sha")
    write_junit(tmp_path / "junit", chain.version, chain.platform)

    result, _ = push(
        chain.runner(), spec, chain.bundles, tmp_path / "junit", tmp_path / "s.json",
        "--plan", str(chain.plan), "--plan-sha256", hashlib.sha256(b"another file").hexdigest(),
    )  # fmt: skip

    assert result.returncode == 65, result.stderr
    assert registry_tags(chain.registry, repo_of(spec)) is None


def test_push_with_every_build_leg_red_marks_every_planned_pair_missing_bundle(chain: Chain, tmp_path: Path) -> None:
    """C6: no bundles dir at all -> every planned pair is `missing_bundle`, the summary is written, the exit follows the verdict."""
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_red")
    write_junit(tmp_path / "junit", chain.version, chain.platform)

    result, summary = push(
        chain.runner(), spec, tmp_path / "no-such-bundles", tmp_path / "junit", tmp_path / "s.json",
        "--plan", str(chain.plan), "--plan-sha256", chain.plan_sha256,
    )  # fmt: skip

    assert result.returncode == 1, result.stdout
    assert summary["any_red"] is True and summary["any_new_green"] is False
    assert failure_reasons(summary) == {chain.platform: "missing_bundle"}
    assert registry_tags(chain.registry, repo_of(spec)) is None


def test_push_with_one_leg_missing_is_partial_withholds_the_cascade_and_ignores_an_unplanned_bundle(
    chain: Chain, host: str, tmp_path: Path
) -> None:
    """C6: one planned platform without a bundle -> `Partial`, `missing_bundle`, no cascade for V.

    A bundle for an unplanned version is not pushed, and push warns naming it.
    """
    repo = f"m_{uuid4().hex[:8]}_partial"
    spec = chain.spec_for(repo, platforms=(host, OTHER))
    plan, sha = make_plan(chain.runner(), spec, tmp_path / "plan.json")
    bundles = chain.copy_bundles(tmp_path / "bundles")
    for path in list(bundles.iterdir()):  # a stray bundle of a version the plan does not carry
        shutil.copy(path, bundles / path.name.replace(f"-{chain.version}-", "-9.9.9-"))
    junit = tmp_path / "junit"
    write_junit(junit, chain.version, host)
    write_junit(junit, chain.version, OTHER)

    result, summary = push(
        chain.runner(), spec, bundles, junit, tmp_path / "s.json",
        "--plan", str(plan), "--plan-sha256", sha,
    )  # fmt: skip

    assert [v["version"] for v in summary["versions"]] == [chain.version], summary
    row = summary["versions"][0]
    assert row["status"] == "partial", row
    assert row["platforms_pushed"] == [host]
    assert failure_reasons(summary) == {OTHER: "missing_bundle"}
    assert row["cascade_tags_written"] == [] or row["cascade_tags_written"] == [chain.version], row
    tags = registry_tags(chain.registry, repo)
    assert tags is not None and chain.version in tags
    assert not tags & {"0.2", "0", "latest"}, f"the cascade ran for a partial version: {tags}"
    assert "9.9.9" not in tags
    assert "9.9.9" in result.stderr, "no warning names the unplanned bundle"


def _flip_bundle(b: Path, chain: Chain) -> None:
    path = b / f"bundle-{chain.version}-{chain.slug}.tar.xz"
    data = bytearray(path.read_bytes())
    data[len(data) // 2] ^= 0xFF
    path.write_bytes(bytes(data))


def _record_edit(edit):
    def apply(b: Path, chain: Chain) -> None:
        path = b / f"bundle-{chain.version}-{chain.slug}-build.json"
        record = json.loads(path.read_text())
        edit(record, chain)
        path.write_text(json.dumps(record))

    return apply


def _delete_record(b: Path, chain: Chain) -> None:
    (b / f"bundle-{chain.version}-{chain.slug}-build.json").unlink()


def _extra_field(b: Path, chain: Chain) -> None:
    path = b / f"bundle-{chain.version}-{chain.slug}-build.json"
    record = json.loads(path.read_text())
    record["extra"] = "field"
    path.write_text(json.dumps(record))


@pytest.mark.parametrize(
    ("fault", "reason"),
    [
        pytest.param(_flip_bundle, "build_record_mismatch", id="bundle-byte-flipped"),
        pytest.param(_delete_record, "build_record_missing", id="build-json-deleted"),
        pytest.param(
            _record_edit(lambda r, c: r.update(platform=OTHER if c.platform != OTHER else "linux/amd64")),
            "build_record_mismatch",
            id="build-json-of-another-platform",
        ),
        pytest.param(_extra_field, "build_record_missing", id="build-json-with-an-extra-field"),
        pytest.param(
            _record_edit(lambda r, c: r.update(rustc="x\u0007")), "build_record_mismatch", id="rustc-with-a-control-byte"
        ),
        pytest.param(
            _record_edit(lambda r, c: r.update(kind="command")), "build_record_mismatch", id="kind-of-another-build"
        ),
    ],
)
def test_push_refuses_a_bundle_whose_build_record_is_faulty(
    chain: Chain, tmp_path: Path, fault, reason: str
) -> None:
    """C6: each build-record fault reds the platform with its reason, withholds V and publishes nothing."""
    bundles = chain.copy_bundles(tmp_path / "bundles")
    fault(bundles, chain)

    result, summary, _, repo = _push_copy(chain, tmp_path)

    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {chain.platform: reason}, summary
    assert registry_tags(chain.registry, repo) is None, "a faulty bundle was published"


# ---------------------------------------------------------------------------
# C6 annotations
# ---------------------------------------------------------------------------


def test_the_pushed_index_carries_the_build_kind_and_the_cargo_keys(chain: Chain, pushed: dict) -> None:
    """C6 annotations: `sh.ocx.mirror.build.kind` and every `sh.ocx.mirror.cargo.*` key, with their values."""
    annotations = index_annotations(chain.registry, repo_of(chain.spec), VERSION)

    record = json.loads((chain.bundles / f"bundle-{chain.version}-{chain.slug}-build.json").read_text())
    assert annotations["sh.ocx.mirror.build.kind"] == "cargo"
    assert annotations["sh.ocx.mirror.cargo.crate"] == CRATE
    assert annotations["sh.ocx.mirror.cargo.version"] == VERSION
    assert annotations["sh.ocx.mirror.cargo.cksum"] == f"sha256:{chain.server.crate(CRATE, VERSION).cksum}"
    assert annotations["sh.ocx.mirror.cargo.features"] == ""
    assert annotations["sh.ocx.mirror.cargo.no-default-features"] == "false"
    assert annotations["sh.ocx.mirror.cargo.channel"] == "stable"
    assert annotations["sh.ocx.mirror.cargo.rustc"] == record["rustc"]
    assert annotations["sh.ocx.mirror.rev"], annotations


def test_the_annotations_follow_the_spec_build_options(chain: Chain, host: str, tmp_path: Path) -> None:
    """C6 annotations: `cargo.no_default_features: true` and a pinned channel read back from a second build."""
    repo = f"m_{uuid4().hex[:8]}_opts"
    spec = chain.spec_for(repo, cargo="cargo:\n  no_default_features: true\n  channel: stable\n")
    m = chain.runner()
    plan, sha = make_plan(m, spec, tmp_path / "plan.json")
    version = json.loads(plan.read_text())["versions"][0]["version"]
    bundles = tmp_path / "bundles"
    prepare(m, spec, plan, version, tmp_path / "w", host, bundles=bundles)
    write_junit(tmp_path / "junit", version, host)

    result, _ = push(
        m, spec, bundles, tmp_path / "junit", tmp_path / "s.json", "--plan", str(plan), "--plan-sha256", sha
    )

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    annotations = index_annotations(chain.registry, repo, version)
    assert annotations["sh.ocx.mirror.build.kind"] == "cargo"
    assert annotations["sh.ocx.mirror.cargo.no-default-features"] == "true"
    assert annotations["sh.ocx.mirror.cargo.channel"] == "stable"


# ---------------------------------------------------------------------------
# C5 / S11: operator source replacement beats a crate-shipped cargo config
# ---------------------------------------------------------------------------


def test_the_operators_source_replacement_survives_a_crate_shipped_cargo_config(chain: Chain, tmp_path: Path) -> None:
    """C5 / S11: `fixture-redirect` ships `.cargo/config.toml` replacing crates-io with a dead registry.

    The build still succeeds with its dependency from the operator's `$CARGO_HOME` replacement (a fresh
    home, so cargo must download it: the local index sees the request), and the skipped config is named
    in a warning.
    """
    m = chain.runner()
    m.env.update(chain.server.cargo_home(tmp_path / "fresh-cargo-home"))
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_redirect", crate="fixture-redirect", min_version=None)
    plan, _ = make_plan(m, spec, tmp_path / "plan.json")
    version = json.loads(plan.read_text())["versions"][0]["version"]
    before = len(chain.server.requests)

    result = prepare(m, spec, plan, version, tmp_path / "w", chain.platform, bundles=tmp_path / "bundles", check=False)

    assert result.returncode == 0, result.stderr
    assert "fixture-redirect 0.1.0: left '.cargo' out of the build tree" in result.stderr, (
        f"no warning names the skipped crate config:\n{result.stderr}"
    )
    assert any("/dl/fixture-dep/" in r for r in chain.server.requests[before:]), "the dependency did not come from the operator's index"
    assert (tmp_path / "bundles" / f"bundle-{version}-{chain.slug}.tar.xz").exists()


# ---------------------------------------------------------------------------
# C5 / C6 / S23, rule 8, rule 9: SBOMs (key-mode signing needs `cosign`)
# ---------------------------------------------------------------------------

CYCLONEDX = "cyclonedx"
SBOM_FIXTURES = Path(__file__).resolve().parent.parent / "fixtures" / "sbom"


def sign_block(key: Key) -> str:
    return f"sign:\n  key:\n    ref: file://{key.private}\n    passphrase: env://MIRROR_KEY_PASSPHRASE\n"


@dataclass
class SbomWorld:
    """A signing-capable runner on the session's zot registry, and a chain built from a spec with `sbom: {}`."""

    chain: Chain
    key: Key
    ocx: Path

    def spec(self, repo: str, *, sbom: str = "sbom: {}\n", extra: str = "", platforms: tuple[str, ...] | None = None) -> Path:
        return self.chain.spec_for(repo, platforms=platforms, build=sign_block(self.key) + sbom + extra)


@pytest.fixture(scope="module")
def sbom_world(
    tmp_path_factory: pytest.TempPathFactory, mirror_binary: Path, ocx_binary: Path, zot_registry: str, host: str
) -> SbomWorld:
    if not have_openssl():
        pytest.skip("`openssl` is not on PATH: the cargo index needs a throwaway CA")
    if not (os.environ.get("OCX_TEST_COSIGN") or shutil.which("cosign")):
        pytest.skip("`cosign` is not on PATH and OCX_TEST_COSIGN is unset: key-mode signing needs it")
    if shutil.which("cargo-cyclonedx") is None:
        # CI installs it with the `test` group; a missing tool there is a broken lane, not a skip.
        if os.environ.get("CI"):
            pytest.fail("`cargo-cyclonedx` is not on PATH: the `test` group of ocx.toml pins it")
        pytest.skip("`cargo-cyclonedx` is not on PATH")
    root = tmp_path_factory.mktemp("cargo-sbom")
    server = CargoIndexServer(root / "index")
    try:
        key = make_key(root / "keys")
        m = new_runner(mirror_binary, zot_registry, server, root)
        m.env.update(OCX_HOME=str(root / "ocx-home"), OCX_NO_PROJECT="1", MIRROR_KEY_PASSPHRASE=key.password)
        yield SbomWorld(build_chain(root, m, server, zot_registry, host, build=sign_block(key) + "sbom: {}\n"), key, ocx_binary)
    finally:
        server.close()


def run_push(
    world: SbomWorld, spec: Path, plan: Path, bundles: Path, tmp_path: Path, *platforms: str, extra: tuple[str, ...] = ()
) -> tuple[subprocess.CompletedProcess[str], dict]:
    """`push` of `bundles` against `plan`, with a green JUnit for each of `platforms`."""
    chain = world.chain
    junit = tmp_path / "junit"
    for p in platforms or (chain.platform,):
        write_junit(junit, chain.version, p)
    return push(
        chain.runner(), spec, bundles, junit, tmp_path / "run-summary.json",
        "--plan", str(plan), "--plan-sha256", hashlib.sha256(plan.read_bytes()).hexdigest(), *extra,
    )  # fmt: skip


def attested_document(world: SbomWorld, repo: str, platform: str, tmp_path: Path) -> dict | None:
    """The CycloneDX document attested on `platform` of `repo:<version>`, or None when nothing is attested."""
    out = tmp_path / f"read-{_slug(platform)}.json"
    result = subprocess.run(
        [str(world.ocx), "--format", "json", "package", "sbom", "--no-verify", "-p", platform,
         "--type", CYCLONEDX, "-o", str(out), f"{world.chain.registry}/{repo}:{world.chain.version}"],
        capture_output=True, text=True, env=world.chain.mirror.env, check=False,
    )  # fmt: skip
    if result.returncode == 79:
        return None
    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    return json.loads(out.read_text())


def path_with_only_rustup(directory: Path) -> str:
    """A `PATH` holding `rustup` and nothing else: no `cargo-cyclonedx`."""
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "rustup").symlink_to(shutil.which("rustup"))
    return str(directory)


def test_prepare_with_sbom_and_no_cargo_cyclonedx_on_path_exits_78_before_any_child(
    sbom_world: SbomWorld, tmp_path: Path
) -> None:
    """C5 / S23: a cargo spec with `sbom:` and a `PATH` without `cargo-cyclonedx` -> 78, never a minimal SBOM."""
    world = sbom_world
    m = world.chain.runner()
    m.env["PATH"] = path_with_only_rustup(tmp_path / "bin")

    result = prepare(m, world.chain.spec, world.chain.plan, world.chain.version, tmp_path / "w", world.chain.platform,
                     bundles=tmp_path / "bundles", check=False)  # fmt: skip

    assert result.returncode == 78, result.stderr
    assert "cargo-cyclonedx" in result.stderr, result.stderr
    assert not (tmp_path / "w" / world.chain.version / world.chain.slug / "content").exists(), "cargo install ran"
    assert not (tmp_path / "bundles").exists() or not any((tmp_path / "bundles").iterdir())


def test_a_cargo_sbom_is_attested_and_lists_the_one_dependency(sbom_world: SbomWorld, tmp_path: Path) -> None:
    """C6 / S23 green: `sbom: {}` -> four files per task; the attested CycloneDX lists the fixture's dependency."""
    chain = sbom_world.chain
    v, s = chain.version, chain.slug
    assert sorted(p.name for p in chain.bundles.iterdir()) == [
        f"bundle-{v}-{s}-build.json",
        f"bundle-{v}-{s}-metadata.json",
        f"bundle-{v}-{s}.cdx.json",
        f"bundle-{v}-{s}.tar.xz",
    ]
    record = json.loads((chain.bundles / f"bundle-{v}-{s}-build.json").read_text())
    assert record["sbom_sha256"] == hashlib.sha256((chain.bundles / f"bundle-{v}-{s}.cdx.json").read_bytes()).hexdigest()
    repo = f"m_{uuid4().hex[:8]}_sbom"

    result, summary = run_push(sbom_world, sbom_world.spec(repo), chain.plan, chain.bundles, tmp_path)

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    document = attested_document(sbom_world, repo, chain.platform, tmp_path)
    assert document is not None, "nothing is attested"
    assert document["bomFormat"] == "CycloneDX"
    assert "fixture-dep" in {c["name"] for c in document.get("components", [])}, document.get("components")


def test_a_cargo_sbom_changed_after_prepare_reads_build_record_mismatch_and_does_not_cascade(
    sbom_world: SbomWorld, tmp_path: Path
) -> None:
    """C6 / S23 red: a byte flipped in `.cdx.json` after prepare -> `build_record_mismatch`, nothing published."""
    chain = sbom_world.chain
    bundles = chain.copy_bundles(tmp_path / "bundles")
    cdx = bundles / f"bundle-{chain.version}-{chain.slug}.cdx.json"
    data = bytearray(cdx.read_bytes())
    data[len(data) // 2] ^= 0x01
    cdx.write_bytes(bytes(data))
    repo = f"m_{uuid4().hex[:8]}_sbomflip"

    result, summary = run_push(sbom_world, sbom_world.spec(repo), chain.plan, bundles, tmp_path)

    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {chain.platform: "build_record_mismatch"}, summary
    assert registry_tags(chain.registry, repo) is None, "a version with a flipped SBOM was published"


def _sbom_command() -> str:
    return f'sbom:\n  command: ["sh", {json.dumps(str(SBOM_FIXTURES / "command_probe.sh"))}]\n'


def test_a_command_sbom_with_one_leg_red_attests_the_green_platform_and_marks_the_red_missing_bundle(
    sbom_world: SbomWorld, chain: Chain, host: str, tmp_path: Path
) -> None:
    """C6 / S23: `sbom.command`, two planned platforms, only one built -> the built one is attested, the other `missing_bundle`."""
    repo = f"m_{uuid4().hex[:8]}_sbomcmd"
    spec = sbom_world.spec(repo, sbom=_sbom_command(), platforms=(host, OTHER))
    m = sbom_world.chain.runner()
    plan, _ = make_plan(m, spec, tmp_path / "plan.json")
    assert json.loads(plan.read_text())["versions"][0]["sbom_command"]["timeout_seconds"] > 0
    bundles = chain.copy_bundles(tmp_path / "bundles")  # a build without leg SBOM: the command spec's shape
    sbom_out = tmp_path / "sbom"
    generated = m.run(
        "package", "pipeline", "sbom", "--spec", str(spec), "--plan", str(plan), "--version", chain.version,
        "--bundles-dir", str(bundles), "--out-dir", str(sbom_out), check=False,
    )  # fmt: skip
    assert generated.returncode == 0, generated.stderr

    result, summary = run_push(
        sbom_world, spec, plan, bundles, tmp_path, host, OTHER, extra=("--sbom-dir", str(sbom_out))
    )

    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {OTHER: "missing_bundle"}, summary
    document = attested_document(sbom_world, repo, host, tmp_path)
    assert document is not None, "the green platform's SBOM is not attested"
    assert document["bomFormat"] == "CycloneDX"


def test_push_of_an_sbom_command_plan_whose_sbom_job_never_ran_fails_each_package_and_publishes_nothing(
    sbom_world: SbomWorld, chain: Chain, host: str, tmp_path: Path
) -> None:
    """C6 rule 8: a plan with `sbom_command` and an empty `--sbom-dir` -> `sbom_command_failed` per package, nothing published."""
    repo = f"m_{uuid4().hex[:8]}_nosbomjob"
    spec = sbom_world.spec(repo, sbom=_sbom_command())
    plan, _ = make_plan(sbom_world.chain.runner(), spec, tmp_path / "plan.json")
    assert "sbom_command" in json.loads(plan.read_text())["versions"][0]
    (tmp_path / "empty").mkdir()

    result, summary = run_push(
        sbom_world, spec, plan, chain.copy_bundles(tmp_path / "bundles"), tmp_path, extra=("--sbom-dir", str(tmp_path / "empty"))
    )

    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {host: "sbom_command_failed"}, summary
    assert attested_document(sbom_world, repo, host, tmp_path) is None
    assert not (registry_tags(chain.registry, repo) or set()) & {chain.version, "latest"}, "a version was published"


def test_a_leg_whose_cargo_cyclonedx_comes_only_from_the_build_toolchain_exits_78_unactivated(
    sbom_world: SbomWorld, host: str, tmp_path: Path
) -> None:
    """Rule 9 contract: `build.toolchain` is the renderer's to activate. Prepared without activation (a `PATH`
    without `cargo-cyclonedx`) the leg exits 78, push records `missing_bundle`, and nothing is published.
    """
    repo = f"m_{uuid4().hex[:8]}_rule9"
    toolchain = "build:\n  toolchain:\n    project: ocx.toml\n    groups: [build]\n"
    spec = sbom_world.spec(repo, extra=toolchain)
    m = sbom_world.chain.runner()
    plan, _ = make_plan(m, spec, tmp_path / "plan.json")
    entry = json.loads(plan.read_text())["versions"][0]
    assert entry["build"]["requires"] == ["toolchain"], entry["build"]
    m.env["PATH"] = path_with_only_rustup(tmp_path / "bin")

    prepared = prepare(m, spec, plan, entry["version"], tmp_path / "w", host, bundles=tmp_path / "bundles", check=False)

    assert prepared.returncode == 78, prepared.stderr
    result, summary = run_push(sbom_world, spec, plan, tmp_path / "bundles", tmp_path)
    assert result.returncode == 1, result.stdout
    assert failure_reasons(summary) == {host: "missing_bundle"}, summary
    assert registry_tags(sbom_world.chain.registry, repo) is None


# ---------------------------------------------------------------------------
# Mixed-version contract: what a consumer accepts and refuses in plan.json
# ---------------------------------------------------------------------------


def edited_plan(chain: Chain, tmp_path: Path, edit) -> tuple[Path, str]:
    """A copy of the chain's plan after `edit(plan_dict)`, and its sha256."""
    plan = json.loads(chain.plan.read_text())
    edit(plan)
    path = tmp_path / "plan.json"
    path.write_text(json.dumps(plan))
    return path, hashlib.sha256(path.read_bytes()).hexdigest()


def test_a_v4_plan_of_an_archive_spec_still_prepares(mirror: MirrorRunner, pipeline_spec: Path, tmp_path: Path) -> None:
    """C3: a schema 4 `plan.json` (an archive plan differs from v5 only in `schema_version`) fed to `prepare` succeeds."""
    plan = json.loads(mirror.run("package", "pipeline", "plan", "--spec", str(pipeline_spec), "--format", "json").stdout)
    assert plan["schema_version"] == 5 and "build" not in plan["versions"][0]
    plan["schema_version"] = 4
    path = tmp_path / "plan.json"
    path.write_text(json.dumps(plan))

    result = prepare(mirror, pipeline_spec, path, plan["versions"][0]["version"], tmp_path / "w", check=False)

    assert result.returncode == 0, result.stderr
    assert any((tmp_path / "w").rglob("bundle.tar.xz"))


def test_a_v5_cargo_plan_prepared_without_platform_exits_64(chain: Chain, tmp_path: Path) -> None:
    """C3: the v4 renderer's `prepare` (no `--platform`) over a v5 cargo plan -> 64 naming `versions[].build`."""
    result = prepare(chain.runner(), chain.spec, chain.plan, chain.version, tmp_path / "w", check=False)

    assert result.returncode == 64, result.stderr
    assert "versions[].build" in result.stderr, result.stderr


def test_an_unknown_requires_value_exits_65_in_prepare_and_push_before_any_fetch_or_registry_call(
    chain: Chain, tmp_path: Path
) -> None:
    """C3: `build.requires: ["x"]` is must-understand -> `prepare` and `push` exit 65 before the `.crate` is fetched or the registry is touched."""
    plan, sha = edited_plan(chain, tmp_path, lambda p: p["versions"][0]["build"].update(requires=["x"]))
    m = chain.runner()
    m.env.update(chain.server.cargo_home(tmp_path / "fresh-cargo-home"))
    before = len(chain.server.requests)

    prepared = prepare(m, chain.spec, plan, chain.version, tmp_path / "w", chain.platform, check=False)

    assert prepared.returncode == 65, prepared.stderr
    assert "requires" in prepared.stderr, prepared.stderr
    assert len(chain.server.requests) == before, chain.server.requests[before:]
    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_requires")
    write_junit(tmp_path / "junit", chain.version, chain.platform)
    result, _ = push(
        m, spec, chain.bundles, tmp_path / "junit", tmp_path / "s.json", "--plan", str(plan), "--plan-sha256", sha
    )
    assert result.returncode == 65, result.stderr
    assert registry_tags(chain.registry, repo_of(spec)) is None


def test_requires_toolchain_is_accepted_by_prepare_and_push(chain: Chain, tmp_path: Path) -> None:
    """C3 rule 9: `build.requires: ["toolchain"]` is a value the consumers implement: both accept it and the version is published."""
    plan, sha = edited_plan(chain, tmp_path, lambda p: p["versions"][0]["build"].update(requires=["toolchain"]))
    m = chain.runner()
    bundles = tmp_path / "bundles"

    prepare(m, chain.spec, plan, chain.version, tmp_path / "w", chain.platform, bundles=bundles)

    spec = chain.spec_for(f"m_{uuid4().hex[:8]}_toolchain")
    write_junit(tmp_path / "junit", chain.version, chain.platform)
    result, summary = push(
        m, spec, bundles, tmp_path / "junit", tmp_path / "s.json", "--plan", str(plan), "--plan-sha256", sha
    )
    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}"
    assert summary["versions"][0]["status"] == "published"


# ---------------------------------------------------------------------------
# C6 annotations: `mixed` across legs and runs, with a hand-built second leg
# ---------------------------------------------------------------------------
#
# A second real target is not available here (a foreign `--target` needs a rust-std the runner does
# not carry), so the second leg is the host bundle re-labelled: same tarball and metadata under the
# other platform's slug, and a `build.json` whose `request_sha256` is recomputed for that platform's
# target triple from the plan (the contract in `build/record.rs::cargo_request_digest`). The helper
# proves itself first by reproducing the host's real digest.

TRIPLES = {"linux/amd64": "x86_64-unknown-linux-gnu", "linux/arm64": "aarch64-unknown-linux-gnu", OTHER: "aarch64-apple-darwin"}


def cargo_request_sha256(plan: dict, platform: str) -> str:
    entry = plan["versions"][0]
    cargo = entry["cargo"]
    digest = next(a for a in entry["assets"] if a["platform"] == platform)["digest"]
    request = {
        "kind": "cargo",
        "crate": cargo["crate"],
        "version": cargo["version"],
        "digest": digest,
        "channel": cargo["channel"],
        "features": sorted(cargo["features"]),
        "no_default_features": cargo["no_default_features"],
        "bins": sorted(cargo["bins"]),
        "target": TRIPLES[platform],
        "toolchain": None,
    }
    return hashlib.sha256(json.dumps(request, separators=(",", ":")).encode()).hexdigest()


def hand_build_leg(chain: Chain, plan_path: Path, dest: Path, platform: str, *, rustc: str | None = None) -> None:
    """Put the host bundle into `dest` under `platform`'s slug, with a `build.json` that verifies against `plan_path`."""
    plan = json.loads(plan_path.read_text())
    version, host_slug, slug = chain.version, chain.slug, _slug(platform)
    source = json.loads((chain.bundles / f"bundle-{version}-{host_slug}-build.json").read_text())
    assert cargo_request_sha256(json.loads(chain.plan.read_text()), chain.platform) == source["request_sha256"], (
        "the request digest helper no longer reproduces the mirror's own"
    )
    dest.mkdir(parents=True, exist_ok=True)
    for suffix in (".tar.xz", "-metadata.json"):
        shutil.copy(chain.bundles / f"bundle-{version}-{host_slug}{suffix}", dest / f"bundle-{version}-{slug}{suffix}")
    record = dict(source, platform=platform, request_sha256=cargo_request_sha256(plan, platform))
    record["rustc"] = rustc or source["rustc"]
    (dest / f"bundle-{version}-{slug}-build.json").write_text(json.dumps(record))


def test_two_legs_reporting_different_rustc_lines_publish_cargo_rustc_mixed(
    chain: Chain, host: str, tmp_path: Path
) -> None:
    """C6 annotations: legs whose `build.json` carry different `rustc` lines -> `cargo.rustc = mixed`; agreeing keys keep their value."""
    repo = f"m_{uuid4().hex[:8]}_mixedrustc"
    spec = chain.spec_for(repo, platforms=(host, OTHER))
    plan, sha = make_plan(chain.runner(), spec, tmp_path / "plan.json")
    bundles = chain.copy_bundles(tmp_path / "bundles")
    hand_build_leg(chain, plan, bundles, OTHER, rustc="rustc 0.0.1 (hand-built second leg)")
    for p in (host, OTHER):
        write_junit(tmp_path / "junit", chain.version, p)

    result, summary = push(
        chain.runner(), spec, bundles, tmp_path / "junit", tmp_path / "s.json", "--plan", str(plan), "--plan-sha256", sha
    )

    assert result.returncode == 0, f"{result.stdout}\n{result.stderr}\n{summary}"
    assert set(summary["versions"][0]["platforms_pushed"]) == {host, OTHER}
    annotations = index_annotations(chain.registry, repo, VERSION)
    assert annotations["sh.ocx.mirror.cargo.rustc"] == "mixed", annotations
    assert annotations["sh.ocx.mirror.build.kind"] == "cargo"
    assert annotations["sh.ocx.mirror.cargo.crate"] == CRATE
    assert annotations["sh.ocx.mirror.cargo.no-default-features"] == "false"


def test_a_backfilled_platform_built_with_other_options_turns_the_disagreeing_annotation_mixed(
    chain: Chain, host: str, tmp_path: Path
) -> None:
    """C6 annotations: run 1 pushes the host platform; run 2 backfills `darwin/arm64` built with `no_default_features: true`.

    After run 2 `cargo.no-default-features = mixed` (the design row names `features`; the fixture crate has
    no feature to vary, and `no_default_features` is the same overlay path), matching keys keep their value.
    """
    repo = f"m_{uuid4().hex[:8]}_backfill"
    m = chain.runner()
    spec_a = chain.spec_for(repo, platforms=(host, OTHER))
    plan_a, sha_a = make_plan(m, spec_a, tmp_path / "plan-a.json")
    for p in (host, OTHER):
        write_junit(tmp_path / "junit", chain.version, p)
    first, summary_a = push(
        m, spec_a, chain.copy_bundles(tmp_path / "bundles-a"), tmp_path / "junit", tmp_path / "a.json",
        "--plan", str(plan_a), "--plan-sha256", sha_a,
    )  # fmt: skip
    assert summary_a["versions"][0]["platforms_pushed"] == [host], (first.stderr, summary_a)
    assert index_annotations(chain.registry, repo, VERSION)["sh.ocx.mirror.cargo.no-default-features"] == "false"

    spec_b = chain.spec_for(repo, platforms=(host, OTHER), cargo="cargo:\n  no_default_features: true\n")
    plan_b, sha_b = make_plan(m, spec_b, tmp_path / "plan-b.json")
    hand_build_leg(chain, plan_b, tmp_path / "bundles-b", OTHER)
    second, summary_b = push(
        m, spec_b, tmp_path / "bundles-b", tmp_path / "junit", tmp_path / "b.json",
        "--plan", str(plan_b), "--plan-sha256", sha_b,
    )  # fmt: skip

    assert OTHER in summary_b["versions"][0]["platforms_pushed"], (second.stderr, summary_b)
    annotations = index_annotations(chain.registry, repo, VERSION)
    assert annotations["sh.ocx.mirror.cargo.no-default-features"] == "mixed", annotations
    assert annotations["sh.ocx.mirror.cargo.crate"] == CRATE
    assert annotations["sh.ocx.mirror.cargo.channel"] == "stable"
    assert annotations["sh.ocx.mirror.build.kind"] == "cargo"
