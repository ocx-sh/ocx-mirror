---
title: Privileged Triggers, Schedules and Event Payloads
summary: The GHA-SEC and GHA-FLOW rows for pull_request_target, workflow_run and comment-triggered workflows, scheduled workflows with their alert and heartbeat, and the per-event payload fields a workflow may read
---

# Privileged Triggers, Schedules and Event Payloads

Owns which events may carry a write token or a secret and what a workflow may do on them, how a scheduled workflow is requested, alerted on and watched, and which field each event defines for the commit, branch and pull request. Untrusted text inside those events is GHA-SEC-01 to GHA-SEC-04, token scope is GHA-TOK, and cache scope on these triggers is GHA-CACHE-02. Run every command from the repository root. `CHECKS` is `.claude/skills/github-actions-quality-reference/checks` (`$CLAUDE_CONFIG_DIR/skills/github-actions-quality-reference/checks` when installed globally).

Contents: [Dates and Versions](#dates-and-versions) · [Privileged Triggers](#privileged-triggers) ·
[Scheduled Workflows](#scheduled-workflows) · [Event Payloads](#event-payloads) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured 2026-12-11. Tool versions and platform facts are in [references/facts.md](references/facts.md): actionlint 1.7.12 [GHA-F01], zizmor 1.33.1 [GHA-F04], act v0.2.99 [GHA-F12], the `pull_request_target` default block [GHA-F16], the default-branch change [GHA-F17], the checkout fork guard [GHA-F18], the schedule rules [GHA-F38] and the timeout conclusion [GHA-F28]. IDs in this file are GHA-SEC-05 to GHA-SEC-08, GHA-SEC-10, GHA-FLOW-29 to GHA-FLOW-39 and GHA-FLOW-66. GHA-SEC-09 lives in the tokens file. They have no retired ID. The neighbouring GHA-FLOW and GHA-SEC numbers sit in other reference files and keep their numbers.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| `pull_request_target` default block | scheduled for public repositories from 2026-12-02 [GHA-F16]; the 2026-12-02 post is a reminder, not an observation, and enforcement is not observed. The rules assume the block, so an agent that writes one has also produced an owner action | [changelog](https://blog.github.com/changelog/2026-11-02-pull_request_target-blocked-by-default-december-2/), 2026-11-02 | SEC-05 |
| workflow file, checkout and `GITHUB_SHA` and `GITHUB_REF` under `pull_request_target` | all come from the default branch; effective 2025-12-08 [GHA-F17] | [changelog](https://blog.github.com/changelog/2025-11-07-actions-pull_request_target-and-environment-branch-protections-changes/), 2025-11-07 | SEC-05, FLOW-35 |
| checkout fork guard | v7.0.0 2026-06-18; backports enforced 2026-07-20 in v2.8.0, v3.7.0, v4.4.0, v5.1.0 and v6.1.0; opt-out `allow-unsafe-pr-checkout` [GHA-F18]. Commits without the guard include v4.3.1, v5.0.1 and v6.0.3. The guard misses `git fetch`, `gh pr checkout`, artifacts and `issue_comment` | [changelog](https://blog.github.com/changelog/2026-06-18-safer-pull_request_target-defaults-for-github-actions-checkout/); tags at [releases](https://github.com/actions/checkout/releases) | SEC-05, SEC-06 |
| workflow execution protections (event policies) | GA 2026-09-17 | [changelog](https://blog.github.com/changelog/2026-09-17-workflow-execution-protections-in-github-actions-generally-available/), 2026-09-17 | SEC-05 |
| zizmor audit names | `unsafe-checkout` in code (1.33.1), docs heading `dangerous-checkout`; `ignore[dangerous-checkout]` is a no-op [GHA-F07]. `dangerous-triggers` covers `issue_comment` since 1.31.0 | [audits](https://docs.zizmor.sh/audits/), 2026-12-09 | SEC-05, SEC-06 |
| `download-artifact` extraction path | `$GITHUB_WORKSPACE` by default | [README](https://github.com/actions/download-artifact), 2026-03-12 | SEC-07 |
| `author_association` meaning | `MEMBER` is "a member of the organization that owns the repository", `COLLABORATOR` is "invited to collaborate"; neither implies write access | GraphQL `CommentAuthorAssociation` enum, read in `octokit/graphql-schema` `schema.graphql`, 2026-12-11 | SEC-08 |
| collaborator permission field | `.permission` carries legacy base roles only: maintain maps to `write` and triage to `read`; `.role_name` names maintain and custom roles | [REST collaborators](https://docs.github.com/en/rest/collaborators/collaborators), 2026-12-11 | SEC-08 |
| `schedule` platform rules | default branch only; shortest interval 5 minutes; delays at load, "High load times include the start of every hour"; queued runs may be dropped; mail goes to the user who last edited the cron [GHA-F38] | [events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows), read 2026-12-11 | FLOW-29, FLOW-32 |
| `schedule` observed lag | measured on one organisation's repositories: a daily cron started 7 to 18 hours late on 28 of 30 runs (2026-11-10 to 2026-12-10), with no run on 2026-12-02; an hourly weekday cron fired about twice a day; a `*/15` cron fired 8 times in 11.2 hours, with gaps of 61 to 222 minutes | `gh api` run listings, 2026-11-10 to 2026-12-10 | FLOW-29, FLOW-33 |
| `on.schedule[].timezone` | an IANA name since 2026-03-19; the default is UTC | [changelog](https://blog.github.com/changelog/2026-03-19-github-actions-late-march-2026-updates/), 2026-03-19 | FLOW-29 |
| `schedule` inside a `workflow_call` file | fires on its own with every `inputs.*` unset, including a `required: true` input; 22 `schedule` runs of one such file counted on 2026-12-11; the docs are silent on the case | `gh api` run listing, 2026-12-11; [reuse workflows](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows) | FLOW-31 |
| scheduled-workflow disable | public repositories, "no repository activity" in 60 days; the docs do not define activity; state `disabled_inactivity`; re-enable with `gh workflow enable`. Whether the enable call resets the counter is UNVERIFIED (2026-12-11) [GHA-F38] | [disable and enable](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/disable-and-enable-workflows), read 2026-12-11 | FLOW-34 |
| job timeout conclusion | a timed-out job concludes `cancelled` with the annotation "exceeded the maximum execution time"; `timed_out` was not seen in 15 of 15 hosted timeouts [GHA-F28] | hosted runs, 2026-12-11 | FLOW-32 |
| payload reads | act v0.2.99 printed empty values for `pull_request.head.sha` under `issue_comment`, `pull_request.number` under `merge_group` and `head_ref` under `push`; actionlint 1.7.12 and zizmor 1.33.1 flagged none of the 14 planted wrong-event reads. Hosted values for `github.sha` and `github.ref` per event were not measured | local runs, 2026-12-11 | FLOW-35 |
| `workflow_run.pull_requests` for fork PRs | empty; the claim rests on a closed docs issue and the `check_suite` payload note, not on the `workflow_run` page | [github/docs#22501](https://github.com/github/docs/issues/22501), closed 2023-10-31 | FLOW-36 |
| `before` and `head_commit` | `head_commit` is "object or null"; `created` and `deleted` are required booleans; the all-zero `before` came from a hand-built payload and is not independently measured | [webhook payloads](https://docs.github.com/en/webhooks/webhook-events-and-payloads), 2026-12-11 | FLOW-37 |
| `merge_group` payload | payload field names are UNVERIFIED (2026-12-11); the table names `github.sha` for it | [events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows), 2026-12-11 | FLOW-35 |

## Privileged Triggers

Commands that contain a pipe sit in the block under the table, labelled by ID. A command that lists files and then greps is two commands: read each grep hit against the file list printed just before it. Run the canary first. A line that starts with `canary:` means a list is empty and every empty result below is void.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-SEC-05 | Build, test or run PR code only under `pull_request`. Use `pull_request_target` only as a data reader, with all of these true. The base branch is checked out. The PR head sits in a subdirectory. No step executes, installs, imports, sources or `cd`s into that subdirectory. Top-level `permissions: {}` is set. No cache is used. A comment states why the workflow is safe, beside `# zizmor: ignore[dangerous-triggers] <reason>`. In a privileged job, never fetch PR code by another path: `git fetch` of `pull/...`, `gh pr checkout` or `curl` of PR content. Name the PR head as `github.event.pull_request.head.sha` through `env:`, because `GITHUB_SHA` and `GITHUB_REF` are the default branch under `pull_request_target` (since 2025-12-08, [GHA-F17]). On a public repository, ship the owner's Actions event policy request with the workflow, or assume the workflow is blocked (as of 2026-12, [GHA-F16]). Prefer `pull_request` plus `workflow_run`, which needs no policy. Never switch a red fork or Dependabot `pull_request` job to `pull_request_target`: those runs get a read token and no secrets by design. A metadata-only workflow (one labeler, milestone or comment action; no checkout, no `uses: ./`, no `run:` that reads PR content) meets the checkout conditions trivially: it keeps root `permissions: {}` and a job block, and the inline ignore stays because zizmor `dangerous-triggers` still fires, but a missing reason comment there is SHOULD (measured on five such files in three repositories). | The trigger carries secrets and a write-capable token, and the head-checkout-and-build idiom is the pwn request. | See block GHA-SEC-05. The first two commands list each `pull_request_target` file that lacks the inline ignore or the root `permissions: {}`. The third lists privileged files that fetch PR code by another path, and the fourth those whose checkout `ref:` is an expression (svelte `autofix.yml` checked out a step output holding the PR head ref under `issue_comment`, then built and pushed with `contents: write`, 2026-12-11): read each `ref:`. The next two list the files and then every `GITHUB_SHA` or `GITHUB_REF` read: each hit in a listed file needs a stated reason. The last command lists the files that also hold a checkout, a `uses: ./` or a `run:`, which is the MUST set: a `pull_request_target` file it does not list is metadata-only. | MUST; SHOULD for a metadata-only workflow |
| GHA-SEC-06 | In a `pull_request_target` workflow, or a `workflow_run` workflow triggered by a PR, set `allow-unsafe-pr-checkout: true` on every checkout whose `ref:` or `repository:` names the PR head. Put the reason on the same line, written as the zizmor suppression: `allow-unsafe-pr-checkout: true # zizmor: ignore[unsafe-checkout] data only: <reason>`. Never write `ignore[dangerous-checkout]`: zizmor 1.33.1 does not honour that name and the finding still fires [GHA-F07]. Pin `actions/checkout` in those files to a commit that contains the guard: v7.0.0 or later, or a backport release v6.1.0, v5.1.0, v4.4.0, v3.7.0 or v2.8.0 [GHA-F18]. Never use v1 or a pre-backport patch such as v4.3.1, v5.0.1 or v6.0.3. | The guard throws on a fork-head checkout without the flag, so a data reader that omits the flag fails closed, and the flag is the review marker. Commits before the backport have no guard. Floating majors received the guard silently; SHA pins of older patches did not. | See block GHA-SEC-06. The first two commands list privileged files and every head read: each checkout hit has the flag and the comment. The second pair compares each `actions/checkout@` pin with the guard commits above. The last command prints nothing when every opt-in carries `ignore[unsafe-checkout]`. It was red on an opt-in without an ignore and on one with `ignore[dangerous-checkout]`, and quiet on `ignore[unsafe-checkout]`. | MUST |
| GHA-SEC-07 | A `workflow_run` consumer of a PR-triggered run does all of this. It gates with `if:` on `workflow_run.event`, `conclusion` and head repository. It sets top-level `permissions: {}`. It resolves the PR by head SHA and head repo, and requires exactly one open PR whose head has not moved. It caps the artifact size, reading it from the API. It downloads into `mktemp -d -p "$RUNNER_TEMP"`. It refuses symlinks. It never executes, sources or unpacks the content into the workspace. It posts only validated text: a value read from a file of the downloaded artifact into a step output (a PR number, a base branch, a report body) and passed to a `with:` of a write-token step is attacker text until validated (an integer, a branch from an allow-list), because a fork PR writes the artifact (core `size-report.yml`, `juliangruber/read-file-action` on `number.txt` and `base.txt`, 2026-12-11). | The privileged workflow does not check out fork code, it downloads it, and `download-artifact` extracts to `$GITHUB_WORKSPACE` by default (README, 2026-03-12). | See block GHA-SEC-07. The first command lists `workflow_run` files that unpack, source or evaluate: read each hit for the artifact path. The second lists `workflow_run` files that download an artifact and never name `RUNNER_TEMP`. The fourth lists `workflow_run` files that read a file into a step output. The third prints each download step of a `workflow_run` file with its `path:`, or says it has none: a path outside `$RUNNER_TEMP` is the finding, however many other uses of `RUNNER_TEMP` the file has (measured: a file used `RUNNER_TEMP` for an unrelated temp file while its downloads went to workspace paths, so the second command was silent, 2026-12-11). | MUST |
| GHA-SEC-08 | Authorise the commenter in `issue_comment` and every other comment-triggered handler with `gh api repos/$REPO/collaborators/$LOGIN/permission`, and require `.permission` to be `admin` or `write`. The field carries legacy base roles only: maintain maps to `write` and triage to `read`, so never test it for the string `maintain`. Use `.role_name` to name maintain or a custom role. Never use `author_association` alone, and never treat `MEMBER` (an organization member, possibly read-only) as write. A live check of organization team membership (`gh api orgs/$ORG/teams/$TEAM/memberships/$LOGIN`) or `triage` permission (the Octokit form `github.rest.repos.getCollaboratorPermissionLevel` is the same call as the `gh api` one) is SHOULD, not MUST, when the handler cannot run PR code and reaches no secret: a triager role has no `write` (otel `approve-workflows.sh`, vite `ecosystem-ci-trigger.yml`, vitest `ecosystem-ci-trigger.yml`, 2026-12-11). Never run PR code with a write token in such a handler; re-run the unprivileged `pull_request` workflow instead. | `MEMBER` means a member of the organization that owns the repository, and `COLLABORATOR` means invited to collaborate. Neither implies write access (GraphQL enum descriptions, 2026-12-11). Checkout v7 does not cover this event. | See block GHA-SEC-08. The first command lists every comment-triggered file that never calls the permission API (`collaborators/.../permission` or `getCollaboratorPermissionLevel`): read how each authorises, because `orgs.checkMembershipForUser`, a `triage` test and no check at all print the same (vuejs/core, vitest, 2026-12-11). The second narrows to files that read `author_association`. The third lists tracked scripts that read `author_association`: a workflow that hands the comment to a script (`archery trigger-bot` in arrow `comment_bot.yml`, which authorises by `author_association in {OWNER, MEMBER, COLLABORATOR}` in `bot.py`) authorises where no workflow cell can see, so list `authorisation in script: read by hand` under `did not run:` for each such file. Read the job of each listed file. A condition that selects low-trust associations (`NONE`, `FIRST_TIMER`) for a read-only moderation job that hides or minimises a comment authorises nothing: drop that hit (claude-code `hide-malware-comments.yml`, 2026-12-11). | MUST |
| GHA-SEC-10 | Treat a `push: tags:` workflow whose tag patterns name a namespace and no version (`ciflow/<suite>/*`) as a PR trigger, not a release. A bot or a maintainer pushes such a tag at an unmerged PR head, so the workflow runs PR code. It follows GHA-SEC-05: root `permissions: {}`, no `secrets: inherit`, no `id-token: write` or publish secret in the job that runs the code, and the GHA-FLOW-53 tag ruleset restricts who may create the pattern. | The platform runs the tagged commit, whatever branch it sits on. One repository ran 78 workflow files on `ciflow/` tags, several with `secrets: inherit` and `id-token: write`; the only guard was who may push the tag (pytorch `attention_op_microbenchmark.yml`, 2026-12-11). `tag_release.awk` prints these files as `read: tag namespace only` instead of a missing ancestry job, because an ancestry check on the default branch can never hold for them. | See block GHA-SEC-10: the command lists the files `tag_release.awk` reads as a tag namespace. For each, read the job's token and secrets: a credential in a job that checks out and runs the tagged commit is the finding. The tag ruleset is read with the GHA-FLOW-53 block (settings). | SHOULD |
| GHA-SEC-11 | A handler that approves workflow runs, labels a PR as reviewed or merges on a maintainer's comment binds the approval to the commit the maintainer saw. The command carries the reviewed SHA (`/workflow-approve <sha>`), or the handler compares the head SHA with the comment's time and refuses a head pushed after it. Never read `headRefOid` after the comment and approve whatever runs it finds. | A push after the review and before the handler's poll gets approved unreviewed: the check-then-act gap between the comment and the approval (otel `approve-workflows.sh` reads `headRefOid`, then polls up to about two minutes for runs awaiting approval and approves them, 2026-12-11). One repository measured, so SHOULD. | See block GHA-SEC-11: it lists tracked scripts and comment-triggered files that call the run-approval API or read the head after the comment. Reading heuristic: find where the head SHA is read and what it is compared with. | SHOULD |

```sh
# canary: every list must print nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no workflow files listed" }'
# GHA-SEC-05: pull_request_target files without the inline zizmor ignore
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*pull_request_target[[:space:]]*:|^on:.*pull_request_target' LACKS='zizmor: ignore\[dangerous-triggers\]' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-05: pull_request_target files without root permissions: {}
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*pull_request_target[[:space:]]*:|^on:.*pull_request_target' LACKS='^permissions:[[:space:]]*\{\}' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-05: privileged files that fetch PR code by another path
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*(pull_request_target|workflow_run|issue_comment)[[:space:]]*:|^on:.*(pull_request_target|workflow_run|issue_comment)' ALSO='gh pr checkout|git (fetch|checkout)[^#]*pull/' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-05: privileged files whose checkout takes a ref: from an expression (a step output that carries the PR head ref is invisible to the cell above). Read each ref against github.sha and github.ref
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*(pull_request_target|workflow_run|issue_comment)[[:space:]]*:|^on:.*(pull_request_target|workflow_run|issue_comment)' ALSO='^[[:space:]]+ref:[[:space:]]*.?[$][{][{]' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-05: the pull_request_target files, then every GITHUB_SHA or GITHUB_REF read; a hit in a listed file needs a stated reason
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*pull_request_target[[:space:]]*:|^on:.*pull_request_target' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.(sha|ref)([^_a-z]|$)|GITHUB_(SHA|REF)([^_A-Z]|$)' --
# GHA-SEC-05: pull_request_target files that check out, call a local action or run a script: the MUST set. A file not listed is metadata-only
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*pull_request_target[[:space:]]*:|^on:.*pull_request_target' ALSO='actions/checkout@|uses:[[:space:]]*\./|^[[:space:]-]*run:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-06: the privileged files, then every head read; each checkout hit in a listed file needs the flag and the comment
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*(pull_request_target|workflow_run)[[:space:]]*:|^on:.*(pull_request_target|workflow_run)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'head[._](sha|ref|branch|repo|repository)|refs/pull/' --
# GHA-SEC-06: checkout pins, compared with the guard commits in Dates and Versions
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'actions/checkout@' --
# GHA-SEC-06: an opt-in without the unsafe-checkout ignore; prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'allow-unsafe-pr-checkout:[[:space:]]*true' -- | grep -v -E 'zizmor: ignore\[unsafe-checkout\]'
# GHA-SEC-07: workflow_run files that unpack, source or evaluate
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*workflow_run[[:space:]]*:|^on:.*workflow_run' ALSO='unzip|tar -?x|bash \./|source |sh -c|eval ' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-07: workflow_run files that download an artifact and never name RUNNER_TEMP
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*workflow_run[[:space:]]*:|^on:.*workflow_run' ALSO='download-artifact@' LACKS='RUNNER_TEMP|runner\.temp' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-07: each download step of a workflow_run file with its path:. A path outside RUNNER_TEMP is the finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*workflow_run[[:space:]]*:|^on:.*workflow_run' ALSO='download-artifact@' xargs -0 -r awk -f "$CHECKS"/file_gate.awk -- | tr '\n' '\0' \
  | xargs -0 -r awk 'function f() { if (on) { if (p == "") print fn ":" ln ": download-artifact with no path: (extracts into the workspace)"; else if (p !~ /RUNNER_TEMP|runner\.temp/) print fn ":" ln ": download-artifact path: " p; on = 0 } } FNR == 1 { f() } /^[[:space:]]*-[[:space:]]/ { f() } /download-artifact@/ { on = 1; ln = FNR; fn = FILENAME; p = "" } on && /^[[:space:]]+path:/ { p = $0; sub(/^[[:space:]]+path:[[:space:]]*/, "", p) } END { f() }'
# GHA-SEC-07: workflow_run files that read a file into a step output; read what feeds a write-token step
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' | HAS='^[[:space:]]*workflow_run[[:space:]]*:|^on:.*workflow_run' ALSO='read-file-action|outputs\.content|[$]GITHUB_OUTPUT' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-08: comment-triggered files that never call the permission API (read how each authorises)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*(issue_comment|pull_request_review_comment|discussion_comment):|^on:.*(issue_comment|pull_request_review_comment|discussion_comment)' LACKS='collaborators/[^[:space:]]*permission|getCollaboratorPermissionLevel' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-08: ... of those, the ones that read author_association
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='author_association' ALSO='^[[:space:]]*(issue_comment|pull_request_review_comment|discussion_comment):|^on:.*(issue_comment|pull_request_review_comment|discussion_comment)' LACKS='collaborators/[^[:space:]]*permission|getCollaboratorPermissionLevel' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-08: tracked scripts that authorise by author_association (a workflow cell cannot see them)
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.py' ':(glob)**/*.sh' ':(glob)**/*.js' ':(glob)**/*.ts' ':(exclude,glob)**/node_modules/**' ':(exclude,glob)**/checks/fixtures/**' | xargs -0 -r grep -l -E -e 'author_association' --
# GHA-SEC-11: tracked scripts and workflows that approve workflow runs. Read where the head SHA comes from
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/**/*.yml' ':(glob).github/**/*.yaml' ':(glob).github/**/*.sh' ':(glob).github/**/*.py' ':(glob).github/**/*.js' ':(exclude,glob)**/checks/fixtures/**' | xargs -0 -r grep -n -H -E -e 'actions/runs/[^[:space:]]*/approve|runs/[^[:space:]]*/approve|gh run approve' --
# GHA-SEC-10: tag-triggered files with a credential whose every tag pattern is a namespace. Read the job that runs the tagged commit
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r awk -f "$CHECKS"/tag_release.awk -- | grep -F 'read: tag namespace only'
```

## Scheduled Workflows

`schedule` is a best-effort request, and its failure is silent. Four rows guard the request, the on-demand run, the dual-use file and the alert. Two more cover silence and dormancy. In the commands below, "scheduled files" means the files that declare `schedule:`.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-FLOW-29 | Treat `schedule` as a best-effort request. Give every cron a fixed minute other than `0`, and prefer one that is not `15`, `30` or `45`. Never use a `*/N` minute step. A job that must run within hours of an event gets an event trigger (`workflow_dispatch` from the event, `push`, or an external scheduler), and the schedule is only its backstop. Never route jobs by comparing `github.event.schedule` with the cron text (`== '5 * * * *'`): a cron edit silently turns that job off. Use one workflow per cadence, or a `workflow_dispatch` input. | "High load times include the start of every hour", runs "can be delayed", and "some queued jobs may be dropped" with no run and no error ([events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows)). Every `*/N` step fires at minute 0. Measured as of 2026-12, the delay is hours, not minutes (Dates and Versions). Avoiding `15`, `30` and `45` rests on human clustering and is argued, not documented. | See block GHA-FLOW-29: it lists a minute field that is exactly `0`, a quarter hour, `*` or a `*/N` step. A list of minutes (`5,15,25`) is read by hand: it is a deliberate spread, and a `0` inside it is the finding. Minute `0` and `*/N` hits are violations. A `15`, `30` or `45` hit needs a comment. actionlint reports an invalid cron, an interval under 5 minutes, `@daily` descriptors and a non-IANA `timezone`. Deadlines are a reading heuristic. | SHOULD |
| GHA-FLOW-30 | Give every workflow that has `schedule:` a `workflow_dispatch:` trigger as well. | Dispatch is the only way to run a schedule on demand, for a test or after a fix, without waiting for the next tick. Agents add `schedule:` alone. | See block GHA-FLOW-30: it lists scheduled files with no `workflow_dispatch:` and prints nothing when compliant. Observed red on a scheduled file without dispatch and quiet on its twin. | SHOULD |
| GHA-FLOW-31 | Keep `schedule:` out of a file that declares `workflow_call:`. Put the schedule in a thin caller. If one file must serve both, make every `inputs.*` read handle the empty value a scheduled run gets, and say so in a comment. | As of 2026-12, such a schedule fires on its own, with every input unset, including an input the callers must pass. The docs are silent on this case (Dates and Versions). | See block GHA-FLOW-31: it lists the dual-use files. Read every `inputs.` use in each listed file for an empty-value branch. | SHOULD |
| GHA-FLOW-32 | Give every scheduled workflow an alert job with the condition in block GHA-FLOW-32 condition. The job `needs:` every other job, and it opens or comments on one issue that names the run URL, or posts to a channel the team monitors. Never address the alert to `github.actor`. | "Notifications for scheduled workflows are sent to the user who last modified the cron syntax in the workflow file" ([events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows)). That person may have left, and removing a user from the organization does not stop the schedule. A job killed by its own timeout concludes `cancelled`, not `failure` [GHA-F28], so the condition tests both results on `always()`. Whether `failure()` fires when the only broken ancestor timed out is UNVERIFIED (2026-12-11), and the shipped condition does not depend on it. Neither actionlint nor zizmor has a schedule audit. | See block GHA-FLOW-32: the two commands list scheduled files with no `failure` test and no `cancelled` test in the alert condition, and print nothing when compliant. Read each alert job: it needs every scheduled job, holds `issues: write` or a webhook secret, and does not use `github.actor` as its recipient. A scanner or housekeeping schedule (CodeQL, Scorecard, a stale-issue or no-response bot: 4 of 4 such files in two repositories had one job and no alert, 2026-12-11) is SHOULD, as GHA-FLOW-33 limits its heartbeat to jobs whose silence is harmful. | MUST for a release, publish or security-sync schedule; SHOULD for scanner and housekeeping |
| GHA-FLOW-33 | Give any scheduled job whose silence is harmful a heartbeat. The job writes a freshness marker: a release, a tag, a published artifact, a cache entry or an external dead-man's-switch ping. A separate check fails when the marker is older than both two periods and the worst start lag of the last 30 scheduled runs. That check runs in a different workflow on a non-schedule trigger, or in an external monitor. | A delayed, dropped or disabled run produces no run and so no failure, and GHA-FLOW-32 cannot fire. A schedule cannot watch itself, because if it is disabled, so is its watcher. The measured lags (up to 18 hours on a daily cron) make a two-period threshold on a short cron raise false alarms. | Reading heuristic: find the marker producer and the checker, and confirm the checker's trigger. Size the threshold with the `gh api` run listing in block GHA-FLOW-33. | SHOULD |
| GHA-FLOW-34 | In a public repository expected to sit idle for more than 60 days, add a monthly keepalive that runs `gh workflow enable` for each scheduled workflow. Never commit only to reset the timer, and add no keepalive to an active repository. | "In a public repository, scheduled workflows are automatically disabled when no repository activity has occurred in 60 days" ([disable and enable](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/disable-and-enable-workflows)). The docs do not define activity, and whether the enable call resets the counter is UNVERIFIED (2026-12-11), which is why this row is CONSIDER. A dummy-commit loop risks the "disproportionate burden" clause of the terms. | See block GHA-FLOW-34: it prints nothing when no workflow is `disabled_inactivity`. | CONSIDER |

```sh
# GHA-FLOW-29: minute 0, quarter-hour, every-minute and step forms in cron lines; a 0 or */N hit is a violation, a 15, 30 or 45 hit needs a comment
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E "cron:[[:space:]]*['\"]?(0|00|15|30|45|\*(/[0-9]+)?)[[:space:]]" --
# GHA-FLOW-29: a job routed by the cron text. Prints nothing: editing the cron line silently disables that branch, and no linter sees it
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.event\.schedule[[:space:]]*==' --
# GHA-FLOW-30: scheduled files with no workflow_dispatch
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*schedule:' LACKS='^[[:space:]]*workflow_dispatch:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-31: scheduled files that also declare workflow_call
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*schedule:' ALSO='^[[:space:]]*workflow_call:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-32: scheduled files with no failure test in a needs.*.result condition
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*schedule:' LACKS='contains\(needs\.\*\.result,[[:space:]]*.failure.\)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-32: scheduled files with no cancelled test in a needs.*.result condition
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*schedule:' LACKS='contains\(needs\.\*\.result,[[:space:]]*.cancelled.\)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-33: start times of the last 30 scheduled runs; set WF_FILE to the workflow file name first
[ -n "$WF_FILE" ] && gh api "repos/{owner}/{repo}/actions/workflows/$WF_FILE/runs?event=schedule&per_page=30" --jq '.workflow_runs[].created_at' || echo 'did not run: GHA-FLOW-33, no token, no admin right or a variable unset'
# GHA-FLOW-34: prints nothing when no scheduled workflow was disabled for inactivity
gh api "repos/{owner}/{repo}/actions/workflows" --jq '.workflows[] | select(.state == "disabled_inactivity") | .path' || echo 'did not run: GHA-FLOW-34, no token, no admin right or a variable unset'
```

The alert condition of GHA-FLOW-32:

```yaml
if: always() && github.event_name == 'schedule' && (contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled'))
```

## Event Payloads

A field the event does not define evaluates to the empty string, so a checkout with `ref: ''` falls back to the default branch and the job tests the wrong commit and passes. Neither linter flags a wrong-event read (Dates and Versions).

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-FLOW-35 | Read the commit, branch and pull request from the field that the triggering event defines (table below this one). On any path a non-PR event can reach, never read `github.event.pull_request.*`, `github.head_ref` or `github.base_ref` without a `github.event_name` guard or a boolean-or fallback. Under `issue_comment`, `workflow_run`, `schedule`, `repository_dispatch`, `check_suite` and `pull_request_target`, never treat `github.sha` or `github.ref` as the PR head or as the triggering run's commit. | `head_ref` "is only available when the event ... is either `pull_request` or `pull_request_target`" ([contexts](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts)). The SHA and ref columns quote the events reference. The rule holds whatever hosted values are, because neither value is the PR head. | Two candidate lists in block GHA-FLOW-35, each read against the file's `on:`. A hit is allowed under an `event_name` guard, behind an or-fallback, or when the default-branch value is what the job means. A planted `git checkout ${{ github.sha }}` under `issue_comment` hits the second list. | MUST |
| GHA-FLOW-36 | In a `workflow_run` consumer, never rely on `github.event.workflow_run.pull_requests[0]` alone. Fall back to a lookup by `head_sha` and `head_repository` when the array is empty, or restrict the run to same-repository PRs in an `if:` (`head_repository.full_name == github.repository` and `pull_requests[0].number != null`) with the decision in a comment (vscode `component-fixtures-publish.yml`, 2026-12-11). | The array is empty for runs from fork PRs. The `workflow_run` page does not say so, which is why the row is SHOULD. An in-repo test passes, and the first fork PR gets no comment or label. | See block GHA-FLOW-36: it lists the reads. Each hit needs an empty-value fallback in the same job. | SHOULD |
| GHA-FLOW-37 | Guard `github.event.before` on `!github.event.created`, and guard `github.event.head_commit.*` on `!github.event.deleted`. | `head_commit` is "object or null", and `created` and `deleted` are required booleans. On a new branch `before` is the all-zero SHA, so `git diff "$BEFORE"..HEAD` fails with an unknown revision. On a delete, `github.sha` reverts to the default branch. | See block GHA-FLOW-37: both commands print nothing when compliant. Observed red on a planted file for each guard and quiet on the twins. | SHOULD |
| GHA-FLOW-38 | Give every job or step that deploys, tags, publishes or announces on `pull_request` or `pull_request_target` type `closed` the condition `github.event.pull_request.merged == true`. | `closed` also fires for a PR closed without merging. The docs prescribe "the `closed` event type along with a conditional that checks the `merged` value". | See block GHA-FLOW-38: it prints nothing when compliant. An `issues: closed` file is a false positive: read it. A file that lists `closed` only to cancel the in-flight run (every job skipped by `github.event.action != 'closed'`, a concurrency group doing the cancelling) is the compliant idiom and stays quiet (llvm `premerge.yaml`, `ci-post-commit-analyzer.yml`, 2026-12-11); the cell reads `action != 'closed'` as the guard. A planted `types: [closed]` file with no guard goes red, and the twin that uses a block list stays quiet. | MUST |
| GHA-FLOW-39 | Trigger a release-publishing workflow on `release: types: [published]`, and branch on `github.event.release.prerelease`. Any other type, and a bare `on: release`, needs a comment that gives the reason. | "The `prereleased` type will not trigger for pre-releases published from draft releases, but the `published` type will trigger". `created` fires on a draft save and skips releases saved as drafts first. A bare `on: release` runs on every activity type, so the workflow publishes more than once. | See block GHA-FLOW-39: the first command lists files that mention a non-`published` type beside a `release:` trigger, so read each file (an `issue_comment: types: [created]` is a false positive). The second lists the bare form. | SHOULD |
| GHA-FLOW-66 | Read an event field only under the name the payload table above gives it. A key the event does not carry (`github.event.push.ref`; the field is `github.event.ref`) evaluates to an empty string with no error. | A concurrency group built on `github.event.push.ref` collapsed to `publish-` for every tag, so with `cancel-in-progress: true` a second tag push cancelled an in-flight PyPI publish (flask `publish.yaml`, 2026-12-11). actionlint 1.7.12 and zizmor 1.33.1 were silent on it. The names a payload defines are the [webhook payloads](https://docs.github.com/en/webhooks/webhook-events-and-payloads) pages. SHOULD: one repository measured plus the primary source. | See block GHA-FLOW-66: it lists `github.event.` followed by an event name (`push`, `workflow_dispatch`, `schedule`, `tag`, `branch`, `commit`, `create`, `delete`); none is a payload field. Read each hit against the table. | SHOULD |

| Event | Commit to build or report on | Branch or tag name | `github.sha` and `github.ref` are |
|---|---|---|---|
| `pull_request` | head: `github.event.pull_request.head.sha`; the merge commit is `github.sha` | `github.head_ref` | the merge commit, `refs/pull/<n>/merge` |
| `pull_request_review` | as `pull_request` | `github.event.pull_request.head.ref` (`head_ref` is empty) | as `pull_request` |
| `pull_request_target` | `github.event.pull_request.head.sha` (untrusted: GHA-SEC-05, GHA-SEC-06) | `github.head_ref` | the default branch (since 2025-12-08) |
| `issue_comment` | not in the payload: test `github.event.issue.pull_request`, resolve `gh api repos/$R/pulls/$N --jq .head.sha` once, and pin that SHA (authorise first: GHA-SEC-08) | `.head.ref` from the same call | the default branch |
| `workflow_run` | `github.event.workflow_run.head_sha` | `github.event.workflow_run.head_branch` | the default branch |
| `push` | `github.sha` | `github.ref_name` | the pushed tip; on a branch delete, the default branch |
| `merge_group` | `github.sha` (no `pull_request` object) | `github.ref` | the merge group SHA and ref |
| `release` | `github.sha` | `github.event.release.tag_name` | the tagged commit, `refs/tags/<tag>` |
| `workflow_dispatch` | `github.sha` | `github.ref_name` | the dispatched ref |
| `schedule`, `repository_dispatch`, `check_suite`, `delete` | none | none | the default branch |

```sh
# GHA-FLOW-35 list 1: files on a non-PR event, then every pull_request or head_ref read; a hit in a listed file needs a guard
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^ *(issue_comment|workflow_run|merge_group|schedule|repository_dispatch|push|workflow_dispatch|release):|^on:.*(issue_comment|workflow_run|merge_group|schedule|repository_dispatch|push|workflow_dispatch|release)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.event\.pull_request\.|github\.(head|base)_ref' --
# GHA-FLOW-35 list 2: files on an event whose sha and ref are the default branch, then every sha or ref read
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^ *(issue_comment|workflow_run|schedule|repository_dispatch|check_suite|pull_request_target):|^on:.*(issue_comment|workflow_run|schedule|repository_dispatch|check_suite|pull_request_target)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.(sha|ref)([^_a-z]|$)|GITHUB_(SHA|REF)([^_A-Z]|$)' --
# GHA-FLOW-36: every workflow_run.pull_requests read
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -F 'workflow_run.pull_requests' --
# GHA-FLOW-37: files reading before with no created guard, then files reading head_commit with no deleted guard
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='event\.before' LACKS='event\.created' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='event\.head_commit' LACKS='event\.deleted' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-38: closed-type files with no merged guard
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='types:.*[[ ,]closed|^ *- *closed *$' LACKS='pull_request\.merged|action[[:space:]]*!=[[:space:]]*.closed' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-39: files with a release trigger that mention a non-published type; read each file
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*release:' ALSO='types:.*(created|prereleased|released)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-FLOW-39: the bare on: release form; read each hit
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E '^on:[^#]*release' --
# GHA-FLOW-66: an event name used as a payload key. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'github\.event\.(push|workflow_dispatch|schedule|tag|branch|commit|create|delete)\.' --
```

## Wrong and Right

Data-reader split (GHA-SEC-05, GHA-SEC-06, GHA-SEC-07).

```yaml
# wrong: PR code runs with a write token
on: pull_request_target
jobs:
  test:
    steps:
      - uses: actions/checkout@0000000000000000000000000000000000000000 # v7.0.1
        with:
          ref: ${{ github.event.pull_request.head.sha }}
      - run: npm test
# right: build under pull_request, then a privileged job reads only an artifact
on: pull_request
# ... build and test here with a read token, upload the result as an artifact ...
# a separate workflow_run workflow downloads that artifact into $RUNNER_TEMP and posts validated text only
```

Comment handler (GHA-SEC-08).

```yaml
# wrong
if: github.event.comment.author_association == 'MEMBER'
# right: a step calls the permission API and the job continues only on admin or write
- env:
    GH_TOKEN: ${{ github.token }}
    LOGIN: ${{ github.event.comment.user.login }}
  run: |
    perm=$(gh api "repos/$GITHUB_REPOSITORY/collaborators/$LOGIN/permission" --jq .permission)
    case "$perm" in admin|write) ;; *) exit 1;; esac
```

Schedule (GHA-FLOW-29, GHA-FLOW-30).

```yaml
# wrong
on:
  schedule:
    - cron: '0 * * * *'
# right
on:
  schedule:
    - cron: '17 3 * * *'
  workflow_dispatch:
```

Alert condition (GHA-FLOW-32).

```yaml
# wrong
alert:
  if: failure() && github.event_name == 'schedule'
# right
alert:
  if: always() && github.event_name == 'schedule' && (contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled'))
```

Payload read (GHA-FLOW-35).

```yaml
# wrong: under issue_comment this is empty, and the checkout falls back to the default branch
ref: ${{ github.event.pull_request.head.sha }}
# right: resolve the head once, after the permission check of GHA-SEC-08
- env:
    GH_TOKEN: ${{ github.token }}
    PR: ${{ github.event.issue.number }}
  run: gh api "repos/$GITHUB_REPOSITORY/pulls/$PR" --jq .head.sha
```

## What Agents Get Wrong Here

Ranked by how often each bites.

1. **Stale-era idioms.** The agent writes `pull_request_target` with a head checkout and a build "for fork CI with secrets", treats `GITHUB_SHA` as the PR head, and switches a red Dependabot job to `pull_request_target`. Check: the GHA-SEC-05 and GHA-SEC-06 commands, and zizmor `dangerous-triggers`.
2. **Identity by label.** The agent gates a comment handler on `author_association == 'MEMBER'` and calls it authorisation. Check: the GHA-SEC-08 command and the permission call in the job.
3. **Silencing the guard.** The agent adds `allow-unsafe-pr-checkout: true` or a broad zizmor ignore to turn a run green, or copies `ignore[dangerous-checkout]` from the docs, sees the finding persist and widens the ignore. Check: every `allow-unsafe-pr-checkout` and `zizmor: ignore` hit has a reason on the same or the previous line, and the last GHA-SEC-06 command prints nothing.
4. **Silence read as health.** The agent assumes a scheduled run always happens and that its failure reaches the team. The failure mail goes to the last cron editor, and a delayed, dropped or disabled run leaves no trace. The agent also writes `cron: '0 * * * *'` as the default, adds `schedule:` without `workflow_dispatch:`, and "fixes" the 60-day disable with dummy commits. Check: the GHA-FLOW-29 to GHA-FLOW-32 commands, the heartbeat reading of GHA-FLOW-33 and the GHA-FLOW-34 `gh api` call.
5. **Cross-event payload transfer.** The agent copies a field that is valid under one event into a workflow triggered by another: `pull_request.head.sha` under `issue_comment`, `github.sha` as the PR head, `workflow_run.pull_requests[0]` on a fork, `before` on a new branch, `types: [closed]` with no `merged` check, `release: types: [created]`. All of it compiles and reads empty at run time, and neither linter flags it. Check: the GHA-FLOW-35 to GHA-FLOW-39 commands, read against each file's `on:`.
6. **Trusting tool silence.** The agent treats a clean zizmor run as covering `workflow_run` artifacts, `issue_comment` gates and head checkouts. zizmor misses the head checkout in `pull_request_target`, executing a downloaded artifact and `author_association` gates (measured, 2026-12-11). Check: run every privileged-trigger command of this file whatever zizmor printed.
