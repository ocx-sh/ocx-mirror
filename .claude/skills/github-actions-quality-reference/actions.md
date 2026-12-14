---
title: Composite, JavaScript and Docker Actions
summary: The GHA-UNIT rows for action.yml metadata, runtime values, same-repository references, bundled scripts, committed JavaScript dist and Docker final stages, plus the composite ban on background and parallel steps
---

# Composite, JavaScript and Docker Actions

Owns what an `action.yml` must declare and how its code is bundled: input and output metadata, `runs.using`, the `$/` self-reference, composite limits, script paths, the committed JavaScript `dist/` and the Dockerfile's final stage. Choosing the unit kind and the `workflow_call` contract are separate rows. Consumer pin policy is the GHA-PIN rows. Release and versioning of the unit are separate rows. Shell inside `run:` is the shell-quality CI rows.

Contents: [Dates and Versions](#dates-and-versions) · [Source Lists](#source-lists) ·
[Metadata](#metadata) · [Runtime and References](#runtime-and-references) ·
[Bundled Code](#bundled-code) · [Wrong and Right](#wrong-and-right) ·
[What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Read 2026-12-11. Re-check a row when actionlint, zizmor or the runner ships a release, or after 90 days. `[GHA-Fnn]` ids are rows of [references/facts.md](references/facts.md). Cells marked `see block` were run on 2026-12-11 against a planted file and its clean twin, under GNU tools, busybox and mawk, and the `checks/` scripts ran on the same files. IDs here are GHA-UNIT-03, 05, 09 to 15, 23 and GHA-FLOW-17.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| Node 20 runtime | Retired 2026-09-23. JavaScript actions run on Node 24 and the opt-out `ACTIONS_ALLOW_USE_UNSECURE_NODE_VERSION` is removed [GHA-F34]. The docs still list `node20`, so the valid `runs.using` values are `node24`, `composite` and `docker`. The SchemaStore enum still lists `node20` [GHA-F11]. actionlint 1.7.12 and zizmor 1.33.1 do not flag `node20` | [changelog](https://blog.github.com/changelog/2026-09-24-node-20-is-no-longer-available-in-github-actions/), [metadata syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax), fetched and measured 2026-12-11 | 10 |
| `$/` self-repository syntax | github.com only, not GHES. Runner 2.336.0 in workflows, 2.338.0 in action manifests [GHA-F33] | [changelog 2026-07-30](https://blog.github.com/changelog/2026-07-30-reference-same-repository-actions-with-self-repository-syntax/), [runner v2.338.0](https://github.com/actions/runner/releases/tag/v2.338.0) | 09 |
| actionlint and `$/` | Latest release 1.7.12, 2026-03-30 [GHA-F01]. [PR 732](https://github.com/rhysd/actionlint/pull/732) is open and unmerged, checked 2026-12-11. 1.7.12 rejects `$/` with two different messages, one at step level and one at job level, and checks no interface at a `$/` call site: an unknown `with:` key is reported at the `./` site and not at the `$/` one [GHA-F03] | measured 2026-12-11 | 09 |
| zizmor `self-repository` | Audit exists since zizmor 1.30.0, measured with 1.33.1 [GHA-F04] | [audits](https://docs.zizmor.sh/audits/#self-repository) | 09 |
| Composite `pre` and `post` | Unsupported. [actions/runner#1478](https://github.com/actions/runner/issues/1478) is open since 2021-11-12 with the label `future`. No linter flags a composite `post:` | checked 2026-12-11 | 11 |
| Background steps | `background`, `parallel`, `wait`, `wait-all` and `cancel` since 2026-06-25, github.com and GHEC only [GHA-F32]. A self-hosted runner needs v2.335.0, and v2.336.0 is the advised floor because it fixed "Canceled background steps should not impact job result" | [changelog](https://github.blog/changelog/2026-06-25-actions-steps-can-now-be-run-in-parallel), [workflow-syntax](https://github.com/github/docs/blob/main/content/actions/reference/workflows-and-actions/workflow-syntax.md) | FLOW-17 |
| act | 0.2.99 reproduced the `required: true` gap [GHA-F12] | measured 2026-12-11 | 03 |
| Docker action docs | "Do not use the `USER` instruction in your `Dockerfile`, because you won't be able to access the `GITHUB_WORKSPACE` directory". `WORKDIR`: "It's recommended to not use" it. Exec-form `args` "won't run in a command shell" | [Dockerfile support](https://docs.github.com/en/actions/reference/workflows-and-actions/dockerfile-support), re-fetched 2026-12-11 | 15 |

## Source Lists

A grep over an empty list prints nothing, which reads as a pass. Run every block from the repository root, with `CHECKS` set to the checks directory of this skill (`.claude/skills/github-actions-quality-reference/checks` in a project install). Every block skips `checks/fixtures/` trees, because the planted violations there are test data. Run the canary first.

```sh
: "${CHECKS:=.claude/skills/github-actions-quality-reference/checks}"
# canary: any output means a list is empty, so a silent block below proves nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no action files" }'
```

## Metadata

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-UNIT-03 | Never rely on an action input's `required: true`. Give optional inputs a `default`. Enforce mandatory inputs in code (`core.getInput(name, { required: true })`) or in a first step that exits non-zero when the input is empty. | The docs say "Actions using `required: true` will not automatically return an error if the input is not specified" ([metadata syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax)). A missing input becomes a silent empty string. Reproduced under act 0.2.99 [GHA-F12]. | see block GHA-UNIT-03: for each hit, find the code-side or first-step check. `actionlint` on a calling workflow in the same repository reports `missing input` for a required input at a `./` call. | MUST |
| GHA-UNIT-05 | Give every declared composite-action output a `value: ${{ steps.ID.outputs.NAME }}`, and give the referenced step that `id`. | An output without `value` is always empty, and actionlint 1.7.12 and zizmor 1.33.1 are both silent about it (measured 2026-12-11). | see block GHA-UNIT-05. It prints nothing. Then read each `value:` and confirm that the step `id` it names exists. | MUST |
| GHA-UNIT-13 | Spell the input deprecation key `deprecationMessage`, in exactly that camelCase. | `deprecation-message` is an invalid key. actionlint rejects the metadata file, and zizmor accepts it silently, so the warning never shows. A published action carried the wrong spelling in two places. | see block GHA-UNIT-13. It prints nothing. | MUST |

```sh
# GHA-UNIT-03: every required: true in an action. For each hit, find the code-side or first-step check
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e 'required:[[:space:]]*true' --
# GHA-UNIT-05: composite actions only. Each line names an output without value. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r awk -f "$CHECKS"/composite_outputs.awk --
# GHA-UNIT-13: prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -i -E -e 'deprecation[-_]message' --
```

## Runtime and References

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-UNIT-09 | Reference same-repository actions and reusable workflows as `$/path` on github.com. Keep `./path` in three cases and suppress zizmor `self-repository` deliberately there: on GHES; on self-hosted runners older than 2.336.0 (workflows) or 2.338.0 (action manifests); in the same-repository test callers of GHA-UNIT-16 while actionlint is at 1.7.12. While actionlint is at 1.7.12, add the two dated ignores in block GHA-UNIT-09 ignores: the first covers step-level `uses:`, the second job-level reusable-workflow `uses:`. | `$/` resolves to the running commit with no checkout. It follows the caller's pinned SHA and counts as a pin, so GHA-PIN-01 exempts both `$/` and `./` from its 40-hex rule. `./` depends on what is on disk in the workspace. As of 2026-12 `$/` works from runner 2.336.0 in workflows and 2.338.0 in manifests [GHA-F33]. actionlint 1.7.12 rejects `$/` and checks no interface at a `$/` call (Dates and Versions). With only the first ignore, actionlint exits 1 on a job-level `uses: $/.github/workflows/x.yml`. With both it exits 0 (measured 2026-12-11). | see block GHA-UNIT-09: the first command lists the leftover `./` references, and a local `zizmor --offline .` reports `self-repository` for the same lines. The GHA-PIN-09 gate stays online. | SHOULD |
| GHA-UNIT-10 | Declare `runs.using: node24` on every JavaScript action. As of 2026-12 the only valid values are `node24`, `composite` and `docker`. `node20` is still listed in the docs but is retired. | Node 20 was retired on 2026-09-23 and JavaScript actions now run on Node 24 [GHA-F34]. No linter flags `node20`, so this grep is the gate. | see block GHA-UNIT-10. It prints nothing. | MUST |
| GHA-UNIT-11 | Never declare `pre:`, `post:`, `pre-if:` or `post-if:` in a composite action. When cleanup is needed, use a JavaScript action (`post:` plus `core.saveState` and `core.getState`), or let a nested action carry its own post step. | The docs define `pre` and `post` for JavaScript and Docker actions only. [actions/runner#1478](https://github.com/actions/runner/issues/1478) has been open since 2021-11-12 with the label `future` (as of 2026-12). Linters are silent about a composite `post:`. | see block GHA-UNIT-11. It prints nothing. It reads only the direct children of `runs:`, so an input named `post` or `pre-if` does not trip it. | MUST |
| GHA-UNIT-12 | In a composite action, reach bundled scripts and files through `${{ github.action_path }}` or `$GITHUB_ACTION_PATH`. Pass inputs into `run:` through step `env:`, and never rely on `INPUT_*` variables. | The working directory is the caller's workspace, so a relative `./script.sh` resolves inside the consumer's repository ([composite action tutorial](https://docs.github.com/en/actions/tutorials/create-actions/create-a-composite-action)). `INPUT_*` was empty in composites under act, and real-runner behaviour is not established, so do not depend on it. The injection side of `${{ inputs.x }}` in `run:` belongs to the SH-CI rows and the GHA-SEC rows. | see block GHA-UNIT-12: each hit must be rewritten through `action_path`, and the `INPUT_` grep prints nothing in a composite action: it reads composite files only and drops a step `env:` line that sets `INPUT_X: ${{ inputs.x }}`, which is the form the row recommends (trivy-action printed 18 such lines before the filter, 2026-12-11). The first grep also reads `./.github/...` and `./.ci/...` paths and a `chmod +x ./x` (otel `setup-go-tools/action.yml`, 2026-12-11), and is silent on `${{ github.action_path }}/x.sh` and on `uses: ./other`. A repo-local composite that no other repository calls (`uses: ./.github/actions/x`) runs in the workspace of its own repository, so a path rooted at that repository resolves: the hit there is SHOULD at most; a published action owes `action_path` in full. | SHOULD |
| GHA-FLOW-17 | Never declare `background` or `parallel` steps inside a composite action. Read a background step's outputs only after a `wait` or `wait-all` that includes it. Never put `if:` on `wait`, `wait-all` or `cancel`. | As of 2026-12 workflow-syntax documents these limits: "You cannot use `background` on steps inside a composite action", "You cannot use `parallel` inside a composite action", and a `wait`, `wait-all` or `cancel` step "always runs and does not support the `if` conditional". `wait`, `wait-all` and `cancel` inside a composite are not documented as banned, but with no background step to target they are pointless. The keywords are new in 2026, so models do not know them. They exist on github.com and GHEC only, with the runner floors in Dates and Versions [GHA-F32]. | see block GHA-FLOW-17. It prints nothing in composite actions. It matches step keys only, so an input named `wait` or `parallel` at 2-space indentation does not hit. | SHOULD |

```sh
# GHA-UNIT-09: leftover ./ references to the same repository
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e 'uses:[[:space:]]+\./' --
# GHA-UNIT-09 ignores, a one-off form (an example, not a check: name the caller file, or actionlint lints every workflow). The same two entries are in templates/actionlint.yaml. Measured with actionlint 1.7.12 on 2026-12-11: exit 1 with the first only on a job-level $/ call, exit 0 with both
# actionlint -ignore 'invalid format because ref is missing' -ignore 'is not following the format "owner/repo/path/to/workflow.yml@ref"' .github/workflows/CALLER.yml
# GHA-UNIT-10: any runs.using other than node24, composite or docker. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e '^[[:space:]]+using:' -- \
  | grep -v -E -e "using:[[:space:]]*['\"]?(node24|composite|docker)['\"]?[[:space:]]*(#.*)?$"
# GHA-UNIT-11: composite actions only. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r awk -f "$CHECKS"/composite_prepost.awk --
# GHA-UNIT-12: scripts reached through a relative path. Each hit needs action_path
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e '(run:[[:space:]]*|^[[:space:]]+|chmod [-+a-z]+ )((bash|sh)[[:space:]]+)?\./[A-Za-z.]' --
# GHA-UNIT-12: INPUT_ reads in composite action files. Prints nothing. A step env: mapping that sets INPUT_X from an expression is the compliant form and is dropped
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | HAS='using:[[:space:]]*.?composite' xargs -0 -r awk -f "$CHECKS"/file_gate.awk -- | tr '\n' '\0' \
  | xargs -0 -r grep -n -H -F -e 'INPUT_' -- \
  | grep -v -E -e 'INPUT_[A-Z0-9_]+:[[:space:]]*.?[$][{][{]'
# GHA-FLOW-17: background or parallel step keys in an action. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e '^( +- +| {6,})(background|parallel):' --
```

## Bundled Code

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-UNIT-14 | A JavaScript action commits its bundled `dist/`, and CI rebuilds it and fails on drift: `npm ci --ignore-scripts && npm run build && git diff --exit-code -- dist/`. Pass path inputs through `env:`. | Consumers run the committed bundle, not `src/`. Lifecycle scripts are a supply-chain path. Measured 2026-12-11 on 16 public JavaScript actions: all 16 commit the bundle and 13 guard it. Two further actions measured later (peaceiris `actions-gh-pages`, JamesIves `github-pages-deploy-action`, 2026-12-11) build `lib/` in CI or at release and commit it only to the tag or a `releases/*` branch, so `main` has no bundle and actionlint prints `file "lib/index.js" does not exist ... "main" key in "runs"` on every `uses: ./` self-test: a known tool limit when a build step precedes the call, not a missing bundle. The shared `check-dist` workflow of `actions/reusable-workflows` interpolates `${{inputs.dist-path}}` into `run:`, so copy its shape but not that line. | see block GHA-UNIT-14: the first command finds the guard, and the second prints nothing. | SHOULD |
| GHA-UNIT-15 | The final stage of a Docker action's Dockerfile sets no `USER`. It should also set no `WORKDIR`, and it should use a wrapper-script entrypoint when it needs shell expansion. A builder stage in a multi-stage build may use both. | Dates and Versions quotes the docs: `USER` blocks access to `GITHUB_WORKSPACE`, `WORKDIR` is only discouraged because GitHub mounts the workspace over it, and exec-form `args` run with no shell. Pinning `runs.image` by digest is a GHA-PIN concern, and the docs are silent on it. | `sh "$CHECKS"/docker_final_stage.sh` prints nothing. It reads only the Dockerfile named by `runs.image`, and only after its last `FROM`. A `USER` hit is a MUST failure, a `WORKDIR` hit a SHOULD finding. `USER root` (or `0`, `root:root`) is not a hit: GitHub's Dockerfile-support page recommends running as root, and it does not block `GITHUB_WORKSPACE` (yq's action Dockerfile, 2026-12-11). | MUST for `USER`; SHOULD for `WORKDIR` and the wrapper entrypoint |
| GHA-UNIT-23 | An action's own entrypoint never evaluates text built from its inputs: no `eval`, `sh -c` or `bash -c` over an input, no JavaScript `exec`, `execSync` or `spawn` with `shell: true` over one. Pass arguments to the tool as an array or as separate quoted words. Document an input that is deliberately a command line as such, and read GHA-SEC-02 for the consumer side. | GHA-SEC-02 tells a consumer not to feed attacker text to an input the action evaluates, and assumes the action does evaluate. Nothing told the author not to. A measured Docker action builds `RESULTS=$(eval "$COMMAND" "$flags")` from an `args:` list that holds `${{ inputs.dockerfile }}`, so one input value is a command (hadolint-action `hadolint.sh`). It is MUST: three repositories were measured (hadolint-action `eval`, s3-sync-action `sh -c "aws s3 sync ... $*"` over every `args:` word, yq `github-action/entrypoint.sh`, 2026-12-11). | See block GHA-UNIT-23: it lists evaluation sites in the scripts a unit ships and in its action source. Read each hit for an input-derived operand. It drops comment lines, `exec.exec(` (the `@actions/exec` argv-array form this row prescribes) and `RegExp.exec(`; a bare `exec(` stays (a `child_process` import is the case it catches). It scans only the directories that hold an `action.yml` with `runs:`, never the product tree around a unit (1,732 irrelevant lines on one application repository before the scope). `dist/` and `node_modules/` are skipped on purpose: fix the source. | MUST |

```sh
# GHA-UNIT-14: the drift guard
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' \
  | xargs -0 -r grep -n -H -E -e 'git diff .*--exit-code' --
# GHA-UNIT-23: evaluation sites in a unit's own scripts and source, only under a directory that holds an action.yml with runs:. Read each hit for an operand that comes from an input
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | HAS='^runs:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk -- \
  | while IFS= read -r a; do d=${a%/*}; [ "$d" = "$a" ] && d=''; p=${d:+$d/}; git ls-files -z --cached --others --exclude-standard -- ":(glob)${p}**/*.sh" ":(glob)${p}**/src/**/*.js" ":(glob)${p}**/src/**/*.ts" ":(glob)${p}**/src/**/*.mjs" ":(glob)${p}action.yml" ":(glob)${p}action.yaml" ':(exclude,glob)**/dist/**' ':(exclude,glob)**/node_modules/**' ':(exclude,glob)**/fixtures/**'; done \
  | xargs -0 -r grep -n -H -E -e '(^|[^[:alnum:]_])eval[[:space:]]|(sh|bash)[[:space:]]+-c[[:space:]]|execSync\(|execFile\(|spawn\(|(^|[^[:alnum:]_.])exec\(|shell:[[:space:]]*true' -- \
  | grep -v -E -e ':[0-9]+:[[:space:]]*(//|#|[*])'
# GHA-UNIT-14: npm ci without --ignore-scripts. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e 'npm ci' -- \
  | grep -v -F -e '--ignore-scripts'
```

## Wrong and Right

```yaml
# GHA-UNIT-05. Wrong: no value, so the output is always empty
outputs:
  version:
    description: Resolved version
# Right: mapped from a step with an id
outputs:
  version:
    description: Resolved version
    value: ${{ steps.resolve.outputs.version }}
runs:
  using: composite
  steps:
    - id: resolve
      shell: bash
      run: echo "version=1.2.3" >> "$GITHUB_OUTPUT"
```

```yaml
# GHA-UNIT-09. Wrong: a same-repository call that depends on the workspace
- uses: ./.github/actions/setup
# Right on github.com: resolves to the running commit, no checkout needed
- uses: $/.github/actions/setup
```

```yaml
# GHA-UNIT-10. Wrong: a retired runtime
runs:
  using: node20
  main: dist/index.js
# Right
runs:
  using: node24
  main: dist/index.js
```

```yaml
# GHA-UNIT-11. Wrong: a composite with a post step, which is ignored
runs:
  using: composite
  post: cleanup.sh
# Right: a JavaScript action carries main and post
runs:
  using: node24
  main: dist/main.js
  post: dist/post.js
```

```yaml
# GHA-UNIT-12. Wrong: resolves inside the consumer's workspace
- shell: bash
  run: ${{ github.workspace }}/scripts/x.sh
# Right: resolves inside the action
- shell: bash
  run: ${{ github.action_path }}/scripts/x.sh
```

```yaml
# GHA-UNIT-13. Wrong: an invalid key
inputs:
  old-name:
    deprecation-message: Use new-name
# Right
inputs:
  old-name:
    deprecationMessage: Use new-name
```

```dockerfile
# GHA-UNIT-15. Wrong: the final stage sets USER and WORKDIR
FROM alpine:3.20
USER app
WORKDIR /app
ENTRYPOINT ["/entrypoint.sh"]
# Right: no USER and no WORKDIR in the final stage
FROM alpine:3.20
ENTRYPOINT ["/entrypoint.sh"]
```

## What Agents Get Wrong Here

1. **Stale-era recall.** Writing `runs.using: node20` or `node16`, quoting old reusable-workflow limits, or "fixing" a `$/` actionlint error by reverting to `./` instead of adding the two dated ignores. Check: the GHA-UNIT-10 grep, the Dates and Versions table and block GHA-UNIT-09 ignores.
2. **Metadata that looks enforced but is not.** Treating `required: true` as validation, declaring a composite output with no `value`, spelling `deprecation-message` in kebab case, and adding `post:` to a composite. Check: GHA-UNIT-03, GHA-UNIT-05, GHA-UNIT-11 and GHA-UNIT-13, plus actionlint through a same-repository caller. zizmor is a security linter and is silent on all four.
3. **Silent tool failure read as a pass.** zizmor prints `failed to validate ... as action` for a composite `run:` step without `shell:` and drops the file, so it reports 0 findings. actionlint run against `action.yml` directly, or from the wrong working directory, resolves `./` against another repository and reports phantom findings. Check: treat that zizmor warning as a failure, and run actionlint with the working directory at the repository root on workflows only. Gate configuration belongs to the GHA-GATE rows.
4. **New keywords copied everywhere.** Putting `background` or `parallel` in a composite, or `$/` on a GHES repository or an old self-hosted runner. Check: GHA-FLOW-17 and the runner floors in GHA-UNIT-09.
