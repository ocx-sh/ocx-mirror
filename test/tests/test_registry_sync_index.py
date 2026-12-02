"""Acceptance scenarios for what `ocx-mirror registry sync` serves as a source's index.

Covers the upstream index check, the served-index rule, verbatim mode, the named break, the
downgrade guard and the rollback bound against a key-signed upstream index (`src.signed_index`).
Plan: `plan_signing_dogfood_mirror.md` in the ocx repository (S-009, S-010, S-013, S-014; V-14,
V-15, V-25, V-27 to V-31; C-104 to C-112, D-14).

Every assertion is on observable state: the served tree's bytes, the process exit code, the JSON
report and the mark file. Exit codes are asserted under `on_error: fail_fast`, where the process
exits with the source's own code; the aggregating exit 1 of `continue` is asserted where a run
mixes outcomes. Upstream signatures are `ocx index sign --key`, so no Sigstore stack is involved.
"""

from __future__ import annotations

import hashlib
import json
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from src.mirror_runner import MirrorRunner
from src.registry_spec import OnError, SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    CATALOG,
    SIGNATURE,
    IndexServer,
    SignedUpstream,
    give_mirror_the_password,
    high_water_mark_file,
    mirror_sign_block,
    report_of,
    served_equals_upstream,
    served_tree_equals_upstream,
    signed_upstream,
    tree_hash,
    upstream_keys,
    upstream_world,
    verify_package,
)

SOURCE_AS = "upstream"
TARGET_PREFIX = "mirror"
LOOPBACK = ["127.0.0.1", "localhost"]
#: Keys of `registry.yml` that live on the spec, not on a source.
SPEC_KEYS = frozenset(
    {
        "index_sign",
        "unsigned_index",
        "resign",
        "index_expires_in_days",
        "rewrite_pointers",
        "destination",
        "extra",
    }
)

# C-110, as `served_index.rs` spells it (the `registry sync:` prefix is `MirrorError`'s display).
NAMED_BREAK = (
    "registry sync: source '{as_name}' serves a signed index (c/index.json.sigstore.json), and this sync "
    "rewrites it ({reasons}), so the upstream signature cannot cover what the mirror serves. "
    "Add 'index_sign:' to sign the mirror's index, or 'unsigned_index: true' to publish it unsigned."
)
DERIVED_DOWNGRADE = (
    "the served index of '{as_name}' is signed and this run would publish it unsigned; "
    "set 'unsigned_index: true' to do that on purpose"
)
VERBATIM_DOWNGRADE = "the served index of '{as_name}' is signed and the upstream's is not, so a verbatim copy would publish it unsigned"


class Lab:
    """One sync scenario: the signed upstream, a mirror runner, an output tree and a private cache."""

    def __init__(
        self,
        runner: MirrorRunner,
        upstream: SignedUpstream,
        mirror_registry: str,
        tmp: Path,
        cache: Path,
    ) -> None:
        self.runner = runner
        self.upstream = upstream
        self.mirror_registry = mirror_registry
        self.tmp = tmp
        self.output = tmp / "public"
        self.cache_root = cache / "ocx-mirror"
        self.publishers = [upstream.keys.upstream.entry]
        self._specs = 0

    # -- addresses
    @property
    def served(self) -> Path:
        return self.output / SOURCE_AS

    @property
    def mark(self) -> Path:
        return high_water_mark_file(self.cache_root, self.output, SOURCE_AS)

    def served_files(self) -> dict[str, str]:
        """`path -> sha256` of everything served, empty when nothing was written."""
        return tree_hash(self.served) if self.served.exists() else {}

    def mark_bytes(self) -> bytes | None:
        return self.mark.read_bytes() if self.mark.exists() else None

    # -- running
    def source(self, **kwargs: Any) -> SourceSpec:
        kwargs.setdefault("as_name", SOURCE_AS)
        kwargs.setdefault("trusted_hosts", list(LOOPBACK))
        return SourceSpec(
            registry=self.upstream.registry, index=self.upstream.url, **kwargs
        )

    def sync(
        self,
        *,
        on_error: OnError = "fail_fast",
        report: bool = False,
        sources: list[SourceSpec] | None = None,
        flags: tuple[str, ...] = (),
        **options: Any,
    ):
        """`registry sync` over one source (or `sources`); `options` are source keys, spec keys split out by name."""
        source_options = {
            key: value for key, value in options.items() if key not in SPEC_KEYS
        }
        spec_options = {
            key: value for key, value in options.items() if key in SPEC_KEYS
        }
        self._specs += 1
        spec = self.tmp / f"registry-{self._specs}.yml"
        write_registry_spec(
            spec,
            target_registry=self.mirror_registry,
            target_repository=TARGET_PREFIX,
            output=self.output,
            sources=sources if sources is not None else [self.source(**source_options)],
            # `verbatim` refuses `true` at load, and false is the shipped default
            rewrite_pointers=spec_options.pop("rewrite_pointers", False),
            on_error=on_error,
            **spec_options,
        )
        format_flags = ["--format", "json"] if report else []
        return self.runner.run(
            "registry", "sync", str(spec), *format_flags, *flags, check=False
        )

    def mirror_signs(self) -> dict:
        """The `index_sign` block naming the mirror's key, with its password given to the runner."""
        give_mirror_the_password(self.runner, self.upstream.keys.mirror)
        return mirror_sign_block(self.upstream.keys.mirror)

    def served_accepted_by_client(
        self, publishers: list[dict], mode: str = "enforce"
    ) -> int:
        """Exit code of `ocx index sync` pointed at the served tree over HTTP."""
        server = IndexServer(self.served)
        try:
            return self.upstream.client_check(
                index_url=server.base_url, publishers=publishers, mode=mode
            ).returncode
        finally:
            server.stop()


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
    cache = tmp_path / "cache"
    runner = MirrorRunner(mirror_binary, registry, work)
    # the short-circuit record and the rollback mark live under the cache root: keep them per test
    runner.env["XDG_CACHE_HOME"] = str(cache)
    return Lab(runner, signed_upstream, mirror_registry, tmp_path, cache)


