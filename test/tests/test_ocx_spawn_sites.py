"""The `pipeline` legs that parse what a spawned `ocx` prints or exits with.

Each test here drives one such leg end to end through the real `ocx` binary
(`OCX_COMMAND`), so a change in `ocx`'s output or exit codes reds at ocx's
`task satellite:contract` instead of at a mirror's next live run. The
`ocx_contract_site` marker names the spawn site a test pins; the ocx side
counts distinct passed ids and reds below its floor, and a skip counts as red.
The remaining sites live beside their legs: `create` in
`test_mirror_pipeline.py`, `push` in `test_mirror_e2e.py`, `lock_derive` in
`test_mirror_pypi.py`, `sign` in `test_signing.py`.
"""
from __future__ import annotations

import hashlib
import importlib
import json
import subprocess
import sys
import threading
import uuid
from collections.abc import Iterator
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest
from src.helpers import PROJECT_ROOT, fetch_manifest, push_stub_ocx_package
from src.mirror_runner import MirrorRunner
from src.registry_spec import SourceSpec, write_registry_spec
from src.runner import current_platform
from src.signed_index import (  # noqa: F401  (fixtures)
    CATALOG,
    SIGNATURE,
    SignedUpstream,
    give_mirror_the_password,
    make_key,
    mirror_sign_block,
    signed_upstream,
    upstream_keys,
    upstream_world,
)
from test_mirror_pypi import (
    FIXTURE_WHEEL,
    _canned_pylock,
    _project_json,
    _run_mirror,
    _start_fake_pypi,
    _write_spec,
    _write_uv_stub,
)

OCX_TESTS_DIR = PROJECT_ROOT / "external" / "ocx" / "test" / "tests"


def _digest(registry: str, repository: str, tag: str) -> str:
    return fetch_manifest(registry, repository, tag)[0]


def _push_versions(ocx_binary: Path, registry: str, repository: str, work: Path) -> None:
    """Two plain version tags, no rolling aliases: the state a push that died
    before its cascade leaves behind."""
    for version in ("1.0.0", "1.1.0"):
        push_stub_ocx_package(
            ocx_binary, registry, f"{repository}:{version}", work / version, content=version.encode()
        )


@pytest.fixture()
def isolated_ocx_home(mirror: MirrorRunner, tmp_path: Path) -> Path:
    home = tmp_path / "ocx-home"
    home.mkdir()
    mirror.env["OCX_HOME"] = str(home)
    return home


# ---------------------------------------------------------------------------
# cascade: `ocx package cascade repair`'s exit 65 is an audit result, not a failure
# ---------------------------------------------------------------------------


@pytest.mark.ocx_contract_site("cascade")
def test_pipeline_cascade_reports_then_repairs_the_aliases_a_partial_push_left(
    mirror: MirrorRunner,
    ocx_binary: Path,
    registry: str,
    unique_mirror_repo: str,
    pipeline_spec: Path,
    isolated_ocx_home: Path,
    tmp_path: Path,
) -> None:
    _push_versions(ocx_binary, registry, unique_mirror_repo, tmp_path / "push")

    audit = mirror.run("package", "pipeline", "cascade", "--spec", str(pipeline_spec), "--dry-run", check=False)
    assert audit.returncode == 65, (
        f"a non-empty repair plan is the audit exit 65, got {audit.returncode}\nstderr: {audit.stderr}"
    )

    mirror.run("package", "pipeline", "cascade", "--spec", str(pipeline_spec))

    newest = _digest(registry, unique_mirror_repo, "1.1.0")
    assert _digest(registry, unique_mirror_repo, "latest") == newest
    assert _digest(registry, unique_mirror_repo, "1") == newest
    assert _digest(registry, unique_mirror_repo, "1.0") == _digest(registry, unique_mirror_repo, "1.0.0")

    healed = mirror.run("package", "pipeline", "cascade", "--spec", str(pipeline_spec), "--dry-run", check=False)
    assert healed.returncode == 0, f"a repaired cascade audits clean: {healed.stderr}"


# ---------------------------------------------------------------------------
# describe: `ocx package description push` publishes the catalog page
# ---------------------------------------------------------------------------


