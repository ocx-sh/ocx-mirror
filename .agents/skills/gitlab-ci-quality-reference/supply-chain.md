---
title: GitLab Caches, Images, Runners and Tool Downloads
summary: The GL-SEC rows for protected cache separation, cache keys, image tags and digests, runner selection and configuration, and downloads that run in a job
---

# GitLab Caches, Images, Runners and Tool Downloads

Owns what a job pulls in and where it runs: cache keys and separation, image references, runner tags and runner configuration, and tools downloaded in `script:`. Tokens, ID tokens, secrets and fork pipelines are GL-SEC-01 to 14, 23 to 26, 28 to 30 and 32. Pinning a component or an include is GL-CAT-10 to 16. Quoting a download line in shell is SH-CI-28 and SH-CI-29. Whether a component exposes registry, name and tag inputs is GL-COMP.

Contents: [Dates and Versions](#dates-and-versions) · [Caches](#caches) · [Images and Runners](#images-and-runners) ·
[Downloads](#downloads) · [Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

Row 21 is a runner setting that no pipeline file shows. Read it from the runner host, and otherwise list it as not run.

Blocks run from the repository root. `CHECKS` is set as in the rule's Gate section (`CHECKS=.claude/skills/gitlab-ci-quality-reference/checks`). `T` is a token that can read the project, `GL` the instance URL and `ID` the project id. An empty file list reads as a pass, so run the canary first.

```sh
# canary: any output means the YAML file list is empty
git ls-files --cached --others --exclude-standard -- ':(glob)**/*.yml' ':(glob)**/*.yaml' | awk 'END { if (NR == 0) print "canary: no YAML files listed" }'
```

## Dates and Versions

Read and measured 2026-12-11. The cache tests ran on GitLab CE 19.6.3 with a docker-executor cache and Runner 19.6.x [GL-F48]. Distributed S3 and GCS caches, and gitlab.com, were not measured. Re-check a row when GitLab ships a minor release, or after 3 months.

| Fact | Where |
|---|---|
| The cache key gets the `-protected` suffix when the ref is protected, or when a Maintainer or Owner starts the pipeline | [GL-F35] |
| Untagged jobs on GitLab.com run on `saas-linux-small-amd64` with image `ruby:3.1` | [GL-F36] |

Local facts, not in the registry. Read or measured 2026-12-11.

| Fact | Value (as of 2026-12) | Source |
|---|---|---|
| `ci_separated_caches` | Default `true` on CE 19.6.3 (measured). Only Owners and admins can see the field | [projects API](https://docs.gitlab.com/api/projects/) |
| Cache limits | 4 caches per job; `key:files` up to 10 entries; `fallback_keys` up to 5; hosted cache contents are removed when not updated for 14 days | [caching](https://docs.gitlab.com/ci/caching/) |
| Cache poisoning, issue 494478 | Closed 2026-01-05. The shipped fix was not read, so `cache: []` in a credential job (GL-SEC-05) holds either way | [issue](https://gitlab.com/gitlab-org/gitlab/-/issues/494478) |
| Trivy compromise | On 2026-03-19, 76 of 77 Trivy GitHub Action version tags were force-pushed and a trojanized Trivy `0.69.4` was published. GitLab's block list covers image tags `aquasec/trivy:0.69.4` to `0.69.6` | [GitLab post](https://about.gitlab.com/blog/pipeline-security-lessons-from-march-supply-chain-incidents/) |
| Image pins in official GitLab components | 19 `:latest` and 0 digest defaults (measured) | read from the public components |
| Runner patch levels | 19.4.6, 19.5.5 and 19.6.2 (2026-12-02) confine cache archive paths. 19.4.0 added the credential-helper allowlist | [Runner changelog](https://gitlab.com/gitlab-org/gitlab-runner/-/raw/main/CHANGELOG.md) |
| Runner platform mismatch | `image:docker:platform` fails on a mismatch from Runner 19.5.0 | [Runner changelog](https://gitlab.com/gitlab-org/gitlab-runner/-/raw/main/CHANGELOG.md) |

No ID of this file is retired.

## Caches

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-15 | Never set `cache:unprotect: true`, and keep the project setting `ci_separated_caches` at `true` (settings row). | `unprotect: true` lets "users without access to protected branches ... read and write to cache keys used by protected branches". The YAML section carries no warning of its own, and an agent reaches for the key to "fix" a cache miss. `ci_separated_caches` is the project switch behind the suffix [GL-F35]. | See block GL-SEC-15. The grep prints nothing, and the API read prints `true`. | MUST |
| GL-SEC-16 | Build cache keys from `$CI_COMMIT_REF_SLUG`, never from `$CI_COMMIT_REF_NAME` or `$CI_COMMIT_BRANCH`. | A key cannot contain `/` or `%2F`, so `feat/x` breaks the key. The schema accepts the wrong form. | See block GL-SEC-16. It prints nothing. | MUST |
| GL-SEC-17 | Key caches by content: use `cache:key:files` (up to 10 entries) with `prefix: $CI_JOB_NAME` or another per-job prefix. Give consuming jobs `policy: pull`, and give each key one `pull-push` producer. Use `fallback_keys` only for keys of the same trust. Keep to at most 4 caches per job. | A lockfile change invalidates the cache. Jobs with different `paths` that share a key overwrite each other. Fewer writers means less poisoning surface. This rule is about build caches: a run-scoped cache follows TEL-CI-10 against TEL-BUILD-01. A cache that holds an executable (a tool downloaded into `.tool-bin/` under a constant key) is run by every pipeline that restores it, so key it by the tool's version and check its checksum after the restore (GL-SEC-22); protected-ref separation (GL-SEC-15) is then the only other guard. Observed in one public project (25 templates, 2026-12-11). | See block GL-SEC-17: it flags constant keys. Reading check: each `cache:` has `files` and `policy`. | SHOULD |

```sh
# GL-SEC-15: unprotected caches; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'unprotect:[[:space:]]*true' --
# GL-SEC-16: ref-name keys; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(key|prefix):.*CI_COMMIT_(REF_NAME|BRANCH)([^A-Z_]|$)' --
# GL-SEC-16: GitHub cache keywords; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'restore-keys|hashFiles' --
# GL-SEC-17: constant cache keys; each needs a content key
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+(-[[:space:]]+)?key:[[:space:]]+[A-Za-z0-9_-]+[[:space:]]*$' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-SEC-15: the project setting; prints true
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -r '.ci_separated_caches'
```

## Images and Runners

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-18 | Never reference an image as `:latest`, untagged, or by bare name. This applies to job images, `default:` images, `services:` and component input defaults, and to a variable that holds an image reference (`CI_IMAGE: "$CI_REGISTRY_IMAGE/x:latest"`, then `image: ${CI_IMAGE}`). Any other floating tag (`slim`, `stable`, a codename such as `jammy`) is a SHOULD finding, not this MUST. Test fixtures under `tests/` that hold no credential are exempt. Release helpers and component templates are not. | Tags are mutable: on 2026-03-19 attackers force-pushed 76 of 77 Trivy Action version tags and published a trojanized Trivy `0.69.4` (as of 2026-12). In a registry experiment, `:latest` returned new content while the old digest returned the old content. Measured: 4 of 5 image references in the agent's GitLab cold drafts floated, and official components carry 19 `:latest`. | See block GL-SEC-18. The first command lists bare, `:latest`, `:slim`-style and portless-tag references. It also lists non-image `name:` keys: read and skip those. Each printed line ends in `[MUST]` (no tag, a bare name, `:latest`) or `[SHOULD]` (a tag with no digit and no variable). A tag passes when it holds a digit or a variable at the end of the value with no `/` after it, so `v1.52.0-jammy` passes and a registry port does not count as a tag; a digit proves nothing about whether the tag moves (`debian:12` is rebuilt), only the digest of GL-SEC-19 pins. Only an `image:` value, a `name:` under an `image:` mapping or a `services:` item, and a `variables:` value of a key that holds IMAGE or IMG are read: an artifact, environment, release asset or step `name:` is not printed. The variable form skips a bare value (`IMAGE_NAME: app`). The second command ignores a `:latest@sha256:` reference, which is immutable. The second prints nothing. Reading check: list `services:` blocks and read each bare list item (`- postgres`), because a line grep cannot tell a service name from another one-word list item. | MUST for `:latest`, untagged and bare names; SHOULD for another floating tag |
| GL-SEC-19 | Pin images as `name:tag@sha256:DIGEST` (64 hex) and run an updater that bumps the digests. Build image references from `$[[ inputs.* ]]` directly, or from the GitLab-set prefixes: `$CI_REGISTRY_IMAGE`, `$CI_DEPENDENCY_PROXY_GROUP_IMAGE_PREFIX`, `$CI_DEPENDENCY_PROXY_DIRECT_GROUP_IMAGE_PREFIX`, `$CI_TEMPLATE_REGISTRY_HOST`. Never build them from a variable that a project, group or pipeline variable can override. A component exposes registry, name, tag and digest inputs. | GitLab says "Use SHA digests for Docker images whenever possible" and "avoid using variables in container references". A YAML `variables:` value is outranked by pipeline variables, so `image: $RUBY_IMAGE` is overridable even when the YAML sets it from an input. A tag pulled through the dependency proxy is still mutable, and only the digest freezes the content. SHOULD, not MUST: the docs say "whenever possible", and GL-SEC-10 closes the override path. | See block GL-SEC-19: it prints nothing. Also confirm that a `renovate.json` or a similar updater covers `.gitlab-ci.yml`. | SHOULD |
| GL-SEC-20 | In a project pipeline, set `tags:` and `image:` on every job, or once in `default:`. Do not rely on the untagged runner or on the default image. On GitLab.com the untagged target is a documented shared runner [GL-F36], so a project that uses it on purpose is a SHOULD finding to record in a comment; only on self-managed, where the runner behind "Run untagged jobs" cannot be read from the YAML, is it close to a MUST. A component template leaves `tags:` to its consumer and is out of scope, and so is a pipeline file under `templates/`. | As of 2026-12, untagged jobs on GitLab.com run on `saas-linux-small-amd64` with `ruby:3.1` [GL-F36], and the docs say "The machine type and underlying processor type might change". On self-managed, the untagged target is whichever runner ticks "Run untagged jobs", so the trust level of that job cannot be read from the YAML. | See block GL-SEC-20. It is a per-job check, because a per-file grep lets one tagged job hide untagged ones: it prints each job with no `tags:` when no listed file has a `default:` with tags. Tags that arrive through a `<<` merge or an `extends` chain inside the file count; a job that extends a hidden job in another file is skipped, so read it. Reading check: `default:` or each job carries `image:` too. | SHOULD |
| GL-SEC-21 | On self-managed runners, make runners that serve untrusted projects ephemeral or turn "Run untagged jobs" off. Limit privileged runners to protected refs. Leave `if-not-present` out of `allowed_pull_policies` on mixed-trust runners. Restrict `allowed_images` to the approved registry. Treat `allowed_docker_credential_helpers` as an allowlist. Run Runner 19.4.6, 19.5.5 or 19.6.2 or later. In YAML, use `pull_policy: always` for private images on shared runners. Runner-config row. | A non-ephemeral runner lets one repository's job compromise another's. `if-not-present` lets a user without registry rights run a cached private image. The 2026-12-02 patches confine cache archive paths. `if-not-present` is fine for a public, digest-pinned image, because a digest protects content and not authorization. | See block GL-SEC-21. Reading check of `config.toml`. | SHOULD |
| GL-SEC-27 | Run Docker-in-Docker with TLS: leave `DOCKER_TLS_CERTDIR` set and use the TLS port (`DOCKER_HOST: tcp://docker:2376`). Never write `DOCKER_TLS_CERTDIR: ""`, `--tls=false` or `tcp://docker:2375` in a job that holds a credential (`docker login`, `id_tokens:`, a protected variable, `release:`) without a comment that names why. | The docs say "Use TLS when possible" and "Sometimes there are legitimate reasons to disable TLS" ([Docker-in-Docker](https://docs.gitlab.com/ci/docker/docker_in_docker/), read 2026-12-11). Without TLS, every container on the job network reaches the daemon and so the credentials it holds. Three public projects ran `tcp://docker:2375`, one of them with `docker login` in the same job. The risk is argued from the docs, not measured here. | See block GL-SEC-27: lists each plain-TCP daemon line. Read each hit's job for a credential. | SHOULD |
| GL-SEC-31 | A job that pushes a tag that is not keyed by the commit or the pipeline (`:latest`, `:rc`, a branch name) never runs in an MR pipeline, and no job of another pipeline pulls a tag that an MR pipeline can push. Key an MR build image by `$CI_COMMIT_SHA` or `$CI_PIPELINE_IID`. | An unreviewed MR then becomes the image that later trusted jobs run: the mutable tag is both pushed by the MR build and used as the default image of every job or of the manual default-branch publish. Observed in two public projects (2026-12-11): a `CI_IMAGE: "$CI_REGISTRY_IMAGE/releaser:latest"` built in every MR pipeline and used as `default: image:`; a `/rc` tag pushed by MR pipelines beside `:latest` jobs of the same project. The credential half is GL-SEC-05; the cache analogue is GL-SEC-15 and 17. Argued from the pull path, not run. | See block GL-SEC-31: lists each image push and each variable that holds a latest image. Read each push job's rules for an MR pipeline and its tag for a SHA or IID. | SHOULD |

```sh
# GL-SEC-18: image values with no digest and no tag, or a tag with no digit and no variable (latest, slim, stable, a codename); [MUST] for latest, untagged and bare, [SHOULD] for the rest
sh "$CHECKS"/gl_files.sh scripts | tr '\0' '\n' | grep -v '^tests/' | tr '\n' '\0' | xargs -0 -r awk -f "$CHECKS"/image_refs.awk
# GL-SEC-18: explicit latest tags, in an image key or in a variable that holds an image, digest-pinned ones excepted; prints nothing
sh "$CHECKS"/gl_files.sh scripts | tr '\0' '\n' | grep -v '^tests/' | tr '\n' '\0' | xargs -0 -r grep -n -H -E -e '(image|name|default):[^#]*:latest' -e '[A-Z_]*(IMAGE|IMG)[A-Z_]*:[^#]*:latest' -- | grep -v -F -e '@sha256:'
# GL-SEC-31: image pushes and variables that hold a latest image; read each push job's rules for an MR pipeline and its tag for a SHA or IID
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(docker|crane|helm|oras|buildah|podman)[[:space:]]+push|buildx[^#]*--push' -e '[A-Z_]*(IMAGE|IMG)[A-Z_]*:[^#]*:(latest|rc)([^A-Za-z0-9_.-]|$)' --
# GL-SEC-19: image references built from a variable outside the allowed prefixes; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(^|[[:space:]-])(image|name):[^#]*[$][{]?[A-Za-z_]' -- | grep -v -E 'CI_REGISTRY_IMAGE|CI_DEPENDENCY_PROXY_(DIRECT_)?GROUP_IMAGE_PREFIX|CI_TEMPLATE_REGISTRY_HOST|CI_COMMIT_SHA'
# GL-SEC-20: jobs without tags in a project pipeline file; project pipelines only: a file under templates/, reached by a local include, is dropped
sh "$CHECKS"/gl_files.sh pipeline | tr '\0' '\n' | grep -v -E -e '^templates/' | tr '\n' '\0' | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py tags
# GL-SEC-27: a Docker daemon on plain TCP. Read each hit's job for a credential
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'tcp://docker:2375' -e 'DOCKER_TLS_CERTDIR:[[:space:]]*(""|'"''"')' -e '--tls=false' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-SEC-21: the runner configuration and version, run on the runner host
gitlab-runner lint
gitlab-runner --version
```

## Downloads

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-22 | Never pipe or substitute a download into a shell (`curl \| sh`, `sh -c "$(curl ...)"`, `bash <(curl ...)`, `eval "$(wget ...)"`). Download a tool in `script:` only as follows. Put an exact version in the URL, never one read from a floating `latest` key of a JSON on a `main` branch. Commit the checksum in the repository, and never fetch it from the same host. Check it with a failing verify: `curl -fsSLo f URL && echo "SHA256  f" \| sha256sum -c -`. Prefer a digest-pinned image that already contains the tool, and use lockfiles for language packages. The checksum step is MUST in a job that holds a credential (GL-SEC-05 sense) and SHOULD in other jobs. | GitLab says "IMPORTANT: Always verify checksums". The March 2026 incidents replaced the artifact behind a stable name (as of 2026-12). This is the GitLab twin of the GHA-PIN installer row. The pipe-to-shell ban stays MUST everywhere. The checksum is MUST only where a tampered binary meets a credential: the official OpenTofu component downloads `oras` and `opa` with no checksum, and three of those jobs then run `oras login` with a password, so a blanket MUST would contradict GitLab's own exemplar. | See block GL-SEC-22. The first command prints nothing. Each hit of the second is followed by `sha256sum -c`, `gpg --verify` or `cosign verify-blob`. A miss inside a credential job is a MUST violation. | MUST: no pipe-to-shell anywhere, and checksums in credential jobs; SHOULD: checksums elsewhere |
| GL-SEC-33 | Never decode an encoded payload and run it in a job (`source <( echo "$BLOB" \| base64 -d )`, `eval "$(echo ... \| base64 -d)"`). Keep a script in the repository as text, and pin a fetched helper by SHA with a checksum (GL-SEC-22). | A base64 blob in a component input default or a variable hides what runs from a reviewer who pins the component by SHA: the pin shows the bytes, and GL-CAT-14's diff read shows YAML, not what the blob does. Observed in one public component library (2026-12-11): 94 call sites `source <( echo "${CI_BOOTLOADER}" \| base64 -d )`, a blob in an input default that then fetches a library with a deployment token, and 66 of 79 templates use `base64 -d`. One repository, so SHOULD; a decoded helper that fetches code with a token is a credential job under GL-SEC-22. | See block GL-SEC-33: prints each `base64 -d` or `--decode` line whose output is sourced or evaluated. | SHOULD |

```sh
# GL-SEC-33: an encoded payload that is sourced or evaluated; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(source|[.]|eval|(ba|z|da)?sh)[[:space:]]+[^#]*(base64[[:space:]]+(-d|--decode)|openssl[[:space:]]+base64[^#]*-d)|base64[[:space:]]+(-d|--decode)[^#]*[|][[:space:]]*(ba|z|da)?sh([^A-Za-z]|$)' --
# GL-SEC-22: a download piped or substituted into a shell; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(curl|wget)[^|#]*[|][[:space:]]*(sudo([[:space:]]+-[A-Za-z]+)*[[:space:]]+)?(ba|z|da)?sh([^A-Za-z]|$)|((ba|z|da)?sh|source|[.]|eval)[[:space:]]+(-c[[:space:]]+)?[[:punct:]]?([$][(]|<[(])[[:space:]]*(curl|wget)' --
# GL-SEC-22: downloads written to a file or extracted at once (every wget, curl with -o, -O, --output or --remote-name, and curl piped to tar or unzip); each is followed by a checksum or signature check. A health probe to /dev/null and an install line are dropped
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'wget[[:space:]]|curl[^#]*([[:space:]]-[A-Za-z]*[oO]([[:space:]]|$)|--output|--remote-name)|curl[^#]*[|][[:space:]]*(sudo[[:space:]]+)?(tar|unzip|gunzip|bsdtar|7z)([[:space:]]|$)' -- | grep -v -E -e '(install|add)[[:space:]][^#]*(wget|curl)' | grep -v -E -e '(-o|--output)[[:space:]]+/dev/null'
```

## Wrong and Right

```yaml
# GL-SEC-16: wrong, a branch name with a slash breaks the key
cache:
  key: $CI_COMMIT_REF_NAME
# GL-SEC-16: right, a slug keyed by the lockfile
cache:
  key:
    files: [package-lock.json]
    prefix: $CI_JOB_NAME
```

```yaml
# GL-SEC-18, GL-SEC-19: wrong, a bare name floats
build:
  image: python
# GL-SEC-18, GL-SEC-19: right, a tag and a digest; the version here is an example
build:
  image: python:3.13.1@sha256:0000000000000000000000000000000000000000000000000000000000000000
```

```yaml
# GL-SEC-20: wrong, no tags, so the trust level of the runner cannot be read from the YAML
build:
  script: make
# GL-SEC-20: right
build:
  tags: [saas-linux-small-amd64]
  image: python:3.13.1
  script: make
```

```yaml
# GL-SEC-22: wrong, the script runs whatever the host serves today
install:
  script:
    - curl -sSL https://example.com/install.sh | sh
# GL-SEC-22: right, an exact version and a committed checksum that fails the job
install:
  script:
    - curl -fsSLo tool.tgz https://example.com/tool-1.2.3.tgz
    - echo "0000000000000000000000000000000000000000000000000000000000000000  tool.tgz" | sha256sum -c -
```

## What Agents Get Wrong Here

1. **Convenience default.** It writes the shortest thing that runs: `:latest` or a bare tag on 4 of 5 image references (measured), untagged jobs, `curl | sh`, and `unprotect: true` to "fix" a cache miss. The schema passes all of them. Check: the GL-SEC-18, GL-SEC-20, GL-SEC-22 and GL-SEC-15 blocks.
2. **GitHub transfer.** It writes `key: $CI_COMMIT_REF_NAME` (from `github.ref_name`), and `restore-keys` or `hashFiles` in `.gitlab-ci.yml`. Check: the two GL-SEC-16 commands.
3. **Stale era and recall as current.** It pins a tool version from memory, and trusts a tag as immutable after the March 2026 incidents. Check: the GL-SEC-19 block, and the updater read in its verification.
4. **Schema "ok" taken as proof.** `check-jsonschema` passed `:latest`, variable images, `curl | sh` and `$CI_COMMIT_REF_NAME` keys. Check: run the blocks above, and leave the gate itself to GL-GATE.