def outcome(result) -> str:
    return f"rc={result.returncode}\n--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"


def prune_tag(upstream: SignedUpstream, package: str, tag: str) -> None:
    """The upstream drops `tag` from a package's root, keeps the catalog consistent and signs again."""
    name = upstream.name(package)
    root_path = upstream.dir / "p" / f"{name}.json"
    root = json.loads(root_path.read_text())
    del root["tags"][tag]
    body = json.dumps(root, sort_keys=True, separators=(",", ":")).encode()
    root_path.write_bytes(body)
    catalog = json.loads(upstream.catalog_path.read_text())
    catalog["packages"][name] = f"sha256:{hashlib.sha256(body).hexdigest()}"
    upstream.catalog_path.write_text(
        json.dumps(catalog, sort_keys=True, separators=(",", ":"))
    )
    upstream.resign()


def served_tags(lab: Lab, package: str) -> set[str]:
    return set(
        json.loads(
            (lab.served / "p" / f"{lab.upstream.name(package)}.json").read_text()
        )["tags"]
    )


def source_report(result, as_name: str = SOURCE_AS) -> dict:
    return next(
        source
        for source in report_of(result)["sources"]
        if source["as_name"] == as_name
    )


# ---------------------------------------------------------------------------
# V-14, S-009: what an unfiltered sync of a signed upstream serves
# ---------------------------------------------------------------------------


def test_a_spec_without_the_new_keys_serves_a_derived_unsigned_index_from_a_signed_upstream(
    lab: Lab,
) -> None:
    """V-14 red half, V-24: today's spec shape keeps its derived index and publishes no signature."""
    result = lab.sync()
    assert result.returncode == 0, outcome(result)
    assert (lab.served / CATALOG).read_bytes() != lab.upstream.catalog_path.read_bytes()
    assert not (lab.served / SIGNATURE).exists(), (
        "a derived index is never served beside a signature"
    )


@pytest.mark.skipif(sys.platform == "win32", reason="Unix mode bits")
def test_a_run_leaves_the_mode_of_a_file_it_did_not_write_alone(lab: Lab) -> None:
    """Only files the mirror writes get its modes; an operator's 0640 under `output:` stays 0640."""
    lab.output.mkdir(parents=True, exist_ok=True)
    private = lab.output / "operator-only.txt"
    private.write_text("not the mirror's")
    private.chmod(0o640)
    result = lab.sync()
    assert result.returncode == 0, outcome(result)
    assert private.stat().st_mode & 0o777 == 0o640


