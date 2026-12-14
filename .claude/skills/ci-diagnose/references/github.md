# ci-diagnose on GitHub Actions

Commands for each class of the `ci-diagnose` classification table, the status vocabulary and the
measured tool traps. All commands are GET reads unless the heading says "needs a grant". Set the
variables first. The shell may start fresh between calls, so keep them in `$SCRATCH/env.sh`.

Contents: [Variables](#variables) · [Status vocabulary](#status-vocabulary) ·
[Commands by class](#commands-by-class) · [Reading a log](#reading-a-log) ·
[Attempts and re-runs](#attempts-and-re-runs) · [Debug logging](#debug-logging) ·
[Tool traps](#tool-traps) · [Needs a grant](#needs-a-grant) · [Limits](#limits-as-of-2026-12)

## Variables

```sh
REPO=$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null)   # the clone's own remote; for a run in another repository write owner/name
RUN=1234567890                  # the run id (the number in the run URL)
SHA=0000000000000000000000000000000000000000   # the head SHA of the run
JOB=1234567891                  # the job databaseId, never the number in the browser URL (see Tool traps)
BASE=main                       # the PR base branch, or the default branch for schedule and workflow_run
```

`RUN`, `SHA`, `JOB` and `BASE` are examples: replace each with the value of the run under diagnosis
before any command. A 404, or an empty list from an unreplaced value or an empty `REPO`, is not a
finding of the run: say `did not run: <class>, variable unset` and set it.

## Status vocabulary

| Field | Values the diagnosis meets |
|---|---|
| run `status` | `queued`, `in_progress`, `completed`, `pending`, `waiting` |
| run `conclusion` | `success`, `failure`, `cancelled`, `skipped`, `startup_failure`, `action_required` |
| job `status` | `queued`, `in_progress`, `completed`, `waiting` |
| job `conclusion` | `success`, `failure`, `cancelled`, `skipped` |

- `timed_out` is not in the table: it never occurred as a run or job conclusion in 1,600 sampled
  runs, and in six large repositories a query for it returned 0 runs (as of 2026-12, [GHA-F28]). A
  job that hits `timeout-minutes` concludes `cancelled`.
- `stale` and `neutral` were not measured. Name the value verbatim in the report and say so.

## Commands by class

Every row gives the first command, then the follow-up. Filter with `--jq` or pipe to `jq`.

| Class | First command | Then |
|---|---|---|
| Never ran | `gh run list -R "$REPO" -c "$SHA" --all` | `gh workflow list -R "$REPO" --all` shows a `disabled_*` workflow. Read `on:` and the `paths` filter at the SHA |
| Created dead | `gh run list -R "$REPO" --status startup_failure` | run `actionlint` on the workflow file and quote its first error (step 3 of the skill). Take the file at the run's SHA, except for `pull_request_target`, `schedule` and `workflow_run`: those use the base or default branch at run time (`gh api -H 'Accept: application/vnd.github.raw+json' "repos/$REPO/contents/.github/workflows/FILE?ref=$BASE"`). The API reports no cause. A clean actionlint left the measured cli/cli `startup_failure` unexplained: read the callee `permissions:` of each called reusable workflow against the caller job's grant, then whether the callee is reachable and allowed by organisation policy, then whether each `uses:` ref exists |
| Fork hold | `gh api "repos/$REPO/actions/runs/$RUN"` | read `conclusion` and `head_repository.full_name`. A `head_repository` that differs from `$REPO` plus `action_required` means a maintainer must approve. Never re-run |
| Queued or stuck | the jobs table below, fields `name`, `status`, `runner_name`, `labels` | compare `labels` with the runner labels (actionlint `[runner-label]`). Run level `pending`: `gh run list -R "$REPO" -s pending` and read the concurrency group |
| Waiting on a gate | `gh api "repos/$REPO/actions/runs/$RUN/pending_deployments"` | the environment and its required reviewers hold the job |
| Red step | `gh api "repos/$REPO/check-runs/$JOB/annotations"` | `gh run view "$RUN" -R "$REPO" --log-failed > "$SCRATCH"/f.log`, then `grep -n -B3 '##\[error\]' "$SCRATCH"/f.log` and quote the line before the `exit code N` echo |
| Timeout | the annotations of the cancelled job, filtered for `exceeded the maximum execution time` | the jobs API `started_at` and `completed_at` give the duration; compare with `timeout-minutes` in the workflow at the SHA |
| Cancelled (other) | `gh run list -R "$REPO" -b "$BRANCH" -w "$WF"` shows a newer run in the same group | read `triggering_actor` of the run for a manual cancel; read the `fail-fast` setting and the sibling legs. A tag-push run cancelled by a run of another tag: read the `concurrency.group` expression. A field the payload does not define (`github.event.push.ref`) resolves empty, so every run of the workflow shares one group and `cancel-in-progress: true` cancels the release (GHA-FLOW-66, GHA-FLOW-09); no linter flags it |
| Infrastructure | the annotations: "lost communication with the server", a step `in_progress` with a null conclusion | `gh run view` prints `log not found` when no log was written |
| Downstream | the jobs API: a callee job is named `caller / callee` | descend into the callee job's own annotations |
| Skipped | read `if:` of the skipped job at the SHA, with `file:line` | the `needs.*.result` values of the job; the `Expanded` line of `system.txt` in the log archive (command under "Reading a log"). A skipped required job reads as success on the pull request (step 9 of the skill): a merge over a red upstream job points at GHA-FLOW-02 |
| Required check never reports | `gh pr checks "$PR" -R "$REPO"` | the text "Expected - Waiting for status to be reported" means a workflow filtered out by `paths` or branch filters never started a check (GHA-FLOW-04) |
| Flaky | `gh run view "$RUN" -R "$REPO" --attempt 1 --log-failed > "$SCRATCH"/a1.log` | the same for the last attempt; compare `head_sha` and the first failing line |
| Slow | the jobs table below, fields `name`, `created_at`, `started_at`, `completed_at` | the per-step `started_at` and `completed_at` in the same payload name the longest step |

Jobs API reads. `filter=all` lists every attempt's jobs, not the latest only. The first line is the
job count for step 2 of the skill. `.total_count` is right on one page, but a listing holds 30 jobs
by default (136 on the measured pytorch run): add `--paginate` to every listing.

```sh
gh api "repos/$REPO/actions/runs/$RUN/jobs?filter=all" --jq '.total_count'
gh api --paginate "repos/$REPO/actions/runs/$RUN/jobs?filter=all&per_page=100" --jq '.jobs[] | [.name, .status, .conclusion, .runner_name] | @tsv'
gh api --paginate "repos/$REPO/actions/runs/$RUN/jobs?filter=all&per_page=100" --jq '.jobs[] | [.name, .created_at, .started_at, .completed_at] | @tsv'
gh api "repos/$REPO/check-runs/$JOB/annotations" --jq '.[] | [.annotation_level, .message] | @tsv'
```

## Reading a log

1. Annotations first. They give the exit code and the failing step without a download:
   `gh api "repos/$REPO/check-runs/$JOB/annotations"`.
2. Then the one failing job of one attempt: `gh run view "$RUN" -R "$REPO" --attempt "$N" --job "$JOB"`.
   Never `-v` alone: it prints every step of every job (about 190 lines for 27 jobs).
3. Then the failed-step log, to a file, filtered with three lines of context:

   ```sh
   gh run view "$RUN" -R "$REPO" --log-failed > "$SCRATCH"/f.log
   grep -n -B3 '##\[error\]' "$SCRATCH"/f.log
   ```

- The unfiltered log of one failed run was 2,423 lines from 4 jobs for a cause on 2 lines, each
  prefixed `UNKNOWN STEP` (gh 2.105.0). Quote the 2 lines, never the log.
- `##[error]Process completed with exit code N.` is the echo of a shell step, never the cause.
  Quote the last non-boilerplate line before it. On ruff run 48795949506 attempt 1, `grep -n
  '##\[error\]'` alone printed only the echo, and the cause was the `go: ... verifying module ...
  stream error: ... INTERNAL_ERROR` line above it.
- Skip the aggregate gate job: it echoes `job: failure`.
- A task runner wraps the real status: `exit code 201` wrapped `exit status 80`. Quote the inner one.
- `--log-failed` on a `startup_failure` answers `failed to get run log: log not found`. Report that
  text in the evidence block and go to step 3 of the skill.
- The `Expanded` line of a skipped job sits in `system.txt` inside the run's log archive. A run
  whose jobs were all skipped has an empty archive (cli/cli run 48600844324: 0 entries). The host
  may lack `unzip`, so read the archive with Python:

  ```sh
  gh api "repos/$REPO/actions/runs/$RUN/logs" > "$SCRATCH"/logs.zip
  python3 -I - "$SCRATCH"/logs.zip <<'EOF'
  import sys, zipfile
  names = [n for n in zipfile.ZipFile(sys.argv[1]).namelist() if n.endswith("system.txt")]
  if not names: print("did not run: Expanded line, log not written")
  for n in names:
      for l in zipfile.ZipFile(sys.argv[1]).read(n).decode("utf-8", "replace").splitlines():
          if "Expanded" in l: print(n + ": " + l)
  EOF
  ```

## Attempts and re-runs

- `gh run list` and the jobs endpoint with `filter=latest` show the last attempt only. A run
  listed `success` at attempt 2 can sit over a red attempt 1. 31 of 1,600 sampled runs had
  `attempt > 1` (as of 2026-12).
- Read the history with `gh run view "$RUN" -R "$REPO" --attempt 1`,
  `gh api "repos/$REPO/actions/runs/$RUN/attempts/1/jobs"` and the `previous_attempt_url` field of
  the run.
- A re-run keeps `GITHUB_SHA`, `GITHUB_REF` and the original actor. The documentation is silent on
  whether it reads the workflow file at the original SHA after the branch changed (as of 2026-12):
  start a new run to test a fix.
- `gh run rerun --failed` re-runs the failed jobs and their dependents. `--job` re-runs one job and
  its dependents.

## Debug logging

- A re-run with debug logging (`gh run rerun "$RUN" --debug`, needs a grant) is allowed when a step
  fails without an error line. Secrets stay masked, and the setting covers that attempt only.
- Never commit `ACTIONS_STEP_DEBUG` or `ACTIONS_RUNNER_DEBUG` to a workflow or a repository
  variable as a fix.

## Tool traps

| Trap | What to do (gh 2.105.0, as of 2026-12) |
|---|---|
| `gh run view --job` takes the job `databaseId` | read it from `gh run view "$RUN" -R "$REPO" --json jobs`. The number in the browser URL is a different id |
| the REST run list omits `startup_failure` | filter with `gh run list --status startup_failure` |
| log archive links expire | after 1 minute. Download at once, to `$SCRATCH` |
| `gh run watch` | does not work with fine-grained PATs: they lack `checks:read` |
| usage and billing endpoints | closing down. Never cite cost from them |
| invented flags | `gh run logs` and `--log-failed --step` do not exist. Run `gh run view --help` before using a flag |
| a `gh` token inside `act` | `act` injects the developer's `gh` token when none is given. Use the controls of GHA-GATE-14 |

## Needs a grant

State-changing calls. The skill proposes them in `Next:` and runs one only under a grant (step 12).

| Call | Effect to record first |
|---|---|
| `gh run rerun "$RUN" --failed` | re-runs failed jobs and their dependents; the attempt number rises; the 50-re-run cap shrinks |
| `gh run rerun "$RUN" --job "$JOB"` | the same for one job and its dependents |
| `gh run rerun "$RUN" --debug` | one attempt with debug logging |
| `gh run cancel "$RUN"` | ends the run; never part of a diagnosis |
| `gh workflow run` | starts a new run on the branch you name |

At most one re-run per job per SHA. A second red is a real failure.

## Limits (as of 2026-12)

These limits carry no row in `references/facts.md` of the reference skill. Each cites its source.

| Fact | Value | Source |
|---|---|---|
| re-run limits | 50 re-runs per run, within 30 days, none while the workflow is disabled | https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs |
| fork approval expiry | an unapproved `action_required` run expires after 30 days, marked failed | https://docs.github.com/en/actions/how-tos/manage-workflow-runs/approve-runs-from-forks |
| self-hosted queue limit | 24 hours, then cancelled; hosted runners: none documented | https://docs.github.com/en/actions/reference/actions-limits |
| default job timeout | 360 minutes [GHA-F27] | https://docs.github.com/en/actions/reference/actions-limits |
| cancellation | SIGINT, 7,500 ms, then SIGTERM; force cancel after 5 minutes | https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-cancellation |
| run log archive link | expires after 1 minute | https://docs.github.com/en/rest/actions/workflow-runs |
| `startup_failure` filter | listed by `gh run list --status`, missing from the REST filter page | https://cli.github.com/manual/gh_run_list |
| timeout conclusion | job `cancelled` plus the annotation; `timed_out` not observed [GHA-F28] | measured 2026-12-11 |
