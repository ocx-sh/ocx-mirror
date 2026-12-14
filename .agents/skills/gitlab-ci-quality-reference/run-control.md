---
title: GitLab Needs, Child Pipelines, Deploy Safety, Timeout, Retry and Tag Releases
summary: The GL-FLOW rows for needs on removable jobs, trigger jobs and child pipeline files, variable hand-off, auto-cancel, interruptible, resource groups, timeouts, the retry allow-list and the ancestry job of a tag release
---

# GitLab Needs, Child Pipelines, Deploy Safety, Timeout, Retry and Tag Releases

Owns what happens after GitLab has selected the jobs: `needs` on jobs that rules can remove, `trigger:` jobs and the files they reach, auto-cancel, `interruptible`, `resource_group`, `timeout`, `retry` and the ancestry check of a tag release. Which jobs a pipeline selects, and what gates a merge, are GL-FLOW-01 to 11, 19 and 20. Include and merge behaviour is GL-FLOW-12 to 14, 17 and 18. A credential job's refs and cache are GL-SEC-05. Masked values in a multi-project hand-off are GL-SEC-13.

Contents: [Dates and Versions](#dates-and-versions) · [Needs](#needs) ·
[Child and Multi-Project Pipelines](#child-and-multi-project-pipelines) ·
[Deploy Safety](#deploy-safety) · [Timeout and Retry](#timeout-and-retry) ·
[Tag Releases](#tag-releases) · [Wrong and Right](#wrong-and-right) ·
[What Agents Get Wrong Here](#what-agents-get-wrong-here)

A deploy-class job holds `resource_group:` or `environment:`, or changes something outside the pipeline: it deploys, publishes, pushes to a registry, deploys Pages, runs a `run:` step that publishes (`oci/publish`, `docker/auth`) or applies infrastructure. A job whose `environment:` only scopes variables or runner policy (a build with `artifacts:`, no `url:`, no `resource_group:` and a script that deploys nothing) is read, not deploy-class: forcing `interruptible: false` on a 45-minute package build makes it uncancellable, the opposite of GL-FLOW-27 (observed on three jobs of one project; `gljobs.awk` prints a read line for it). The same holds for a smoke or e2e job with `environment: action: verify`, `access` or `prepare` that pushes nothing: `interruptible: true` is the right value, and `gljobs.awk` prints one read line instead of deploy findings. A job that only pushes an image (`docker push` in `script:`) is deploy-class by this definition; the check adds `(registry push only ...)` to its findings: a tag keyed by the commit SHA or the pipeline IID from an MR build is a build and is read as such, a tag that other pipelines pull is a deploy. A job named in a file with `run:` jobs that only `extends` a hidden parent prints a `read:` line, because the parent's keys are not seen and the merged preview is skipped for `run:` trees (a function taken from a variable, or a `jobToken`, `password` or `project_token` input, marks a `run:` job as publishing). A job that holds only `resource_group:` and changes nothing outside the pipeline (a plan job, a version lock, a test against a target created for this pipeline) is lock-only: it takes GL-FLOW-28 and is exempt from GL-FLOW-26, 27, 29 and 31.

Blocks run from the repository root. `CHECKS` is set as in the rule's Gate section (`CHECKS=.claude/skills/gitlab-ci-quality-reference/checks`). `T` is a token that can read the project, `GL` the instance URL and `ID` the project id. An empty file list reads as a pass, so run the canary first. `gl_files.sh` adds every `include: local:` file and reads `.gitlab/ci/` in any letter case; a file included through a variable is read by hand.

```sh
# canary: any output means the pipeline file list is empty
sh "$CHECKS"/gl_files.sh all | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
```

## Dates and Versions

Read and measured 2026-12-11. The downstream rows were measured on GitLab CE 19.6.3 over 60 trigger cells (5 trigger types, 3 strategies, 4 child scenarios) plus 16 extra triggers. The deploy-safety rows came from experiments that pushed commits 2 to 8 seconds apart while a deploy slept. Runner 19.6.0 and 19.6.2, docker executor, Linux amd64 [GL-F48]. gitlab.com ran 19.7 and was not measured. Re-check a row when GitLab ships a minor release, or after 3 months.

| Fact | Where |
|---|---|
| `trigger:strategy`: `mirror` from 18.2, `depend` "not recommended", default is success once the child exists | [GL-F19] |
| Child pipelines nest two levels; 1000 downstream pipelines per hierarchy | [GL-F20] |
| `trigger:forward` defaults: `yaml_variables: true`, `pipeline_variables: false` | [GL-F21] |
| Cancel defaults: `interruptible: false`, `on_new_commit: conservative`, `on_job_failure: none` | [GL-F22] |
| Project timeout defaults to 60 minutes; a runner `maximum_timeout` caps every job | [GL-F23] |
| `retry`: `max` 0 to 2; legacy `when` values deprecated 19.1, removed 20.0 | [GL-F24] |
| 19.1 moved registry and DNS failures to `runner_external_dependency_failure` | [GL-F25] |
| `resource_group` process modes are API only; default `unordered` | [GL-F26] |
| `needs` allows 50 entries per job | [GL-F50] |
| gitlab-ci-local ignores `timeout`, `retry`, `interruptible`, `auto_cancel` and `resource_group` | [GL-F43] |

Local facts, not in the registry. Read or measured 2026-12-11.

| Fact | Value (as of 2026-12) | Source |
|---|---|---|
| `trigger:include:inputs` and `trigger:inputs` | 17.11 | [inputs](https://docs.gitlab.com/ci/inputs/) |
| Jobs API `bridges` | Deprecated 19.2. Use `trigger_jobs` | [jobs API](https://docs.gitlab.com/api/jobs/) |
| Runner `maximum_timeout` | Minimum 600 seconds (measured) | [runner configuration](https://docs.gitlab.com/ci/runners/configure_runners/) |
| Timeout reason the runner records | Runner 19.6.0 writes `job_execution_timeout`, not `server_timeout_running` (measured) | [deprecations](https://docs.gitlab.com/update/deprecations/) |
| `CI_COMMIT_BRANCH` | Not available in tag pipelines | [predefined variables](https://docs.gitlab.com/ci/variables/predefined_variables/) |
| Default clone depth of a new project | 20. `0` or empty fetches all branches and tags | [pipeline settings](https://docs.gitlab.com/ci/pipelines/settings/) |

GL-CAT-03, the component self-test trigger, is merged into GL-FLOW-21. GL-FLOW-35 is in the includes file. GL-FLOW-36 to 49 and GL-FLOW-55 to 59 are not assigned. GL-FLOW-61 sits with the GL-GATE rows. No ID of this file is retired.

## Needs

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-15 | Mark every `needs:` entry whose target job `rules` can remove with `optional: true`, or give both jobs identical rules. `needs:parallel:matrix` cannot be combined with `optional`. | Otherwise pipeline creation fails with `'JOB' does not exist in the pipeline`. gitlab-ci-local ran the dependent job anyway. Measured on CE 19.6.3: static lint said `valid: true`; the dry run said `valid: false` with "'test' job needs 'build' job, but 'build' does not exist in the pipeline"; `optional: true` made it valid. | Reading heuristic, see block GL-FLOW-15: follow each `needs` target to its `rules`, then run the CI Lint dry run for a ref where the rule is false. For uncommitted content, `POST /projects/:id/ci/lint` takes a JSON body with `content`, `dry_run` and `ref`. The `ref` parameter on the GET form is deprecated. The call prints no `does not exist in the pipeline` error. | MUST |
| GL-FLOW-34 | To need one leg of a `parallel:matrix` job, write `needs: [{job: NAME, parallel: {matrix: [{ID: value}]}}]` with the identifiers in the order the needed job declares them, and never add `optional: true` to it (GL-FLOW-15). Expect the generated job name `NAME: [value, ...]` on the server and in the pipeline view. Prove a matrix `needs` or `dependencies` with the CI Lint dry run, not with gitlab-ci-local. | "The order of the matrix identifiers in `needs:parallel:matrix` must match the order of the matrix variables in the needed job", and "`parallel:matrix` jobs add the matrix values to the job names" ([YAML reference](https://docs.gitlab.com/ci/yaml/), read 2026-12-11). A plain `needs: [NAME]` depends on every leg. gitlab-ci-local 4.78.0 answers `could not be found` for a valid expanded name such as `inkscape:windows: [exe]` in a public project (`local_gate.sh` reports that as `did not run`). Not measured on a server. | See block GL-FLOW-34: lists each `matrix:` key. Read each against its needed job's identifier order. | CONSIDER |
| GL-FLOW-16 | Never combine `needs` and `dependencies` in one job. To skip downloads, use `needs: [{job: X, artifacts: false}]`, or `dependencies: []` in stage-ordered jobs. | The docs say "should not combine". The schema and gitlab-ci-local both accept the mix. | See block GL-FLOW-16. Read each hit for a sibling `needs:`. | SHOULD |

```sh
# GL-FLOW-15: needs entries and the optional markers; follow each target to its rules
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+needs:' -e 'optional:' --
# GL-FLOW-34: every matrix key; read each against the needed job's identifier order
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+matrix:' --
# GL-FLOW-16: every dependencies key; read each hit for a sibling needs
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+dependencies:' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-FLOW-15: dry run for a committed branch BRANCH and a ref REF where the rule is false; prints nothing when valid
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/ci/lint?content_ref=$BRANCH&dry_run=true&dry_run_ref=$REF" | jq -r '.errors[]'
```

## Child and Multi-Project Pipelines

A child pipeline is created by `trigger:include` (a file, an artifact or a component) in the same project. A multi-project pipeline is created by `trigger:project`. All five trigger types behaved identically.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-21 | Set `strategy: mirror` on every `trigger:` job (GitLab 18.2 or later [GL-F19]). Use `depend` only on an older server, with a comment that names the server version. A fire-and-forget trigger, whose result must never gate, carries a comment that says so. Starting a downstream pipeline through the REST API instead (`curl --form token=$CI_JOB_TOKEN ... /trigger/pipeline`, or a `POST` to `/pipeline`) is a trigger this row cannot see (observed in one public project, 2026-12-11): prefer `trigger:`, and when the API call stays, wait for the result before the job reports (GL-FLOW-61). | With no strategy, the trigger job is `success` the moment the child exists. 12 of 12 failing-child cells left the parent green. An MR whose child failed merged under "Pipelines must succeed". A third-level trigger that failed with `reached_max_descendant_pipelines_depth` left its ancestors `success`. With `mirror` the bridge copies the child status, and a failed child blocked the merge. `depend` matched `mirror` in 3 of 4 scenarios. The exception is a blocking manual child job: `depend` stayed `running` forever and `mirror` showed `manual`. A component self-test trigger is an instance of this rule. | See block GL-FLOW-21. The check prints no `trigger without strategy: mirror` line, except for hits that carry a fire-and-forget comment. Each `strategy: depend` hit carries a server-version comment. | MUST |
| GL-FLOW-22 | Write every file that a `trigger:include` reaches as a pipeline of its own. Give each job explicit `rules:`, for example `if: $CI_PIPELINE_SOURCE == "parent_pipeline"`. Express MR-only logic with `if: $CI_MERGE_REQUEST_ID`, never with `merge_request_event`. Copy no `workflow:rules` from the parent. Make every input or variable combination the parent can send select at least one job. Leave out blocking manual jobs (`when: manual` with `allow_failure: false`) unless the parent must wait for a human. Nest at most two levels of child pipelines. | The child does not inherit the parent's `workflow:rules`, and its `CI_PIPELINE_SOURCE` is `parent_pipeline`. Job rules or a child `workflow:rules` that tested `merge_request_event` dropped every job. Rule-less child jobs under an MR parent were dropped (the GL-FLOW-02 default). A child with no job does not run as an empty pipeline: its trigger job fails with `downstream_pipeline_creation_failed` under every strategy (15 of 15 cells). `if: $CI_MERGE_REQUEST_ID` ran under an MR parent, because the parent's `CI_MERGE_REQUEST_*` variables reach the child. A blocking manual child job holds a `mirror` bridge at `manual` and keeps the parent and the MR open. The third level fails with `reached_max_descendant_pipelines_depth`. | See block GL-FLOW-22. The first command lists each `trigger:` line and the file names inside its block. Expand a path that holds a variable by hand: for a `parallel:matrix` trigger, list the matrix values or the directory. `CHILD` is one such file. The second command prints nothing. For the depth limit, a file reached after two `trigger:include` hops holds no `trigger:` (reading). Per variant, after a push every trigger job of the pipeline is `success`: read it from `GET /projects/:id/pipelines/:pid/trigger_jobs`. | MUST |
| GL-FLOW-23 | Pass values to a downstream pipeline by name: in the trigger job's `variables:`, or as `trigger:include:inputs` or `trigger:inputs` (17.11 or later). Set `inherit: variables:` to `false` or to an explicit list when the parent's top-level `variables:` hold values the child must not receive or must not have overridden. Never use `forward: yaml_variables: false` to send fewer variables. Keep `forward: pipeline_variables` at `false` unless a comment names the pipeline variables the child needs. | By default the parent's global `variables:` and the trigger job's own variables reach the child, and API-supplied pipeline variables do not [GL-F21]. Forwarded values arrive as trigger variables, which take precedence over the child's own YAML `variables:`. `yaml_variables: false` dropped the trigger job's own variables too. `inherit: variables: false` dropped only the globals. SHOULD, not MUST: the official OpenTofu component runs 23 trigger jobs without `inherit:` and forwards pipeline variables on purpose. Secrets and multi-project hand-off are GL-SEC-13 (MUST). | In the GL-FLOW-21 check output, each `forward: yaml_variables: false` line is a finding. Each `forward: pipeline_variables: true` line needs a comment that names the variables. Read each `trigger without inherit` line against the parent's top-level `variables:`. | SHOULD |
| GL-FLOW-24 | To pass artifacts to a child, set `PARENT_PIPELINE_ID: $CI_PIPELINE_ID` in the trigger job's `variables:`. In the child, write `needs: [{pipeline: $PARENT_PIPELINE_ID, job: PRODUCER}]`. Never write `pipeline: $CI_PIPELINE_ID` in the child. A multi-project downstream uses `needs:project` (Premium) instead. | Measured: the child downloaded the parent artifact through `needs:pipeline:job`. `needs:pipeline:job` cannot be used on a trigger job, does not reach multi-project pipelines, and needs the producer finished with `success` first. | See block GL-FLOW-24. It prints nothing. | SHOULD |

```sh
# GL-FLOW-21, 23, 26, 29, 31, 32, 33: one job-block check. Trigger jobs without mirror or inherit, forward flags, deploy jobs without interruptible, timeout or ref rules, retry forms
sh "$CHECKS"/gl_files.sh all | xargs -0 -r awk -f "$CHECKS"/gljobs.awk
# GL-FLOW-21: depend uses; each needs a server-version comment
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'strategy:[[:space:]]*depend' --
# GL-FLOW-22: trigger lines and the child file names they reach
sh "$CHECKS"/gl_files.sh all | xargs -0 -r awk -f "$CHECKS"/trigger_files.awk
# GL-FLOW-24: a child that needs its own pipeline id; prints nothing
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'pipeline:[[:space:]]*\$\{?CI_PIPELINE_ID' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-FLOW-22: one child file CHILD; prints nothing
grep -n -H -E -e 'merge_request_event' -e '^workflow:' -- "$CHILD"
```

## Deploy Safety

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-25 | In a pipeline with a deploy-class job, write `workflow: auto_cancel: on_new_commit: conservative` in the root file. Use `on_new_commit: interruptible` only when no `interruptible: true` job runs after a deploy-class job. Use `none` only with a comment that gives the reason. | `conservative` is the default as of 2026-12 [GL-F22]. Once an `interruptible: false` job has started, the whole pipeline is no longer cancellable: the superseded pipeline ran to the end and its deploy finished. A deploy that had not started was cancelled with its pipeline, which costs nothing. `interruptible` mode let the running deploy finish but cancelled every interruptible job around it, so a post-deploy smoke test marked `interruptible: true` would die mid-run. Written out, the value survives a later edit that would switch modes. Auto-cancel works only while the project setting "Auto-cancel redundant pipelines" is on. | See block GL-FLOW-25. The first command shows the value, which is `conservative`, or `interruptible` or `none` with the reason. The second prints `enabled`. | MUST |
| GL-FLOW-26 | Set `interruptible: false` explicitly on every deploy-class job, including the jobs of a component template. Never rely on the default or on `default:`. | "Deployment jobs usually shouldn't be canceled, to prevent partial deployments." A running pipeline is cancelled when all its running jobs are `interruptible: true`. A deploy that inherits `true` from `default:` is cancellable mid-run. This is documented; the mid-run cancel was not run here. A consumer's `default:` reaches the jobs that a component adds, so a component deploy job that relies on the `false` default becomes cancellable as soon as its consumer adopts GL-FLOW-27. | See block GL-FLOW-21: the check prints no `deploy job without interruptible: false` line. Run it on the merged configuration (CI Lint `include_merged_yaml=true`) when deploy jobs come through `include` or `extends`. | MUST |
| GL-FLOW-27 | Put `interruptible: true` under `default:` so that build, lint and test jobs can be cancelled. Add it only after GL-FLOW-26 holds for every deploy-class job in the merged configuration, including included and component jobs. | The default is `false`. One started unmarked job freezes the whole superseded pipeline under `conservative`, so nothing is saved. | See block GL-FLOW-27: `interruptible: true` sits under `default:`. The GL-FLOW-21 check on the merged configuration prints no `deploy job without interruptible: false` line (a `(lock-only jobs are exempt)` line is read, not fixed). | SHOULD |
| GL-FLOW-28 | Give each shared deploy target one `resource_group:` key, used by every job and pipeline that changes that target. Never key a shared target by ref, MR, pipeline or job (`$CI_COMMIT_REF_SLUG`, `$CI_MERGE_REQUEST_IID`, `$CI_PIPELINE_ID`, `$CI_JOB_ID`). | `$CI_PIPELINE_ID` is also a persisted variable, and the docs say a `resource_group` expands in GitLab, which does not support persisted variables there ([where variables can be used](https://docs.gitlab.com/ci/variables/where_variables_can_be_used/), read 2026-12-11): the key reads empty or fails, so key a per-pipeline group by `$CI_PIPELINE_IID` (one public project does, with a comment saying why). A group makes its jobs "mutually exclusive across different pipelines for the same project", and each key is its own lock. The second deploy showed `waiting_for_resource` until the first ended. A per-ref key gives each ref its own lock, so two refs deploy to one target at once. A ref-keyed group is correct when the rules or the script confine the shared mutation to one ref: one project keys by `$CI_COMMIT_REF_SLUG` on purpose, because only the default-branch run pushes `:latest` and merge-request runs build without pushing, and one shared key would queue every MR behind the default-branch build (2026-12-11). `resource_group` never cancels anything; only auto-cancel removes a superseded waiter. | See block GL-FLOW-28. A hit is a finding when the target is shared. A per-branch review environment is its own target, and so is a target provisioned for one pipeline or ref (a test cluster named by `$CI_PIPELINE_ID`), so those hits are not findings: the key serialises only that ref's own runs. A job that pushes an image, runs `release:` or calls `git push` is not lock-only, whatever its key: `gljobs.awk` no longer prints the exempt note for it. | MUST |
| GL-FLOW-29 | Give every job that changes a shared target `rules:` that name the refs allowed to run it: the default branch (`$CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH`) and tags (`$CI_COMMIT_TAG`). An MR pipeline may run it only as `when: manual`, with a comment that names the apply-before-merge intent. Never rely on `workflow:rules` to keep MR pipelines away from a deploy. Never select the ref by commit text (GL-FLOW-67). In a component the same shape is a SHOULD: the default of the `rules` input carries the guard, or the README names it. | The MR-mode block of GL-FLOW-03 gave one pipeline per commit, and every one of those MR pipelines ran the rule-less `deploy` job with MR code. With push and MR pipelines both running, one SHA deployed twice, one after the other. GL-SEC-05 owns the credential half (protected refs, no MR pipelines for a job that holds a credential). This rule covers deploys that hold no credential the pipeline can see. | In the GL-FLOW-21 check output, read each `deploy job without default-branch or tag rule` line (a rule that tests `$CI_COMMIT_REF_PROTECTED` or compares `$CI_COMMIT_BRANCH` with a variable such as `$DEV_BRANCH` counts as a guard, and rules that come through `!reference` print a read line instead, and a rule that tests a variable that `workflow:rules` sets, such as a pipeline type, ends in `(rules test a variable ...: read workflow:rules)`: prove it with the GL-FLOW-19 matrix). Three kinds pass on reading: a job that only locks and changes nothing (a plan job), a manual MR job with an intent comment, and a credential job that carries the GL-SEC-05 rules. The GL-FLOW-19 matrix shows no deploy job selected without `when: manual` in an MR row. | MUST |
| GL-FLOW-30 | Choose each group's `process_mode` through the API (`PUT /projects/:id/resource_groups/KEY`), and record the choice in the README. Use `oldest_first` for tag or release deploys, where no version may be skipped. Keep `unordered`, or use `newest_ready_first`, for idempotent branch deploys. When a parent and its child need the same group, put `resource_group` on the parent's trigger job, with `strategy: mirror`, not in the child. | Process modes are set through the API only [GL-F26]. The default is `unordered`, and the `PUT` was measured to take effect. With `conservative` auto-cancel on one ref, the queue held one waiter (4 commits gave 2 deploys, the first and the last), so the mode matters across refs, tags and manual reruns. The `newest_*` modes require idempotent jobs. A parent and child that both need one group deadlock under `oldest_first`. The run order per mode was not measured. | See block GL-FLOW-30. The list matches the README. The second command, run on a child file `CHILD` that the GL-FLOW-22 list names, prints nothing for a group that its parent also uses. | SHOULD |
| GL-FLOW-62 | A job that pushes a commit or tag back to the repository with a token that starts pipelines (a project or personal access token, not `CI_JOB_TOKEN`, GL-SEC-06) carries a loop guard: `git push -o ci.skip`, or rules that exclude the bot's own commit (`changes:` on a file the push does not touch, or a message or author test). Give the pushing token push access to the target branch and nothing broader. | A push made with a token that starts pipelines starts a pipeline on the new commit, and that pipeline runs the same job. Three public projects push from CI: one with `-o ci.skip`, one guarded by `changes: RELEASE_NOTES.md`, and one component (`migrate-diff`) with no guard visible in the file (2026-12-11). The loop is argued from GL-SEC-06's counterpart (a job-token push starts none), not run here. | See block GL-FLOW-62: lists each `git push` in a script. Read each for `ci.skip`, a `changes:` guard or a rule that excludes the bot. | SHOULD |
| GL-FLOW-64 | A deploy-class job fails when its rollout check fails. Never end the wait or verify command with `\|\| true`, never move its exit status into a file that nothing reads, and never give the check `allow_failure: true`. | The wait is the deploy gate: with the failure swallowed, a rollout that never became healthy reports a green pipeline. Observed in one project (2026-12-11): `argocd app wait ... \|\| true` in the deploy job, and the sync exit code written to `/tmp/sync_exit` and not read. The GitHub twin is GHA-FLOW-61. | See block GL-FLOW-64: prints each wait, rollout, sync or verify command that ends in `\|\| true`. Read each, and read the job for an `allow_failure: true` on the check. | SHOULD |
| GL-FLOW-66 | A `curl` that uploads or posts in a publish or release job (`--upload-file`, `-T`, `-X PUT`, `-X POST`, `--request POST`) carries `--fail` or `--fail-with-body`, or checks `%{http_code}`. | Without it curl exits 0 on an HTTP error: measured with curl 8.5.0 against a local server (2026-12-11), an upload answered 501 exits 0 and the same call with `--fail-with-body` exits 22. A refused package upload (401, 403, 500) then leaves a green job, and a later `release_create` links to a package that is not there. Observed in one public project: about 25 `curl --header "JOB-TOKEN: ..." --upload-file` lines with no `--fail` before a release job. GL-CAT-02 asks the flag for a jobs-API read, GL-GATE-09 for the lint call. | See block GL-FLOW-66: prints each uploading or posting `curl` with no fail flag. Read a hit that writes `%{http_code}` and tests it. | SHOULD |
| GL-FLOW-67 | Never authorise a release, deploy or publish by commit title, commit message, MR title or branch name (`$CI_COMMIT_TITLE =~ /^Release .../`, `$CI_COMMIT_MESSAGE =~ /\[release\]/`). Use a protected tag, a protected-branch rule, a manual job on the default branch or an input. | Whoever may push to the branch writes the text, so wording a commit starts the build chain. Observed in one public project (2026-12-11): a default-branch rule `$CI_COMMIT_TITLE =~ /^Release [0-9]+\.[0-9]+\.[0-9]+$/` sets a rehearsal variable and starts the prerelease jobs on its own. The title is not authorisation: GL-FLOW-29 names refs, this row names text. The GitHub twin is GHA-FLOW-64. Not run. | See block GL-FLOW-67: lists each rule that tests a commit or MR text variable. Read each for a release, deploy or publish job behind it. | SHOULD |

```sh
# GL-FLOW-25: the auto-cancel value; conservative, or a comment that gives the reason
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e 'on_new_commit:' --
# GL-FLOW-27: the default block and every interruptible line; true sits under default:
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e '^default:' -e '^[[:space:]]+interruptible:' --
# GL-FLOW-62: pushes from a job; each needs a loop guard
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'git[[:space:]]+push' --
# GL-FLOW-64: a wait, rollout or sync command whose failure is swallowed
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(wait|rollout|sync|verify)[^#]*([|][|][[:space:]]*(true|:)|;[[:space:]]*true)' --
# GL-FLOW-66: an uploading or posting curl with no fail flag; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'curl[^#|]*(--upload-file|[[:space:]]-T[[:space:]]|-X[[:space:]]*(PUT|POST)|--request[[:space:]]+(PUT|POST))' -- | grep -v -E -e '--fail|[[:space:]]-[A-Za-z]*f[A-Za-z]*[[:space:]]'
# GL-FLOW-67: a rule that reads commit, MR or branch text; read each hit for a release, deploy or publish behind it
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'if:[^#]*CI_(COMMIT_(TITLE|MESSAGE|DESCRIPTION)|MERGE_REQUEST_TITLE)' --
# GL-FLOW-28: resource groups keyed by ref, MR, pipeline or job
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+resource_group:.*(CI_COMMIT_REF|CI_COMMIT_BRANCH|CI_MERGE_REQUEST|CI_PIPELINE_ID|CI_JOB_ID)' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-FLOW-25: the project setting; prints enabled
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -r .auto_cancel_pending_pipelines
# GL-FLOW-30: each group and its process mode
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/resource_groups" | jq -r '.[] | "\(.key) \(.process_mode)"'
# GL-FLOW-30: one child file CHILD; prints nothing for a group the parent also uses
grep -n -H -E -e '^[[:space:]]+resource_group:' -- "$CHILD"
```

## Timeout and Retry

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-31 | Set `default: timeout:`, and an explicit `timeout:` on every deploy-class job. Size each at about twice the p95 of recent green runs. Starting values: lint or gate 10 minutes, unit tests 30, multi-OS or multi-arch leg 45, deploy 15. A value above 60 minutes carries a comment that names the measured p95. Write the value in words (`15 minutes`). | The effective limit is the smaller of the runner `maximum_timeout` and the job timeout, or the project timeout when the job sets none [GL-F23]. Measured: a job `timeout` of 70 s beat a shorter 40 s project timeout and ran 71 s, and a runner `maximum_timeout` of 30 s capped both with no warning. A hung deploy can hold its `resource_group` for an hour. SHOULD, not MUST: the 60-minute project default already bounds every job, unlike GitHub's 360 minutes, and the official OpenTofu component sets no `timeout:` anywhere. | See block GL-FLOW-31. `timeout:` sits under `default:`. The GL-FLOW-21 check prints no `deploy job without timeout` line. | SHOULD |
| GL-FLOW-32 | Write `retry` only as the map `{max: 1 or 2, when: [...]}`. Draw the `when` values from this list: `runner_system_failure`, `runner_interrupted`, `runner_external_dependency_failure`, `scheduler_failure`, `api_failure`. `script_failure` is allowed only on a non-test job, with a comment that names the transient network step it retries. `retry: 0` is allowed: it disables an inherited retry, and a scanner job wants it. Never write a bare `retry: N` (N of 1 or more), `when: always`, `unknown_failure`, `runner_configuration_error`, any timeout or stuck value (`job_execution_timeout`, `stuck_or_timeout_failure`, `server_timeout_*`, `no_updates_*`, `stuck_pending_*`), or `max` above 2. | Measured, with run counts that include the first attempt: a bare `retry: 2` ran `exit 1` 3 times. A bare `retry: 1` retried a bad image tag, which cannot pass on retry, recorded as `runner_configuration_error`. Runner 19.6.0 recorded a timeout it detected as `job_execution_timeout`, and `server_timeout_running`, the documented replacement, did not match it. CI Lint rejects `max: 3` and unknown values, and warns on the legacy values (deprecated 19.1, removed 20.0 [GL-F24]). Retrying a test hides a flaky test and multiplies its cost. Retrying a timeout doubles the time burned. The five allowed values are infrastructure failures by their documented text; none could be triggered locally, so no positive match was observed. `stuck_or_timeout_failure` is the one timeout value with a measured exception (SHOULD, not MUST): one public project retries it only on hosted macOS runners, with `timeout: 45 minutes` and a link to a GitLab support article about runners stuck "preparing the instance"; the value covers a hung job as well as a stuck start, so it is accepted only with a job `timeout:` under 60 minutes and a comment that names the stuck start (observed once, not measured). `gljobs.awk` prints it as a read line. The `script_failure` exception exists because a public component retries a registry download for a stated reason: network failures inside a script are recorded as `script_failure`. | See block GL-FLOW-21: every `bare retry` and `retry max over 2` line is a finding, including one under `default:` (the line names the retry key itself). A `retry when value outside the allow-list` line passes only for `script_failure` on a non-test job with the comment, and a `retry on stuck_or_timeout_failure` line passes only with the timeout and the comment above. See block GL-FLOW-32: the grep prints nothing and the CI Lint `.warnings` hold no "deprecated `when` value". | MUST |
| GL-FLOW-33 | Put no `retry` on a deploy-class job. If a deploy flakes, make it idempotent and rerun it by hand. | An automatic second attempt re-enters a half-applied deployment. This is argued, not measured. The docs require idempotence only for the `newest_*` process modes. | In the GL-FLOW-21 check output, no `deploy job with retry` line. | CONSIDER |
| GL-FLOW-60 | A `retry:when` list that names `runner_system_failure` also names `runner_external_dependency_failure` and `runner_interrupted`. | GitLab 19.1 moved image-registry and DNS failures from `runner_system_failure` to `runner_external_dependency_failure`, and runner restarts to `runner_interrupted` [GL-F25]. Measured on CE 19.6.3: an unresolvable image wrote `runner_external_dependency_failure`. A pre-19.1 retry rule therefore stops catching registry outages with no error. On a pre-19.1 server the extra names are unknown values, so check the target version. GL-FLOW-32 governs every other value. | See block GL-FLOW-60. Both commands print nothing. | SHOULD |

```sh
# GL-FLOW-31: the default block and every timeout line; timeout sits under default:
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' | xargs -0 -r grep -n -H -E -e '^default:' -e '^[[:space:]]+timeout:' --
# GL-FLOW-32: timeout and stuck reasons in any retry list; prints nothing, or the stuck_or_timeout_failure line to read
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e 'stuck_or_timeout_failure|job_execution_timeout|server_timeout_' --
# GL-FLOW-60: a list with runner_system_failure and no runner_external_dependency_failure
sh "$CHECKS"/gl_files.sh scripts | HAS='runner_system_failure' LACKS='runner_external_dependency_failure' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GL-FLOW-60: a list with runner_system_failure and no runner_interrupted
sh "$CHECKS"/gl_files.sh scripts | HAS='runner_system_failure' LACKS='runner_interrupted' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-FLOW-32: CI Lint warnings; none names a deprecated when value
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/ci/lint?content_ref=$BRANCH&dry_run=true&dry_run_ref=$REF" | jq -r '.warnings[]'
```

## Tag Releases

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-FLOW-50 | A tag release pipeline runs an `ancestry` job in a stage before the `release:` job. The job sets `GIT_DEPTH: "0"`, fetches the default branch explicitly with `git fetch origin "+refs/heads/$CI_DEFAULT_BRANCH:refs/remotes/origin/$CI_DEFAULT_BRANCH"`, and then runs `git merge-base --is-ancestor "$CI_COMMIT_SHA" "origin/$CI_DEFAULT_BRANCH" \|\| exit 1`. A job that runs on a tag never reads `$CI_COMMIT_BRANCH`. A project whose own pipeline creates the tag, from a default-branch commit, does not need the job: the tag then cannot name an unmerged commit, unless someone may also push tags by hand. Protecting the tag narrows who may push it and proves nothing about the commit, so it is not the equivalent. A `git branch --remotes --contains "tags/$TAG" \| grep "$CI_DEFAULT_BRANCH"` test is a substring match (`main-old` matches `main`), and one that ends in `exit 0` skips the job, not the release: use `merge-base --is-ancestor` and fail. A release made by `curl POST /releases` with the job token is a release job here too. In the four tag-release trees measured, none carried an ancestry job (one created its tags in the pipeline). | A tag filter and a `$CI_COMMIT_TAG` rule select by name only, so anyone who may push a tag can release an unmerged commit. `CI_COMMIT_BRANCH` is not available in tag pipelines. A new project clones at depth 20 (as of 2026-12). The logic was measured under gitlab-ci-local 4.78.0: `v9.9.9` on a feature commit failed, and the release job never ran. The fallback chain `git fetch --depth=0 \|\| git fetch --unshallow` always fails: `--depth=0` is rejected, and `--unshallow` on a complete clone is rejected (git 2.43.0, both exit 128). The explicit refspec fetch also avoids depending on the refspecs of a tag pipeline, which are undocumented. The run on a real runner was not measured. | See block GL-FLOW-50. The first two commands print nothing. Reading: the `ancestry` job is in an earlier stage, or listed in the release job's `needs:`. `CI_COMMIT_BRANCH` appears in no job whose rules test `CI_COMMIT_TAG`. | MUST |
| GL-FLOW-63 | Never hard-code a date in `GIT_CLONE_EXTRA_FLAGS` (`--shallow-since=2026-10-14`) so that `git describe` finds a tag. Set `GIT_DEPTH: "0"` for the one job that needs history, or fetch the tags it needs. | A hand-kept date has to move with every tag. When the last tag ages out of the window, `git describe` degrades the build version with no error. Observed in one public project (2026-12-11); a time bomb by reasoning, not run. | See block GL-FLOW-63: prints nothing. | CONSIDER |

```sh
# GL-FLOW-50: a file with a release job (a release: key or a /releases API call) and no is-ancestor test
sh "$CHECKS"/gl_files.sh pipeline | HAS='^[[:space:]]+release:|/releases([^A-Za-z_]|$)' LACKS='is-ancestor' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GL-FLOW-50: a file with a release job and no full clone depth
sh "$CHECKS"/gl_files.sh pipeline | HAS='^[[:space:]]+release:|/releases([^A-Za-z_]|$)' LACKS='GIT_DEPTH:[[:space:]]*"?0"?' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GL-FLOW-50: branch and tag conditions side by side; no job that tests the tag reads the branch
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -n -H -E -e 'CI_COMMIT_BRANCH' -e 'CI_COMMIT_TAG' --
# GL-FLOW-63: a hand-kept shallow date (prints nothing)
sh "$CHECKS"/gl_files.sh pipeline | xargs -0 -r grep -n -H -E -e 'shallow-since' --
```

## Wrong and Right

```yaml
# GL-FLOW-15: wrong, pipeline creation fails when rules remove build
test:
  needs: [build]
# GL-FLOW-15: right
test:
  needs:
    - job: build
      optional: true
```

```yaml
# GL-FLOW-21: wrong, the trigger job is green once the child exists
child:
  trigger:
    include: child.yml
# GL-FLOW-21: right
child:
  trigger:
    include: child.yml
    strategy: mirror
```

```yaml
# GL-FLOW-22: wrong, the child never sees merge_request_event and loses every job
child-test:
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
# GL-FLOW-22: right
child-test:
  rules:
    - if: $CI_PIPELINE_SOURCE == "parent_pipeline"
```

```yaml
# GL-FLOW-28: wrong, each ref gets its own lock on one target
deploy:
  resource_group: $CI_COMMIT_REF_SLUG
# GL-FLOW-28: right
deploy:
  resource_group: production
```

```yaml
# GL-FLOW-32, GL-FLOW-60: wrong, retries a test and every failure type
test:
  retry: 2
# GL-FLOW-32, GL-FLOW-60: right, infrastructure failures only, with the full set of names
image-pull:
  retry:
    max: 1
    when:
      - runner_system_failure
      - runner_external_dependency_failure
      - runner_interrupted
```

```yaml
# GL-FLOW-50: right, the ancestry job fetches the default branch itself; the image is an example host
ancestry:
  stage: verify
  image: registry.example.com/tools/git:2.47.2
  variables:
    GIT_DEPTH: "0"
  rules:
    - if: $CI_COMMIT_TAG
  script:
    - git fetch origin "+refs/heads/$CI_DEFAULT_BRANCH:refs/remotes/origin/$CI_DEFAULT_BRANCH"
    - git merge-base --is-ancestor "$CI_COMMIT_SHA" "origin/$CI_DEFAULT_BRANCH" || exit 1
release:
  stage: release
  needs: [ancestry]
  rules:
    - if: $CI_COMMIT_TAG
```

## What Agents Get Wrong Here

1. **Habits from other CI systems and stale training data.** It adds `retry: 2` "for flaky tests", copies `when: [runner_system_failure, stuck_or_timeout_failure]` from an old docs example, writes GitHub's `concurrency:` or `cancel-in-progress:`, expects `resource_group` to cancel the older deploy, and writes `strategy: depend` from older tutorials. Check: the GL-FLOW-21 and GL-FLOW-32 checks, the GL-FLOW-28 grep.
2. **Assuming composition inherits.** It copies the parent's `workflow:rules` or `merge_request_event` test into a child file, uses `forward: yaml_variables: false` to send fewer variables, and misses that `default: interruptible: true` also reaches deploy jobs and component jobs. Check: the GL-FLOW-22 grep, the GL-FLOW-21 check on the merged configuration.
3. **Assuming a result reaches the merge gate.** It triggers a child without `strategy`, and nests a third child level whose failure never surfaces. Check: the GL-FLOW-21 check, the GL-FLOW-20 settings read.
4. **A default that looks complete.** It leaves the checkout at the default depth next to an ancestry check, keeps clone depth 20, and trusts a tag filter as proof that a tag is reviewed. Its ancestry test is fail-open: `is-ancestor ...; [ $? -eq 1 ]` passes on exit 128. Check: the GL-FLOW-50 commands, and one run of the job on a planted branch tag.
5. **Plausible but wrong literals.** It migrates `job_execution_timeout` to `server_timeout_running` to keep retrying timeouts, writes `retry: 3`, and writes `needs: [{pipeline: $CI_PIPELINE_ID}]`. Check: the GL-FLOW-32 and GL-FLOW-24 blocks.
6. **Trusting a local green.** It cites gitlab-ci-local as proof of `timeout`, `retry`, `interruptible`, `auto_cancel` or `resource_group`. It ran 20 s under `timeout: 5 seconds` and made one attempt under `retry: 2`. It also prints `PASS` on a `needs` creation failure. Check: a hosted pipeline id or a CI Lint dry run (GL-GATE-11).
7. **Treating `needs` as harmless.** It adds `needs: [build]` while `build` has `rules`, and adds `needs` and `dependencies` together. Check: GL-FLOW-15 reading plus the dry run, the GL-FLOW-16 grep.
