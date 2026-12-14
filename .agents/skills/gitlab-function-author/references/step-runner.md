# step-runner

The local test recipe for a GitLab Function and the measured behaviour of the runner that decides
whether the test is representative. Read it in steps 4 and 5 of `gitlab-function-author`. The rows
are in the `gitlab-ci-quality-reference` skill. This file maps the recipe to them and restates no
row.

Contents: [Status](#status) · [Local test recipe](#local-test-recipe) ·
[What a local run does not prove](#what-a-local-run-does-not-prove) ·
[Measured runner notes](#measured-runner-notes) · [Not measured](#not-measured)

## Status

As of 2026-12, GitLab Functions is an Experiment, subject to breaking changes, and OCI loading
needs Runner 18.9 or newer [GL-F37]. The newest step-runner release is v0.46.0 [GL-F38]. Runner
19.6.2 bundles step-runner 0.46.0 [GL-F39]. A v0.47.0 entry in the step-runner changelog is not a
release: never print it as available (GL-FUNC-16). On the docker executor, a `run:` job needs no
install and no flag, because the helper image is the step runner. Never name a feature flag for it.

## Local test recipe

`templates/test.sh` is this recipe as a script. It needs `step-runner` and `jq` on `PATH`, and its
`--self-test` proves the assertions go red before you trust a green run.

1. Run the function through its directory. A local reference starts with `./` or `/`, and `.` or
   `../x` work too. Pass each input as its own flag. Values are parsed as YAML.

   ```sh
   step-runner run ./fn --inputs name=bob --inputs count=3 --step-results-file "$F"
   ```

2. Assert on the results file: `.status` is `success`, and the declared output sits at
   `.subStepResults[0].outputs.<name>`.
3. Run once more with a misspelt input name. It must fail with `function does not accept input with
   name "cuont"`. Step-runner v0.46.0 rejects an undeclared input. It does not check the type of a
   value, so only a real call guards a type (GL-FUNC-13).
4. Delete the results file on every exit path. It held the job token in inputs, outputs and env in
   a local run (GL-FUNC-14).

The `step-runner ci` subcommand is documented as temporary and sees only variables prefixed `CI_`,
`GITLAB_` and `DOCKER_`. Never build a test on it (GL-FUNC-13).

## What a local run does not prove

| Not proved | Why | Row |
|---|---|---|
| Job variables reach the function | a local run sees the whole environment, a job sees job variables only through `vars` | GL-FUNC-06 |
| A secret stays out of the log | `sensitive: true` printed in clear in the job log; only a masked CI/CD variable became `[MASKED]` | GL-FUNC-14 |
| Registry login works | the runner needs a `docker/auth` step for a private pull | GL-FUNC-10 |
| The published image resolves | publish and consume ran only through a pipeline | GL-FUNC-09 |

## Measured runner notes

Measured on GitLab CE 19.6.3 with Runner 19.6.2, docker executor, Linux amd64 (as of 2026-12-11
[GL-F48]). Other stacks are not covered.

| Observation | What to do | Row |
|---|---|---|
| `vars` held every job variable, including a plain `variables:` key and `CI_COMMIT_SHA`. Shell `$X` was empty for all of them, and `${{ env.X }}` failed with `attribute not found` | read job variables as `${{ vars.NAME }}`, and map them to `env:` before a script reads them | GL-FUNC-06 |
| A commit message carrying `$(touch ...)` created a file when read as `${{ vars.CI_COMMIT_MESSAGE }}` inside a script, and printed inert through an `env:` copy | never put `${{ }}` in a script body or a `-c` command | GL-FUNC-05 |
| The server rejected a job with both `run:` and `script:`. It accepted a top-level or `default:` `before_script`, and the runner skipped it with no warning | put setup into a `run:` step | GL-FUNC-04 |
| A Variable-type `DOCKER_AUTH_CONFIG` did not authenticate a pull: `UNAUTHORIZED`. The same pull after a `docker/auth` step ran | log in with the `docker/auth` step and a masked variable | GL-FUNC-10 |
| A `generic/generic` image ran on an amd64 runner. An image published for arm64 only failed with `no image matching platform linux/amd64 or generic/generic` | publish scripts once as `generic/generic`, binaries once per `os/arch` | GL-FUNC-17 |
| Local `step-runner run` v0.46.0 (linux-amd64, 2026-12-11) loaded a function whose input carried `description`, `options` and `regex`, and one with an unknown key (`foo`), and ran it (exit 0). A hyphenated input name failed at load with `validating spec schema: jsonschema validation failed`. The published `spec.json` rejects all of these, and `func_yml.sh` reports them | write only `type`, `default` and `sensitive`; do not claim the runtime refuses an extra key. The runner path on 19.6.2 is not measured | GL-FUNC-07 |
| Build, publish and consume ran as three jobs with `function-image.tar` as an artifact between the first two | keep the two-job shape | GL-FUNC-09 |
| `${{ func_dir }}` was absolute on the runner, and at job level it was the project directory | never assume a relative path | GL-FUNC-13 |

## Not measured

GitLab.com (19.7), Runner 18.9 to 19.5, the Kubernetes, Shell and Windows executors, the results file
on the runner path, publish authentication on the runner, `cache:`, `artifacts:` and `services:`
with `run:`, and `version: ${{ vars.CI_COMMIT_TAG }}` in a pipeline. Say so when a user depends on
one of them.
