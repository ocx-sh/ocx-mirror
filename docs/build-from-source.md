<!-- doc_type: how-to -->
<!-- doc_tier: integration -->

# Build a package from source

Mirror a tool whose upstream ships no binaries for your platforms by building it from source on a build leg. This page builds [zstd][zstd] with a script, and ends with the short cargo variant. Every key it uses is defined in the [`build` reference][ref-build] and the [`cargo` reference][ref-cargo].

You need a working [mirror repository][getting-started] and an ocx project (`ocx.toml`) next to the spec. Reading the build contract in the reference first is optional.

## 1. Write the spec {#spec}

A command build keeps the upstream source discovery you already know. The `assets` regex selects the **source** tarball, and the same regex sits under every platform key.

```yaml
--8<-- "tests/fixtures/docs-build-from-source-zstd.yml"
```

`metadata` and a non-empty `tests` list for every platform are required. The mirror fetches and verifies the source archive, extracts it, and runs your command. The result is packaged like any other bundle.

## 2. Write the recipe {#recipe}

The command runs from the spec directory with the process environment, minus credentials, plus these seven variables. The [command contract][ref-command-env] has the full rules.

| Variable | Meaning |
|---|---|
| `OCX_MIRROR_BUILD_SOURCE` | the extracted source, writable |
| `OCX_MIRROR_BUILD_WORK` | an empty scratch directory |
| `OCX_MIRROR_BUILD_OUTPUT` | an empty directory; what you install here is the package |
| `OCX_MIRROR_BUILD_VERSION` | the upstream version |
| `OCX_MIRROR_BUILD_PLATFORM` | the platform key, for example `linux/amd64+libc.musl` |
| `OCX_MIRROR_BUILD_PACKAGE` | the target repository |
| `OCX_MIRROR_BUILD_SBOM` | a file path that does not exist yet; optional CycloneDX output |

`OCX_MIRROR_BUILD_PLATFORM` names the **target**. The host may be another OS or architecture, so never infer the target from the host. A sketch of `recipes/zstd.py`:

<!-- doc-norun: a sketch, not a tested build, and the zig cross builds are unverified -->
```python
# /// script
# requires-python = ">=3.11"
# ///
import os, subprocess
from pathlib import Path

src = Path(os.environ["OCX_MIRROR_BUILD_SOURCE"])
out = os.environ["OCX_MIRROR_BUILD_OUTPUT"]
work = os.environ["OCX_MIRROR_BUILD_WORK"]
# zig target per platform key; the Windows build uses the GNU ABI.
zig = {"linux/amd64": "x86_64-linux-gnu", "linux/arm64": "aarch64-linux-gnu",
       "darwin/arm64": "aarch64-macos", "windows/amd64": "x86_64-windows-gnu"}[
    os.environ["OCX_MIRROR_BUILD_PLATFORM"]]
cc = f"zig cc -target {zig}"
subprocess.run(["cmake", "-S", str(src / "build/cmake"), "-B", work, "-G", "Ninja",
                "-DCMAKE_BUILD_TYPE=Release", f"-DCMAKE_INSTALL_PREFIX={out}"],
               check=True, env={**os.environ, "CC": cc})
subprocess.run(["cmake", "--build", work, "--target", "install"], check=True)
```
<!-- /doc-norun -->

The sketch shows the shape, not a tested build. That zig cross-builds zstd for the darwin and Windows targets, and that the darwin build links without a macOS SDK, are not verified. Replace the compiler wiring with what your project needs. A build whose output directory holds no regular file fails the task.

## 3. Provide the toolchain {#toolchain}

`build.toolchain` activates an ocx project group on the build leg. Put the build tools in a group of the `ocx.toml` the spec names:

<!-- doc-norun: the package identifiers and tags are illustrative, so pin your own -->
```toml
[group.build.tools]
zig   = "ocx.sh/ziglang/zig:0.14"
cmake = "ocx.sh/kitware/cmake:3"
ninja = "ocx.sh/ninja-build/ninja:1"
uv    = "ocx.sh/astral-sh/uv:0"
```
<!-- /doc-norun -->

