# Unit kinds

What each kind of GitHub Actions unit offers, what it forbids, which template starts it and how
its contract, test and release differ. Read it in step 1 of `github-action-author`, after the
GHA-UNIT-01 order has named a candidate. The rows are in the `github-actions-quality-reference`
skill. This file maps a kind to the rows that bind it and restates none of them.

Contents: [Compare the kinds](#compare-the-kinds) · [Composite action](#composite-action) ·
[JavaScript action](#javascript-action) · [Docker action](#docker-action) ·
[Reusable workflow](#reusable-workflow) · [How a consumer calls each](#how-a-consumer-calls-each) ·
[What counts as the interface](#what-counts-as-the-interface) ·
[Test shape per kind](#test-shape-per-kind) · [Dates](#dates)

## Compare the kinds

| | Composite | JavaScript | Docker | Reusable workflow |
|---|---|---|---|---|
| Runs as | steps inside the caller's job | one Node process in the caller's job | one container in the caller's job | its own jobs, on its own runners |
| OS | any runner | any runner | Linux runners only | any runner its jobs name |
| Cleanup after the job | no `post` (GHA-UNIT-11) | `post:` | `post-entrypoint` | the callee's own jobs |
| Own `runs-on`, services, `environment` | no | no | no | yes |
| Secrets | passed as inputs or step `env:` | passed as inputs | passed as inputs | declared under `on.workflow_call.secrets` (GHA-UNIT-06) |
| Typed inputs | strings only | strings only | strings only | `boolean`, `number`, `string` (GHA-UNIT-02) |
| Returns data through | outputs with `value` (GHA-UNIT-05) | outputs set in code | outputs set in code | `on.workflow_call.outputs` (GHA-UNIT-04) |
| Starting file | `templates/composite/action.yml` | `templates/javascript/action.yml`, `package.json`, `src/index.js` | `templates/docker/action.yml` and `Dockerfile` | `templates/reusable/workflow.yaml` |
| Rows that bind it first | GHA-UNIT-03, 05, 11, 12, 13 | GHA-UNIT-03, 10, 14 | GHA-UNIT-03, 15, GHA-PIN-04 | GHA-UNIT-02, 04, 06, 07, GHA-FLOW-11 |

A reusable workflow cannot add steps to the calling job. An action cannot start a job. When the
need is a step inside the caller's job, the answer is an action. When the need is a whole job with
its own runner, services or environment gate, the answer is a reusable workflow.

## Composite action

- One `action.yml` with `runs.using: composite` and a `steps:` list. Every `run:` step names its
  `shell:`.
- Reaches its bundled scripts through `${{ github.action_path }}` passed in `env:` (GHA-UNIT-12).
- Calls other actions by SHA, in both pin tiers (GHA-PIN-01).
- Declares no `pre`, `post`, `pre-if` or `post-if`. When cleanup is needed, change the kind to
  JavaScript, or let a nested action carry its own post step (GHA-UNIT-11).
- Declares no `background` or `parallel` step (GHA-FLOW-17).
- Failure it hides: an output declared with no `value` reads as an empty string in every consumer
  and no linter objects (GHA-UNIT-05).

## JavaScript action

- `runs.using: node24` and `main: dist/index.js` (GHA-UNIT-10).
- `dist/` is committed. CI rebuilds it and fails on drift (GHA-UNIT-14): `templates/javascript/dist-check.yaml` is that job.
- Reads a mandatory input in code, with `core.getInput(name, { required: true })`, because
  `required: true` in the metadata is not enforced (GHA-UNIT-03).
- Cleanup: `post:` in the metadata, state passed with `core.saveState` and `core.getState`
  (GHA-UNIT-11).
- Writes outputs through the output file, never `::set-output` (GHA-GATE-10).
- Failure it hides: a stale `dist/` runs old code while the source reads right.

## Docker action

- `runs.using: docker` and `image: Dockerfile`, or a published image as `docker://` with a digest
  (GHA-PIN-04).
- Linux runners only. State it in the README. The self-test matrix has a Linux row only
  (GHA-UNIT-01, 16).
- The final stage of the Dockerfile sets no `USER` and no `WORKDIR`. A wrapper script is the
  entrypoint when the arguments need shell expansion, because exec-form `args` run with no shell
  (GHA-UNIT-15).
- Every `FROM` is pinned by digest (GHA-PIN-04).
- Failure it hides: a `USER` line makes `GITHUB_WORKSPACE` unreadable, and the action fails only
  when it touches the workspace.

## Reusable workflow

- `on.workflow_call` with typed `inputs`, named `secrets` and `outputs` mapped from job outputs
  (GHA-UNIT-02, 04, 06).
- Root `permissions: {}` and a `permissions:` block on every job, as a subset of the calling job's
  ceiling (GHA-UNIT-07).
- No `concurrency` shared with any caller (GHA-FLOW-11).
- Every job sets `timeout-minutes` and an exact runner label (GHA-FLOW-12, 16).
- Callers pass secrets by name and never `secrets: inherit` (GHA-UNIT-06).
- Limits as of 2026-12 [GHA-F35]: 10 levels of nesting and 50 unique reusable workflows in one
  top-level workflow file. Re-pass each secret at each nested call.
- Failure it hides: a caller's `env:` and `GITHUB_ENV` do not cross the call, so a value that works
  in a single workflow vanishes when the job moves into a callee (GHA-UNIT-04).

## How a consumer calls each

| Kind | Call |
|---|---|
| Action in another repository | `uses: OWNER/REPO@<40-hex SHA> # vX.Y.Z` (GHA-PIN-01) |
| Action in a subdirectory | `uses: OWNER/REPO/path/to/dir@<40-hex SHA> # vX.Y.Z` |
| Reusable workflow in another repository | `uses: OWNER/REPO/.github/workflows/NAME.yml@<40-hex SHA> # vX.Y.Z`, at the job level |
| Same repository, tests and GHES | `uses: ./path` or `uses: ./.github/workflows/NAME.yml` (GHA-UNIT-09) |
| Same repository on github.com | `uses: $/path`, where the GHA-UNIT-09 floors hold [GHA-F33] |

A reusable workflow is called from a job, never from a step. Its job has no `runs-on` and no
`steps`. An action is called from a step.

## What counts as the interface

GHA-UNIT-21 lists the changes that need a new MAJOR. Read the kind's surface against that list
before you pick the version:

| Kind | Surface a consumer can depend on |
|---|---|
| Composite action | input names and defaults, output names and formats, files and `PATH` changes, secrets read |
| JavaScript action | the same, plus `runs.using` |
| Docker action | the same, plus the OS it runs on and the base image's tools it exposes |
| Reusable workflow | input and secret names, output names, the permissions it asks for, the runner labels it uses |

A renamed repository or unit path is a break for every kind, because GitHub follows no redirects
for actions or reusable workflows (GHA-UNIT-21).

## Test shape per kind

| Kind | Self-test caller | Assert |
|---|---|---|
| Composite (`self-test-action.yaml`) | a job with a `uses: ./` step on a matrix of the claimed OS labels | each output, and one behaviour-changing input |
| JavaScript | the same, plus `templates/javascript/dist-check.yaml`, the CI job that rebuilds `dist/` | the same |
| Docker | the same on a Linux row only | the same |
| Reusable workflow (`self-test-workflow.yaml`) | a job with `uses: ./.github/workflows/NAME.yml`, then a second job that reads `needs.<job>.outputs` | each output; the interface check by actionlint catches a wrong input name |

Plant one wrong expected value and watch the job go red before you trust it (GHA-UNIT-16). A run of
`act` is a logic smoke test only (GHA-GATE-13).

## Dates

Read 2026-12-11. [GHA-F33] `$/` forms, [GHA-F34] Node 24, [GHA-F35] reusable-workflow limits.
