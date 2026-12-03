"""Harness for `registry sync` specs over a key-signed upstream index.

A spec imports the fixtures and drives the returned `SignedUpstream`:

    from src.signed_index import signed_upstream, upstream_keys, upstream_world  # noqa: F401

    def test_x(signed_upstream, ...):
        signed_upstream.publish()                      # tree + signature, served over HTTP
        index_url = signed_upstream.url
        signed_upstream.tamper_catalog()               # or resign/remove_signature/fail_signature/...

What it stands up:

- three throwaway cosign keys (`upstream`, `mirror`, `other`; see `make_key`);
- upstream packages in the session's `registry` zot, every platform manifest signed with the
  upstream key and carrying a CycloneDX SBOM attestation (see `WORLD`);
- a published-shape index tree over them, whose `c/index.json` is signed with
  `ocx index sign --key` (key mode needs no Sigstore stack and no transparency log);
- a loopback HTTP server with per-path status overrides and a request log.

Client-side checks (`client_check`, `verify_package`) run the harness's `ocx` against the served
tree, so a spec can prove a clean tree is accepted and a mutated one refused by the same reader
the mirror's own check follows.
"""

from __future__ import annotations

import hashlib
import http.server
import json
import os
import shutil
import subprocess
import threading
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path
from uuid import uuid4

import pytest

from src.helpers import fetch_manifest, os_spawn_env, push_stub_ocx_package
from src.mirror_runner import MirrorRunner
from src.static_index import TreePackage, TreeTag, write_published_index_tree

#: Overrides the `cosign` lookup on PATH; the Bazel runner points it at a runfile.
COSIGN_ENV = "OCX_TEST_COSIGN"
#: Not a secret: the keys it guards sign nothing outside one test run.
KEY_PASSWORD = "ocxtest-mirror-harness"


@dataclass(frozen=True, slots=True)
class Key:
    """A cosign key pair on disk: `private` is encrypted with `password`."""

    private: Path
    public: Path
    password: str = KEY_PASSWORD

    @property
    def pem(self) -> str:
        """The public key PEM, the `key_pem` of a `publishers` entry."""
        return self.public.read_text()

    @property
    def entry(self) -> dict[str, str]:
        """The `{kind: key, key_pem}` publishers entry naming this key."""
        return {"kind": "key", "key_pem": self.pem}


def cosign_binary() -> str:
    found = os.environ.get(COSIGN_ENV) or shutil.which("cosign")
    if not found:
        raise RuntimeError(
            f"cosign is not on PATH and {COSIGN_ENV} is unset; run under `ocx exec -- ...`"
        )
    return found


