---
paths:
  - "**/.gitlab-ci.yml"
  - "**/.gitlab-ci.yaml"
  - "**/.gitlab/ci/**/*.yml"
  - "**/.gitlab/ci/**/*.yaml"
  - "templates/*.yml"
  - "templates/*/template.yml"
  - "**/gitlab-ci-quality-reference/templates/*.yml"
  - "**/func.yml"
  - "**/step.yml"
  - "**/.gitlab/duo/agent-config.yml"
summary: GitLab CI/CD pipelines, components and Functions written to hold against wrong job selection, silent merges of YAML, untyped inputs, unpinned includes, credential exposure and unsafe deploys
keywords: gitlab-ci,gitlab-ci.yml,rules,workflow-rules,needs,spec-inputs,ci-cd-components,catalog,include,id_tokens,ci_job_token,resource_group,interruptible,retry,gitlab-functions,func.yml,gitlab-ci-local,ci-lint,ci
license: Apache-2.0
repository: https://github.com/ocx-sh/grimoire-lore
metadata:
  grim.requires.skills.gitlab-ci-quality-reference: "./gitlab-ci-quality-reference:0"
---

# GitLab CI/CD Quality

Traps, not a tutorial. Every line names a mistake an agent makes by default when it writes GitLab CI: `only:`, rules that start two pipelines per push, a job `script` or `id_tokens` it expects to merge with `default:`, an untyped input that silently becomes a string, a component pinned to `@~latest`, `aud: https://gitlab.com` for AWS, `retry: 2` on a test, and `step:` instead of `func:`. Scope: pipeline files, included CI files, Catalog component templates, GitLab Functions (`func.yml`) and the Duo agent config. Shell inside `script:` is `shell-quality`.

Terms, used identically in every file: a **project pipeline** is defined in a project's own files. A **component** is a Catalog `templates/` file. A **deploy-class job** holds `resource_group:` or `environment:`, or changes something outside the pipeline (a registry push, Pages, a publishing `run:` step); a job that only locks (`resource_group:` alone, nothing changed outside the pipeline) is lock-only and takes only GL-FLOW-28, and a build whose `environment:` only scopes variables (artifacts, no `url:`) is read, not deploy-class. A **credential job** holds a protected variable, `secrets:`, `id_tokens:`, `release:` or a production `environment:`, or hands `CI_JOB_TOKEN` or `CI_REGISTRY_PASSWORD` to a command or function, downloads Secure Files, loads a key or sends a `PRIVATE-TOKEN:` header (GL-SEC-05). **CI Lint** is the server lint API.

