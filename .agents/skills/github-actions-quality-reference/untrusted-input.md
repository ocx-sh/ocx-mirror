---
title: Untrusted Input in GitHub Actions
summary: The GHA-SEC rows for attacker-controlled text in workflows and composite actions, covering the four trust classes of every expression, action inputs that evaluate their own text, writes to the environment, path and output files, and bot-identity gates
---

# Untrusted Input in GitHub Actions

Owns what may reach executable text in a workflow or a composite action: the trust class of every `${{ }}` value, the sinks that interpret text, the file-command writes, and the identity gates that decide who counts as a bot. Privileged triggers are GHA-SEC-05 to GHA-SEC-08, token scope is GHA-TOK, and shell detail inside `run:` is SH-CI-07, SH-CI-08, SH-CI-09, SH-CI-10, SH-CI-23 and SH-CI-24, which this file cites and does not restate. Run every command from the repository root. `CHECKS` is `.claude/skills/github-actions-quality-reference/checks` (`$CLAUDE_CONFIG_DIR/skills/github-actions-quality-reference/checks` when installed globally); set it with `: "${CHECKS:=...}"` so a value you already exported stays.

Contents: [Dates and Versions](#dates-and-versions) · [Trust Classes](#trust-classes) ·
[Expression and Action-Input Sinks](#expression-and-action-input-sinks) ·
[File Commands](#file-commands) · [Identity Gates](#identity-gates) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured 2026-12-11 on planted fixtures (19 fixtures through actionlint, zizmor and act). Tool versions and facts are in [references/facts.md](references/facts.md): actionlint 1.7.12 [GHA-F01], zizmor 1.33.1 [GHA-F04], act v0.2.99 [GHA-F12]. IDs in this file run GHA-SEC-01 to GHA-SEC-04 with no gap and no retired ID.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| actionlint reach | reports `[expression]` for a direct `github.event.*` read in `run:` only; it does not lint `action.yml` | local run of actionlint 1.7.12, 2026-12-11 | 01 |
| zizmor `template-injection` reach | covers `inputs`, `needs`, `matrix` and composite `action.yml`; its action-sink list holds 14 entries (`crates/zizmor/data/codeql-injection-sinks.json`, zizmor 1.33.1) | [audits](https://docs.zizmor.sh/audits/), 2026-12-09 | 01, 02 |
| zizmor blind spots | interpreting action inputs outside its 14-entry list, newline injection into `$GITHUB_OUTPUT`, prompts, executing a downloaded artifact, `author_association` gates, an unknown `permissions:` scope key (measured red on planted fixtures, zizmor 1.33.1) | local run, 2026-12-11 | 02, 03 |
| `$GITHUB_ENV`, `$GITHUB_PATH` and `$GITHUB_OUTPUT` parsing | the runner splits each line of the file on the first `=`, so a newline in a value adds a key (`src/Runner.Worker/FileCommandManager.cs`, main, last changed 2026-07-07) | [FileCommandManager.cs](https://github.com/actions/runner/blob/main/src/Runner.Worker/FileCommandManager.cs), 2026-07-07 | 03 |
| login charset | github.com and Enterprise Managed Users logins are `[A-Za-z0-9-]`, EMU adds `_<shortcode>`, at most 39 characters; GHES and GitHub App bots not measured | [username considerations](https://docs.github.com/en/enterprise-cloud@latest/admin/managing-iam/iam-configuration-reference/username-considerations-for-external-authentication), 2026-12 | 01, 04 |
| github-script injection | GHSL-2025-091: a PR comment body inside a JavaScript template literal in `script:`, under `issue_comment`, with `contents: write` and a bot token; reported 2025-08-04, fixed 2025-08-05 | [advisory](https://securitylab.github.com/advisories/GHSL-2025-091_ansys_pymapdl/), 2025-09-02 | 02 |
| double evaluation | GHSL-2020-173: code execution through double template evaluation in gajira-comment | GitHub Security Lab advisory, 2020 | 02 |
| branch-name injection | the Ultralytics compromise (2024-12) was a branch name injected through a composite `run:` | public incident reports, 2024-12 | 01 |

## Trust Classes

Classify every `${{ }}` before you decide where it may go. The class follows who controls the value, not where it is read.

| Class | Contexts | Inline in executable text |
|---|---|---|
| attacker | issue, PR, comment, review and release text; titles, bodies, labels; commit messages and author name or email; `github.head_ref`; `pull_request.head.ref` and `label`; `github.ref` and `github.ref_name` on PR and tag triggers (a tag name is chosen by anyone who may push a tag: helix `gh-pages.yml` builds a path from `basename ${{ github.ref }}`); `client_payload.*`; `workflow_run.head_branch` and `display_title`; artifact contents; `github.event.*.{name,full_name,email,default_branch}` of a fork head repository (a fork's default branch name is attacker-chosen) and `github.event.pages.*`; any other `github.event.*` field the platform row does not name | never |
| collaborator | `inputs.*` of `workflow_dispatch` and `workflow_call` | never (zizmor rates it High); a `type: choice`, `boolean` or `number` input is a closed or coerced value, so a hit on one is SHOULD (route it through `env:`) while a string input stays MUST (JamesIves `release.yml` expands a `choice` input `bump` into `npm version`, 2026-12-11; that the dispatch rejects a value outside the options is UNVERIFIED, not exercised) |
| workflow-derived | `needs.*.outputs.*`, `steps.*.outputs.*`, non-literal `matrix.*`, `env.*`, `vars.*` | only when the producer is proven literal or validated; `needs.*.result` and `steps.*.outcome` are safe enums |
| platform (a closed list: a field not named here is attacker class until proven otherwise) | `github.sha`, `run_id`, `run_number`, `repository`, `event_name`, `runner.*`, numeric `*.number`, `pull_request.head.sha` | allowed; route through `env:` for uniformity |

Routing `secrets.*` and `github.actor` through `env:` when they sit inside `run:` is SHOULD, not MUST: zizmor rates secrets Low and pedantic only, and a login cannot carry a shell metacharacter. Both become MUST once the project gates on `zizmor --persona pedantic`. `run_expr.awk` tags each hit `[event]`, `[input]`, `[output]`, `[other]`, `[secret]`, `[env]` or `[matrix]` and prints them in that order, so the injection classes come first (168 hits on five trees held 4 real findings). It prints a `matrix.<key>` hit (other than `matrix.os`) only when the file's `matrix:` block holds a `${{ }}` or `fromJSON` value; for a literal matrix it prints one count line, because a key over a literal list is workflow-derived with a literal producer (16 of 17 hits on five trees, 2026-12-11). Read a `fromJSON` matrix or an `include` built from output as unproven.

## Expression and Action-Input Sinks

Commands that contain a pipe sit in the block under the table, labelled by ID. A "reading grep" lists sites to read, and every hit is read before it counts as a finding. Run the canary first. A line that starts with `canary:` means a list is empty and every empty result below is void.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-SEC-01 | Classify each `${{ }}` as attacker, collaborator, workflow-derived or platform (Trust Classes). Never expand an attacker-class or collaborator-class value into executable text. Expand a workflow-derived value only when its producer is proven literal or validated; otherwise treat it like attacker text. Executable text covers `run:`, `actions/github-script` `script:` and a composite action's `run:` that reads `inputs.*`. Map the value in `env:` and read it with the interpreter's own syntax: `"$VAR"`, `$env:VAR` or `process.env.VAR`. Never use `${{ env.VAR }}` there. A Windows step that handles such text uses `pwsh`, not `cmd`. | Substitution happens before the shell parses the script, and quoting around `${{ }}` does not help. act ran a planted issue title as shell, and a job output carried the same payload into a second job (act v0.2.99, [GHA-F12]). The Ultralytics compromise (2024-12) was a branch name injected through a composite `run:`. | actionlint `[expression]` sees direct event fields only. `zizmor --offline --persona regular .` reports `template-injection`. `checks/run_expr.awk` (block GHA-SEC-01) prints only the expressions inside `run:` and github-script `script:` bodies, which is where the finding is: read and classify each. A second grep lists the other key sites (action inputs, `if:`, `name:`); a hit passes under an `env:` key or in a non-interpreting `with:` input. Counts measured 2026-12-11: the old single grep printed 158 lines on one repository of which 95 were `matrix.` and 14 were real candidates, and 1,134 lines on another with none inside `run:`. | MUST |
| GHA-SEC-02 | Never pass attacker-class or workflow-derived text into an action input that the action evaluates as a script, command, template or message body. Examples are github-script `script`, yq or jq `cmd`, ssh or azure `script` and `inlineScript`, slack `custom_payload`, `*_template` inputs and gajira `comment`. Pass an identifier such as `github.event.comment.id` and let the action fetch the text, or validate the text to a literal in an earlier step. | `env:` cannot protect an input the action interprets. GHSL-2020-173 was code execution through double template evaluation in gajira-comment. In GHSL-2025-091 a comment body sat in a JavaScript template literal inside `script:`, and a template literal is not a quote. | zizmor covers a fixed list of 14 actions only. For every other action see block GHA-SEC-02: the first grep lists same-line expressions, the second lists every github-script step so you read each `script:` body, because a block-scalar body hides the expression from the first grep. The first grep matches key names that end or contain `script`, `cmd`, `command`, `args`, `options` or `template`, so `publish-script`, `version-script` (changesets), `before-script-linux` and `docker-options` (maturin) are listed, not only `script:`. Read the action README to see whether the input is code, a template or a command, and read any `with:` value that holds `${{ ... outputs.` or `inputs.` whatever its key is called. | MUST |

```sh
# canary: both lists must print nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no workflow files listed" }'
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no action manifests listed (fine for a repository without composite actions)" }'
# GHA-SEC-01: every expression inside a run: or github-script script: body, one per line; classify each (Trust Classes)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r awk -f "$CHECKS"/run_expr.awk --
# GHA-SEC-01: the attacker-class and collaborator-class names anywhere else (action inputs, if:, name:); pass only under env: or a non-interpreting with: input. matrix. and env. are left out on purpose: read them in the first list
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E '\$\{\{[^}]*(github\.event\.|github\.head_ref|github\.ref_name|inputs\.|needs\.[^}]*\.outputs|steps\.[^}]*\.outputs)' --
# GHA-SEC-02: action inputs that carry code, a template or a message body, same-line expressions
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E '^[[:space:]]+([a-z_-]*(script|cmd|command|args|options|template)[a-z_-]*|run|inlineScript|custom_payload|comment|body)[[:space:]]*:.*\$\{\{' --
# GHA-SEC-02: every github-script step; read each script: body for ${{ }}
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'actions/github-script@' --
```

## File Commands

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-SEC-03 | Never write attacker-class or unvalidated workflow-derived text to `$GITHUB_ENV` or `$GITHUB_PATH`, and never write it to `$GITHUB_OUTPUT` as `key=value`. Validate it against a closed character set first (for example `case "$V" in (*[!A-Za-z0-9._/-]*) exit 1;; esac`), or write the text to a file under `$RUNNER_TEMP` and pass the path. This holds after `env:` indirection too. SH-CI-09 and SH-CI-10 cover the delimiter form. | The runner parses these files line by line and each `NAME=VALUE` line sets a key. A newline in the value adds a second key, and act showed it overriding `admin=false`. Settled in runner source: each line splits on the first `=`. | See block GHA-SEC-03: the pattern is broad on purpose. It lists `>>`, `>`, `tee -a` and pwsh `Add-Content $env:GITHUB_ENV`, which a redirect-only pattern misses. Read every hit: each write must be a literal, a validated variable, or a heredoc with a per-write random delimiter. zizmor `github-env` fires on the trigger, not on the value. | MUST |

```sh
# GHA-SEC-03: every write site of the three file commands, including the scripts a unit ships (a Docker or composite action's *.sh); read each hit
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(glob)**/*.sh' | xargs -0 -r grep -H -n -E 'GITHUB_(ENV|PATH|OUTPUT)' --
```

## Identity Gates

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-SEC-04 | Never gate a privileged step on `github.actor`, `github.triggering_actor` or `github.actor_id` equalling a bot. On `pull_request`, test `github.event.pull_request.user.login == 'dependabot[bot]' && github.event.pull_request.head.repo.full_name == github.repository`. Add `dependabot/fetch-metadata` where commit provenance matters. | `actor` is whoever acted last on the triggering context, so it can be spoofed. zizmor also flags comparisons with known bot ids, so `actor_id` is not a fix. | zizmor `bot-conditions`. See block GHA-SEC-04: the first command prints nothing when the rule holds. The second lists `!=` comparisons: on a privileged step a `!=` skip grants nothing, but a verification step (a `dist/` drift check, a signature or test step) skipped by actor identity is a finding, because the bot's own change then lands unchecked (SHOULD; changed-files `test.yml` skips its `Verify` step for `dependabot[bot]`, 2026-12-11). | MUST |

```sh
# GHA-SEC-04: any hit is the finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.(triggering_)?actor(_id)?[[:space:]]*==' --
# GHA-SEC-04: a skip by actor identity. Read each hit: a verification step skipped this way is a SHOULD finding, a privileged step skipped this way grants nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.(triggering_)?actor(_id)?[[:space:]]*!=' --
```

## Wrong and Right

Shell sink (GHA-SEC-01).

```yaml
# wrong
- run: echo "${{ github.event.issue.title }}"
# right
- env:
    TITLE: ${{ github.event.issue.title }}
  run: printf '%s\n' "$TITLE"
```

Script sink (GHA-SEC-02).

```yaml
# wrong
- uses: actions/github-script@0000000000000000000000000000000000000000 # v9.0.0
  with:
    script: |
      const body = `${{ github.event.comment.body }}`;
# right
- uses: actions/github-script@0000000000000000000000000000000000000000 # v9.0.0
  env:
    BODY: ${{ github.event.comment.body }}
  with:
    script: |
      const body = process.env.BODY;
```

File command (GHA-SEC-03).

```yaml
# wrong
- run: echo "REF=${{ github.head_ref }}" >> "$GITHUB_ENV"
# right
- env:
    HEAD_REF: ${{ github.head_ref }}
  run: |
    case "$HEAD_REF" in (*[!A-Za-z0-9._/-]*) echo "bad ref" >&2; exit 1;; esac
    echo "REF=$HEAD_REF" >> "$GITHUB_ENV"
```

Identity gate (GHA-SEC-04).

```yaml
# wrong
if: github.actor == 'dependabot[bot]'
# right
if: >-
  github.event.pull_request.user.login == 'dependabot[bot]' &&
  github.event.pull_request.head.repo.full_name == github.repository
```

## What Agents Get Wrong Here

Ranked by how often each bites.

1. **The quoting and indirection illusion.** The agent quotes `"${{ ... }}"` and calls it safe, writes `${{ env.X }}` right after adding `env:`, believes `env:` fixes `$GITHUB_OUTPUT`, `$GITHUB_ENV` and action-input sinks, and treats `needs`, `matrix` or `inputs` as trusted because they are not "event". Check: `zizmor --persona regular` `template-injection`, plus the GHA-SEC-01, GHA-SEC-02 and GHA-SEC-03 reading greps.
2. **Identity by label.** The agent writes `github.actor == 'dependabot[bot]'`, or treats a name as proof of who produced a value. Check: zizmor `bot-conditions`, and the GHA-SEC-04 grep.
3. **Trusting tool silence.** The agent treats a clean actionlint run as secure, though actionlint does not lint `action.yml` and reads direct event fields only. It treats a clean zizmor run as complete, though zizmor misses everything in the zizmor blind-spot row of Dates and Versions. Check: run the reading greps of this file on every workflow and action manifest, whatever the tool printed.
4. **Event text in a prompt.** The agent splices an issue title into a model prompt, which `env:` does not fix. Check: GHA-AGENT-01, because no linter sees prompts.
