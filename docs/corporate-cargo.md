<!-- doc_type: how-to -->
<!-- doc_tier: integration -->

# Mirror crates behind a corporate network

Mirror a crate from a private or corporate cargo registry, through a proxy, an internal CA or a source replacement. The mirror's own fetches (the index and the `.crate` file) and cargo's dependency fetch use different settings, and this page sets each one. The spec keys are in the [`source.type: cargo` reference][ref-cargo-source].

You need a cargo spec from [build from source][build-from-source].

## 1. Point the spec at your index {#index}

`source.index` names the sparse index. `url_rewrite` redirects the `.crate` download host, for a registry that serves the index and the files from different hosts or through a mirror.

```yaml
source:
  type: cargo
  crate: internal-tool
  index: https://cargo.corp.example.com/index/
  url_rewrite: { from: "https://static.crates.io/", to: "https://cargo.corp.example.com/crates/" }
```

The index must be `https`. The environment variable `OCX_MIRROR_URL_REWRITE` sets the rewrite without editing the spec. See [`url_rewrite`][ref-url-rewrite].

## 2. Give the mirror its credential {#credentials}

The mirror reads the index and the `.crate` file with the credential for the **host it requests**. Set it as environment, with `<slug>` the host with every non-alphanumeric character replaced by `_`:

```sh
export OCX_AUTH_cargo_corp_example_com_USER=ci-mirror
export OCX_AUTH_cargo_corp_example_com_TOKEN=env://CARGO_READ_TOKEN
```

A netrc entry (`$NETRC`, else `~/.netrc`) with an exact `machine <host>` line is the fallback. Under `ocx exec`, which a build toolchain uses, `OCX_AUTH_*` is stripped from the child, so use netrc on a leg that has a toolchain. Never put a credential in the index URL. The variables are in the [environment reference][ref-ocx-auth].

## 3. Give cargo its read token {#cargo-token}

`cargo fetch` downloads the dependencies with cargo's own credentials. Put the **read-only** token in the build user's environment, for example `CARGO_REGISTRIES_CORP_TOKEN`, and scope it to the registry. Never write it to `credentials.toml`: the build then runs `cargo install --offline` with registry tokens removed from its environment, and a file would defeat that.

The token is visible to other code the build user runs, such as a `build.rs`. On GitLab, `CI_JOB_TOKEN` is also in every job. When the target registry is the project's own, restrict the job token's registry scope.

## 4. Replace the default source {#replace-with}

Dependencies come from the crate's packaged `Cargo.lock`, through cargo's default registry. Behind a firewall, redirect it in `$CARGO_HOME/config.toml` for the build user:

```toml
[source.crates-io]
replace-with = "corp"

[source.corp]
registry = "sparse+https://cargo.corp.example.com/index/"
```

The mirror builds with no `--index`, so your replacement stays in charge. A crate that ships its own `.cargo/config.toml` or `rust-toolchain` file cannot override it: the mirror does not unpack those, and it warns by name. It refuses with exit 78 when a directory above the build's source holds a `Cargo.toml` or a cargo config, so keep `--work-dir` outside any cargo project.

## 5. Trust your CA {#ca}

Set both variables. They are different knobs, and the mirror does not copy one into the other:

| Variable | Used by | Effect |
|---|---|---|
| `OCX_EXTRA_CA_CERTS` | the mirror's own fetches | adds roots to the bundled set |
| `CARGO_HTTP_CAINFO` | cargo and `cargo fetch` | **replaces** cargo's trust store |

Point `CARGO_HTTP_CAINFO` at a bundle that holds every root the registry and `static.rust-lang.org` need. Add `HTTPS_PROXY` for the mirror and `CARGO_HTTP_PROXY` for cargo, and `RUSTUP_DIST_SERVER` when rustup cannot reach the public dist server. See [`OCX_EXTRA_CA_CERTS`][ref-ca].

## See also {#see-also}

- [Build from source][build-from-source].
- [Run the pipeline without GitHub][non-github]: where the build user's environment goes.
- [Environment reference][ref-environment].

<!-- internal -->
[build-from-source]: ./build-from-source.md
[non-github]: ./non-github-ci.md#credentials
[ref-cargo-source]: ./reference/mirror-yml.md#cargo-source
[ref-url-rewrite]: ./reference/mirror-yml.md#url-rewrite
[ref-ocx-auth]: ./reference/environment.md#ocx-auth
[ref-ca]: ./reference/environment.md#ocx-extra-ca-certs
[ref-environment]: ./reference/environment.md