def make_key(directory: Path, name: str = "cosign") -> Key:
    """A fresh pair `<name>.key` / `<name>.pub` under `directory`, made by the pinned cosign."""
    directory.mkdir(parents=True, exist_ok=True)
    result = subprocess.run(
        [
            cosign_binary(),
            "generate-key-pair",
            "--output-key-prefix",
            str(directory / name),
        ],
        env={**os.environ, "COSIGN_PASSWORD": KEY_PASSWORD},
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        raise RuntimeError(f"cosign generate-key-pair failed: {result.stderr}")
    return Key(directory / f"{name}.key", directory / f"{name}.pub")


CATALOG = "c/index.json"
SIGNATURE = "c/index.json.sigstore.json"
PLATFORMS = ("linux/amd64", "linux/arm64")
SBOM = {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1, "components": []}

#: Which keys sign which upstream package (`signer`) and whether its root lists the upstream
#: key as a publisher. `broken` packages are in the catalog but have no content in the registry,
#: so copying them fails while every other package copies.
WORLD: dict[str, dict] = {
    "a": {"tags": ("1.0.0", "2.0.0"), "signer": "upstream", "publishers": True},
    "b": {"tags": ("1.0.0", "2.0.0"), "signer": "upstream", "publishers": True},
    # a root that lists no publishers: re-signing has nothing to authenticate against
    "nopub": {"tags": ("1.0.0",), "signer": "upstream", "publishers": False},
    # signed by a key the root's publishers do not list
    "other": {"tags": ("1.0.0",), "signer": "other", "publishers": True},
    "broken": {"tags": ("1.0.0",), "signer": None, "publishers": True},
    # every entry carries `os.features: ["libc.glibc"]`, as a real upstream's do; `2.0.0` has no amd64 entry
    "glibc": {
        "tags": ("1.0.0", "2.0.0"),
        "signer": "upstream",
        "publishers": True,
        "platforms": {
            "1.0.0": ("linux/amd64+libc.glibc", "linux/arm64+libc.glibc"),
            "2.0.0": ("linux/arm64+libc.glibc",),
        },
    },
    # signed by the listed key, but one SBOM attestation per platform is by the unlisted `other` key
    "badsbom": {
        "tags": ("1.0.0",),
        "signer": "upstream",
        "publishers": True,
        "extra_attestation_by": "other",
    },
}
#: What `publish()` puts in the catalog unless told otherwise.
DEFAULT_PACKAGES = ("a", "b")


@dataclass(frozen=True, slots=True)
class Keys:
    upstream: (
        Key  # signs the upstream's index and packages; listed in the roots' publishers
    )
    mirror: Key  # the mirror's own signer (`index_sign`, `resign`)
    other: Key  # a signer nobody lists


@dataclass(slots=True)
class WorldPackage:
    """One upstream package pushed to the registry, ready to be written into a tree."""

    name: str  # catalog key, `ns/repo`
    tree: TreePackage
    publishers: list[dict] | None
    platform_digests: dict[
        tuple[str, str], str
    ]  # (tag, platform) -> platform manifest digest

    @property
    def repository(self) -> str:
        return self.name


@dataclass(slots=True)
class UpstreamWorld:
    registry: str
    packages: dict[str, WorldPackage]

    def name(self, key: str) -> str:
        """The catalog key of the package `key` (`a`, `b`, `nopub`, `other`, `broken`)."""
        return self.packages[key].name


def _ocx_env(
    home: Path, registry: str, *insecure: str, password: str = KEY_PASSWORD
) -> dict[str, str]:
    return {
        "PATH": os.environ.get("PATH", ""),
        "OCX_HOME": str(home),
        "OCX_INSECURE_REGISTRIES": ",".join((registry, *insecure)),
        "OCX_KEY_PASSWORD": password,
        **os_spawn_env(),
    }


def run_ocx(
    ocx_binary: Path, args: list[str], env: dict[str, str], *, check: bool = True
) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        [str(ocx_binary), *args],
        capture_output=True,
        text=True,
        env=env,
        stdin=subprocess.DEVNULL,
    )
    if check:
        assert result.returncode == 0, (
            f"ocx {' '.join(args)} failed ({result.returncode})\n{result.stdout}\n{result.stderr}"
        )
    return result


def _fake_image_index() -> tuple[str, bytes]:
    """An image index naming a platform manifest that exists nowhere: copying it fails."""
    missing = "sha256:" + hashlib.sha256(uuid4().bytes).hexdigest()
    body = json.dumps(
        {
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.index.v1+json",
            "manifests": [
                {
                    "mediaType": "application/vnd.oci.image.manifest.v1+json",
                    "digest": missing,
                    "size": 1,
                    "platform": {"os": "linux", "architecture": "amd64"},
                }
            ],
        }
    ).encode()
    return f"sha256:{hashlib.sha256(body).hexdigest()}", body