Contents: [The Gate](#the-gate) · [Non-Negotiables](#non-negotiables) ·
[Where the Depth Is](#where-the-depth-is) · [Severity](#severity) ·
[Siblings](#siblings)

## The Gate

Run it after every change to a pipeline file, an included CI file, a component template or a `func.yml`. The scripts ship in the `gitlab-ci-quality-reference` skill: `CHECKS=.claude/skills/gitlab-ci-quality-reference/checks` (`${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/gitlab-ci-quality-reference/checks` when installed globally, `skills/gitlab-ci-quality-reference/checks` in a checkout of the catalog). Run every step from the repository root. `GL_LINT_TOKEN` is a Developer project access token with `read_api` (GL-GATE-13).

```sh
sh "$CHECKS"/gl_files.sh all | xargs -0 -r yamllint -s -d '{rules: {key-duplicates: enable, octal-values: {forbid-implicit-octal: true, forbid-explicit-octal: true}, truthy: {check-keys: false}}}'   # 1 yamllint [GL-F42]: duplicate keys, YAML 1.1 octal and truthy (GL-GATE-01)
sh "$CHECKS"/gl_files.sh schema | xargs -0 -r check-jsonschema --builtin-schema vendor.gitlab-ci --data-transform gitlab-ci --regex-variant nonunicode   # 2 check-jsonschema [GL-F51], pipeline files only; prints SKIP for a two-document file or one with !reference as a mapping value (GL-GATE-03)
sh "$CHECKS"/local_gate.sh preview   # 3 gitlab-ci-local [GL-F43]; prints SKIP for a run: job (GL-GATE-06) and did not run for its known misfires (GL-GATE-04)
sh "$CHECKS"/local_gate.sh chain   # 4 its own invocation, never with --list (GL-GATE-04)
sh "$CHECKS"/gl_files.sh all | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py spec   # 5 spec:inputs headers (GL-INPUT-01, 02, 03, 05, 06; GL-COMP-07); NODESC is SHOULD and does not fail, VARDEFAULT is information (read the use site) and exits 0
sh "$CHECKS"/gl_files.sh all | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py vars   # 6 values YAML 1.1 rewrites, mapping-shaped script items (GL-FLOW-18)
sh "$CHECKS"/gl_files.sh all | xargs -0 -r awk -f "$CHECKS"/gljobs.awk   # 7 only/except, trigger, deploy, timeout and retry blocks, default: retry (GL-FLOW-01, 21, 23, 26, 27, 29, 31 to 33)
sh "$CHECKS"/local_gate.sh merged   # 7b the same checks over the merged preview, which sees a retry in a hidden job or an extends parent; did not run: or SKIP like steps 3 and 4 (GL-GATE-10)
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r awk -f "$CHECKS"/workflow_rules.awk   # 7c the workflow:rules block and rule-less jobs of every pipeline file, which gljobs.awk does not read (GL-FLOW-02, 03); a read: line is read, not fixed
{ sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r awk -f "$CHECKS"/include_ref.awk; sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py trig; }   # 7d include:project with no ref:, multi-project triggers that forward secrets (GL-CAT-13, GL-SEC-13)
{ sh "$CHECKS"/gl_files.sh runs | xargs -0 -r awk -f "$CHECKS"/func_script_inject.awk; sh "$CHECKS"/gl_files.sh func | xargs -0 -r awk -f "$CHECKS"/func_exec_inject.awk; }   # 8 a run: job, func.yml, step.yml or a function file a func: names: no ${{ }} in a script body or -c command (GL-FUNC-05); a classic script: is not read
sh "$CHECKS"/func_yml.sh   # 8b func.yml and step.yml: two documents, typed inputs, identifier names; an unknown key prints [SHOULD] (GL-FUNC-07)
sh "$CHECKS"/server_lint.sh   # 9 CI Lint static and dry run with GL_LINT_TOKEN, else SKIP and exit 3 (GL-GATE-05, 09, 13, 16)
```

Run each line as its own command. Judge a step by its printed lines, not by the exit code: `xargs` turns a child's exit 1 to 125 into 123, so a red step can exit 123, and a step that only prints findings can exit 0. A step that cannot run prints `did not run: <reason>` (exit 2) or `SKIP <tool>: <reason>` (exit 3); both go under `did not run:` and are never green. `server_lint.sh`, `local_gate.sh` and the `.sh` and `.py` checks exit 0 clean, 1 on a finding, 2 when they did not run and 3 on a skipped layer; a job tolerates 3 only through `allow_failure: exit_codes: 3`, never `allow_failure: true`. Steps 3, 4 and 7b fetch remote includes from the network (one include host rate-limits a second call within seconds: space them 30 seconds apart) and remove the `.gitlab-ci-local/` directory they create; each prints `ok gitlab-ci-local MODE` on success and `did not run:` for a fetch failure (a self-test pinned to a short SHA, GL-CAT-01; an HTTP 429) and for the valid files the tool rejects: `tags: []` from a component, a `key: null` unset, a `number` input with `default: null` (GL-GATE-04). A CI config path other than the root file runs through `--file`. The file lists come from `gl_files.sh`, which adds every `include: local:` file of a pipeline file, any letter case of `.gitlab/ci/`, and the files a `func:` names; a file the lists still miss (an include built from a variable, a Catalog component outside root `templates/`, `.gitlab/duo/agent-config.yml`, which only the GL-SEC-50 block reads) is read by hand. Each skipped layer prints `SKIP <tool>: <reason>`, and with no token the gate also prints `NOT RUN (needs a GitLab token):` followed by the server-only classes. End every run with `ran:`, `did not run:` and `green does not cover:` lines; a log without them is a failed gate. Not measured: gitlab.com 19.7, Premium and Ultimate features, and runners other than docker on Linux (as of 2026-12-11, [GL-F48]). `lint-and-local.md` explains each layer; `templates/lint-job.gitlab-ci.yml` is the job to adapt.

## Non-Negotiables

Every line below blocks a merge within the scope it names. IDs resolve through [Where the Depth Is](#where-the-depth-is), where each rule carries its rationale and verification.

| # | Rule | ID |
|---|---|---|
| 1 | Write `rules:`. Never write `only:` or `except:`. | GL-FLOW-01 |
| 2 | When any rule can match `merge_request_event`, give every job `rules:`. Make the root `workflow:rules` yield exactly one pipeline per push, in this order: MR-event accept, open-MR guard, branch, then tag when tag jobs exist (another block that passes the GL-FLOW-19 matrix is equivalent). | GL-FLOW-02, GL-FLOW-03 |
| 3 | Never override an included or extended job's array key (`script`, `rules`, `needs`, `tags`) and expect a merge. A job's `id_tokens:` or `cache:` replaces `default:` completely, so list everything the job needs. | GL-FLOW-12, GL-SEC-02 |
| 4 | Mark every `needs:` entry whose target job `rules` can remove with `optional: true`, or give both jobs identical rules. | GL-FLOW-15 |
| 5 | Quote every `variables:` value that YAML 1.1 rewrites (`0755`, `1.10`, `yes`, `1:30`, `1_000`, `~`, dates), and every `script` item that contains `: `. | GL-FLOW-18 |
| 6 | Set `strategy: mirror` on every `trigger:` job. Write every child file as a pipeline of its own, with explicit `rules:` and no `merge_request_event`. | GL-FLOW-21, GL-FLOW-22 |
| 7 | A deploy-class job sets `interruptible: false` explicitly. It takes one `resource_group:` key per shared target, never per ref. Its rules name the default branch or tags. | GL-FLOW-26, GL-FLOW-28, GL-FLOW-29 |
| 8 | Write `retry` only as `{max: 1 or 2, when: [...]}`, with infrastructure reasons only. Never a bare `retry: N` (`retry: 0` is fine), `always`, or a timeout reason. | GL-FLOW-32 |
| 9 | A tag release pipeline runs an `ancestry` job before `release:`. The job sets `GIT_DEPTH: "0"`, fetches the default branch explicitly, and runs `git merge-base --is-ancestor`. A pipeline that creates the tag itself from a default-branch commit needs no such job, unless tags can also be pushed by hand. | GL-FLOW-50 |
| 10 | Declare `type:` on every input that is not a string. Give every pipeline-level input a `default`. | GL-INPUT-01, GL-INPUT-02 |
| 11 | Never treat `posix_escape` as an injection control. Constrain every input that reaches a script and that a run-time source can set (a pipeline-level input, `trigger:inputs`) with `options` or an anchored `regex`; a component input the consumer writes in their own YAML is SHOULD. | GL-INPUT-04 |
| 12 | Pin every component you do not maintain to a full 40-hex SHA with a `# x.y.z` comment. Never use `@~latest`, a partial version, a branch, or no `@`. | GL-CAT-10, GL-CAT-11 |
| 13 | Never use `include:remote`. Every `include:project` carries a `ref:` that is a 40-hex SHA or `refs/tags/<tag>`. | GL-CAT-12, GL-CAT-13 |
| 14 | Get cloud and Vault credentials from `id_tokens:` with the `aud` the relying party accepts. Never use `CI_JOB_JWT*`. A trust policy pins `project_id` and `ref_protected` (inside an exact `sub` where the cloud has no condition key for them, GL-SEC-03), never a path-only `sub`. | GL-SEC-01, GL-SEC-03 |
| 15 | In a project pipeline, a credential job has rules that exclude MR pipelines and require a protected ref, plus `cache: []`. A login that only pushes a SHA- or IID-keyed image to the project's own registry is SHOULD. | GL-SEC-05 |
| 16 | Never send a secret to the log, raw or transformed (base64, `rev`, `set -x`). Never pass a masked value to a multi-project pipeline. | GL-SEC-09, GL-SEC-13 |
| 17 | Never use a `:latest`, untagged or bare-name image. Never pipe or substitute a download into a shell. | GL-SEC-18, GL-SEC-22 |

GitLab Functions is an Experiment as of 2026-12 [GL-F37]. Rows 18 to 22 apply only where `run:` or `func.yml` already exist, or where the user asked for Functions.

| # | Rule | ID |
|---|---|---|
| 18 | Write `run:` and `func:` only when the user asked for GitLab Functions, or consented after hearing "Experiment". Otherwise write `script:`. | GL-FUNC-01 |
| 19 | Use only the current names: `func:`, `func.yml`, `${{ func_dir }}`, `${{ vars.X }}`, `builtin://function/...`. Never write the `action:` step. | GL-FUNC-02, GL-FUNC-03 |
| 20 | Keep job-level `script`, `before_script` and `after_script` out of a `run:` job. Never expect a `default:` or top-level script to run in one. | GL-FUNC-04 |
| 21 | Never put a `${{ }}` that carries inputs, vars or step outputs into a script body or a `sh -c` command. Map it through `env:`. | GL-FUNC-05 |
| 22 | Reference a function by OCI, with an explicit registry host, pinned to a digest (third party) or an exact `MAJOR.MINOR.PATCH` (same org). Never use `:latest`, a partial tag or Git. | GL-FUNC-08 |

## Where the Depth Is

Read the file for the work you are about to do, not for the topic it is filed under. One level deep: depth files do not point at each other. Depth files, checks scripts and templates ship in the `gitlab-ci-quality-reference` skill this rule requires; load it, or read `.claude/skills/gitlab-ci-quality-reference/<file>` (`${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/` when installed globally).

| Doing… | Read |
|---|---|
| Writing `rules:`, `workflow:rules`, `changes`, manual jobs or MR versus branch pipelines; proving which jobs run; making a pipeline gate merges (GL-FLOW-01..11, 19, 20, 65) | [gitlab-ci-quality-reference/rules-and-workflow.md](../skills/gitlab-ci-quality-reference/rules-and-workflow.md) |
| Using `include`, `extends`, `!reference`, anchors, `default:` or `variables:`; a dynamic child pipeline; a generated pipeline file; moving commands into a task runner (GL-FLOW-12..14, 17, 18, 35, 51..54) | [gitlab-ci-quality-reference/includes-and-reuse.md](../skills/gitlab-ci-quality-reference/includes-and-reuse.md) |
| Writing `needs`, `trigger:` jobs, deploy jobs, `interruptible`, `resource_group`, `timeout`, `retry`; a tag release pipeline; a `parallel:matrix` job as a `needs` target (GL-FLOW-15, 16, 21..34, 50, 60, 62..64, 66, 67) | [gitlab-ci-quality-reference/run-control.md](../skills/gitlab-ci-quality-reference/run-control.md) |
| Writing a `spec:inputs` header or interpolating `$[[ inputs.* ]]` (GL-INPUT-01..11) | [gitlab-ci-quality-reference/inputs.md](../skills/gitlab-ci-quality-reference/inputs.md) |
| Writing a component's `templates/` file, its jobs, image and rules inputs, or deciding a breaking change (GL-COMP-01..12) | [gitlab-ci-quality-reference/components.md](../skills/gitlab-ci-quality-reference/components.md) |
| Self-testing, releasing or tagging a component project (GL-CAT-01, 02, 04..09, 17) | [gitlab-ci-quality-reference/catalog-release.md](../skills/gitlab-ci-quality-reference/catalog-release.md) |
| Including a component or another project's file; pinning, mirroring or updating includes; `include:template` (GL-CAT-10..16, 18) | [gitlab-ci-quality-reference/consuming-components.md](../skills/gitlab-ci-quality-reference/consuming-components.md) |
| Using `CI_JOB_TOKEN`, `id_tokens`, OIDC trust, secrets, variables, forks, environments; project-identity guards; Duo agent config; project settings (GL-SEC-01..14, 23..26, 28..30, 32, 50..53) | [gitlab-ci-quality-reference/tokens-and-secrets.md](../skills/gitlab-ci-quality-reference/tokens-and-secrets.md) |
| Choosing images, runners and tags; downloading tools; writing cache keys; a Docker-in-Docker daemon (GL-SEC-15..22, 27, 31, 33) | [gitlab-ci-quality-reference/supply-chain.md](../skills/gitlab-ci-quality-reference/supply-chain.md) |
| Writing or calling a GitLab Function, a `run:` job or `func.yml` (GL-FUNC) | [gitlab-ci-quality-reference/functions.md](../skills/gitlab-ci-quality-reference/functions.md) |
| Setting up the lint gate, running gitlab-ci-local or CI Lint, using glab in scripts (GL-GATE, GL-FLOW-61) | [gitlab-ci-quality-reference/lint-and-local.md](../skills/gitlab-ci-quality-reference/lint-and-local.md) |
| Needing a version, date, limit or tier (GL-F) | [gitlab-ci-quality-reference/references/facts.md](../skills/gitlab-ci-quality-reference/references/facts.md) |

Running a check script or copying a template: the `checks/` and `templates/` tables in [gitlab-ci-quality-reference/SKILL.md](../skills/gitlab-ci-quality-reference/SKILL.md) name each one and the rows it serves. GL-SEC-07, GL-SEC-10, GL-SEC-11, GL-SEC-14, GL-SEC-21, GL-SEC-23, GL-SEC-25 and GL-FLOW-20 are project, group or runner settings, not file content: they live in their depth files, and `ci-review` reads them through the API. Editing a file that a `.gitlab-ci.yml` includes from outside `.gitlab/ci/`? This rule applies; load it by hand.

## Severity

MUST = Block: fix before it lands. SHOULD = Warn: fix, or state why not in the commit body. CONSIDER = Suggest: never blocks, never re-raised after a decline.

**settings** marks a row checked through the API, not in files; a review without a token lists it under `did not run:`. **Experiment** marks the GL-FUNC rows. A claim marked **UNVERIFIED (date)** never carries a MUST. Facts are cited as `[GL-Fnn]` and resolve in `references/facts.md`; every version, date, limit or tier in this set carries "as of 2026-12" or a fact ID.

## Siblings

- **`shell-quality`**: shell inside `script:`. SH-CI-28, SH-CI-29 and SH-CI-33 govern GitLab script blocks. Inside a `run:` step, GL-FUNC-05 and GL-FUNC-06 apply instead.
- **`telemetry-quality`**: trace context and run identity in a pipeline; it also loads on `.gitlab-ci.yml`.
- **`github-actions-quality`**: the same concerns on GitHub Actions.
- **The skills `ci-review`, `ci-diagnose`, `gitlab-component-author` and `gitlab-function-author`**, and the bundle **`ci-essentials`**: review, run diagnosis, component authoring and Functions authoring over these IDs. They cite the IDs and never restate them.