def test_verbatim_sync_serves_the_upstream_tree_byte_for_byte_and_a_client_accepts_it(
    lab: Lab,
) -> None:
    """V-14 green half, S-009: catalog, signature and roots are the upstream's; `enforce` accepts the tree."""
    result = lab.sync(index_copy="verbatim", index_publishers=lab.publishers)
    assert result.returncode == 0, outcome(result)
    assert served_tree_equals_upstream(lab.served, lab.upstream.dir) == []
    assert lab.served_accepted_by_client(lab.publishers) == 0, (
        "the served tree must verify under enforce"
    )
    # the copied platform manifest still carries the upstream's signature and SBOM attestation
    name = lab.upstream.name("a")
    digest = lab.upstream.world.packages["a"].platform_digests[("1.0.0", "linux/amd64")]
    for attestation in (False, True):
        verified = verify_package(
            lab.upstream.ocx_binary,
            lab.tmp / "verify-home",
            registry=lab.mirror_registry,
            reference=f"{TARGET_PREFIX}/{name}@{digest}",
            key=lab.upstream.keys.upstream,
            attestation=attestation,
        )
        assert verified.returncode == 0, (
            f"attestation={attestation}\n{outcome(verified)}"
        )


# ---------------------------------------------------------------------------
# V-27: the pruned tag
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("index_copy", "pruned_tag_listed"), [("verbatim", False), (None, True)]
)
def test_a_pruned_upstream_tag_leaves_the_verbatim_root_and_stays_in_the_default_one(
    lab: Lab, index_copy: str | None, pruned_tag_listed: bool
) -> None:
    """V-27 (D-1): both runs share their history; only `index_copy` decides whether the pruned tag survives."""
    options = {"index_publishers": lab.publishers}
    first = lab.sync(**options)
    assert first.returncode == 0, outcome(first)
    assert served_tags(lab, "a") == {"1.0.0", "2.0.0"}
    prune_tag(lab.upstream, "a", "2.0.0")
    second = lab.sync(**options, **({"index_copy": index_copy} if index_copy else {}))
    assert second.returncode == 0, outcome(second)
    assert ("2.0.0" in served_tags(lab, "a")) is pruned_tag_listed
    assert "1.0.0" in served_tags(lab, "a")


# ---------------------------------------------------------------------------
# V-15, S-010: the upstream index check
# ---------------------------------------------------------------------------


def tampered(upstream: SignedUpstream) -> None:
    upstream.tamper_catalog()


def expired(upstream: SignedUpstream) -> None:
    upstream.resign(expires_in_days=0)


def wrong_signer(upstream: SignedUpstream) -> None:
    upstream.resign(key=upstream.keys.other)


@pytest.mark.parametrize(
    ("label", "mutate", "options", "exit_code"),
    [
        ("tampered-enforce", tampered, {"index_signature": "enforce"}, 65),
        ("expired-enforce", expired, {"index_signature": "enforce"}, 81),
        # 65, not 77: ocx's `judge_catalog` calls a catalog signed by an unlisted *key* `Invalid`; the
        # plan's 77 (publisher mismatch) is for keyless signers and is covered in e2e-mirror.
        ("wrong-signer-enforce", wrong_signer, {"index_signature": "enforce"}, 65),
        (
            "absent-enforce",
            lambda upstream: upstream.remove_signature(),
            {"index_signature": "enforce"},
            79,
        ),
        ("tampered-warn-verbatim", tampered, {"index_copy": "verbatim"}, 65),
        ("tampered-warn-mirror-signed", tampered, {"index_sign": True}, 65),
    ],
)
def test_a_refuted_upstream_fails_the_source_with_its_own_code_and_writes_nothing(
    lab: Lab, label: str, mutate, options: dict, exit_code: int
) -> None:
    """V-15 red, D-2a, C-105 row 0: refuted bytes are never republished; the served tree stays empty."""
    options = {**options, "index_publishers": lab.publishers}
    if options.get("index_sign"):
        options["index_sign"] = lab.mirror_signs()
    mutate(lab.upstream)
    result = lab.sync(**options)
    assert result.returncode == exit_code, f"{label}: {outcome(result)}"
    assert lab.served_files() == {}, (
        f"{label}: nothing may be served after a refused source"
    )
    assert not (lab.served / SIGNATURE).exists()


def test_a_verified_upstream_under_enforce_is_synced(lab: Lab) -> None:
    """V-15 green: the same spec as the refusals, against the untouched signed upstream."""
    result = lab.sync(index_signature="enforce", index_publishers=lab.publishers)
    assert result.returncode == 0, outcome(result)
    assert (lab.served / CATALOG).is_file()