def build_world(
    registry: str, ocx_binary: Path, keys: Keys, work: Path
) -> UpstreamWorld:
    """Push every `WORLD` package to `registry` (unique repositories), sign and attest its platforms."""
    suffix = uuid4().hex[:8]
    sbom_path = work / "sbom.cdx.json"
    sbom_path.write_text(json.dumps(SBOM))
    env = _ocx_env(work / "ocx-home", registry)
    signers = {"upstream": keys.upstream, "other": keys.other}
    packages: dict[str, WorldPackage] = {}
    for key, spec in WORLD.items():
        name = f"harness/{suffix}-{key}"
        tags: dict[str, str] = {}
        dispatch: dict[str, bytes] = {}
        platform_digests: dict[tuple[str, str], str] = {}
        if spec["signer"] is None:
            digest, body = _fake_image_index()
            tags = {tag: digest for tag in spec["tags"]}
            dispatch = {digest: body}
        else:
            signer = signers[spec["signer"]]
            for tag in spec["tags"]:
                # `platforms` names, per tag, the entries to push; a name may carry `+os.features`
                for platform in spec.get("platforms", {}).get(tag, PLATFORMS):
                    push_stub_ocx_package(
                        ocx_binary,
                        registry,
                        f"{name}:{tag}",
                        work / f"push-{key}-{tag}",
                        content=f"{name}-{tag}-{platform}".encode(),
                        platform=platform,
                    )
                digest, body = fetch_manifest(registry, name, tag)
                tags[tag] = digest
                dispatch[digest] = body
                for entry in json.loads(body)["manifests"]:
                    if "platform" not in entry:
                        continue
                    platform = (
                        f"{entry['platform']['os']}/{entry['platform']['architecture']}"
                    )
                    if features := entry["platform"].get("os.features"):
                        platform += "+" + ",".join(sorted(features))
                    platform_digests[(tag, platform)] = entry["digest"]
                    reference = f"{registry}/{name}:{tag}"
                    key_args = [
                        "--key",
                        str(signer.private),
                        "--no-rekor-upload",
                        "-p",
                        platform,
                    ]
                    run_ocx(ocx_binary, ["package", "sign", reference, *key_args], env)
                    run_ocx(
                        ocx_binary,
                        [
                            "package",
                            "attest",
                            reference,
                            "--predicate",
                            str(sbom_path),
                            "--type",
                            "cyclonedx",
                            *key_args,
                        ],
                        env,
                    )
                    if extra := spec.get("extra_attestation_by"):
                        extra_args = [
                            "--key",
                            str(signers[extra].private),
                            "--no-rekor-upload",
                            "-p",
                            platform,
                        ]
                        run_ocx(
                            ocx_binary,
                            [
                                "package",
                                "attest",
                                reference,
                                "--predicate",
                                str(sbom_path),
                                "--type",
                                "cyclonedx",
                                *extra_args,
                            ],
                            env,
                        )
        packages[key] = WorldPackage(
            name=name,
            tree=TreePackage(
                name=name,
                physical_repository=f"oci://{registry}/{name}",
                tags=[TreeTag(tag, digest) for tag, digest in tags.items()],
                dispatch_objects=dispatch,
            ),
            publishers=[keys.upstream.entry] if spec["publishers"] else None,
            platform_digests=platform_digests,
        )
    return UpstreamWorld(registry=registry, packages=packages)


# -- the HTTP server ------------------------------------------------------------


class IndexServer:
    """Serves a directory over loopback HTTP, logging requests and answering chosen paths with a fixed status."""

    def __init__(self, directory: Path) -> None:
        self.dir = directory
        self.requests: list[str] = []
        self.overrides: dict[str, int] = {}
        outer = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def send_head(self):  # GET and HEAD both pass here
                outer.requests.append(f"{self.command} {self.path}")
                status = outer.overrides.get(self.path.split("?", 1)[0])
                if status is not None:
                    self.send_error(status)
                    return None
                return super().send_head()

            def log_message(self, fmt: str, *args: object) -> None:  # noqa: ANN002
                pass

        self._httpd = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), lambda *a: Handler(*a, directory=str(directory))
        )
        self.host = "127.0.0.1"
        self.base_url = f"http://127.0.0.1:{self._httpd.server_address[1]}"
        threading.Thread(target=self._httpd.serve_forever, daemon=True).start()

    def url(self, path: str = "") -> str:
        return f"{self.base_url}/{path}"

    def stop(self) -> None:
        self._httpd.shutdown()
        self._httpd.server_close()


# -- the signed upstream --------------------------------------------------------


