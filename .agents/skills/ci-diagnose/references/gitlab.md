# ci-diagnose on GitLab CI/CD

Commands for each class of the `ci-diagnose` classification table, the status and `failure_reason`
vocabulary, and the measured `glab` traps. All commands are GET reads unless the heading says
"needs a grant". Measured on a GitLab CE 19.6.3 server with runner 19.6.2 and glab 1.138.0. The
gitlab.com 19.7 behaviour was not measured (as of 2026-12, [GL-F48]).

Contents: [Variables](#variables) · [Status vocabulary](#status-and-failure_reason-vocabulary) ·
[Commands by class](#commands-by-class) · [GraphQL](#graphql-queries) · [CI Lint](#ci-lint-dry-run) ·
[Retry semantics](#retry-semantics) · [Debug trace](#debug-trace) · [Tool traps](#tool-traps) ·
[Needs a grant](#needs-a-grant) · [Limits](#limits-as-of-2026-12)

## Variables

```sh
GL_API=https://gitlab.example.com/api/v4   # the instance API root; on a plain-HTTP host also set API_PROTOCOL=http for glab
ID=1234                                    # the project id
PID=5678                                   # the pipeline id (global)
IID=91                                     # the project-scoped pipeline iid: .iid of GET projects/$ID/pipelines/$PID
JOB=9012                                   # the job id
REF=main                                   # the ref the pipeline ran on
# GL_TOKEN: a project access token, role Developer, scope read_api (GL-GATE-13). Never CI_JOB_TOKEN, never an api-scope token.
```

Read the server version first (P16). It decides which `failure_reason` values exist:

```sh
curl -s --fail-with-body -H "PRIVATE-TOKEN: $GL_TOKEN" "$GL_API/version"
```

Without a token the call answers `{"message":"401 Unauthorized"}`, and so does `/metadata` (gitlab.com,
2026-12-11). Write `did not run: GET /version, 401 anonymous` and `reason vocabulary version
unknown` in the evidence block. The `/help` page names only the edition. Every `failure_reason`
below is then a hint to check against the trace text.

### No `glab`, no token

A public project answers these anonymously (gitlab.com, 2026-12-11). `P` is the URL-encoded project
path, `A` the API root. A private project answers 401: write `did not run: <step>, no token`.

```sh
A=https://gitlab.com/api/v4; P=gitlab-org%2Fcli
curl -s "$A/projects/$P/pipelines/$PID" | jq '{id, iid, status, sha}'
curl -s "$A/projects/$P/pipelines/$PID/jobs?per_page=100&include_retried=true" | jq -c '.[] | {id, name, status, failure_reason, sha: .pipeline.sha}'
curl -s "$A/projects/$P/pipelines/$PID/bridges?per_page=100" | jq -c '.[] | {name, status, failure_reason, downstream: .downstream_pipeline.id}'
curl -sL "https://gitlab.com/gitlab-org/cli/-/jobs/$JOB/raw" > "$SCRATCH"/job.log   # the route answers 302 to a CDN: -L is required
```

`GET /projects/:id/jobs/:job/trace` answers 401 anonymously, so use the `/-/jobs/ID/raw` route.

## Status and failure_reason vocabulary

| Where | Value | Meaning for the diagnosis |
|---|---|---|
| pipeline | `failed` with `config_error` | created dead: 0 jobs, REST `yaml_errors: null`. Read GraphQL `errorMessages` |
| pipeline | `manual` | a blocking manual job holds the pipeline. The docs say "blocked"; the API value is `manual` |
| pipeline | `skipped` | no job ran. A pipeline whose only job is an optional manual job is `skipped` |
| pipeline | no row | `filtered_by_rules` and `filtered_by_workflow_rules` pipelines are never stored |
| job | `pending` | queued. GraphQL `stuck: true` means no matching runner. Later `stuck_pending_*` |
| job | `waiting_for_resource` | a `resource_group` holder runs. Read `upcoming_jobs` |
| job | `script_failure` | the script exited non-zero. Network failures inside a script land here too |
| job | `job_execution_timeout` | runner-enforced timeout. A 1-minute `timeout` failed after 62.8 s with it |
| job | `server_timeout_running`, `server_timeout_canceling` | server-side timeout (`timeout` plus 15 minutes server-side) |
| job | `no_updates_running` | 30 minutes without an update from the runner |
| job | `runner_system_failure`, `runner_interrupted`, `scheduler_failure`, `api_failure` | infrastructure |
| job | `runner_external_dependency_failure` | image pull and DNS failures, since 19.1 [GL-F25]. An unresolvable image wrote it on CE 19.6.3 |
| job | `runner_configuration_error` | a bad configuration, such as an image tag that does not exist. Deterministic: never retry. A registry credential fault (`unauthorized: HTTP Basic: Access denied`) was written under it too: read the trace before you call it a pipeline defect |
| job | `unknown_failure` | what a bridge carries under both `strategy: mirror` and `depend` on 19.6.3 |
| bridge | `insufficient_bridge_permissions` | the bridge could not create the child (`downstream_pipeline: null`, empty job list on gitlab.com). Deterministic: never retry. The cause sits in the bridge's own reason and the downstream project's permissions |
| job | `canceled` (status) | `failure_reason` is `null`: see the Cancelled row |
| job | `stuck_or_timeout_failure` | historical since 19.0. An 18.x server writes it |

- The server keeps two aliases only: `stuck_or_timeout_failure` matches the four stuck and
  no-update reasons, and `job_execution_timeout` matches `server_timeout_running` and
  `server_timeout_canceling`. No alias exists for `runner_system_failure`. The 19.6.3 reason enum
  has 58 values (as of 2026-12, [GL-F25]).
- The reason depends on the daemon's message, not only on the class. On gitlab.com an image pull
  that failed with HTTP 404 was `runner_system_failure`, although the 19.1 split says image pull
  failures move to `runner_external_dependency_failure` or `runner_configuration_error`
  (2026-12-11, gitlab-runner job 18881080178). Classify by the trace text and use the reason as
  a hint.
- Read the reason from the job: `glab ci get -d` prints it. Quote the value verbatim.

## Commands by class

Set `PID` from `glab ci get` or the pipeline URL. `glab api` has no `--jq`: pipe to `jq`.
The GraphQL query below needs the project-scoped `IID` instead: it is the `.iid` field of
`GET projects/$ID/pipelines/$PID`.

| Class | First command | Then |
|---|---|---|
| Never ran | `glab ci lint --dry-run --ref "$REF"` at a desk, or the CI Lint dry run below | there is no pipeline row to read. Read `workflow:rules` and `rules` at the SHA, and fill the context matrix of GL-FLOW-19 |
| Created dead | the GraphQL `errorMessages` query below | the CI Lint dry run for the ref gives the same cause. REST `yaml_errors` stays `null` |
| Fork hold | none | not measured. Fork merge-request pipelines were not studied |
| Queued or stuck | `glab ci get -d` | the GraphQL `stuck` field, then `GET /runners` and compare each runner's tags with the job's `tags:`. Under 1 hour it is queueing |
| Waiting on a gate | `glab ci status --fail-on-manual blocking` | `GET /projects/$ID/resource_groups/$KEY/upcoming_jobs` for `waiting_for_resource` |
| Red step | `glab ci trace "$JOB"` | the job's `failure_reason` comes first, then the lines before the end of the `step_script` section (command below), never the last 20 lines of the file |
| Timeout | `glab ci get -d` | compare the job's `duration` with its `timeout:`. The project timeout default is 60 minutes and a runner `maximum_timeout` caps every job [GL-F23] |
| Cancelled (other) | `glab ci get -d` | `canceled` jobs carry `failure_reason: null`. Look for a failed job in an earlier stage or `needs` parent beside them (observed: 5 `canceled` jobs beside one failed `govulncheck`). Then read `workflow:auto_cancel` and `interruptible` in the config, a newer pipeline on the ref, and `user` of `GET /projects/$ID/jobs/$JOB` (the last three are unmeasured) |
| Infrastructure | `glab ci trace "$JOB"` | the reason names the class: `runner_*`, `api_failure`, `scheduler_failure` |
| Downstream | `glab api "projects/$ID/pipelines/$PID/bridges"` | follow `downstream_pipeline.id` and read that pipeline's jobs. A bridge with `downstream_pipeline: null` has no child: its own `failure_reason` is the cause |
| Skipped | the lint dry run for each `source` | a job that `rules` removed is absent. A job `skipped` by `needs` shows a skipped dependency |
| Required check never reports | the lint dry run for the MR's `source` | the merge is blocked with no pipeline when `workflow:rules` matched nothing or `changes` removed every job (GL-FLOW-20, HTTP 405 `ci_must_pass`) |
| Flaky | `glab api "projects/$ID/pipelines/$PID/jobs?include_retried=true"` | the same job name with several rows on one SHA |
| Slow | `glab api "projects/$ID/pipelines/$PID/jobs"` | the job fields `queued_duration` and `duration` |

Commands that pipe to `jq`. A list holds 20 rows by default, so every list passes `per_page=100`
(gitlab-foss pipeline 3186260203: 20 rows without it, 42 with it, `x-total: 42`). The job count of
step 2 is the `x-total` header or the length of the paginated list.

```sh
glab api "projects/$ID/pipelines/$PID/bridges?per_page=100" | jq '.[] | {name, status, failure_reason, downstream: .downstream_pipeline.id}'
glab api "projects/$ID/pipelines/$PID/jobs?per_page=100&include_retried=true" | jq '.[] | {id, name, status, failure_reason, sha: .pipeline.sha}'
glab api "projects/$ID/pipelines/$PID/jobs?per_page=100" | jq '.[] | {name, queued_duration, duration}'
glab ci get -d
```

The cause of a failed script is the end of the `step_script` section. An artifact upload or an
`after_script` section follows it, so the last lines of the file hold none of it (gitlab-org/cli
job 18870627894: the cause sat 25 lines above `ERROR: Job failed`). This strips colour codes and
prints the 15 lines before the section end, or the last 20 lines when the log has no such section.
Widen the window to the section start when the 15 lines hold no error:

```sh
awk '{ gsub(/\033\[[0-9;]*[A-Za-z]/, ""); l[NR] = $0 }
     /section_end:[0-9]+:step_script/ { e = NR }
     END { s = e ? e - 15 : NR - 20; if (s < 1) s = 1
           for (i = s; i <= (e ? e - 1 : NR); i++) print l[i] }' "$SCRATCH"/job.log
```

`glab ci get` on a parent pipeline printed an empty job table when only a bridge failed. Descend
through the bridge before you read the job list.

## GraphQL queries

`glab api graphql` carries the query. Replace `IID` with the pipeline's project-scoped `iid`: the
global pipeline id answers `{"pipeline":null}` (gitlab-org/cli: `iid: "3183949076"` returned null,
`iid: "21090"` returned the pipeline). The query answers anonymously on a public project and also
lists `canceled` jobs. The field names are the ones measured on CE 19.6.3. When a
server answers with a schema error, quote that error in the evidence block and fall back to the CI
Lint dry run.

```sh
glab api graphql -f query='query { project(fullPath: "example-org/example-repo") { pipeline(iid: "IID") { status errorMessages { nodes { content } } jobs { nodes { name status stuck } } } } }'
```

## CI Lint dry run

Static lint is not evidence of a valid pipeline. `glab ci lint FILE` printed "valid" for both
measured creation failures: `needs` on a rule-removed job, and a `workflow:rules` drop. Only the
dry run with a ref caught them.

```sh
curl -s --fail-with-body -H "PRIVATE-TOKEN: $GL_TOKEN" "$GL_API/projects/$ID/ci/lint?dry_run=true&dry_run_ref=$REF&include_jobs=true&include_merged_yaml=true"
```

- Never omit `dry_run_ref`: it defaults to the default branch (GL-GATE-09).
- A dry run counts only when `merged_yaml` is non-null and `jobs` is non-empty. An anonymous call
  or an unknown ref answered `{"valid":true,"errors":[],"merged_yaml":null,"includes":null,"jobs":[]}`
  on gitlab.com (gitlab-org/cli, ref `no-such-ref-xyz`), a false "valid". Otherwise write `did not
  run: CI Lint dry run, no token (valid:true with null merged_yaml)`. Whether a project answers 401
  or a false `valid` differs per project, so the Developer `read_api` need holds only sometimes.
- A dry run simulates a push or tag to the ref you name. It cannot simulate a merge request: the API
  refused a merge-request ref. Fill the merge-request rows of the GL-FLOW-19 matrix by reading the
  rules. A "CI Lint passed" claim names the ref type it simulated (GL-GATE-11).
- `CI_JOB_TOKEN` never works for this call: the server treats it as anonymous (GL-GATE-13).
- `glab ci lint` is a desk tool. Always pass `--dry-run --ref "$REF"`. It exits 1 for invalid YAML,
  401, 403, 404, a missing file and an unreachable host alike, so read its message before you call
  exit 1 a YAML defect (GL-GATE-14).

## Retry semantics

- A GitLab retry of a job kept the SHA, the stored job definition and the pipeline variables after
  a fix commit had landed. The retry of a job re-ran the v1 script with the old variable. A new
  pipeline (`glab ci run -b "$REF"`) did not inherit the variables: pass them again.
- A retry of a bridge replaces the downstream pipeline (pipeline 9 became 19). Record the old id
  first.
- `retry` on a pipeline with no failed jobs is a no-op.
- Compare `sha` across the rows of one job name before you call a failure flaky (step 8 of the
  skill).

## Debug trace

`CI_DEBUG_TRACE` is forbidden by GL-SEC-09. It printed an unmasked project variable in clear on CE
19.6.3. The one exception is a throwaway private project, with human approval and the log deleted
afterwards. The `ci-diagnose` reproduction ladder skips this rung otherwise. The documentation for
the variable moved to the `variables_troubleshooting` page (as of 2026-12).

## Tool traps

| Trap | What to do (glab 1.138.0, as of 2026-12) |
|---|---|
| `glab ci view` | needs a TTY. Never run it headless |
| `glab api` has no `--jq` | pipe the output to `jq` |
| plain-HTTP host | set `API_PROTOCOL=http` |
| `glab ci status` exits 0 on a pipeline held in `manual` | use `--fail-on-manual blocking`: it prints `Manual jobs that did not run:` and exits 1 (GL-FLOW-61) |
| `--fail-on-manual all` | exits 1 on a green pipeline that has an optional manual job. Wrong for a gate |
| `glab ci get --with-variables` | needs Maintainer. Its values stay out of every report |
| `glab ci lint` without `--dry-run --ref` | a static answer; `--ref` is ignored without `--dry-run`. See CI Lint above |
| `gitlab-ci-local` `PASS` | printed `PASS` on a `needs` creation failure and on a 1-minute `timeout`. Local only (GL-GATE-11) |

A script that waits on a pipeline and then acts on the result (release, deploy, verify) calls
`glab ci status --fail-on-manual blocking` and treats exit 1 with a manual job listed as "waiting
for a human", never as done or failed (GL-FLOW-61). Measured on self-managed CE only.

## Needs a grant

State-changing calls. The skill proposes them in `Next:` and runs one only under a grant (step 12).

| Call | Effect to record first |
|---|---|
| `glab ci retry "$JOB"` | re-runs one job on the stored definition and variables |
| `glab ci run -b "$REF"` | starts a new pipeline; variables are not inherited |
| retry of a bridge | replaces the downstream pipeline; record its id |
| any `POST`, `PUT` or `DELETE` through `glab api` or `curl` | never part of a diagnosis |

At most one retry per job per SHA. A second red is a real failure. For `retry:when` lists in a
pipeline, the values come from GL-FLOW-32 and GL-FLOW-60, never from this table.

## Limits (as of 2026-12)

These limits carry no row in `references/facts.md` of the reference skill, except where a fact ID
is given. Each cites its source.

| Fact | Value | Source |
|---|---|---|
| `failure_reason` enum | 58 values (19.6.3); `stuck_or_timeout_failure` historical only since 19.0 | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/yaml/_index.md |
| 19.1 reason split | image pull and DNS failures move to `runner_external_dependency_failure` or `runner_configuration_error`; `job_execution_timeout` deprecated in `retry:when`, aliased to `server_timeout_*` [GL-F25] | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/yaml/_index.md |
| stuck thresholds | pending 1 hour (no matching runner), 24 hours (matching runners); 30 minutes with no updates; `timeout` plus 15 minutes server-side | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/jobs/job_troubleshooting.md |
| manual default | job-level `when: manual` has `allow_failure: true`; inside `rules` it has `false` | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/yaml/_index.md |
| `trigger:strategy` | `mirror` since 18.2; `depend` "not recommended"; both bridges `unknown_failure` on 19.6.3 [GL-F19] | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/pipelines/downstream_pipelines.md |
| `retry` | `max` 0 to 2; legacy `when` values deprecated 19.1, removal 20.0 [GL-F24] | https://docs.gitlab.com/update/deprecations/ |
| lint API tokens | GET static and dry run need Developer `read_api`; `CI_JOB_TOKEN` is ignored (CE 19.6.3) | https://docs.gitlab.com/api/lint/ |
| pipeline statuses and retry | a retry is a no-op without failed jobs | https://docs.gitlab.com/api/pipelines/ |
| "pipeline did not run" causes | the documented list | https://docs.gitlab.com/ci/debugging/ |
| `glab ci status` | `--fail-on-manual` semantics | https://docs.gitlab.com/cli/ci/status/ |
