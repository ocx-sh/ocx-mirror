---
title: GitLab Includes, Merging, YAML Scalars, Generated Pipelines and the Task Runner Seam
summary: The GL-FLOW rows for array override in include and extends, cross-file anchors, null and empty variables, include-time variables, YAML 1.1 scalar rewrites, dynamic child pipelines and keeping CI files thin over a task runner
---

# GitLab Includes, Merging, YAML Scalars, Generated Pipelines and the Task Runner Seam

Owns how GitLab combines configuration (`include`, `extends`, `!reference`, anchors, `default:`, `variables:`), which YAML scalars GitLab rewrites, when a pipeline is generated at run time, and what belongs in a CI file as against a task runner. Job selection is GL-FLOW-01 to 11. `needs`, child pipeline strategy and deploy safety are GL-FLOW-15, 16 and 21 to 33. Pinning and trusting an include is GL-CAT-10 to 16. Shell quoting inside a script is SH-CI-28, 29 and 33.

Contents: [Dates and Versions](#dates-and-versions) · [Merging and Reuse](#merging-and-reuse) ·
[YAML Scalars](#yaml-scalars) · [Generated Pipelines](#generated-pipelines) ·
[Thin Pipeline](#thin-pipeline) · [Wrong and Right](#wrong-and-right) ·
[What Agents Get Wrong Here](#what-agents-get-wrong-here)

Blocks run from the repository root. `CHECKS` is set as in the rule's Gate section (`CHECKS=.claude/skills/gitlab-ci-quality-reference/checks`). An empty file list reads as a pass, so run the canary first. `gl_files.sh` adds every `include: local:` file and reads `.gitlab/ci/` in any letter case; a file included through a variable is read by hand.

```sh
# canary: any output means the pipeline file list is empty
sh "$CHECKS"/gl_files.sh all | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
```

## Dates and Versions

Read and measured 2026-12-11 on GitLab CE 19.6.3 with Runner 19.6.x, docker executor, Linux amd64 [GL-F48]. gitlab.com ran 19.7 and was not measured. Re-check a row when GitLab ships a minor release, or after 3 months.

| Fact | Where |
|---|---|
| Include limits: 150 per pipeline with duplicates counted, 30 s to resolve | [GL-F16] |
| `include:integrity` is `remote` only, from 17.9 (the trust rule is GL-CAT) | [GL-F14] |
| `include:cache` is GA in 19.0; 1 hour by default, 1 day at most | [GL-F15] |
| Job limits: `needs` 50 per job, `extends` depth 11, YAML 2 MB and depth 100 | [GL-F50] |
| Child pipelines nest two levels; 1000 downstream pipelines per hierarchy | [GL-F20] |
| gitlab-ci-local 4.78.0 and the checks it cannot run (`run:`, `workflow:rules` suppression, `resource_group`, `timeout`) | [GL-F43] |

Local facts, not in the registry. Read 2026-12-11.

| Fact | Value (as of 2026-12) | Source |
|---|---|---|
| `null` to unset `variables:` | The vendor schema and gitlab-ci-local reject it. Issue 440468 is open, backlog | [issue](https://gitlab.com/gitlab-org/gitlab/-/issues/440468) |
| `!reference` nesting | 10 levels in `script`, `before_script` and `after_script`. `extends` depth 3 is advised | [YAML optimization](https://docs.gitlab.com/ci/yaml/yaml_optimization/) |
| `parallel:matrix` | 200 permutations; job name 255 characters | [YAML reference](https://docs.gitlab.com/ci/yaml/) |
| `$[[ matrix.X ]]` | Introduced 18.6, only in `needs:parallel:matrix` | [matrix expressions](https://docs.gitlab.com/ci/yaml/matrix_expressions/) |
| Dynamic child pipeline | No CI/CD variables in its `include:` section. Nesting stops at two levels | [downstream pipelines](https://docs.gitlab.com/ci/pipelines/downstream_pipelines/) |
| Task runner CI output | Task 3.53.1 prints `::error` only when `GITHUB_ACTIONS=true` | [Task output](https://taskfile.dev/docs/guide/output) |
| gitlab-ci-local 4.78.0 | Renders YAML 1.1 values as written, sets `GITLAB_CI=false` where a runner sets `true`, and mints no `id_tokens` value (measured 2026-12-11) | [project](https://github.com/firecow/gitlab-ci-local) |

GL-FLOW-15 and GL-FLOW-16 sit with the `needs` rows. GL-FLOW-34 is in the run-control file. GL-FLOW-36 to 49 and GL-FLOW-55 to 59 are not assigned. No ID of this file is retired. The twin rows GHA-FLOW-57, 58 and 59 carry the same text for GitHub Actions.

## Merging and Reuse

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-12 | Never override an included or extended job's array key (`script`, `before_script`, `after_script`, `rules`, `tags`, `needs`) and expect it to append. To reuse an array, expose it on a hidden job and write `script: [!reference [.name-script, script], ...]`. A job cannot `!reference` its own key. | Hashes deep-merge, but "you cannot add or modify individual items in an array". The last file wins, and the main file merges last. In the experiment, an override lost both base script lines and the `main` rule. | Render the merged configuration with the pipeline editor's "Full configuration" view, CI Lint with `include_merged_yaml=true`, or `gitlab-ci-local --preview`. The preview is faithful for merge order. Read the merged arrays of every overridden job. | MUST |
| GL-FLOW-13 | Never alias a YAML anchor that another file defines. Share configuration across files with `extends` (hashes) or `!reference` (arrays). | Anchors "are only valid in the file they were defined in". The result is a parse error: `unidentified alias`. | Reading heuristic, see block GL-FLOW-13. The first command lists alias uses and anchor definitions. Each alias needs an anchor of the same name in the same file. A file with an alias, anchor or merge key makes `gl_lint.py vars` print `did not run: FILE: anchor or alias`, so read that file. The vendor schema check is not used here: it fails on `!reference` and on component templates. | MUST |
| GL-FLOW-14 | Never write `variables: {}` (or `[]`) to drop inherited keys. Prefer a hidden job that does not carry the key. Where `null` is used, add a comment that names issue 440468, and allow that key in schema checks. | `{}` keeps inherited variables. `null` unsets them, but the vendor schema and gitlab-ci-local reject it, and issue 440468 was open when re-checked 2026-12-11. | See block GL-FLOW-14. For `variables`, each hit is a finding unless the job has no `extends`. | MUST |
| GL-FLOW-17 | Use only include-time variables in `include:` values: project, group and instance variables, `CI_PROJECT_*`, `CI_COMMIT_REF_NAME`, `CI_PIPELINE_SOURCE`, `CI_PIPELINE_TRIGGERED`, trigger, schedule and manual-run variables, and, for `include:component`, `CI_SERVER_FQDN` and `CI_COMMIT_SHA`. Inside a component template, `$[[ inputs.* ]]` is also fine. Never use file-level or job `variables:`. | "Includes are evaluated before jobs", so the value is empty. The component docs use `$CI_SERVER_FQDN` and `$CI_COMMIT_SHA` in `include:component`. Measured on CE 19.6.3: `trigger:include:component: $CI_SERVER_FQDN/<path>/<name>@$CI_COMMIT_SHA` resolved, directly and through a child file. | See block GL-FLOW-17. The check scans top-level `include:` blocks and drops the allowed variables and inputs. Read each remaining hit. | SHOULD |

```sh
# GL-FLOW-13: alias uses and anchor definitions, as YAML writes them (after `: `, `- ` or a flow bracket, or at the line start; a shell `*h)` and a URL `&page=` do not match); every alias needs an anchor of the same name in the same file
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '(^|:[[:space:]]+|-[[:space:]]+|[[,][[:space:]]*)[*&][A-Za-z_][A-Za-z0-9_-]*([[:space:]]|,|]|$)' --
# GL-FLOW-13: files the stdlib reader cannot read because of an alias, anchor or merge key
sh "$CHECKS"/gl_files.sh all | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py vars
# GL-FLOW-14: empty maps and lists that were meant to unset a key; each variables hit is a finding when the job has an extends (`needs: []` is the valid way to start a job at once and is not listed)
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+(variables|tags|rules):[[:space:]]*(\{\}|\[\])[[:space:]]*$' --
# GL-FLOW-17: include values that hold a variable outside the allowed set; read each remaining hit
sh "$CHECKS"/gl_files.sh all | xargs -0 -r awk -f "$CHECKS"/include_vars.awk
```

## YAML Scalars

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-18 | Quote every `variables:` value that YAML 1.1 reads differently from how it is written: leading zeros (`0755`), dotted numbers (`1.10`), `yes`, `no`, `on`, `off`, the `0x`, underscore (`1_000`) and sexagesimal (`1:30`) forms, dates (`2026-12-11`) and `~`. Wrap any `script` item that contains `: ` in quotes as a whole command, or write it as a `\|` block. Quoting the remaining values (plain integers such as `0`, and `true` and `false`) is a SHOULD. | GitLab parses YAML 1.1, so `012345` becomes 5349 and `1.10` becomes 1.1. Measured on CE 19.6.3: CI Lint answered `valid: true` while `merged_yaml` showed `MODE: 493`, `PY: 3.1`, `T: 5400`, `N: 1000` and `H: 31`. `~` became nil, and an unquoted date was rejected. gitlab-ci-local renders `12345`, so its preview hides the bug. `- echo Result: ok` is a mapping, not a command. The MUST covers lossy forms only: good projects leave `GIT_DEPTH: 0` and `FLAG: true` unquoted, and those read back as written. | See block GL-FLOW-18. It exits 0, and prints each lossy `variables` value and each mapping-shaped `script` item. The server twin is `merged_yaml` from a CI Lint call, which the gate runs. | MUST |

```sh
# GL-FLOW-18: lossy variables values and mapping-shaped script items; prints nothing when clean
sh "$CHECKS"/gl_files.sh all | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py vars
```

## Generated Pipelines

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-35 | Before editing a pipeline file, read its first five lines. If they carry a generator marker (`generated`, `DO NOT EDIT`), edit the source the header names and re-render. Never hand-edit the output. Twin of GHA-FLOW-56. | A hand fix is reverted at the next render, and one template line fixes or breaks every consumer. | See block GL-FLOW-35: lists each pipeline file whose first five lines hold a marker. For each listed file the same change also changes its source. Procedure check for `ci-review`. | SHOULD |
| GL-FLOW-51 | Use a dynamic child pipeline (`trigger: include: - artifact:`) only when the job set cannot be written down before the pipeline runs: discovered packages, changed-path discovery, configuration from an external registry. Otherwise use `parallel:matrix`, `rules` or `spec:inputs` with a static `include`. When you do generate, give the generator script a golden-render test over every input shape in its own repository, pin its version, and keep CI/CD variables out of the child config's `include:` section. Never feed `trigger:include:` a file restored from `cache:` or a path another pipeline could have written: a cache hit under a shared key runs that pipeline's definition (GL-SEC-15, 17). | A dynamic child hides its jobs from static lint and from the pipeline editor. "You cannot use CI/CD variables in an `include` section in a dynamic child pipeline's configuration". Nesting stops at two child levels. Linting the generated artifact before `trigger` is CONSIDER until measured: CI Lint of an artifact was not measured. | See block GL-FLOW-51: it lists dynamic children. For each, ask whether `rules`, `parallel:matrix` or `spec:inputs` could express it. | SHOULD |

```sh
# GL-FLOW-35: pipeline files whose first five lines carry a generator marker (read the header for the source)
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r awk 'FNR <= 5 && tolower($0) ~ /generated|do not edit/ { print FILENAME ":" FNR ": " $0 }'
# GL-FLOW-51: dynamic children (a trigger include of an artifact); the singular key, not artifacts:
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]*-?[[:space:]]*artifact:[[:space:]]' --
```

## Thin Pipeline

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-52 | Put every command a developer must run locally (lint, test, build, package, generate, report production) in the task runner. A CI job calls it as `task NAME`, with at most one `variables:` block, and a script body longer than 5 lines moves into a task. Keep in the CI file what only the platform provides: `rules:`, `id_tokens`, secret mapping, cache keys and restore, `artifacts:reports`, `services`, matrix fan-out, `resource_group`, environments, timeouts and runner selection. Twin of GHA-FLOW-57. | One task layer serves both platforms and the developer shell. The boundary rests on runner documentation and argument, not on a measured failure, so it ships as CONSIDER. | Reading heuristic, see block GL-FLOW-52. The block prints each `script:` body of more than 5 lines (a body with a block scalar counts every line). | CONSIDER |
| GL-FLOW-53 | A task runs with no CI variables and no credentials. Secrets enter as environment variables that the CI job maps, and the task skips or degrades when they are absent. A task reads a platform variable only with a local default (`${CI_PROJECT_DIR:-.}`), never branches its logic on `GITLAB_CI` or `GITHUB_ACTIONS`, and never mints a token, uploads an artifact or calls a platform API. Service endpoints come from the environment, not from hard-coded service names. A task shared with GitLab never echoes `::` workflow commands by hand. It uses Task's own `output: group` markers, and writes `$GITHUB_STEP_SUMMARY` only when the variable is set. Twin of GHA-FLOW-58. | Fork-triggered runs receive no secrets, and GitLab protected variables reach only protected refs. `::warning` lines print literally on GitLab, which has no step summary (measured under gitlab-ci-local). Task 3.53.1 adds `::error` itself only when `GITHUB_ACTIONS=true`. gitlab-ci-local sets `GITLAB_CI=false` where a runner sets `true`, so branching on it gives a different run locally. | See block GL-FLOW-53. It prints nothing. Read any hit: a `${VAR:-default}` read is allowed and is not matched. | SHOULD |
| GL-FLOW-54 | Never count on Task's `sources` and `generates` up-to-date skip in CI unless the CI file restores `.task/` and the `generates` paths through `cache:`. Twin of GHA-FLOW-59. | The fingerprint lives in `.task/` inside the workspace. A fresh runner has none, so the task always runs (measured: "up to date" on the second local run, then a rebuild after `rm -rf .task`). The cache key belongs to the CI file (GL-SEC-16, GL-SEC-17). | See block GL-FLOW-54. When the first command lists a file, the second must be non-empty, or no CI job or review claim relies on the skip. | SHOULD |

```sh
# GL-FLOW-52: script bodies longer than 5 lines (blank and comment lines are not counted); prints FILE:LINE: key: N lines
sh "$CHECKS"/gl_files.sh all | xargs -0 -r awk 'function end() { if (k != "" && c > 5) print kf ":" kl ": " k " " c " lines"; k = "" } FNR == 1 { end() } { i = match($0, /[^ ]/) } k != "" && $0 ~ /[^ ]/ && i <= ki { end() } /^[[:space:]]*(-[[:space:]]+)?(before_|after_)?script:[[:space:]]*(#.*)?$/ { end(); k = $0; sub(/^[[:space:]]*(-[[:space:]]+)?/, "", k); sub(/:.*$/, "", k); ki = match($0, /[^ -]/); kf = FILENAME; kl = FNR; c = 0; next } k != "" && $0 !~ /^[[:space:]]*(#|$)/ { c++ } END { end() }'
# GL-FLOW-54: task files that declare sources or generates
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/[Tt]askfile*.y*ml' ':(glob)**/*.taskfile.y*ml' ':(glob)**/taskfiles/**' | xargs -0 -r grep -l -E -e '^[[:space:]]+(sources|generates):' --
# GL-FLOW-54: pipeline files that cache .task; must be non-empty when the list above is
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '(^|[[:space:]/-])\.task(/|[[:space:]]|$)' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-FLOW-53: platform reads, credentials and hand-echoed workflow commands in task files; prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/[Tt]askfile*.y*ml' ':(glob)**/*.taskfile.y*ml' ':(glob)**/taskfiles/**' ':(glob)**/[Jj]ustfile' ':(glob)**/.mise.toml' ':(glob)**/mise.toml' | xargs -0 -r grep -n -H -E -e 'secrets\.|ACTIONS_ID_TOKEN|id_tokens|upload-artifact|gh api|glab |echo[^#]*::(error|warning|notice|group)|(GITHUB_ACTIONS|GITLAB_CI)[^:-]|\$(GITHUB|RUNNER|CI_PROJECT)_[A-Z_]+([^:A-Z_-]|$)|\$\{(GITHUB|RUNNER|CI_PROJECT)_[A-Z_]+\}' --
```

## Wrong and Right

```yaml
# GL-FLOW-12: wrong, the override replaces the base script, it does not append
.build-script:
  script:
    - make build
build:
  extends: .build-script
  script:
    - make extra
# GL-FLOW-12: right, reuse the array from the hidden job
build:
  script:
    - !reference [.build-script, script]
    - make extra
```

```yaml
# GL-FLOW-13: wrong, base.yml defines &defaults and jobs.yml aliases it
# jobs.yml
test:
  <<: *defaults
# GL-FLOW-13: right, a hidden job in base.yml and extends in jobs.yml
# jobs.yml
test:
  extends: .defaults
```

```yaml
# GL-FLOW-14: wrong, {} keeps the inherited variables
job:
  extends: .base
  variables: {}
# GL-FLOW-14: right, a hidden job that never had the key
.base-no-vars:
  script: [make]
job:
  extends: .base-no-vars
```

```yaml
# GL-FLOW-17: wrong, a file-level variable is empty at include time
variables:
  SHARED_PROJECT: group/ci-shared
include:
  - project: $SHARED_PROJECT
    file: build.yml
# GL-FLOW-17: right, an include-time variable
include:
  - project: $CI_PROJECT_ROOT_NAMESPACE/ci-shared
    ref: refs/tags/v1.2.3
    file: build.yml
```

```yaml
# GL-FLOW-18: wrong, YAML 1.1 rewrites the value, and the script item is a mapping
variables:
  MODE: 0755
build:
  script:
    - echo Result: ok
# GL-FLOW-18: right
variables:
  MODE: "0755"
build:
  script:
    - 'echo Result: ok'
```

## What Agents Get Wrong Here

1. **Assuming composition appends or inherits.** It expects a consumer `script:` or an `extends` child to add to the template's array, writes `variables: {}` to reset a job, and copies a parent's anchor or `workflow:rules` into another file. Check: render the merged configuration and grep it for the template's command (GL-FLOW-12); the GL-FLOW-13 and GL-FLOW-14 blocks.
2. **Plausible but wrong literals.** Unquoted `0755`, `1.10` or `2026-12-11`, and `- echo Result: ok`. The server answers `valid: true` and gitlab-ci-local renders the value as written. Check: the GL-FLOW-18 block, then `merged_yaml` from a CI Lint call.
3. **A default that looks complete.** It declares Task `sources` and `generates` and expects CI to skip work, leaves clone depth at 20, or uses a variable in an `include:` value. Check: the GL-FLOW-54 and GL-FLOW-17 blocks.
4. **Portability by detection.** It branches a task on `GITLAB_CI` or `GITHUB_ACTIONS`, puts a secret mapping in a Taskfile, or echoes `::error::` in a task that GitLab also runs. Check: the GL-FLOW-53 block, and one task run with no CI variables set.
5. **A generated pipeline taken as linted.** It calls a dynamic child linted because its parent passed. Check: the GL-FLOW-51 block, then read the generator's golden test.