def test_a_tampered_catalog_under_warn_with_a_derived_index_warns_and_serves_no_signature(
    lab: Lab,
) -> None:
    """V-15 green, D-2a: a refutation is a warning when the output is derived and unsigned."""
    lab.upstream.tamper_catalog()
    result = lab.sync(report=True, on_error="continue", index_publishers=lab.publishers)
    assert result.returncode == 0, outcome(result)
    assert (lab.served / CATALOG).is_file()
    assert not (lab.served / SIGNATURE).exists()
    assert source_report(result)["upstream_index"] == {
        "refuted": {"code": 65, "slug": "upstream_index_invalid"}
    }


@pytest.mark.parametrize(
    ("signed", "tamper", "expected_upstream"),
    [(True, False, "verified"), (False, False, "unsigned"), (True, True, None)],
    ids=["verified", "unsigned", "refuted"],
)
def test_the_report_names_the_upstream_check_and_the_served_index_per_source(
    lab: Lab, signed: bool, tamper: bool, expected_upstream: str | None
) -> None:
    """V-15, C-111: `upstream_index` and `served_index` per source, a derived index in all three."""
    if not signed:
        lab.upstream.publish(sign=False)
    if tamper:
        lab.upstream.tamper_catalog()
    result = lab.sync(report=True, on_error="continue", index_publishers=lab.publishers)
    assert result.returncode == 0, outcome(result)
    document = source_report(result)
    if expected_upstream is None:
        assert document["upstream_index"] == {
            "refuted": {"code": 65, "slug": "upstream_index_invalid"}
        }
    else:
        assert document["upstream_index"] == expected_upstream
    assert document["served_index"] == "derived_unsigned"


def test_a_verbatim_run_reports_the_verbatim_index(lab: Lab) -> None:
    """C-111: `served_index` is `verbatim` for a verbatim run over a verified upstream."""
    result = lab.sync(
        report=True,
        on_error="continue",
        index_copy="verbatim",
        index_publishers=lab.publishers,
    )
    assert result.returncode == 0, outcome(result)
    document = source_report(result)
    assert (document["upstream_index"], document["served_index"]) == (
        "verified",
        "verbatim",
    )


# ---------------------------------------------------------------------------
# S-009, C-101: load-time refusals (exit 65), `--dry-run` reads the spec and stops
# ---------------------------------------------------------------------------

VERBATIM = {"index_copy": "verbatim"}


def resign_block(lab: Lab) -> dict:
    keys = lab.upstream.keys
    return {"sign": lab.mirror_signs(), "publisher": keys.mirror.entry}


#: label -> options (given the lab) that cannot combine with `index_copy: verbatim`
VERBATIM_CONFLICTS: dict[str, Callable[[Lab], dict]] = {
    "include": lambda lab: {"include": [lab.upstream.name("a")]},
    "exclude": lambda lab: {"exclude": [lab.upstream.name("b")]},
    "tags": lambda lab: {"tags": ["1.*"]},
    "platforms": lambda lab: {"platforms": ["linux/amd64"]},
    "rewrite_pointers": lambda lab: {"rewrite_pointers": True},
    "resign": lambda lab: {
        "resign": resign_block(lab),
        "index_signature": "enforce",
    },
    "unsigned_index": lambda lab: {"unsigned_index": True},
    "index_sign": lambda lab: {"index_sign": lab.mirror_signs()},
    "index_signature_off": lambda lab: {"index_signature": "off"},
}


@pytest.mark.parametrize("conflict", list(VERBATIM_CONFLICTS))
def test_verbatim_with_anything_that_rewrites_or_cannot_check_the_index_is_refused_at_load_with_65(
    lab: Lab, conflict: str
) -> None:
    """S-009: `index_copy: verbatim` cannot combine with what rewrites the index; nothing is served."""
    options = {
        **VERBATIM,
        "index_publishers": lab.publishers,
        **VERBATIM_CONFLICTS[conflict](lab),
    }
    result = lab.sync(flags=("--dry-run",), **options)
    assert result.returncode == 65, f"{conflict}: {outcome(result)}"
    assert lab.served_files() == {}


def test_verbatim_without_a_signer_list_for_a_registry_with_no_built_in_one_is_refused_at_load_with_65(
    lab: Lab,
) -> None:
    """S-009, C-101 (M-INDEXCHECK): the upstream check needs a signer list; `127.0.0.1` has no built-in one."""
    result = lab.sync(flags=("--dry-run",), **VERBATIM)
    assert result.returncode == 65, outcome(result)


