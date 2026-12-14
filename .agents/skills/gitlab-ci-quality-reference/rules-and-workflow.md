---
title: GitLab Job Selection, Workflow Rules and Merge Gating
summary: The GL-FLOW rows for rules versus only and except, workflow rules and one pipeline per push, rules changes, manual jobs, pipeline source literals, the context matrix and the merge settings
---

# GitLab Job Selection, Workflow Rules and Merge Gating

Owns which jobs a GitLab pipeline runs and what gates a merge: `rules:`, `workflow:rules`, `rules:changes`, manual jobs, `$CI_PIPELINE_SOURCE` literals, the context matrix and the two merge settings. Includes, merging and YAML scalars are GL-FLOW-12 to 14, 17 and 18. `needs`, child pipelines and deploy safety are GL-FLOW-15, 16 and 21 to 33. Credential jobs and their refs are GL-SEC-05.

Contents: [Dates and Versions](#dates-and-versions) · [Job Selection](#job-selection) ·
[Conditions and Filters](#conditions-and-filters) · [Proof](#proof) · [Merge Gating](#merge-gating) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

Blocks run from the repository root. `CHECKS` is set as in the rule's Gate section (`CHECKS=.claude/skills/gitlab-ci-quality-reference/checks`). An empty file list reads as a pass, so run the canary first.

```sh
# canary: any output means the pipeline file list is empty
sh "$CHECKS"/gl_files.sh all | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
```

The lists cover the root file, nested `.gitlab-ci.yml`, `.gitlab/ci/`, and component templates. They miss a file that the root includes from another path: add that path to the pathspec.

## Dates and Versions

Read and measured 2026-12-11. Server tests ran on GitLab CE 19.6.3 with Runner 19.6.x, docker executor, Linux amd64 [GL-F48]. gitlab.com ran 19.7 and was not measured. Re-check a row when GitLab ships a minor release, or after 3 months.

| Fact | Where |
|---|---|
| `only` and `except` are deprecated with no removal milestone (as of 2026-12) | [GL-F17] |
| `rules:changes` holds 50 patterns per section; `changes:regexp` needs 19.2 and 255 characters | [GL-F18] |
| Merge settings default to `false` on a new CE 19.6.3 project; a group value can apply | [GL-F27] |
| Tools measured: gitlab-ci-local 4.78.0 and check-jsonschema 0.40.0. Both miss most selection defects | [GL-F43], [GL-F51] |

Local facts, not in the registry. Read 2026-12-11.

| Fact | Value (as of 2026-12) | Source |
|---|---|---|
| CI Lint on CE 19.6.3 | The dry run catches the workflow drop and a `needs` on a removed job, and static lint does not. MR refs are refused. `merged_yaml` shows the YAML 1.1 readings | [lint API](https://docs.gitlab.com/api/lint/), measured |
| `$CI_OPEN_MERGE_REQUESTS` | Lists up to four MRs. Set in branch and MR pipelines only | [predefined variables](https://docs.gitlab.com/ci/variables/predefined_variables/) |
| Issue 424584 (`compare_to` in forks) | Open, backlog, last updated 2025-10-08 | [issue](https://gitlab.com/gitlab-org/gitlab/-/issues/424584) |
| `rules:changes` check limit | After 50,000 checks, patterned globs always match | [YAML reference](https://docs.gitlab.com/ci/yaml/) |
| Named required checks | External status checks are Ultimate only. Free and Premium gate on the whole pipeline | [status checks](https://docs.gitlab.com/user/project/merge_requests/status_checks/) |
| Skip branch pipelines for merge requests | Beta since 19.2. Not measured. It may replace the open-MR guard of GL-FLOW-03 | [settings](https://docs.gitlab.com/ci/pipelines/settings/#skip-branch-pipelines-for-merge-requests) |

No ID of this file is retired.

## Job Selection

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-01 | Write `rules:`. Never write `only:` or `except:`. | Both keys are deprecated with no removal date [GL-F17], and their defaults differ from `rules`. The schema accepts both, so only a grep finds a stray `only:`. | See block GL-FLOW-01. Any hit is the finding; Gate step 7 prints each job-level hit too. Read a hit under `spec:inputs` and dismiss it. | MUST |
| GL-FLOW-02 | If any job's rules can match `merge_request_event`, give every job `rules`, set directly or through `extends` or `!reference`. | A job with no rules defaults to `except: merge_requests`, so a branch pipeline and an MR pipeline each run a different half. The schema and Checkov accept the mix. Under an MR parent the same default drops a rule-less child job, and the trigger fails (GL-FLOW-22). | Reading heuristic, see block GL-FLOW-02: the first command lists files that name `merge_request_event`. The second lists top-level keys with their `rules:` and `extends:` lines. Flag each job that has neither. The `workflow_rules.awk` command of block GL-FLOW-03 prints `job has no rules under an MR workflow` for such a job of the root file, when the workflow accepts MR events (a rule-less job never runs in an MR pipeline, and an MR-only job that `needs` it fails pipeline creation: seen on two function projects). | MUST |
| GL-FLOW-03 | Make the root `.gitlab-ci.yml` yield exactly one pipeline per push, and admit every pipeline type the project has jobs for. When any rule can match `merge_request_event`, use a `workflow:rules` block. When the project has tag jobs or a Catalog release, that block admits tags. Never write the open-MR guard (item 2 below) without the MR-event accept rule (item 1) above it. MR mode, in order: (1) `if: $CI_PIPELINE_SOURCE == "merge_request_event"`; (2) `if: $CI_COMMIT_BRANCH && $CI_OPEN_MERGE_REQUESTS` with `when: never`; (3) `if: $CI_COMMIT_BRANCH`; (4) `if: $CI_COMMIT_TAG` when the project has tag jobs. Branch mode, the named alternative: `merge_request_event` with `when: never`, then `$CI_COMMIT_BRANCH`, then `$CI_COMMIT_TAG` if needed, with no guard. A project with no MR rules and no `workflow:` is already branch-only. Choose MR mode when the project needs `CI_MERGE_REQUEST_*` variables, merged results, merge trains, or `changes` diffed against the target branch. A project with no `workflow:rules` at all can still satisfy this row by job rules alone: every push rule is scoped to the default branch or a fork-only manual job, and every MR job tests `merge_request_event`, so one pipeline per push holds (one public project runs 1723 lines of CI this way). The GL-FLOW-19 matrix proves it; the check then prints a `read:` line, not a finding. Any other block that yields one pipeline per push is equivalent: it accepts MR events (`$CI_MERGE_REQUEST_IID` counts), lists the branches or tags it admits, and guards the open-MR branch pipeline (a bare `- when: always` as the last rule admits every pipeline type, so it needs that guard above it, or a guard in every job). Prove an equivalent block with the GL-FLOW-19 matrix. | Rules that match both push and MR start two pipelines per push to a branch with an open MR. A final bare `when:` is enough to cause it. Measured on CE 19.6.3: push and MR rules with no guard made a `push` and a `merge_request_event` pipeline for one SHA, and both ran the deploy. The MR-mode block made one pipeline per commit. A guard with no accept rule made no pipeline at all, because the guard dropped the push pipeline and nothing replaced it; under "Pipelines must succeed" that MR could not merge. A misspelt `$CI_OPEN_MERGE_REQUESTS` evaluates empty and the rule is skipped with no error. The docs' canonical block has no tag clause, and `CI_COMMIT_BRANCH` is unset in tag pipelines, so a tag release pipeline is lost (inferred from both pages, not run). | The GL-FLOW-19 matrix shows one pipeline per row and no missing pipeline type. Aid for MR mode, see block GL-FLOW-03. It prints one `FILE: message` line per defect: a guard without an MR accept rule, an MR accept rule followed by `when: never`, a tag clause followed by `when: never`, no tag clause, job rules on `merge_request_event` under a workflow with rules and no MR accept (no MR pipeline is ever created), and a `read:` line for MR jobs under a workflow with no rules. A tag clause followed by `when: never` is printed only when a job selects a tag: a project that creates its tags in its own release job and wants no tag pipeline is correct. A final bare `- when: always` counts as the tag and MR accept, and with no guard above it the check prints a `read:` line (the push and the MR pipeline both start unless every job guards itself). A job name that holds a colon prints whole (`modules:tidy`). Dismiss the no-tag-clause line when the project has no tag jobs. | MUST |
| GL-FLOW-04 | Enable MR pipelines in the root file itself. Never expect an `include:` or `include:component` to enable them. A template that offers MR behaviour states in its README that the consumer must add the GL-FLOW-03 block. | The docs say "Rules defined in `include:` (for example, with `include:component`) do not satisfy this requirement". gitlab-ci-local selects the job anyway, so a local run hides the gap. | See block GL-FLOW-04. The first command lists included files that name `merge_request_event`. When it prints anything, the second command must print a count above 0 for the root file. A component body never carries `workflow:` (GL-COMP owns that). | MUST |
| GL-FLOW-05 | In a reusable template, start the rules of every job that can run in MR pipelines with `- if: $CI_COMMIT_BRANCH && $CI_OPEN_MERGE_REQUESTS` and `when: never`, or expose a boolean input that selects MR-safe rules. | The template cannot see the consumer's workflow, and this guard is safe in both modes. The official secret-detection component toggles it with an `enable_mr_pipelines` input. | Reading heuristic, see block GL-FLOW-05. Each MR-capable job shows the guard line followed by a `when: never` line. | SHOULD |
| GL-FLOW-06 | Order every `rules` list most-specific first, with `when: never` exclusions before broad accepts. End a list with a bare `- when:` only when the job must run in every pipeline type the workflow admits. | The first matching rule ends evaluation. A broad `if: $CI_COMMIT_BRANCH` placed before `== "main"` plus `when: never` selects the job on main. A bare final `when:` also matches MR and push alike. | See block GL-FLOW-06. Justify each hit. Reading heuristic: no earlier `if:` subsumes a later `when: never`. A rules entry that writes the key `if:` twice (`- if: $A` then `if: $B`) keeps only the last, so the job needs only `$B`: yamllint `key-duplicates` flags it (GL-GATE-01); join the conditions with `&&`. | MUST |
| GL-FLOW-65 | When `workflow:rules` sets `variables:`, write one rule per combination: only the first rule whose `if` matches is used, so a second matching rule's `variables:` is dropped, not merged. | The docs say of `rules`: "When a match is found, no more rules are checked" ([YAML reference](https://docs.gitlab.com/ci/yaml/), read 2026-12-11) and the `workflow:rules:variables` page does not say otherwise. Observed in one public project (2026-12-11): a comment "Only the first matching rule applies, hence one rule per combination" and three near-identical rules for two variables. A combination written as two independent rules silently loses one variable, and no linter or schema reports it. Not run on a server. | See block GL-FLOW-65: lists each `workflow:` rule that sets `variables:`. Read the rules above it for a condition that also matches. | SHOULD |

```sh
# GL-FLOW-01: any hit is the finding; dismiss a hit under spec:inputs
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+(only|except):' --
# GL-FLOW-02: files that can select jobs in MR pipelines
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -l -E -e 'merge_request_event' --
# GL-FLOW-02: top-level keys beside their rules and extends lines; a job key with neither is a finding. On a large tree print per-file counts first (append `| cut -d: -f1 | sort | uniq -c`), then read one file at a time: a `head` cap shows only the first file
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[^[:space:]#-][^:]*:[[:space:]]*$' -e '^  (rules|extends):' --
# GL-FLOW-03: every pipeline file with a workflow: block (a CI config path other than the root file counts); prints nothing on a compliant block
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r awk -f "$CHECKS"/workflow_rules.awk
# GL-FLOW-04: included files that name merge_request_event
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -l -E -e 'merge_request_event' -- | grep -v -x -F -e .gitlab-ci.yml
# GL-FLOW-04: the file that holds workflow: must name it too (a count per pipeline file, root or custom path); 0 there beside hits above is the finding
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -c -E -e 'merge_request_event' --
# GL-FLOW-05: guard lines and when: never lines; each guard is followed by a never
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e 'CI_OPEN_MERGE_REQUESTS' -e 'when:[[:space:]]*never' --
# GL-FLOW-65: workflow rules that set variables; each combination needs its own rule
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r awk 'FNR == 1 { w = 0 } /^workflow:/ { w = 1; next } /^[^[:space:]#]/ { w = 0 } w && /^[[:space:]]+variables:/ { print FILENAME ":" FNR ": " $0 }'
# GL-FLOW-06: every bare when rule; justify each hit
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]*-[[:space:]]+when:' --
```

## Conditions and Filters

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-07 | Guard every `rules:changes`. A guard is one of: `if: $CI_PIPELINE_SOURCE == "merge_request_event"` on the same rule; `compare_to`; or earlier rules in the list or the workflow that exclude each pipeline type where an always-true `changes` would run the job wrongly, such as `if: $CI_COMMIT_TAG` with `when: never`. Do not rely on `compare_to` in a project that accepts fork MRs or uses merged-results pipelines. | `changes` "always evaluates to true" for new branches and for tag, scheduled and manual pipelines. `compare_to` resolves in the fork, and issue 424584 is open (as of 2026-12). SHOULD, not MUST: the official OpenTofu component has 11 bare `changes` rules behind earlier tag and schedule exclusions, and the extra runs are harmless for image and test jobs. A merge-gating job filtered by `changes` is GL-FLOW-11. | Reading heuristic, see block GL-FLOW-07. For each `changes:` hit, find the same-rule `if:` or `compare_to:`, or read the earlier rules of the list and the workflow for the exclusions. | SHOULD |
| GL-FLOW-08 | Write `changes` paths with no leading `./`, no `//`, and no trailing slash in path variables. Double-quote globs that start with `*`. Keep at most 50 patterns per rule. Use `changes:regexp` only on a server at 19.2 or later [GL-F18]: anchor it with `\A...\z`, keep it at 255 characters or fewer, and never combine it with `paths`. | "Paths are matched with exact string comparison", so `./` and `//` never match. An unquoted leading `*` is a YAML alias and fails the parse. After the 50,000th check, patterned globs always match. The page states the 50-pattern cap and not what happens past it. | See block GL-FLOW-08. The check prints each item of a `changes:` block (inline lists and `paths:` lists) that starts with `./`, contains `//`, ends in `/`, or starts with an unquoted `*`. It ignores `script` and `artifacts:paths` lines. The second command lists `regexp:` uses: confirm the server version. | SHOULD |
| GL-FLOW-09 | State `allow_failure:` on every `when: manual` rule and every `when: manual` job. A deliberately blocking manual gate (apply, destroy) may rely on the rules default of `false` when it carries a comment that says so. A blocking manual gate that a later release or deploy job depends on writes `allow_failure: false` explicitly. | Inside `rules`, a manual job defaults to `allow_failure: false`. A job-level `when: manual` defaults to `true`. Measured on CE 19.6.3: a blocking manual job leaves the pipeline at status `manual` (the docs say "blocked"), and the MR cannot merge until someone plays the job. A pipeline whose only job is an optional manual job has status `skipped`. A job-level manual gate with no `allow_failure:` gave a green pipeline with the gate unrun, and the next stage ran. In a child pipeline, a blocking manual job holds the `mirror` bridge at `manual` and the parent open. SHOULD for the common case: the official OpenTofu component defaults `rules` to `[{when: manual}]` on purpose, so apply and destroy block. | See block GL-FLOW-09. Each manual hit shows an `allow_failure:` in the same rule or job, above or below the `when:` line, or a comment that names the blocking intent. A gate with a dependent release or deploy job shows `allow_failure: false`. | SHOULD; MUST for a blocking manual gate that a release or deploy job depends on |
| GL-FLOW-10 | Compare `$CI_PIPELINE_SOURCE` only with documented values (`merge_request_event`, never `merge_request`). Detect tags with `$CI_COMMIT_TAG`, never with a source value. Give `=~` and `!~` a regular expression on the right: a bare `/regex/`, a variable that holds one, or a quoted string whose whole content is `/regex/`. Never a quoted plain string. | An unknown value or `"tag"` never matches, and nothing reports it. If the right side is not a valid regular expression enclosed in `/` characters, the test is a substring test: `"23" =~ "1234"` is true. GitLab converts any right-hand string of the form `/.../` into a regex (read from source on master 2026-12-11, not run). Measured on CE 19.6.3: jobs saw `CI_PIPELINE_SOURCE=parent_pipeline` in a child pipeline and `pipeline` in a multi-project downstream. A child config that tests any other source loses its jobs (GL-FLOW-22). | See block GL-FLOW-10. Both commands print nothing. Single-quoted literals need a read. | MUST |
| GL-FLOW-11 | Do not filter a job whose result gates merging out of the pipeline by `changes` alone. The exception is a `changes` list that covers every input of the job: its sources, the CI files it runs, and the lockfiles it reads. | An absent job cannot fail, and GitLab does not name or restore it. This is the GitLab twin of the GitHub path-filter trap. Measured on CE 19.6.3 with "Pipelines must succeed" on: a failing `gate` job filtered by `changes: src/**`, in an MR that touched only `docs/`, left the pipeline `success`, and the MR merged. When `changes` removes every job, the MR is wedged instead (GL-FLOW-20). | Reading heuristic, see block GL-FLOW-11. For each job named in the merge-check policy, confirm that no rule removes it on an MR, or that the path list covers every file its script reads. | MUST |

```sh
# GL-FLOW-07: changes, if, compare_to and never lines; read the rules around each changes hit
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'changes:' -e 'compare_to:' -e 'merge_request_event' -e 'when:[[:space:]]*never' --
# GL-FLOW-08: prints FILE:LINE: item for each bad changes path; nothing when clean
sh "$CHECKS"/gl_files.sh all | xargs -0 -r awk -f "$CHECKS"/changes_paths.awk
# GL-FLOW-08: regexp uses; confirm the server is at 19.2 or later
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'regexp:' --
# GL-FLOW-09: each manual hit must show an allow_failure line near it
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'when:[[:space:]]*manual' -e 'allow_failure:' --
# GL-FLOW-10: pipeline source literals outside the documented set; prints nothing
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -o -E -e 'CI_PIPELINE_SOURCE[[:space:]]*[!=]=[[:space:]]*"[^"]*"|"[^"]*"[[:space:]]*[!=]=[[:space:]]*\$CI_PIPELINE_SOURCE' -- | grep -v -E '"(api|chat|external|external_pull_request_event|merge_request_event|ondemand_dast_scan|ondemand_dast_validation|parent_pipeline|pipeline|push|schedule|security_orchestration_policy|trigger|web|webide)"'
# GL-FLOW-10: a quoted plain string on the right of =~ or !~; prints nothing
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e "^[[:space:]-]*if:.*[!=]~[[:space:]]*['\"][^/]" --
# GL-FLOW-11: the changes lists; compare each with the job named in the merge policy
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]-]*changes:' --
```

## Proof

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-19 | Prove job selection with a context matrix: push without MR, push with MR open, MR event, tag, schedule. Fill it by reading the rules, or by running a CI Lint dry run per ref. | gitlab-ci-local, schema validation and Checkov CKV_GITLABCI_2 never prove selection. gitlab-ci-local 4.78.0 does not model the workflow drop, the implicit `except: merge_requests`, an always-true `changes`, the include-only MR restriction, `needs` creation failures, octal values or matrix expressions. CKV_GITLABCI_2 is a string-prefix heuristic with 1 false positive and 2 false negatives on 4 fixtures, so check a Checkov finding against GL-FLOW-03 and neither suppress nor trust it. CI Lint refused a merge-request ref, and a tag `dry_run_ref` flipped a fixture from invalid to valid. A dry run proves one push or tag ref. It cannot simulate an MR context, so read the MR rows. GL-GATE-11 owns the full list of what each tool cannot prove. | Review check: the change description carries the matrix, or the CI Lint dry-run output. A project with deploy jobs adds a column that shows the deploy job is selected in no MR row (GL-FLOW-29). A merge-gated project adds a row "MR event, change outside every `changes` list" that shows at least one job (GL-FLOW-20). The template is under Wrong and Right. | MUST |

## Merge Gating

GitLab gates a merge on the whole pipeline, never on one named job (Free and Premium, as of 2026-12). The two settings below are server state, not YAML.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-20 | On every project whose pipeline gates merging, do all four. Set `only_allow_merge_if_pipeline_succeeds` to `true` and `allow_merge_on_skipped_pipeline` to `false`. Keep at least one job in every MR pipeline that no `changes`, `exists` or `when: never` rule can remove. Never turn the skipped setting on to free a wedged MR: add the always-present job instead. Never count a job with `allow_failure: true` as a gate. | Measured on CE 19.6.3 over 16 pipeline shapes. With both settings at their default (`false`), every shape merged, including a failed pipeline. With "Pipelines must succeed" on, an MR with no pipeline was blocked (`ci_must_pass`, HTTP 405), whether `workflow:rules` matched nothing, `changes` removed every job, or every rule was `when: never`. The skipped setting let `[ci skip]` in a commit message and a pipeline of only optional manual jobs merge, and a contributor controls both. A failed `allow_failure: true` job left the pipeline `success` under every setting. | See block GL-FLOW-20: prints `[true,false]`. A group-level value can apply through `inherit_group_setting`, so read the group too. Always-present job: the GL-FLOW-19 row "MR event, change outside every `changes` list" shows at least one job. Per MR: read `detailed_merge_status` together with `head_pipeline.status`. `ci_must_pass` on a null head pipeline means no pipeline, not failed. | MUST |

```sh
# GL-FLOW-20: both merge settings; T is a token that can read the project, GL the instance URL, ID the project id
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -c '[.only_allow_merge_if_pipeline_succeeds, .allow_merge_on_skipped_pipeline]'
```

## Wrong and Right

```yaml
# GL-FLOW-01: wrong
deploy:
  only: [main]
# GL-FLOW-01: right
deploy:
  rules:
    - if: $CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH
```

```yaml
# GL-FLOW-03: wrong, push and MR rules with no workflow block start two pipelines per push
test:
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
    - if: $CI_COMMIT_BRANCH
# GL-FLOW-03: right, MR mode block at the root, in this order
workflow:
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
    - if: $CI_COMMIT_BRANCH && $CI_OPEN_MERGE_REQUESTS
      when: never
    - if: $CI_COMMIT_BRANCH
    - if: $CI_COMMIT_TAG
```

```yaml
# GL-FLOW-10: wrong, the source value does not exist
rules:
  - if: $CI_PIPELINE_SOURCE == "merge_request"
# GL-FLOW-10: right
rules:
  - if: $CI_PIPELINE_SOURCE == "merge_request_event"
```

```yaml
# GL-FLOW-11, GL-FLOW-20: wrong, the only gate disappears in an MR that touches docs
gate:
  script: ./check.sh
  rules:
    - changes: ["src/**/*"]
# GL-FLOW-11, GL-FLOW-20: right, an always-present job beside the filtered one
lint:
  script: ./lint.sh
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
```

```yaml
# GL-FLOW-09: wrong, a job-level manual gate defaults to allow_failure true and the next stage runs
approve:
  stage: gate
  when: manual
# GL-FLOW-09: right, explicit
approve:
  stage: gate
  when: manual
  allow_failure: false
```

GL-FLOW-19 context matrix. Fill one row per context and one column per job. Add the deploy column for a project with deploy jobs. A merge-gated project adds one row, "MR event, change outside every `changes` list".

| Context | Pipelines created | Jobs selected | Deploy-class job selected |
|---|---|---|---|
| Push, no MR | | | |
| Push, MR open | | | |
| MR event | | | |
| Tag | | | |
| Schedule | | | |

## What Agents Get Wrong Here

1. **Habits from other CI systems and stale training data.** It writes `only: [main]`, ends a list with `- when: always`, writes `changes: ["./src/**"]`, and ports GitHub's aggregate gate job but leaves "Pipelines must succeed" off. Check: GL-FLOW-01, GL-FLOW-06 and GL-FLOW-08 blocks, the GL-FLOW-03 aid, the GL-FLOW-20 settings read.
2. **Assuming a result reaches the merge gate.** GitLab gates on the pipeline status only. That status ignores absent jobs, `allow_failure` jobs and children triggered without `mirror`. The agent calls a `changes`-filtered job a required check, relies on an `allow_failure: true` job to block, and turns on "Skipped pipelines are considered successful" to free a wedged MR, which opens `[ci skip]`. Check: GL-FLOW-20 settings read and always-present job row, GL-FLOW-11 reading.
3. **Copying a minimal docs example as complete.** It pastes the three-line workflow block and loses tag pipelines, copies only the open-MR guard so no MR pipeline replaces the branch pipeline, adds an MR rule inside a component and calls MR support done. Check: the GL-FLOW-03 aid and matrix, the GL-FLOW-04 root-file count.
4. **Plausible but wrong literals.** `$CI_PIPELINE_SOURCE == "merge_request"`, `== "tag"`, `$VAR =~ "regex"`, a misspelt `$CI_OPEN_MERGE_REQUESTS` that evaluates empty without an error. Check: the two GL-FLOW-10 commands, the GL-FLOW-19 matrix.
5. **Trusting a local green.** It cites gitlab-ci-local, schema validation or a Checkov result as proof that selection or MR enablement works. Check: the GL-FLOW-19 matrix or a CI Lint dry run; GL-GATE-11.
