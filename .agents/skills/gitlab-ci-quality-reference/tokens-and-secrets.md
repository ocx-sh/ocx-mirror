---
title: GitLab Job Tokens, ID Tokens, Secrets, Fork Merge Requests, Deploy Environments and Duo Flows
summary: The GL-SEC rows for CI_JOB_TOKEN, id_tokens and OIDC trust policies, credential jobs, masking, protected and scoped variables, fork pipelines, protected environments and approvals, and Duo agent flows
---

# GitLab Job Tokens, ID Tokens, Secrets, Fork Merge Requests, Deploy Environments and Duo Flows

Owns who may run a job that holds a credential and how a job proves its identity: `CI_JOB_TOKEN`, `id_tokens`, OIDC trust policies, secret delivery, masking, variable flags, fork pipelines, protected environments and Duo flow settings. Caches, images, runners and tool downloads are GL-SEC-15 to 22, 27, 31 and 33. Ref rules for deploys that hold no credential, and downstream variable hand-off, are GL-FLOW-23 and GL-FLOW-29. Shell quoting of `$CI_*` in `script:` is SH-CI-28 and SH-CI-29. Passing run parameters as `spec:inputs` is GL-INPUT.

Contents: [Dates and Versions](#dates-and-versions) · [Tokens and OIDC](#tokens-and-oidc) ·
[Variables, Secrets and Fork MRs](#variables-secrets-and-fork-mrs) ·
[Deploy Environments](#deploy-environments) · [Duo Flows](#duo-flows) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

GL-SEC-07, 10, 11, 14, 23 and 25 are project, group or runner settings. No file shows them, so a file-loaded rule cannot check them. Read them with GET calls when a token is present, and otherwise list them as not run.

Blocks run from the repository root. `CHECKS` is set as in the rule's Gate section (`CHECKS=.claude/skills/gitlab-ci-quality-reference/checks`). `T` is a token that can read the project, `GL` the instance URL and `ID` the project id. An empty file list reads as a pass, so run the canary first.

```sh
# canary: any output means the pipeline file list is empty
sh "$CHECKS"/gl_files.sh all | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
```

## Dates and Versions

Read and measured 2026-12-11. Server tests ran on a throwaway GitLab CE 19.6.3 with Runner 19.6.0 and 19.6.2, docker executor, Linux amd64 [GL-F48]. gitlab.com, tier defaults and every Premium or Ultimate feature were not measured. Re-check a row when GitLab ships a minor release, or after 3 months.

| Fact | Where |
|---|---|
| `CI_JOB_JWT`, `CI_JOB_JWT_V1` and `CI_JOB_JWT_V2` were removed in 17.0 | [GL-F28] |
| The JWT job token has no default for all projects and no milestone (as of 2026-12) | [GL-F29] |
| Job-token Git push: same project GA 18.4, cross project 19.1. A job-token push starts no pipeline | [GL-F30] |
| `sub` components: a fresh project defaults to `["project_path","ref_type","ref"]`, and array order is segment order | [GL-F31] |
| AWS condition keys: GitLab.com has `sub`, `aud`, `project_id`, `namespace_id`, `ref_protected`, `pipeline_source`. Self-managed has `sub` and `aud` only | [GL-F32] |
| Pipeline-variable role: the docs say `maintainer` on self-managed, a fresh CE 19.6.3 project measured `developer` | [GL-F33] |
| Secrets Manager is GA in 19.5, on Premium and Ultimate | [GL-F34] |
| Cache `-protected` suffix follows the role of the user who starts the pipeline | [GL-F35] |
| Duo prompt-injection detection defaults to "Log only" | [GL-F40] |
| Duo custom flows are GA in 19.2 | [GL-F41] |

Local facts, not in the registry. Read or measured 2026-12-11.

| Fact | Value (as of 2026-12) | Source |
|---|---|---|
| Job token size | The JWT format is about 800 characters, the legacy format about 30 | [job token](https://docs.gitlab.com/ci/jobs/ci_job_token/) |
| ID token claims | 18.4 adds `job_project_*`. 18.7 lets `sub` include `ref_protected` and the environment fields. 19.5 adds `source_project_*`. The environment claims exist only when the job declares `environment:` | [ID tokens](https://docs.gitlab.com/ci/secrets/id_token_authentication/) |
| `sub` of a push and an MR pipeline | Identical for the same branch (measured). `pipeline_source` differs and is not in `sub` | measured on CE 19.6.3 |
| Fork MR `sub` bug, issue 548165 | Closed, fixed in 18.3. MR claims describe the source project | [issue](https://gitlab.com/gitlab-org/gitlab/-/issues/548165) |
| Masking | Exact string only. On runner 19.6.2 base64, `rev`, split, per-character, hex and upper-case forms printed in clear | measured |
| Masked value handed downstream | A multi-project downstream printed it in clear through trigger-job `variables:` and through top-level `variables:`. `inherit: variables: false` stopped both. A same-project child kept `[MASKED]`. The base64 form leaked in every case | measured on CE 19.6.3 |
| Fork pipelines in the parent | `ci_allow_fork_pipelines_to_run_in_parent_project` was `true` on two fresh CE 19.6.3 projects. The gitlab.com default per tier was not measured | measured |
| UI variable expansion | Off by default since 18.6 | [variables](https://docs.gitlab.com/ci/variables/) |
| MR pipelines and protected variables | Since 18.1 an opt-in lets same-project MR pipelines between protected branches reach protected variables and runners | [MR pipelines](https://docs.gitlab.com/ci/pipelines/merge_request_pipelines/#control-access-to-protected-variables-and-runners) |
| Cache poisoning, issue 494478 | Closed 2026-01-05, milestone 18.7. The shipped fix was not read | [issue](https://gitlab.com/gitlab-org/gitlab/-/issues/494478) |
| Environment controls by tier | Free has `environment:`, the tier guess, `resource_group` and the project-variable environment scope. Premium and Ultimate add protected environments, deployment approvals, the group-variable environment scope, and `environment_protected: "true"` | [protected environments](https://docs.gitlab.com/ci/environments/protected_environments/) |
| Deployment tier guess | Unanchored regexes on the name: production is `/(pr(o\|)d\|live)/i`, so `customer-portal` becomes `other`. The valid value is `production`, not `prod` | [environments](https://docs.gitlab.com/ci/environments/#deployment-tier-of-environments) |
| Secrets Manager cost | 1 credit per secret per month and 1 per 2,500 reads. Runner 19.0 or later | [announcement](https://about.gitlab.com/blog/secrets-manager-ga/) |
| Duo `setup_script` | Runs before the sandbox is applied and outside it. The file is read from the default branch only | [flow execution](https://docs.gitlab.com/user/duo_agent_platform/flows/execution/) |

GL-SEC-15 to 22, 27, 31 and 33 sit with the cache and image rows. No ID of this file is retired.

## Tokens and OIDC

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-01 | Get cloud, Vault and sigstore credentials from an `id_tokens:` entry with an explicit `aud`, set to the audience the relying party is configured to accept (`sts.amazonaws.com` for AWS). Never use `CI_JOB_JWT`, `CI_JOB_JWT_V1` or `CI_JOB_JWT_V2`. | The three variables were removed in 17.0 [GL-F28] and now expand to an empty string with no warning. A wrong `aud` gives a 401. For AWS, GitLab calls its own URL "semantically misleading". | See block GL-SEC-01: it prints nothing. The gate's `check-jsonschema` step reports a missing `aud`. Reading check: compare each `aud:` value with the relying party's configured audience. When the repository holds the trust policy (`*.tf`, `*.json`, a README sample), search it for `aud` and read the audience it accepts (one public sample set `aud: https://service-url.example.com` against a Terraform default of `https://gitlab.com`: a 401). When the policy lives outside the repository, write `did not run: trust policy not in the repository` and ask the owner. | MUST |
| GL-SEC-02 | In a job that sets `id_tokens:` or `cache:`, list every token and every cache the job needs. A job key replaces `default:id_tokens` and `default:cache` completely. The two never merge. | The docs say "Job configuration and default configuration does not merge together" for both keywords. `gitlab-ci-local --preview` showed the default `CLOUD_TOKEN` dropped from the job. | See block GL-SEC-02. For each file where `default:` and a job both declare the key, confirm the job restates everything. `gitlab-ci-local --preview` prints the effective job. | MUST |
| GL-SEC-03 | Write every OIDC trust policy that grants write or production access on immutable IDs. Include each item as a condition key where the cloud exposes the claim as one, and otherwise match it inside an exact `sub` (GL-SEC-04): `project_id`; `namespace_id`, where the cloud exposes it; `ref_protected == "true"`; `ref_type`; an exact `ref`, with no `*`; `pipeline_source` limited to an allowed set (`push` for deploys, never `merge_request_event`). On AWS for GitLab.com, `project_id`, `namespace_id`, `ref_protected` and `pipeline_source` are condition keys, and `ref_type` and `ref` are not [GL-F32]. On AWS self-managed and Dedicated, and on Azure Entra, everything but `aud` travels inside `sub`. Never accept as the only condition: a path-only `sub`, `job_project_id` or `job_project_path`, `user_login` or `user_email`, `environment` or `environment_protected`. | Paths change on rename or transfer. `job_project_id` names the project that runs the job, so it is the same for a fork MR running in the target project. Users can change `user_*`. `environment_protected` is set from the environment name the job declares, not from the ref: on Premium and Ultimate a job on an unprotected branch that declares `environment: production` gets `"true"`. A simulation of five claim sets showed the full template admitted only the protected push, while a `sub`-only policy admitted two MR tokens. Wildcards in AWS need `StringLike`, because a `*` under `StringEquals` never matches. | See block GL-SEC-03. Each statement the first command finds also names `project_id` and `ref_protected`. The second prints nothing for write roles. Each hit of the third sits in a statement that also names `project_id` and `ref_protected`. | MUST |
| GL-SEC-04 | Where the relying party can test only `sub` (AWS on self-managed and Dedicated, and Azure Entra), set the project's `ci_id_token_sub_claim_components` to `["project_id","ref_type","ref","ref_protected"]`. Match `sub` exactly, with `StringEquals` and no wildcard, as `project_id:ID:ref_type:branch or tag:ref:NAME:ref_protected:true`. Change the trust policy in the same change as the components list. Prove the string against a token decoded in a throwaway job. | On those relying parties the IDs and the protection bit can only travel inside `sub`. Measured on CE 19.6.3, that array produced `project_id:1:ref_type:branch:ref:main:ref_protected:true`, and the reordered array `["project_id","ref_protected","ref_type","ref"]` produced `project_id:1:ref_protected:true:ref_type:branch:ref:main`. The array order is the segment order [GL-F31], so a reorder silently breaks or widens a match. A fresh project defaults to `["project_path","ref_type","ref"]`, which carries neither an ID nor the protection bit. The server accepted `project_path` first, so this rule, not the server, enforces the ID-first order: the docs ask for it because of the path-reuse guard. A push token and an MR-pipeline token of the same branch carried an identical `sub`, so this rule never excludes MR pipelines. GL-SEC-05 does. Measured on self-managed CE. gitlab.com was not measured. | See block GL-SEC-04. `GET /projects/:id` shows the components list. The grep lists every `sub` not in the recommended form. For a `sub`-only relying party, read each hit: a reordered string is valid only if a decoded token matches it. The decode command reads a token in a throwaway job. Plain `base64 -d` fails on base64url. | MUST where the relying party tests only `sub` |
| GL-SEC-05 | In a project pipeline, give a job that holds a credential `rules:` that exclude MR pipelines and require a protected ref, and give it `cache: []` or no inherited cache. A credential is a protected variable, `secrets:`, `id_tokens:`, `release:`, or an `environment:` that names production, whatever its `action:` (`prepare`, `verify` and `access` skip deployment creation, but the job still receives environment-scoped variables). A job is also a credential job when it hands `CI_JOB_TOKEN` or `CI_REGISTRY_PASSWORD` to a command or a function, downloads project Secure Files (`download-secure-files`, `.secure_files`), loads a key (`ssh-add`, `--key-file`), or sends a `PRIVATE-TOKEN:` header: each gives write access to a registry, a release, a cloud or a repository. One group is SHOULD, not MUST: a job whose only credential is a `docker login` or push with the job's own `CI_REGISTRY_PASSWORD` or `CI_JOB_TOKEN`, to a repository path keyed by the commit SHA or the pipeline IID (a build image that the MR's own later jobs test). It holds no protected variable and no `secrets:`, and a fork MR pipeline gets the fork's token, not the parent's (seen in three public projects that test their MR image, 2026-12-11; not run against a fork). A push to a tag that other pipelines pull is not in that group (GL-SEC-31). A CI/CD component cannot choose its consumer's refs, so its credential jobs take `rules` as an input, and the component should default that input to the two rule lines under Wrong and Right and document the default in its README. | Fork and unprotected-branch code must never run beside a credential. A cache key gets the `-protected` suffix whenever a Maintainer or Owner starts the pipeline, even on an unprotected branch [GL-F35]. Measured on CE 19.6.3: an Owner push on unprotected `feat-m` wrote `-protected`, an Owner MR pipeline from `feat-m` wrote `-protected`, a Developer on unprotected `feat-d` wrote `-non_protected`, and protected `main` then restored the bytes that `feat-m` wrote. A protected environment checks the user, not the ref, so it does not replace these lines (GL-SEC-23). Since 18.1 an opt-in lets same-project MR pipelines between protected branches reach protected variables, so the MR line still matters when every branch is protected. `sub` cannot tell an MR token from a push token (GL-SEC-04). Issue 494478 showed a Developer poisoning a cache to steal the Owner's `CI_JOB_TOKEN`, and its shipped fix is unverified. MUST for a project pipeline. SHOULD for a component: no GitLab page prescribes a component's default `rules`. | See block GL-SEC-05. The first command lists the credential jobs. Reading check: each carries both rule lines and `cache: []`, and `gitlab-ci-local --preview` shows no inherited cache. The second command, run on file `CIFILE`, lists no credential job. For a component, each credential job whose `rules:` is `$[[ inputs.rules ]]` has a `spec:inputs:rules` default that excludes MR pipelines and requires a protected ref. | MUST in a project pipeline; SHOULD in a component, and for the SHA- or IID-keyed own-registry login above |
| GL-SEC-06 | Never expect a pipeline from a `git push` made with `CI_JOB_TOKEN`. Chain follow-up work in the same pipeline with `needs:`, or start the tag pipeline with a trigger token or a project access token. | The docs say "When you use a job token to push to the project, no CI/CD pipelines are triggered". A tag-gated release job fed only by such a push never runs. Measured on CE 19.6.3 [GL-F30]: with `ci_push_repository_for_job_token_allowed` at its default `false`, the push failed with HTTP 403. With the setting `true`, the branch and the tag landed and no pipeline was created. Control pushes by the Owner through REST created one pipeline each. That a project-access-token push starts a pipeline was not run. | See block GL-SEC-06. For each hit, no `rules: - if: $CI_COMMIT_TAG` job depends on that push alone. | MUST |
| GL-SEC-07 | Keep the job-token inbound allowlist enabled. Limit it to the project itself plus the narrowest entries that are needed, and prefer a project entry to a group entry. Turn on "Allow Git push requests" only on projects whose pipelines push. Turn on cross-project push only with an allowlist entry that grants Repositories `Read and write`. Never turn on either push setting on a pull-mirror project. Settings row. | GitLab calls disabling the allowlist "a security risk". A group entry covers every current and future project at any depth. A pull-mirror upstream could push with `CI_JOB_TOKEN`. | See block GL-SEC-07. `inbound_enabled` is `true`. Diff `GET /projects/:id/job_token_scope/allowlist` and `.../groups_allowlist` against a reviewed list. `ci_push_repository_for_job_token_allowed` is `false` unless a GL-SEC-06 hit exists (the default is `false`, measured on CE 19.6.3). | MUST |
| GL-SEC-08 | Treat `CI_JOB_TOKEN` as an opaque string that may contain `.`. The JWT format is about 800 characters (as of 2026-12). Size length-limited storage with headroom, for example 1,000 characters, a margin chosen here and not a GitLab figure. Encode it with `base64 -w0`. Never put it in a file name or a length-limited column. Send it as the `JOB-TOKEN` header or as `gitlab-ci-token` basic auth. Never send it to GraphQL. | The JWT format is "About 800 characters" and the legacy format "About 30 characters". `base64` line wrapping breaks the JWT with `invalid character '\n'`. "You cannot use job tokens to authenticate GraphQL requests." JWT is already the default for top-level groups created in 17.10 or later, so code must work with both formats [GL-F29]. | See block GL-SEC-08. The first command prints nothing. Read the auth header on each hit of the second. | SHOULD |

```sh
# GL-SEC-01: removed token variables; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'CI_JOB_JWT' --
# GL-SEC-02: id_tokens and cache keys; where default: and a job both declare one, the job restates everything
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '^[[:space:]]*(id_tokens|cache):' --
# GL-SEC-03: trust policy statements that test sub; each also names project_id and ref_protected
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' ':(glob)**/*.yml' ':(glob)**/*.yaml' ':(glob)**/*.bicep' ':(glob)**/*.md' | xargs -0 -r grep -n -H -E -e 'gitlab[^"]*:sub|[}]:sub|assertion\.sub|claims\[.sub.\]' --
# GL-SEC-03: wildcard ref, wildcard path and job_project_*; prints nothing for write roles
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' | xargs -0 -r grep -n -H -E -e ':ref:[*]|project_path:[^"]*[*]|job_project_(id|path)' --
# GL-SEC-03: environment claims; each hit sits in a statement that also names project_id and ref_protected. Lockfiles are excluded: the word is common in them
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' ':(glob)**/*.bicep' ':(glob,exclude)**/*lock*.json' | xargs -0 -r grep -n -H -E -e 'environment_protected|:environment:' --
# GL-SEC-04: sub strings that are not ID-first with ref_protected last; read each hit
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' ':(glob)**/*.bicep' | xargs -0 -r grep -n -H -E -e 'project_(id|path):[^"]*:ref_type:' -- | grep -v -E 'project_id:([0-9]+|[$][{][^}]+[}]):ref_type:(branch|tag):ref:[^:*"]+:ref_protected:true'
# GL-SEC-05: credential jobs; each carries the MR exclusion, the protected-ref rule and cache: []. A job named release: at column 0 is not a hit; the second alternation lists the credentials that reach a command
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '^[[:space:]]*(id_tokens|secrets|environment):|^[[:space:]]+release:|secure_files|download-secure-files|--key-file|ssh-add|PRIVATE-TOKEN:|CI_REGISTRY_PASSWORD|CI_JOB_TOKEN' --
# GL-SEC-06: pushes made with the job token; read each hit
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'gitlab-ci-token:[$][{]?CI_JOB_TOKEN' --
# GL-SEC-08: token lines that mention base64 without -w0, --wrap=0 or tr -d; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'TOKEN[^#]*base64|base64[^#]*TOKEN' -- | grep -v -E 'base64[[:space:]]+(-w[[:space:]]*0|--wrap=0)|[|][[:space:]]*tr[[:space:]]+-d'
# GL-SEC-08: GraphQL calls; read the auth header on each hit
{ sh "$CHECKS"/gl_files.sh scripts; git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.sh'; } | xargs -0 -r grep -n -H -E -e 'api/graphql' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-SEC-04: decode the sub of a token TOKEN in a throwaway job; compare it with the policy string
printf %s "$TOKEN" | python3 -I -c 'import sys, base64, json; s = sys.stdin.read().split(".")[1]; print(json.loads(base64.urlsafe_b64decode(s + "=" * (-len(s) % 4)))["sub"])'
# GL-SEC-04: the components list of the project
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -c '.ci_id_token_sub_claim_components'
# GL-SEC-05: jobs selected in an MR pipeline of file CIFILE; lists no credential job
gitlab-ci-local --file "$CIFILE" --list --variable CI_PIPELINE_SOURCE=merge_request_event
# GL-SEC-07: the job-token scope and the push setting
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/job_token_scope" | jq -c '.inbound_enabled'
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -c '.ci_push_repository_for_job_token_allowed'
```

## Variables, Secrets and Fork MRs

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-09 | Never send a secret or a token, raw or transformed, to stdout or the job log. That rules out `echo`, `cat` and `env` dumps; `base64`, `rev` and `od` whose output reaches the log; `set -x` around a secret; and `CI_DEBUG_TRACE` and `CI_DEBUG_SERVICES`. A transform piped straight into a request or written to a file is allowed (the `base64 -w0 \| curl` form of GL-SEC-08). Decode an ID token only in a throwaway debug job. | The runner masks the exact string only. Six transforms leaked on runner 19.6.2. On CE 19.6.3 the base64 of a masked value printed in clear in the parent and in a same-project child, where the plain value showed `[MASKED]`. The docs say "Masking is a best-effort safety net, not a security boundary". `CI_DEBUG_TRACE` printed an unmasked project variable in clear. | See block GL-SEC-09. The command words are anchored, and a pipeline that ends in a sink that takes the value on stdin is dropped (`curl`, `wget`, `gpg --import`, `docker login --password-stdin`, `crane auth login`, `helm registry login`, `glab auth login --stdin`), as is a `git -c http.extraHeader=` line, where the encoded token goes into argv, not the log (GL-SEC-30 reads that one). Every remaining hit must pipe into a command or a file, never to stdout. | MUST |
| GL-SEC-28 | Never write a token into a git remote URL (`git remote set-url origin https://oauth2:$TOKEN@...`, `https://bot:${TOKEN}@host`), or into the query string of any URL (`?private_token=$TOKEN`, `&access_token=$TOKEN`): send it in a header. Pass it per command through `git -c http.extraHeader="PRIVATE-TOKEN: $TOKEN"` or a credential helper that reads the variable, and run the push on `GIT_STRATEGY: clone` so no checkout survives the job. | `git remote set-url` writes the URL, token included, to `.git/config`. A runner that keeps the checkout (`GIT_STRATEGY: fetch`) hands that file to the next job on the same runner, MR code included. The token also shows in any `git remote -v` or `set -x` output (GL-SEC-09), and a token in a query string reaches the access log of every proxy on the path and the output of `curl -v`. The query form was seen in one public project's environment-deletion job (2026-12-11). Observed in one public project that pushes tags with a write token (2026-12-11); the GitHub twin is GHA-SEC-09. Not measured on a server. | See block GL-SEC-28: prints nothing. A hit is a finding when the URL holds a variable or `oauth2:`. | SHOULD |
| GL-SEC-10 | Set `ci_pipeline_variables_minimum_override_role` to `no_one_allowed` explicitly on every project, and pass run parameters as `spec:inputs` (GL-INPUT). Settings row. | Pipeline variables outrank project, group and YAML values. They "share the same permission scope as sensitive secrets". `no_one_allowed` is the default only for new projects in new GitLab.com namespaces. The docs give `maintainer` for self-managed and Dedicated, and a fresh CE 19.6.3 project measured `developer` with `restrict_user_defined_variables: false` [GL-F33]. The self-managed default is weaker than the docs say (as of 2026-12). | See block GL-SEC-10: it prints `no_one_allowed`. | MUST |
| GL-SEC-11 | Store every deploy or publish credential that is still a CI/CD variable as Protected (also when it is scoped to an environment), Masked and hidden (set at creation), scoped to its environment, and raw with expansion off. Never put a secret value in `.gitlab-ci.yml` `variables:`. Settings row. | Protected variables are absent on unprotected refs and in fork MR pipelines. An environment scope selects by the environment name, and any branch can declare any name. Only the Protected flag selects by ref, so a scoped credential needs both. Project variables take an environment scope on every tier. Group variable scopes are Premium and Ultimate only. A hidden value can never be revealed again. UI variables are no longer expanded by default since 18.6. File-type variables cannot be declared in YAML. | See block GL-SEC-11. The API read shows `protected`, `masked`, `hidden` and `raw` as `true` for each credential, and `protected: true` wherever `environment_scope` is not `*`. The grep prints nothing: read each hit. Bare `KEY` is excluded, so `CACHE_KEY: "node-modules-cache-version-1"` does not match. | MUST |
| GL-SEC-12 | Deliver secrets in this order of preference: (1) OIDC federation through `id_tokens:`, with no stored secret; (2) an external provider through `secrets:`; (3) GitLab Secrets Manager, only on Premium or Ultimate with credit billing accepted and runner 19.0 or later; (4) a Protected, hidden, file-type variable or a project Secure File (a delivery form like the others: the job that downloads one is a credential job, GL-SEC-05). Keep certificates and keys as files (`secrets:` defaults to `file: true`), never `cat` them, and `chmod 600` copies on shared shell executors. | Secrets reach only the jobs that request them, and variables reach every job in scope. Secrets Manager is a paid add-on [GL-F34]. A file variable was mode `0644` on the shell executor in the measured run. | See block GL-SEC-12. Reading check: deploy jobs use the first form available, and each `file: false` is justified. | SHOULD |
| GL-SEC-13 | Never pass a masked or secret value to a multi-project pipeline. A multi-project trigger job is `trigger: project:`, or the string form `trigger: PATH`. Each one sets `inherit: variables: false`, or an explicit list that names no variable holding or referencing a secret, and keeps `trigger:forward:pipeline_variables` at its default `false`. No top-level `variables:` entry references a secret. | The docs say "Do not use this method to pass masked variables to a multi-project pipeline". Masking settings do not travel. Measured on CE 19.6.3: a masked project variable handed over through trigger-job `variables:` printed in clear downstream. So did a top-level `variables: GLOBALREF: $MASKED_SECRET` with no trigger-job `variables:` at all, because `trigger:forward:yaml_variables` defaults to `true` [GL-F21]. With `forward: pipeline_variables: true`, a run-time pipeline variable, which is never masked, also arrived in clear. `inherit: variables: false` stopped every path. A same-project child pipeline kept `[MASKED]`, so it is out of scope for the `inherit` half. Its base64 still leaked (GL-SEC-09). | See block GL-SEC-13. The first command prints each multi-project trigger job whose `inherit:variables` is not `false`. Read each job with an explicit list. A hit of the second under top-level `variables:` or in a multi-project trigger job is a violation. The third prints nothing in files with a multi-project trigger. | MUST |
| GL-SEC-14 | Set `ci_allow_fork_pipelines_to_run_in_parent_project` to `false` unless the project needs it. When it is on, a maintainer reads the whole fork diff before "Run pipeline", including `.gitlab-ci.yml` and every script, and never starts an unreviewed fork MR through the API or `/rebase`. Settings and review row. | A parent run executes the fork's CI config with the parent's variables and runners. The docs warn "Fork merge requests can contain malicious code that tries to steal secrets in the parent project". The UI shows that warning, but the API and `/rebase` show none. The default is on: two fresh projects on CE 19.6.3 returned `true`. The gitlab.com default per tier was not measured, so set the field explicitly everywhere. | See block GL-SEC-14: it prints `false`, or the review record names the diff that was read. | MUST |
| GL-SEC-29 | Decide which project a job runs for with `$CI_PROJECT_ID == "123"` or `$CI_PROJECT_PATH == "group/name"`. Never use `=~` or `!~` on `CI_PROJECT_URL`, and never use a regex on `CI_PROJECT_PATH` or `CI_PROJECT_NAMESPACE` that is not anchored at both ends (`!~ /^gitlab-org/` is the same prefix match, so `gitlab-org-evil/x` passes). Never decide by equality on `CI_PROJECT_NAME` or `CI_PROJECT_TITLE`: a name is not unique across namespaces or forks. | A guard of this kind picks the jobs that reach privileged or signing runners and protected variables. "Use anchors `^` and `$` to avoid the regular expression matching only a substring" ([job rules](https://docs.gitlab.com/ci/jobs/job_rules/), read 2026-12-11), and a dot in a URL matches any character. Observed in one public project (2026-12-11): six `$CI_PROJECT_URL =~ /.*gitlab.com\/wireshark\/wireshark/` stanzas pick the jobs for self-hosted signing runners, and any project URL that contains the string also matches. Two other trees compare `$CI_PROJECT_PATH == $CANONICAL_PROJECT_PATH` or `CI_PROJECT_NAMESPACE == "gitlab-org"`. The match was not run against a fork. | See block GL-SEC-29: it prints each `=~` or `!~` on a project variable that is not an anchored `/^...$/`, and each `==` or `!=` on `CI_PROJECT_NAME` or `CI_PROJECT_TITLE` (observed in one public library, 11 files, 2026-12-11). | SHOULD |
| GL-SEC-30 | Hand a registry or API credential to a command on stdin or through an environment variable the tool reads, never as an argv element: `docker login --password-stdin`, `crane auth login --password-stdin`, never `-p "$CI_REGISTRY_PASSWORD"`, `--password` or `--token VALUE`. | The argument list of a process is visible in the process table of a shared runner, and `docker login -p` prints "Using --password via the CLI is insecure" itself. Masking (GL-SEC-09) covers the log, not argv. Observed in four public projects (2026-12-11): `docker login -u gitlab-ci-token -p $CI_JOB_TOKEN` in one, `docker login -p "$CI_REGISTRY_PASSWORD"` in three jobs of another, `devguard-scanner login -p` and `crane auth login -p` in two more; a fifth project of the same sample writes the safe form, `--password-stdin`. The shell-level rule is `shell-quality`; the function twin is GL-FUNC-18. Not measured on a runner. | See block GL-SEC-30: prints each `login` command that takes the password as an argument. | SHOULD |
| GL-SEC-32 | A job that creates and merges its own MR (`git push -o merge_request.create -o merge_request.auto_merge`, `-o merge_request.merge_when_pipeline_succeeds`) pushes only under a target branch that requires an approval from someone other than the pushing token, and its MR pipeline runs the full test set. Say so in the job's comment. | An auto-merge on a green pipeline lands a bot's dependency bump or generated change with no human reading it: the review gate is the approval rule, not the job. `merge_request.auto_merge` and `merge_request.create` are documented push options ([commit docs](https://docs.gitlab.com/topics/git/commit/), read 2026-12-11; `merge_when_pipeline_succeeds` is deprecated in 17.11). Observed in one public project's weekly dependency job with a project access token (2026-12-11). The approval setting is a project setting: not read here. | See block GL-SEC-32: lists each push option. Read the target branch's approval rules with the API when a token is present, and otherwise list them as not run. | SHOULD |

```sh
# GL-SEC-28: a token in a remote URL or in a URL query string; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'remote (set-url|add)[^#]*(oauth2|https?://[^/@[:space:]]*:[^/@[:space:]]*@)' -e 'https?://(oauth2|[A-Za-z_-]+):[$][{(]?[A-Za-z_]+[})]?@' -e '[?&](private_token|access_token|token)=[$][{(]?[A-Za-z_]' --
# GL-SEC-29: a regex match on a project identity variable that is not anchored at both ends, then an equality on the project name; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'CI_(PROJECT_(URL|PATH|NAMESPACE|ROOT_NAMESPACE)|REPOSITORY_URL|SERVER_URL)[}]?[[:space:]]*[=!]~' -- | grep -v -E -e '[=!]~[[:space:]]*/\^.*\$/'
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'CI_PROJECT_(NAME|TITLE)[}]?[[:space:]]*[=!]=' --
# GL-SEC-30: a login command that takes the credential as an argument; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'login[^#|]*[[:space:]](-p|--password|--token)[[:space:]=]' --
# GL-SEC-32: a job that creates or merges its own MR by push option; read each hit
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'merge_request[.](create|auto_merge|merge_when_pipeline_succeeds)' --
# GL-SEC-09: secrets that reach stdout, and debug tracing; every remaining hit must pipe into a command or a file
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '(^|[[:space:];|&(-])(echo|printf|cat|printenv|base64|od|xxd|rev)[[:space:]][^#]*[$][{]?[A-Z_]*(TOKEN|SECRET|PASSWORD|PASSWD|KEY|JWT)([^A-Z_]|$)|CI_DEBUG_(TRACE|SERVICES)|set[[:space:]]+-[a-z]*x' -- | grep -v -E -e '[|][[:space:]]*(curl|wget|gpg|docker[[:space:]]+login|crane[[:space:]]+auth[[:space:]]+login|helm[[:space:]]+registry[[:space:]]+login|glab[[:space:]]+auth[[:space:]]+login|base64)[[:space:]][^|#]*$' -e 'http[.]extraHeader'
# GL-SEC-11: secret-looking values written into YAML; read each hit
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '^[[:space:]]+[A-Z_]*(TOKEN|SECRET|PASSWORD|API_KEY|PRIVATE_KEY|SECRET_KEY|ACCESS_KEY):[[:space:]]*[[:punct:]]?[A-Za-z0-9+/=_-]{16,}' --
# GL-SEC-12: the delivery forms in use; each file: false is justified
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '^[[:space:]]*(id_tokens|secrets):|file:[[:space:]]*false' --
# GL-SEC-13: multi-project trigger jobs whose inherit:variables is not false; read each explicit list
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py trig
# GL-SEC-13: variables that reference a secret, also inside a larger value such as https://bot:$TOKEN@host/x.git; a hit under top-level variables or in a multi-project trigger job is a violation
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '^[[:space:]]+[A-Z][A-Z0-9_]*:[[:space:]]*[^#]*[$][{]?[A-Z0-9_]*(SECRET|TOKEN|PASSWORD|PASSWD|PRIVATE_KEY|API_KEY|ACCESS_KEY)' --
# GL-SEC-13: forwarded pipeline variables; prints nothing in files with a multi-project trigger
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'pipeline_variables:[[:space:]]*true' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-SEC-10: the role setting
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -r '.ci_pipeline_variables_minimum_override_role'
# GL-SEC-11: variable flags and scopes
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/variables" | jq -c '.[] | {key, protected, masked, hidden, raw, environment_scope}'
# GL-SEC-14: the fork setting
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID" | jq -r '.ci_allow_fork_pipelines_to_run_in_parent_project'
```

## Deploy Environments

Protected environments and deployment approvals are Premium and Ultimate only. On Free nothing protects an environment, and `environment_protected` is always `"false"`. A protected environment gates the user, not the ref, so the ref guard of GL-SEC-05 stays on every tier.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-23 | On Premium or Ultimate, make every production environment a protected environment. Set "Allowed to deploy" to Maintainers or a named group, never to "Developers + Maintainers". On Free, nothing can protect an environment: never call one "protected" in docs, READMEs or MR text, and rely on GL-SEC-05 alone. On any tier, a protected environment never replaces GL-SEC-05. Settings row, Premium and Ultimate. | Protected environments are "Tier: Premium, Ultimate". The EE `Environment#protected?` starts with `return false unless project.licensed_feature_available?(:protected_environments)`, so a Free project that creates one through the API gets no enforcement. The EE policy asks whether this user may deploy to this environment, and nothing in it tests the ref. Group and project rules intersect, and a subgroup cannot loosen a parent. YAML cannot create the protection: an agent that writes `environment: production` has protected nothing. MUST although the ref-independence was read from source and not measured on a licensed instance: the tier and the purpose of the feature are documented, and GL-SEC-05 stays either way. | See block GL-SEC-23. Each production environment has an entry, and its `deploy_access_levels` grant no Developer-level access. Do the same for `GET /groups/:id/protected_environments`. Reading check of the project's tier: on Free, an API entry proves nothing. | MUST |
| GL-SEC-24 | Write the `environment:` of each production deploy job as a mapping with `name:` and `deployment_tier: production`, and give the job `resource_group:`. | A missing tier is guessed from an unanchored regex on the name, and `customer-portal` becomes `other`. Group-level protected environments "use the deployment tier as their name", so a wrong guess silently skips the group rule. `resource_group` is available on Free and is the only serialiser: approvals do not lock. Whether a job blocked for approval holds the resource was not measured. SHOULD, not MUST: "Prevent outdated deployment jobs" is on by default (measured `ci_forward_deployment_enabled: true` on CE 19.6.3), and it already fails an older deploy job that starts after a newer one. The harm left is overlap, which is argued, not measured. | See block GL-SEC-24. The first and the third print nothing. The second pair are per-file checks: a file with one correct job passes, so read the jobs. | SHOULD |
| GL-SEC-25 | For production, require at least one deployment approval, keep the required count below the number of eligible approvers, and leave "Allow pipeline triggerer to approve deployment" off. Never treat `when: manual` as an approval. Never treat an approval as a lock or as a start: an approved job still needs a manual run, and it runs the YAML of its own branch. Settings row, Premium and Ultimate. | Deployment approvals are "Tier: Premium, Ultimate". "All jobs deploying to the environment are blocked and wait for approvals before running". By default the person who triggers the pipeline cannot approve it, and the opt-in removes the second person. "Deployment approval doesn't automatically start the corresponding deployment job". An approval is a human gate, not a boundary against someone who can edit `.gitlab-ci.yml`. | See block GL-SEC-25: each production entry shows `approval_rules` with `required_approvals` of at least 1. Reading check of Settings, CI/CD, Protected environments, Approval options. | SHOULD; MUST where the project states a four-eyes or compliance requirement |
| GL-SEC-26 | On Premium or Ultimate, an OIDC trust policy for a production role also requires `environment_protected == "true"`, together with `project_id` and `ref_protected` (GL-SEC-03), never instead of them. Where the cloud tests only `sub`, require it inside an exact `sub` built with the 18.7 environment components. On Free, never require it: the claim is always `"false"` there, so the deploy would never authenticate. | The claims `environment`, `environment_protected`, `deployment_tier` and `environment_action` are present only when the job declares an `environment:`. CE `Gitlab::Ci::Jwt#environment_protected?` is `false` with the comment "Overridden in EE", and the EE override returns `environment.protected?`, which needs the license. The value follows the environment name, so it adds a gate on who may deploy but cannot replace the ref test. AWS on GitLab.com has no environment condition key, so on AWS the claim travels inside `sub` only. SHOULD, not MUST: no one decoded the exact `sub` string with environment components, and Vault and GCP policies on the claim are unverified. | See block GL-SEC-26. Each hit also names `project_id` and `ref_protected` in the same statement or `sub`. Reading check of the project tier. | SHOULD on Premium and Ultimate; MUST NOT on Free |

```sh
# GL-SEC-24: a production environment written as a string; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e '^[[:space:]]+environment:[[:space:]]*[[:punct:]]?[^[:space:]{#]*(pr(o|)d|live)' --
# GL-SEC-24: files with an environment and no deployment_tier; read the jobs
sh "$CHECKS"/gl_files.sh scripts | HAS='^[[:space:]]+environment:' LACKS='^[[:space:]]+deployment_tier:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GL-SEC-24: files with an environment and no resource_group; read the jobs
sh "$CHECKS"/gl_files.sh scripts | HAS='^[[:space:]]+environment:' LACKS='^[[:space:]]+resource_group:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GL-SEC-24: the keyword prod where production is meant; prints nothing
sh "$CHECKS"/gl_files.sh scripts | xargs -0 -r grep -n -H -E -e 'deployment_tier:[[:space:]]*[[:punct:]]?prod([^u]|$)' --
# GL-SEC-26: environment_protected in trust policies; each hit also names project_id and ref_protected
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' ':(glob)**/*.bicep' | xargs -0 -r grep -n -H -E -e 'environment_protected' --
```

Needs values you set first (a token, a project id, a file) or a tool that is absent at a desk. Adapt these; they are not run as a block.

```text
# GL-SEC-23: protected production environments and who may deploy; read the tier first
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/protected_environments" | jq -c '.[] | {name, deploy_access_levels}'
# GL-SEC-25: approval rules of each protected environment
curl -s -H "PRIVATE-TOKEN: $T" "$GL/api/v4/projects/$ID/protected_environments" | jq -c '.[] | {name, approval_rules}'
```

## Duo Flows

GitLab Duo flows run an agent in a pipeline or a runner. Treat the flow configuration like a credential job.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-SEC-50 | In `.gitlab/duo/agent-config.yml`, keep `setup_script` free of MR-, issue- and branch-derived input, and give it no secret beyond its need. Give each `id_tokens` entry the narrowest single `aud`, and set `network_policy` allowed domains. Read the job log for the sandbox-failed warning. | "`setup_script` commands run before SRT is applied and execute outside it", with access to "the triggering user's OAuth token". An ID token "grants access to any service that trusts its `aud` claim". A failed sandbox runs the flow unsandboxed with only a warning. The file is read from the default branch only. | See block GL-SEC-50: it prints nothing. Each `aud` is one exact value. The job log holds no sandbox-failed warning (the measured text is `running command directly without sandbox`). | MUST |
| GL-SEC-51 | Set prompt-injection detection to "Interrupt" for every group that accepts outside contributions. Settings row. | The default is "Log only" (as of 2026-12) [GL-F40]. "Log only" records an injection and lets it run. | Record the group setting at review. This is a setting, not a file. | SHOULD |
| GL-SEC-52 | Keep a flow's service-account role minimal. Give reviewer flows no `run_command` tool. Split reader from writer. | A flow gets whichever of the user's role and the service account's role is more restrictive. A scheduled flow is limited only by the account's role. GitLab states that a code review agent should not need tools like `run_command`. | Read the flow's tool list and the account's memberships. | SHOULD |
| GL-SEC-53 | A CI job that starts a flow by posting a mention uses a masked, protected token scoped to notes. It skips fork MRs (`$CI_MERGE_REQUEST_SOURCE_PROJECT_ID == $CI_MERGE_REQUEST_PROJECT_ID`), guards against duplicates with a label, and has no `retry:`. | The mention is non-idempotent, and fork MRs carry outsider text. The only worked example is GitLab's own AppSec reviewer, labelled "Proof of Concept". This is a single source, so the rule is SHOULD. | See block GL-SEC-53: the trigger job shows the project-id comparison, and has no `retry:` key. | SHOULD |

```sh
# GL-SEC-50: MR, issue and branch input in the agent config; prints nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab/duo/agent-config.yml' | xargs -0 -r grep -n -H -E -e 'CI_MERGE_REQUEST_(TITLE|DESCRIPTION|SOURCE_BRANCH_NAME)|CI_COMMIT_(MESSAGE|TITLE|DESCRIPTION|BRANCH|REF_NAME)' --
# GL-SEC-53: the fork guard in the trigger job; read the job for a retry key
git ls-files -z --cached --others --exclude-standard -- ':(glob).gitlab-ci.yml' ':(glob).gitlab/ci/**/*.yml' | xargs -0 -r grep -n -H -E -e 'CI_MERGE_REQUEST_SOURCE_PROJECT_ID' --
```

## Wrong and Right

```yaml
# GL-SEC-01: wrong, the variable was removed in 17.0 and expands to an empty string
deploy:
  script: aws sts assume-role-with-web-identity --web-identity-token "$CI_JOB_JWT_V2"
# GL-SEC-01: right, an explicit aud that the relying party accepts
deploy:
  id_tokens:
    AWS_TOKEN:
      aud: sts.amazonaws.com
```

```jsonc
// GL-SEC-03, GL-SEC-04: wrong, a path-only sub admits MR tokens and survives a rename badly
"Condition": { "StringLike": { "gitlab.com:sub": "project_path:group/project:ref_type:branch:ref:*" } }
// GL-SEC-03: right, immutable IDs and a protected ref, each as a condition key
"Condition": { "StringEquals": {
  "gitlab.com:aud": "sts.amazonaws.com",
  "gitlab.com:project_id": "12345",
  "gitlab.com:ref_protected": "true" } }
```

```yaml
# GL-SEC-05: wrong, a deploy job that holds a credential has no rules, and it restores the default cache
deploy:
  id_tokens:
    AWS_TOKEN:
      aud: sts.amazonaws.com
  script: ./deploy.sh
# GL-SEC-05: right, no MR pipelines, protected refs only, no cache
deploy:
  id_tokens:
    AWS_TOKEN:
      aud: sts.amazonaws.com
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
      when: never
    - if: $CI_COMMIT_REF_PROTECTED == "true"
  cache: []
  script: ./deploy.sh
```

```yaml
# GL-SEC-09: wrong, the base64 form of a masked value prints in clear
check:
  script:
    - echo $DEPLOY_TOKEN | base64
# GL-SEC-09: right, nothing reaches the log
check:
  script:
    - ./check.sh
```

```yaml
# GL-SEC-13: wrong, a masked variable and the top-level variables reach a multi-project downstream
variables:
  GLOBALREF: $PROD_TOKEN
downstream:
  variables:
    TOKEN: $PROD_TOKEN
  trigger:
    project: group/other
# GL-SEC-13: right
downstream:
  inherit:
    variables: false
  trigger:
    project: group/other
```

```yaml
# GL-SEC-50: wrong, the setup script reads text an outsider wrote
setup_script:
  - echo "Reviewing $CI_MERGE_REQUEST_TITLE"
# GL-SEC-50: right, no derived input
setup_script:
  - npm ci
```

## What Agents Get Wrong Here

1. **Under-constrained trust.** It proves identity but not provenance. It writes `aud: https://gitlab.com` for AWS (1 of 1 OIDC drafts, measured), gates a deploy on `$CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH` instead of a protected ref and a non-MR pipeline (2 of 2 deploy drafts, measured), and expects a `sub`-only policy to exclude MR tokens. Push and MR `sub` are equal. It also pins `job_project_id`, uses GitHub claim names, or requires `environment_protected` as the only claim. Check: GL-SEC-01 reading check, the GL-SEC-05 block and MR listing, the GL-SEC-03 and GL-SEC-04 blocks.
2. **Offering and tier assumed.** It assumes a control exists on the offering in front of it, or that YAML can create it. It describes `environment: production` as "protected", writes `protected: true` or `approvals: 2` under `environment:`, requires `environment_protected == "true"` on Free so the deploy never authenticates, uses `ref_protected` as an AWS condition key on self-managed, treats `when: manual` as an approval, and drops `resource_group` because "approvals serialise". Check: the GL-SEC-23 API read with a tier reading check, the GL-SEC-24 greps.
3. **Masking or a protection label taken as a boundary.** It reads `[MASKED]` or "protected" as proof of provenance. It runs `echo $SECRET | base64` or `set -x` "for debugging", writes `TOKEN: $PROD_TOKEN` on a trigger job, and trusts a `-protected` cache suffix, which an Owner pipeline on an unprotected branch also writes. Check: the GL-SEC-09 block, the GL-SEC-13 commands, the GL-SEC-05 `cache: []` reading check.
4. **Merge or inheritance assumed.** It expects a job's `id_tokens` or `cache` to add to `default:`, and a global `variables:` entry not to reach a multi-project downstream (it does, through `yaml_variables: true`). Check: `gitlab-ci-local --preview` (GL-SEC-02), the GL-SEC-13 commands.
5. **GitHub transfer.** It carries GitHub semantics over: it expects a job-token push to start a pipeline, assumes fork pipelines are off in the parent (the CE default is on), and writes required reviewers inside the YAML `environment:`. Check: the GL-SEC-06 block, the GL-SEC-14 API read.
6. **Stale era.** It recalls removed or renamed facts: `CI_JOB_JWT_V2` (asserted, 0 of 1 measured), "JWT job token default in 19.0", Secrets Manager as free or Beta, and `echo $CI_JOB_TOKEN | base64` (safe only for the 30-character legacy token). Check: the GL-SEC-01 and GL-SEC-08 blocks, the facts file.
7. **Schema "ok" taken as proof.** `check-jsonschema` passed every wrong fixture except a missing `aud` and invented `environment:` keys: it passed `CI_JOB_JWT_V2`, a push that expects a pipeline, and every wrong deploy-environment shape. gitlab-ci-local mints no ID tokens, masks nothing and hard-codes `CI_COMMIT_REF_PROTECTED=false`. Check: run the blocks above; GL-GATE owns the gate.
