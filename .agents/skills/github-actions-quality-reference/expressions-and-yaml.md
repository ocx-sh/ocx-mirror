---
title: Expressions, YAML and Keyword Availability Rules
summary: The GHA-FLOW rows for string-typed conditions, status functions, context availability, fromJSON, filter patterns, YAML quoting and anchors, stale-linter shims and the keywords that exist only on github.com and GHEC
---

# Expressions, YAML and Keyword Availability Rules

Owns what a workflow file says to the parser and the expression engine: how `if:` and `${{ }}` coerce and fail, how YAML scalars and filter patterns are read, and which keywords a linter or a GHES server does not know yet. Run control (gates, concurrency, timeouts, runner labels) is the GHA-FLOW-01 to 16 and 60 rows. Untrusted values inside `${{ }}` are the GHA-SEC rows. The lint gate and its versions are the GHA-GATE rows.

Contents: [Dates and Versions](#dates-and-versions) · [Running the Commands](#running-the-commands) ·
[Expressions](#expressions) · [YAML and Filters](#yaml-and-filters) ·
[Keyword Availability and Linter Staleness](#keyword-availability-and-linter-staleness) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Read 2026-12-11. Facts are cited as `[GHA-Fnn]`; their values live in [references/facts.md](references/facts.md). Re-check a row at each actionlint release, at the GHES 3.24 release candidate (planned 2027-02-23), or after 3 months.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| actionlint | latest 1.7.12 (2026-03-30) [GHA-F01]. It rejects `queue`, `background`, `parallel`, `wait`, `wait-all`, `cancel`, `cache-mode`, `$/` in step and reusable-workflow `uses:`, and the labels `ubuntu-26.04` and `ubuntu-26.04-arm` [GHA-F03]. It accepts `case()`, anchors and `timezone`. It flags `paths` on `merge_group` (`[events]`) and a literal `fromJSON('')`. It has no check for payload reads or schedule policy. The `ubuntu-26.04` label fix (issue 742) has been closed since 2026-09-24 and is unreleased | [releases](https://github.com/rhysd/actionlint/releases), 2026-12-11 | 19, 21, 22, 23, 25, 27, 41 |
| zizmor | latest 1.33.1 (2026-11-22) [GHA-F04]. It audits `unsound-contains`, `unsound-ternary` and `unsound-condition`. It prints an "experimental" warning on `parallel` steps and on anchors. It has no audit for a wrong-event payload read | [zizmor audits](https://docs.zizmor.sh/audits/), 2026-11-22 | 19, 21, 25 |
| `case()` | added 2026-01-29. Takes at least 3 arguments: a predicate, a value and a default (`AddFunction<Case>("case", 3, Byte.MaxValue)` in the runner source). A self-hosted runner needs v2.331.0 for step-level expressions. The docs gate it to github.com and GHEC | [changelog](https://blog.github.com/changelog/2026-01-29-github-actions-smarter-editing-clearer-debugging-and-a-new-case-function/), 2026-01-29 | 21, 40 |
| `concurrency.queue` | github.com and GHEC only, since 2026-05-07, behind the docs flag `actions-nga`. Evaluated by the service, so there is no runner floor [GHA-F31] | [changelog](https://github.blog/changelog/2026-05-07-github-actions-concurrency-groups-now-allow-larger-queues), 2026-05-07 | 40 |
| Background steps | `background`, `wait`, `wait-all`, `cancel`, `parallel`. github.com and GHEC only, since 2026-06-25, behind `actions-nga` [GHA-F32]. Runner floor v2.335.0 (the engine); v2.336.0 is the advised floor, because it fixed "Canceled background steps should not impact job result" | [changelog](https://github.blog/changelog/2026-06-25-actions-steps-can-now-be-run-in-parallel), 2026-06-25 | 27, 40 |
| `cache-mode` | github.com and GHEC only, since 2026-09-10; the docs flag file says "dotcom-only". Runner v2.336.0 exposes `ACTIONS_CACHE_MODE`; the floor for the keyword itself is UNVERIFIED [GHA-F14] | [changelog](https://github.blog/changelog/2026-09-10-control-github-actions-cache-access-with-cache-mode), 2026-09-10 | 27, 40 |
| `$/` self-repository `uses:` | since 2026-07-30. Runner v2.336.0 in workflow steps; v2.338.0 in a composite `action.yml` (inferred from release notes). The docs say "The `$/` syntax is not available in GitHub Enterprise Server" [GHA-F33] | [changelog](https://blog.github.com/changelog/2026-07-30-reference-same-repository-actions-with-self-repository-syntax/), 2026-07-30 | 27, 40 |
| YAML anchors | since 2025-09-18. Parsed before the run, so no runner floor. Merge keys `<<:` are unsupported. The docs gate the section to github.com and GHEC [GHA-F37] | [changelog](https://blog.github.com/changelog/2025-09-18-actions-yaml-anchors-and-non-public-workflow-templates/), 2025-09-18 | 25, 40 |
| GHES | supported releases 3.19 to 3.23. 3.23 reached GA on 2026-12-10, with minimum runner 2.337.0. The rendered docs and the release notes of 3.19 to 3.23 name none of the keywords above. 3.24 release candidate planned 2027-02-23 | [GHES release dates](https://raw.githubusercontent.com/github/docs/main/src/ghes-releases/lib/enterprise-dates.json), 2026-12-10 | 40 |
| Actions runner | latest v2.339.0 (2026-12-10) [GHA-F36] | [runner releases](https://github.com/actions/runner/releases), 2026-12-10 | 40, 41 |
| `fromJSON` on the runner | v2.339.0 has no empty-string guard (`FromJson.cs:16-22`; `StrictJsonParsing` is off by default). An empty or whitespace string throws `JsonReaderException: Error reading JToken from JsonReader`, and a condition that throws fails the step. The literal `'null'` is safe. Service-side contexts (`strategy.matrix`, job `if:`) were NOT MEASURED | [FromJson.cs](https://github.com/actions/runner/blob/main/src/Sdk/DTExpressions2/Expressions2/Sdk/Functions/FromJson.cs), v2.339.0 | 41 |
| Path-filter caps | a diff of more than 3,000 files stops matching a path filter [GHA-F39] | [workflow-syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#git-diff-comparisons), 2026-12-11 | 23 |
| act | v0.2.99 [GHA-F12]. It evaluated `github.event.inputs.flag` set to `"false"` as truthy and `inputs.flag` as falsy | [act releases](https://api.github.com/repos/nektos/act/releases/latest), 2026-11-28 | 18 |

Measured on planted files (2026-12-11): 9 of 23 expression and YAML traps were silent in both actionlint 1.7.12 and zizmor 1.33.1. GHA-FLOW-18, 20, 23 and 24 carry the greps for them.

Numbering. This file holds GHA-FLOW-18 to 27, 40 and 41. GHA-FLOW-01 to 17, 28 to 39, 50 to 67 live in other depth files, and the rule index routes them. No rule sits between GHA-FLOW-41 and GHA-FLOW-50.

Not measured (2026-12-11): `fromJSON('')` in `strategy.matrix` and job `if:` (the reason GHA-FLOW-41 is SHOULD); the keyword floor of `cache-mode`; GHES releases after 3.23.

## Running the Commands

Run every command from the repository root. `git ls-files` prints paths relative to the current directory. A list that comes back empty prints nothing, which reads as a pass, so run the canary first.

```sh
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | awk 'END { if (NR == 0) print "canary: no workflow file listed" }'
```

A block labelled `GHA-FLOW-NN` holds the commands of that row. A comment line says what a hit means. Where a row says "Reading heuristic", the command seeds a read and its output is never a pass by itself. A row that names `actionlint` or `zizmor` runs the tool from the repository root under the GHA-GATE rows.

## Expressions

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-FLOW-18 | Never use a string-valued reference as a bare condition. This covers step and job outputs, `env.*`, `github.event.inputs.*` and composite-action inputs. Compare them with `== 'true'` or parse them with `fromJSON()`. One exception: an output whose producer documents it as either empty or `'true'` (for example the `release_created` output of release-please) may be tested bare. Test a typed `inputs.<bool>` as a boolean (`!inputs.x`, `inputs.x == true`), and never compare it with `'true'` or `'false'`. Never write `github.event.inputs.x == false`. | `'false'` is truthy. When types differ, both sides are coerced to numbers, `'false'` becomes NaN, and the comparison is constantly false ([expressions](https://docs.github.com/en/actions/reference/workflows-and-actions/expressions), [inputs note](https://github.com/github/docs/blob/main/data/reusables/actions/inputs-vs-github-event-inputs.md)). Neither linter catches it. In act [GHA-F12], `github.event.inputs.flag` set to `"false"` evaluated truthy while `inputs.flag` evaluated falsy. | See block GHA-FLOW-18: both commands print nothing. A hit on the first is allowed only when its producer documents an empty-or-`'true'` output. The second gives false positives where `== 'true'` is correct: composite-action inputs, and a `type: string` input of a reusable workflow (read the input's `type:` in `workflow_call.inputs`; measured on docker/github-builder, which compares `inputs.registry-login == 'true'` on a string input). | MUST |
| GHA-FLOW-19 | Write every `if:` as a bare expression or as one `${{ ... }}` with nothing around it. Never put `${{ }}` inside an `if: \|` or `if: >` block scalar (use `\|-`). Wrap any condition that starts with `!` in `${{ }}`. | Text around `${{ }}`, including a block scalar's trailing newline, turns the condition into a string that is always true. A bare `!` is a YAML tag ([actionlint if-cond](https://github.com/rhysd/actionlint/blob/main/docs/checks.md#if-cond-constant), [zizmor unsound-condition](https://docs.zizmor.sh/audits/#unsound-condition)). | `actionlint` reports no `if-cond` or `syntax-check` finding. See block GHA-FLOW-19: both commands print nothing. The first reads the one-line forms and cannot see a block scalar, so the second lists every `${{` on the line after an `if: \|` or `if: >` (watched red on a planted `if: \|` with `${{ ... }} && ...` below it and on `if: >` in a generated lock file, quiet on `\|-` with a bare expression). | MUST |
| GHA-FLOW-20 | Test `steps.<id>.outcome` to learn whether a `continue-on-error` step failed. `conclusion` reports the status after `continue-on-error` was applied. | On a failed `continue-on-error` step, `conclusion` is `success`, so a `conclusion == 'failure'` test never fires ([contexts](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts)). No linter catches it. | See block GHA-FLOW-20: each hit's step must lack `continue-on-error`. | MUST |
| GHA-FLOW-21 | Test membership against an array: `contains(fromJSON('["a","b"]'), x)`, never `contains('a,b', x)`. Never write `cond && <falsy> \|\| other`, where the falsy value is `''`, `0`, `false` or `null`. Use `case(cond, a, b)` instead (github.com and GHEC as of 2026-12; a self-hosted runner needs v2.331.0 for step-level expressions), or make the true arm non-falsy. | A string `contains` is a substring test, so a security gate can be bypassed. A falsy true arm silently falls through to `other` ([zizmor unsound-contains and unsound-ternary](https://docs.zizmor.sh/audits/), [case() changelog](https://blog.github.com/changelog/2026-01-29-github-actions-smarter-editing-clearer-debugging-and-a-new-case-function/)). `case()` takes at least 3 arguments: a predicate, a value and a default. | `zizmor` reports no `unsound-contains` or `unsound-ternary`. Fallback: see block GHA-FLOW-21. It also lists `contains(inputs.x, ...)` with a string input first, the same substring bug that neither zizmor nor actionlint reported on a measured deployment workflow. | MUST |
| GHA-FLOW-22 | Keep every workflow clean of actionlint `expression` and `syntax-check` findings for context availability. Never reference `secrets` in `if:`: compute `HAS_X: ${{ secrets.X != '' }}` in job `env:` and test `env.HAS_X == 'true'`. Job-level `if:` sees only `github`, `needs`, `vars` and `inputs`. `hashFiles` works only in step keys. A `uses:` call job takes no `runs-on` and no `timeout-minutes`. Read step outputs as `steps.<id>.outputs` (plural). | These are parse errors, or empty values that fail late. The plural typo `output` expands to an empty string inside `path:`, and files are silently not uploaded ([contexts availability](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts)). | `actionlint` prints no `[expression]` finding. See block GHA-FLOW-22: prints nothing. | MUST |
| GHA-FLOW-41 | Never pass a value that can be empty to `fromJSON()`. Give the producer a non-empty default (`'[]'`, `'{}'`), write `fromJSON(x \|\| '[]')` with a default that fits the consumer, or skip the consuming job with an `if:` on a companion flag that is set only when the value is non-empty. | As of 2026-12 the runner (v2.339.0 [GHA-F36]) parses with no empty-string guard. An empty or whitespace string throws `JsonReaderException`, and a condition that throws fails the step (Dates and Versions). `''` is falsy, so `x \|\| '[]'` substitutes the default. GHA-FLOW-18 recommends `fromJSON()` for parsing, and this rule covers the empty case of that advice. Service-side contexts (`strategy.matrix`, job `if:`) are NOT MEASURED, so the rule is SHOULD. | See block GHA-FLOW-41: lists unguarded calls. Read each call's producer, or the companion `if:` on its job. `actionlint` catches only the literal `fromJSON('')` (`[expression]`). The cell is a reading list capped at 50 lines (107 and 174 lines of `fromJSON(needs.X.outputs.metadata).field` on two trees, none a defect). Two shapes are not findings: `fromJSON(inputs.x)` of a `required: true` `workflow_call` input, and a property read off an object whose producer always emits it (goreleaser `steps.goreleaser.outputs.metadata`); 7 of 7 hits in cargo-binstall and golangci-lint were these (2026-12-11). The finding is a producer a skipped step or job leaves empty. | SHOULD |

```sh
# GHA-FLOW-18: a string output used as a bare condition. A hit is allowed only for an empty-or-'true' producer
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E 'if: *(\$\{\{ *)?(needs|steps)\.[A-Za-z0-9_-]+\.outputs\.[A-Za-z0-9_-]+ *(\}\})? *$' --
# GHA-FLOW-18: boolean inputs compared as strings, or event inputs compared as booleans. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E "github\.event\.inputs\.[A-Za-z0-9_-]+ *(==|!=) *(true|false)|inputs\.[A-Za-z0-9_-]+ *(==|!=) *'(true|false)'" --
# GHA-FLOW-19: a leading ! or an expression joined to more text. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E 'if: *!|if: *\$\{\{.*\}\} *(&&|\|\|)' --
# GHA-FLOW-19: an expression on the line after a block-scalar if:. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r awk 'FNR == 1 { b = 0 } b && /\$\{\{/ { print FILENAME ":" FNR ": " $0 } { b = ($0 ~ /if:[[:space:]]*[|>][+]?[[:space:]]*$/) }'
# GHA-FLOW-20: a conclusion test on failure. The step must not set continue-on-error
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E "steps\.[A-Za-z0-9_-]+\.conclusion *== *'failure'" --
# GHA-FLOW-21: substring contains and falsy ternary arms. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E "contains\('|contains\([A-Za-z_.]*(inputs|vars|env)[A-Za-z_.]*,|&& *('' *|0 *|false *|null *)\|\|" --
# GHA-FLOW-22: the plural typo. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E 'steps\.[A-Za-z0-9_-]+\.output[^s]' --
# GHA-FLOW-41: fromJSON calls with no || default. Read each producer
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -i -E 'fromJSON\((needs|steps|env|inputs|github|vars)[^|]*\)' -- | grep -v -F '||' | head -50
```

## YAML and Filters

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-FLOW-23 | Single-quote every `paths`, `branches` and `tags` pattern. Use `**` wherever depth is intended (`'release/**'`, `'**/*.md'`). Never combine `branches` with `branches-ignore`, or `paths` with `paths-ignore`, on one event: use `!` negation instead. | An unquoted leading `*`, `!` or `[` is a parse error that disables the whole workflow. `*` does not match `/`, so `'release/*'` silently misses `release/1.2/hotfix` ([filter cheat sheet](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#filter-pattern-cheat-sheet)). | `actionlint` reports no `syntax-check` or `events` finding. See block GHA-FLOW-23: it lists candidates to read, because a `- *alias` item (allowed by GHA-FLOW-25) and a flow-list item also match. For depth, read every single-`*` pattern. | MUST |
| GHA-FLOW-24 | Quote version-like scalars (`'3.10'`, `'22.10'`, `'1.20'`). Write a multi-command script with `run: \|`, never `run: >`: folding joins the lines into one command. A single command wrapped over several lines with `run: >` is correct and is not a finding. Quote or block any plain scalar that contains `: ` or ` #`. | YAML reads `3.10` as the float 3.1, and the matrix silently tests the wrong version. `>` folds lines into one command, which is harmful only when the body holds more than one: two of five well-run repositories use `run: >-` for one long command (eight steps in one of them), so the folded half is SHOULD. `: ` breaks the parse. Only the last of these is caught by a linter. | `actionlint` reports no "could not parse as YAML". See block GHA-FLOW-24: both commands print nothing. The first matches an unquoted two-part version that ends in `0` as a `*-version:` value, a block-list item or a flow-list item under any key, and stays quiet on three-part versions such as `1.21.0`, which YAML keeps as strings. The second lists a `run: >` body that holds `&&`, `;`, `\|\|`, a pipe, `then` or `do`: a body with none is one command. | MUST for versions and `: `, SHOULD for a folded multi-command script |
| GHA-FLOW-25 | Use YAML anchors and aliases in hand-written workflows only (supported since 2025-09-18 [GHA-F37]; as of 2026-12 documented for github.com and GHEC only). Never use merge keys `<<:` and never leave an anchor unused. A generator emits fully expanded YAML. | GitHub rejects `<<:` ([anchors changelog](https://blog.github.com/changelog/2025-09-18-actions-yaml-anchors-and-non-public-workflow-templates/), [community discussion 185877](https://github.com/orgs/community/discussions/185877)). A grep-based check and many tools do not resolve aliases. zizmor [GHA-F04] warns that its anchor support is experimental. | `actionlint` reports no anchor `syntax-check` finding. See block GHA-FLOW-25: prints nothing. | SHOULD |
| GHA-FLOW-26 | Parse workflow files in your own tooling with a YAML 1.2 loader (Go `yaml.v3`, `yq` v4, `ruamel.yaml`). Configure yamllint with `truthy: {check-keys: false}` rather than rewriting `on:` to `"on":`. | PyYAML, a YAML 1.1 loader, reads `on` as `True` and `3.10` as 3.1 (measured). | Reading heuristic: see block GHA-FLOW-26. Read each listed file that loads a workflow. | CONSIDER |

```sh
# GHA-FLOW-23: list items that start with a bare *, ! or [. Read each hit; read every single-* pattern for depth
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E '^ *- +[*!\[]' --
# GHA-FLOW-24: unquoted two-part versions ending in 0. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E '(-version: *|^ *- +)[0-9]+\.[0-9]*0 *(#.*)?$|[[ ,][0-9]+\.[0-9]*0 *[],]' --
# GHA-FLOW-24: a folded run: body that holds a second command (quoted spans are dropped first: prose in a quoted argument is not a command; storybook `ecosystem-qa.yml`, 2026-12-11). Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r awk 'FNR == 1 { b = 0 } b && /^[[:space:]]*$/ { next } b { match($0, /^[[:space:]]*/); if (RLENGTH <= k) b = 0; else { t = $0; gsub(/"[^"]*"/, "", t); gsub(/\047[^\047]*\047/, "", t); if (t ~ /&&|;|\|\||[|]|(^|[[:space:]])(then|do)([[:space:]]|$)/) { print FILENAME ":" FNR ": " $0; b = 0 } } } !b && /run:[[:space:]]*>[-+]?[[:space:]]*$/ { match($0, /^[[:space:]]*(-[[:space:]]+)?/); k = RLENGTH; b = 1 }'
# GHA-FLOW-25: merge keys. Prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | xargs -0 -r grep -H -n -E '<<:' --
# GHA-FLOW-26: Python files that load YAML. Read each one that loads a workflow
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.py' ':(glob)scripts/**/*.py' ':(glob)tools/**/*.py' | xargs -0 -r grep -l -E 'yaml\.(safe_)?load' --
```

## Keyword Availability and Linter Staleness

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-FLOW-27 | Never delete, rename or downgrade a documented keyword, label or function to silence a stale linter. Add new runner labels under `self-hosted-runner.labels` in `.github/actionlint.yaml`. Record any other keyword rejection as a dated `ignore:` pattern. As of 2026-12 the affected names are the ones [GHA-F03] lists, and `templates/actionlint.yaml` carries each: the labels `ubuntu-26.04` and `ubuntu-26.04-arm`; `concurrency.queue`; the step keys `background`, `parallel`, `wait`, `wait-all` and `cancel`; `cache-mode` at workflow and job level; the permission scopes `code-quality`, `copilot-requests` and `vulnerability-alerts`; the job-context properties `job.workflow_ref`, `job.workflow_sha`, `job.workflow_repository` and `job.workflow_file_path`; and `$/` in step and reusable-workflow `uses:`. Custom larger-runner and third-party runner labels are configuration, not staleness: list them under `self-hosted-runner.labels` with the provider named. Two messages are not staleness: a top-level `description:` key (undocumented; GitHub ignores it, so delete it) and `typed as string by reusable workflow ... bool value cannot be assigned` (quote the value). `case()` and anchors need no exception. Scope the background-family ignores to `.github/workflows/**`, because inside a composite `action.yml` `background` and `parallel` are real errors. The same rule holds for a key that a vendored `action.yml` schema rejects: patch the vendored copy and never delete the key. | actionlint 1.7.12 [GHA-F01] is still the latest release and rejects every name above [GHA-F03]. In exemplar repositories, 85 % of actionlint findings come from tool staleness. On one fixture per keyword, the scoped shim turned every keyword fixture clean, and it still reported the three real defects: a `<<:` merge key, `paths` on `merge_group`, and `fromJSON('')`. The message `step must run script with "run" section or run action with "uses" section` is generic: ignore it only in files that use the background family. | Diff review for removed keys. See block GHA-FLOW-27: it shows the documented exceptions, and each needs a date and a deletion trigger in a comment above it. The shim file is `templates/actionlint.yaml`, and the gate owns its version pins (GHA-GATE-03). | MUST |
| GHA-FLOW-40 | Never use `concurrency.queue`, the background-step family, `case()`, `cache-mode`, `$/` or YAML anchors in a workflow or action that must run on GHES. On self-hosted runners, use them only at or above the runner floor in Dates and Versions. State the floor in a comment beside the first use. | As of 2026-12 every one of them is documented for github.com and GHEC only. `queue` and the background family sit behind the docs flag `actions-nga` (`fpt`, `ghec`). `cache-mode`'s flag file says "dotcom-only". `case()` and anchors sit inside `ifversion fpt or ghec`. The docs say "The `$/` syntax is not available in GitHub Enterprise Server". The rendered GHES 3.19, 3.22 and 3.23 docs and the release notes for 3.19 to 3.23 name none of them. The flag is a docs flag, not a product switch, so this rule is SHOULD. Agents copy the syntax into GHES repositories because it looks plain. The owner rows are GHA-UNIT-09 for `$/` and GHA-CACHE-01 and GHA-CACHE-02 for `cache-mode`: this row adds only the deployment gate. | See block GHA-FLOW-40: in a GHES-targeted repository it prints nothing. The keyword cell skips keys inside a `with:` or `inputs:` mapping, so an input named `wait`, `cancel` or `parallel` is not listed; read each remaining hit. On self-hosted runners, compare the runner version with the floors. | SHOULD |

```sh
# GHA-FLOW-27: the shim entries. Each needs a dated comment above it and an entry in the list of names above
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/actionlint.yaml' ':(glob).github/actionlint.yml' | xargs -0 -r grep -H -n -E 'labels:|ignore:' --
# GHA-FLOW-40: keywords that exist on github.com and GHEC only. In a GHES repository prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'case\(|uses: *\$/|[:-] +&[A-Za-z0-9_-]+ *$' --
# GHA-FLOW-40: the keyword keys, outside a with: or inputs: mapping (an input named parallel or wait is not a step key; pyTooling `UnitTesting.yml`, 2026-12-11)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r awk 'FNR == 1 { w = -1 } !/^[[:space:]]*(#|$)/ { match($0, /^[[:space:]]*/); n = RLENGTH; if (w >= 0 && n <= w) w = -1; if (w < 0 && $0 ~ /^[[:space:]]*(with|inputs|outputs|secrets):[[:space:]]*(#.*)?$/) { w = n; next } if (w < 0 && $0 ~ /^ *(- +)?(queue|cache-mode|background|parallel|wait|wait-all|cancel):/) print FILENAME ":" FNR ": " $0 }'
```

## Wrong and Right

A string output is truthy even when it is `'false'` (GHA-FLOW-18).

```yaml
# wrong
if: steps.check.outputs.ok
```

```yaml
# right
if: steps.check.outputs.ok == 'true'
```

Text around `${{ }}` turns the condition into a string that is always true (GHA-FLOW-19).

```yaml
# wrong
if: |
  ${{ github.event_name == 'push' }} && github.ref == 'refs/heads/main'
```

```yaml
# right
if: github.event_name == 'push' && github.ref == 'refs/heads/main'
```

A string `contains` is a substring test (GHA-FLOW-21).

```yaml
# wrong: contains('main,release', 'ain') is true
if: contains('main,release', github.ref_name)
```

```yaml
# right
if: contains(fromJSON('["main","release"]'), github.ref_name)
```

YAML reads `3.10` as the float 3.1 (GHA-FLOW-24).

```yaml
# wrong
python-version: 3.10
```

```yaml
# right
python-version: '3.10'
```

A deleted `cache-mode:` line passes actionlint and drops the control. Keep the key and shim the linter (GHA-FLOW-27).

```yaml
# wrong: key deleted to silence "unexpected key cache-mode"
jobs:
  publish:
    runs-on: ubuntu-26.04
```

```yaml
# right: key kept in the workflow
jobs:
  publish:
    runs-on: ubuntu-26.04
    cache-mode: none
```

```yaml
# right: .github/actionlint.yaml. Dated 2026-12-11. Delete this entry at the actionlint release that accepts cache-mode
paths:
  .github/workflows/**/*.yml:
    ignore:
      - 'unexpected key "cache-mode" for'
```

An empty output throws in `fromJSON` (GHA-FLOW-41).

```yaml
# wrong: throws when the output is empty
if: contains(fromJSON(needs.plan.outputs.names), 'api')
```

```yaml
# right: an empty output reads as an empty list
if: contains(fromJSON(needs.plan.outputs.names || '[]'), 'api')
```

## What Agents Get Wrong Here

1. **The stale linter treated as the authority on syntax.** The agent deletes `cache-mode`, `queue`, `ubuntu-26.04` or `$/` after an actionlint error, or deletes a documented `action.yml` key that a stale vendored schema rejects. It bites most: 85 % of unconfigured exemplar findings are staleness. Check: the diff of a lint-fix commit removes no documented key (GHA-FLOW-27).
2. **Stringly-typed expressions.** The agent writes `if: ${{ needs.a.outputs.flag }}` (`'false'` is truthy), mixes `github.event.inputs` with typed `inputs`, uses `contains('a,b', x)`, writes `cond && '' || y`, tests `conclusion` instead of `outcome`, writes `steps.x.output`, or passes a possibly empty output to `fromJSON()`. Check: GHA-FLOW-18 and GHA-FLOW-20 by grep, because neither linter catches them; GHA-FLOW-21 by zizmor; GHA-FLOW-22 by actionlint; GHA-FLOW-41 by grep and reading.
3. **The YAML layer.** The agent writes `${{ }}` inside `if: |`, an unquoted `**/*.md` or `!docs/x`, `python: [3.9, 3.10]`, a folded `run: >`, a `<<:` merge key, or rewrites `on:` as `"on":`. Check: actionlint `syntax-check` and `if-cond` for the parse failures; GHA-FLOW-23 and GHA-FLOW-24 by grep for the silent ones (`*` depth, floats, `>`).
4. **New keywords copied into a GHES repository.** The agent knows `queue`, the background family, `case()`, `cache-mode`, `$/` and anchors, and writes them where GHES or an old self-hosted runner cannot run them. It also invents `max-queued` or `queue: fifo`. Check: GHA-FLOW-40 grep and the Dates and Versions table.
