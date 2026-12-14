---
title: Lint Gate and Local Runs for GitLab CI
summary: The GL-GATE rows and GL-FLOW-61, covering the offline layer of yamllint, check-jsonschema and gitlab-ci-local, the token-gated CI Lint server layer, exit-code and SKIP reporting, merged-YAML checks, what a local or lint result may claim, and waiting on a pipeline with a blocking manual job
---

# Lint Gate and Local Runs for GitLab CI

Owns the lint gate for GitLab pipelines and components: which tools run offline, how the server layer is called and with which token, how a skipped layer is reported, and what a local or lint result may claim. The defects the gate misses belong to other rows (GL-INPUT, GL-COMP, GL-CAT, GL-FLOW, GL-SEC, GL-FUNC). This file only names and routes them. GL-GATE-13 to GL-GATE-17 own only detection and the gate's credential. GL-FLOW-61 sits here because it governs scripts that wait on a pipeline, not pipeline YAML.

Contents: [Dates and Versions](#dates-and-versions) · [Source Lists](#source-lists) ·
[Offline Layer](#offline-layer) · [Server Layer](#server-layer) ·
[Merged Views and Claims](#merged-views-and-claims) · [Waiting on a Pipeline](#waiting-on-a-pipeline) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Every server verdict below was measured on a live GitLab CE 19.6.3 with Runner 19.6.2 (Docker executor, Linux amd64) on 2026-12-11, over 45 planted defect classes and their clean twins. gitlab.com 19.7 was not measured [GL-F48]. Dated values live in [references/facts.md](references/facts.md) and carry their fact ID. Re-check a row when yamllint, check-jsonschema, gitlab-ci-local or glab ships a release, or after 30 days.

| Fact | Value (as of 2026-12) | Fact ID | Rows |
|---|---|---|---|
| yamllint, check-jsonschema, gitlab-ci-local | 1.38.0, 0.40.0 (vendored GitLab schema refreshed 2026-11-27), 4.78.0 | GL-F42, GL-F51, GL-F43 | 02 |
| gitlab-ci-local limits | no `run:`, no `workflow:rules` suppression, no `resource_group`, no `timeout`; no array-index or function interpolation | GL-F43 | 06, 07, 11 |
| `glab ci lint` | glab 1.138.0 always POSTs (needs the `api` scope); exit 0 valid, exit 1 everything else | GL-F44 | 14 |
| Lint API authentication | `ci_lint_api_require_authentication` introduced in 19.6; `false` on a fresh CE 19.6.3; gitlab.com value not measured | GL-F45 | 13 |
| Array-index and function interpolation | array index GA 18.11; `default()` GA 19.7 | GL-F03 | 07 |
| Checkov, KICS | Checkov 3.4.14 `CKV_GITLABCI_3` always passes; KICS GitHub Action compromised 2026-03-23, Docker tags overwritten 2026-04-22 | GL-F46, GL-F47 | 08 |
| GitLab Functions | Experiment | GL-F37 | 06 |

Cells in this file were run on a planted file and its clean twin on 2026-12-11 under GNU grep 3.11, gawk and busybox. Cells that need a server, a token or a built tool are marked "not run offline". The server layer script is `checks/server_lint.sh` and its static checks are `checks/gl_lint.py`. Numbering gaps: GL-FLOW-34 sits in the run-control file and GL-FLOW-35 in the includes file; the numbers from 36 to 49 and from 55 to 59 are not assigned. GL-FLOW-60 sits in the run-control file.

## Source Lists

A grep over an empty list prints nothing, which reads as a pass. Run the canary first. Run from the repository root. `CHECKS` is the checks directory of this skill, `.claude/skills/gitlab-ci-quality-reference/checks` in a project install and `skills/gitlab-ci-quality-reference/checks` in a checkout. `GATE_LOG` is the saved gate log and `LINT_JSON` is a saved static CI Lint response.

```sh
# canary: any output means a list is empty
git ls-files --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
git ls-files --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' | awk 'END { if (NR == 0) print "canary: no gate files listed" }'
```

The pipeline files are `.gitlab-ci.yml`, `.gitlab-ci.yaml` and everything under `.gitlab/ci/`. The gate files are the pipeline files plus `*.sh`, `*askfile*.y*ml` and `Makefile`, where the gate may be written. A hit in a comment or a Markdown line is not a finding: read each hit.

## Offline Layer

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-GATE-01 | On every merge request that touches CI YAML, run the offline layer and fail on exit 1. The layer has three tools: `yamllint -s` with exactly `key-duplicates`, both octal forbids and `truthy` (`check-keys: false`); `check-jsonschema --builtin-schema vendor.gitlab-ci --data-transform gitlab-ci --regex-variant nonunicode` on single-document pipeline files; and `gitlab-ci-local --preview`. | Together the three caught 24 of 45 planted defects in about 2 s with 0 hard false positives on the clean twins. yamllint is needed because gitlab-ci-local parses YAML 1.2 and only warns on duplicate keys, and the schema misses YAML 1.1 octal and `yes` (as of 2026-12, [GL-F43], [GL-F51]). | See block GL-GATE-01: one command per tool. Each prints the files that name the tool, and an empty result means the tool is missing from the gate. | MUST |
| GL-GATE-02 | Pin yamllint, check-jsonschema and gitlab-ci-local to exact versions. As of 2026-12 these are 1.38.0, 0.40.0 and 4.78.0 [GL-F42, GL-F51, GL-F43]. Raise a pin only after re-running a planted corpus with clean twins. | check-jsonschema re-vendors the GitLab schema every 1 to 2 months. gitlab-ci-local changed its verdicts in 4.75.0 (rejects a non-string `rules:if`) and 4.77.0 (RE2 regex). | See block GL-GATE-02: prints an install line that names a tool with no `==` or `@` after it. It prints nothing when pinned. One pinned tool cannot hide an unpinned one on the same line. | MUST |
| GL-GATE-03 | Never run check-jsonschema on a component template body, or on any file that starts with a `spec:` header followed by `---`. Validate components with gitlab-ci-local through a consumer pipeline that includes them (GL-CAT-01). | 17 of 33 template files from public component projects fail the schema only because `$[[ inputs.x ]]` stands where a boolean, array or enum is expected. A two-document file aborts with `expected a single document in the stream`. The null `spec:` fix for an empty input section is itself flagged. It also rejects `environment: {action: stop}` when `name:` arrives through `extends` (`is not of type 'string'`, reproduced with 0.40.0, 2026-12-11), so `gl_files.sh schema` skips a file with an `environment:` mapping that has `action:` and no `name:`. The schema also rejects a valid `rules: !reference [.x, rules]`, `if: !reference [.x, if]`, a `variables:` value, an `image:` value and a `matrix` value written as `!reference` (measured with check-jsonschema 0.40.0, 2026-12-11; a `- !reference [...]` list item passes), so those files are skipped, not graded. | See block GL-GATE-03: the first command lists files with a `---` line and the second lists the check-jsonschema calls. The file list of the second must hold only pipeline files, and each file of the first either prints a `SKIP` line or is absent from that list (reading heuristic). Gate step 2 reads its list from `gl_files.sh schema`, which prints `SKIP check-jsonschema FILE: reason` for a file with a `---` line and for a file that writes `!reference` as a mapping value (`rules:`, `if:`, `changes:`, a `variables:` value, `image:` or a `matrix` value: measured on one project, 10 schema errors on a pipeline gitlab-ci-local accepts, 2026-12-11), and for an `environment:` mapping with `action:` and no `name:`. | MUST |
| GL-GATE-04 | Run `timeout -s KILL 30 gitlab-ci-local --validate-dependency-chain </dev/null` as its own invocation. Never combine it with `--list`. | Combined with `--list` it silently passes a `needs` on a job that `rules` removed. On a `needs` cycle it never returns (killed after 15 s, exit 137). On the server only the dry run catches the removed-job case and static lint answers `valid:true`, so this invocation is the only offline detector for GL-FLOW-15. gitlab-ci-local 4.78.0 also fails valid files: a `parallel:matrix` job addressed by its expanded name (`job: [value]`, GL-FLOW-34), a job with an empty `variables:` whose values come from `rules:variables`, a `tags: []` that an included component sets (`must not have fewer than 1 items`), a `before_script: null`, `after_script: null` or `services: null` unset (`property type must be string` or `array`, GL-COMP-07), and an input `default: null` on a `type: number` input (GL-INPUT-11); all reproduced 2026-12-11. A project whose CI config path is not the root file (`.gitlab/.gitlab-ci.yml`) is run through `--file`; with none listed the step prints `did not run`. A merged-preview finding on a job that a component or template supplies names no origin: attribute it to that pin (GL-CAT-10, GL-CAT-14), not to the project's file. `local_gate.sh` prints `did not run:` for those and for a remote include it cannot fetch (offline, or a self-test pinned to a short SHA that the tool cannot clone); prove them with the CI Lint dry run (GL-GATE-09). The tool needs the network for remote includes and leaves a `.gitlab-ci-local/` directory, which `local_gate.sh` removes when it created it. `gitlab.com` rate-limits the include fetch: 9 of 10 back-to-back runs on five trees failed with `Request failed with status code 429` and the spacing of 15 seconds cleared them (2026-12-11), so `local_gate.sh` names it `did not run: ... rate-limited` and the fix is to wait 60 seconds and rerun the step once. Steps 3, 4 and the merged read each refetch every include. A silent success is not evidence, so the script prints `ok gitlab-ci-local MODE`. | See block GL-GATE-04: the first command prints a line that lacks `timeout -s KILL` or `</dev/null`, and the second prints a line that combines the flag with `--list`. Both print nothing when compliant. A command split over two lines needs a read. | MUST |
| GL-GATE-06 | In a pipeline with a `run:` job, skip gitlab-ci-local and print a `SKIP` line (`local_gate.sh` does both: it exits 3 after `SKIP gitlab-ci-local: run: job (GL-GATE-06)`). Review that job against the GL-FUNC rows. Never add `script:` to a `run:` job to satisfy `job must have script specified`. | gitlab-ci-local 4.78.0 fails every valid `run:` job, and the schema accepts the deprecated `step:` as readily as `func:`. Adding `script:` violates GL-FUNC-04. The server layer is the machine check for `run:` jobs: CE 19.6.3 rejects a job-level `script`, `before_script` or `after_script` next to `run:`, and accepts an inherited `default: before_script`, the deprecated `step:` key and a Git `func:` reference, all with an empty `warnings` array. Those three stay reading items (as of 2026-12, [GL-F43], [GL-F37]). | See block GL-GATE-06: lists pipeline files that hold a job-level `run:`. For each listed file the gate log has `SKIP gitlab-ci-local` and no job holds both `run:` and `script:` (reading heuristic). The indent keeps GitHub step `run:` keys out; a pipeline indented with 4 spaces needs `^    run:`. | MUST |
| GL-GATE-07 | Use `gitlab-ci-local --skip-input-validation` only in the guarded branch that runs after a printed `SKIP` for array-index or function interpolation [GL-F03]. | The flag removes the only local check of input type, `options` and `regex`, which caught 9 of the 13 component cases. | See block GL-GATE-07: every hit sits in that guarded branch (reading heuristic). | MUST |
| GL-GATE-08 | Never gate a GitLab pipeline on Checkov or KICS. A Checkov finding is advisory, and the reviewer checks it against GL-FLOW-03. Do not run KICS on GitLab CI files. | In Checkov 3.4.14, `CKV_GITLABCI_3` returns PASSED unconditionally, `CKV_GITLABCI_1` flags the documented `JOB-TOKEN` curl call, and the three checks together gave 1 real catch and 3 false positives. KICS has no GitLab queries. Its GitHub Action was compromised on 2026-03-23 and its Docker tags were overwritten on 2026-04-22 (as of 2026-12, [GL-F46], [GL-F47]). | See block GL-GATE-08: lists each Checkov or KICS mention. None may be a blocking job (reading heuristic). | MUST |
| GL-GATE-12 | Prepare every gitlab-ci-local run in four ways. Test `rules:` with an unnamed `--list` plus `--variable`, never by naming the job (`--ignore-predefined-vars` only silences the warning for an overridden predefined variable and changes no result). `git add` every fixture and template before the run. For a component self-test, set `origin` to the component's project path and include `@$CI_COMMIT_SHA`. Pass `--fetch-includes` when a remote include may have changed. | Naming a job runs it despite `when: never` (measured with a merge-request-only job). Untracked files are not synced into isolated jobs. The local component resolves only when the remote path matches. Remote includes are cached after the first fetch. | See block GL-GATE-12: the first command prints a rule test with `--variable` and no `--list`, and the second prints untracked template or include files. Both print nothing when compliant. Reading: `git remote get-url origin` ends in the component path. | MUST |

```sh
# GL-GATE-01: one command per tool. Each prints the files that name it. Empty output is a missing tool
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -l -E -e 'yamllint' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -l -E -e 'check-jsonschema' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -l -E -e 'gitlab-ci-local' --
# GL-GATE-02: an install line that names a tool with no == or @ after it. Prints nothing when pinned
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.yml' ':(glob)**/*.yaml' ':(glob)**/*.sh' \
  | xargs -0 -r grep -n -H -E -e '(pip3? install|pipx install|uv tool install|uvx|npm (i|install)|npx)[^|;]*(yamllint|check-jsonschema|gitlab-ci-local)([^=@[:alnum:]-]|$)' --
# GL-GATE-03: CI files that hold a document separator (reading heuristic: none may reach check-jsonschema; Helm charts and manifests are not listed)
sh "$CHECKS"/gl_files.sh all \
  | xargs -0 -r grep -l -E -e '^---[[:space:]]*$' --
# GL-GATE-03: the check-jsonschema calls (read the file list each one takes)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'check-jsonschema' --
# GL-GATE-04: a dependency-chain call without both guards, then one that adds --list. Each prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'validate-dependency-chain' -- \
  | grep -v -E -e 'timeout -s KILL.*</dev/null'
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'validate-dependency-chain.*--list' -e '--list.*validate-dependency-chain' --
# GL-GATE-06: pipeline files with a job-level run: key (reading heuristic: each needs a SKIP line and no script: beside run:)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' \
  | xargs -0 -r grep -l -E -e '^  run:' --
# GL-GATE-07: every use of the flag (reading heuristic: only inside the guarded branch)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -F -e '--skip-input-validation' --
# GL-GATE-08: Checkov and KICS mentions (reading heuristic: none is a blocking job)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' \
  | xargs -0 -r grep -n -H -i -E -e 'checkov' -e 'kics' --
# GL-GATE-12: a rule test with --variable and no --list, then untracked template or include files. Each prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'gitlab-ci-local.*--variable' -- \
  | grep -v -E -e '--list'
git status --porcelain | grep -E -e '^\?\? .*(templates|[.]gitlab)/'
```

## Server Layer

The server layer is two `GET /projects/:id/ci/lint` calls with `include_merged_yaml=true`. It catches 5 classes that the offline layer cannot see (an `only` mixed with `rules`, a `trigger` with `script`, an undeclared consumer input, `run:` with job-level `script`, a non-duration `expire_in`), and the dry run adds `needs` on a rule-removed job. Together the layers catch 29 of 45. 14 classes pass every layer and stay reading rules. `checks/server_lint.sh` is the shipped form.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-GATE-05 | Each script layer exits 0 when clean, 1 on failure, 2 when it did not run and 3 when clean but a layer was skipped; `xargs` maps a child's exit 1 to 125 into 123, so judge a step by its printed lines. Each skipped layer prints `SKIP <tool>: <reason>`. Without a lint token, the server layer prints `SKIP gitlab-ci-lint: no GL_LINT_TOKEN` and exits 3. The gate then also prints `NOT RUN (needs a GitLab token): <classes>`, naming the server-only classes. As of 2026-12 these are `only` with `rules`, `trigger` with `script`, an undeclared consumer input, `run:` with job-level `script`, a non-duration `expire_in`, and `needs` on a rule-removed job (dry run). A job may tolerate exit 3 only through `allow_failure: exit_codes: 3`, never through `allow_failure: true`. | 21 of 45 classes have no offline detector (17 silent, 4 skipped), and a silent skip weakens the gate invisibly. The server alone catches 5 classes, and only its dry run catches `needs` on a rule-removed job. | See block GL-GATE-05: the first command prints a `true` tolerance, which must not be a gate job. With no token the gate log holds exactly 1 `SKIP gitlab-ci-lint` and 1 `NOT RUN` line. Reading: every `skip=1` in the gate script follows an `echo "SKIP`. | MUST |
| GL-GATE-09 | When a lint token is provisioned, run the server layer as two `GET /projects/:id/ci/lint` calls, each with `include_merged_yaml=true`. Static: `content_ref` is the commit under test. Dry run: `dry_run=true`, `dry_run_ref` is the branch under test, `include_jobs=true`. Never omit `dry_run_ref`, which defaults to the default branch. Fail the job on `valid:false` or on any HTTP error (`curl --fail-with-body`). Prove merge-request and schedule selection with the GL-FLOW-19 context matrix, because a dry run simulates only a push to the given ref. Without a token the layer is GL-GATE-05's `SKIP`, exit 3. GL-GATE-13 owns the token, GL-GATE-14 limits glab, GL-GATE-15 covers which refs the dry run uses. | Measured on a live CE 19.6.3 [GL-F48], the static call caught 24 of 45 classes with 0 false positives and the dry run caught 25: it adds `needs` on a rule-removed job and costs 3 merge-request-only twins. 5 of the server's catches have no offline detector. In a component project `@$CI_COMMIT_SHA` resolves against the ref passed, and a POST without a ref resolves it against the default branch and reports "content not found". The docs say the simulation "runs as a Git `push` event on the default branch". This row was SHOULD while the layer was unmeasured and is MUST once measured end to end. gitlab.com 19.7 was not measured. | See block GL-GATE-09: each command prints the files that hold one leg, or that call `server_lint.sh`. Empty output means a missing leg where a token is provisioned. | MUST |
| GL-GATE-13 | Call the lint API with a project access token, role Developer, scope `read_api`, sent as a `PRIVATE-TOKEN` header on every call. Never `CI_JOB_TOKEN`, in any header or query form. Never an `api`-scope token in a lint job. Never count a 200 as a pass when the request carried no `PRIVATE-TOKEN`. Store the token as a masked CI/CD variable only where the gate runs on trusted pipelines. | Measured on CE 19.6.3 [GL-F45]: `read_api` with Developer reaches both GET legs. Reporter gets `valid:false` "Insufficient permissions to create a new pipeline" on the dry run. `read_repository` and Guest get 403. `api` is needed only for POST and glab, and it is write-capable. A real `CI_JOB_TOKEN` was ignored in every form: 404 on a private project, 401 with `ci_lint_api_require_authentication` on, 403 on POST. On a public project with the setting off, the job-token request got 200, and so did a request with no token at all. | See block GL-GATE-13: the first command prints a lint call that names a job token, and the second prints a `curl` lint call with no `PRIVATE-TOKEN` on its line (read a header set on another line). Both print nothing when compliant. The scope probe (not run offline: needs a token) must print `["read_api"]`. | MUST |
| GL-GATE-14 | Use `glab ci lint` only at a developer's desk, never in the gate job. Always pass `--dry-run --ref` with a branch. Read its message before treating exit 1 as a YAML defect. | glab 1.138.0 always POSTs, so it needs an `api` token, which GL-GATE-13 forbids in a lint job [GL-F44]. It exits 0 or 1 only: invalid YAML, 401, 403, 404, a missing file and an unreachable host all exit 1. It ignores `--ref` without `--dry-run` and still exits 0. Without `--dry-run --ref` it failed every `@$CI_COMMIT_SHA` component include (13 of 13, good twins included), because it resolves them on the default branch. `--include-jobs` prints no job list. | See block GL-GATE-14: the first command prints a `glab ci lint` call without `--dry-run`, and the second prints any `glab ci lint` in a pipeline file. Both print nothing when compliant. | MUST |
| GL-GATE-15 | Choose the dry-run refs by what the pipeline runs on. Add a second dry run with `dry_run_ref` set to a tag when any `rules` reads `$CI_COMMIT_TAG`. For a pipeline that runs only on merge requests by design, print the dry run's "The pipeline did not run" and "would have been empty" errors as `NOTE`, and rely on the static leg. Gate this exemption on a named variable, never on a blanket fallback to `true`. | A tag ref selects the tag pipeline: the `needs`-on-removed-job case flips from invalid on the branch to valid on the tag. The merge-request-only twins all tripped the empty-pipeline error. That error is a correct push simulation, not a defect. The exemption was not coded in the measured script, so this row is SHOULD. | See block GL-GATE-15: lists pipeline files that read `CI_COMMIT_TAG`. For each, the gate holds a second `dry_run_ref=` leg (reading heuristic), and the exemption is a named variable found by the second command. | SHOULD |
| GL-GATE-16 | On the static leg, fail when `merged_yaml` contains `$[[`. | CE 19.6.3 lints `default: $[[ component.version ]]` in a `spec:inputs` default as valid. The literal reaches the job (`echo $[[ component.version ]]`), and `merged_yaml` is the only place it shows. The check flagged all three planted leaks. GL-INPUT-06 owns the defect. | See block GL-GATE-16: lists the gate's check line and the `include_merged_yaml=true` request, or a call of `server_lint.sh`. | MUST |

```sh
# GL-GATE-05: a gate job that tolerates every failure. Prints nothing when no gate job uses allow_failure: true
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' \
  | xargs -0 -r grep -n -H -E -e 'allow_failure:[[:space:]]*true' --
# GL-GATE-09: each prints the files that hold one leg. Empty output is a missing leg
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -l -E -e 'content_ref=' -e 'server_lint[.]sh' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -l -E -e 'dry_run_ref=' -e 'server_lint[.]sh' --
# GL-GATE-13: a lint call that names a job token. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'ci/lint' -- \
  | grep -E -e 'CI_JOB_TOKEN' -e 'JOB-TOKEN' -e 'job_token'
# GL-GATE-13: a curl lint call whose line has no PRIVATE-TOKEN. Prints nothing when compliant (read a header on another line)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'curl[^|;]*ci/lint' -- \
  | grep -v -e 'PRIVATE-TOKEN'
# GL-GATE-13: the token's scopes (not run offline: needs a token). Prints ["read_api"]
[ -n "$GL_LINT_TOKEN" ] && [ -n "$CI_API_V4_URL" ] || echo "did not run: GL_LINT_TOKEN or CI_API_V4_URL is unset"
curl -s -H "PRIVATE-TOKEN: $GL_LINT_TOKEN" "$CI_API_V4_URL/personal_access_tokens/self" | jq -c .scopes
# GL-GATE-15: pipeline files that read the tag (reading heuristic: each needs a second dry-run leg), then the exemption handling
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' \
  | xargs -0 -r grep -l -F -e 'CI_COMMIT_TAG' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'would have been empty' --
# GL-GATE-16: the check line and the merged-YAML request. Empty output is a missing check
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -F -e '$[[' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -l -E -e 'include_merged_yaml=true' -e 'server_lint[.]sh' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-GATE-05: with no token, each count must be 1
grep -c -E -e 'SKIP gitlab-ci-lint' "$GATE_LOG"
grep -c -E -e 'NOT RUN' "$GATE_LOG"
# GL-GATE-14: a glab lint call without --dry-run, then any glab lint in a pipeline file. Each prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' ':(glob)**/*.sh' ':(glob)**/*askfile*.y*ml' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'glab +ci +lint' -- \
  | grep -v -e '--dry-run'
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/.gitlab-ci.y*ml' ':(glob)**/.gitlab/ci/**/*.y*ml' \
  | xargs -0 -r grep -n -H -E -e 'glab +ci +lint' --
```

## Merged Views and Claims

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-GATE-10 | When a change touches `include`, `extends`, `default:` or an array key (`script`, `rules`, `needs`), read the merged result of each affected job. Use the `gitlab-ci-local --preview` output, or the server's `merged_yaml` when GL-GATE-09 runs. Gate step 7 reads the merged result for the retry, deploy-class and trigger keys: `local_gate.sh merged` runs `gljobs.awk` over the `--preview` output, because a retry that sits in a hidden `.template` job is invisible in the source files (one project: 1 `bare retry` in the files, 24 in the merged result). | The merged result is where these defects show: an overriding job's `script` replacing the included array, a global `default: image` leaking into a component job, and an array input turned into the literal string `["a","b"]` all passed every tool. Every server leg passed them as well, and `merged_yaml` shows the same collisions, so `--preview` is no longer the only merged view. | Reading heuristic. The review cites the merged job for every job defined across more than one file. | SHOULD |
| GL-GATE-11 | Never claim that gitlab-ci-local verified any of these: `workflow:rules` suppression, `resource_group`, `timeout`, `id_tokens`, `CI_JOB_TOKEN` scope, `GITLAB_CI`, protected-ref behaviour, masking, or rejection of an undeclared input. Never claim that CI Lint verified any of these: merge-request pipeline selection, `workflow:rules` on a merge-request event, `resource_group`, `timeout` enforcement, `id_tokens` content, `CI_JOB_TOKEN` scope, or a `default:` keyword reaching a `run:` job. A CI Lint result covers the creation chain for the push or tag ref it simulated, and its claim names that ref. A claim about any item above, and the fix for a symptom that shows only on the platform, cites a hosted pipeline ID. Reproduce in this order: CI Lint, then gitlab-ci-local, then a retry with debug tracing (GL-SEC-09 limits it to private logs), then a scratch project or merge request. | gitlab-ci-local applies only `workflow:rules:variables`. It hard-codes `CI_COMMIT_REF_PROTECTED=false`, sets `GITLAB_CI=false` where a real runner sets `true`, mints no `id_tokens` value, leaves `CI_JOB_TOKEN` empty, and let `timeout: 1m` pass a 75 s sleep. On a branch that no workflow rule admits it still listed 15 jobs. CI Lint refused a merge-request ref ("You do not have sufficient permission to run a pipeline on 'refs/merge-requests/1/head'") and accepted `default: before_script` beside a `run:` job (as of 2026-12, [GL-F43]). | Reading heuristic. Every such claim cites a pipeline ID for the matching branch or source. Every "CI Lint passed" names the ref type it simulated. | MUST |
| GL-GATE-17 | On the static leg, flag every `variables:` value in `merged_yaml` that is unquoted and reads as a number, a boolean or null. Quote a value that is meant to be a number as well. | The server loads YAML 1.1 and answers `valid:true` while it turns `0755` into 493, `yes` into true, `3.10` into 3.1, `1:30` into 5400, `0x1F` into 31, `1_000` into 1000 and `~` into nil. Psych quotes real strings that look like numbers, so an unquoted scalar in `merged_yaml` was coerced. A 12-line check flagged 10 of 10 wrong fixtures and 0 of 10 twins. It also sees included files that offline yamllint never reads. SHOULD, not MUST: the measured check reads only top-level `variables:`, it flags an intended `RETRIES: 3` that GL-FLOW-18 does not forbid, and its noise on real trees is not measured. GL-FLOW-18 owns the defect. | See block GL-GATE-17: `gl_lint.py vars --merged` reads `.merged_yaml` from the saved static response and prints nothing for a clean pipeline (not run offline: the check has its own self-test). | SHOULD |

Needs a saved CI Lint response (`LINT_JSON`, which `server_lint.sh` writes while it runs, or the output of `curl ... "$GL/api/v4/projects/$ID/ci/lint?include_merged_yaml=true" > "$LINT_JSON"` with a token). Adapt it; it is not run as a block.

```text
# GL-GATE-17: unquoted numbers, booleans and nulls in the merged variables. Prints nothing for a clean pipeline
: "${LINT_JSON:?set LINT_JSON to a saved CI Lint response}"
python3 -I "$CHECKS"/gl_lint.py vars --merged "$LINT_JSON"
```

## Waiting on a Pipeline

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-61 | A script that waits on a GitLab pipeline and then acts on the result (release, deploy, verification) calls `glab ci status --fail-on-manual blocking` and treats exit 1 with a manual job listed as "waiting for a human", not as done or failed. | On CE 19.6.3 with glab 1.138.0, `glab ci status` exited 0 on a pipeline held in state `manual` by a blocking gate. `--fail-on-manual blocking` printed `Manual jobs that did not run: • approve [gate] (blocking)` and exited 1. `--fail-on-manual all` also exited 1 on a green pipeline that had an optional manual job, so `all` is the wrong value for a gate. Measured on self-managed CE only, not on gitlab.com 19.7 [GL-F44], [GL-F48]. | See block GL-FLOW-61: prints a `glab ci status` call that lacks the flag, and prints nothing for scripts that act on the result. | SHOULD |

```sh
# GL-FLOW-61: a glab ci status call with no --fail-on-manual. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.sh' ':(glob)**/*.bash' ':(glob)**/*.yml' ':(glob)**/*.yaml' ':(glob)**/*askfile*' ':(glob)**/Makefile' \
  | xargs -0 -r grep -n -H -E -e 'glab ci status' -- \
  | grep -v -e '--fail-on-manual'
```

## Wrong and Right

GL-GATE-03: components are tested through a consumer pipeline, never through the schema.

```yaml
# wrong: the schema on a component template body, 17 of 33 public template files fail on $[[ ]]
#   check-jsonschema --builtin-schema vendor.gitlab-ci templates/build.yml
# right: a consumer pipeline that includes the component at the commit under test, run with gitlab-ci-local
include:
  - component: $CI_SERVER_FQDN/$CI_PROJECT_PATH/build@$CI_COMMIT_SHA
```

GL-GATE-04: the dependency-chain check is its own call.

```text
# wrong: --list masks a needs on a removed job
gitlab-ci-local --list --validate-dependency-chain
# right
timeout -s KILL 30 gitlab-ci-local --validate-dependency-chain </dev/null
```

GL-GATE-05: a skipped layer exits 3 and the job tolerates only that code.

```yaml
# wrong: every failure of the gate is tolerated
lint:
  allow_failure: true
# right: only exit 3 (a printed SKIP) is tolerated
lint:
  allow_failure:
    exit_codes: 3
```

GL-GATE-13: the lint call carries a project access token.

```text
# wrong: a job token is anonymous to this endpoint, and a public project answers 200
curl -s --header "JOB-TOKEN: $CI_JOB_TOKEN" "$CI_API_V4_URL/projects/$CI_PROJECT_ID/ci/lint?content_ref=$CI_COMMIT_SHA"
# right: a Developer project access token with read_api
curl -sS --fail-with-body --header "PRIVATE-TOKEN: $GL_LINT_TOKEN" "$CI_API_V4_URL/projects/$CI_PROJECT_ID/ci/lint?content_ref=$CI_COMMIT_SHA&include_merged_yaml=true"
```

GL-GATE-14: `glab ci lint` stays at the desk and carries a ref.

```text
# wrong in a gate job, and without a ref it fails every component include at @$CI_COMMIT_SHA
glab ci lint
# right at a developer's desk
glab ci lint --dry-run --ref my-branch
```

GL-FLOW-61: a gate waits for a human.

```text
# wrong: exit 0 on a pipeline held by a blocking manual job
glab ci status
# right: exit 1 with the manual job listed means waiting for a human
glab ci status --fail-on-manual blocking
```

## What Agents Get Wrong Here

Ranked by how often each bites. The server measurements added instances to these classes and no new class.

1. **The stale linter treated as the authority.** Reading check-jsonschema errors on a template as real, adding `script:` to a `run:` job, reading the dry run's "would have been empty" on a merge-request-only pipeline as a defect and editing `rules:` until it passes. Check: GL-GATE-03 (no schema on templates), GL-GATE-06 (skip `run:` jobs), GL-GATE-15 (the named exemption).
2. **Silencing the gate.** `allow_failure: true` on the lint job, `--skip-input-validation` outside its guard, `|| true` on the dry-run leg, Checkov or KICS promoted to a blocking job. Check: the GL-GATE-05, GL-GATE-07, GL-GATE-15 blocks.
3. **A green result read as proof.** A `CI_JOB_TOKEN` lint call that got 200 as an anonymous request, `glab ci lint` exit 0 read as "the pipeline works", `gitlab-ci-local --list` exit 0 read as "needs are valid", a clean Checkov run read as "safe". Check: the `PRIVATE-TOKEN` block (GL-GATE-13), the separate dependency-chain run (GL-GATE-04), `SKIP` and `NOT RUN` lines (GL-GATE-05).
4. **Overclaiming from a local run.** Testing a rule by naming the job, "CI Lint passed" stated as proof of merge-request selection or `default:` inheritance, `workflow:rules` "blocked" in a local list, `GITLAB_CI` or OIDC behaviour taken from gitlab-ci-local. Check: GL-GATE-11 (a hosted pipeline ID, and the ref type CI Lint simulated) and GL-GATE-12 (`--list` plus `--variable`).
5. **Invented or remembered flags.** `glab ci lint --file`, `glab ci lint --ref` without `--dry-run` (silently ignored), `required: true` in `spec:inputs` (a GitHub habit that the server rejects), `regex: /^v\d+$/`. Check: run `--help` before using a flag, compare pins against [references/facts.md](references/facts.md), and let the server leg catch the rest (GL-GATE-09).
6. **Credential over-grant in the lint job.** An `api`-scope token "because glab needs it". Check: the token's scopes read `["read_api"]` (GL-GATE-13).
7. **A script that treats a held pipeline as done.** `glab ci status` exit 0 on a blocking manual job. Check: GL-FLOW-61.
