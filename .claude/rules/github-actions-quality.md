---
paths:
  - "**/.github/workflows/*.yml"
  - "**/.github/workflows/*.yaml"
  - "**/.github/workflows/**/*.md"
  - "**/.github/workflows/actions.lock"
  - "**/action.yml"
  - "**/action.yaml"
  - "**/.github/dependabot.yml"
  - "**/.github/dependabot.yaml"
  - "**/.github/actionlint.yaml"
  - "**/.github/actionlint.yml"
  - "**/zizmor.yml"
  - "**/zizmor.yaml"
summary: GitHub Actions workflows and actions written to hold against untrusted input, token over-grant, unpinned dependencies, silent run-control failures and a stale lint gate
keywords: github-actions,workflow,action.yml,actionlint,zizmor,permissions,pull_request_target,workflow_run,oidc,sha-pin,dependabot,cache-mode,concurrency,timeout-minutes,reusable-workflow,composite-action,required-checks,ci
license: Apache-2.0
repository: https://github.com/ocx-sh/grimoire-lore
metadata:
  grim.requires.skills.github-actions-quality-reference: "./github-actions-quality-reference:0"
---

# GitHub Actions Quality

Traps, not a tutorial. Every line names a mistake an agent makes by default when it writes GitHub Actions: it expands `${{ github.event.* }}` into `run:`, checks out a PR head under `pull_request_target`, leaves `permissions:` to the repository default, writes `@v4` from memory, requires a matrix leg, and deletes `cache-mode` because actionlint 1.7.12 rejects it (as of 2026-12, [GHA-F03]). Scope: workflow files, `action.yml`, the workflow lockfile, Dependabot config and the lint gate's own config. Shell inside `run:` is `shell-quality`.

Terms, used identically in every file: an **attacker-class** value is one a fork author controls. A **collaborator-class** value is one a write user controls. A **privileged trigger** is `pull_request_target`, `workflow_run`, `issue_comment` or another comment or review event. A **credential job** holds `id-token: write`, a `contents`, `packages`, `pages` or `deployments` write used to release or publish, or a publish or deploy secret. A **gate job** is the aggregate job that branch protection requires. A **unit** is a reusable workflow or an action.