@pytest.mark.ocx_contract_site("describe")
def test_pipeline_describe_publishes_the_catalog_description(
    mirror: MirrorRunner,
    ocx_binary: Path,
    registry: str,
    unique_mirror_repo: str,
    pipeline_spec: Path,
    isolated_ocx_home: Path,
    tmp_path: Path,
) -> None:
    _push_versions(ocx_binary, registry, unique_mirror_repo, tmp_path / "push")
    (pipeline_spec.parent / "CATALOG.md").write_text(
        "---\ntitle: shfmt\ndescription: A shell formatter\nkeywords: [shell]\n---\n\n# shfmt\n"
    )

    mirror.run("package", "pipeline", "describe", "--spec", str(pipeline_spec))

    # The reserved tag is the registry's witness that the description landed.
    assert _digest(registry, unique_mirror_repo, "__ocx.desc")


# ---------------------------------------------------------------------------
# announce: `ocx package announce --format json` is read back as a report
# ---------------------------------------------------------------------------


@pytest.fixture()
def fake_forge() -> Iterator[object]:
    """ocx's own fake GitHub forge, loaded from the pinned `external/ocx` tree.

    One implementation of the forge surface `ocx package announce` speaks, so
    the mirror does not carry a second copy to keep in step. The module
    imports two siblings by bare name, hence the temporary `sys.path` entry.
    """
    sys.path.insert(0, str(OCX_TESTS_DIR))
    try:
        server = importlib.import_module("fake_forge").FakeForge()
    finally:
        sys.path.remove(str(OCX_TESTS_DIR))
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield server
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


@pytest.mark.ocx_contract_site("announce")
def test_pipeline_announce_curates_the_registry_tags_into_the_index(
    mirror: MirrorRunner,
    ocx_binary: Path,
    registry: str,
    unique_mirror_repo: str,
    pipeline_spec: Path,
    isolated_ocx_home: Path,
    fake_forge,
    tmp_path: Path,
) -> None:
    package = _announce_setup(
        mirror, ocx_binary, registry, unique_mirror_repo, pipeline_spec, isolated_ocx_home, fake_forge, tmp_path
    )

    mirror.run("package", "pipeline", "announce", "--spec", str(pipeline_spec))

    branch = f"indexbot-announce-{package.replace('/', '-')}"
    raw = fake_forge.read_file("forkuser", "index", f"p/{package}.json", branch=branch)
    assert raw is not None, "the announce must commit the rebuilt root to the fork branch"
    assert {"1.0.0", "1.1.0"} <= set(json.loads(raw)["tags"]), raw


def _announce_setup(
    mirror: MirrorRunner,
    ocx_binary: Path,
    registry: str,
    unique_mirror_repo: str,
    pipeline_spec: Path,
    isolated_ocx_home: Path,
    fake_forge,
    tmp_path: Path,
) -> str:
    """Seed a registry with two tags, an `announce:` block and a fake forge; returns the index package."""
    # `__OCX_TESTING_FORGE_BASE_URL` is read only by an `ocx` built with the
    # `__testing` feature, whose `ocx version` reports the placeholder `test`
    # channel; any other build would announce to the real api.github.com.
    version = subprocess.run(
        [str(ocx_binary), "--format", "json", "version"], check=False, capture_output=True, text=True
    )
    channel = json.loads(version.stdout).get("channel") if version.returncode == 0 else None
    if channel != "test":
        pytest.skip(
            f"{ocx_binary} is not an ocx `__testing` build (`ocx version` channel: {channel!r}), "
            "so it ignores the fake-forge seam"
        )
    _push_versions(ocx_binary, registry, unique_mirror_repo, tmp_path / "push")
    package = f"acme/{unique_mirror_repo}"
    pipeline_spec.write_text(
        pipeline_spec.read_text()
        + f"announce:\n  package: {package}\n  fork: forkuser/index\n  index_repo: ocx-sh/index\n"
    )
    fake_forge.seed_root(
        "ocx-sh",
        "index",
        f"p/{package}.json",
        {"name": f"{registry}/{package}", "repository": f"oci://{registry}/{unique_mirror_repo}", "tags": {}},
    )
    # The registry is a loopback address: ocx refuses it as an SSRF target
    # unless the config names it, the one escape hatch it has.
    (isolated_ocx_home / "config.toml").write_text(
        f'[registries."{registry}"]\ntrusted_hosts = ["{registry.split(":", 1)[0]}"]\n'
    )
    mirror.env.update(
        {
            "OCX_DEFAULT_REGISTRY": registry,
            "OCX_ANNOUNCE_TOKEN": "announce-test-token",
            "__OCX_TESTING_FORGE_BASE_URL": fake_forge.base_url,
        }
    )
    return package