def test_verbatim_with_its_signer_list_loads(lab: Lab) -> None:
    """S-009 valid control: the refusals above all differ from this spec by the one key they name."""
    result = lab.sync(flags=("--dry-run",), **VERBATIM, index_publishers=lab.publishers)
    assert result.returncode == 0, outcome(result)


#: label -> options (given the lab) the spec refuses at load, with the signer list given unless it is the point
LOAD_REFUSALS: dict[str, Callable[[Lab], dict]] = {
    "expiry-without-index_sign": lambda lab: {
        "index_expires_in_days": 30,
        "index_publishers": lab.publishers,
    },
    "index_sign-with-unsigned_index": lambda lab: {
        "index_sign": lab.mirror_signs(),
        "unsigned_index": True,
        "index_publishers": lab.publishers,
    },
    # M-INDEXCHECK: the built-in signer list exists for `ocx.sh` only
    "enforce-without-signer-list": lambda lab: {"index_signature": "enforce"},
    "warn-without-signer-list": lambda lab: {"index_signature": "warn"},
}


@pytest.mark.parametrize("case", list(LOAD_REFUSALS))
def test_signing_keys_that_contradict_each_other_are_refused_at_load_with_65(
    lab: Lab, case: str
) -> None:
    """C-101: each of these exits 65 before any request, and writes nothing."""
    result = lab.sync(flags=("--dry-run",), **LOAD_REFUSALS[case](lab))
    assert result.returncode == 65, f"{case}: {outcome(result)}"
    assert lab.served_files() == {}


def test_index_sign_with_an_expiry_and_a_signer_list_loads(lab: Lab) -> None:
    """C-101 valid control: `index_expires_in_days` with `index_sign` passes load."""
    result = lab.sync(
        flags=("--dry-run",),
        index_sign=lab.mirror_signs(),
        index_expires_in_days=30,
        index_signature="enforce",
        index_publishers=lab.publishers,
    )
    assert result.returncode == 0, outcome(result)


# ---------------------------------------------------------------------------
# S-010: signers this build does not recognise
# ---------------------------------------------------------------------------


def test_an_index_publishers_list_of_unrecognised_kinds_under_enforce_fails_82(
    lab: Lab,
) -> None:
    """S-010: entries are objects, so load accepts them; the check finds no signer it understands -> 82, nothing served."""
    result = lab.sync(
        index_signature="enforce",
        index_publishers=[{"kind": "from-a-newer-ocx", "anything": "x"}],
    )
    assert result.returncode == 82, outcome(result)
    assert lab.served_files() == {}


# ---------------------------------------------------------------------------
# S-012 error row: `index_sign` whose key cannot be used
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("fault", ["wrong-passphrase", "unreadable-key"])
def test_an_index_sign_key_that_cannot_be_used_fails_the_source_and_leaves_the_served_tree_as_it_was(
    lab: Lab, tmp_path: Path, fault: str
) -> None:
    """S-012: the source fails (the plan names no code, so any non-zero), no new signature, no byte of the tree changes."""
    sign = lab.mirror_signs()
    first = lab.sync(index_sign=sign)
    assert first.returncode == 0, outcome(first)
    assert (lab.served / SIGNATURE).is_file()
    before = lab.served_files()
    lab.upstream.resign(
        expires_in_days=90
    )  # a changed catalog, so the second run cannot short-circuit
    if fault == "wrong-passphrase":
        lab.runner.env["MIRROR_KEY_PASSPHRASE"] = "not-the-password"
    else:
        sign = {"key": {**sign["key"], "ref": f"file://{tmp_path / 'no-such.key'}"}}
    result = lab.sync(index_sign=sign)
    assert result.returncode != 0, outcome(result)
    assert lab.served_files() == before


# ---------------------------------------------------------------------------
# V-25, S-013: the named break
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("filter_key", ["include", "exclude"])
def test_a_filtered_spec_against_a_signed_upstream_is_the_named_break(
    lab: Lab, filter_key: str
) -> None:
    """V-25 red: exit 78, C-110's message, nothing served."""
    options = {
        filter_key: [
            lab.upstream.name("a")
            if filter_key == "include"
            else lab.upstream.name("b")
        ]
    }
    result = lab.sync(**options)
    assert result.returncode == 78, outcome(result)
    assert (
        NAMED_BREAK.format(as_name=SOURCE_AS, reasons="include/exclude filter")
        in result.stderr
    ), outcome(result)
    assert lab.served_files() == {}


