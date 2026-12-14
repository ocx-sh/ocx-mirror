"""Self-check for the signed-upstream harness (`src.signed_index`): each mutator shown green and red.

The pinned `ocx` is the reader: a clean tree is accepted under `index_signature = "enforce"`, and
every mutator the spec files use turns that same check red. No ocx-mirror binary is involved.
"""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

import pytest

from src.registry_spec import SourceSpec, write_registry_spec
from src.signed_index import (  # noqa: F401  (fixtures)
    CATALOG,
    PLATFORMS,
    SIGNATURE,
    SignedUpstream,
    cosign_binary,
    make_key,
    served_equals_upstream,
    served_tree_equals_upstream,
    signed_upstream,
    tree_hash,
    upstream_keys,
    upstream_world,
    verify_package,
)

def _cosign(args: list[str], password: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [cosign_binary(), *args],
        env={**os.environ, "COSIGN_PASSWORD": password},
        capture_output=True,
        text=True,
        check=False,
    )


def test_generated_keys_are_real_cosign_keys(tmp_path: Path) -> None:
    """Cosign itself reads the private key with the password, derives the `.pub`, and refuses a wrong one."""
    fresh = make_key(tmp_path)
    derived = _cosign(["public-key", "--key", str(fresh.private)], fresh.password)
    assert derived.returncode == 0, derived.stderr
    assert derived.stdout == fresh.pem
    assert _cosign(["public-key", "--key", str(fresh.private)], "wrong").returncode != 0
    assert make_key(tmp_path, "second").pem != fresh.pem


def test_a_clean_signed_tree_is_accepted_under_enforce(
    signed_upstream: SignedUpstream,
) -> None:
    result = signed_upstream.client_check()
    assert result.returncode == 0, result.stderr
    assert signed_upstream.signature_path.is_file()
    assert "expires_at" in json.loads(signed_upstream.catalog_path.read_text())
    assert any(
        request.endswith(SIGNATURE) for request in signed_upstream.server.requests
    )


@pytest.mark.parametrize(
    ("mutate", "exit_code"),
    [
        ("tamper_catalog", 65),
        ("remove_signature", 79),
        ("wrong_signer", 65),
        ("wrong_registry", 65),
        ("expired", 81),
        ("signature_500", 69),
        ("signature_410", 69),
    ],
)
def test_every_mutator_turns_the_enforce_check_red(
    signed_upstream: SignedUpstream, mutate: str, exit_code: int
) -> None:
    assert signed_upstream.client_check().returncode == 0, (
        "the unmutated tree must be accepted"
    )
    if mutate == "tamper_catalog":
        signed_upstream.tamper_catalog()
    elif mutate == "remove_signature":
        signed_upstream.remove_signature()
    elif mutate == "wrong_signer":
        signed_upstream.resign(key=signed_upstream.keys.other)
    elif mutate == "wrong_registry":
        signed_upstream.resign(registry="other.example")
    elif mutate == "expired":
        signed_upstream.resign(expires_in_days=0)
    else:
        signed_upstream.fail_signature(int(mutate.removeprefix("signature_")))
    refused = signed_upstream.client_check()
    assert refused.returncode == exit_code, (
        f"{mutate}: rc={refused.returncode}\n{refused.stdout}\n{refused.stderr}"
    )
    assert signed_upstream.client_check(mode="warn").returncode == 0, (
        "warn mode still accepts the same tree"
    )
    if mutate.startswith("signature_"):
        assert f"GET /{CATALOG}" in signed_upstream.server.requests
        signed_upstream.heal_signature()
        assert signed_upstream.client_check().returncode == 0, (
            "healing the path restores acceptance"
        )


def test_resigning_moves_expires_down_and_up_and_stays_accepted(
    signed_upstream: SignedUpstream,
) -> None:
    def expires() -> str:
        return json.loads(signed_upstream.catalog_path.read_text())["expires_at"]

    thirty = expires()
    signed_upstream.resign(expires_in_days=10)
    lower = expires()
    signed_upstream.resign(expires_in_days=90)
    higher = expires()
    assert lower < thirty < higher
    assert signed_upstream.client_check().returncode == 0


def test_a_package_subset_and_unsigned_publish(signed_upstream: SignedUpstream) -> None:
    signed_upstream.publish(("a", "nopub", "other", "broken"), sign=False)
    assert not signed_upstream.signature_path.exists()
    assert set(json.loads(signed_upstream.catalog_path.read_text())["packages"]) == {
        signed_upstream.name(key) for key in ("a", "nopub", "other", "broken")
    }
    root = json.loads(
        (
            signed_upstream.dir / "p" / f"{signed_upstream.name('nopub')}.json"
        ).read_text()
    )
    assert "publishers" not in root
    root = json.loads(
        (signed_upstream.dir / "p" / f"{signed_upstream.name('a')}.json").read_text()
    )
    assert root["publishers"] == [signed_upstream.keys.upstream.entry]