@pytest.mark.ocx_contract_site("announce_dry_run")
def test_pipeline_announce_dry_run_reports_the_curated_set_and_pushes_nothing(
    mirror: MirrorRunner,
    ocx_binary: Path,
    registry: str,
    unique_mirror_repo: str,
    pipeline_spec: Path,
    isolated_ocx_home: Path,
    fake_forge,
    tmp_path: Path,
) -> None:
    package = _announce_setup(
        mirror, ocx_binary, registry, unique_mirror_repo, pipeline_spec, isolated_ocx_home, fake_forge, tmp_path
    )

    result = mirror.run("package", "pipeline", "announce", "--spec", str(pipeline_spec), "--dry-run")

    # `--output` is the flag ocx 0.7 takes for a local write; the report it prints
    # lists the file set a real run would commit, which the mirror's log counts.
    log = result.stdout + result.stderr
    assert "[announce:dry-run]" in log and "nothing was pushed" in log, log
    assert "would report updated and commit" in log, f"the dry run must read the report's written paths: {log}"
    branch = f"indexbot-announce-{package.replace('/', '-')}"
    assert fake_forge.read_file("forkuser", "index", f"p/{package}.json", branch=branch) is None, (
        "a dry run must not commit to the fork"
    )


# ---------------------------------------------------------------------------
# inspect: `ocx package inspect` lists the interpreter's platform leaves
# ---------------------------------------------------------------------------


@pytest.mark.ocx_contract_site("inspect")
@pytest.mark.requires_posix_shell
def test_pipeline_prepare_pins_the_interpreter_leaf_ocx_inspect_lists(
    mirror_binary: Path,
    ocx_binary: Path,
    registry: str,
    tmp_path: Path,
) -> None:
    """`prepare` reads the interpreter's candidates from `ocx --format json package inspect`.

    No `OCX_BINARY_PIN` stub: the inspect is a real one against the registry,
    so a change in the report's shape or schema version reds here. The composed
    env must depend on the platform leaf manifest the registry holds.
    """
    unique = uuid.uuid4().hex[:8]
    interpreter_ref = f"python/cpython-inspect-{unique}:3.13.1"
    push_stub_ocx_package(ocx_binary, registry, interpreter_ref, tmp_path / "push-setup", platform=current_platform())
    _, index_body = fetch_manifest(registry, f"python/cpython-inspect-{unique}", "3.13.1")
    leaf_digest = json.loads(index_body)["manifests"][0]["digest"]

    package = "console-pkg"
    wheel_filename = "console_pkg-1.0.0-py3-none-any.whl"
    wheel_bytes = FIXTURE_WHEEL.read_bytes()
    index, server = _start_fake_pypi(
        projects={package: _project_json({"1.0.0": [{"filename": wheel_filename, "yanked": False}]})},
        wheels={wheel_filename: wheel_bytes},
    )
    try:
        uv = _write_uv_stub(
            tmp_path,
            "uv-ok.sh",
            _canned_pylock(
                package,
                "1.0.0",
                wheel_filename,
                f"{index}/wheels/{wheel_filename}",
                hashlib.sha256(wheel_bytes).hexdigest(),
            ),
            0,
        )
        spec_path = _write_spec(
            tmp_path,
            registry=registry,
            repository=f"pypi-inspect-{unique}",
            package=package,
            index=index,
            interpreter_package=f"{registry}/{interpreter_ref}",
        )
        env = {
            "OCX_INSECURE_REGISTRIES": registry,
            "OCX_BINARY_PIN": str(ocx_binary.resolve()),
            "OCX_HOME": str(tmp_path / "ocx-home"),
            "OCX_MIRROR_UV": str(uv),
        }
        plan = _run_mirror(
            mirror_binary,
            ["package", "pipeline", "plan", "--spec", str(spec_path), "--locks-dir", str(tmp_path / "locks"), "--format", "json"],
            env,
        )
        assert plan.returncode == 0, f"plan failed: {plan.stderr}"
        tag = json.loads(plan.stdout)["versions"][0]["version"]
        (tmp_path / "plan.json").write_text(plan.stdout)

        work_dir = tmp_path / "work"
        prepare = _run_mirror(
            mirror_binary,
            [
                "package", "pipeline", "prepare",
                "--spec", str(spec_path),
                "--version", tag,
                "--plan", str(tmp_path / "plan.json"),
                "--work-dir", str(work_dir),
            ],
            env,
        )
    finally:
        server.shutdown()

    assert prepare.returncode == 0, f"prepare failed: {prepare.stderr}"
    manifest = json.loads((work_dir / tag / "env-manifest.json").read_text())
    metadata_path = (work_dir / tag / manifest["envs"][0]["metadata_path"]).resolve()
    assert leaf_digest in metadata_path.read_text(), (
        f"the env must pin the platform leaf {leaf_digest} that inspect listed"
    )