def test_the_named_break_holds_when_the_signature_check_is_off(lab: Lab) -> None:
    """Edge case (C-104): the probe runs under `index_signature: off`, so a present signature still breaks it."""
    result = lab.sync(include=[lab.upstream.name("a")], index_signature="off")
    assert result.returncode == 78, outcome(result)
    assert (
        NAMED_BREAK.format(as_name=SOURCE_AS, reasons="include/exclude filter")
        in result.stderr
    ), outcome(result)
    assert lab.served_files() == {}


def test_a_filtered_spec_with_index_sign_serves_an_index_the_mirror_signed(
    lab: Lab,
) -> None:
    """V-25 green (index_sign): the mirror's own signature, accepted by a client that lists the mirror's key."""
    sign = lab.mirror_signs()
    result = lab.sync(include=[lab.upstream.name("a")], index_sign=sign)
    assert result.returncode == 0, outcome(result)
    assert (lab.served / SIGNATURE).is_file()
    assert lab.served_accepted_by_client([lab.upstream.keys.mirror.entry]) == 0
    assert lab.served_accepted_by_client([lab.upstream.keys.upstream.entry]) != 0, (
        "the upstream key did not sign this"
    )


def test_a_filtered_spec_with_unsigned_index_serves_no_signature(lab: Lab) -> None:
    """V-25 green (unsigned_index), S-014: derived index, no signature file, although the upstream signed."""
    result = lab.sync(include=[lab.upstream.name("a")], unsigned_index=True)
    assert result.returncode == 0, outcome(result)
    assert (lab.served / CATALOG).is_file()
    assert not (lab.served / SIGNATURE).exists()


def test_a_filtered_spec_against_an_unsigned_upstream_behaves_as_before(
    lab: Lab,
) -> None:
    """V-25: the named break needs a signed upstream; against an unsigned one a filter is still fine."""
    lab.upstream.publish(sign=False)
    result = lab.sync(include=[lab.upstream.name("a")])
    assert result.returncode == 0, outcome(result)
    assert (lab.served / CATALOG).is_file()
    assert not (lab.served / SIGNATURE).exists()


def test_the_named_break_fails_its_source_and_the_other_source_of_the_run_publishes(
    lab: Lab,
) -> None:
    """Edge case: under `on_error: continue` one refused source does not stop the next; the run exits 1."""
    refused = lab.source(as_name="filtered", include=[lab.upstream.name("a")])
    # Two sources need a destination that names the upstream registry.
    result = lab.sync(
        report=True,
        on_error="continue",
        destination="{registry}/{namespace}/{package}",
        sources=[refused, lab.source(as_name="whole")],
    )
    assert result.returncode == 1, outcome(result)
    failed = source_report(result, "filtered")
    assert failed["failure"] == {"code": 78, "slug": "named_break"}
    assert failed["served_index"] == "refused"
    assert (
        not (lab.output / "filtered").exists()
        or tree_hash(lab.output / "filtered") == {}
    )
    assert (lab.output / "whole" / CATALOG).is_file()


def test_the_named_break_under_fail_fast_still_prints_the_report(lab: Lab) -> None:
    """Under `fail_fast` a source-level refusal ends the run with its own code, and the report still prints naming the source and slug."""
    result = lab.sync(include=[lab.upstream.name("a")], report=True, on_error="fail_fast")
    assert result.returncode == 78, outcome(result)
    refused = source_report(result)
    assert refused["failure"] == {"code": 78, "slug": "named_break"}, outcome(result)
    assert refused["served_index"] == "refused", outcome(result)
    assert lab.served_files() == {}


# ---------------------------------------------------------------------------
# V-28, S-014: the downgrade guard
# ---------------------------------------------------------------------------


def test_an_unsigned_upstream_never_downgrades_a_signed_derived_tree(lab: Lab) -> None:
    """V-28 red (derived): signed served tree, upstream now unsigned, no setting -> 78, tree untouched."""
    first = lab.sync(index_sign=lab.mirror_signs())
    assert first.returncode == 0, outcome(first)
    assert (lab.served / SIGNATURE).is_file(), (
        "the first run must leave a signed tree for the guard to protect"
    )
    before = lab.served_files()
    lab.upstream.publish(sign=False)
    result = lab.sync()
    assert result.returncode == 78, outcome(result)
    assert DERIVED_DOWNGRADE.format(as_name=SOURCE_AS) in result.stderr, outcome(result)
    assert lab.served_files() == before


