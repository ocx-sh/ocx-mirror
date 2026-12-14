---
title: Reusable Workflows and the Unit Contract
summary: The GHA-UNIT rows for choosing between a composite, JavaScript or Docker action and a reusable workflow, and for the workflow_call contract covering typed inputs, outputs, declared secrets and the permission ceiling
---

# Reusable Workflows and the Unit Contract

Owns the choice of unit kind and the `workflow_call` contract: what a caller may pass in, what a callee may hand back, which secrets cross the call and how far permissions reach. The `secrets: inherit` ban is the GHA-TOK rows. Consumer pin policy is the GHA-PIN rows. The aggregate required-check gate and the caller-callee concurrency rule are the GHA-FLOW rows. Shell inside `run:` is the shell-quality CI rows. The lint gate is the GHA-GATE rows.

Contents: [Dates and Versions](#dates-and-versions) · [Source Lists](#source-lists) ·
[Choose the Unit](#choose-the-unit) · [The workflow_call Contract](#the-workflow_call-contract) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Read 2026-12-11. Re-check a row when actionlint or zizmor ships a release, or after 90 days. `[GHA-Fnn]` ids are rows of [references/facts.md](references/facts.md). Cells marked `see block` were run on 2026-12-11 against a planted file and its clean twin, under GNU tools, busybox and mawk. IDs GHA-UNIT-01, 02, 04, 06 and 07 live here. GHA-UNIT-08 is retired: merged into GHA-FLOW-11, the same control (a caller and its callee must not share a concurrency group), where the MUST carries the measurement.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| Reusable-workflow limits | 10 levels of nesting and 50 unique reusable workflows per top-level file, up from 4 and 20 [GHA-F35]. Kept as a fact, not a rule, because no measured caller came near it. `workflow_dispatch` takes 25 top-level inputs, up from 10 | [changelog 2025-11-06](https://blog.github.com/changelog/2025-11-06-new-releases-for-github-actions-november-2025/), [changelog 2025-12-04](https://blog.github.com/changelog/2025-12-04-actions-workflow-dispatch-workflows-now-support-25-inputs/) | 02, 06 |
| Docker actions | Run on Linux runners only | [custom actions](https://docs.github.com/en/actions/concepts/workflows-and-actions/custom-actions), fetched 2026-12-11 | 01 |
| actionlint 1.7.12 | Checks a `./` caller's interface: a missing `type`, unknown `with:` keys, a missing required input, an undeclared secret, an undefined output name. Does not check the value type passed in `with:`, a missing `description` or a callee permission above the caller's ceiling [GHA-F01] | local run, 2026-12-11 | 02, 04, 06, 07 |
| zizmor 1.33.1 | Silent on a callee that asks for more permissions than its caller grants [GHA-F04] | local run, 2026-12-11 | 07 |
| Scoped secrets | Announced with no implicit inheritance, no GA changelog found | [security roadmap](https://blog.github.com/news-insights/product-news/whats-coming-to-our-github-actions-2026-security-roadmap/), 2026-03-26, status 2026-12-11 | 06 |

## Source Lists

A grep over an empty list prints nothing, which reads as a pass. Run every block from the repository root, with `CHECKS` set to the checks directory of this skill (`.claude/skills/github-actions-quality-reference/checks` in a project install). Run the canary first.

```sh
: "${CHECKS:=.claude/skills/github-actions-quality-reference/checks}"
# canary: any output means a list is empty, so a silent block below proves nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no workflow files" }'
```

## Choose the Unit

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-UNIT-01 | Choose the unit kind by the first constraint that rules out the others. Windows or macOS needed: not Docker. Cleanup after the job (`post`) needed: JavaScript, or Docker. Several jobs, `runs-on`, services, an `environment` gate or first-class `secrets:` needed: a reusable workflow. Otherwise: a composite action. | Each kind has a hard limit that the wrong choice finds only in production. Docker is Linux-only ("Docker container actions can only execute on runners with a Linux operating system"). A composite has no `post`. A reusable workflow replaces a whole job and cannot add steps to the calling job. | see block GHA-UNIT-01. Each Docker action needs a stated reason why Linux-only is acceptable. Reading heuristic: a composite that documents "call twice with `if: always()`" is a JavaScript action in disguise. | SHOULD |

```sh
# GHA-UNIT-01: Docker actions. Each hit needs a stated reason that Linux-only is acceptable
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e "using:[[:space:]]*['\"]?docker" --
```

## The workflow_call Contract

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-UNIT-02 | Give every `on.workflow_call` input a `type` (`boolean`, `number` or `string` only) and either `required: true` or an explicit `default`. Also give it a `description`. Keep the `choice` and `environment` types for `workflow_dispatch` only. | An unset input silently becomes `false`, `0` or `""`, and an unset boolean cannot be told from `false`. The platform requires only `type` ([workflow-syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)). `description` is house policy for the interface contract, and no tool checks it. | see block GHA-UNIT-02: list the callees, then read each `inputs:` block for `type`, `required` or `default`, and `description`. Run `actionlint` with the working directory at the repository root: it flags a missing `type`, unknown `with:` keys and missing required inputs at `./` callers. | MUST for `type` and `required` or `default`; SHOULD for `description` |
| GHA-UNIT-04 | Return data from a reusable workflow only through `on.workflow_call.outputs`, mapped from job outputs. Never expect the caller's `env:`, the callee's `env:` or `$GITHUB_ENV` to cross the call. Read inputs from the `inputs` context. | The docs say the caller's env is not propagated, that you cannot use `GITHUB_ENV` "to pass values to job steps in the caller workflow", and that `with:` inputs "are not available as environment variables" ([reusing configurations](https://docs.github.com/en/actions/reference/workflows-and-actions/reusing-workflow-configurations)). | see block GHA-UNIT-04. No caller step may read what a hit writes. actionlint flags undefined output names at the caller. | MUST |
| GHA-UNIT-06 | Declare every secret a reusable workflow uses under `on.workflow_call.secrets`, set `required: true` on each one the callee cannot run without, and re-pass it explicitly at each nested call. A composite or JavaScript action receives a secret only as an input or in step `env:`, and a composite has no `secrets` context. | Secrets reach "only ... directly called workflow" ([how-to](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows)). A secret that is not passed resolves to an empty string, and only `required: true` on the declared secret fails the run. actionlint flags a caller that passes an undeclared secret. The `secrets` context "is not available for composite actions" ([contexts](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts)). | see block GHA-UNIT-06: the first command prints nothing. Reading heuristic: each `uses:` inside a callee that needs a secret lists it under `secrets:`. | MUST |
| GHA-UNIT-07 | Set `permissions:` on the calling job as the ceiling, and keep every callee job's `permissions:` a subset of it. Treat a raised callee permission as a breaking change (GHA-UNIT-21). | The docs say callee permissions "can be only downgraded (not elevated)" along the whole chain ([reusing configurations](https://docs.github.com/en/actions/reference/workflows-and-actions/reusing-workflow-configurations)). No local tool catches a callee asking for more: actionlint exits 0 and zizmor is silent (measured 2026-12-11). Not measured as of 2026-12: whether the runtime rejects or clamps the excess, so the failure may be loud or silent. | Reading heuristic. For every job-level `uses:`, list the calling job's grants. Then check that each `permissions:` key in every job of the callee is at or below them. | MUST |

```sh
# GHA-UNIT-02: the callees. Read each inputs: block for type, required or default, and description
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' \
  | xargs -0 -r grep -l -E -e '^[[:space:]]+workflow_call:' --
# GHA-UNIT-04: callees that also write $GITHUB_ENV. Read each: no caller step may rely on it
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' \
  | HAS='^[[:space:]]+workflow_call:' ALSO='GITHUB_ENV' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-UNIT-06: a secrets context inside an action. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/node_modules/**' \
  | xargs -0 -r grep -n -H -E -e '\$\{\{[^}]*secrets\.' --
```

## Wrong and Right

```yaml
# GHA-UNIT-02. Wrong: untyped, so an unset flag arrives as "" and reads as false
on:
  workflow_call:
    inputs:
      dry-run:
        description: Skip the publish step
# Right: typed, with a default, so the caller sees the contract
on:
  workflow_call:
    inputs:
      dry-run:
        description: Skip the publish step
        type: boolean
        default: false
```

```yaml
# GHA-UNIT-04. Wrong: the caller guesses a file the callee wrote
jobs:
  build:
    steps:
      - run: echo "version=1.2.3" >> "$GITHUB_ENV"
# Right: a declared output, mapped from a job output
on:
  workflow_call:
    outputs:
      version:
        description: Version that was built
        value: ${{ jobs.build.outputs.version }}
jobs:
  build:
    outputs:
      version: ${{ steps.v.outputs.version }}
    steps:
      - id: v
        run: echo "version=1.2.3" >> "$GITHUB_OUTPUT"
```

```yaml
# GHA-UNIT-06. Wrong: the callee reads secrets.NPM_TOKEN but declares nothing
on:
  workflow_call:
# Right: declared and required, so a missing secret fails the run instead of resolving to ""
on:
  workflow_call:
    secrets:
      NPM_TOKEN:
        required: true
```

```yaml
# GHA-UNIT-07. Wrong: the callee asks for more than its caller grants
# caller
jobs:
  call:
    permissions:
      contents: read
    uses: ./.github/workflows/release.yml
# callee release.yml
jobs:
  publish:
    permissions:
      contents: write
# Right: the caller's job grants the maximum, and the callee asks for no more
jobs:
  call:
    permissions:
      contents: write
    uses: ./.github/workflows/release.yml
```

## What Agents Get Wrong Here

1. **Metadata that looks enforced but is not.** Treating a typed-looking `workflow_call` input as validated when the value arrives as `""`, and expecting a missing secret to fail the run when only `required: true` does that. Check: GHA-UNIT-02 and GHA-UNIT-06, plus actionlint through a same-repo `./` caller. zizmor is a security linter and is silent on interface defects.
2. **Boundary-crossing assumptions.** Expecting a caller's `env:` or `$GITHUB_ENV` to cross a `workflow_call`, expecting `secrets.X` inside a composite, expecting a callee to raise permissions, or expecting nested callees to receive secrets automatically. Check: GHA-UNIT-04, GHA-UNIT-06 and GHA-UNIT-07. The permission ceiling has no tool, so reading is the only check.
3. **Stale-era limits.** Quoting "4 levels and 20 workflows" for reusable-workflow nesting. Use the dated row above.
