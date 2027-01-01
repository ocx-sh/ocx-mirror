<!-- doc_type: reference -->

# registry.yml Reference

`registry.yml` describes a **whole-registry mirror**: it copies the OCI content of one or more upstream OCX indexes into a registry you control, and writes an index tree describing your copy. A machine configured against that tree resolves and installs every mirrored package without reaching the public internet.

It is consumed by `ocx-mirror registry sync`. One repository holds exactly one `registry.yml` — unlike [`mirror.yml`](mirror-yml.md), where a repository may hold many specs for many tools.

The two files describe different jobs. `mirror.yml` packages an upstream tool's release archives into an OCX package you publish. `registry.yml` copies packages someone else already published.

A source can copy a subset of an upstream index, check the upstream index signature, and serve a signed index of its own. Those keys are in [`tags` and `platforms`](#subsets), [the index keys](#index-keys) and [the signing keys](#signing-keys). What each combination serves is in [The served index](#the-served-index).

## Top-level keys {#top-level}

| Key | Type | Required | Purpose |
|-----|------|----------|---------|
| `kind` | string | Yes | Must be `registry`. Distinguishes this file from a `mirror.yml`. See [`kind`](#kind). |
| `target` | object | Yes | Destination registry and the repository **prefix** everything is written beneath. See [`target`](#target). |
| `output` | path | Yes | Directory the index tree is written into — one subtree per source. See [`output`](#output). |
| `destination` | string | Yes | Template deciding each package's destination repository. See [`destination`](#destination). |
| `rewrite_pointers` | boolean | No | `false` (default) keeps the upstream address in the published index; `true` re-homes it onto `target`. See [`rewrite_pointers`](#rewrite-pointers). |
| `publish_tags` | boolean | No | `true` (default) creates the upstream tag set at the destination; `false` pushes by digest only. See [`publish_tags`](#publish-tags). |
| `canonical_tags` | boolean | No | `true` (default) tags every copied manifest after its own digest, as `ocx package push` does. See [`canonical_tags`](#canonical-tags). |
| `sources` | array | Yes | Upstream indexes to mirror, at least one. See [`sources`](#sources). |
| `on_error` | string | No | `continue` (default) or `fail_fast`. See [`on_error`](#on-error). |
| `concurrency` | object | No | Blob copy limits and retry count. See [`concurrency`](#concurrency). |
| `resign` | object | No | Top-level only. Re-sign every copied package with the mirror's own identity. Absent means copy-over. See [`resign`](#resign-key). |
| `index_sign` | object | No | Top-level only. Sign every index the mirror derives. See [`index_sign`](#index-sign-key). |
| `index_expires_in_days` | integer | No | Top-level only. Lifetime of an index the mirror signs. Default 30. See [`index_expires_in_days`](#index-expires-in-days). |
| `unsigned_index` | boolean | No | Top-level only. `false` (default). `true` publishes a rewritten index without a signature. See [`unsigned_index`](#unsigned-index). |

`extends:` works the same way it does in `mirror.yml` — a base file is shallow-merged and the child's keys win.

Booleans are `true` or `false` (YAML 1.2). `yes`, `no`, `on`, `off`, `"true"` and `1` are refused at load with exit 65.

## `kind` {#kind}

```yaml
kind: registry
```

Mandatory, and the value must be exactly `registry`. It exists so that pointing a command at the wrong file gives you a sentence you can act on. Without it, feeding a `registry.yml` to a command expecting a `mirror.yml` reports `unknown field 'sources'` — technically true, and useless. The discriminator is read before anything else, so the error names the actual problem.

## `target` {#target}

```yaml
target:
  registry: artifactory.corp.example
  repository: ocx-mirror
```

`repository` here is a **prefix**, not a full repository path. Every package the mirror copies lands beneath it, at `<repository>/<expanded destination>`. In an Artifactory deployment this is your repo-key.

Both values are checked against the OCI naming grammar when the file loads, so a typo fails immediately rather than during a push hours later.

!!! warning "Artifactory must be an OCI-type repository"

    Create the destination as an **OCI** repository (Artifactory 7.74+), not a legacy Docker-type repo-key. A Docker-type repo-key accepts the login and then fails every upload with `unable to upload blob … unknown: Not Found`. Choosing OCI now avoids a repository migration later. Referrers support needs 7.90.1+.

## `output` {#output}

```yaml
output: ./public
```

A **parent directory**, not a template. Each source gets its own subtree beneath it, named by that source's [`as`](#sources) value:

```
public/
└── ocx.sh/
    ├── config.json
    ├── c/index.json
    ├── p/<namespace>/<package>.json
    └── p/<namespace>/<package>/o/sha256/
        ├── <hex>.json                  the image index each tag resolves to
        └── <hex>.md, <hex>.svg|.png    the README and logo the package's `desc` names
```

Serve `public/` with any static file server and point consumers at `https://<host>/ocx.sh`. Nothing but index content is ever written here — no lock files, no caches, no state. The tree is safe to commit to git and to rsync.

The README and logo are copied from the upstream tree, verified against the digests the package document names, so a catalog built over the mirror (`ocx-catalog build`) renders them the way the upstream catalog does. When upstream publishes a new description, the next run replaces them and removes the ones nothing names any more; the `.json` image indices are never removed.

The state a run *does* need — the source-catalog digest behind the no-op short-circuit below, and the index lock files — lives outside `output:` entirely, under `--cache-dir` (default `${XDG_CACHE_HOME:-~/.cache}/ocx-mirror`).

The `output:` directory must be writable by the mirror's user only. A tree another local user can write is unsupported.

A run that changes nothing rewrites nothing, leaving file contents *and* timestamps untouched, which is what makes a scheduled sync against a committed tree quiet rather than a source of empty commits.

## `sources` {#sources}

One entry per upstream index. At least one is required.

```yaml
sources:
  - registry: ocx.sh
    index: https://index.ocx.sh
    as: ocx.sh
    include: ["kubernetes/*", "hashicorp/*"]
    exclude: ["*/internal-*"]
    trusted_hosts: []
```

| Key | Type | Required | Purpose |
|-----|------|----------|---------|
| `registry` | string | Yes | The logical registry name this index publishes |
| `index` | URL | Yes | Where that index tree is served |
| `as` | string | No | Output subtree name and `{registry}` expansion. Defaults to `registry`. See below. |
| `include` | list | No | Glob patterns selecting packages. Empty means everything. |
| `exclude` | list | No | Glob patterns vetoing packages. Empty by default. |
| `trusted_hosts` | list | No | Hosts exempted from the source-side network guard. Empty by default. See [`trusted_hosts`](#trusted-hosts). |
| `tags` | list | No | Tag globs. A tag is copied when any glob matches. Absent means every tag. See [`tags` and `platforms`](#subsets). |
| `platforms` | list | No | Canonical platform strings such as `linux/amd64`. Absent means every platform. See [`tags` and `platforms`](#subsets). |
| `index_signature` | string | No | `off`, `warn` or `enforce`. How the upstream index signature is checked. See [the index keys](#index-keys). |
| `index_publishers` | list | No | Signers allowed to sign the upstream index, as `publishers` entries. See [the index keys](#index-keys). |
| `index_copy` | string | No | `derived` (default) or `verbatim`. Whether the upstream index is rebuilt or served unchanged. See [the index keys](#index-keys). |

`index` must not carry credentials. A URL of the form `https://user:pass@host/` is rejected when the file loads, because a failed fetch prints the URL and CI logs travel. Use the environment variables under [Authentication](#authentication).

`index` must also be fetched over `https`, unless its host is listed in that source's [`trusted_hosts`](#trusted-hosts). The index tree is this mirror's *control plane* — `c/index.json` and every root document name the package, `content` digest, and destination `repository` a run will copy — so an on-path attacker rewrites the whole plan by editing one plaintext response, and digest verification cannot catch it, because the digests arrive in the same tampered document. A plaintext source fails when the file loads:

```
'<scheme>' is a plaintext transport, and this source's index is the control plane naming every
package and digest the run copies; use https, or add '<host>' to this source's `trusted_hosts:`
```

### `as` — and why you cannot change it later {#as}

`as` does two jobs at once. It is the directory name beneath [`output`](#output), so it is part of the URL every consumer configures. It is also what `{registry}` expands to in [`destination`](#destination), so it is part of every destination repository path.

It must be a legal OCI path component. `ocx.sh` and `ghcr.io` qualify — dots are fine. `localhost:5001` does not, and is rejected with an error naming `as` as the thing to fix. It is never silently rewritten to make it fit.

!!! danger "`as` is immutable after the first publish"

    Changing it does two irreversible things at once:

    - **It renames the served subtree.** Every machine whose config names `<output>/<old>` stops resolving. Fixing that is a coordinated change across the whole fleet.
    - **It re-homes every destination repository**, because `{registry}` expands differently. The mirror copies everything again under the new paths, and the old repositories stay where they are — this tool never deletes. You pay for the storage twice and no run will ever clean it up.

    Pick the value once. If you genuinely must change it, treat it as a new mirror: new output directory, new destination prefix, fleet reconfiguration, and manual cleanup of the old repositories.

### `include` and `exclude` {#filters}

Globs match against the two-segment package name, `<namespace>/<package>`.

The only wildcard is `*`. There is no `**`, no `?`, and no `{a,b}` alternation — `include` is already a list, so write two entries instead of one brace expression. A pattern using an unsupported character is rejected when the file loads rather than silently matching nothing.

A package is mirrored when it matches **some** `include` **and no** `exclude`. Exclude always wins:

```yaml
include: ["kubernetes/*"]
exclude: ["kubernetes/internal-*"]   # excluded, despite matching the include
```

An empty or absent `include` means every package in the source catalog.

Against a signed upstream index, a filter without [`index_sign`](#index-sign-key) or [`unsigned_index: true`](#unsigned-index) is [the named break](#named-break), exit 78.

!!! note "Narrowing a filter does not remove anything"

    The mirror is append-only. Tightening `exclude` stops *future* copies; it does not delete what previous runs already wrote. To genuinely shrink a mirror, delete the output subtree and re-run — which re-copies from scratch. Registry-side content stays regardless.

### `tags` and `platforms` {#subsets}

```yaml
sources:
  - registry: ocx.sh
    index: https://index.ocx.sh
    include: ["kubernetes/*"]
    tags: ["1.*", "latest"]
    platforms: [linux/amd64, linux/arm64]
```

`tags` selects tags and `platforms` selects platforms. Both are optional, and an absent key selects everything. An empty list is refused when the file loads, because it would select nothing.

`tags` takes the same glob grammar as [`include`](#filters): `*` is the only wildcard. A glob with `**`, `?` or `{` is refused at load. A tag is copied when any glob matches. The match runs after the OCI tag legality filter.

`platforms` takes canonical platform strings. A string that does not parse as a platform is refused at load.

A platform matches a descriptor by the compatibility rule `ocx` itself uses to pick a platform. The rule is not an exact string match. `linux/arm64` does not select a `linux/arm64/v8` descriptor, because a descriptor that declares a variant needs a wanted platform that names it. A descriptor with `os.features` needs a wanted platform that lists them. A descriptor with no usable platform, such as an attestation or `unknown/unknown`, is never selected.

The filter matches the full platform string, `os.features` and variant included. An upstream whose entries are stamped `libc.glibc` needs `linux/amd64+libc.glibc`. Plain `linux/amd64` selects only entries with no features.

```yaml
platforms: [linux/amd64+libc.glibc, linux/arm64+libc.glibc]
```

**A tag subset copies by digest.** Each selected tag's manifest or image index is copied byte for byte. The written root lists only the selected tags, plus tags earlier runs recorded. The skip check compares against the selected tag set. A narrowed `tags` list does not trigger a re-copy on every run, and a widened one copies the new tags.

**A platform subset writes a new image index.** For a tag whose content is an image index, the mirror writes an image index holding only the descriptors whose platform matches. Descriptor bytes, annotations and order are unchanged. The mirror pushes it under that tag and the root points at its digest. A subset that leaves one descriptor is still an image index.

Every child manifest and its referrers are copied as they are without `platforms`. Referrers whose subject is the upstream image index are not copied, because that subject does not exist at the destination. Per-platform signatures and SBOM attestations still verify, because they sign the platform manifests.

The mirror never signs the new image index. Signing an image index on ghcr.io fails ([ocx-sh/ocx#694][ocx-issue-694]), and `ocx` verifies each platform separately.

A single manifest whose config names no platform stays, because `ocx` treats it as platform-agnostic.

**A subset that selects nothing is reported, never served empty.** Three outcomes, from the tag up to the source:

- A selected tag with no matching platform, or a single manifest outside `platforms`, is skipped. The run goes on. The package report counts it in `tags_skipped`, which is absent at zero.
- A package left with no tag is written nowhere: no root, no catalog entry, no description tag. A root an earlier run served stays as it was. If the package offers the wanted os and architecture and only `os.features` or the variant differ, the package fails with `subset_selects_nothing`, exit 78. The message names the filter, the entries the package offers and the fix. Otherwise the package is `excluded`, with the reason in `detail`. That is the intended exclusion of a whole-registry mirror: a darwin-only tool under `platforms: [linux/amd64]`, or a package with no tag matching `tags`.
- A source with `tags` or `platforms` where no package copied or was already current fails with `subset_selects_nothing`, exit 78. Nothing is published, and the served tree is as it was. One exception: `unsigned_index: true` has already removed a served signature. The source then reports `served_index: derived_unsigned`. A source whose filters leave no package at all, through an empty catalog or `include` and `exclude`, fails the same way. Under `on_error: continue` the process exits 1, under `--fail-fast` it exits 78.

`include` and `exclude` keep their behavior. Under `--dry-run` the platform subset is not evaluated, so a dry run does not report these outcomes.

A source with `platforms` walks every selected tag again on each run. The destination holds the subset's digests and the upstream does not, so the two cannot be compared. The copy checks which blobs exist and pushes nothing that is already there, so the cost is registry reads.

**Both keys rewrite the index.** The upstream signature cannot cover an index that lists fewer tags or points at a new image index. A source that sets either key therefore needs [`index_sign`](#index-sign-key) or [`unsigned_index: true`](#unsigned-index). Without one, the source is refused with exit 78 whatever the upstream. See [The served index](#the-served-index).

### `trusted_hosts` {#trusted-hosts}

Upstream index documents tell the mirror which registry actually holds each package's bytes. That pointer is data authored by someone else, so before dialling it the mirror refuses private, loopback, link-local and carrier-NAT addresses — otherwise a hostile or compromised index could aim the mirror at your internal network and have it fetch with your credentials.

If a legitimate upstream index points at a registry on a private address, list that host here to allow it:

```yaml
trusted_hosts: ["registry.internal.example"]
```

This guard is **source-side only**. Your own [`target`](#target) registry is not checked against it, which is why an Artifactory on an RFC1918 address works with no configuration: the destination is something you wrote in this file, not something an upstream document told the mirror to contact.

The same list is also the exemption for `index`'s own `https`-only rule above — one list, one decision for both concerns. It is what lets the acceptance harness point `index:` at `http://localhost:5001`.

It is one decision more: a source-pull credential is attached only to the source's own `registry` host and to the hosts listed here. When a root's pointer names some other physical host, the mirror pulls from it **anonymously** rather than sending a credential resolved for a lookalike name — so a compromised index that redirects a package's bytes to an attacker-controlled host it spelled to collide with one of yours never receives your token. List a host here to both reach it and pull from it authenticated.

### The index keys {#index-keys}

Three source keys control how the mirror treats the upstream index and what it serves for that source.

| Key | Values | Default | Meaning |
|---|---|---|---|
| `index_signature` | `off`, `warn`, `enforce` | `warn` when a signer list exists, else `off` | How the upstream index signature is checked. `warn` and `enforce` need a signer list. |
| `index_publishers` | list of `publishers` entries | The built-in list for registry `ocx.sh`, else none | Signers allowed to sign the upstream index. |
| `index_copy` | `derived`, `verbatim` | `derived` | `verbatim` serves the upstream's index byte for byte. |

`index_signature` and `index_publishers` take the same values and defaults as `index_signature` and `index_publishers` under `[registries."<name>"]` in the `ocx` [configuration][ocx-config-index-signature]. A signer list exists when the source sets `index_publishers` or its registry has a built-in list. Only `ocx.sh` has one.

`index_publishers` must be a list of objects. Each entry is a `key` entry with `key_pem`, or a `keyless` entry with `oidc_issuer` and one of `identity`, `identity_regexp` or `claims`. A keyless entry may add a `sigstore` field naming an instance table of the sync host's `config.toml`. The mirror judges an entry when the check runs, and checks only its shape at load. An empty list counts as no list.

`index_copy: derived` rebuilds the index from what the run copied. `index_copy: verbatim` serves the upstream's `c/index.json`, its signature and its roots unchanged. Verbatim mode has its own [section](#verbatim-mode) and its own [load-time rules](#load-time-rules). It is not available for a source that filters, subsets or re-signs.

The mirror always applies the index expiry rules. `index_expiry = "ignore"` has no mirror equivalent.

## `destination` {#destination}

```yaml
destination: "{registry}/{namespace}/{package}"
```

Plain text substitution — no expressions, no conditionals, no functions. Five placeholders are defined:

| Placeholder | Expands to |
|---|---|
| `{registry}` | the source's [`as`](#as) value |
| `{namespace}` | the first segment of the package name |
| `{package}` | the second segment |
| `{upstream_host}` | the registry host the package's index root points at, e.g. `ghcr.io` |
| `{upstream_repository}` | the repository path under that host, e.g. `ocx-contrib/charmbracelet/gum` |

Anything else in braces is an error at load time. The result is appended to `target.repository`, so a package `kubernetes/kubectl` from a source with `as: ocx.sh` lands at `artifactory.corp.example/ocx-mirror/ocx.sh/kubernetes/kubectl`.

`{registry}` is **required when more than one source is configured** — without it, two sources publishing the same package name would collide. A single-source spec may omit it. Adding a second source to a spec that omits it turns that spec invalid, which is the point. `{upstream_repository}` satisfies the same requirement: the destination is then keyed by upstream identity, so two sources meeting on one repository named the *same upstream package* and the second copy is a duplicate rather than an overwrite.

### The upstream placeholders {#upstream-placeholders}

The catalog key and the upstream repository are **not the same string**. `ocx.sh` publishes `charmbracelet/gum` whose root points at `ghcr.io/ocx-contrib/charmbracelet/gum` — a different namespace, and one segment longer.

That difference decides whether a [preserve-pointer](#rewrite-pointers) mirror is reachable at all. A client resolving a preserved root asks ocx's `[mirrors]` map, which rewrites the reference to `<path_prefix>/<upstream repository>` and nothing else. So the landing path must **end in the upstream repository**, or no `path_prefix` an operator could write resolves to it:

```yaml
destination: "{upstream_host}/{upstream_repository}"
```

```title="artifactory.corp.example/ocx-mirror/ghcr.io/ocx-contrib/charmbracelet/gum"
```

The `{upstream_host}` segment is what makes one prefix hold several upstream registries side by side, each with its own `[mirrors]` entry pointing one level deeper. Mirroring a single upstream host needs only `{upstream_repository}`.

These two are read from each package's **root document**, which the catalog does not carry — so unlike the other three they are expanded per package during the copy, not in the pre-flight. Two consequences:

- A destination collision between two such packages is not reported in the pre-flight, because the landing path is not known until each root is fetched. It cannot become a silent overwrite: a destination ending in `{upstream_repository}` is keyed by upstream identity, so two keys reaching one repository named the *same* upstream package (a duplicate copy, not two packages fighting over one path). `{upstream_host}` used without `{upstream_repository}` is only accepted as a single-source disambiguator — with more than one source the template must carry `{registry}` or `{upstream_repository}` (see below) — and within one source the catalog keys are already distinct.
- An upstream host carrying a **port** (`registry.internal:5000`) is not a legal OCI path component. The composition is refused for that package, with the offending path in the message. It is not slugged into one — a `:` → `_` mapping would be an identity every consumer of the mirror would then have to know.

For the three placeholders resolved in the pre-flight (`{registry}`, `{namespace}`, `{package}`), two packages that would expand to the same destination are refused before anything is copied, with both package names in the error.

**Expansion is refused, never repaired.** A package name that does not fit the OCI grammar — uppercase letters, a `..` segment, whitespace, a colon — fails the run instead of being lowercased, slugified or path-cleaned. Silently normalising would let two distinct upstream names collide at one destination, and a `..` segment would write outside the prefix you configured. You get an error naming the offending name.

!!! danger "Editing `destination` after the first publish re-homes everything"

    Same one-way door as [`as`](#as), for the same reason. The next run copies every package again under the new paths and leaves the old repositories behind forever. Under [`rewrite_pointers: true`](#rewrite-pointers) the mirror warns when it notices that a package's recorded destination no longer matches what the current template produces — but the warning arrives after the template already changed, so treat the template as fixed once you have published.

!!! danger "`{upstream_repository}` inherits the upstream's moves too"

    With `{upstream_repository}` in the template you do not own the whole landing path — the tail is whatever repository the upstream's root document names. If the upstream **relocates** a package (its root starts pointing at a different repository), the mirror lands it at a *new* destination and leaves the old one behind, exactly as an edit to your own template would — except you did not change anything. Under [`rewrite_pointers: true`](#rewrite-pointers) the destination-drift warning still fires; under preserve (the default) it does not, because the recorded pointer *is* the upstream one and there is nothing to compare it against. If a stable landing path matters more than following the upstream's layout, key on `{registry}`/`{namespace}`/`{package}` instead.

## `rewrite_pointers` {#rewrite-pointers}

```yaml
rewrite_pointers: false   # the default
```

Governs one thing only: **the address the published index names**. It has no effect on what is copied or where it lands — `target` and `destination` decide that under either value.

There are two ways to point a fleet at a mirror, and this key chooses between them.

=== "`false` — preserve (default)"

    The mirrored index keeps naming the upstream host. Clients reach your copy through ocx's own [`[mirrors]`][ocx-mirrors] map, which rewrites transport and nothing else:

    ```toml
    [registries."ocx.sh"]
    index = "https://pages.corp.example/ocx.sh"

    # Keyed by the host the package roots name — NOT by the index name above.
    [mirrors."ghcr.io"]
    registry = "https://artifactory.corp.example/ocx-mirror/ghcr.io"
    ```

    That `registry` value has to resolve to where the copy actually landed, which is what [`{upstream_host}`/`{upstream_repository}`](#upstream-placeholders) in `destination` is for. A template over `{namespace}`/`{package}` lands the copy under the *catalog* key, which no `[mirrors]` prefix reaches; the mirror warns per package when it notices.

    Package identity, digests and cache paths stay keyed to `ocx.sh`. A machine that later loses the mirror entry falls back to upstream and finds the same content under the same names, and a package pinned by digest resolves identically either way. This is the shape an Artifactory or Nexus remote repository already implements, which is why it is the default.

=== "`true` — rewrite"

    Every mirrored root is rewritten to point at `target`, so the tree is self-describing and a client needs no `[mirrors]` entry:

    ```toml
    [registries."ocx.sh"]
    index = "https://pages.corp.example/ocx.sh"
    ```

    The cost is that every package is re-homed onto your host. The mirror becomes the only address the fleet knows for that content, and going back means republishing every root.

**Under the default, the landing path must be reachable through your `[mirrors]` prefix.** A client asks the mirror for `<path_prefix>/<upstream repository>` — nothing else — so the path your template produces has to *end* in the upstream repository. Both of these work:

| `target.repository` + `destination` | Landing path | `registry = ".../<prefix>"` |
|---|---|---|
| `ocx-mirror` + `{namespace}/{package}` | `ocx-mirror/kubernetes/kubectl` | `ocx-mirror` |
| `ocx-mirror` + `{registry}/{namespace}/{package}` | `ocx-mirror/ocx.sh/kubernetes/kubectl` | `ocx-mirror/ocx.sh` |

The mirror warns per package when the two provably cannot agree — when the landing path does not end in the upstream repository, so that no prefix value resolves one to the other. It warns rather than refuses: the copy is still valid, and the mismatch may be intentional if you run a rewriting proxy in front.

## `on_error` {#on-error}

```yaml
on_error: continue   # or: fail_fast
```

Governs what happens when **one package** fails — a manifest that will not pull, a digest mismatch, a rejected push.

- `continue` (default) counts the failure, reports it in the summary, and carries on. The run exits non-zero if anything failed. One broken package does not abort 120 healthy ones.
- `fail_fast` stops at the first failed package.

`--fail-fast` on the command line overrides the file.

**It does not govern everything.** If the destination registry answers a query with something that is not a definite yes or no — a 503, a timeout, an authentication failure — the whole run aborts immediately under either setting. The mirror decides whether to upload a blob by asking the destination whether it already has it; an answer it cannot trust must never be read as "absent", or a flaky link would re-upload the entire catalog. The same applies to an unreachable source index.

## `publish_tags` {#publish-tags}

```yaml
publish_tags: true   # the default
```

Whether the copy creates the upstream tag set at the destination, or pushes the content and leaves it addressable by digest alone.

A client resolving through the mirrored index never reads a destination tag — the index root maps every tag to a `content` digest and the pull is by digest — so the tags exist for humans, for tools that address the registry directly, and **to keep the content referenced**.

!!! danger "An untagged manifest is garbage-collectable"

    That last job is why this defaults on and is not merely a performance knob. An untagged manifest is unreferenced, and a registry is free to collect it: zot does by default, and an Artifactory cleanup policy can be configured to. `publish_tags: false` on such a destination publishes an index naming content the registry may delete underneath it. Turn it off only when the destination keeps untagged manifests — or leave [`canonical_tags`](#canonical-tags) on, which keeps every manifest referenced by its own digest tag.

Turn it off when the destination keeps untagged manifests and the tag set is large: one tag is one `PUT`, and an ocx package routinely carries two or three cascade tags per version.

Flipping `true` → `false` on an existing mirror deletes nothing: tags previous runs created stay at whatever they last pointed to and are never updated again, which is its own kind of stale. Treat the value as fixed once published, like `destination`.

## `canonical_tags` {#canonical-tags}

```yaml
canonical_tags: true   # the default
```

Whether every copied manifest also gets its own `sha256.<hex>` tag at the destination — the tag `ocx package push` writes for exactly this purpose (a `.` where the digest has `:`, because an OCI tag cannot contain `:`).

These are ocx's registry-side deletion safety net: a manifest tagged after its own digest cannot be orphaned by a stray delete of a rolling or cascade tag, so a digest a lock pins stays reachable. They are *reserved* tags, filtered out of an index root's `tags{}`, so nothing in the published tag set names them — a mirror copying that set faithfully would create none of them. `ghcr.io/ocx-sh/ocx/cli` carries 54 of them against 21 version tags.

Turning it off saves one `PUT` per distinct manifest and leaves every platform manifest at the destination reachable only through the index naming it. Pair `false` with `publish_tags: false` only on a destination you know keeps untagged manifests.

!!! warning "No backfill"

    A package already fully mirrored is skipped whole, so turning this on later adds nothing to it. To backfill one package, delete its root from the output tree (`rm <output>/<as>/p/<namespace>/<package>.json`) and re-run — the content is already at the destination, so the re-copy costs the manifest `PUT`s alone.

## `concurrency` {#concurrency}

```yaml
concurrency:
  max_blobs: 4
  max_packages: 4
  max_retries: 3
```

| Key | Type | Default | Purpose |
|---|---|---|---|
| `max_blobs` | integer | 4 | How many blobs are copied at once, across the whole run |
| `max_packages` | integer | 4 | How many packages are copied at once within one source |
| `max_retries` | integer | 3 | Extra attempts after a rate-limit response |

`max_blobs` defaults to 4 because each in-flight blob is held in memory while it is verified. Some published assets exceed 200 MB, so raising this raises peak memory roughly in proportion. Lower it on a small runner; raise it only if you know your largest blob.

`max_packages` does **not** move that memory ceiling: the blob pool is shared by the whole run, so `max_blobs × largest blob` holds at any package width. What it multiplies is round trips in flight — most of a package's wall-clock is latency against the two registries, not bandwidth, which makes this the knob that matters on a catalog of hundreds. The report stays in catalog order at any width. `--fail-fast` forces it to 1: that flag promises nothing is copied after the first failure, and only a sequential pass can keep that promise.

Retries are reactive: they fire only on an HTTP 429 from a pull or a push, backing off from one second and doubling on each attempt up to a thirty-second cap — deterministic, no jitter. The registry's `Retry-After` header is not read; the doubling ladder stands in for it. There is no proactive throttle.

One more refusal is retried, with the same `max_retries` and backoff: a manifest push or the finalising blob upload that answers `403` with `permission_denied: write_package`, but only for a destination repository that already accepted a write in this run. A credential that never wrote successfully gets no retry and fails on its first push. The rule exists because GHCR refuses single writes intermittently; the cause is not known. Each retry is logged as a warning naming the repository, the digest or tag, and the attempt.

## Signing keys {#signing-keys}

Four top-level keys control signing. They apply to every source of the spec. `resign`, `index_sign`, `index_expires_in_days` and `unsigned_index` are not per-source keys: under a source, each is refused as an unknown field.

```yaml
index_sign:
  key: env://MIRROR_INDEX_KEY
index_expires_in_days: 30
unsigned_index: false
resign:
  sign:
    key: env://MIRROR_PACKAGE_KEY
  publisher:
    kind: key
    key_pem: |
      -----BEGIN PUBLIC KEY-----
      ...
      -----END PUBLIC KEY-----
```

### `resign` {#resign-key}

Opt-in re-signing of every copied package. Absent means copy-over, which keeps the upstream signatures byte for byte.

| Field | Type | Meaning |
|---|---|---|
| `sign` | object | The mirror's signing identity. Same shape and rules as [`sign:` in `mirror.yml`][ref-mirror-yml-sign]. |
| `publisher` | object | The `publishers` entry appended to each copied root. |

Keyless identity is a property of the CI run and cannot be derived offline, so the operator states it in `publisher`. After signing, the mirror verifies its own new signature against `publisher` and fails the package when they do not match.

`resign` needs `index_signature: enforce` on every source. See [Verification and re-signing](#resign).

### `index_sign` {#index-sign-key}

The mirror signs every index it derives, for every source of the spec. The value has the `sign:` shape of `mirror.yml`, either `keyless:` or `key:`. The secret fields follow the rules of that block, which accept `env://` and `file://` references.

The mirror runs `ocx index sign` on the staged subtree. The signature attests what the mirror serves. See [Mirror-signed mode](#mirror-signed).

### `index_expires_in_days` {#index-expires-in-days}

Integer from 1 to 366. Default 30. The value is passed to `ocx index sign --expires-in <n>d`. It needs `index_sign`.

### `unsigned_index` {#unsigned-index}

Boolean, default `false`. `true` publishes a rewritten index without a signature, even when the upstream's index was signed. It is the deliberate alternative to `index_sign`. See [Derived and unsigned](#derived-unsigned).

### Load-time rules {#load-time-rules}

The file is refused when it loads, with exit 65, in each of these cases.

- `index_copy: verbatim` together with `include`, `exclude`, `tags`, `platforms`, `rewrite_pointers: true`, `resign` or `unsigned_index: true`. Each of those rewrites the index, so the upstream signature could not cover it.
- `index_copy: verbatim` on any source of a spec that sets `index_sign`. Both would write `c/index.json.sigstore.json`.
- `index_copy: verbatim` where the upstream check cannot run. That is `index_signature: off`, or a registry with no signer list, no `index_publishers` and no built-in list.
- `index_sign` together with `unsigned_index: true`.
- `index_expires_in_days` without `index_sign`, or outside 1 to 366.
- `resign.publisher` that is not a usable `publishers` entry.
- `resign` when any source has an `index_signature` other than `enforce`.
- `index_signature: enforce` or `index_signature: warn` on a source whose registry has no built-in signer list and that sets no `index_publishers`. Add `index_publishers`, or set `index_signature: off`.
- `index_publishers` that is not a list of objects.
- An empty `tags` or `platforms` list, a `tags` glob with `**`, `?` or `{`, or a platform string that does not parse.
- A `sign:` block under `index_sign` or `resign` that breaks a rule of [`sign:` in `mirror.yml`][ref-mirror-yml-sign], such as a literal secret. Here the refusal exits 65, not 64.

Load-time rejections use the same exit 65 as every other spec error. Refusals decided against the upstream or the served tree, such as [the named break](#named-break), exit 78.

## Authentication {#authentication}

**No credentials belong in this file.** Any credential-shaped key — `password`, `token`, `username`, `auth`, `credentials`, `secret`, `api_key` — is refused when the file loads, at any nesting depth, including in a file it `extends`. The error names the key and the environment variable to use instead, and never prints the value.

Credentials come from the environment, resolved in this order:

1. `OCX_AUTH_<slug>_TYPE`, `OCX_AUTH_<slug>_USER`, `OCX_AUTH_<slug>_TOKEN`
2. the Docker credential store
3. anonymous

`<slug>` is derived from the registry host. This is the same mechanism `ocx` itself uses, so a machine already able to pull from a registry can already push to it.

**Secret references.** `OCX_AUTH_<slug>_USER` and `OCX_AUTH_<slug>_TOKEN` take a literal value or a reference: `file://<absolute path>`, `env://<NAME>` or `plain://<text>`. A reference that cannot be resolved fails the request. The mirror never falls back to `netrc` or anonymous access, because that would send a different identity than the one you configured. The reference grammar has three failure codes:

- 78 (config error): the reference grammar is refused. Examples are a relative `file://` path and an `env://` name that points at the variable itself.
- 74 (I/O error): the source has nothing to read. Examples are an unset or empty `env://` target and a `file://` path that is missing, unreadable, not a regular file, or empty.
- 65 (data error): the referenced file is larger than 64 KiB or is not UTF-8.

The exit code depends on the command and the ladder that raised the failure.

- **OCI credential ladder** (`registry sync` for source and destination, `package pipeline sign` for the destination): an unresolvable reference aborts the command with its own code, 78, 74 or 65. Every other failure on this ladder is logged as a warning and the pull goes on anonymously. That includes an unknown or half-configured `OCX_AUTH_<slug>_TYPE` and a Docker credential-store failure.
- **Host-keyed HTTP ladder, `dist sync` manifest and installer fetch**: an unresolvable reference aborts the run with 78, 74 or 65. An unknown or half-configured `TYPE` aborts it with 64 (usage error).
- **Host-keyed HTTP ladder, `dist sync` archive downloads**: an unresolvable reference fails that archive's row. The other archives still run. The command exits 1 and publishes no manifest.
- **Other commands** report the failure under their own exit code. A binary download during `package sync` or `package pipeline prepare` exits 1, and so does `package pipeline describe`. `source.type: pypi` index discovery exits 69.

A literal value that begins with `file://`, `env://` or `plain://` must be written as `plain://<value>`. These prefixes match without regard to ASCII case. The content of a referenced file or variable is used as-is and is never parsed as a reference again. For a `file://` reference, the mirror strips one leading UTF-8 BOM and the trailing CR and LF characters.

For a **source pull**, the host whose slug is looked up is the *physical* registry a package's index root points at, not the source's `registry`/`as` name — the bytes live where the pointer says. A credential is resolved only when that physical host is the source's own `registry` or one of its [`trusted_hosts`](#trusted-hosts); any other host is pulled anonymously (see [`trusted_hosts`](#trusted-hosts)).

## A corporate mirror, end to end {#example}

Mirror two upstream namespaces into an Artifactory OCI repository, and serve the resulting index from the same repository's Pages site.

```yaml
kind: registry

target:
  registry: artifactory.corp.example
  repository: ocx-mirror

output: ./public

destination: "{registry}/{namespace}/{package}"

on_error: continue

sources:
  - registry: ocx.sh
    index: https://index.ocx.sh
    as: ocx.sh
    include:
      - "kubernetes/*"
      - "hashicorp/*"
```

Run it:

```sh
ocx-mirror registry sync
```

Consumers point at the published tree, and at the registry holding the copy:

```toml
[registries."ocx.sh"]
index = "https://pages.corp.example/ocx.sh"

[mirrors."ocx.sh"]
registry = "https://artifactory.corp.example/ocx-mirror/ocx.sh"
```

The `[mirrors]` prefix ends in `ocx.sh` because the `destination` template above starts with `{registry}`. Drop `{registry}` from the template — legal for a single-source spec — and the prefix is `ocx-mirror` alone.

Set [`rewrite_pointers: true`](#rewrite-pointers) instead and the `[mirrors]` entry is unnecessary: the index then names `artifactory.corp.example` directly, at the cost of re-homing every package onto it.

### The CI job {#ci}

There is no workflow generator for this verb, deliberately — you run one command, in whatever CI you already have. A scheduled GitHub Actions job is four steps:

```yaml
name: mirror
on:
  schedule: [{ cron: "0 3 * * *" }]
  workflow_dispatch:

concurrency:
  group: registry-mirror
  cancel-in-progress: false

jobs:
  sync:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: ocx-sh/setup-ocx@v1
      - run: ocx-mirror registry sync
        env:
          OCX_AUTH_ARTIFACTORY_CORP_EXAMPLE_USER: ${{ secrets.MIRROR_USER }}
          OCX_AUTH_ARTIFACTORY_CORP_EXAMPLE_TOKEN: ${{ secrets.MIRROR_TOKEN }}
      - run: |
          git add public
          git diff --cached --quiet || git commit -m "mirror: sync"
          git push
```

The same three lines work unchanged in GitLab CI, Jenkins, or a cron box with a deploy key.

!!! warning "The `concurrency:` group is your responsibility"

    Every run takes an exclusive lock on its output tree, kept in the cache directory. A second run that shares the output and the cache directory waits 60 seconds for it and then fails with exit 74. Two runs with different cache directories share no lock, and they will race on individual package documents.

    Whatever CI system you use, make sure a second run cannot start while the first is going. The `concurrency:` block above does this on GitHub Actions. Keep `cancel-in-progress: false`, because a mirror run must finish and not be killed halfway.

## Running it {#running}

```sh
ocx-mirror registry sync [SPEC]
```

`SPEC` defaults to `./registry.yml`. Every flag is listed in the [CLI reference][cli-registry-sync].

Every run prints a summary line, including a run that did nothing:

```
121 total, 0 copied, 121 skipped, 0 failed
```

Silence would be indistinguishable from a job that never started.

### What a re-run does {#incremental}

A package is skipped only when the mirror can confirm it is fully present: its document exists, every upstream tag is recorded against the same content, the catalog agrees, and every package-level field — the description among them — matches what upstream serves. Anything else is re-copied — and re-copying is cheap, because every blob already at the destination is skipped after a single query. A new README or logo upstream therefore reaches the mirror on the next run even when no tag moved.

Before checking packages individually, each source gets a cheaper test first: if the source's catalog is byte-identical to the last fully successful run **and** nothing new has been added to `include:`, the whole source is skipped in one request and the run prints `<as>: unchanged since the last run — nothing to compare` instead of a package table. Only a source that fails this test falls through to the per-package check above.

That is also the repair mechanism. A run interrupted halfway leaves content at the destination that nothing points at yet, which is harmless to consumers; the next run finishes the job. A package only becomes visible in the index after every byte it names is confirmed at the destination, so consumers never see a package that is not fully there.

### Recovering a damaged tree {#repair}

If the index tree's catalog is wrong — hand-edited, drifted from the package documents beside it, or the catalog file itself is corrupt:

```sh
ocx-mirror registry sync --repair-catalog
```

This rebuilds `c/index.json` from the package documents already on disk under `p/`. On a tree that holds a signed index it refuses, see [Repairing a signed tree](#repair-signed). It is not part of a normal run: it walks every package in the tree, including ones your current filters exclude. Reach for it when the catalog is the problem, not on a schedule.

!!! warning "A truncated or unparseable package document defeats `--repair-catalog` — delete it instead"

    `--repair-catalog` reads every package document under `p/` to rebuild the catalog, and a single one it cannot parse aborts the whole rebuild before any entry is corrected — healthy packages included. An ordinary `registry sync` run does no better: it fails only that one package, permanently, since nothing in a normal run rewrites a document that is already on disk. The only recovery is to delete the damaged `p/<namespace>/<package>.json` file by hand. The next `registry sync` run then re-copies that package from the source and writes a fresh document in its place — `--repair-catalog` alone does not fetch anything, so it cannot restore a document that is gone.

### Seeing what a run would do {#dry-run}

```sh
ocx-mirror registry sync --dry-run
```

Reports the packages that would be copied and the number of bytes that would transfer, and copies nothing. The byte figure is not an estimate: it asks the destination which blobs it is missing and sums their recorded sizes.

## The served index {#the-served-index}

Every source's subtree under `output:` holds an index: `c/index.json` and the roots it lists. An upstream that signs its index also serves `c/index.json.sigstore.json` beside it. That signature covers the upstream's bytes and nothing else.

A mirror that filters, subsets or re-signs writes an index with different bytes. The upstream signature cannot cover them. One rule decides, per source and per run, what the source serves. Its inputs are the upstream index check, the spec and the state of the served tree.

The production `ocx.sh` index is unsigned today. An `ocx.sh` source still runs the check, at `warn`, and reports `unsigned`. Until the index is signed, neither [the named break](#named-break) nor a refusal from the opt-in modes can fire for it.

### The upstream index check {#upstream-index-check}

After fetching `c/index.json`, the mirror fetches `c/index.json.sigstore.json` from the same base. The fetch outcome comes from the HTTP answer alone.

| Answer | Outcome |
|---|---|
| 404 | Absent |
| 200 | Present, then judged |
| Anything else after three probe attempts with backoff (`max_retries` does not apply) | `Unreachable` |

Only 404 means absent. Any 200 counts as present, so a host that answers a missing file with a 200 HTML page makes the upstream look signed: the named break fires and `off` reports `unchecked_present`. Such a host must answer 404 for an absent signature. A 410 or a 500 is `Unreachable`, never read as absent. A signature body over its size cap is a bad signature, not an unreachable one.

The probe also runs under `index_signature: off`. `off` skips verification, not the probe, because [the named break](#named-break) needs to know whether the upstream is signed.

A present signature is judged against the source's signer list, which is `index_publishers` or the built-in list for `ocx.sh`. The public Sigstore instance is used unless an entry names another through its `sigstore` field. The instance table comes from the sync host's `config.toml`. An entry that names an instance with no trusted root there matches nothing, and it makes no network request.

| Judgement | `enforce` | `warn` | `off` |
|---|---|---|---|
| Absent | Fails, 79 `upstream_index_signature_absent` | `unsigned`, warning | `unchecked_absent` |
| Verified | `verified` | `verified` | `unchecked_present`, not judged |
| Invalid: bad bytes, wrong predicate type, wrong registry, malformed `expires`, more than 400 days ahead | Fails, 65 `upstream_index_invalid` | `refuted`, warning | `unchecked_present` |
| Signer not listed | Fails, 77 `index_signer_not_listed` | `refuted`, warning | `unchecked_present` |
| Signer list unrecognized | Fails, 82 `upstream_index_signers_unrecognized` | `refuted`, warning | `unchecked_present` |
| Expired | Fails, 81 `upstream_index_expired` | `refuted`, warning | `unchecked_present` |
| Rolled back | Fails, 65 `upstream_index_rolled_back` | `refuted`, warning | `unchecked_present` |

A refuted signature fails the source with its code when the source would serve a verbatim or mirror-signed index. The mirror never republishes a refuted index in an opt-in mode. For a derived unsigned index under `warn`, the warning is all. The mirror then republishes no signature.

`Unreachable` is placed by the spec's shape. A source that sets none of the keys `index_signature`, `index_publishers`, `index_copy`, `index_sign`, `unsigned_index`, `index_expires_in_days`, `tags`, `platforms` and `resign` has the legacy spec shape, the shape of a spec written before those keys existed. Presence decides, not the value, for `index_copy` and `unsigned_index`: `index_copy: derived` and `unsigned_index: false` count as new keys, and `index_copy: unset` and `unsigned_index: null` are refused at load. The other keys (`tags`, `platforms`, `index_signature`, `index_publishers`, `index_sign`, `resign`, `index_expires_in_days`) read an explicit `null` as absent. For a source of the legacy shape, an unreachable probe warns and the sync proceeds as it always did. A source with any of those keys fails with 69 `upstream_index_unreachable` before any write, and its served tree stays untouched.

Each fetched root is also checked against its catalog entry. The sha256 of the root bytes must equal the entry, and the catalog must list the root. A mismatch is a warning for a source with the legacy spec shape. For a source with any new key, or under `enforce`, it fails that package with 65 `root_catalog_mismatch`.

A source that fails at source level here writes nothing to the registry or the served tree.

### What a source serves {#served-index-rule}

Before the table, three decisions apply in order.

- An unreachable probe is placed by spec shape, as above.
- Under `enforce`, any outcome but a verified signature refuses the source. An absent signature is 79 and a refutation keeps its own code.
- `resign` without a verified upstream under `enforce` refuses the source with 78 `resign_unverified`.

Then the first matching row wins.

| # | Condition | Served index |
|---|---|---|
| 0 | The signature is refuted and row 1 or 3 would apply | Refused with the refutation's code. Nothing is written. |
| 1 | `index_sign` is set | [Mirror-signed](#mirror-signed) |
| 2 | `index_copy: verbatim`, the upstream signature is absent and the served tree is signed | Refused, 78 `index_downgrade`. Nothing is written. |
| 3 | `index_copy: verbatim` | [Verbatim](#verbatim-mode) when the run copied everything. Otherwise the subtree stays as it was and the source fails with 1 `verbatim_incomplete`. The upstream must be `verified` or `unsigned`, else 78 `verbatim_unverifiable`. |
| 4 | `unsigned_index: true` | [Derived unsigned](#derived-unsigned) |
| 5 | `tags`, `platforms` or `resign` is set | Refused, 78 `index_setting_required`. Nothing is written. |
| 6 | The upstream is signed and `include` or `exclude` is set | Refused, 78 `named_break`. Nothing is written. |
| 7 | The served tree is signed | Refused, 78 `index_downgrade`. Nothing is written. |
| 8 | Otherwise | Derived unsigned. This is the behavior of every unfiltered spec, and of a filtered one against an unsigned upstream. |

Rows 0, 2, 5, 6 and 7 are decided before any registry write. The incomplete case of row 3 is decided after the copy and before the index write.

An unfiltered spec, `rewrite_pointers: true` included, reaches row 8 whatever the upstream. Row 8 with a signed upstream also serves an unsigned index, and the upstream check still runs and warns where it applies.

### Verbatim mode {#verbatim-mode}

With `index_copy: verbatim` the mirror serves the upstream's index byte for byte, with its signature. Its roots then list only the tags the upstream lists. A tag the upstream pruned is no longer listed, although its manifest stays in the mirror's registry and resolves by digest. Without it the mirror keeps today's derived index and every tag it ever mirrored. That index is unsigned unless `index_sign:` is set.

Verbatim mode writes these files into the staging directory, all byte for byte as fetched and digest-checked:

- the upstream's `c/index.json` and `c/index.json.sigstore.json`
- every root
- every dispatch and description object

Packages the upstream catalog does not list are absent from the served tree.

`config.json` is the one file never copied verbatim. The signature does not cover it, and it decides how clients resolve names. The mirror writes it as it does in every mode.

A client points `index_publishers` at the upstream's signer. Under `index_signature = "enforce"` it accepts the mirrored tree, and package signatures and SBOM attestations verify against the upstream `publishers`.

The mode runs only when the check found the upstream `verified` or `unsigned`. A verbatim source whose run did not copy everything leaves the served index as it was and exits 1.

```
source 'ocx.sh': 3 packages failed, so the upstream index cannot be served unchanged; the served index was left as it was
```

### Mirror-signed mode {#mirror-signed}

With `index_sign`, the mirror derives the index as it does today, in the staging directory. It then runs `ocx index sign <staging subtree> --registry <source registry> --expires-in <index_expires_in_days>d`. Keyless identity tokens and key passphrases reach the child through its stdin or environment, never argv or a file.

If `ocx index sign` exits non-zero, times out or cannot start, the source fails with exit 1 and slug `index_sign_failed`. The child's own exit code appears in the message only. The served subtree is unchanged. On success the staged tree is swapped in.

The child inherits the sync host's environment, less `OCX_IDENTITY_TOKEN` and `OCX_KEY_PASSWORD`. Only the identity token or passphrase that `index_sign` names reaches it.

The staging directory starts as a copy of the served subtree, minus its signature. The copy must hold no symlink, or the run fails with exit 74. The mirror signs that copy only when its `c/index.json` is one the mirror published or adopted.

The mirror keeps a record of what it published. The record is the file `<cache-dir>/registry-sync/<sha256 of the canonical output path>/<as>.served`, beside the rollback mark. It holds the sha256 of the `c/index.json` the mirror signed. A verbatim source writes the record too, with the digest of the upstream's catalog it served. Only a mirror-signed run reads it, so a source that moves from verbatim to `index_sign` finds the catalog it served recognized.

The mirror writes the old and new digests before the swap. An interrupted swap then still finds either tree recognized. After the swap it keeps the new digest alone. The check runs on the staged copy, before any write.

A served index with no matching record is refused. That covers an index edited by hand, a lost or changed cache directory, and a derived tree that has never been signed. The source fails with exit 65 and slug `served_index_unrecognized`.

Nothing is written, and the run continues unless it is fail-fast.

A first run with no served tree has nothing to check, and `--dry-run` reports the refusal without writing. Verbatim sources are not checked, because their index is replaced from the upstream bytes.

To reset, move `<output>/<as>` out of the output directory and run again. The mirror then rebuilds the index from the upstream, so tags the upstream no longer lists are dropped. If only `--cache-dir` changed, restore the `<as>.served` file the message names instead.

A served tree with no record is normal after you switch a derived tree to `index_sign`, after the cache directory is lost, or after `--cache-dir` changes. If you have checked the served tree and vouch for it, run `ocx-mirror registry sync --adopt-served-index` once.

The run records the sha256 of each served `c/index.json` and prints it. It copies, signs and rebuilds nothing, and contacts no registry. The next run signs on top of the served tree and keeps every tag, including tags the upstream no longer lists. `--dry-run` reports the digest and writes nothing.

If a record exists and names another digest, the served tree changed after the mirror published it. The bare flag is then refused with exit 65 and slug `served_index_unrecognized`. Moving `<output>/<as>` away is the safe way out. Adopt the tree only if you can account for the change.

Compare the hex that `sha256sum <output>/<as>/c/index.json` prints with the digest the message prints, then run `--adopt-served-index=sha256:<hex>` with your own value. A record that cannot be read is reported as damaged instead, because the tree may be fine. Restoring the record is then the safe way out.

The option is repeatable, one digest per source. With digests named, only the sources that serve one of them are adopted. Every other source is left as it is and reported `not_named`, so a source with no record is never adopted by another source's digest.

All sources are decided before any record is written, so a refusal writes no record for any source. A later write failure, such as a full disk, can leave earlier sources adopted. Running the same command again is safe, because those sources then report `already_recognized`.

The act is refused with exit 78 and slug `adopt_served_index_refused` for a spec without `index_sign` and for a verbatim source. The spec has nothing to adopt there. It is refused with exit 65 and slug `served_index_unrecognized` when the served tree cannot be adopted as it is. That covers a symlink on the path to `c/index.json`, a served tree with no catalog, and a named digest that no source serves.

`--dry-run` does not complete a swap an earlier run left half done. If one is pending, the digest it reports can be the old tree's, and the run logs a warning saying so.

The signature attests what the mirror serves. It does not attest that the upstream index was verified, and `index_sign` is allowed against an unsigned upstream. The mirror already serves that catalog to its clients. Signing it adds tamper protection between mirror and client.

Clients point `index_publishers` for the registry at the mirror's signer:

```toml
[registries."ocx.sh"]
index = "https://pages.corp.example/ocx.sh"
index_publishers = [
  { kind = "key", key_pem = "-----BEGIN PUBLIC KEY-----\n...\n-----END PUBLIC KEY-----\n" },
]
index_signature = "enforce"
```

A client configured with the upstream's list refuses the mirror's index with exit 77. The [`ocx` configuration reference][ocx-config-index-publishers] lists the entry shapes.

### Derived and unsigned {#derived-unsigned}

Without `index_copy: verbatim` or `index_sign`, the mirror derives the index in place, with per-package catalog transactions, as it did before the signing keys existed. The served index is unsigned.

`unsigned_index: true` states that on purpose. It is the only way to publish a rewritten index unsigned. When the served tree holds a `c/index.json.sigstore.json`, the mirror removes it before the first catalog commit of the run. No reader sees a new catalog beside an old signature. Until the commits land, readers see the old catalog unsigned.

A derived run with a verified upstream still raises the [rollback mark](#rollback-bound).

### The downgrade guard {#downgrade-guard}

A served tree that holds a signature is never replaced by an unsigned one unless `unsigned_index: true` is set. This covers a derived run and an unsigned verbatim copy. A verbatim run whose upstream lost its signature is refused the same way.

The refusal exits 78 with slug `index_downgrade`, and nothing is written. The derived form reads:

```
registry sync: the served index of '<as>' is signed and this run would publish it unsigned; set 'unsigned_index: true' to do that on purpose
```

Only a tree that an opt-in mode wrote can hold a signature, so a spec written before the signing keys never meets the guard.

### The named break {#named-break}

A source filtered by `include` or `exclude`, with neither `index_sign` nor `unsigned_index: true`, against an upstream whose index is signed, fails before any write. The exit code is 78 and the slug is `named_break`.

```
registry sync: source '<as>' serves a signed index (c/index.json.sigstore.json), and this sync rewrites it (<reasons>), so the upstream signature cannot cover what the mirror serves. Add 'index_sign:' to sign the mirror's index, or 'unsigned_index: true' to publish it unsigned.
```

`<reasons>` lists what rewrites the index, from `include/exclude filter`, `tags`, `platforms` and `resign`.

The fix is one line in the spec. Add `index_sign:` to sign the mirror's index, or `unsigned_index: true` to publish it unsigned. Other sources of the same run continue under `on_error: continue`.

A source that sets `tags`, `platforms` or `resign` meets the same refusal against any upstream, signed or not, with slug `index_setting_required`. Its message names the keys and says the source always rewrites the index.

An unfiltered source behaves as before, `rewrite_pointers: true` included. A filtered source against an unsigned upstream behaves as before. With `index_signature: off` the probe still runs, so a signed upstream triggers the break.

### Staging and swap {#staging}

A source whose served index is signed or verbatim writes into a staging directory, then swaps it in. The directory is `<output>/.<as>.stage-<random>`, a sibling of the served subtree on the same filesystem. It has an unpredictable name and is created with mode `0700`. It starts as a copy of the served subtree.

When the run's index is complete and, if signing, signed, the swap runs:

- **Linux.** One `renameat2(RENAME_EXCHANGE)` swaps the staging directory and `<as>` atomically. The old tree sits at the staging name after the exchange and is then removed.
- **Elsewhere, or a filesystem that refuses the exchange.** Two renames run under a recovery marker `<output>/.<as>.swap` that names both paths. Every run starts by completing or rolling back a swap the marker records. It also removes leftover `.<as>.stage-*` directories.

A reader sees the complete old tree or the complete new tree. On the two-rename path a reader may see no tree between the renames, until the next run recovers. A reader never sees a mix.

A failure before the swap leaves the served subtree byte-identical to its state before the run. After the swap the new tree is live, and a later error, such as writing the record, does not restore the old one. On Windows a directory rename fails while a handle is open. The run reports a failure with the old tree intact.

An interrupted run (`SIGINT`, `SIGTERM` or `SIGKILL`) exits with the signal's status, 130 for `SIGINT`, and prints no summary. The served subtree is still the complete old or the complete new tree. A staging directory may be left behind, and the next run removes it. A temporary file in the cache directory may be left behind too; nothing removes it, and it is harmless. A kill between the swap and the expiry mark leaves the rollback mark one generation behind until the next run that publishes raises it. A run that short-circuits publishes nothing and does not raise it.

A derived unsigned source is not staged. It keeps the in-place per-package transactions.

A swapped-in tree is published with files at `0644` and directories at `0755`, so a web server running as another user can read it. A staged source, signed or verbatim, is re-copied in full on every run that publishes, and every served file gets those modes, so a mode an operator set under its served tree is reset. A source served in place keeps the modes of files the run did not write. A derived unsigned source writes `config.json` and README or logo objects at `0644`. Its catalog, package roots and dispatch objects are written in place through the index store's owner-only (`0600`) temporary files and keep that mode. To serve such a tree as another user, run `chmod -R a+rX <output>` after every sync, or serve it as the mirror's user.

### Expiry and renewal {#served-index-expiry}

A signed index carries an `expires` inside the signed bytes. Clients refuse an index past it.

Under verbatim mode the `expires` is the upstream's. When it is less than 7 days away, the mirror serves the index as it is and warns, naming the time left rounded up: whole days, or hours under a day. The warning goes to stderr. The `--format json` report carries no warnings, so a script that must react to it reads `upstream_index` and the stderr text.

Under mirror-signed mode the `expires` is `index_expires_in_days` after signing. Changing `index_expires_in_days` changes the short-circuit key, so the next run signs again whatever the upstream did. Without renewal, a source with an unchanged upstream would keep the no-op short-circuit until its signature lapsed.

A mirror-signed source skips the short-circuit and signs again in four cases. The served catalog has less than half its lifetime left, it cannot be read, the served tree has lost its signature file, or that file is not a readable signature bundle (for example `{}`). A readable bundle has a DSSE envelope with a payload and at least one signature, and verification material. The last case warns, naming the file. The mirror checks the file's structure only and does not verify its own signature on every run. A verbatim source with a signed upstream also writes again when the served tree has no usable signature. Schedule the sync more often than half of `index_expires_in_days`.

### The rollback bound {#rollback-bound}

The mirror records, per source, the highest verified upstream `expires` and the catalog digest. It writes the record once per run, after the final successful index write, in every served-index mode. It records an `expires` only when the check verified the upstream. Only a run that publishes raises the mark. The next run refuses a lower verified `expires` as a rollback, whatever the mode. The refusal exits 65 with slug `upstream_index_rolled_back`.

The mark lives under the cache root, not in the served tree:

```
<cache-dir>/registry-sync/<sha256 of the canonical output path>/<as>.mark
```

A mark that exists and cannot be read counts as a rollback: it fails like one, with exit 65 and slug `upstream_index_rolled_back`, wherever a rollback fails. A torn write must not erase the bound.

Each cache file is replaced atomically, but the files of one source are written one after another. An interrupted run can therefore leave them from different runs, for example a new `<as>.served` record beside an old short-circuit digest. The next run that publishes reconciles them, so no manual step is needed.

!!! warning "A CI job must persist the cache directory"

    The bound holds across CI runs only when `--cache-dir` persists between them. On a runner with an empty cache the mark is absent and a rolled-back upstream passes. The same directory holds the `<as>.served` record of a mirror-signed source, so an empty cache also makes that source fail with `served_index_unrecognized`. Restore the cache directory before the sync and save it after, keyed per output.

In verbatim mode the served `c/index.json` gives a second floor. Its `expires`, verified when it was written, is read on the next run. A fresh runner with an empty cache still refuses a rollback below what the tree already serves.

### Repairing a signed tree {#repair-signed}

`--repair-catalog` regenerates `c/index.json`. On a served tree that holds `c/index.json.sigstore.json`, the signature would cover bytes that no longer exist. A verbatim source is refused too, because its catalog is the upstream's own bytes. The run refuses before any write, with exit 78 and slug `repair_signed_index`.

The message for a signed tree names the order that works. Sync with `unsigned_index: true`, repair, then sync again with the signing keys. The last sync signs a derived tree that has no record, so it meets [the reset](#mirror-signed) described above.

### The report {#served-index-report}

`registry sync --format json` adds two values per source.

| Field | Values |
|---|---|
| `upstream_index` | `verified`, `unsigned`, `unchecked_present`, `unchecked_absent`, `unreachable`, or `{"refuted": {"code": <exit code>, "slug": "<slug>"}}` |
| `served_index` | `verbatim`, `mirror_signed`, `derived_unsigned`, `refused`, `unchanged` |
| `served_index_adoption` | Only under `--adopt-served-index`: `{"outcome": ..., "digest": ...}`, with `outcome` one of `adopted`, `would_adopt`, `already_recognized`, `not_named`, `nothing_served`. `digest` is absent for `nothing_served` |

A source that failed before or after its copy also carries `failure` with a `code` and a `slug`, and a `failure_detail` message. Each package carries `resigned` when its platform manifests were re-signed, and its own `failure` with a code and slug. A package carries `tags_skipped` when the platform subset skipped tags. A package the subset excluded has the outcome `excluded` and a `detail`, and `counters.excluded` counts them. Both keys are absent at zero, and the plain summary line adds `, N excluded` only when N is above zero. No package whose subset confirmed no tag is reported `copied`. A `refuted` or `unreachable` upstream can end a successful run with a warning.

Plain output prints one line per source. Under `--adopt-served-index` it prints `<as>: adopted served index sha256:...` instead.

```
ocx.sh: upstream index verified, served index verbatim
```

### Exit codes of the served index {#served-index-exit-codes}

| Situation | Exit |
|---|---|
| Load-time rejection of a key combination | 65 |
| A `tags` or `platforms` subset that selects no tag of a package whose entries differ only in `os.features` or variant, or of any package of a source, `subset_selects_nothing` | 78 |
| The named break, a rewrite key without an index setting, the downgrade guard, `--repair-catalog` on a signed or verbatim tree, a verbatim source the check cannot vouch for, `resign` without a verified upstream, a `resign.publisher` mismatch | 78 |
| Upstream index signature invalid or rolled back, or a root that does not match its catalog entry, where those fail | 65 |
| A mirror-signed source whose served index is not the one the mirror last published or adopted, `served_index_unrecognized`; also `--adopt-served-index` without a digest against a record that names another one, over a symlinked or missing catalog, or with a digest no source serves | 65 |
| `--adopt-served-index` with no `index_sign` or with a verbatim source, `adopt_served_index_refused` | 78 |
| `ocx index sign` failed for a mirror-signed source, `index_sign_failed` | 1 |
| Upstream index signature cannot be fetched, for a source with a new key | 69 |
| Upstream index signer not listed, an upstream package signature not by a listed publisher under `resign`, or no upstream `publishers` under `resign` | 77 |
| Upstream index signature absent under `enforce` | 79 |
| Upstream index expired | 81 |
| Upstream signer list with no entry this build recognizes | 82 |
| A package or source failed under `on_error: continue`, or a verbatim run was incomplete | 1 |

Re-signing adds four package-level codes, each also in the report.

| Slug | Exit | Meaning and fix |
|---|---|---|
| `resign_sign_failed` | the child's own exit code | `ocx` could not file a signature or attestation on the destination. Read the message and fix what the child reports. A child that was unavailable, had an I/O error or asked for a retry (69, 74, 75) ends the run instead. |
| `resign_destination_crowded` | 78 | The mirror's signature could not be reached inside the verifier's window. Three cases report it. Before signing, the destination's signature scan already ends at the verifier's budget, and no signature or attestation is written. Before signing, annotated signature referrers already fill the window. After signing, the self-check ends without a match, through crowding or a signer that does not match `resign.publisher`. Remove old signature referrers from the destination package and check the signer. |
| `resign_upstream_too_large` | 65 | An upstream image index is over the manifest size ceiling or lists more than 64 platform manifests. Fix the upstream data. |
| `resign_credential_refused` | 78 | Verifying would send a credential to a host that is neither the source's `registry:` nor one of its `trusted_hosts`. Add the host to `trusted_hosts`. |

Each failing package records its own code and slug in the `--format json` report. A source-level failure under `on_error: fail_fast` or `--fail-fast` ends the run, and the process exits with that source's code. Under `on_error: continue` the process exits 1 when any package or source failed.

A package failure under `fail_fast` stops the run after that package, prints the report, and the process exits with the package's own code. A package failure without a slug, such as a digest mismatch, has no code of its own and exits 1. A source-level refusal decided before any copy is a source failure and follows the same rule.

## Signatures and attestations {#signatures}

A mirrored package brings its signatures with it. Both shapes travel, and both are copied after the manifest they belong to has landed, so the destination never advertises a signature whose bytes are not there yet:

- **Referrers** — anything attached to a manifest through the OCI `subject` field: cosign signatures, SLSA attestations, SBOMs. The mirror reads the source's referrers listing, copies each one by digest, and makes it discoverable at the destination.
- **Cosign tags** — the older `sha256-<hex>.sig`, `.att` and `.sbom` convention, which predates the `subject` field. Nothing links these to their subject but the tag name, so the mirror looks all three up by name for every manifest it copies.

Both are counted per package, in the run report and under `--format json`:

```
Source     Package         Outcome  Referrers  Cosign tags  Conflicts  Detail
upstream   kitware/cmake   copied   4          2            0
```

### How a referrer is made discoverable {#referrers-discovery}

Registries disagree about how referrers are listed, so the mirror asks the destination once per run and follows its answer:

| The destination | What the mirror writes |
|---|---|
| Answers `GET /v2/<name>/referrers/<digest>` | Nothing extra — the registry lists the copied referrer itself |
| Answers `404` or `405` on that route | The `<algorithm>-<hex>` fallback tag the OCI spec defines for exactly this case |

The fallback index is **appended to, never replaced**: a subject with four signatures ends up with four entries, and a later run adding a fifth keeps the earlier four. Each entry carries the source's own `artifactType` and annotations, because those are what a verifier filters on — an entry stripped of them is listed but unfindable by kind.

### A cosign tag the destination already holds is never overwritten {#cosign-tag-conflicts}

If `sha256-<hex>.sig` exists at the destination pointing at *different* bytes than the source's, the mirror leaves it alone, counts it under `Conflicts`, and the run stays green. Overwriting would replace a signature someone may already have verified with one they have not — and a mirror is not the right place to decide that. Investigate the conflict; if the destination's copy is the stale one, delete that tag and re-run.

!!! warning "A copied signature still names the source repository"

    Signatures travel byte-for-byte, which is what makes them verify at all — and it means the identity inside them is still the upstream one (`ghcr.io/ocx-contrib/kitware/cmake`, not your mirror's path). A verifier configured to require an exact repository match rejects it. Allow the relocation on the consumer side: containers/image `policy.json` uses `signedIdentity: { "type": "matchRepository" }` for this, and cosign users set `COSIGN_REPOSITORY` to the repository the signature was made against. This is the same adjustment any registry mirror requires; it is not specific to this tool.

### The bounds {#signature-bounds}

Signatures are content from an upstream you do not control, so the sweep is bounded:

- A referrer's own referrers are followed **two hops** from the manifest being copied — enough for a signature on an attestation, which is the deepest real shape. Deeper is refused and fails that package.
- A single subject may carry **64** referrers. Past that the package fails rather than the run walking an unbounded graph.
- The referrers listing is read as a single response. A registry that paginates a listing longer than one page has the remainder ignored — no registry in normal use paginates a signature list, and a mirror that silently followed pages would have no bound at all.

A destination that refuses `subject`-bearing manifests outright — AWS ECR answers `405` to that PUT — fails the package with a message naming the registry, and the rest of the mirror still runs. Such a registry cannot hold referrers at all; use the cosign tag convention against it, or a destination that implements the spec.

### Verification and re-signing {#resign}

Without [`resign`](#resign-key) the mirror verifies nothing at copy time. Signatures travel as they are, and a client verifies them against the upstream identity.

With `resign`, the mirror verifies each package against the upstream's `publishers`, copies it, and signs it again with its own identity. The upstream signatures stay beside the new ones.

`resign` needs `index_signature: enforce` on every source, and a verified upstream index at run time. The `publishers` a package is verified against come from the upstream root. A root is authenticated only through a verified catalog. Without that check, a hostile index could declare any signer.

Per package, before any destination write:

1. The mirror reads the upstream root's `publishers`. When they are absent or empty, the package fails with 77 `no_upstream_publishers`. Re-signing verifies before it signs.
2. For every platform manifest to copy, identified by the digest the copy will push, it verifies the signature referrers against the compiled `publishers`. Any one signature that verifies is enough. When none verifies, the package fails with 77 `package_signer_not_listed`.
3. For every SBOM attestation referrer of those manifests, CycloneDX or SPDX, it verifies the attestation the same way. Every one must verify. One that does not, or an SBOM attached with no signature, fails the package with 77.
4. It refuses a `resign.publisher` that also matches an upstream signer of a manifest, with 78 `resign_publisher_mismatch`. The self-check in step 7 could not tell the mirror's signature from the upstream's.

Then the copy and the signing:

5. It copies by digest, so the bytes pushed are the bytes verified. Only manifests that a copied tag reaches are signed.
6. It attests each verified SBOM predicate again with `resign.sign`, then signs each destination platform manifest with `resign.sign`. The signature goes last, because it marks the manifest as finished. A rerun skips a manifest that already carries the mirror's signature and attests only the SBOMs it lacks.
7. It verifies one new destination signature against `resign.publisher` alone. A mismatch fails the package with 78 `resign_publisher_mismatch`.
8. It appends `resign.publisher` to the root's `publishers`, unless an equal entry exists. Upstream entries stay and their order is kept.

A package that passes is reported with `resigned: true`. Referrers of an image index itself are copied unchanged. They are neither verified nor signed again, because only platform manifests are.

A package is also refused before any verification in two cases. A source host that is neither the source's `registry:` nor one of its `trusted_hosts` fails it with 78 `resign_credential_refused`. An upstream image index over the manifest ceiling, or one that lists more than 64 platform manifests, fails it with 65 `resign_upstream_too_large`.

**Either signer verifies.** Under append, a client that trusts the root's `publishers` accepts the upstream's signer or the mirror's. A client that should accept only the mirror's signer pins it with a [`[[trust.policy]]`][ocx-config-trust-policy] entry in its own configuration.

**The eight-candidate window.** The `ocx` verifier inspects at most 8 signature candidates per package ([ocx-sh/ocx#403][ocx-issue-403]), in digest order. It counts only the bundle referrers that can hold a signature: a referrer annotated as an attestation (a `dev.sigstore.bundle.predicateType` other than the cosign signature type) or as another content kind is ordered last and never takes a slot, so SBOM attestations do not crowd signatures out. Before it signs, the mirror scans the destination the way the verifier does. The scan can already end at the verifier's budget, or the annotated signature referrers can already fill the 8 slots. Either way the mirror's signature could fall outside the window, and the package fails with 78 `resign_destination_crowded`. A bundle with no annotation is not counted by this check, only by the scan. Remove old signature referrers from the destination package, then run again. The self-check in step 7 is what proves the new signature falls inside the window.

**A client with only the mirror's key.** A client whose `index_publishers` and package `publishers` name only the mirror's key verifies the index, packages and SBOMs without reaching Sigstore, with two steps. The re-signed roots keep the upstream's keyless `publishers` and append the mirror key, so the client must pin the mirror key in a [`[[trust.policy]]`][ocx-config-trust-policy] entry. And `ocx` 0.6.8 `package verify` and `package sbom` still load the Sigstore trust root when the root's `publishers` include a keyless entry, so on a host with no Sigstore route run `ocx --offline package verify …` or set `OCX_OFFLINE=1`. `--offline` is a top-level flag: `ocx package verify --offline` is rejected. `ocx package install` already falls back to the key.

## Things this does not do {#limits}

- **It never deletes.** No pruning verb, no way to remove a package or a tag. A tag that upstream retires stays in your mirror forever. The same property stops a transient upstream failure from silently removing a version your fleet is pinned to. Under [`index_copy: verbatim`](#verbatim-mode) a retired tag leaves the served roots, and its manifest stays in the registry.
- **It does not write your clients' `[mirrors]` config.** Under the default [`rewrite_pointers: false`](#rewrite-pointers) that config is what makes the copy reachable, and it is yours to distribute. Note that a package's address in the index is transport-only and need not match the source's own `registry:` — a source whose packages point at several hosts needs one `[mirrors]` entry per host.

<!-- internal -->
[cli-registry-sync]: ./cli.md#registry-sync
[ref-mirror-yml-sign]: ./mirror-yml.md#sign

<!-- ocx -->
[ocx-mirrors]: https://ocx.sh/docs/reference/configuration
[ocx-config-index-signature]: https://ocx.sh/docs/reference/configuration#keys-registries-index-signature
[ocx-config-index-publishers]: https://ocx.sh/docs/reference/configuration#keys-registries-index-publishers
[ocx-config-trust-policy]: https://ocx.sh/docs/reference/configuration#keys-trust-policy

<!-- issues -->
[ocx-issue-694]: https://github.com/ocx-sh/ocx/issues/694
[ocx-issue-403]: https://github.com/ocx-sh/ocx/issues/403