def test_unsigned_index_replaces_a_signed_tree_and_removes_the_stale_signature(
    lab: Lab,
) -> None:
    """V-28 green, S-014: with `unsigned_index: true` the same run is accepted and the signature file is gone."""
    first = lab.sync(index_sign=lab.mirror_signs())
    assert first.returncode == 0, outcome(first)
    assert (lab.served / SIGNATURE).is_file()
    lab.upstream.publish(sign=False)
    result = lab.sync(unsigned_index=True)
    assert result.returncode == 0, outcome(result)
    assert (lab.served / CATALOG).is_file()
    assert not (lab.served / SIGNATURE).exists()


def test_an_unsigned_upstream_never_downgrades_a_verbatim_tree(lab: Lab) -> None:
    """V-28 red (verbatim): signed verbatim tree, upstream now unsigned, `index_copy: verbatim` -> 78, untouched."""
    options = {"index_copy": "verbatim", "index_publishers": lab.publishers}
    first = lab.sync(**options)
    assert first.returncode == 0, outcome(first)
    assert (lab.served / SIGNATURE).is_file()
    before = lab.served_files()
    lab.upstream.publish(sign=False)
    result = lab.sync(**options)
    assert result.returncode == 78, outcome(result)
    assert VERBATIM_DOWNGRADE.format(as_name=SOURCE_AS) in result.stderr, outcome(
        result
    )
    assert lab.served_files() == before


def test_a_lost_upstream_signature_is_refused_although_the_catalog_and_the_short_circuit_are_unchanged(
    lab: Lab,
) -> None:
    """V-28 (W-10): the upstream catalog bytes stay, the cache holds the first run, the signature vanishes -> 78."""
    options = {"index_copy": "verbatim", "index_publishers": lab.publishers}
    first = lab.sync(**options)
    assert first.returncode == 0, outcome(first)
    assert (lab.served / SIGNATURE).is_file()
    digest_file = lab.mark.with_name(f"{SOURCE_AS}.digest")
    assert digest_file.is_file(), (
        "the short-circuit record of the first run must exist for this case to mean anything"
    )
    catalog_before = lab.upstream.catalog_path.read_bytes()
    before = lab.served_files()
    lab.upstream.remove_signature()
    assert lab.upstream.catalog_path.read_bytes() == catalog_before
    result = lab.sync(**options)
    assert result.returncode == 78, outcome(result)
    assert VERBATIM_DOWNGRADE.format(as_name=SOURCE_AS) in result.stderr, outcome(
        result
    )
    assert lab.served_files() == before


# ---------------------------------------------------------------------------
# V-29: the rollback bound
# ---------------------------------------------------------------------------

#: mode -> (options for the run, whether a refuted upstream fails it under `warn`)
MODES = {
    "verbatim": ({"index_copy": "verbatim"}, True),
    "mirror_signed": ({"index_sign": True}, True),
    "unsigned_index": ({"unsigned_index": True}, False),
    "default": ({}, False),
}


def mode_options(lab: Lab, mode: str, level: str) -> dict:
    options: dict = {
        **MODES[mode][0],
        "index_publishers": lab.publishers,
        "index_signature": level,
    }
    if options.get("index_sign"):
        options["index_sign"] = lab.mirror_signs()
    return options


@pytest.mark.parametrize("mode", list(MODES))
@pytest.mark.parametrize("level", ["enforce", "warn"])
def test_an_upstream_rolled_back_below_the_recorded_expiry_is_refused_per_mode(
    lab: Lab, mode: str, level: str
) -> None:
    """V-29 red: `enforce` and the opt-in modes fail 65; derived under `warn` warns; the mark never drops."""
    options = mode_options(lab, mode, level)
    first = lab.sync(**options)
    assert first.returncode == 0, outcome(first)
    mark = lab.mark_bytes()
    assert mark is not None, "a verified run must record the high-water mark"
    served_before = lab.served_files()
    lab.upstream.resign(expires_in_days=10)  # lower than the 30 days of the first run
    result = lab.sync(**options)
    assert lab.mark_bytes() == mark, "the mark is never lowered"
    if level == "enforce" or MODES[mode][1]:
        assert result.returncode == 65, outcome(result)
        assert lab.served_files() == served_before
    else:
        assert result.returncode == 0, outcome(result)
        assert "rollback" in (result.stdout + result.stderr).lower(), outcome(result)


