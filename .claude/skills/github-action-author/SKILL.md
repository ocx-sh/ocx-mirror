---
name: github-action-author
description: Step-by-step authoring of a reusable GitHub Actions unit, from choosing between a composite, JavaScript or Docker action and a reusable workflow, writing action.yml or the workflow_call contract with typed inputs, outputs and named secrets, pinning what it calls, testing it with a self-test workflow on hosted runners, and versioning and releasing it with immutable vX.Y.Z releases and a moving major tag. Use when someone asks to create, port, test, version or release a GitHub Action or a reusable workflow, or to turn repeated workflow steps into one. Not for an ordinary workflow edit, which the github-actions-quality rule covers on load, and not for GitLab components or functions.
license: Apache-2.0
metadata:
  summary: Authors, tests and releases a composite, JavaScript or Docker action or a reusable workflow against the GHA-UNIT, GHA-PIN and GHA-GATE rows
  keywords: github-actions,action.yml,composite-action,javascript-action,docker-action,reusable-workflow,workflow_call,self-test,immutable-releases,semver,major-tag,github-action-author
  grim.requires.skills.github-actions-quality-reference: "./github-actions-quality-reference:0"
---

# github-action-author

Contents: [Stop condition](#stop-condition) · [Before you start](#before-you-start) ·
[1 Pick the kind](#1-pick-the-kind) · [2 Write the contract](#2-write-the-contract) ·
[3 Pin what it calls](#3-pin-what-it-calls) · [4 Self-test](#4-self-test-it) ·
[5 Gate](#5-run-the-gate) · [6 Release](#6-release) · [7 Hand off](#7-hand-off) ·
[Decision points](#decision-points) · [Refuse](#refuse) ·
[What agents get wrong](#what-agents-get-wrong-here) · [Dates and versions](#dates-and-versions) ·
[Siblings](#siblings)

The `github-actions-quality` rule loads when an agent edits a workflow or an `action.yml`. This
skill is the explicit trigger: build a shared unit from nothing, or turn repeated steps into one,
and carry it through test and release. It cites rule IDs and never restates a row. The rows, their
rationale and their verification live in the `github-actions-quality-reference` skill.

A unit is an action (composite, JavaScript or Docker) or a reusable workflow. An ordinary workflow
edit does not need this skill.

## Stop condition

Stop when the unit has a self-test run that is green on every OS its README claims, every Gate step
of the `github-actions-quality` rule has a pass, a finding or a named `did not run:` with its
reason, and the hand-off in step 7 is written. Stop at step 6 and ask before any release, tag or
publish that was not requested in so many words. Findings in files the change does not touch go
under `pre-existing findings:` and do not block. Re-run the Gate at most 3 times after the first
run, then report what remains and stop. A green Gate proves the static contracts. It does not prove
the unit works on a runner: only the step 4 run does that.

## Before you start

- `GHA_REF` is the `github-actions-quality-reference` skill and `GHA_AUTHOR` is this skill. Resolve
  both to the first directory that exists, project install first, global install second, catalog
  checkout third. A value the caller already set stays.

  ```sh
  for d in .claude/skills "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills" skills; do
    [ -d "$d/github-actions-quality-reference" ] && : "${GHA_REF:=$d/github-actions-quality-reference}"
    [ -d "$d/github-action-author" ] && : "${GHA_AUTHOR:=$d/github-action-author}"
  done
  export GHA_REF GHA_AUTHOR GHA_CHECKS="$GHA_REF/checks" CHECKS="$GHA_REF/checks"   # CHECKS is the name the rule's Gate reads
  ```

  If `GHA_REF` is empty, print `did not run: github-actions-quality-reference not installed` and
  stop. Every later `$GHA_REF`, `$GHA_AUTHOR` and `$GHA_CHECKS` means this resolution, and
  `templates/` in this file means `$GHA_AUTHOR/templates/`.
- A project-level install under `.claude/skills/` carries templates and fixtures full of
  placeholders, and the Gate, the pin check and zizmor would read them as the unit's files. Add the
  install to the local exclude before the first run, and never commit it into the repository that
  holds the unit. `.git` is a file in a linked worktree or a submodule, so ask git for the path:
  `p=$(git rev-parse --git-path info/exclude) && mkdir -p "$(dirname "$p")" && printf '%s\n' '.claude/skills/' >> "$p"`.
- The Gate reads three files the repository may lack. Create each that is missing. Test every
  spelling and both places: zizmor reads `zizmor.yml` and `zizmor.yaml` at the root and under
  `.github/`, and actionlint reads `.github/actionlint.yaml` and `.github/actionlint.yml` (measured
  2026-12-11, zizmor 1.33.1, actionlint 1.7.12). A second file beside an existing policy takes
  precedence over it and silently replaces it: one repository with a `forbidden-uses` allow-list
  went from 54 findings to 66 after a copy. When any spelling exists, keep that policy, do not copy
  the template, and name the file in the hand-off.

  ```sh
  mkdir -p .github/schemas
  find .github -maxdepth 1 -name 'actionlint.y*ml' | grep -q . || cp "$GHA_REF/templates/actionlint.yaml" .github/actionlint.yaml   # staleness shim (GHA-GATE-03)
  find . .github -maxdepth 1 -name 'zizmor.y*ml' | grep -q . || cp "$GHA_REF/templates/zizmor.yaml" .github/zizmor.yml   # (GHA-GATE-06)
  [ -f .github/schemas/github-action.json ] || curl -fsSL -o .github/schemas/github-action.json \
    https://raw.githubusercontent.com/SchemaStore/schemastore/master/src/schemas/json/github-action.json
  git hash-object .github/schemas/github-action.json   # [GHA-F11] records blob 659b89cf; a different hash means the schema moved, say so in the hand-off
  ```

  The `github.com/.../blob/...` URL in [GHA-F11] is the HTML view: use the raw URL above. With no
  network, run the schema layer from the copy `check-jsonschema` carries and label it:
  `git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r check-jsonschema --builtin-schema vendor.github-actions`,
  then write `schema: builtin vendor.github-actions, check-jsonschema 0.40.0, not the recorded blob`
  in the hand-off. That copy is another snapshot (blob `83068c48`, not `659b89cf`); it flagged all
  four planted classes of the vendored one on 2026-12-11 (bare boolean `default`, missing input
  `description`, `deprecation-message`, an unknown `runs.using`). With no `check-jsonschema` either,
  print `did not run: schema layer, schema not vendored` and go on.
- Tools the Gate needs: `actionlint`, `zizmor`, `shellcheck`, `check-jsonschema`, `jq`, `gh` and a
  POSIX shell. Name each missing one under `did not run:`; a missing tool is not a pass.
- Work from the repository root. Copy a template and edit the copy. Never edit the template.
- Read only the depth file a step names. Do not read the set.

## 1. Pick the kind

Input: the request and the repository. Output: one sentence for the job the unit does, the kind
and the reason.

State what the unit does for a consumer in one sentence. If it needs two sentences it is two
units. Apply GHA-UNIT-01 in this order and stop at the first constraint that rules the others out:

| Need | Kind |
|---|---|
| Windows or macOS runners | not Docker |
| Cleanup after the job (`post`) | JavaScript or Docker |
| Several jobs, `runs-on`, services, an `environment` gate or first-class `secrets:` | reusable workflow |
| None of the above | composite action |

Read `$GHA_REF/reusable-workflows.md` for a reusable workflow and `$GHA_REF/actions.md` for the
three action kinds. [references/unit-kinds.md](references/unit-kinds.md) maps each kind to its
template, its contract surface and its test shape.

Check the unit does not already exist: search the repository for the same steps repeated in two or
more workflows. If a unit exists, extend it. Never create a second one beside it.

Done: the one-sentence job, the kind and the constraint that chose it are written down.

## 2. Write the contract

Copy the template for the kind:

| Kind | Template |
|---|---|
| Composite action | `templates/composite/action.yml` |
| JavaScript action | `templates/javascript/action.yml` |
| Docker action | `templates/docker/action.yml` and `templates/docker/Dockerfile` |
| Reusable workflow | `templates/reusable/workflow.yaml` |

Write the contract before the body. An input list nobody can read is a contract nobody can keep.

- Inputs. Give each a `description`. A `workflow_call` input has a `type` (`boolean`, `number` or
  `string`) and either `required: true` or a `default` (GHA-UNIT-02). An action input is always a
  string: quote its `default` (`'false'`, `''`), because the vendored schema types `default` as a
  string and fails a bare `false` or an empty value that GitHub accepts (as of 2026-12, 2 of 4
  action repositories measured). Never rely on its `required: true`: give an optional input a
  `default` and enforce a mandatory one in code or in a first step that exits non-zero
  (GHA-UNIT-03).
- Outputs. A composite output carries `value: ${{ steps.<id>.outputs.<name> }}` and the step has
  that `id` (GHA-UNIT-05). A reusable workflow returns data only through `on.workflow_call.outputs`
  mapped from job outputs (GHA-UNIT-04).
- Secrets. A reusable workflow declares every secret it uses under `on.workflow_call.secrets`
  (GHA-UNIT-06). Callers pass them by name.
- Permissions. The calling job sets the ceiling. Every callee job asks for a subset (GHA-UNIT-07).
  Root `permissions: {}` in the callee.
- Concurrency. Leave the callee's `concurrency` unset, or give it a prefix no caller uses
  (GHA-FLOW-11).
- Bundled files. A composite action reaches its own scripts through `github.action_path`, passed
  in `env:` (GHA-UNIT-12). Never assume the workspace holds them. A composite that lives in the
  same repository and is called only by that repository's own workflows may reach a repository-root
  script (`./.github/scripts/x.sh`), because a local action needs that checkout first; the
  `action_path` form is for a script inside the action directory and for every unit another
  repository could call (SHOULD, so say which case applies in the hand-off).
- No `env:` at the top of `action.yml`. It is not a manifest key: the schema layer fails it
  (`Additional properties are not allowed ('env' was unexpected)`, measured 2026-12-11), and a
  `${{ env.X }}` in a step `with:` reads empty, so a version pin silently falls back to the
  default (`langchain` `uv_setup/action.yml`). Set the value in a step `env:`, or take it as an input.
- Same-repository references. Use `./` in the tests and wherever the unit runs on GHES or an old
  runner. Use `$/` only where the GHA-UNIT-09 floors hold.
- Runtime. A JavaScript action declares `runs.using: node24` (GHA-UNIT-10). A composite action
  declares no `pre`, `post`, `pre-if` or `post-if` (GHA-UNIT-11). A Docker action's final stage
  sets no `USER` and no `WORKDIR` (GHA-UNIT-15). A `USER root` line names the default user, which
  the docs say a Docker action must run as, and it blocks nothing: delete it, and read a
  `docker_final_stage.sh` hit on it as a note, not a defect.
- Deprecation. The key is `deprecationMessage`, camelCase (GHA-UNIT-13). Keep the old input and
  honour both for one minor release.
- Cache. A unit that restores or saves a cache exposes an input that switches it off, because
  GHA-CACHE-01 forbids a cache restore in a credential job and the caller can only comply through
  that input. Seen in `cli` `.github/actions/setup-go`: it caches with no off switch, so a release
  job can use it only by not calling it.
- Entrypoint. An action never evaluates text built from its inputs: no `eval`, `sh -c`,
  `bash -c "$INPUT"`, `shell: true` or JavaScript `exec` of a string. Pass arguments as an array
  (`"$@"`, `execFile`, `spawn` without a shell). The consumer rule GHA-SEC-02 assumes the action
  evaluates; the author is the one who stops it (GHA-UNIT-23). Seen in `hadolint-action`
  (`eval "$COMMAND"` over `$*` built from `${{ inputs.* }}`) and in `s3-sync-action`
  (`sh -c "aws s3 sync ... $*"`, so every `args:` word is shell-evaluated). Step 5 greps for it.
Every `${{ inputs.* }}` that reaches a shell goes through `env:` (GHA-SEC-01). Write the body last.

Delete the comment block at the top of each copied template (every line above `name:`) once you
have read it. Keep the inline comments that explain a why.

Done: the contract section of the file is complete, and this prints nothing, so no `EXAMPLE` is
left in a name, a description or a path (read each hit that is genuine prose):

```sh
git ls-files -z --cached --others --exclude-standard -- . ':(exclude,glob)**/dist/**' ':(exclude,glob)**/node_modules/**' ':(exclude)package-lock.json' | xargs -0 -r grep -n -H 'EXAMPLE'
```

## 3. Pin what it calls

Every `uses:` in the unit, including its own steps and the calls in its self-test, is a 40-hex SHA
with the exact `# vX.Y.Z` comment (GHA-PIN-01). Read `$GHA_REF/supply-chain.md` for the tiers.

Resolve each SHA when you write it, from the action's own repository:

```sh
gh api repos/OWNER/REPO/commits/vX.Y.Z --jq .sha
```

A repository that pins `@v5` names no exact version. List the tags of that major, then take the
highest `vX.Y.Z` whose `commits/<tag>` SHA equals the pinned one:

```sh
gh api repos/OWNER/REPO/git/matching-refs/tags/v5 --jq '.[].ref'
```

Never take a SHA from memory, from another workflow in the repository or from a blog (GHA-PIN-02).
The templates carry `0000000000000000000000000000000000000000` as a placeholder. A placeholder that
reaches a commit is a defect. This prints nothing when every pin is resolved (the `.claude/skills/`
exclude from Before you start keeps the installed skill out of it):

```sh
git ls-files -z --cached --others --exclude-standard | xargs -0 -r grep -n -H -E '@0{40}|sha256:0{64}'
```

| What | Rule |
|---|---|
| Remote `uses:` | 40-hex SHA and `# vX.Y.Z` (GHA-PIN-01, 02) |
| Image in `container:`, `services:`, `docker://` or a Dockerfile `FROM` | `name:tag@sha256:<64 hex>` (GHA-PIN-04) |
| Tool download inside a step | versioned URL and a digest from an independent source (GHA-PIN-05) |
| Same-repository action | `./`, committed in the repository (GHA-PIN-06) |
| Updater | Dependabot or Renovate covers `github-actions` (GHA-PIN-07). With neither, copy `$GHA_REF/templates/dependabot.yaml` to `.github/dependabot.yml` |

When `gh` cannot reach GitHub, leave the placeholder, list each unresolved pin under
`did not run:` and do not release.

Done: no tag ref and no placeholder remains, or each remaining one is listed as open, and an
updater config for `github-actions` exists.

## 4. Self-test it

Copy the self-test for the unit's kind to `.github/workflows/self-test.yml`: `templates/self-test-action.yaml`
for a composite, JavaScript or Docker action, `templates/self-test-workflow.yaml` for a reusable
workflow (GHA-UNIT-16). Each runs on `pull_request`, `merge_group`, `workflow_dispatch` and on
`push` to `main`; the release workflow requires a green run on the commit it releases.

- The caller uses `./` at the commit under review, after a checkout. The workflow template calls
  the callee as `./.github/workflows/<name>.yml`. Keep `./` here, because actionlint 1.7.12 checks
  no interface at a `$/` call site (GHA-UNIT-09, as of 2026-12 [GHA-F03]). The pedantic zizmor run
  of the Gate reports `self-repository` on every `./` call: the templates carry a one-line
  `# zizmor: ignore[self-repository]` with the reason. Keep that comment. Never disable the audit
  for the whole repository.
- Every output and every behaviour-changing input gets an assert step that exits non-zero. Values
  reach the shell through `env:`.
- The OS matrix lists every OS the README claims, as pinned labels (GHA-FLOW-16). A Docker action
  has a Linux row only.
- Give each job `timeout-minutes` and the caller job `permissions:` (GHA-FLOW-12).
- Add the aggregate gate job when the workflow feeds a required check (GHA-FLOW-01). Copy only the
  `gate:` job of `$GHA_REF/templates/gate-job.yaml` into the self-test file, and set its `needs:`
  to every job of that file. Keep the self-test's own `name`, `on` and `concurrency`.
- A JavaScript action also gets `templates/javascript/dist-check.yaml` as
  `.github/workflows/dist-check.yml`, and its job joins the gate's `needs:` (GHA-UNIT-14). Commit
  the built bundle on the default branch. A bundle built only at release and committed to the tag
  (`peaceiris/actions-gh-pages`, `JamesIves/github-pages-deploy-action`) leaves the `./` self-test
  with actionlint's `file "lib/index.js" does not exist ... "main" key in "runs"`.
- A test that must fail (a rejected input) runs the unit with `continue-on-error: true` and an `id`,
  then asserts `steps.<id>.outcome == 'failure'` in a later step that exits non-zero otherwise.
- Read an actionlint `property "X" is not defined` inside the self-test as a finding: the assert
  compares against an empty string and can never go red (seen 4 times in `tj-actions/changed-files`).
  Never skip a check job by actor identity (`if: github.actor != 'dependabot[bot]'`): a bot's pull
  request that edits `dist/` or a dependency is what the check is for (`tj-actions/changed-files`
  `test.yml` skips its `dist/` drift check that way).
- Plant one wrong expected value, run, and watch the job go red. Then restore it. A test never
  seen red proves nothing.

Run it on hosted runners. Push the branch and open the pull request or dispatch the workflow, then
read the run. Both triggers exist in the templates.
`act` runs logic only: never report an `act` run as evidence for OS coverage, outputs,
permissions or required inputs (GHA-GATE-13, GHA-GATE-14, `$GHA_REF/lint-stack.md`).

Done: a hosted run at the head commit is green on every claimed OS and its URL is recorded. If no
hosted run was possible, say `did not run: hosted self-test` and do not release.

## 5. Run the gate

Run the Gate fenced in the `github-actions-quality` rule, from the repository root, after every
edit. Steps 5 and 6 of that Gate apply to every unit that has an `action.yml`: the schema check
and the grep for `::set-output`, `::save-state` and `node12`, `node16`, `node20`.

- A JavaScript action also rebuilds `dist/` and fails on drift (GHA-UNIT-14).
- Run the Docker final-stage check, the two composite checks (each prints nothing when clean) and the
  local-reference check (GHA-UNIT-15, 05, 11, GHA-PIN-06). The file lists include new, untracked
  files: a plain `git ls-files` lists none of them while the unit is still uncommitted.
  `local_actions.sh` reads the index, so run `git add -N .` over the new files first (intent to
  add, no commit).

  ```sh
  npm ci --ignore-scripts && npm run build && git diff --exit-code -- dist/   # JavaScript action only
  sh "$GHA_CHECKS"/docker_final_stage.sh                                      # Docker action only
  git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r awk -f "$GHA_CHECKS"/composite_outputs.awk
  git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r awk -f "$GHA_CHECKS"/composite_prepost.awk
  sh "$GHA_CHECKS"/local_actions.sh
  # entrypoint and file-command checks over the scripts and sources the unit ships (prints a line per hit; read each, none may remain unexplained)
  git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.sh' ':(glob)src/**' ':(glob)**/action.yml' ':(exclude,glob)**/dist/**' ':(exclude,glob)**/node_modules/**' | xargs -0 -r grep -n -H -E '\beval\b|(sh|bash) -c|shell: *true|(^|[^[:alnum:]_.])exec\(|execSync\(|spawn(Sync)?\(|child_process|GITHUB_(ENV|PATH|OUTPUT)'
  ```

  Read each hit of the last command. An `eval` or a shell string built from an input is a defect
  (see Entrypoint in step 2). `exec.exec('git', [...])` of `@actions/exec` takes an argv array and
  is the compliant form: the pattern skips it (a `.exec(` call), and prints the `child_process`
  import line instead, so read the file for `cp.exec(` of a string. A `GITHUB_ENV`, `GITHUB_PATH` or `GITHUB_OUTPUT` write is GHA-SEC-03:
  check the value is validated and that a heredoc delimiter is random, never fixed.

The Gate fence ends most steps in `xargs`, which turns a child exit of 1 into 123, and its step 4
`grep` exits 1 when clean. Read the printed lines, never the exit status, and say so in the report.

Fix a finding in the unit, not in the linter's config. Never delete or rename a documented keyword
to silence a stale linter (GHA-GATE-03).

End the Gate output with the three lines by hand, in this shape (the rule's Gate section names the fields):

```text
ran: actionlint 1.7.12, zizmor 1.33.1 persona=pedantic online=yes, shellcheck 0.12.0, check-jsonschema 0.40.0; 3 workflow files, 1 action.yml
did not run: hosted self-test (no push allowed)
green does not cover: GHA-GATE-11 classes by ID, for example runner behaviour and hosted enforcement
```

Done: the Gate output ends with the `ran:`, `did not run:` and `green does not cover:` lines.

## 6. Release

Ask first. A release is publication, and a published immutable release cannot be undone.

When the owner has asked for the release, read `$GHA_REF/releases.md` and take these in order:

1. Pick the version. A change that matches any GHA-UNIT-21 interface list is a new MAJOR. A
   deprecation first ships as a MINOR with `deprecationMessage`. State the version and the reason.
2. Copy `templates/release.yaml` for a dispatch release. Its `prepare` job needs a green
   `self-test.yml` run on the dispatched commit: the self-test templates run on `push` to `main`
   for that reason. A release that starts on a pushed tag
   uses `$GHA_REF/templates/release-verify.yaml`, and the ancestry job runs before any publish job
   (GHA-FLOW-50). A tag or a release made by a workflow that must start another workflow (a
   `push: tags`, a `release: [released]` trigger) needs an App token, never `GITHUB_TOKEN`: its
   events other than `workflow_dispatch` and `repository_dispatch` start no run (GHA-FLOW-51).
   Otherwise do the follow-up in the same run, as the template does for the major tag.
   `peaceiris/actions-gh-pages` creates a release with the token and hangs `update-major-tag.yml`
   on `release: [released]` (read from the files, not run).
3. Cut the release as a draft with release immutability on, then publish it from the workflow
   (GHA-UNIT-19). Settings (immutability, the `release` environment, a tag ruleset on `v*`) are the
   owner's: list the missing ones as actions, do not try to set them.
4. Publish a release only for a full `vX.Y.Z` tag. `vMAJOR` is a plain git tag moved by the release
   workflow after the release is published (GHA-UNIT-18). Publish no `vMAJOR` below 1.0
   (GHA-UNIT-22).
5. Never use `actions/publish-immutable-action` (GHA-UNIT-20).
6. After the run, confirm `gh release verify vX.Y.Z` exits 0 and that the tag points at the tested
   commit.

Never push a tag, create a release or dispatch the release workflow on your own initiative.

Done: the release is verified, or the hand-off lists the exact commit, the version and the command
the owner runs.

## 7. Hand off

End with a summary the next agent can act on:

| Item | Content |
|---|---|
| Kind | The kind and the GHA-UNIT-01 constraint |
| Contract | A table of inputs (type, default), outputs, secrets and permissions |
| Pins | Count of pinned `uses:` and images, and each unresolved placeholder |
| Test run | The URL of the hosted run and the OS list |
| Gate | The three closing lines |
| Release plan | Version, bump reason, the settings still to change |

Done: the summary exists and every cell has content or the word `none`.

## Decision points

| Point | Decide | Default |
|---|---|---|
| Unit kind | GHA-UNIT-01 order | composite |
| JavaScript build tooling | Use the project's bundler. With none, take `templates/javascript/package.json` and `src/index.js` (esbuild and `@actions/core`), run `npm install` once and commit `package-lock.json` and `dist/` (GHA-UNIT-14) | the template bundler |
| Docker final stage | No `USER`, no `WORKDIR`, wrapper entrypoint (GHA-UNIT-15) | wrapper script |
| GHES consumers | Rule out `$/`. Keep `./` and note it (GHA-UNIT-09) | `./` |
| Pre-1.0 unit | No floating major tag (GHA-UNIT-22). Every minor may break | no floating tag |
| Release shape | Tag-driven (GHA-FLOW-50, 51) or dispatch (GHA-FLOW-52) | dispatch |
| Pin tier | Follow the repository: a `.github/workflows/actions.lock` means tag form (GHA-PIN-03) | SHA pins |

Ask the owner about the first row only when the constraints leave two kinds open. Ask about the
release shape when the repository has neither a release workflow nor a tag convention.

## Refuse

Decline, say which row forbids it, and offer the compliant form.

- Invent a SHA, or write one from memory (GHA-PIN-02). Resolve it or leave the placeholder.
- Publish a floating `vMAJOR` below 1.0 (GHA-UNIT-22).
- Use `actions/publish-immutable-action` (GHA-UNIT-20).
- Declare `pre:` or `post:` in a composite action (GHA-UNIT-11). Use a JavaScript action.
- Write `runs.using: node20`, `node16` or `node12`, or `::set-output` (GHA-UNIT-10, GHA-GATE-10).
- Name a release `vMAJOR` (GHA-UNIT-18).
- Give the callee and its caller the same concurrency group (GHA-FLOW-11).
- Use `secrets: inherit` between a caller and a reusable workflow (GHA-UNIT-06).
- Call an `act` run a test of OS coverage or permissions (GHA-GATE-13).
- Push a tag or publish a release unasked.

## What agents get wrong here

Cite the row; the fix is in the depth file.

- Pick Docker for a job that needs a Windows or macOS runner, or a composite for a job that needs
  cleanup after the job (GHA-UNIT-01, 11).
- Count on `required: true` of an action input, and ship a mandatory input with no check
  (GHA-UNIT-03).
- Declare a composite output with no `value`, so every consumer reads an empty string
  (GHA-UNIT-05).
- Expect a callee's `env:` or `GITHUB_ENV` to reach the caller, or a caller's secrets to reach the
  callee with no `secrets:` entry (GHA-UNIT-04, 06).
- Call a bundled script by a workspace-relative path, and break every consumer (GHA-UNIT-12).
- Write `deprecation-message`, which is not a key (GHA-UNIT-13).
- Commit a JavaScript action with a stale `dist/` (GHA-UNIT-14).
- Leave `USER` or `WORKDIR` in the Docker final stage (GHA-UNIT-15).
- Test the unit through `owner/repo@<old-sha>`, which tests the past, or through a checkout of the
  unit's own repository at a defaulted published ref (`ref: ${{ inputs.action-ref || 'v4' }}`,
  `JamesIves` `integration.yml`) (GHA-UNIT-16).
- Switch the self-test caller to `$/` and lose the interface check (GHA-UNIT-09).
- Trust an `act` pass for output, permission or OS claims (GHA-GATE-13).
- Release as a `vMAJOR` release, which freezes that name for good (GHA-UNIT-18).
- Ship an interface change as a MINOR (GHA-UNIT-21).
- Tag with `GITHUB_TOKEN` and wonder why the release workflow never starts (GHA-FLOW-51).
- Write a tag-pushed release with no ancestry job, so any pushed tag publishes (GHA-FLOW-50).
- Ship an entrypoint that `eval`s or `sh -c`s a string built from an input (GHA-UNIT-23), or a
  cache with no off switch (step 2).
- Leave a template placeholder or a template instruction comment in the committed unit (step 2).

## Dates and versions

Read 2026-12-11. Each fact is a row of `$GHA_REF/references/facts.md`; when a row is past its
refresh interval, say so in the hand-off.

| Fact | Row |
|---|---|
| actionlint 1.7.12 rejects valid syntax, including `$/`, and checks no interface at a `$/` call site | [GHA-F03] |
| `$/` works in workflows from runner 2.336.0 and in action manifests from 2.338.0, not on GHES | [GHA-F33] |
| Node 20 retired 2026-09-23. JavaScript actions run on Node 24 | [GHA-F34] |
| Immutable releases are generally available since 2025-10-28 and cover new releases only | [GHA-F23] |
| Reusable workflows nest 10 levels deep and number 50 unique per top-level file | [GHA-F35] |
| `act` 0.2.99 is a logic smoke test only | [GHA-F12] |
| Current first-party majors, for choosing a tag to resolve | [GHA-F42] |
| actionlint, zizmor and check-jsonschema versions the Gate runs | [GHA-F01], [GHA-F04], [GHA-F10] |

Not studied: GitHub Enterprise Server behaviour, and a tag ruleset's effect on a workflow that
moves the floating major tag.

## Siblings

- `github-actions-quality-reference`: the rows, checks and templates this skill cites.
- `ci-diagnose`: a failing run of the self-test or the release workflow.
- `ci-review`: grade an existing unit or workflow against the rule set.
- `gitlab-component-author`, `gitlab-function-author`: the GitLab equivalents.
