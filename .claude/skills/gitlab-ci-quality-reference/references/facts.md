---
title: GitLab CI Facts
summary: Dated GitLab CI/CD platform and tool facts for the gitlab-ci-quality set, one row per version, default, limit, maturity or measured behaviour, cited by id so no rule or depth file copies a value
---

# GitLab CI facts

Dated platform and tool facts for `gitlab-ci-quality-reference`. Rules and depth files keep no copy of a version, a default, a limit or a date unless it carries a fact ID or sits in the depth file's local-facts table with its source link and an "as of" date (values read or measured once, such as a Beta since 19.2 or a Runner 19.6.2 measurement). They cite a row as `GL-F37`. A row says what was true on its `verified` date, and a stale row is a finding of its own.

Contents: [Dates and Versions](#dates-and-versions) · [Refresh](#refresh) · [Registry](#registry) · [Notes](#notes)

## Dates and Versions

- Every row was fetched on 2026-12-11. Its `expect` pattern matched the fetched text after tags were stripped. A row marked measured in Notes was also run against a live server.
- Server behaviour was measured on GitLab CE 19.6.3 with Runner 19.6.2 (Docker executor, Linux amd64) [GL-F48]. gitlab.com ran 19.7 on that date and was not measured. A row that cites a GitLab release number (18.x, 19.x) comes from the documentation, and a row marked measured comes from the CE run.
- Tool rows describe yamllint 1.38.0, check-jsonschema 0.40.0, gitlab-ci-local 4.78.0, glab 1.138.0, step-runner v0.46.0 and Renovate 45.28.5.
- Provenance `platform` is GitLab documentation, a GitLab release or a measurement on the GitLab server. `independent` is a tool maintainer or a third-party project.
- GL-F37 is an Experiment: the feature can change or leave without notice, so a rule that depends on it names the row.
- Re-check early on these events: a GitLab minor release (a measured row is a 19.6.3 result), a gitlab-ci-local or check-jsonschema release, the removal of the legacy `retry:when` names and of release-cli in 20.0 (GL-F11, GL-F24), and any milestone for the job-token JWT default (GL-F29).

## Refresh

Every row carries `refresh_days`: 30 for tool versions, Experiment or Beta features and near dates; 90 for documented defaults and limits; 180 for stable paths and past dates. `skills/channel-publishing/checks/facts_check.py` fails on the first overdue row. Re-fetch the row and update `verified`. Never extend a date without fetching.

## Registry

Columns: `id, platform, fact, value, url, source_date, verified, refresh_days, provenance, expect`.

| id | platform | fact | value | url | source_date | verified | refresh_days | provenance | expect |
|---|---|---|---|---|---|---|---|---|---|
| GL-F01 | gitlab | `spec:inputs`; pipeline-level inputs | GA 17.0; 17.11 | https://docs.gitlab.com/ci/inputs/ | 2026-12-11 | 2026-12-11 | 180 | platform | spec:inputs |
| GL-F02 | gitlab | `spec:inputs:rules`; `posix_escape`; component context | 18.7; 18.6; GA 18.7 | https://docs.gitlab.com/ci/yaml/#speccomponent | 2026-12-11 | 2026-12-11 | 180 | platform | component |
| GL-F03 | gitlab | interpolation functions | `default()` GA 19.7 (flag 19.6); `split()` 19.2; array index GA 18.11; `options` on arrays 19.0 | https://docs.gitlab.com/ci/inputs/#default | 2026-12-11 | 2026-12-11 | 90 | platform | default |
| GL-F04 | gitlab | interpolation limits | 3 functions per block; block under 1 KB | https://docs.gitlab.com/ci/inputs/ | 2026-12-11 | 2026-12-11 | 180 | platform | 1 KB |
| GL-F05 | gitlab | input limits | 500 per `spec:inputs` section; 20 inputs per pipeline run | https://docs.gitlab.com/ci/yaml/#specinputs | 2026-12-11 | 2026-12-11 | 90 | platform | 500 |
| GL-F06 | gitlab | component limits | 100 per project (since 18.5); `spec` up to 256 KiB (19.7) | https://docs.gitlab.com/ci/components/ | 2026-12-11 | 2026-12-11 | 90 | platform | 256 |
| GL-F07 | gitlab | `component.*` in input defaults | not interpolated, by design | https://gitlab.com/gitlab-org/gitlab/-/work_items/601160 | 2026-06-02 | 2026-12-11 | 180 | platform | component |
| GL-F08 | gitlab | partial versions and `~latest` | Catalog-published only; never pre-releases | https://docs.gitlab.com/ci/components/#component-versions | 2026-12-11 | 2026-12-11 | 180 | platform | ~latest |
| GL-F09 | gitlab | Catalog tag acceptance (CE 19.6.3, measured) | accepts `1.0.0`, `v1.0.0`, `1.0.1-rc.1`, `1.0.0+build.1`; rejects `1.0` (422) | https://docs.gitlab.com/ci/components/ | 2026-12-11 | 2026-12-11 | 90 | platform | semantic |
| GL-F10 | gitlab | tag and version mutability (measured) | delete plus re-push moves `@x.y.z`; tag delete deletes the release | https://docs.gitlab.com/user/project/releases/ | 2026-12-11 | 2026-12-11 | 90 | platform | release |
| GL-F11 | gitlab | release-cli | deprecated 18.0; removal 20.0 (2027-08-18) | https://docs.gitlab.com/user/project/releases/release_cli/ | 2026-12-11 | 2026-12-11 | 90 | platform | deprecated |
| GL-F12 | glab | glab image | `registry.gitlab.com/gitlab-org/cli:v1.138.0` | https://gitlab.com/api/v4/projects/34675721/registry/repositories/3659784/tags/v1.138.0 | 2026-12-09 | 2026-12-11 | 30 | platform | v1.138.0 |
| GL-F13 | glab | `release:` keyword tooling | needs glab v1.58.0 or later on `$PATH` | https://docs.gitlab.com/user/project/releases/#gitlab-cli-version-requirement | 2026-12-11 | 2026-12-11 | 180 | platform | 1.58.0 |
| GL-F14 | gitlab | `include:integrity` | 17.9, `remote` only | https://docs.gitlab.com/ci/yaml/#includeintegrity | 2026-12-11 | 2026-12-11 | 180 | platform | integrity |
| GL-F15 | gitlab | `include:cache` | experiment 18.9, GA 19.0; 1 hour default, 1 day max | https://docs.gitlab.com/ci/yaml/ | 2026-12-11 | 2026-12-11 | 180 | platform | cache |
| GL-F16 | gitlab | include limits | 150 per pipeline, duplicates counted; 30 s to resolve | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/yaml/_index.md | 2026-12-11 | 2026-12-11 | 90 | platform | 150 |
| GL-F17 | gitlab | `only`/`except` | deprecated, no removal milestone | https://docs.gitlab.com/ci/yaml/deprecated_keywords/ | 2026-12-11 | 2026-12-11 | 90 | platform | except |
| GL-F18 | gitlab | `rules:changes` | 50 patterns per section; `changes:regexp` 19.2, 255 characters | https://docs.gitlab.com/ci/yaml/ | 2026-12-11 | 2026-12-11 | 90 | platform | regexp |
| GL-F19 | gitlab | `trigger:strategy` | `mirror` 18.2; `depend` "not recommended"; default success once the child exists | https://docs.gitlab.com/ci/yaml/#triggerstrategy | 2026-12-11 | 2026-12-11 | 180 | platform | mirror |
| GL-F20 | gitlab | downstream limits | 2 child levels; 1000 downstream per hierarchy | https://docs.gitlab.com/ci/pipelines/downstream_pipelines/ | 2026-12-11 | 2026-12-11 | 180 | platform | 1000 |
| GL-F21 | gitlab | `trigger:forward` defaults | `yaml_variables: true`, `pipeline_variables: false` | https://docs.gitlab.com/ci/yaml/#trigger | 2026-12-11 | 2026-12-11 | 180 | platform | forward |
| GL-F22 | gitlab | cancel defaults | `interruptible: false`; `on_new_commit: conservative`; `on_job_failure: none` | https://docs.gitlab.com/ci/yaml/#interruptible | 2026-12-11 | 2026-12-11 | 180 | platform | interruptible |
| GL-F23 | gitlab | project timeout | default 60 min; runner `maximum_timeout` caps every job | https://docs.gitlab.com/ci/pipelines/settings/ | 2026-12-11 | 2026-12-11 | 180 | platform | 60 minutes |
| GL-F24 | gitlab | `retry` | `max` 0 to 2; legacy `when` values deprecated 19.1, removal 20.0 | https://docs.gitlab.com/update/deprecations/ | 2026-12-11 | 2026-12-11 | 90 | platform | retry |
| GL-F25 | gitlab | 19.1 failure-reason split | registry and DNS failures move to `runner_external_dependency_failure` | https://gitlab.com/gitlab-org/gitlab/-/raw/master/doc/ci/yaml/_index.md | 2026-12-11 | 2026-12-11 | 90 | platform | runner_external_dependency_failure |
| GL-F26 | gitlab | `resource_group` process modes | API only; default `unordered` | https://docs.gitlab.com/api/resource_groups/ | 2026-12-11 | 2026-12-11 | 180 | platform | unordered |
| GL-F27 | gitlab | merge settings defaults | `only_allow_merge_if_pipeline_succeeds` and `allow_merge_on_skipped_pipeline` both `false` on a new CE 19.6.3 project | https://docs.gitlab.com/user/project/merge_requests/auto_merge/ | 2026-12-11 | 2026-12-11 | 90 | platform | pipeline |
| GL-F28 | gitlab | `CI_JOB_JWT*` | removed in 17.0 | https://docs.gitlab.com/update/deprecations/ | 2026-12-11 | 2026-12-11 | 180 | platform | CI_JOB_JWT |
| GL-F29 | gitlab | job token JWT default | no milestone for an all-project default | https://docs.gitlab.com/ci/jobs/ci_job_token/ | 2026-12-11 | 2026-12-11 | 30 | platform | JWT |
| GL-F30 | gitlab | job-token Git push | same-project GA 18.4, cross-project 19.1; a job-token push starts no pipeline | https://docs.gitlab.com/ci/jobs/ci_job_token/ | 2026-12-11 | 2026-12-11 | 90 | platform | 18.4 |
| GL-F31 | gitlab | `sub` components | fresh default `["project_path","ref_type","ref"]`; array order is segment order (measured) | https://docs.gitlab.com/ci/secrets/id_token_authentication/ | 2026-12-11 | 2026-12-11 | 90 | platform | project_path |
| GL-F32 | gitlab | AWS condition keys | GitLab.com: `sub`, `aud`, `project_id`, `namespace_id`, `ref_protected`, `pipeline_source`; self-managed: `sub` and `aud` only | https://docs.gitlab.com/ci/cloud_services/aws/ | 2026-12-11 | 2026-12-11 | 90 | platform | project_id |
| GL-F33 | gitlab | pipeline-variable role default | docs say `maintainer` on self-managed; fresh CE 19.6.3 measured `developer` | https://docs.gitlab.com/ci/variables/ | 2026-12-11 | 2026-12-11 | 30 | platform | Maintainer |
| GL-F34 | gitlab | Secrets Manager | GA 19.5, Premium and Ultimate | https://docs.gitlab.com/ci/secrets/secrets_manager/ | 2026-12-11 | 2026-12-11 | 30 | platform | Secrets Manager |
| GL-F35 | gitlab | cache `-protected` suffix | set when the ref is protected, or when a Maintainer or Owner starts the pipeline | https://docs.gitlab.com/ci/caching/ | 2026-12-11 | 2026-12-11 | 90 | platform | -protected |
| GL-F36 | gitlab | hosted untagged default | `saas-linux-small-amd64`, image `ruby:3.1` | https://docs.gitlab.com/ci/runners/hosted_runners/linux/ | 2026-12-11 | 2026-12-11 | 90 | platform | saas-linux-small-amd64 |
| GL-F37 | gitlab | GitLab Functions status | Experiment; OCI loading floor Runner 18.9 | https://docs.gitlab.com/ci/functions/ | 2026-12-11 | 2026-12-11 | 30 | platform | 18.9 |
| GL-F38 | step-runner | step-runner releases | v0.46.0 latest (2026-11-27); v0.47.0 in CHANGELOG only | https://gitlab.com/api/v4/projects/52469398/releases | 2026-12-11 | 2026-12-11 | 30 | platform | v0.46.0 |
| GL-F39 | gitlab-runner | Runner bundle | Runner 19.6.2 helper embeds step-runner 0.46.0; `exec` subcommand absent | https://gitlab.com/api/v4/projects/gitlab-org%2Fgitlab-runner/releases?per_page=8 | 2026-12-02 | 2026-12-11 | 30 | platform | v19.6.2 |
| GL-F40 | gitlab | Duo prompt-injection detection default | "Log only" | https://docs.gitlab.com/user/duo_agent_platform/security_threats/ | 2026-12-11 | 2026-12-11 | 30 | platform | Log only |
| GL-F41 | gitlab | Duo custom flows | GA 19.2; pipeline-event triggers introduced 18.9 | https://docs.gitlab.com/user/duo_agent_platform/flows/custom/ | 2026-12-11 | 2026-12-11 | 90 | platform | flows |
| GL-F42 | yamllint | yamllint | 1.38.0 | https://pypi.org/pypi/yamllint/json | 2026-12-11 | 2026-12-11 | 30 | independent | 1.38.0 |
| GL-F43 | gitlab-ci-local | gitlab-ci-local | 4.78.0; no `run:`, `workflow:rules` suppression, `resource_group` or `timeout` | https://github.com/firecow/gitlab-ci-local/releases | 2026-12-08 | 2026-12-11 | 30 | independent | 4.78.0 |
| GL-F44 | glab | `glab ci lint` | glab 1.138.0 always POSTs (needs `api`); exit 0 valid, 1 everything else | https://gitlab.com/gitlab-org/cli/-/raw/v1.138.0/internal/commands/ci/lint/lint.go | 2026-12-09 | 2026-12-11 | 90 | platform | lint |
| GL-F45 | gitlab | lint API authentication | `ci_lint_api_require_authentication` introduced 19.6; `false` on a fresh CE 19.6.3 | https://docs.gitlab.com/api/lint/ | 2026-12-11 | 2026-12-11 | 90 | platform | ci_lint_api_require_authentication |
| GL-F46 | checkov | Checkov GitLab checks | 3.4.14; CKV_GITLABCI_3 always passes | https://www.checkov.io/5.Policy%20Index/gitlab_ci.html | 2026-12-11 | 2026-12-11 | 90 | independent | CKV_GITLABCI |
| GL-F47 | kics | KICS incidents | GitHub Action compromised 2026-03-23; Docker tags overwritten 2026-04-22 | https://wiz.io/blog/teampcp-attack-kics-github-action | 2026-03-23 | 2026-12-11 | 180 | independent | KICS |
| GL-F48 | gitlab | measured stack | CE 19.6.3, runner 19.6.2 (docker, Linux amd64); gitlab.com 19.7 not measured | https://hub.docker.com/v2/repositories/gitlab/gitlab-ce/tags?page_size=50&name=19. | 2026-12-11 | 2026-12-11 | 30 | platform | 19.6.3 |
| GL-F49 | renovate | Renovate on components | 45.28.5: tag pins bumped; `@<sha> # x.y.z` skipped without a custom manager | https://docs.renovatebot.com/modules/manager/gitlabci/ | 2026-12-11 | 2026-12-11 | 30 | independent | GitLab CI |
| GL-F50 | gitlab | pipeline limits | `needs` 50 per job; `extends` depth 11; YAML 2 MB, depth 100 | https://docs.gitlab.com/administration/cicd/limits/ | 2026-12-11 | 2026-12-11 | 180 | platform | 2 MB |
| GL-F51 | check-jsonschema | check-jsonschema | 0.40.0; vendored GitLab schema refreshed 2026-11-27 | https://github.com/python-jsonschema/check-jsonschema/blob/main/CHANGELOG.rst | 2026-11-27 | 2026-12-11 | 30 | independent | 0.40.0 |
| GL-F52 | gitlab | `options` limit | 50 `options` per input | https://docs.gitlab.com/ci/yaml/ | 2026-12-11 | 2026-12-11 | 180 | platform | 50 options per input |

## Notes

- Measured on CE 19.6.3 (the page documents only part of the value): `GL-F09`, `GL-F10`, `GL-F27`, `GL-F31`, `GL-F33`, `GL-F45` and the quoted CI Lint behaviour. `GL-F33` records a disagreement between the documentation (`maintainer`) and the fresh server (`developer`).
- `GL-F37`: the Docker executor page ([docs](https://docs.gitlab.com/runner/executors/docker/)) still names `FF_USE_NATIVE_STEPS` (introduced 17.6.0, disabled by default). A `run:` job ran on Runner 19.6.2 without it; 18.9 to 19.5 was not measured.
- `GL-F07`: the issue is closed by design, and the behaviour is a silent literal. A lint run reports no error, and the literal reaches `merged_yaml`.
- `GL-F12`: the URL is the registry API entry for the tag. The registry's own tag list needs authentication. The `latest` tag shared the digest of `v1.138.0` on 2026-12-11.
- `GL-F39`: the runner release list shows v19.6.2. That the helper embeds step-runner 0.46.0 and ships no `exec` subcommand is a local measurement of the helper image.
- `GL-F42`: the URL is the PyPI JSON entry, because the project page does not survive tag stripping.
- `GL-F49`: the page documents the `gitlabci` manager and spells it "GitLab CI". The value (tag pins bumped, SHA pins with a trailing version comment skipped without a custom manager) was measured with Renovate 45.28.5 in lookup mode and is not on the page.