@dataclass(slots=True)
class SignedUpstream:
    """A served, key-signed upstream index over the session's `UpstreamWorld`."""

    world: UpstreamWorld
    keys: Keys
    ocx_binary: Path
    work: Path
    server: IndexServer
    published: tuple[str, ...] = ()
    _home: Path = field(init=False)

    def __post_init__(self) -> None:
        self._home = self.work / "ocx-home-sign"

    # -- addresses
    @property
    def registry(self) -> str:
        """The upstream registry, which is also the `registry:` a spec's source names and what the signature records."""
        return self.world.registry

    @property
    def dir(self) -> Path:
        return self.server.dir

    @property
    def url(self) -> str:
        return self.server.base_url

    @property
    def catalog_path(self) -> Path:
        return self.dir / CATALOG

    @property
    def signature_path(self) -> Path:
        return self.dir / SIGNATURE

    def name(self, key: str) -> str:
        return self.world.name(key)

    # -- publishing
    def publish(
        self,
        packages: tuple[str, ...] = DEFAULT_PACKAGES,
        *,
        sign: bool = True,
        key: Key | None = None,
        expires_in_days: int | None = None,
        registry: str | None = None,
    ) -> None:
        """(Re)write the served tree for `packages`, then sign its catalog unless `sign=False`."""
        for stale in self.dir.iterdir():
            _remove(stale)
        write_published_index_tree(
            self.dir, [self.world.packages[key_].tree for key_ in packages]
        )
        for key_ in packages:
            if (publishers := self.world.packages[key_].publishers) is not None:
                self.set_publishers(key_, publishers)
        self.published = tuple(packages)
        if sign:
            self.resign(key=key, expires_in_days=expires_in_days, registry=registry)

    def set_publishers(self, package: str, publishers: list[dict] | None) -> None:
        """Rewrite a root's `publishers` (None removes it) and bring the catalog's digest for it back in line."""
        name = self.world.name(package)
        root_path = self.dir / "p" / f"{name}.json"
        root = json.loads(root_path.read_text())
        if publishers is None:
            root.pop("publishers", None)
        else:
            root["publishers"] = publishers
        body = json.dumps(root, sort_keys=True, separators=(",", ":")).encode()
        root_path.write_bytes(body)
        catalog = json.loads(self.catalog_path.read_text())
        catalog["packages"][name] = f"sha256:{hashlib.sha256(body).hexdigest()}"
        self.catalog_path.write_text(
            json.dumps(catalog, sort_keys=True, separators=(",", ":"))
        )

    # -- signing and its mutators
    def resign(
        self,
        *,
        key: Key | None = None,
        expires_in_days: int | None = None,
        registry: str | None = None,
        check: bool = True,
    ) -> subprocess.CompletedProcess[str]:
        """`ocx index sign` over the served tree. `key` defaults to the upstream signer.

        Rewrites `c/index.json` with the new `expires` and the signature beside it. Re-signing with a
        smaller `expires_in_days` is a rollback, a larger one a renewal, `0` an expired catalog,
        `key=keys.other` a wrong signer, `registry="other.example"` a signature for another registry.
        """
        signer = key or self.keys.upstream
        args = ["index", "sign", str(self.dir), "--registry", registry or self.registry]
        args += ["--key", str(signer.private), "--no-rekor-upload"]
        if expires_in_days is not None:
            args += ["--expires-in-days", str(expires_in_days)]
        env = _ocx_env(self._home, self.registry, password=signer.password)
        return run_ocx(self.ocx_binary, args, env, check=check)

    def tamper_catalog(self) -> None:
        """Change the catalog's bytes after signing: still valid JSON, no longer what was signed."""
        self.catalog_path.write_bytes(self.catalog_path.read_bytes() + b"\n")

    def remove_signature(self) -> None:
        self.signature_path.unlink()

    def fail_signature(self, status: int = 500) -> None:
        """Answer the signature path with `status` on every request while the catalog still answers 200."""
        self.server.overrides["/" + SIGNATURE] = status

    def heal_signature(self) -> None:
        self.server.overrides.pop("/" + SIGNATURE, None)

    # -- the reader a client runs
    def client_check(
        self,
        *,
        mode: str = "enforce",
        publishers: list[dict] | None = None,
        expiry: str | None = None,
        index_url: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        """Run `ocx index sync <registry>` against the served tree with `index_signature = mode`.

        `publishers` defaults to the upstream key. Exit 0 means the tree was accepted.
        """
        return client_check(
            self.ocx_binary,
            self.work / f"client-{uuid4().hex[:6]}",
            registry=self.registry,
            index_url=index_url or self.url,
            publishers=[self.keys.upstream.entry] if publishers is None else publishers,
            mode=mode,
            expiry=expiry,
        )


def _remove(path: Path) -> None:
    if path.is_dir():
        for child in path.iterdir():
            _remove(child)
        path.rmdir()
    else:
        path.unlink()


def client_check(
    ocx_binary: Path,
    home: Path,
    *,
    registry: str,
    index_url: str,
    publishers: list[dict],
    mode: str = "enforce",
    expiry: str | None = None,
    command: tuple[str, ...] = ("index", "sync"),
) -> subprocess.CompletedProcess[str]:
    """Run `ocx <command> <registry>` with a fresh `OCX_HOME` whose config names `index_url` as `registry`'s index."""
    home.mkdir(parents=True, exist_ok=True)
    authority = index_url.split("//", 1)[1].split("/", 1)[0]
    host = authority.split(":", 1)[0]
    lines = [
        f'[registries."{registry}"]',
        f'index = "{index_url}"',
        f'trusted_hosts = ["{host}"]',
        f'index_signature = "{mode}"',
        f"index_publishers = {_toml(publishers)}",
    ]
    if expiry is not None:
        lines.append(f'index_expiry = "{expiry}"')
    (home / "config.toml").write_text("\n".join(lines) + "\n")
    env = _ocx_env(home, registry, authority)
    return run_ocx(ocx_binary, [*command, registry], env, check=False)


def verify_package(
    ocx_binary: Path,
    home: Path,
    *,
    registry: str,
    reference: str,
    key: Key,
    platform: str | None = None,
    attestation: bool = False,
) -> subprocess.CompletedProcess[str]:
    """`ocx package verify --key <pub>`: exit 0 when the manifest carries a signature of `key`.

    `reference` is `repo:tag` or `repo@digest` on `registry`; `platform` narrows into an image index;
    `attestation` checks the CycloneDX SBOM attestation instead of the signature.
    """
    home.mkdir(parents=True, exist_ok=True)
    args = ["package", "verify", f"{registry}/{reference}", "--key", str(key.public)]
    if attestation:
        args += ["--attestation", "--type", "cyclonedx"]
    if platform:
        args += ["-p", platform]
    return run_ocx(ocx_binary, args, _ocx_env(home, registry), check=False)


def _toml(value: object) -> str:
    if isinstance(value, dict):
        return "{ " + ", ".join(f"{k} = {_toml(v)}" for k, v in value.items()) + " }"
    if isinstance(value, list):
        return "[" + ", ".join(_toml(v) for v in value) + "]"
    return json.dumps(value)  # a JSON string is a valid TOML basic string


# -- assertion helpers ----------------------------------------------------------


def tree_hash(directory: Path) -> dict[str, str]:
    """`relative path -> sha256` of every file under `directory`: equal before and after means untouched."""
    return {
        path.relative_to(directory).as_posix(): hashlib.sha256(
            path.read_bytes()
        ).hexdigest()
        for path in sorted(directory.rglob("*"))
        if path.is_file()
    }


def served_equals_upstream(
    served: Path, upstream: Path, files: tuple[str, ...] = (CATALOG, SIGNATURE)
) -> list[str]:
    """One message per file in `files` whose bytes differ between the two trees (empty = byte-identical)."""
    return [
        f"{name}: served {(served / name).read_bytes()[:60]!r}..., upstream {(upstream / name).read_bytes()[:60]!r}..."
        for name in files
        if (served / name).read_bytes() != (upstream / name).read_bytes()
    ] + [
        f"{path.relative_to(upstream).as_posix()}: missing from the served tree"
        for path in sorted((upstream / "p").rglob("*.json"))
        if not (served / path.relative_to(upstream)).is_file()
    ]


def served_tree_equals_upstream(
    served: Path, upstream: Path, ignore: tuple[str, ...] = ("config.json",)
) -> list[str]:
    """One message per difference between the whole served tree and the upstream tree, `ignore` aside (C-106).

    Catalog, signature, every root, dispatch and description object: same file set, same bytes.
    """

    def files(root: Path) -> dict[str, bytes]:
        return {
            path.relative_to(root).as_posix(): path.read_bytes()
            for path in sorted(root.rglob("*"))
            if path.is_file() and path.relative_to(root).as_posix() not in ignore
        }

    want, got = files(upstream), files(served)
    return (
        [f"{name}: missing from the served tree" for name in want.keys() - got.keys()]
        + [f"{name}: not in the upstream tree" for name in got.keys() - want.keys()]
        + [
            f"{name}: bytes differ"
            for name in want.keys() & got.keys()
            if want[name] != got[name]
        ]
    )


def path_key(resolved: str, *, windows: bool) -> str:
    """The path string cache.rs hashes: Rust's `canonicalize`, which on Windows is the verbatim `\\\\?\\` form.

    Python's `resolve()` drops that prefix, so the two sides hash different bytes
    unless the harness puts it back.
    """
    if not windows or resolved.startswith("\\\\?\\"):
        return resolved
    if resolved.startswith("\\\\"):
        return "\\\\?\\UNC\\" + resolved[2:]
    return "\\\\?\\" + resolved


def high_water_mark_file(cache_root: Path, output: Path, as_name: str) -> Path:
    """Where the mirror records the highest verified upstream `expires` (cache.rs `mark_file`).

    `cache_root` is `--cache-dir`, or `$XDG_CACHE_HOME/ocx-mirror` for the harness's runner.
    """
    key = path_key(os.fspath(output.resolve()), windows=os.name == "nt")
    digest = hashlib.sha256(os.fsencode(key)).hexdigest()
    return cache_root / "registry-sync" / digest / f"{as_name}.mark"


def report_of(result: subprocess.CompletedProcess[str]) -> dict:
    """The JSON report of `registry sync --format json` off stdout.

    Per source: `as_name`, `short_circuited`, `packages[]` (`name`, `outcome`, `detail`,
    `referrers_copied`, `resigned`, `failure{code,slug}`), `upstream_index`
    (`verified|unsigned|unchecked_present|unchecked_absent|unreachable|{refuted:{code,slug}}`),
    `served_index` (`verbatim|mirror_signed|derived_unsigned|refused|unchanged`), `failure{code,slug}`.
    """
    start = result.stdout.find("{")
    assert start >= 0, (
        f"no JSON report on stdout\nrc={result.returncode}\n{result.stdout}\n{result.stderr}"
    )
    return json.loads(result.stdout[start:])


def mirror_sign_block(key: Key) -> dict:
    """The `sign:` block (for `index_sign` / `resign.sign`) naming `key`; also call `give_mirror_the_password`."""
    return {
        "key": {
            "ref": f"file://{key.private}",
            "passphrase": "env://MIRROR_KEY_PASSPHRASE",
        }
    }


def give_mirror_the_password(runner: MirrorRunner, key: Key) -> None:
    """Put the key's password where `mirror_sign_block`'s `passphrase` reads it (a `MirrorRunner`'s environment)."""
    runner.env["MIRROR_KEY_PASSPHRASE"] = key.password


# -- fixtures (import into a spec module) ---------------------------------------


@pytest.fixture(scope="session")
def upstream_keys(tmp_path_factory: pytest.TempPathFactory) -> Keys:
    directory = tmp_path_factory.mktemp("harness-keys")
    return Keys(
        make_key(directory, "upstream"),
        make_key(directory, "mirror"),
        make_key(directory, "other"),
    )


@pytest.fixture(scope="session")
def upstream_world(
    registry: str,
    ocx_binary: Path,
    upstream_keys: Keys,
    tmp_path_factory: pytest.TempPathFactory,
) -> UpstreamWorld:
    return build_world(
        registry, ocx_binary, upstream_keys, tmp_path_factory.mktemp("harness-world")
    )


@pytest.fixture()
def signed_upstream(
    upstream_world: UpstreamWorld, upstream_keys: Keys, ocx_binary: Path, tmp_path: Path
) -> Iterator[SignedUpstream]:
    """A `SignedUpstream` already published (packages `a` and `b`, signed with the upstream key)."""
    tree = tmp_path / "upstream-index"
    tree.mkdir()
    server = IndexServer(tree)
    upstream = SignedUpstream(
        upstream_world, upstream_keys, ocx_binary, tmp_path / "signed-upstream", server
    )
    upstream.work.mkdir()
    upstream.publish()
    yield upstream
    server.stop()