The renderer runs the leg through `ocx exec`, so the project's `default` group must provide `ocx-mirror`. List `default` in `groups` when it does. The package identifiers are the fleet's. Check them and pin the tags to versions you have tried.

The build toolchain does not reach the test leg. That leg uses [`platforms.<p>.toolchain`][ref-platform-toolchain], so a build tool cannot hide a missing runtime file.

## 4. Attach an SBOM {#sbom}

`sbom:` needs a `sign:` block, because the mirror attests every SBOM with that signer. The spec above uses `sign: { keyless: {} }`.

With `sbom: {}` and no `sbom.command`, the recipe may write a CycloneDX JSON document to `OCX_MIRROR_BUILD_SBOM`. The mirror attests it as the package's SBOM. If the recipe writes nothing, the mirror warns and falls back to a minimal document naming the fetched source. That document describes an input, not the built package. [The SBOM rules][ref-build-sbom] cover `sbom.command`.

## 5. Override the build per OS {#per-os}

Windows and Unix scripts differ. When one script cannot serve every platform, replace the command for one platform:

```yaml
platforms:
  linux/amd64:   { runner: ubuntu-24.04 }
  windows/amd64:
    runner: windows-2025
    build:
      command: [pwsh, -File, recipes/build.ps1]
      toolchain: { project: ocx.toml, groups: [default, build-windows] }
```

A present field replaces the top-level one entirely, with no merge. See [build overrides][ref-platform-build].

## 6. Cross build on one Linux host {#cross}

The spec above already does it: `build.runner` puts every build leg on one Linux host, and each platform's test leg stays on its own `platforms.<p>.runner`. The platform key is always passed to the build as the target. The mirror supplies no cross toolchain and checks no host, so the build group or the runner image must provide it. The [build host resolution][ref-build-host] gives the exact order when you override one platform. Check the rendered hosts in `plan.json` under [`legs.<p>.build`][ref-plan-legs-build].

## 7. Build a crate instead {#cargo}

A crate needs no script. Set `source.type: cargo` and an optional `cargo:` block:

```yaml
--8<-- "tests/fixtures/docs-build-from-source-cargo.yml"
```

The build leg needs `rustup` on `PATH`. The mirror installs the channel itself. The spec sets `sbom: {}`, so the leg also needs `cargo-cyclonedx` on `PATH`. A leg without it exits 78. Provide both through `build.toolchain` or the runner image. On one host, never run two cargo prepares at once against one `RUSTUP_HOME`, because rustup does not serialize installs.

For a private registry, read [corporate cargo registries][corporate-cargo]. Field rules and Rust targets are in the [`cargo` reference][ref-cargo].

## See also {#see-also}

- [`build` reference][ref-build]: every key, the command contract and the shared-configuration table.
- [`plan.json` reference][ref-plan]: how a renderer sees build legs.
- [Corporate cargo registries][corporate-cargo].

<!-- external -->
[zstd]: https://github.com/facebook/zstd

<!-- internal -->
[getting-started]: ./getting-started.md
[corporate-cargo]: ./corporate-cargo.md
[ref-build]: ./reference/mirror-yml.md#build
[ref-cargo]: ./reference/mirror-yml.md#cargo
[ref-command-env]: ./reference/mirror-yml.md#build-command-env
[ref-build-host]: ./reference/mirror-yml.md#build-host
[ref-build-sbom]: ./reference/mirror-yml.md#build-sbom
[ref-platform-build]: ./reference/mirror-yml.md#platform-build
[ref-platform-toolchain]: ./reference/mirror-yml.md#platform-toolchain
[ref-plan]: ./reference/plan-json.md
[ref-plan-legs-build]: ./reference/plan-json.md#legs-build