def test_platform_manifests_are_signed_by_the_listed_key_and_the_other_key_is_distinguishable(
    signed_upstream: SignedUpstream, tmp_path: Path
) -> None:
    keys = signed_upstream.keys
    for key, signer, stranger in (
        ("a", keys.upstream, keys.other),
        ("other", keys.other, keys.upstream),
    ):
        name = signed_upstream.name(key)
        for platform in PLATFORMS:
            digest = signed_upstream.world.packages[key].platform_digests[
                ("1.0.0", platform)
            ]
            args = dict(
                registry=signed_upstream.registry,
                reference=f"{name}@{digest}",
                platform=None,
            )
            ocx = signed_upstream.ocx_binary
            assert (
                verify_package(ocx, tmp_path / "v1", key=signer, **args).returncode == 0
            )
            assert (
                verify_package(ocx, tmp_path / "v2", key=stranger, **args).returncode
                != 0
            )
            assert (
                verify_package(
                    ocx, tmp_path / "v3", key=signer, attestation=True, **args
                ).returncode
                == 0
            )


def test_served_tree_comparison_and_hash_catch_a_difference(
    signed_upstream: SignedUpstream, tmp_path: Path
) -> None:
    other = tmp_path / "copy"
    other.mkdir()
    for path in signed_upstream.dir.rglob("*"):
        target = other / path.relative_to(signed_upstream.dir)
        if path.is_dir():
            target.mkdir(parents=True, exist_ok=True)
        else:
            target.write_bytes(path.read_bytes())
    assert served_equals_upstream(other, signed_upstream.dir) == []
    assert tree_hash(other) == tree_hash(signed_upstream.dir)
    (other / CATALOG).write_bytes((other / CATALOG).read_bytes() + b" ")
    assert served_equals_upstream(other, signed_upstream.dir) != []
    assert tree_hash(other) != tree_hash(signed_upstream.dir)
    # the whole-tree comparison ignores `config.json` only
    (other / CATALOG).write_bytes(signed_upstream.catalog_path.read_bytes())
    (other / "config.json").write_text("{}")
    assert served_tree_equals_upstream(other, signed_upstream.dir) == []
    (other / "extra.json").write_text("{}")
    assert served_tree_equals_upstream(other, signed_upstream.dir) != []
    (other / "extra.json").unlink()
    root = next((other / "p").rglob("*.json"))
    root.write_bytes(root.read_bytes() + b" ")
    assert served_tree_equals_upstream(other, signed_upstream.dir) != []


def test_registry_spec_writer_emits_the_signing_keys(tmp_path: Path) -> None:
    spec = tmp_path / "registry.yml"
    write_registry_spec(
        spec,
        target_registry="t:1",
        target_repository="p",
        output=tmp_path / "out",
        sources=[
            SourceSpec(
                registry="u:1",
                index="http://127.0.0.1:1",
                tags=["1.*"],
                platforms=["linux/amd64"],
                index_signature="enforce",
                index_publishers=[{"kind": "key", "key_pem": "x"}],
                index_copy="verbatim",
            )
        ],
        resign={"sign": {}, "publisher": {}},
        index_sign={"key": {"ref": "k"}},
        index_expires_in_days=5,
        unsigned_index=True,
    )
    document = json.loads(spec.read_text())
    source = document["sources"][0]
    assert (
        source["tags"],
        source["platforms"],
        source["index_signature"],
        source["index_copy"],
    ) == (
        ["1.*"],
        ["linux/amd64"],
        "enforce",
        "verbatim",
    )
    assert source["index_publishers"] == [{"kind": "key", "key_pem": "x"}]
    assert (document["index_expires_in_days"], document["unsigned_index"]) == (5, True)
    assert set(document) >= {"resign", "index_sign"}
    # absent keys are not written
    write_registry_spec(
        spec,
        target_registry="t:1",
        target_repository="p",
        output=tmp_path,
        sources=[SourceSpec("u", "i")],
    )
    document = json.loads(spec.read_text())
    assert not {
        "resign",
        "index_sign",
        "index_expires_in_days",
        "unsigned_index",
    } & set(document)
    assert not {
        "tags",
        "platforms",
        "index_signature",
        "index_publishers",
        "index_copy",
    } & set(document["sources"][0])