@pytest.mark.parametrize("mode", list(MODES))
def test_a_higher_upstream_expiry_is_accepted_and_raises_the_mark(
    lab: Lab, mode: str
) -> None:
    """V-29 green: a renewed upstream syncs in every mode and the recorded mark moves up."""
    options = mode_options(lab, mode, "warn")
    first = lab.sync(**options)
    assert first.returncode == 0, outcome(first)
    mark = lab.mark_bytes()
    assert mark is not None
    lab.upstream.resign(expires_in_days=90)
    result = lab.sync(**options)
    assert result.returncode == 0, outcome(result)
    raised = lab.mark_bytes()
    assert raised is not None and raised != mark, (
        "the mark must follow the higher verified expiry"
    )


def test_a_signature_fetch_failure_after_a_first_run_is_69_and_changes_nothing(
    lab: Lab,
) -> None:
    """V-29, D-2a: not-404 is never absent; the served tree and the mark stay."""
    first = lab.sync(index_publishers=lab.publishers)
    assert first.returncode == 0, outcome(first)
    mark, served_before = lab.mark_bytes(), lab.served_files()
    assert mark is not None
    lab.upstream.fail_signature(500)
    result = lab.sync(index_publishers=lab.publishers)
    assert result.returncode == 69, outcome(result)
    assert lab.mark_bytes() == mark
    assert lab.served_files() == served_before


# ---------------------------------------------------------------------------
# V-30: an incomplete verbatim copy
# ---------------------------------------------------------------------------


def test_a_verbatim_run_that_cannot_copy_every_package_leaves_the_served_tree_as_it_was(
    lab: Lab,
) -> None:
    """V-30 red (C-105 row 3): one package fails to copy -> exit 1, the served subtree is byte-identical."""
    options = {"index_copy": "verbatim", "index_publishers": lab.publishers}
    first = lab.sync(**options, on_error="continue")
    assert first.returncode == 0, outcome(
        first
    )  # green half: every package copies, verbatim is served
    assert served_equals_upstream(lab.served, lab.upstream.dir) == []
    before = lab.served_files()
    lab.upstream.publish(("a", "broken"))
    result = lab.sync(**options, on_error="continue")
    assert result.returncode == 1, outcome(result)
    assert (
        "so the upstream index cannot be served unchanged; the served index was left as it was"
        in (result.stdout + result.stderr)
    ), outcome(result)
    assert lab.served_files() == before


# ---------------------------------------------------------------------------
# V-31: an unreachable signature probe, placed by spec shape
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("status", [500, 410])
@pytest.mark.parametrize(
    "new_key",
    [
        {"index_publishers": "PUBLISHERS"},
        {"unsigned_index": True},
        # Present keys at their default value are still new keys (C-104).
        {"index_copy": "derived"},
        {"extra": {"unsigned_index": False}},
    ],
    ids=["publishers", "unsigned_index", "index_copy_derived", "unsigned_index_false"],
)
def test_an_unreachable_signature_fails_a_source_with_a_new_key_with_69_before_any_write(
    lab: Lab, status: int, new_key: dict
) -> None:
    """V-31 red (D-2a, C-104): 500 and 410 are fetch failures, never "absent"."""
    options = {
        key: lab.publishers if value == "PUBLISHERS" else value
        for key, value in new_key.items()
    }
    lab.upstream.fail_signature(status)
    result = lab.sync(**options)
    assert result.returncode == 69, outcome(result)
    assert lab.served_files() == {}
    assert any(
        request.endswith(SIGNATURE) for request in lab.upstream.server.requests
    ), "the probe must have run"


@pytest.mark.parametrize("status", [500, 410])
@pytest.mark.parametrize("filtered", [False, True], ids=["unfiltered", "filtered"])
def test_an_unreachable_signature_only_warns_for_a_spec_in_todays_shape(
    lab: Lab, status: int, filtered: bool
) -> None:
    """V-31 green: no new key -> warning, the sync proceeds as today, no signature file is served."""
    lab.upstream.fail_signature(status)
    options = {"include": [lab.upstream.name("a")]} if filtered else {}
    result = lab.sync(**options)
    assert result.returncode == 0, outcome(result)
    assert "could not be fetched" in (result.stdout + result.stderr), outcome(result)
    assert (lab.served / CATALOG).is_file()
    assert not (lab.served / SIGNATURE).exists()