Contents: [The Gate](#the-gate) · [Non-Negotiables](#non-negotiables) ·
[Where the Depth Is](#where-the-depth-is) · [Severity](#severity) ·
[Siblings](#siblings)

## The Gate

Run it after every change to a workflow, an action, Dependabot config or gate config. The scripts ship in the `github-actions-quality-reference` skill, in `$CHECKS` (the fence's first line sets it to the project install; use `${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/github-actions-quality-reference/checks` when installed globally, `skills/github-actions-quality-reference/checks` in a checkout of the catalog). Run every step from the repository root. `GH_TOKEN` is a token zizmor reads for its online audits. Judge each step by its printed output, never by its exit status: `xargs` turns grep's exit 1 into 123, and step 4 exits 1 when clean.

```sh
: "${CHECKS:=.claude/skills/github-actions-quality-reference/checks}"; export CHECKS
ZERR=$(mktemp)   # zizmor's stderr stays outside the tree
command -v shellcheck >/dev/null && shellcheck --version || echo 'did not run: shellcheck, not installed (actionlint then skips every run: body, GHA-GATE-04)'   # 1
for T in actionlint zizmor check-jsonschema; do command -v "$T" >/dev/null && "$T" --version 2>&1 | head -1 || true; done   # tool versions for the ran: line (an absent tool is named by its own step)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r sh -c 'timeout 300 actionlint "$@" || [ $? -ne 124 ] || echo "did not run: actionlint, timed out"' sh   # 2 actionlint [GHA-F01], staleness shim in .github/actionlint.yaml (GHA-GATE-02, 03, 05)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | awk 'END { if (NR == 0) print "did not run: no workflow files listed (steps 2, 7 and 8 are empty, not clean)" }'
: "${GH_TOKEN:=$(gh auth token 2>/dev/null)}"; export GH_TOKEN   # a logged-in gh supplies the token; still empty means did not run
if ! command -v zizmor >/dev/null; then echo 'did not run: zizmor, not installed'; elif [ -n "$GH_TOKEN" ]; then ZCFG=; [ -e .github/zizmor.yml ] || [ -e .github/zizmor.yaml ] || ZCFG="--config $CHECKS/../templates/zizmor.yaml"; timeout 300 zizmor --persona=pedantic --min-severity=low --format=plain $ZCFG . 2>"$ZERR"; [ $? -eq 124 ] && echo 'did not run: zizmor, timed out'; else echo 'did not run: zizmor, no GH_TOKEN (offline is not a pass)'; fi   # 3 zizmor [GHA-F04] online, with the template config when the tree has none; exit 11 to 14 is findings, 1 to 3 is an error (GHA-GATE-06, 08, GHA-PIN-09)
grep -n -E -e '^ *WARN .*(offline mode|failed to validate|failed to parse input|no commit matching|request error while accessing GitHub API)' -e '^fatal' "$ZERR"   # 4 any line fails the gate: a degraded zizmor (offline mode, failed to validate, no audit performed) is not a green one (GHA-GATE-08)
grep -n -E -e '^ *WARN ' "$ZERR" | grep -v -E -e 'offline mode|failed to validate|failed to parse input|no commit matching|request error while accessing GitHub API' -e 'workflow lockfile' -e 'YAML anchors'   # 4b read each line as a note: it is not a failure (GHA-GATE-08 lists the benign texts)
if [ -f .github/schemas/github-action.json ]; then SCHEMA='--schemafile .github/schemas/github-action.json'; elif command -v check-jsonschema >/dev/null; then SCHEMA='--builtin-schema vendor.github-actions'; echo 'note: schema layer ran from the check-jsonschema builtin copy, not vendored (GHA-GATE-15)'; else SCHEMA=; echo 'did not run: schema layer, no vendored github-action.json and no check-jsonschema (GHA-GATE-15)'; fi
[ -z "$SCHEMA" ] || git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/checks/fixtures/**' ':(exclude,glob).claude/**' | xargs -0 -r check-jsonschema $SCHEMA   # 5 SchemaStore schema, vendored or builtin, check-jsonschema [GHA-F10]; quote every input default (default: 'false')
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/checks/fixtures/**' ':(exclude,glob).claude/**' | xargs -0 -r grep -H -n -E -e '::(set-output|save-state)' -e 'using:[[:space:]]*.?node(12|16|20)'   # 6 prints nothing (GHA-GATE-10)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r awk -f "$CHECKS"/job_permissions.awk   # 7 a MUST line blocks (root absent or wide), a SHOULD line is read: every job has its own permissions block (GHA-TOK-01)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | AGENT_ACTIONS="${AGENT_ACTIONS:-}" xargs -0 -r awk -f "$CHECKS"/agent_prompt.awk   # 8 prints nothing: no event text inside an agent step (GHA-AGENT-01)
[ -f .github/workflows/actions.lock ] && { gh actions-lock --verify --fail-on-warning 2>&1 || echo 'did not run or failed: gh actions-lock --verify (GHA-PIN-03: a workflow missing from the lockfile reads as pinned)'; }   # 9 Tier L only: the lockfile covers every workflow
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | HAS='^[[:space:]]*(issue_comment|pull_request_review_comment|discussion_comment):|^on:.*(issue_comment|pull_request_review_comment|discussion_comment)' LACKS='collaborators/[^[:space:]]*permission|getCollaboratorPermissionLevel' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --   # 10 comment-triggered files that never call the permission API: read how each authorises (GHA-SEC-08)
```

Steps 5 and 6 apply when the repository has an `action.yml`; step 5 reads a SchemaStore `github-action.json` vendored at `.github/schemas/` with its blob hash recorded [GHA-F11], and falls back to the `check-jsonschema` builtin copy, which caught the same four planted classes (GHA-GATE-15). A tree with no `.github/zizmor.yml` would print the three audits `templates/zizmor.yaml` disables (`undocumented-permissions`, `concurrency-limits`, `anonymous-definition`): step 3 passes the template with `--config` for you, so nothing lands in the tree. When you author a workflow set, copy the template to `.github/zizmor.yml`; when you review one, never copy it in (`ci-review`), and never report those three. Steps 7 and 8 read `.github/workflows/*.yml` only: a local action kept under `.github/workflows/<dir>/action.yml` is reached by steps 5 and 6 and by zizmor, not by the awk checks, so read its `permissions` by hand. On a tree with many local `uses: ./`, `self-repository` helps (a SHOULD row, GHA-UNIT-09) fill the log: read the other audits first. Step 8 applies when a workflow calls an agent action; set `AGENT_ACTIONS` to a regexp to add an agent action the default list lacks. End every run with three lines: `ran:` with tool versions, file counts, persona and `online=yes|no`; `did not run:` with each absent layer and the reason; `green does not cover:` with the GHA-GATE-11 residual classes, by ID. A log without them is a failed gate. Not measured: GHES, and hosted enforcement of the `pull_request_target` default block (as of 2026-12-11, [GHA-F16]). `lint-stack.md` explains the shim, the zizmor config and the schema layer; `templates/actionlint.yaml`, `templates/zizmor.yaml` and `templates/lint-workflow.yaml` are the copies to adapt.

## Non-Negotiables

Every line below blocks a merge within the scope it names. IDs resolve through [Where the Depth Is](#where-the-depth-is), where each rule carries its rationale and verification.

| # | Rule | ID |
|---|---|---|
| 1 | Never expand an attacker- or collaborator-class value (event titles, bodies, comments, branch names, `github.head_ref`, `github.ref_name`) into `run:`, or into an action input that runs it as a script, command or template. Map it to `env:` and read `"$VAR"`. | GHA-SEC-01, GHA-SEC-02 |
| 2 | Build, test or run PR code only under `pull_request`. Under `pull_request_target`, or a PR-triggered `workflow_run`, a checkout of the PR head is data: nothing from it runs, and its line reads `allow-unsafe-pr-checkout: true # zizmor: ignore[unsafe-checkout]` plus the reason. | GHA-SEC-05, GHA-SEC-06 |
| 3 | Authorise a comment-triggered handler through the live `collaborators/<login>/permission` API (`admin` or `write`). Never authorise by `author_association` alone (`MEMBER` is not write), and never gate a privileged step on the actor being a bot. A live org-team or `triage` check is a warning, not a block, for a handler that runs no PR code. | GHA-SEC-08, GHA-SEC-04 |
| 4 | Every `actions/checkout` sets `persist-credentials: false`. Only a job that runs `git push` sets `true`, with a comment, and that job uploads and caches nothing. | GHA-SEC-09 |
| 5 | Put `permissions: {}` at the root and a `permissions:` block on every job; a missing job block under a root that is absent or grants a write blocks, and under `{}` or a read root it is a warning. Never write `write-all`; `read-all` only at the root, with narrowing job blocks. Spell scope keys with hyphens. | GHA-TOK-01, GHA-TOK-07 |
| 6 | A credential job runs no build, test or install code, restores no cache, and sets `cache-mode: none`. | GHA-TOK-02, GHA-CACHE-01 |
| 7 | Pass secrets to a reusable workflow by name. Never use `secrets: inherit` or `toJSON(secrets)`. Never use a structured secret, except a unit that documents the contract (a warning there). | GHA-TOK-03 |
| 8 | A job that publishes, deploys or federates to a registry or cloud names an `environment:` with a branch or tag policy (an attest-only job is a warning). Its OIDC trust pins the exact `aud` and an exact `sub`, never a wildcard. | GHA-TOK-05, GHA-TOK-06 |
| 9 | Pin every remote `uses:`, first-party included, to a 40-hex SHA resolved from the action's own repository at write time, with the exact `# vX.Y.Z` comment. Where `.github/workflows/actions.lock` exists, a step `uses:` is the exact `vX.Y.Z` tag and the lockfile pins it (GHA-PIN-03); never switch tier. | GHA-PIN-01, GHA-PIN-02 |
| 10 | Pin container images by digest. Download tools from a versioned URL and check a digest from an independent source. | GHA-PIN-04, GHA-PIN-05 |
| 11 | Give every workflow that feeds branch protection one gate job: `if: always()`, `needs:` every other job, failing unless every result is `success` or `skipped`. Require only gate checks. | GHA-FLOW-01, GHA-FLOW-02 |
| 12 | A workflow that produces a required check has no `paths` or `paths-ignore` filter on `pull_request` or `merge_group`, and a `branches` filter there lists exactly the protected branches. With a merge queue it lists `merge_group:`. | GHA-FLOW-04, GHA-FLOW-05 |
| 13 | An `if:` that must run after a failed or skipped dependency names a status function: `!cancelled()` on work jobs, and `always()` only on a job that then tests the results. | GHA-FLOW-06 |
| 14 | Deploy, publish, release, pages and registry-push jobs run in a concurrency group with `cancel-in-progress: false`. Never give a reusable workflow and its caller the same group value. | GHA-FLOW-09, GHA-FLOW-11 |
| 15 | Release, publish, deploy and self-hosted jobs set `timeout-minutes`. An alert on a broken run treats `cancelled` as broken and never waits for `timed_out`, which a timeout does not produce (as of 2026-12, [GHA-F28]); an auto-retry reruns `failure` only. | GHA-FLOW-12, GHA-FLOW-60 |
| 16 | Never use a string output as a bare condition, unless its producer emits only empty or `'true'`. Never put `${{ }}` inside an `if: \|` block or around extra text. | GHA-FLOW-18, GHA-FLOW-19 |
| 17 | Single-quote `paths`, `branches` and `tags` patterns. Quote version-like scalars. Write scripts as `run: \|`; `run: >` holds one command only, and a folded multi-command body is the finding. | GHA-FLOW-23, GHA-FLOW-24 |
| 18 | Never delete, rename or downgrade a documented keyword, label or function to silence a stale linter. Shim it in `.github/actionlint.yaml` with a dated comment. | GHA-FLOW-27, GHA-GATE-03 |
| 19 | A `push: tags` release runs an ancestry job (`fetch-depth: 0`, `if ! git merge-base --is-ancestor ...; then exit 1; fi`) before any job that holds a publish credential; where an active tag ruleset restricts creation it is a warning, and so is the same job on a `release: published` publish (GHA-FLOW-62). A tag that another workflow must start on is created with an App token, never `GITHUB_TOKEN`. | GHA-FLOW-50, GHA-FLOW-51 |
| 20 | A JavaScript action declares `runs.using: node24` (Node 20 is retired, [GHA-F34]). No action emits `::set-output` or `::save-state`. | GHA-UNIT-10, GHA-GATE-10 |
| 21 | An agent job gets identifiers in its prompt, never event text. It is authorised by live write permission. It runs with an explicit tool list, a strict permission mode and `--max-turns`. It holds only the job's own token, under root `permissions: {}`. | GHA-AGENT-01, GHA-AGENT-02, GHA-AGENT-04, GHA-AGENT-05 |

## Where the Depth Is

Read the file for the work you are about to do, not for the topic it is filed under. One level deep: depth files do not point at each other. Depth files, checks scripts and templates ship in the `github-actions-quality-reference` skill this rule requires; load it, or read `.claude/skills/github-actions-quality-reference/<file>` (`${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/` when installed globally).

| Doing… | Read |
|---|---|
| Putting an event value, an input or a step output into `run:`, a script input, `$GITHUB_ENV`, `$GITHUB_PATH` or `$GITHUB_OUTPUT`, or gating on a bot actor (GHA-SEC-01..04) | [github-actions-quality-reference/untrusted-input.md](../skills/github-actions-quality-reference/untrusted-input.md) |
| Choosing a trigger; writing `pull_request_target`, `workflow_run`, `issue_comment` or `schedule`; reading `github.event.*` for the commit, branch or PR (GHA-SEC-05..08, 10, 11, GHA-FLOW-29..39, 66) | [github-actions-quality-reference/triggers.md](../skills/github-actions-quality-reference/triggers.md) |
| Writing `permissions:`, passing secrets, adding an environment, writing an OIDC trust policy, deciding checkout credentials (GHA-TOK-01..12, GHA-SEC-09), including an App token's `permission-*` scopes | [github-actions-quality-reference/tokens-and-oidc.md](../skills/github-actions-quality-reference/tokens-and-oidc.md) |
| Adding a `uses:`, a container image or a downloaded tool; writing Dependabot or Renovate config; responding to a compromised action (GHA-PIN) | [github-actions-quality-reference/supply-chain.md](../skills/github-actions-quality-reference/supply-chain.md) |
| Caching, setting `cache-mode`, building a cache key, uploading or downloading artifacts (GHA-CACHE) | [github-actions-quality-reference/cache-and-artifacts.md](../skills/github-actions-quality-reference/cache-and-artifacts.md) |
| Wiring `needs`, the gate job and required checks, merge queue, concurrency, timeouts, matrix and runner labels; alerting on broken runs; moving commands into a task runner (GHA-FLOW-01..16, 28, 57..60, 67, 69) | [github-actions-quality-reference/run-control.md](../skills/github-actions-quality-reference/run-control.md) |
| Writing `if:` and expressions, `fromJSON`, path filters, YAML quoting, or a keyword a linter rejects (GHA-FLOW-18..27, 40, 41) | [github-actions-quality-reference/expressions-and-yaml.md](../skills/github-actions-quality-reference/expressions-and-yaml.md) |
| Writing or calling a reusable workflow (GHA-UNIT-01, 02, 04, 06, 07) | [github-actions-quality-reference/reusable-workflows.md](../skills/github-actions-quality-reference/reusable-workflows.md) |
| Writing `action.yml` for a composite, JavaScript or Docker action; `$/` references; the Node runtime (GHA-UNIT-03, 05, 09..15, 23, GHA-FLOW-17) | [github-actions-quality-reference/actions.md](../skills/github-actions-quality-reference/actions.md) |
| Cutting a release on a tag push or by dispatch; bot-made tags; testing, versioning and releasing an action or reusable workflow (GHA-FLOW-50..53, 61..65, 68, GHA-UNIT-16, 18..22) | [github-actions-quality-reference/releases.md](../skills/github-actions-quality-reference/releases.md) |
| Running an AI agent in a workflow; Copilot setup steps; gh-aw (GHA-AGENT) | [github-actions-quality-reference/agents-in-workflows.md](../skills/github-actions-quality-reference/agents-in-workflows.md) |
| Setting up or changing the lint gate, running `act`, editing a generated workflow file (GHA-GATE, GHA-FLOW-54..56) | [github-actions-quality-reference/lint-stack.md](../skills/github-actions-quality-reference/lint-stack.md) |
| Needing a version, date, limit or retirement (GHA-F) | [github-actions-quality-reference/references/facts.md](../skills/github-actions-quality-reference/references/facts.md) |

Running a check script or copying a template: the `checks/` and `templates/` tables in [github-actions-quality-reference/SKILL.md](../skills/github-actions-quality-reference/SKILL.md) name each one and the rows it serves. Rulesets, the app binding of a required check and tag rulesets (GHA-FLOW-03, GHA-FLOW-53) are server settings, not file content: read them through the API with `gh api`. `run-control.md` and `releases.md` carry them.

## Severity

MUST = Block: fix before it lands. SHOULD = Warn: fix, or state why not in the commit body. CONSIDER = Suggest: never blocks, never re-raised after a decline.

**settings** marks a row checked through the API, not in files; a review without a token lists it under `did not run:`. A claim marked **UNVERIFIED (date)** never carries a MUST. Facts are cited as `[GHA-Fnn]` and resolve in `references/facts.md`; every version, date or limit in this set carries "as of 2026-12" or a fact ID.

## Siblings

- **`shell-quality`**: shell inside `run:`. GHA-SEC-01 cites SH-CI-07, SH-CI-08, SH-CI-23 and SH-CI-24 for shell sinks and never restates them.
- **`telemetry-quality`**: trace context and run identity in CI. GHA-CACHE-04 reconciles TEL-CI-10 and TEL-BUILD-01 into one cache-key rule.
- **`dotnet-build`**: also loads on workflow files, for the .NET build steps inside them.
- **The language sets' CI and release rows** (`rust-cargo`, `gradle-build`, `go-modules`, `swift-package`, `nix-quality`, `python-quality`, `csharp-quality`): only `rust-cargo` points at this rule; for the others (`gradle-build`, `csharp-quality`, and the rest) the GHA row governs a workflow file where the two differ.
- **`gitlab-ci-quality`**: the same concerns on GitLab CI/CD.
- **The skills `ci-review`, `ci-diagnose` and `github-action-author`**, and the bundle **`ci-essentials`**: review, run diagnosis and unit authoring over these IDs. They cite the IDs and never restate them.
