---
title: Lint Stack and Gate Rows for GitHub Actions
summary: The GHA-GATE rows and the generated-file rows GHA-FLOW-54 to 56, covering the actionlint, zizmor, shellcheck and action.yml schema gate, its pins and staleness shim, fail-closed degradation, generated workflow files and drift guards, optional CodeQL, and what a local act run may claim
---

# Lint Stack and Gate Rows for GitHub Actions

Owns the lint gate for workflows and `action.yml` files: which tools run, their pins and configuration, how the gate fails closed, how it reports its own gaps, how generated workflow files are linted, and what `act` may claim. The defects the gate misses belong to other rows (GHA-SEC, GHA-TOK, GHA-CACHE, GHA-PIN, GHA-FLOW, GHA-UNIT, GHA-AGENT). This file only names and routes them. GHA-PIN-09 owns the rule that zizmor runs online on every pull request and weekly. GHA-FLOW-27 owns the rule never to delete a keyword to please a linter, and GHA-GATE-03 owns its configuration side.

Contents: [Dates and Versions](#dates-and-versions) · [Source Lists](#source-lists) ·
[Tools, Pins and Configuration](#tools-pins-and-configuration) ·
[Fail-Closed and Report](#fail-closed-and-report) · [Extra Layers](#extra-layers) ·
[Generated Workflow Files](#generated-workflow-files) · [Local Runs](#local-runs) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured 2026-12-11 on a 59-pair planted corpus (a defect file and a clean twin each) and re-measured on 11 new pairs. Dated values live in [references/facts.md](references/facts.md) and carry their fact ID. Re-check a row when actionlint or zizmor ships a release, or after 30 days.

| Fact | Value (as of 2026-12) | Fact ID | Rows |
|---|---|---|---|
| actionlint | 1.7.12, no release since 2026-03-30. It rejects valid keywords (`cache-mode`, `concurrency.queue`, background steps, `$/`, `ubuntu-26.04`, three scopes) and accepts `node20` | GHA-F01, GHA-F03 | 02, 03, 05, 07 |
| actionlint archive | linux_amd64 sha256 recorded in the registry | GHA-F02 | 02 |
| zizmor | 1.33.1; exit codes 0, 1, 2, 3 and 11 to 14; online-only audits; `unsafe-checkout` is the code name of the checkout audit | GHA-F04 to GHA-F07 | 02, 06, 08 |
| zizmor `secrets-outside-env` | auditor persona only; `dependabot-cooldown` threshold 7 days | GHA-F08 | 06 |
| shellcheck | 0.12.0 | GHA-F09 | 04 |
| check-jsonschema and SchemaStore `github-action.json` | 0.40.0; blob `659b89cf`; the `runs.using` enum still lists node12, node16, node20 and node24 | GHA-F10, GHA-F11 | 10, 15 |
| act | 0.2.99; with no `-P` a measured run used `node:16-buster-slim` | GHA-F12 | 13, 14 |
| CodeQL for Actions | CLI 2.27.6 with pack 0.6.41 | GHA-F13 | 12, 16 |
| Scorecard, octoscan | Scorecard 5.7.0; octoscan `prompt-injection` rule on HEAD only | GHA-F46, GHA-F47 | 12 |
| `$/` runner floors | 2.336.0 for workflows, 2.338.0 for action manifests; not on GHES | GHA-F33 | 07 |

Cells in this file were run on a planted file and its clean twin on 2026-12-11 under GNU grep 3.11, gawk and busybox. Cells that need a server, a token or Docker are marked "not run offline" in their row. The actionlint pin has no exit trigger in 0.1.0: the 30-day refresh of GHA-F01 is the watch. Numbering gaps: the GHA-FLOW numbers from 42 to 49 are not assigned. GHA-FLOW-57 to 60 and 67 sit in the run-control file, GHA-FLOW-61 to 65 in the releases file and GHA-FLOW-66 in the triggers file.

## Source Lists

A grep over an empty list prints nothing, which reads as a pass. Run the canary first: it prints a line when a list is empty. Run from the repository root. `CHECKS` is the checks directory of this skill, `.claude/skills/github-actions-quality-reference/checks` in a project install and `skills/github-actions-quality-reference/checks` in a checkout; set it with `: "${CHECKS:=...}"` so a value you already exported stays. `GATE_LOG` is the saved gate log (set it before GHA-GATE-11 runs), and `BASE` is the pull request base ref. `gh` fills `{owner}/{repo}` from the git remote, so no `REPO` variable exists: a call that answers `Not Found (HTTP 404)` is `did not run:`, never a pass. Every `sh` fence in this file is read-only. The wrong and right examples sit in `text` fences and are never run: a `sh` fence that held `act pull_request` or a release command would be executed by a literal reader.

```sh
# canary: any output means a list is empty
git ls-files --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | awk 'END { if (NR == 0) print "canary: no workflow files listed" }'
git ls-files --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' | awk 'END { if (NR == 0) print "canary: no gate files listed" }'
git ls-files --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' | awk 'END { if (NR == 0) print "canary: no action files listed (fine when the repository has none)" }'
```

The gate files are the workflows, the task runner files and the scripts that may run the tools: `.github/**` YAML, `*askfile*.y*ml`, `Makefile` and `*.sh`. Markdown and data files under `.github/` are left out: a prose mention of `zizmor` or `generated` there is not a finding (measured: 60 of 60 `generated` hits on one repository were prose). The action files are every `action.yml` and `action.yaml`. A hit in a Markdown or comment line is not a finding: read each hit.

## Tools, Pins and Configuration

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-GATE-01 | Run actionlint and zizmor together as one gate on every pull request that touches `.github/**` or an `action.yml`. Never treat one of the two tools as the gate on its own. | Their coverage barely overlaps. actionlint alone catches `needs` typos, reusable-workflow input types, runner labels, unknown scopes and shellcheck findings. zizmor alone catches permissions, pins, triggers and env-file injection. The pair caught 42 of 54 planted classes, and either tool alone misses about half (as of 2026-12, [GHA-F01], [GHA-F04]). | See block GHA-GATE-01: prints each file that holds both tool names. Empty output means the tools sit in separate files. Reading: the workflow that calls the gate runs on `pull_request`, and if it is a required check it has no path filter (GHA-FLOW-04). | MUST |
| GHA-GATE-02 | Pin actionlint to a named release and verify the archive's sha256. Pin zizmor to an exact version. As of 2026-12 the pins are actionlint 1.7.12 and zizmor 1.33.1 [GHA-F01, GHA-F04], and the archive hash is [GHA-F02]. Never use `latest`, `main` or a fork. Raise the zizmor pin when a release adds an audit that a GHA row relies on. | actionlint upstream is stalled: no release in the 8 months to 2026-12-11. zizmor 1.31.0 to 1.33.0 added `issue_comment` in `dangerous-triggers`, `cache-mode` awareness, root-aware collection and the checkout audit. An unpinned gate changes without a diff. A fork claims attested binaries, but `gh attestation verify` printed nothing, it has one maintainer and its licence reads `NOASSERTION`. | See block GHA-GATE-02: the first command prints a floating reference and the second an install with no version. Both print nothing when pinned. Reading: the actionlint download carries a sha256 check. | MUST |
| GHA-GATE-03 | Ship `.github/actionlint.yaml` at the git root as a staleness shim. Under `self-hosted-runner.labels` add the GitHub-hosted labels newer than the pinned release. Custom larger-runner and third-party runner labels go under `self-hosted-runner.labels` too, each with a comment that names the provider: they are configuration, not staleness (measured: 6, 1 and 55 `runner-label` findings left on three repositories after the shipped shim). Add one `paths.<glob>.ignore` regex per keyword the pinned release rejects, quoting the keyword literally, with a comment above each entry that names the keyword and its deletion trigger. At every actionlint pin bump, delete each entry the new release accepts. Never write a catch-all regex. Never shim a message that is not staleness. | The ignores filter only the named messages: in the same file shellcheck and expression errors still print (2 filtered, 3 real defects kept). Without a shim a stock run fails on every `cache-mode` use, and `ubuntu-26.04` was rejected 154 times across the public repositories measured. The tested shim covers `ubuntu-26.04` and `ubuntu-26.04-arm`, and ignores for `cache-mode`, `concurrency.queue`, the scopes `code-quality`, `copilot-requests` and `vulnerability-alerts`, the job-context properties `job.workflow_ref`, `job.workflow_sha`, `job.workflow_repository` and `job.workflow_file_path` (documented, not on GHES; 1,138 and 382 hits in one repository's lock files), and two `$/` messages anchored on `$/` [GHA-F03]. Do not ignore the step key `background`: inside a composite action it is a real error. A third class is a stale bundled input list: `input "X" is not defined in action "owner/repo@vN"` for an input the action added later (13 hits on one repository, 2026-12-11). Check the action's `action.yml` at the pinned SHA, then shim one entry that names the action, never a catch-all ([GHA-F03]). The GitHub-hosted label `ubuntu-24.04-firewall` goes under `self-hosted-runner.labels`. | See block GHA-GATE-03: prints a catch-all ignore, and prints nothing when every entry names a keyword. Reading: a comment line sits above every `ignore` and `labels` entry, and `actionlint -verbose` prints `Filtered N error(s)` where N equals the number of shimmed keyword uses (not run offline: needs the pinned binary). | MUST |
| GHA-GATE-04 | Make the gate fail when `shellcheck` is not on `PATH`, and print the shellcheck version in the report. | Without the binary, actionlint prints `Rule "shellcheck" was disabled` only under `-verbose`, and its exit code does not change. Every `run:` body then goes unchecked. | See block GHA-GATE-04: must print the check line. Empty output means the gate cannot fail on a missing shellcheck. | MUST |
| GHA-GATE-05 | Run actionlint from the repository root, only on the top-level workflow files that git tracks. Never pass it an `action.yml`. Never feed it a recursive `find` or `grep -r` over `.github/workflows`. Audit `action.yml` with zizmor, GHA-GATE-10 and GHA-GATE-15. | actionlint parses an `action.yml` as a workflow and emits `syntax-check` errors on both defect and fix. Its configuration resolves at the git root, so a run from a nested directory picked up another repository's config and produced 17 phantom findings. A recursive walk found 6 syntax errors in data YAML under the tree. | See block GHA-GATE-05: prints nothing when compliant. Read any hit that has `-maxdepth 1`. A shell glob such as an `ls` over `.github/workflows` is not matched: read for it. | MUST |
| GHA-GATE-06 | Run zizmor as `zizmor --persona=pedantic --min-severity=low --format=plain .`. In `.github/zizmor.yml` set `disable: true` only for `anonymous-definition`, `undocumented-permissions` and `concurrency-limits`. GHA-GATE-07 adds `self-repository` under its exceptions. Suppress any other finding with `ignore: [file.yml:line]` and a comment above it naming the reason and the removal condition. Run `--persona=auditor` and `--min-severity=informational` only as non-blocking review passes. | The regular persona missed root `permissions: write-all` and `contents: write` on `push`. On 59 clean twins pedantic reports 119 findings, and with the three disables 6 offline and 9 online, each explained. Auditor adds exactly one audit over pedantic, `secrets-outside-env` [GHA-F08], which fired on 3 of 4 clean twins that use a repository secret and 136 times across 17 of 21 repositories of one fleet, and a finding in a composite action cannot be ignored per line. So auditor cannot block. Pedantic is also the only persona that flags a tag-pinned `runs.image: docker://alpine:3.20`. A `Dockerfile` path is never read (GHA-PIN-04 owns the digest rule). | See block GHA-GATE-06: the first command lists zizmor lines without the pedantic flag, which must be only advisory and install lines. The second lists auditor use, which must sit in a step with `continue-on-error: true` or a job outside the required gate. The third shows `disable` keys, which must name only the allowed audits. All are reading heuristics. | MUST |
| GHA-GATE-07 | Keep zizmor's `self-repository` audit enabled. Disable it only in a repository that meets a GHA-UNIT-09 exception: GHES, a runner older than 2.336.0 (workflows) or 2.338.0 (action manifests), or same-repository test callers while actionlint is 1.7.12 [GHA-F33]. The disable carries a comment naming the exception. Remove the disable and the `$/` shims of GHA-GATE-03 in the same change once actionlint accepts `$/`. | One adopter disabled the audit everywhere because the two tools disagreed on `./` versus `$/`. The GHA-GATE-03 shim already removes the disagreement on the actionlint side, and a global disable hides every GHA-UNIT-09 violation. SHOULD, because GHA-UNIT-09 is SHOULD. | See block GHA-GATE-07: lists a `self-repository` stanza. Each hit has a comment naming one of the three exceptions (reading heuristic). | SHOULD |

```sh
# GHA-GATE-01: prints each file that holds both tool names. Empty output is a finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | HAS='actionlint' ALSO='zizmor' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-GATE-02: a floating reference (the download script fetched from main counts). Prints nothing when pinned
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e '(actionlint|zizmor)[^[:space:]]*(@|==|:)(latest|main)' -e 'actionlint/main/' --
# GHA-GATE-02: a zizmor install with no version; the second grep drops lines that pin one. Prints nothing when pinned
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e '(pip3? install|pipx install|uv tool install|uvx|cargo install)[^|;]*zizmor([^=@[:alnum:]-]|$)' -- \
  | grep -v -E -e '--version' -e '==' -e '@[0-9]'
# GHA-GATE-03: a catch-all ignore in the shim. Prints nothing when every entry names a keyword
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/actionlint.y*ml' ':(glob)actionlint.y*ml' \
  | xargs -0 -r grep -n -H -E -e "^[[:space:]]+- +['\"]?\.[*+]['\"]?[[:space:]]*$" --
# GHA-GATE-04: the shellcheck presence check. Empty output is a finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e 'command -v shellcheck' -e 'shellcheck --version' --
# GHA-GATE-05: actionlint on an action file, or a recursive walk of the workflow tree. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e 'actionlint[^|;]*action\.ya?ml' -e '(find|grep +-[a-zA-Z]*[rR][a-zA-Z]*)[^|;]*\.github/workflows' --
# GHA-GATE-06: zizmor lines without the pedantic flag (reading heuristic: only advisory and install lines may remain)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' ':(exclude).github/zizmor.y*ml' ':(exclude)zizmor.y*ml' \
  | xargs -0 -r grep -n -H -E -e '(^|[[:space:]/=])zizmor[[:space:]]+(-|\.)|zizmor-action' -- \
  | grep -v -E -e '--persona[= ]pedantic|persona:[[:space:]]*.?pedantic|^[^:]*:[0-9]+:[[:space:]]*#'
# GHA-GATE-06: auditor use (reading heuristic: each hit is non-blocking)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e 'persona[= ]auditor' --
# GHA-GATE-06: the keys of the zizmor config (reading heuristic: disable only under the allowed names)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/zizmor.y*ml' ':(glob)zizmor.y*ml' \
  | xargs -0 -r grep -n -H -E -e '^  [a-z-]+:' -e 'disable:' --
# GHA-GATE-07: the self-repository stanza (reading heuristic: each hit names an exception)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/zizmor.y*ml' ':(glob)zizmor.y*ml' \
  | xargs -0 -r grep -n -H -E -e '^[[:space:]]+self-repository:' --
```

## Fail-Closed and Report

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-GATE-08 | Make the gate fail closed on zizmor's silent degradations. Assert `test -n "$GH_TOKEN"` before zizmor runs, and when it is empty print `did not run: zizmor` and carry on with the later steps: an `exit` or a `${GH_TOKEN:?}` abort ends a script-run gate before it prints the report lines. Fail when zizmor's stderr holds a `fatal:` line or a `WARN` line with one of the five degradation texts: `running in offline mode`, `failed to validate`, `failed to parse input`, `no commit matching <action>@<ref>` and `request error while accessing GitHub API` (`impostor_commit: fast path impostor check failed for <action>`: the online impostor audit did not complete for that action; rerun once, and if it repeats list `did not run: zizmor impostor-commit` with the action; measured in langchain 3 of 3 runs with a healthy rate limit and in core, 2026-12-11); the fatal text is `no audit was performed` (an invalid token exits 1 with it). Name each one in `did not run:`. Any other `WARN` line is a note to read, not a failure: five are benign (measured 2026-12-11 on 9 repositories): `collect_inputs: ... uses a GitHub Actions workflow lockfile` (every tree with `actions.lock`, Tier L), `audit: ... contains YAML anchors` (GHA-FLOW-25), and `github_env: couldn't determine shell type` (one step skipped, not a degraded run: set `shell:` on that step), `github_env: 'python' (python) shell not supported when evaluating usage of GITHUB_ENV` (the general form is `github_env: ... shell ... when evaluating usage of GITHUB_ENV`: a composite with `shell: python`, one step skipped; pyTooling, 5 lines), and `zizmor::models::workflow: one or more inputs contains parallel steps; zizmor's support for these is currently experimental` (a note with a caveat: zizmor's audits of the steps under `parallel:` may be incomplete, so read the named file by hand and name it under `did not run:`; vuejs/core `size-report.yml`, core `size-report.yml`, which holds a `workflow_run` token). Tell the gate to print the unknown lines so a new degradation text is seen, never to fail on them. GHA-PIN-09 owns the online requirement, the weekly run and the exit codes. | With no token zizmor prints one `WARN` line and exits with the normal findings code, so a step that lost `env: GH_TOKEN` reports green on pins. An `action.yml` that fails schema validation (a composite `run:` without `shell:`) is dropped with a stderr `WARN` and gets 0 findings. Measured degradation texts: `zizmor is running in offline mode by default`, `WARN ... failed to validate ...`, `WARN collect_inputs ... failed to parse input` (a YAML file dropped from the scan) and `WARN audit ... unpinned_uses: no commit matching actions/...@...` (an online audit that could not resolve a ref), and the fatal `fatal: no audit was performed ... 401 Unauthorized` with an invalid token, reproduced with zizmor 1.33.1 on 2026-12-11 (as of 2026-12, [GHA-F05], [GHA-F06]). The gate reads zizmor's stderr from a file outside the tree, so the log never lands in a commit. Read every step by its output, never by its exit status: `xargs` turns grep's exit 1 into 123, and the stderr grep exits 1 when it is clean. | See block GHA-GATE-08: each command lists a file that runs zizmor and lacks one of the three checks. All three print nothing when compliant. The first command of the Gate prints a missing `zizmor` binary as `did not run: zizmor, not installed`; a zizmor timeout (exit 124) prints `did not run: zizmor, timed out`. The token check accepts `test -n`, `[ -n ]`, `[[ -n ]]` and `: "${GH_TOKEN:?}"`; the second and third commands read a `WARN` line or the strings above, and a workflow that runs `zizmorcore/zizmor-action` with its `token:` input counts as asserting the token. | MUST |
| GHA-GATE-09 | Lint generated workflow files in their rendered, committed form. Never exclude a file from the gate by a header marker, a filename list or a file-level `ignore`. A generator's own test renders every template variant (one fixture per template branch), runs the gate on each output, and goes red on a planted bad fixture kept in the repository. To silence one finding, use a line-scoped ignore. A passing drift guard is not evidence that a generated file is safe: lint the file as committed, and never cite a drift check as the reason for a lint or zizmor exclusion. | GitHub runs a generated file with its secrets like a hand-written one. A marker skip removed 65 % of one adopter's workflow files from both tools, so upstream-controlled strings in generated `run:` text were never audited. A render test went red on exactly the planted variant (actionlint exit 1, zizmor `template-injection` High). A drift guard exited 0 on an injection planted in a consumer config, because the file equals its render. | Reading heuristic seeded by block GHA-GATE-09: the first command lists the files whose first five lines carry a marker: a comment line that says `@generated`, `generated by`, `generated from`, `autogenerated` or `auto-generated` (a bare `DO NOT EDIT` is a vendor template's notice and names no source: read the file as hand-written; `actions.lock` is the platform's lockfile, not a generated workflow; a URL, a `name:` or a marker outside the first five lines is prose; a generator that leaves no marker, such as rust's `citool`, is found by reading its source, not by this list), the second lists skip-by-marker forms. A hit that tests a marker and then skips, removes or excludes the file (`continue`, `rm`, `grep -L`, an exclude list) is a violation. The grep alone cannot tell a skip from an unrelated mention, so no grep result is a pass. | MUST |
| GHA-GATE-10 | Run a grep layer over every `action.yml` for what neither tool nor GHA-GATE-15 reads: `::set-output` and `::save-state`, and `runs.using` set to `node12`, `node16` or `node20`. GHA-GATE-15 catches a composite `run:` step without `shell:`. Where that layer is absent, the SH-CI-06 cell stands in for it. | actionlint cannot lint action metadata, and actionlint 1.7.12 accepts `node20`. zizmor skips a shell-less composite. Cold agent drafts carried 7 `::set-output` lines in `action.yml`. The SchemaStore enum still lists node12, node16 and node20 and accepts `::set-output` inside `run:` text, so the schema cannot replace these greps (as of 2026-12, [GHA-F03], [GHA-F11]). GHA-UNIT-10 and SH-CI-06 own the defects; this row owns their detection. | See block GHA-GATE-10: prints nothing when compliant. It hits `node20` and `node16` in root and nested `action.yml`, and is quiet on `node24`. | MUST |
| GHA-GATE-11 | End every gate run with three line types. `ran:` with the tool versions, file counts, config, persona and `online=yes` or `online=no`. `did not run:` with the absent layers. `green does not cover:` with the residual classes. A run whose log lacks these lines counts as failed. Residual classes and owners: `if: always()` after a failed `needs` (GHA-FLOW-06); missing `timeout-minutes` (GHA-FLOW-12, -28); deploy `cancel-in-progress` (GHA-FLOW-09); release-matrix `fail-fast` (GHA-FLOW-14); float versions and folded `run: >` (GHA-FLOW-24); type-mismatched conditions and YAML 1.1 words (GHA-FLOW-26 and reading); composite `shell:` and Node runtime (GHA-GATE-10, -15); permission choice versus need (GHA-TOK); TOCTOU checkout after an approval gate and cache poisoning after a PR-target checkout (GHA-SEC-05, -06, GHA-CACHE-02, never credited to CodeQL); the `FROM` line of a `Dockerfile` named by `runs.image` (reading). | In the calibration 12 of 54 defect classes passed both tools. Two classes were added after that measurement, 14 in all: TOCTOU and cache poisoning after a PR-target checkout (CodeQL caught 0 of the 13 classes both tools miss, and its TOCTOU queries fired on none of 4 planted shapes that meet the documented preconditions), and the `FROM` line of a `Dockerfile`, which zizmor does not read. A green gate with unnamed gaps reads as proof. | See block GHA-GATE-11: each command counts one line type in the saved gate log, and each count must be at least 1. | MUST |
| GHA-GATE-15 | Validate every `action.yml` in the gate with `check-jsonschema --schemafile` against a vendored copy of the SchemaStore `github-action.json`. Use check-jsonschema 0.40.0 pinned under GHA-GATE-02's terms [GHA-F10]. Vendor the schema in the repository at `.github/schemas/github-action.json` and record its blob hash in a header comment or a sidecar file: `curl -fsSL https://raw.githubusercontent.com/SchemaStore/schemastore/master/src/schemas/json/github-action.json -o .github/schemas/github-action.json`, then `git hash-object` the file and compare the first eight characters with [GHA-F11] (the `json.schemastore.org` URL answers a redirect page, not the schema). Where the file is absent the gate falls back to `check-jsonschema --builtin-schema vendor.github-actions` (0.40.0 ships blob `83068c48`, 31255 bytes, a different snapshot from the recorded SchemaStore blob; measured 2026-12-11: it caught the same four planted classes below and passed their clean twins) and the report line names `builtin, check-jsonschema 0.40.0`. With neither file nor tool the gate prints `did not run: schema layer, no vendored github-action.json and no check-jsonschema` and the report lists it. Never pass an `http` or `https` URL to `--schemafile`. The schema types every input `default` as a string, so an unquoted `default: false`, `true` or an empty `default:` fails although GitHub accepts it (2 of 4 public action repositories went red on 5 and 7 such lines): quote the default (`default: 'false'`, which is what the runner passes anyway), or patch the vendored copy to allow `boolean`, `number` and `null` and record the patch. Refresh the copy only at a pin bump and re-run the planted pairs. When the schema rejects a key that GitHub documents, patch the vendored copy and record why. Never delete the key (GHA-FLOW-27). | As of 2026-12 the schema (blob `659b89cf`, [GHA-F11]) caught 4 classes in 0.28 s that actionlint never reads and zizmor passes in silence: a composite output without `value`, composite `pre:`, `post:`, `pre-if:` and `post-if:`, a misspelt key (`deprecation-message` for `deprecationMessage`) and a shell-less composite `run:`, and a top-level `env:` in `action.yml` (not an action key: GitHub ignores it, so a `${{ env.X }}` read in a `with:` is empty and a version pin silently falls back to the action default; langchain `uv_setup/action.yml`, 2026-12-11). Their clean twins gave 0 failures. A schema fetched at gate time changes verdicts without a diff, like an unpinned tool. The detected defects belong to GHA-UNIT-05, GHA-UNIT-11 and SH-CI-06. | See block GHA-GATE-15: the first command must print the schema check, and the second prints nothing when no URL is passed. It hits both the URL form and the vendored form in the first command. | MUST |

```sh
# GHA-GATE-08: a zizmor file with no token assertion, then none that reads a WARN or fatal line. Each prints nothing when compliant. The config file is excluded by its exact path, so a workflow named zizmor.yml is still read
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' ':(exclude).github/zizmor.y*ml' ':(exclude)zizmor.y*ml' \
  | HAS='(^|[[:space:]/])zizmor[[:space:]]+(-|\.)|zizmor-action' LACKS='-n "?[$][{]?GH_TOKEN|GH_TOKEN:[?]|token:[[:space:]]*.*(secrets|github)\.' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' ':(exclude).github/zizmor.y*ml' ':(exclude)zizmor.y*ml' \
  | HAS='(^|[[:space:]/])zizmor[[:space:]]+(-|\.)' LACKS='WARN|fatal|offline mode|failed to validate' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-GATE-09: workflow files whose first five lines carry a generator marker, then skip-by-marker forms in the gate files (read each hit)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*' \
  | xargs -0 -r awk 'FNR == 1 { done = 0 } FNR <= 5 && !done && FILENAME !~ /actions[.]lock$/ && tolower($0) ~ /^[[:space:]]*#.*(@generated|generated (by|from)|autogenerated|auto-generated)/ { print FILENAME; done = 1 }'
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' ':(glob)**/*.toml' \
  | xargs -0 -r grep -n -H -i -E -e 'grep -L[^|]*(generated|do not edit)|(zizmor|actionlint)_ignore' --
# GHA-GATE-10: prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' \
  | xargs -0 -r grep -n -H -E -e '::(set-output|save-state)' -e "using:[[:space:]]*['\"]?node(12|16|20)" --
# GHA-GATE-11: each prints FAIL when its count is below 1. Set GATE_LOG to the saved log first: an unset log prints did not run (the block never exits the shell)
if [ -z "$GATE_LOG" ]; then echo 'did not run: GHA-GATE-11, GATE_LOG unset'; else
for p in '^ran: actionlint' '^ran: zizmor' '^did not run:' '^green does not cover:'; do [ "$(grep -c -E -e "$p" "$GATE_LOG")" -ge 1 ] || echo "FAIL: no line matching $p"; done
fi
# GHA-GATE-15: the first must print the schema check; the second prints nothing when no URL is passed
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e 'check-jsonschema[^|;]*--schemafile[^|;]*github-action' --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e 'check-jsonschema[^|;]*--schemafile +https?://' --
```

## Extra Layers

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-GATE-12 | Enable CodeQL with the `actions` language and Scorecard at repository level, on their own schedule (public repositories or GitHub Advanced Security). List them, poutine and octoscan under `did not run:` in the gate. Never add poutine or octoscan to the blocking gate. | CodeQL CLI 2.27.6 with pack 0.6.41 (`security-extended`) caught 9 of 59 planted defects, every one already caught by actionlint or zizmor, with 0 twin false positives. Run locally it costs 20 to 25 s and about 770 MB, against 0.014 s for actionlint, so it stays CONSIDER and out of the local gate. `secrets-in-artifacts` and the TOCTOU queries did not fire on planted shapes. Hosted default setup was not measured. poutine caught 9 of 59 and octoscan 19 of 59 with no class the pair missed, and octoscan added 8 twin false positives and rejects valid YAML anchors (as of 2026-12, [GHA-F13], [GHA-F46], [GHA-F47]). | See block GHA-GATE-12: the API call must list `actions`, or a workflow must pass `languages: actions` to the CodeQL init step. Not run offline: needs a token. | CONSIDER |
| GHA-GATE-16 | Enable CodeQL `actions` at repository level when a `workflow_run` workflow downloads an artifact, by `actions/download-artifact`, `gh run download` or github-script `downloadArtifact`. List CodeQL under `did not run:` in the local gate. | CodeQL is the only measured tool that flags artifact poisoning: a `workflow_run` workflow downloaded an artifact and ran a file from it, CodeQL reported `actions/artifact-poisoning/critical` with no twin false positive, actionlint was silent, and zizmor reported only a generic `dangerous-triggers`, on the twin too. SHOULD, not MUST: one planted shape, hosted default setup not measured, and whether the query models `gh run download` not measured. GHA-SEC-07 owns the defect. | See block GHA-GATE-16: the first command lists the files in scope. When it is non-empty, the API call must list `actions`, or a workflow passes `languages: actions`. | SHOULD |

```sh
# GHA-GATE-12: repository-level CodeQL (not run offline: needs a token)
gh api "repos/{owner}/{repo}/code-scanning/default-setup" --jq .languages || echo 'did not run: GHA-GATE-12, no token, no admin right or a variable unset'
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' \
  | xargs -0 -r grep -n -H -E -e 'languages:.*actions' --
# GHA-GATE-16: workflow_run files that download an artifact. Empty output means the row does not apply
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' \
  | HAS='^[[:space:]]*workflow_run[[:space:]]*:|^on:.*workflow_run' ALSO='download-artifact|gh run download|downloadArtifact' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
```

## Generated Workflow Files

Applies to a repository whose workflow files come from a generator (a template, a release tool, an agentic-workflow compiler, a copier answers file). A passing drift guard proves that a file equals its render. It never proves that the file is safe: that is GHA-GATE-09.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-FLOW-54 | A repository whose workflow files are rendered by a generator runs a drift guard. The guard renders from the committed source on a clean `actions/checkout` with `persist-credentials: false`, then runs `git diff --exit-code -- .github/workflows`. Its job has `permissions: contents: read`, references no `secrets.*`, and installs the generator version that the file header or answers file records. When the guard feeds a required check, GHA-FLOW-04 applies: no `paths` filter on its trigger. | On a clean checkout the guard goes red on a committed hand edit (measured). Over an uncommitted edit the guard's own render overwrites the edit and exits 0 (measured). The guard runs generator code, so it must hold no write token. An unpinned generator makes the guard flap on every generator release. A path-filtered required check stays Pending. A guard that the generator emits into the generated set disappears together with a hand edit, so add one external check as well. | See block GHA-FLOW-54: the first command lists generated files by the first-five-lines marker. When it is non-empty the second must also be non-empty; before you report no guard, search the repository's own lint task for the generated file's name (a guard may sit in the lint tool, not in `.github/workflows`). The guard may be the generator's own check: cargo-dist's `dist plan` job fails when `release.yml` is stale (atuin, 2026-12-11), and a project test that renders and compares counts when it names the generated file. Reading: the render runs after checkout and before the `git diff`, the job holds `permissions:` and no `secrets.`. | SHOULD |
| GHA-FLOW-55 | Never set a generator's manual-edit opt-out (`allowManualEdits`, `allow_manual_edits`, `allow-dirty`, `stale-check: false`) to turn a red guard green. When an owner sets one, the setting carries a dated reason and a CODEOWNERS entry, and the file stays under GHA-GATE-09 lint. | The opt-out removes the guard together with the edit. With a marker-skip lint gate, a planted injection then passes with nothing red (measured). Every generator documents its opt-out as discouraged. | See block GHA-FLOW-55: prints nothing, or each hit has an adjacent dated reason and its file matches a CODEOWNERS pattern. The list is limited to `.github/` and the generator configs (`dist-workspace.toml`, copier answers, mirror configs): over the whole tree `allow-dirty` matched a product's own `pack --allow-dirty` flag 25 times and hid the one real hit. | SHOULD |
| GHA-FLOW-56 | Before editing a workflow file, read its first five lines. If they carry a generator marker, edit the source the header names (the template, the mirror config, the generator workspace file, the copier answers file, the `.md` source of an agentic workflow) and re-render. Never hand-edit the output, except for a patch after generation that the source records exactly (the header or a script names it) and that a test fails on when it drifts (vscode's gh-aw lock files, 2026-12-11). Reject a pull request that changes a generated file without changing its source, or whose generated diff differs from a re-render. | One template line fixes or breaks every consumer: 450 mirror jobs without `permissions:` on one fleet came from one template. A hand fix is reverted at the next render. | See block GHA-FLOW-56: lists each changed workflow file whose first five lines hold a marker. For each listed file the same diff also changes its source, and the guard's re-render is clean. Procedure check for `ci-review`. | SHOULD |

```sh
# GHA-FLOW-54: generated workflow files, then the drift guard. When the first lists a file, the second must be non-empty
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*' \
  | xargs -0 -r awk 'FNR == 1 { done = 0 } FNR <= 5 && !done && FILENAME !~ /actions[.]lock$/ && tolower($0) ~ /^[[:space:]]*#.*(@generated|generated (by|from)|autogenerated|auto-generated)/ { print FILENAME; done = 1 }'
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*' \
  | xargs -0 -r grep -l -E -e 'git diff --exit-code' -e 'generate --check' -e 'check_integrity' -e 'dist (plan|generate)' -e 'cargo dist' --
# GHA-FLOW-55: prints nothing when no opt-out is set
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**' ':(glob)**/dist-workspace.toml' ':(glob)**/*copier-answers*' ':(glob)**/.mirrorrc*' ':(glob)**/*.generated.*' \
  | xargs -0 -r grep -n -H -E -e 'allowManualEdits' -e 'allow_manual_edits' -e 'allow-dirty' -e 'stale-check:[[:space:]]*false' --
# GHA-FLOW-56: changed workflow files whose first five lines carry a generator marker
if [ -z "$BASE" ]; then echo 'did not run: GHA-FLOW-56, BASE unset (the pull request base ref; an empty one diffs HEAD with itself and reads as clean)'; else
git diff --name-only -z --diff-filter=AM "$BASE"...HEAD -- ':(glob).github/workflows/*' \
  | xargs -0 -r awk 'FNR == 1 { done = 0 } FNR <= 5 && !done && /^[[:space:]]*#.*([@]generated|[Gg]enerated by|DO NOT EDIT|do not edit|auto-generated)/ { print FILENAME; done = 1 }'
fi
```

## Local Runs

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-GATE-13 | Never claim that `act` verified any of these: `permissions`, `GITHUB_TOKEN` scope, OIDC, `concurrency`, `timeout-minutes`, `continue-on-error`, `environment` secrets, runner-image tooling, OS coverage. A claim about any of them, and the fix for any symptom that shows only on the hosted runner, cites a hosted run on the same SHA. Reproduce in this order: static lint, then `act`, then a hosted debug re-run, then a hosted scratch branch (never the default branch). | The act maintainers list these features as ignored. Measured: a job with `timeout-minutes: 1` slept 75 s and passed, and the act image lacks `gh`, `aws`, `az`, `pwsh`, `dotnet`, `java`, `go` and `cargo` (as of 2026-12, [GHA-F12]). MUST because the source is primary and the false claim is measured. The reusable-unit case of this rule has no row of its own. | Reading heuristic. Every "tested with act" note lists only logic classes (expressions, `needs` outputs, matrix, composite or reusable plumbing, `if:` on a supplied payload). Every hosted-only claim links a run ID. | MUST |
| GHA-GATE-14 | Invoke `act` with four controls. A controlled token: `GH_CONFIG_DIR` pointing at an empty directory, or an explicit dummy `GITHUB_TOKEN` secret. `-e` with an event file that holds every `github.event.*` path the workflow reads. An explicit `-P` label-to-image mapping. A result read from the count of `Job succeeded` lines, never from the exit code alone. After a failed run, remove the leftover `act-*` containers and volumes. | With no token given, act 0.2.99 injected the developer's `gh` token (length 40 measured). With no payload, `head.repo.fork == false` evaluates true and a PR-only job runs. `--matrix v:z` ran zero jobs and exited 0. With no `-P` and no `.actrc` a first run printed `Start image=node:16-buster-slim`; the interactive survey defaults to Medium, so the image depends on first-run setup, and `-P` removes that dependency [GHA-F12]. Only the `GH_CONFIG_DIR` form was measured. The dummy-secret form follows from the source. | See block GHA-GATE-14: lists act command lines that lack one control. Each act line must carry `GH_CONFIG_DIR=` or `GITHUB_TOKEN=`, plus `-e ` and `-P `. The assertion step compares the count of `Job succeeded` lines. The container check (not run offline) must be empty at the end of the session. | MUST |

```sh
# GHA-GATE-14: act invocations (reading heuristic: each must carry all three controls). Each command lists a line that lacks one
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e '(^|[[:space:]])act[[:space:]]+(-[A-Za-z]|pull_request|push|workflow_dispatch|schedule)' -- \
  | grep -v -E -e 'GH_CONFIG_DIR=' -e 'GITHUB_TOKEN='
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e '(^|[[:space:]])act[[:space:]]+(-[A-Za-z]|pull_request|push|workflow_dispatch|schedule)' -- \
  | grep -v -E -e '[[:space:]]-e[[:space:]]'
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e '(^|[[:space:]])act[[:space:]]+(-[A-Za-z]|pull_request|push|workflow_dispatch|schedule)' -- \
  | grep -v -E -e '[[:space:]]-P[[:space:]]'
# GHA-GATE-14: leftover containers after a failed run (not run offline: needs Docker). Prints nothing when clean
docker ps -a --format '{{.Names}}' | grep -E -e '^act-'
```

## Wrong and Right

GHA-GATE-06 and GHA-GATE-08: the gate must run zizmor online, pedantic, and fail without a token.

```text
# wrong: regular persona, offline, silent without a token
zizmor .
# right: a token asserted before the run, the persona and floor set, the stderr read from a file outside the tree
ERR=$(mktemp)
if [ -n "$GH_TOKEN" ]; then zizmor --persona=pedantic --min-severity=low --format=plain . 2>"$ERR"; else echo 'did not run: zizmor, no GH_TOKEN'; fi
grep -n -E -e '^ *WARN .*(offline mode|failed to validate|failed to parse input|no commit matching|request error while accessing GitHub API)' -e '^fatal' "$ERR"   # any line fails the gate; other WARN lines are notes
```

A complete lint workflow is in [templates/lint-workflow.yaml](templates/lint-workflow.yaml).

GHA-GATE-05: actionlint takes tracked top-level workflows only.

```text
# wrong: a recursive walk, and an action file
actionlint $(find .github/workflows -name '*.yml') action.yml
# right
git ls-files -z -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r actionlint
```

GHA-GATE-03: a shim names keywords and carries its deletion trigger.

```yaml
# wrong: silences every message, including real defects
paths:
  .github/workflows/**/*.{yml,yaml}:
    ignore: ['.*']
# right: one message per keyword, each with a comment (the full shim is templates/actionlint.yaml)
paths:
  .github/workflows/**/*.{yml,yaml}:
    ignore:
      # cache-mode: delete at the actionlint release that accepts it
      - 'unexpected key "cache-mode" for "(workflow|job)" section'
```

GHA-GATE-09: lint every rendered file.

```text
# wrong: a marker skip, the generated files never reach the tools
grep -L 'DO NOT EDIT' .github/workflows/*.yml | xargs actionlint
# right: every tracked workflow, generated or not
git ls-files -z -- ':(glob).github/workflows/*.yml' | xargs -0 -r actionlint
```

GHA-GATE-14: four controls on every `act` call.

```text
# wrong: no token control, no payload, no image mapping, exit code read as the result
act pull_request
# right (mktemp, because TMPDIR is unset on most Linux and WSL shells)
d=$(mktemp -d) && GH_CONFIG_DIR="$d" act pull_request -e event.json -P ubuntu-latest=catthehacker/ubuntu:act-latest 2>&1 | grep -c 'Job succeeded'
```

## What Agents Get Wrong Here

Ranked by how often each bites. Later measurements added instances to the first six and no new mechanism.

1. **The stale linter treated as the authority on syntax.** Deleting `cache-mode`, `queue`, `ubuntu-26.04` or `$/` after an actionlint error. "Fixing" `syntax-check` noise in an `action.yml`. Deleting a documented `action.yml` key that a stale vendored schema rejects. It bites most: 85 % of the findings an unconfigured actionlint printed on public example repositories were staleness. Check: a lint-fix diff removes no documented key (GHA-FLOW-27, GHA-GATE-15); actionlint runs only on workflows (GHA-GATE-05).
2. **Silencing the gate instead of fixing it.** A catch-all `ignore: '.*'`, `--no-online-audits` "to avoid the token", a disabled security audit, a generated-file marker skip, a manual-edit opt-out to turn a guard green. Check: the GHA-GATE-03, GHA-GATE-06, GHA-GATE-09 and GHA-FLOW-55 blocks, plus the GHA-PIN-09 evasion grep.
3. **A green result read as proof.** Regular zizmor quoted as full coverage, a green actionlint with no shellcheck, `act` exiting 0 after zero jobs, CodeQL cited as TOCTOU coverage or as a superset of zizmor, zizmor's silence on an `action.yml` read as a pass, a green drift guard cited as the reason to skip lint. Check: the `ran:`, `did not run:` and `green does not cover:` lines (GHA-GATE-11), the count of `Job succeeded` lines (GHA-GATE-14), the schema layer (GHA-GATE-15), the GHA-GATE-09 amendment.
4. **Overclaiming from a local run.** "Verified timeouts, concurrency or permissions with act", a PR-only `if:` reported as passing under `act push` with no payload. Check: GHA-GATE-13 (a hosted run ID) and GHA-GATE-14 (`-e` payload).
5. **Invented or remembered flags, keys and versions.** `actionlint --strict`, `zizmor --severity high`, `act --env-file`, zizmor pinned at 1.30.1 from memory, `deprecation-message` for `deprecationMessage`. Check: run the tool with `--help` before using a flag, and compare pins against [references/facts.md](references/facts.md).
6. **Credential exposure through gate and local tooling.** `act` running with the developer's `gh` token, `ACTIONS_STEP_DEBUG` committed to configuration. Check: the token-length probe under `act` (GHA-GATE-14).
7. **Editing the output, not the source.** Hand-fixing a generated workflow, then silencing the red guard. Check: read the first five lines before any edit (GHA-FLOW-56); the opt-out grep (GHA-FLOW-55).