# ---------------------------------------------------------------------------
# index_sign: `ocx index sign --expires-in` signs the mirror's served index
# ---------------------------------------------------------------------------


@pytest.mark.ocx_contract_site("index_sign")
def test_registry_sync_signs_its_index_for_the_expiry_the_spec_names(
    mirror_binary: Path,
    registry: str,
    mirror_registry: str,
    signed_upstream: SignedUpstream,  # noqa: F811
    tmp_path: Path,
) -> None:
    work = tmp_path / "run"
    work.mkdir()
    runner = MirrorRunner(mirror_binary, registry, work)
    runner.env["XDG_CACHE_HOME"] = str(tmp_path / "cache")
    give_mirror_the_password(runner, signed_upstream.keys.mirror)
    output = tmp_path / "public"
    spec = tmp_path / "registry.yml"
    write_registry_spec(
        spec,
        target_registry=mirror_registry,
        target_repository="index-sign",
        output=output,
        on_error="fail_fast",
        rewrite_pointers=False,
        sources=[
            SourceSpec(
                registry=signed_upstream.registry,
                index=signed_upstream.url,
                as_name="upstream",
                trusted_hosts=["127.0.0.1", "localhost"],
            )
        ],
        index_sign=mirror_sign_block(signed_upstream.keys.mirror),
        index_expires_in_days=7,
    )

    result = runner.run("registry", "sync", str(spec), check=False)

    assert result.returncode == 0, f"stdout: {result.stdout}\nstderr: {result.stderr}"
    served = output / "upstream"
    assert (served / SIGNATURE).is_file(), "ocx index sign must leave its detached signature"
    expires_at = datetime.fromisoformat(json.loads((served / CATALOG).read_text())["expires_at"])
    ahead = expires_at - datetime.now(UTC)
    assert timedelta(days=6) < ahead < timedelta(days=7, hours=1), f"`index_expires_in_days: 7` stamped {expires_at}"


# ---------------------------------------------------------------------------
# sbom: `ocx package pull` backfills the content `pipeline sbom --pull-only` reads
# ---------------------------------------------------------------------------


@pytest.mark.ocx_contract_site("sbom")
def test_pipeline_sbom_pull_only_fills_the_content_dir_from_the_pull_report(
    mirror: MirrorRunner,
    ocx_binary: Path,
    registry: str,
    unique_mirror_repo: str,
    pipeline_spec: Path,
    isolated_ocx_home: Path,
    tmp_path: Path,
) -> None:
    platform = current_platform()
    # `pull-only` runs no command and signs nothing, but a spec that names `sbom:` loads only with both.
    key = make_key(tmp_path / "keys")
    pipeline_spec.write_text(
        pipeline_spec.read_text()
        + 'sbom:\n  command: ["sh", "-c", "true"]\n'
        + f"sign:\n  key:\n    ref: file://{key.private}\n    passphrase: env://MIRROR_KEY_PASSPHRASE\n"
    )
    push_stub_ocx_package(
        ocx_binary,
        registry,
        f"{unique_mirror_repo}:1.0.0",
        tmp_path / "push",
        content=b"sbom-pull-content",
        platform=platform,
    )
    content_dir = tmp_path / "content"

    result = mirror.run(
        "package", "pipeline", "sbom", "--spec", str(pipeline_spec),
        "--pull-only", "--tags", "1.0.0", "--content-dir", str(content_dir),
    )

    assert "1 package(s) pulled, 0 failed" in result.stdout, result.stdout
    pulled = [path for path in content_dir.rglob("marker") if path.is_file()]
    assert [path.read_bytes() for path in pulled] == [b"sbom-pull-content"], pulled
