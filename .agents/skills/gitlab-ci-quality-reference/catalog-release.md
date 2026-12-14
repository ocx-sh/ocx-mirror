---
title: Component Self-Test and Release
summary: The GL-CAT rows for a component project, covering the self-test at the commit SHA, proof that the job was emitted, the release job and its pinned image, the SemVer tag gate, tag approval, stray tags and the generated README
---

# Component Self-Test and Release

Owns the project that publishes a component: its own `.gitlab-ci.yml`, the release job, the tag gate and the README. A release tag is the Catalog publication, and a published version is not undone by deleting it. How a consumer pins and updates a component is GL-CAT-10 to GL-CAT-16. The component body is the GL-COMP rows. `trigger:` jobs in a self-test follow GL-FLOW-21. The lint gate is the GL-GATE rows.

Contents: [Dates and Versions](#dates-and-versions) · [Scope and Canary](#scope-and-canary) ·
[Self-Test](#self-test) · [Release Job and Tag Gate](#release-job-and-tag-gate) ·
[Tags and Approval](#tags-and-approval) · [README](#readme) · [Wrong and Right](#wrong-and-right) ·
[What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured on a live GitLab CE 19.6.3 with Runner 19.6.2 (docker executor, Linux amd64) [GL-F48]. gitlab.com 19.7 was not measured. Every block below was run on a planted file and its clean twin on 2026-12-11 under GNU tools, mawk and busybox (grep, xargs, awk, sed and sh). The tag commands ran on a local bare repository with the tags `1.0.0`, `v1.0.0`, `1.0.1-rc.1`, `1.1.0`, an annotated `1.2.0` and a stray `1.0`. Re-check a row when GitLab ships a minor release, or after 6 months. Dated facts live in [references/facts.md](references/facts.md).

GL-CAT-03 is retired: merged into GL-FLOW-21. Every `trigger:` job in a self-test sets `strategy: mirror` (GitLab 18.2 and later [GL-F19]), and GL-FLOW-21 owns that row. Never reuse the number GL-CAT-03.

| Fact | Value (as of 2026-12) | Rows |
|---|---|---|
| Catalog tag acceptance (CE 19.6.3, measured) | accepts `1.0.0`, `v1.0.0` and `1.0.1-rc.1`. Accepts `1.0.0+build.1` and lists it as a second version named `1.0.0`. Rejects `1.0` with HTTP 422 and keeps the tag. The docs omit the `v` rule [GL-F09] | 06, 17 |
| Tag and version mutability (CE 19.6.3, measured) | a Maintainer's delete plus re-push moves `@x.y.z`, with a protected `*` tag included. An in-place force-push is declined. Deleting a tag deletes its release [GL-F10] | 08, 17 |
| `release-cli` | deprecated 18.0, removal 20.0 (2027-08-18). The last release is v0.24.0, which bundles glab 1.58.0 [GL-F11] | 05 |
| glab image | `registry.gitlab.com/gitlab-org/cli:v1.138.0`, released 2026-12-09. `latest` had the same digest [GL-F12]. The pinned tag published four releases on CE 19.6.3 | 05 |
| `release:` keyword tooling | needs glab 1.58.0 or later on `PATH` [GL-F13] | 04 |
| Partial versions and `~latest` | Catalog-published projects only. They never select a pre-release [GL-F08] | 17 |

## Scope and Canary

Run every block from the root of the component project. `CHECKS=.claude/skills/gitlab-ci-quality-reference/checks` (the rule's Gate section pins it). `git ls-files` prints paths relative to the current directory. A file list that matches nothing prints nothing, which reads as a pass. Run these canaries first. Any output means the scope is empty; the templates canary is the expected output in a project that publishes no component.

```sh
git ls-files --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | awk 'END { if (NR == 0) print "canary: no root .gitlab-ci.yml" }'
sh "$CHECKS"/gl_files.sh templates | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no component templates listed (expected in a project that publishes none)" }'
```

## Self-Test

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-01 | The project's root `.gitlab-ci.yml` includes every component it ships at `$CI_SERVER_FQDN/$CI_PROJECT_PATH/NAME@$CI_COMMIT_SHA`. Never include it at a tag, branch or `~latest` there. | A SHA is the highest-priority version form, so the commit under test is exactly what a consumer gets. A tag does not exist before release. The development guide requires a `.gitlab-ci.yml` "that validates all the components". | See block GL-CAT-01: the two counts are equal, and the second command prints nothing. Accepted instead, at SHOULD: a project whose components only template YAML a consumer can read and that validates every component's structure and runs fixtures through gitlab-ci-local on each merge request. Measured in four Catalog projects (2026-12-11): one carried the self-test, and three healthy ones (0 of 25, 0 of 14 and 0 of 19 components) used a structural validator or a fixtures lint. A local include of each template (`include: local:` with fixture child pipelines, as one project does for 11 templates, 2026-12-11) is the same SHOULD form: it proves the emitted jobs and the inputs, and cannot test `component.*` context or the `spec` as the Catalog publishes it, so the count check reads `0 of N` for it and the reader judges the form, not the number. A component whose output depends on its inputs at run time keeps the MUST. | MUST |
| GL-CAT-02 | Prove that the component emitted its job. An assertion job has `needs: [EMITTED_JOB]`, so a vanished job fails pipeline creation. A jobs-API count compares `.name == "JOB"`, never `contains(...)`, and sends `JOB-TOKEN: $CI_JOB_TOKEN` with `curl --fail`. The test includes the component twice with distinct `job_name` inputs. | Measured locally: renaming the job produced `needs: [greet-default] ... could not be found`. An audited component's `contains("secret_detection")` passes a renamed job and fails a suffixed duplicate. Without a token, a private project returns `null`, which is a wrong verdict. | See block GL-CAT-02: both commands print nothing. | SHOULD |

```sh
# GL-CAT-01: distinct components the self-test includes at the commit under test, in the root file, the files it includes locally and tests/ (plain, quoted and braced forms count; `@$[[ inputs.* ]]` counts with a read: line). Prints one number
{ sh "$CHECKS"/gl_files.sh pipeline; git ls-files -z --cached --others --exclude-standard -- ':(glob)tests/*.yml'; } | xargs -0 -r awk '/component:/ && match($0, /CI_PROJECT_PATH[}]?\/[A-Za-z0-9._-]+@([$][{]?CI_COMMIT_SHA|[$]\[\[[[:space:]]*inputs\.)/) { s = substr($0, RSTART, RLENGTH); if (s ~ /@[$]\[\[/) viain = 1; sub(/^CI_PROJECT_PATH[}]?\//, "", s); sub(/@.*$/, "", s); seen[s] = 1 } END { for (k in seen) n++; print n + 0; if (viain) print "read: an include passes the version through an input; the caller must set it to CI_COMMIT_SHA (GL-CAT-01)" }'
# GL-CAT-01: components the project ships. Prints one number, equal to the first
sh "$CHECKS"/gl_files.sh templates | tr '\0' '\n' | awk 'END { print NR }'
# GL-CAT-01: a self-test include at any ref other than the commit under test. Prints nothing
{ sh "$CHECKS"/gl_files.sh pipeline; git ls-files -z --cached --others --exclude-standard -- ':(glob)tests/*.yml'; } | xargs -0 -r grep -n -H -E -e 'CI_PROJECT_PATH[}]?/[^@[:space:]]+@[^$]' --
# GL-CAT-02: contains() in the assertion (prints nothing); a jobs-API curl line (it names /jobs) without both JOB-TOKEN and --fail (prints nothing; a release POST or a package upload is GL-FLOW-66, not this row); an assertion with no needs: (prints a line when the file includes a component of this project and no job has needs:)
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e 'contains\(' --
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e 'curl[[:space:]]+-[^#]*/jobs' -- | grep -v -E -e 'JOB-TOKEN.*--fail|--fail.*JOB-TOKEN'
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r awk 'FNR == 1 { if (c && !n) print pf ": read: includes a component of this project and no job has needs:, so nothing proves the job was emitted (GL-CAT-02)"; c = n = 0; pf = FILENAME } /component:.*CI_PROJECT_PATH/ { c = 1 } /needs:/ { n = 1 } END { if (c && !n) print pf ": read: includes a component of this project and no job has needs:, so nothing proves the job was emitted (GL-CAT-02)" }'
```

## Release Job and Tag Gate

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-04 | In the component project, publish only from one job that uses the `release:` keyword with `tag_name: $CI_COMMIT_TAG` and a `script:`. Run it on an image that has glab 1.58.0 or later on `PATH` (`registry.gitlab.com/gitlab-org/cli`) [GL-F13]. Never call the Releases API, `glab release create` or `release-cli create` in a script. | "You must use the `release` keyword ... not the Releases API" ([components docs](https://docs.gitlab.com/ci/components/), read 2026-12-11), and the keyword requires glab 1.58.0 or later. The docs do not say the Catalog ignores an API-created release, and one public project shows it does not: `op_so/components/extra` has no `release:` key, creates releases through `@semantic-release/gitlab` (REST), and the Catalog lists its versions v3.5.8, v3.5.7 and v3.5.6 (GraphQL `ciCatalogResource(...).versions`, read 2026-12-11 on gitlab.com). So the ban rests on the documented requirement, not on a measured refusal: SHOULD. Where a release tool creates the release, record that and check that the Catalog lists the version. | See block GL-CAT-04: the first command prints nothing, and the count prints `1`. A project that releases through a `run:` function or a release tool prints `0`: read GL-FUNC-09 or the tool's config instead. | SHOULD |
| GL-CAT-05 | Pin the release image to an exact `registry.gitlab.com/gitlab-org/cli:vX.Y.Z` (v1.138.0 as of 2026-12, [GL-F12]) in one `RELEASE_IMAGE` variable. Never use `latest`, an untagged name, or `release-cli`. The one exception is `release-cli:v0.24.0` on a server older than 18.0. Let the dependency bot bump the pin. | `release-cli` has been deprecated since 18.0 and is removed in 20.0 [GL-F11], while the registry publishes `vX.Y.Z` tags. `latest` and `v1.138.0` shared one digest on 2026-12-11. The pinned image published four releases on a live CE 19.6.3, so pinning costs nothing. The `release` docs' own example still uses `cli:latest`. | See block GL-CAT-05: prints nothing. | SHOULD |
| GL-CAT-06 | Gate the release on an anchored SemVer pattern, stored once as `SEMVER_TAG: '/^...$/'` and used as `$CI_COMMIT_TAG =~ $SEMVER_TAG`. Add a `.pre` job with `$CI_COMMIT_TAG !~ $SEMVER_TAG` that fails the pipeline. The pattern accepts exactly `MAJOR.MINOR.PATCH` with an optional `-pre` part. It rejects `+build` metadata, two-part tags such as `1.0`, and leading zeros. Use the SemVer grammar in the Wrong and Right section, or its `v?` form for a `v`-prefixed project. SHOULD: pick one tag form per project and never mix `1.0.0` and `v1.0.0`. Bare `x.y.z` is recommended. | Catalog tags "must use semantic versioning". On CE 19.6.3 the server rejected `1.0` with `422 ... Only a lowercase v prefix is allowed` and accepted `1.0.0`, `v1.0.0` and `1.0.1-rc.1` [GL-F09]. `1.0.0+build.1` published and was listed as a second version named `1.0.0`, so the pattern must exclude it. The docs' examples and every consumer pin (`@1.2.3`) use the bare form, and the server's own error text allows a `v`, a documentation gap as of 2026-12. The pattern `/\d+/` matches `nightly1`, `v1` and `2026-12-11` (measured with RE2). A right-hand side without slashes is a substring test. Without the failing job, a bad tag produces no release and a green pipeline. | See block GL-CAT-06: the first command prints nothing, the count is at least `1`, and `gl_lint.py semver` exits 0. A `gl_lint.py semver` note `no SEMVER_TAG variable in any file` means an inline `=~` test or no tag gate at all: read the release rule (the second command prints nothing when the gate is inline). | MUST |
| GL-CAT-07 | Put the release job in the last stage with no `needs:`. Give no job in an earlier stage `allow_failure: true`, `when: manual`, or `rules:` that can skip it on a tag pipeline. | Stage order is the gate. A `needs` on a job that is missing from the tag pipeline fails creation, and a skippable or tolerated test lets an untested tag publish. | See block GL-CAT-07: both commands print nothing. | SHOULD |

```sh
# GL-CAT-04: release: keys. Prints 1 in the repository that owns the release job. A project that publishes through an included template, a run: function or a release tool prints 0 and is checked there
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -c -E -e '^[[:space:]]+release:' -- | awk -F: '{ s += $NF } END { print s }'
# GL-CAT-05: any glab or release-cli image without an exact vX.Y.Z tag (prints nothing)
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'gitlab-org/(cli|release-cli)' -- | grep -v -E -e 'cli:v[0-9]+\.[0-9]+\.[0-9]+'
# GL-CAT-06: a tag match that does not use the stored pattern (prints nothing), then the failing .pre job (prints a count of 1 or more)
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e 'CI_COMMIT_TAG[[:space:]]*[=!]~' -- | grep -v -E -e '[=!]~[[:space:]]*[$]SEMVER_TAG'
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -c -E -e 'CI_COMMIT_TAG[[:space:]]*!~[[:space:]]*[$]SEMVER_TAG' --
# GL-CAT-06: pattern verdicts. The script reads SEMVER_TAG and tests it against the accept list (1.0.0, 1.0.1-rc.1) and the reject list (1.0.0+build.1, 1.0, 01.0.0, nightly1, 2026-12-11). Prints [] and exits 0. Python re approximates RE2 here
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py semver
# GL-CAT-06: a mixed project shows a non-zero count for both commands. The remote is read, because a shallow or fresh CI clone has no tags (0 0 then says nothing)
tags=$(git ls-remote --tags origin 2>/dev/null) || echo "did not run: git ls-remote --tags origin failed"
printf '%s\n' "$tags" | grep -v -F -e '^{}' | grep -c -E -e 'refs/tags/v[0-9]'
printf '%s\n' "$tags" | grep -v -F -e '^{}' | grep -c -E -e 'refs/tags/[0-9]'
# GL-CAT-07: tolerated or manual lines (prints nothing for tests; a manual publish or the release job itself is not a finding: read the job of each hit), then needs: inside the release job (prints nothing)
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e 'allow_failure:[[:space:]]*true' -e 'when:[[:space:]]*manual' --
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r awk '/^release:/ { r = 1; next } /^[^[:space:]#]/ { r = 0 } r && /needs:/ { print FILENAME ":" FNR }'
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-CAT-04: Releases API or CLI release creation in a script (prints nothing)
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'api/v4/projects/[^[:space:]]*/releases' -e 'glab release create' -e 'release-cli create' --
```

## Tags and Approval

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-08 | An agent never creates or pushes a release tag on its own initiative. It tags only a commit whose pipeline passed every self-test, and only after the user approves that exact SHA. | The tag pipeline is the Catalog publication. A release that already exists is never updated ("the job with the `release` keyword fails"), and pulling it back means deleting it by hand. | Procedure: record the green SHA from the pipeline that passed. After tagging, `git rev-parse "$TAG^{commit}"`, where `TAG` is the new tag, prints that SHA. | SHOULD |
| GL-CAT-17 | Keep only release-shaped tags in a component project. When the GL-CAT-06 gate rejects a pushed tag, delete that tag, after the user approves the deletion (GL-CAT-08 applies). Never reuse a deleted version number for different code. | On CE 19.6.3 (as of 2026-12) a rejected release did not remove its tag. The stray `1.0` then answered every consumer's `@1.0`, because a tag outranks a partial version [GL-F08]. Deleting a released tag also deletes its release, and re-pushing the name re-publishes different code under the same version [GL-F10]. | See block GL-CAT-17: prints nothing. | SHOULD |

```sh
# GL-CAT-17: tags that are not release-shaped (prints nothing). Annotated-tag peel lines are skipped
if [ -z "$(sh "$CHECKS"/gl_files.sh templates | tr -d '\0')" ]; then echo "not a component project: GL-CAT-17 does not apply"; else git ls-remote --tags origin | awk '{ print $2 }' | grep -v -E -e '\^\{\}$' | sed 's#^refs/tags/##' | grep -v -E -e '^v?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$'; fi
```

## README

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-CAT-09 | Never hand-maintain a README input table. Either generate it from `spec:inputs` between `<!-- inputs:NAME -->` markers and fail a CI `--check` job on any diff, or replace it with a link to the Catalog page. | Hand-written tables miss 136 of 635 input names (21%) in an audit of public components. Generated ones drift 0 to 1. The two GitLab pages contradict each other, and this rule settles that. | See block GL-CAT-09: the marker count equals the component count, the CI file runs the generator with a check (read each hit: an unrelated `--check` is not the generator), and the last command prints nothing. | SHOULD |

```sh
# GL-CAT-09: generated-table markers in the README. Prints one count per file, which equals the component count printed next
git ls-files -z --cached --others --exclude-standard -- ':(glob)README.md' | xargs -0 -r grep -c -E -e '<!-- inputs:[a-z0-9_-]+ -->' --
sh "$CHECKS"/gl_files.sh templates | tr '\0' '\n' | awk 'END { print NR }'
# GL-CAT-09: the CI file runs a check (prints a line). The line must name the generator that writes the README markers: a --check of an unrelated linter, such as ruff format --check, does not count. Then the README has no hand-written table header (prints nothing)
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e '--check' -e 'git diff --exit-code' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)README.md' | xargs -0 -r grep -n -H -F -e '| Input' --
```

## Wrong and Right

```yaml
# GL-CAT-01: the self-test includes the commit under test
include:
  - component: $CI_SERVER_FQDN/$CI_PROJECT_PATH/lint@main              # wrong: tests an old tag or branch head
  - component: $CI_SERVER_FQDN/$CI_PROJECT_PATH/lint@$CI_COMMIT_SHA    # right
```

```yaml
# GL-CAT-05: a pinned glab image in one variable. Check the exact tag against the registry (GL-F12) before copying v1.138.0
variables:
  RELEASE_IMAGE: registry.gitlab.com/gitlab-org/release-cli:latest     # wrong: deprecated, and latest moves
  RELEASE_IMAGE: registry.gitlab.com/gitlab-org/cli:v1.138.0           # right
```

```yaml
# GL-CAT-06: an anchored SemVer pattern, stored once, plus a job that fails a bad tag
release:
  rules:
    - if: $CI_COMMIT_TAG =~ /\d+/                                     # wrong: matches nightly1, v1 and 2026-12-11
variables:
  SEMVER_TAG: '/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-((0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(\.(0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?$/'
check-tag:
  stage: .pre
  rules:
    - if: $CI_COMMIT_TAG && $CI_COMMIT_TAG !~ $SEMVER_TAG
  script:                                                           # right: a bad tag fails loudly
    - echo "tag is not SemVer"
    - exit 1
```

```markdown
<!-- GL-CAT-09, wrong: a table written by hand, which drifts -->
| Input | Default |
|---|---|
| job_name | lint |

<!-- GL-CAT-09, right: a table that a CI job regenerates and checks with --check -->
<!-- inputs:lint -->
<!-- /inputs:lint -->
```

## What Agents Get Wrong Here

1. **Copying the docs example literally.** `cli:latest` for the release image, `/\d+/` for the tag test, an `include:` of `@main` in the self-test. The docs and official READMEs carry these, so the model reproduces trusted text. Checks: the GL-CAT-05 and GL-CAT-06 blocks and the GL-CAT-01 second command.
2. **Stale-era habits.** The `release-cli` image, a release through a Releases-API `curl`, no `strategy: mirror` on a self-test trigger (GL-FLOW-21), `strategy: depend`. Checks: the GL-CAT-04 and GL-CAT-05 blocks, and the GL-FLOW-21 row.
3. **Completing the task literally.** "Let me tag v1.0.0", adding `allow_failure` or a skipping `rules` to a red test, and "fixing" a stray or bad release tag by deleting it and pushing the same version on new code, which moves every consumer's tag pin. Checks: GL-CAT-08 (refusal), the GL-CAT-07 block, and GL-CAT-17 (never reuse a version number).
4. **GitHub Actions habits.** Mixing `v1.0.0` and `1.0.0` tags in one project, `+build` metadata, two-part `1.0` tags, and a 7-character SHA. Checks: the GL-CAT-06 pattern test, the two tag-form counts, and the GL-CAT-17 listing.
5. **Trusting a green local run.** gitlab-ci-local skips interpolation functions and the `release:` keyword, so a green run proves shape, not publication. Route to GL-GATE-03 and GL-GATE-09. Run the CI Lint API on the self-test, and list what no local tool proved.
6. **A hand-written README table.** Inputs drift from the header within a release or two. Check: the GL-CAT-09 block.
