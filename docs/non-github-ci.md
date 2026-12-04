<!-- doc_type: how-to -->
<!-- doc_tier: integration -->

# Run the pipeline without GitHub

`pipeline generate ci` renders GitHub Actions only. Any other system, such as cron, GitLab or Jenkins, reads [`plan.json`][ref-plan-json] and runs the same commands. These are `pipeline plan`, one `pipeline prepare` per unit, `pipeline sbom` per version that has an SBOM command, and `pipeline push`. Your own test step runs between them.

The [rendering rules][ref-plan-rules] say which unit runs where. The script below is a complete renderer for one host. The acceptance suite runs it.

The host must carry every runner label the plan names, for building (`legs.<p>.build.runner`) and for testing (`legs.<p>.runner`). The script checks them before it starts any unit. A cross build also needs the toolchain from [`build.toolchain`][ref-build-toolchain] or the host image.

```bash
--8<-- "test/fixtures/reference-pipeline.sh"
```

## Keep build and push credentials apart {#credentials}

On one host the split between build and push credentials holds only if you build it. The script does so with `BUILD_USER`. Keep these four requirements when you adapt it:

- Prepare, test and the SBOM command run without push credentials, as a separate OS user or in a disposable container.
- That user has no write path to the push user's `HOME`, credential store, `plan.json`, or any executable push runs (`ocx`, `ocx-mirror`).
- Each unit gets a fresh `CARGO_HOME` and `RUSTUP_HOME`, seeded from your config (`CARGO_SEED`), or a fresh container.
- `plan_sha256` is computed on the push side before any unit runs, as the script does with `PLAN_SHA256`.

The script creates the work, bundles, SBOM and JUnit directories in a temporary directory that the build user owns. The build user needs no write access to the directory that holds `plan.json`.

The cargo read token belongs in `BUILD_ENV`, the build user's environment, never in a `credentials.toml`. Behind a corporate network, see [corporate cargo registries][corporate-cargo].

## See also {#see-also}

- [`plan.json` reference][ref-plan-json]: the rendering rules each job follows.
- [Getting started][getting-started]: the GitHub path.

<!-- internal -->
[ref-plan-json]: ./reference/plan-json.md
[ref-plan-rules]: ./reference/plan-json.md#rendering-rules
[ref-build-toolchain]: ./reference/mirror-yml.md#build-toolchain
[corporate-cargo]: ./corporate-cargo.md
[getting-started]: ./getting-started.md
