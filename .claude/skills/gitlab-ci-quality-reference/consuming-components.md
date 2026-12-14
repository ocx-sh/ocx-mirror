---
title: Consuming Components and Includes
summary: The GL-CAT rows for a project that includes a component or another project's file, covering SHA pins, forbidden version forms, remote includes, include:project refs, reviewed bumps, mirroring and Renovate
---

# Consuming Components and Includes

Owns how a project pulls in code it does not write: `include:component`, `include:project`, `include:remote` and the bot that bumps them. An include is a supply-chain edge. Nothing runs in your repository when the other project's files change, so the pin is the only control (an `include: template:` has none: GL-CAT-18). Publishing a component is GL-CAT-01 to GL-CAT-09 and GL-CAT-17. The component body is the GL-COMP rows. `include:local`, `extends` and `!reference` are the GL-FLOW rows.

Contents: [Dates and Versions](#dates-and-versions) · [Scope and Canary](#scope-and-canary) ·
[Pins](#pins) · [Remote and Project Includes](#remote-and-project-includes) ·
[Bumps, Mirrors and Bots](#bumps-mirrors-and-bots) · [Wrong and Right](#wrong-and-right) ·
[What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured on a live GitLab CE 19.6.3 with Runner 19.6.2 (docker executor, Linux amd64) and Renovate 45.28.5 [GL-F48, GL-F49]. gitlab.com 19.7 was not measured. Every grep and awk block below was run on a planted file and its clean twin on 2026-12-11 under GNU tools, mawk and busybox. Not run in this pass: the `protected_tags` call (it needs a token), the CI Lint `blob` check, `openssl` and `renovate --platform=local`. Re-check a row when GitLab or Renovate ships a minor release, or after 6 months. Dated facts live in [references/facts.md](references/facts.md).

| Fact | Value (as of 2026-12) | Rows |
|---|---|---|
| Partial versions and `~latest` | Catalog-published projects only. They never select a pre-release [GL-F08]. On CE 19.6.3, `@1` and `@~latest` followed a new `1.1.0`. `@1.0` resolved to a stray tag `1.0` that a rejected release left, because a tag outranks a partial version | 11 |
| Tag and version mutability (measured) | a Maintainer's delete plus re-push moves `@x.y.z`, with a protected `*` tag included. An in-place force-push is declined. Deleting a tag deletes its release [GL-F10] | 10 |
| `include:integrity` | GitLab 17.9, `remote` only, `sha256-BASE64`. The server enforces it (`failed integrity check!`). gitlab-ci-local does not [GL-F14] | 12 |
| `include:cache` | experiment 18.9, GA 19.0. Default 1 hour, maximum 1 day [GL-F15] | 12 |
| `$CI_SERVER_FQDN` in a `remote:` URL | expands on CE 19.6.3. The includes page does not list it | 12 |
| `/-/raw/main/` URL | served an edit pushed to `main` minutes earlier | 12 |
| No-trigger rule | "No pipelines or notifications trigger when the other project's files change" | 14 |
| Pull mirroring | Premium and Ultimate, 30-minute interval. The mirror drops the project description | 15 |
| Renovate 45.28.5 on components | the built-in `gitlabci` manager bumps a tag pin (`5.1.0` to `5.3.0`). It skips `@SHA # x.y.z` with `skipReason: invalid-value`. `$CI_SERVER_FQDN` without an alias gives `no-result`. A regex `customManagers` entry proposes the correct `newDigest`. The rewritten file text is UNVERIFIED, because local mode creates no branch [GL-F49] | 16 |
| `CI_CATALOG_ROOT` | gitlab.com only. Empty on CE 19.6.3. gitlab.com was not measured | 11 |

No ID is retired in this file. GL-CAT-10 to GL-CAT-16 and GL-CAT-18 are all shipped.

## Scope and Canary

Run every block from the root of the consuming project. `CHECKS=.claude/skills/gitlab-ci-quality-reference/checks` (the rule's Gate section pins it). `git ls-files` prints paths relative to the current directory. A file list that matches nothing prints nothing, which reads as a pass. Run this canary first. Any output means the scope is empty. Files that a `.gitlab-ci.yml` includes from outside `.gitlab/ci/` are not listed: add their pathspecs to each block.

```sh
sh "$CHECKS"/gl_files.sh pipeline | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
```

## Pins

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-10 | Pin every component your organisation does not maintain to a full 40-hex commit SHA with a trailing `# x.y.z` comment. An exact `x.y.z` tag is acceptable only for a component your own organisation maintains, and only when all three hold: tags matching `*` are protected, the protected-tag create role is Maintainer or narrower, and you control who holds Maintainer on that project. Document beside the pin that protection does not stop delete-and-recreate. | GitLab says "commit SHA (preferred)" and "Only use release tags if you trust the component maintainer". On CE 19.6.3 (as of 2026-12) a tag pin moved [GL-F10]: deleting tag `1.0.0` returned 204 and deleted its release too. The tag was pushed again on another commit, and the tag pipeline re-created the release. `@1.0.0` then resolved to the new blob, with the pin text unchanged. With `*` protected (create: Maintainers), an in-place `git push -f` was declined, but delete plus re-push succeeded. Only a SHA cannot move. GitLab's own `gitlab-org/components` and any well-known publisher are third parties to your project, so a tag pin on them (`@2.2.0`) is a finding as well; a Renovate rule (GL-CAT-16) lowers the cost of the SHA. | See block GL-CAT-10: prints only components on the owned-component allowlist. For each allowlisted project, the `protected_tags` call lists a `"name":"*"` entry whose `create_access_levels` all hold `access_level` 40 or higher. | MUST |
| GL-CAT-11 | Never reference a component in a production pipeline by `@~latest`, a partial version (`@1`, `@1.2`), a branch, or with no `@`. Pin a pre-release only by its full string (`@1.0.1-rc.1`). | Each of these moves without a change in your repository, and `~latest` "could include breaking changes" [GL-F08]. Official READMEs still show `@~latest`. Measured on CE 19.6.3: `@1` and `@~latest` followed a new `1.1.0` release, and `@1.0` resolved to a stray tag `1.0`. | See block GL-CAT-11: prints nothing. Every ref is then a 40-hex SHA, `$CI_COMMIT_SHA`, or a full `[v]x.y.z[-pre]` version. | MUST |

The protected-tags call for GL-CAT-10 is `glab api "projects/$PROJECT/protected_tags"`, where `PROJECT` is the URL-encoded path of the component project. It is a server setting and needs a token.

```sh
# GL-CAT-10: component lines that are not a 40-hex SHA, with this project's own self-test lines removed. Prints only allowlisted owned components
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -n -H -E -e 'component:' -- | grep -v -F -e 'CI_PROJECT_PATH' | grep -v -E -e '@[0-9a-f]{40}([^0-9A-Za-z]|$)'
# GL-CAT-11: allowlist, so any branch name fails. Quotes and braces are tolerated. Prints nothing
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -n -H -E -e 'component:' -- | grep -v -E -e '@([0-9a-f]{40}|[$][{]?CI_COMMIT_SHA[}]?|v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?)([^0-9A-Za-z.+~-]|$)'
```

## Remote and Project Includes

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-12 | Do not use `include:remote`. Vendor the file under `include:local` through a reviewed merge request. If vendoring is impossible, use an immutable URL (a commit SHA in the path), add `integrity: 'sha256-BASE64'` (GitLab 17.9 and later, `remote` only [GL-F14]), and keep any `cache:` at `1 day` or less (GA 19.0 [GL-F15]). A file on the same instance is never a `remote:` include: use `include:project` with a 40-hex `ref` (GL-CAT-13). | A remote include is an unauthenticated fetch of mutable content, and GitLab's security page says to download it and include the local copy. On CE 19.6.3 (as of 2026-12) three things were observed. A wrong hash failed CI Lint with `failed integrity check!`, so the server enforces `integrity` and gitlab-ci-local does not. A `/-/raw/main/` URL served the edit pushed to `main` minutes earlier. `$CI_SERVER_FQDN` expanded inside the `remote:` URL, though the includes page does not list it, and CI Lint returned `blob: null` for the remote include, so nothing records which content was fetched. | See block GL-CAT-12: the first number is 0, or it equals the second number. Recompute a hash with the last command in the block. | MUST |
| GL-CAT-13 | Give every `include:project` a `ref:` that is a full 40-hex SHA or a fully qualified `refs/tags/TAG`. Never omit `ref` and never use a short branch name. | An omitted `ref` is the project's `HEAD`. A bare tag name (`ref: 3.4.0`) resolves to the tag, but reads like a branch name and is as movable as any tag (GL-CAT-10), so write `refs/tags/3.4.0`. A short name that matches both a branch and a tag resolves to the tag, "even if you intended to include the file from a protected branch". | See block GL-CAT-13: both commands print nothing. The first lists each `project:` list item with no `ref:`; the second lists a `ref:` that is not a SHA or `refs/tags/`. Read the second command's hits for a variable that holds a SHA. | MUST |
| GL-CAT-18 | Treat `include: template:` as an include with no pin. Use the stable template name (`Security/SAST.gitlab-ci.yml`) and never the `.latest` edition (`Jobs/SAST.latest.gitlab-ci.yml`) in a production pipeline. Name each template include under `green does not cover:`. | A bundled template is whatever file the server ships when the pipeline is created, so a GitLab upgrade changes your pipeline with no change in your repository. GitLab says "SAST offers a stable template, used by default for production use, and a latest template for testing cutting-edge features" ([SAST docs](https://docs.gitlab.com/user/application_security/sast/), read 2026-12-11). gitlab-ci-local fetches such a file from `gitlab-org/gitlab/-/raw/HEAD/lib/gitlab/ci/templates/...` (seen in its error text, 2026-12-11), so the local gate grades a different file than the server runs. Four of five trees read in this pass used 1 to 4 template includes each; one used the `.latest` editions of three Jobs templates (SAST, Dependency-Scanning, Secret-Detection). The instability of `.latest` is documented by that sentence, not measured here. | See block GL-CAT-18: lists each `template:` include; each `.latest` line is a finding, and each other line is read and named under `green does not cover:`. | SHOULD |

```sh
# GL-CAT-12: remote includes, long and shorthand forms (a script line such as "- curl https://..." is not counted). Prints one number. 0 passes
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -c -E -e '^[[:space:]]*(-[[:space:]]*)?remote:' -e '^[[:space:]]*(-|include:)[[:space:]]+.?https?://' -- | awk -F: '{ s += $NF } END { print s + 0 }'
# GL-CAT-12: integrity lines. When the first number is not 0, it equals this one
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -c -E -e '^[[:space:]]*integrity:[[:space:]]*.?sha256-' -- | awk -F: '{ s += $NF } END { print s + 0 }'
# GL-CAT-18: template includes; a .latest edition is the finding, every other line is read
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -n -H -E -e '^[[:space:]]*(-[[:space:]]+)?template:' --
# GL-CAT-13: a project: list item with no ref: (prints nothing)
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r awk -f "$CHECKS"/include_ref.awk
# GL-CAT-13: a ref: that is neither a 40-hex SHA nor refs/tags/ (prints nothing)
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -n -H -E -e '^[[:space:]]*ref:' -- | grep -v -E -e 'ref:[[:space:]]+.?([0-9a-f]{40}|refs/tags/)'
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-CAT-12: recompute an integrity hash, where FILE is the vendored file
openssl dgst -sha256 -binary "$FILE" | base64
```

## Bumps, Mirrors and Bots

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-14 | Before bumping any pinned component or include, read `git diff OLD..NEW -- templates/` in the component project and render the merged pipeline before and after. Record the old and new SHA in the commit message. Never auto-merge such a bump without that review. An automerged image bump inside a released component is the same trust question (GL-SEC-19). | "No pipelines or notifications trigger when the other project's files change" (`include:remote`; `include:project` words it "when CI/CD configuration files change"). The components page requires review: "Carefully review all changes ... before changing to use an updated commit SHA". | `git log -1 --format=%B` on the bump commit names both SHAs. See block GL-CAT-14: the Renovate config sets no `automerge` for a `gitlabci` or `gitlabci-include` rule, and none for a regex manager that bumps an image tag in a component or in a project that publishes one. A global `automerge: true` is a hit on every manager. | SHOULD |
| GL-CAT-15 | A self-managed instance consumes a gitlab.com component only through a local pull mirror (Premium and later) that has a project description, is marked as a Catalog resource, and has a release pipeline run per tag. Before pinning, confirm that the mirror's tag SHA equals upstream. | Components resolve only on the same instance, mirroring drops the description, and without a release, partial versions return "content not found". | `git ls-remote "$UPSTREAM" "refs/tags/$TAG"` and `git ls-remote "$MIRROR" "refs/tags/$TAG"` print the same SHA. Then post the consumer file to the CI Lint API (`POST /projects/:id/ci/lint`, `content` set to the pipeline YAML): the `includes[].blob` URL of every component include contains the pinned SHA. Measured on CE 19.6.3: each component include's `blob` names the resolved commit, which is how a moved `@1.0.0` pin was detected. | SHOULD |
| GL-CAT-16 | When Renovate manages GitLab includes, map `$CI_SERVER_FQDN` in `registryAliases`, enable `pinDigests` for `gitlabci-include`, and bump SHA-pinned components through a regex `customManagers` entry. Disable the built-in `gitlabci` rule for 40-hex refs. One entry serves one host, because `registryUrlTemplate` is fixed. Tag-pinned components (the GL-CAT-10 owned allowlist) need no custom manager. Never use a template variable that the Renovate docs do not list, such as `{{registryHost}}`. The tested config is the Renovate block under Wrong and Right. | Measured with Renovate 45.28.5 in lookup mode (as of 2026-12, [GL-F49]): the built-in manager bumped a tag pin and skipped `@SHA # 5.2.0` with `invalid-value`. Without an alias, `$CI_SERVER_FQDN` gave `no-result`. The custom entry extracted both SHA pins and proposed the real new commit. The rewritten file text is UNVERIFIED, so this is SHOULD and the GL-CAT-14 review stays mandatory. Digest pinning is documented only for `include:project`. | See block GL-CAT-16: the first command matches, the second matches when any `component:` line carries a 40-hex ref, and the third prints nothing. `renovate --platform=local` logs a `currentDigest` for every SHA-pinned include and no `invalid-value`. | SHOULD |

```sh
# GL-CAT-14: automerge in the Renovate config. Read each hit: a gitlabci or gitlabci-include rule must not set true
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/renovate.json*' ':(glob)**/.renovaterc*' | xargs -0 -r grep -n -H -F -e 'automerge' --
# GL-CAT-16: the alias is mapped (prints a line)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/renovate.json*' ':(glob)**/.renovaterc*' | xargs -0 -r grep -n -H -F -e '"$CI_SERVER_FQDN"' --
# GL-CAT-16: the custom manager reads the digest (prints a line when any component: line carries a 40-hex ref)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/renovate.json*' ':(glob)**/.renovaterc*' | xargs -0 -r grep -n -H -F -e 'currentDigest' --
# GL-CAT-16: an unlisted template variable (prints nothing)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/renovate.json*' ':(glob)**/.renovaterc*' | xargs -0 -r grep -n -H -F -e 'registryHost' --
```

## Wrong and Right

```yaml
# GL-CAT-10 and GL-CAT-11: a full SHA with the version it stands for. Resolve the SHA with the release's tag, never invent one
- component: $CI_SERVER_FQDN/acme/lint/check@~latest                    # wrong: moves with no change here
- component: $CI_SERVER_FQDN/acme/lint/check@0000000000000000000000000000000000000000 # 1.4.2   # right: replace the zeros with the tag's commit
```

```yaml
# GL-CAT-12: vendor the file, review it in a merge request, include it locally
include:
  - remote: https://example.org/-/raw/main/ci/build.yml                 # wrong: mutable, unauthenticated
  - local: ci/vendored/build.yml                                        # right
```

```yaml
# GL-CAT-13: a pinned ref on every include:project
include:
  - project: acme/shared-ci
    file: build.yml                                                     # wrong: no ref, so HEAD
  - project: acme/shared-ci
    ref: refs/tags/v1.2.3                                               # right, or a 40-hex SHA
    file: build.yml
```

```json
{
  "registryAliases": { "$CI_SERVER_FQDN": "gitlab.com" },
  "customManagers": [{
    "customType": "regex",
    "managerFilePatterns": ["/(^|/)\\.gitlab-ci\\.ya?ml$/", "/(^|/)\\.gitlab/.+\\.ya?ml$/"],
    "matchStrings": ["component:\\s*[^/\\s]+/(?<depName>[^@\\s]+)/[^/@\\s]+@(?<currentDigest>[a-f0-9]{40})\\s+#\\s*(?<currentValue>\\d+\\.\\d+\\.\\d+\\S*)"],
    "datasourceTemplate": "gitlab-tags",
    "registryUrlTemplate": "https://gitlab.com",
    "versioningTemplate": "semver"
  }],
  "packageRules": [{ "matchManagers": ["gitlabci"], "matchDepTypes": ["repository"],
                     "matchCurrentValue": "/^[a-f0-9]{40}$/", "enabled": false }]
}
```

Set `registryAliases` and `registryUrlTemplate` to the host that serves the components. The same block is in `templates/renovate.json`.

## What Agents Get Wrong Here

1. **Copying the docs or README example literally.** `@~latest`, a `remote:` include of a `/-/raw/main/` URL, a partial `@1`, and `component: $CI_CATALOG_ROOT/...` copied from a gitlab.com release note, which fails on self-managed. The docs and official READMEs carry these. Checks: the GL-CAT-11 and GL-CAT-12 blocks.
2. **GitHub Actions habits.** A 7-character SHA pin, "a protected tag is immutable" (observed false: a Maintainer's delete and re-push moved `@1.0.0`), and `integrity:` written on `component:` or `project:`. Checks: the GL-CAT-10 block, the `protected_tags` call, and `check-jsonschema --builtin-schema vendor.gitlab-ci` on the pipeline file, which rejects `integrity` next to `component:`.
3. **Trusting a tool as proof or as maintenance.** Assuming Renovate bumps `@SHA # x.y.z` pins out of the box. It skips them with `invalid-value`, so they rot silently. Inventing a `{{registryHost}}` template variable for a custom manager. Trusting gitlab-ci-local, which accepts a wrong `integrity` hash. Checks: the GL-CAT-16 blocks and the dry-run log.
4. **Auto-merging a bump.** A bot PR for a pinned component that lands without a diff read. Check: GL-CAT-14.
5. **Omitting `ref:` on `include:project`.** The include then follows the other project's `HEAD`. Check: the GL-CAT-13 block, then read each `project:` hit.
