---
title: Tokens, Secrets, Environments and OIDC in GitHub Actions
summary: The GHA-TOK rows and GHA-SEC-09 for the permissions model, credentialed jobs, secret passing, environment gates, OIDC trust conditions, scope-key spelling and checkout credential persistence
---

# Tokens, Secrets, Environments and OIDC in GitHub Actions

Owns what a job's token may do, which App tokens it may mint,  which jobs may hold a credential, how secrets reach a step, which environment gates a publish, how cloud and registry trust is written, and whether checkout leaves a credential on disk. Untrusted text is GHA-SEC-01 to GHA-SEC-04, privileged triggers are GHA-SEC-05 to GHA-SEC-08, and caches in credentialed jobs are GHA-CACHE-01. Run every command from the repository root, with `: "${CHECKS:=.claude/skills/github-actions-quality-reference/checks}"` set first (`$CLAUDE_CONFIG_DIR/skills/github-actions-quality-reference/checks` when installed globally; the line keeps a value you already set).

Contents: [Dates and Versions](#dates-and-versions) · [Checkout Credentials](#checkout-credentials) ·
[Permissions and Credentialed Jobs](#permissions-and-credentialed-jobs) · [Secrets](#secrets) ·
[Environments and OIDC Trust](#environments-and-oidc-trust) · [Scope Keys](#scope-keys) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured 2026-12-11 on planted fixtures. Tool versions and platform facts are in [references/facts.md](references/facts.md): actionlint 1.7.12 [GHA-F01] and its rejected scopes [GHA-F03], zizmor 1.33.1 [GHA-F04] and its `secrets-outside-env` persona [GHA-F08], the immutable OIDC `sub` [GHA-F19], the `artifact-metadata` scope [GHA-F20] and Scorecard 5.7.0 [GHA-F46]. IDs in this file are GHA-SEC-09 and GHA-TOK-01 to GHA-TOK-10 with no gap and no retired ID.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| checkout credential storage | since v6.0.0 the token lives in a file under `$RUNNER_TEMP`, readable by every later step; before v6 it sat in `.git/config` and was swept into workspace uploads | [checkout README](https://github.com/actions/checkout#readme); [v6.0.0](https://github.com/actions/checkout/releases/tag/v6.0.0), 2025-11-20 | SEC-09 |
| ArtiPACKED | "The directory contains the hidden .git folder that stores the persisted GITHUB_TOKEN" | [Unit 42](https://unit42.paloaltonetworks.com/github-repo-artifacts-leak-tokens/), 2024-08-13 | SEC-09 |
| zizmor `artipacked` | severity lowered on checkout v6 and later since zizmor 1.17.0 | [audits](https://docs.zizmor.sh/audits/), 2026-12 | SEC-09 |
| empty `permissions` block | Scorecard records `permissions: {}` as `PermissionLevelNone` (`checks/raw/permissions.go`, `validatePermissions`, main 2026-10-05), so root `{}` loses no score | [permissions.go](https://raw.githubusercontent.com/ossf/scorecard/main/checks/raw/permissions.go), 2026-10-05 | TOK-01 |
| job block versus tool silence | neither the root grep nor `zizmor --persona auditor` or `pedantic` flags a job without a block under root `{}`; `write-all` showed only under auditor or pedantic | local run of zizmor 1.33.1, 2026-12-11 | TOK-01 |
| `artifact-metadata` and `contents` | scope GA 2026-01-13 [GHA-F20]; `contents` for the artifact-metadata APIs was deprecated 2026-02-03 and the REST tables list only `artifact-metadata`; whether `contents` still works is not measured. `POST /repos/{owner}/{repo}/attestations` needs `attestations: write` alone | [changelog](https://blog.github.com/changelog/2026-01-13-new-fine-grained-permission-for-artifact-metadata-is-now-generally-available/), 2026-01-13; [REST](https://docs.github.com/en/rest/orgs/artifact-metadata), 2026-12 | TOK-02, TOK-07 |
| `models` scope | `read` or `none` only; gates GitHub Models inference with `GITHUB_TOKEN`; absent from the 17-scope workflow-syntax table; zizmor and actionlint both know it | [changelog](https://blog.github.com/changelog/2025-05-15-modelsread-now-required-for-github-models-access/), 2025-05-15 (table checked 2026-12-11) | TOK-02, TOK-07 |
| scope-key spelling | the changelog prose writes `artifact_metadata`; the parser accepts `artifact-metadata`. actionlint reports `unknown permission scope "artifact_metadata"` and `"write" is invalid as permission of scope "models"`. zizmor 1.33.1 reports no unknown scope | local runs, 2026-12-11 | TOK-07 |
| actionlint scope lag | actionlint 1.7.12 rejects the valid scopes `copilot-requests`, `code-quality` and `vulnerability-alerts` as unknown [GHA-F03]; the ignore belongs to the lint-gate rows | local run, 2026-12-11 | TOK-07 |
| TanStack compromise | 2026-05-11: attacker code in a pipeline read the OIDC token and published 84 versions that carried valid provenance | [Unit 42](https://unit42.paloaltonetworks.com/monitoring-npm-supply-chain-attacks/), 2026-05 | TOK-02, TOK-06 |
| Cline compromise | 2026-02: publish tokens leaked through a shared cache | [Clinejection](https://adnanthekhan.com/posts/clinejection), 2026-02-09 | TOK-02 |
| environments on the Free plan | configurable on public repositories only; on a repository converted to private, protection rules and environment secrets are ignored | [manage environments](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments), 2026-12 | TOK-05 |
| immutable OIDC `sub` | `repo:OWNER@OWNER_ID/REPO@REPO_ID:...` is the default for repositories created, renamed or transferred after 2026-07-15 [GHA-F19]; the `@` delimiter since 2026-06-10; not on GHES | [changelog](https://blog.github.com/changelog/2026-04-23-immutable-subject-claims-for-github-actions-oidc-tokens/), 2026-04-23 | TOK-06 |
| `ref_protected` claim | listed in the provider's `claims_supported`; absent from the docs claim table; its value in a real token is not measured | [openid-configuration](https://token.actions.githubusercontent.com/.well-known/openid-configuration), fetched 2026-12-11 | TOK-06 |
| npm trusted publishing | CLI 11.5.1 or later, Node 22.14.0 or later; on `workflow_call` both parent and child need `id-token: write`; a configuration must publish within 2 days | [npm docs](https://docs.npmjs.com/trusted-publishers), 2026-12 | TOK-06 |
| scoped secrets and a secrets-permission split | roadmap only; nothing shipped as of 2026-12-11; no changelog title among 931 slugs from 2026-03 to 2026-12 (titles only, not docs bodies) | [security roadmap](https://blog.github.com/news-insights/product-news/whats-coming-to-our-github-actions-2026-security-roadmap/), 2026-03-26 | TOK-04 |

## Checkout Credentials

Commands that contain a pipe sit in the block under the table, labelled by ID. Run the canary first. A line that starts with `canary:` means a list is empty and every empty result below is void.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-SEC-09 | Every `actions/checkout` sets `persist-credentials: false`. The one exception is a job that runs `git push`: it sets `true` explicitly, with a comment, and uploads or caches nothing. | Since v6.0.0 (2025-11-20, as of 2026-12) the token lives in a file under `$RUNNER_TEMP` that every later step can read, third-party actions included. Before v6 the token sat in `.git/config` and was swept into workspace uploads (Unit 42 ArtiPACKED, 2024-08-13). | zizmor `artipacked`. See block GHA-SEC-09: the first command lists files with a checkout and no `persist-credentials: false` at all, and the two counts compare per file. A file whose second count is lower has a checkout that leaves the token. | MUST |

```sh
# canary: every list must print nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no workflow files listed" }'
# GHA-SEC-09: files with a checkout and no persist-credentials: false anywhere
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | HAS='uses:[[:space:]]*["'"'"']?actions/checkout@' LACKS='persist-credentials:[[:space:]]*false' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-SEC-09: per-file counts of checkouts, then of persist-credentials: false
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -c -E 'uses:[[:space:]]*["'"'"']?actions/checkout@' --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -c -E 'persist-credentials:[[:space:]]*false' --
```

## Permissions and Credentialed Jobs

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-TOK-01 | Put `permissions: {}` at the workflow root and a `permissions:` block on every job, even if it only says `contents: read`. Never use `write-all`. `read-all` is accepted only at the root, with a narrowing block on every job. A job that calls a reusable workflow grants the callee's maximum need, because permissions are only kept or reduced down a call chain. Severity follows the root: a root that is absent or grants a write scope, `id-token: write` or `write-all` makes every job without a block a MUST; under root `{}` or a read-only root a job without its block is a SHOULD. | Naming one scope sets every unnamed scope to `none`, and a job block replaces the root block. A job with no block inherits the workflow's root block, and with no root block either it inherits the repository default, which is `write` in many repositories. So an omission is a grant only when the root is absent or wide. Measured 2026-12-11 on four repositories (uv, workers-sdk, core, deno): of 270 jobs without a block, 227 sat under a root `contents: read` and 15 under `{}`, where a job inherits at most read, and 13 sat in files with no root block; a fifth (ruff) had 49 jobs without a block and no over-grant. The real over-grants were a root `contents: write` plus `id-token: write` that a validation job inherited (cli `deployment.yml`) and a root `id-token: write` over six called workflows (claude-code-action `ci-all.yml`). A file with one job and a root write that holds no credential scope is one block, not an over-grant: SHOULD, move the block to the job and set root `{}` (aiohttp `stale.yml`, vuejs/core `lock-closed-issues.yml`, 2026-12-11); a root `id-token`, `contents`, `packages` or `write-all` stays MUST. A file whose `on:` holds only `workflow_call` and has no root block gets the caller job's token, capped by the caller (GHA-UNIT-07), so the repository default does not apply: SHOULD (aiohttp `reusable-cibuildwheel.yml`). A root `{}` makes an omission fail loudly at checkout of a private repository; a public one clones anonymously, so the root is the guard there. A root `contents: read` hides a forgotten job block, so it supersedes GRADLE-CI-10 (root `contents: read`) and CS-CI-08 R6 ("top or every job"). | See block GHA-TOK-01. The first command lists workflow files with no root `{}`. The second, `job_permissions.awk`, prints `FILE:LINE: job NAME has no permissions block; root grant: CLASS -> MUST\|SHOULD` for each job under `jobs:` with no `permissions:` key, reusable-call jobs included; `CLASS` is the root (`absent`, `none`, `read`, `write`) and the arrow is the severity. It reads block-style YAML only (quoted keys and values are read) and also prints `FILE: root permissions absent, every job has a block -> SHOULD` when the root block is missing and no job lacks one (zizmor `excessive-permissions` names it too; measured on two repositories, 2026-12-11). Per file it prints every MUST line first, then at most 3 SHOULD lines and one `N more jobs` line, so a file with 84 jobs under a read root cannot drown a MUST. The third prints nothing when no `write-all` or `read-all` exists: a `read-all` hit is read, and passes when every job narrows. `zizmor --persona auditor` reports no `excessive-permissions`. | MUST when the root is absent or wide, SHOULD otherwise |
| GHA-TOK-02 | A job that holds a credential runs no build, test, install or dependency code and restores no cache. Credentials here mean `id-token: write`, a `contents`, `packages`, `pages` or `deployments` write used to release or publish, or a registry or deploy secret. Such a job takes the build output as an artifact from the same run, without `run-id`, and checks its digest. Give `id-token: write` only to the job that federates, and never put it at the workflow root. Split build from publish: an npm or PyPI package is packed in the build job (`npm pack`, `pnpm pack`, `python -m build`), uploaded, and published by a second job that installs nothing (see Wrong and Right). A reusable builder whose published contract is build and sign in one job may keep the single job as a SHOULD, and then never forwards the runner's request token to the build (GHA-TOK-09). A two-gate design is a SHOULD too: an OIDC job whose trusted publisher can only stage (the registry requires a human approval with second factor before the version goes live), then a second job on a protected `environment:` creates the tag (observed in one public repository, zod `release.yml`, 2026-12-11); the tag's creator then needs the bypass that GHA-FLOW-51 and GHA-FLOW-53 allow. | In TanStack (2026-05-11) attacker code in a pipeline read the OIDC token and published 84 versions that carried valid provenance. Cline (2026-02) leaked publish tokens through a cache. zizmor misses `id-token` on a build job. Three publish shapes that break the row were measured in public repositories (build and `npm stage publish` in one job; a changesets action that builds and publishes in one step; build and attest in one job), and one reusable builder signs in the job that runs the Dockerfile build, so the split is the shape to write and the single job is the named exception. | No tool catches this. See block GHA-TOK-02: the first command lists every credential scope, and the second lists build and install commands. The third command, `credential_build.awk`, prints each build command with its job and the credential line (60 to 140 unattributed lines per tree from the wide form, one real hit in vuejs/core `release.yml`, 2026-12-11); a cache input is read by hand. A build command in a credentialed job is the finding. | MUST; SHOULD for the single-job build-and-sign builder |
| GHA-TOK-03 | Pass secrets to reusable workflows by name. Never use `secrets: inherit`, `toJSON(secrets)` or a structured secret read with `fromJSON(secrets.X)`. Store one value per secret. The exception is a reusable workflow whose published contract is one structured secret (BuildKit secrets or registry credentials as a YAML object, measured in docker/github-builder): it declares the secret in `workflow_call.secrets`, states the format in `description:`, and masks each field with `core.setSecret` before use. That is a SHOULD for the unit and a MUST everywhere else. | An overprovisioned secret set reaches every step and action the callee runs. Fields read from a JSON secret are not redacted (GitHub secure-use guide; zizmor `unredacted-secrets`). | zizmor `secrets-inherit`, `overprovisioned-secrets` and `unredacted-secrets`, or block GHA-TOK-03, which prints nothing when compliant. | MUST |

```sh
# GHA-TOK-01: workflow files with no root permissions: {}
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -L -E '^permissions:[[:space:]]*\{\}' --
# GHA-TOK-01: jobs with no permissions block, printed as FILE: JOB:
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r awk -f "$CHECKS"/job_permissions.awk --
# GHA-TOK-01: write-all and read-all
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'permissions:[[:space:]]*(write-all|read-all)' --
# GHA-TOK-02: every credential scope; read each job
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E '.?id-token.?:[[:space:]]*.?write|.?(contents|packages|pages|deployments).?:[[:space:]]*.?write' --
# GHA-TOK-02: build, install and test commands inside a job that holds a credential, with the job name (prints nothing when compliant); read each for whether it runs with the credential in scope
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r awk -f "$CHECKS"/credential_build.awk --
# GHA-TOK-02: every build, install and test command, with no job association (the wide form; map line numbers to jobs by hand)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'npm (ci|install)|pnpm|yarn|pip install|uv sync|cargo (build|test)|go (build|test)|(run:[[:space:]]*|[|&;(][[:space:]]*|^[[:space:]]+(-[[:space:]]+)?)make([[:space:]]|$)|gradle|mvn|dotnet (build|test)|(run:[[:space:]]*|[|&;(][[:space:]]*|^[[:space:]]+(-[[:space:]]+)?)npx([[:space:]]|$)' --
# GHA-TOK-03: inherit and whole-secret forms; prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'secrets:[[:space:]]*inherit|toJSON\(secrets|fromJSON\(secrets\.' --
```

Default grants for one job. Write the whole block and nothing more.

| Job | `permissions:` block |
|---|---|
| test, lint, build | `contents: read` |
| release (create the GitHub Release) | `contents: write` |
| Pages deploy | `pages: write` and `id-token: write` |
| PR comment | `pull-requests: write` |
| attest | `id-token: write`, `attestations: write` and `contents: read`; add `artifact-metadata: write` only when the job calls the storage-record or deployment-record APIs, and never rely on `contents` for them |
| GitHub Models inference | `models: read`, plus `contents: read` if the job checks out; the scope takes `read` or `none` only |
| OIDC publish | `id-token: write` and `contents: read` |
| container push | `packages: write` and `contents: read` |
| code-scanning upload | `security-events: write` and `contents: read` |

## Secrets

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-TOK-04 | Map a secret only in the `env:` of the step that uses it. Never put it in workflow-level or job-level `env:`, and never write it to `$GITHUB_ENV`. | Wider scopes hand the secret to every later step and third-party action, and masking does not cover derived copies. The row is SHOULD, not MUST, because zizmor `secrets-outside-env` runs only in the auditor persona (since 1.24.0, [GHA-F08]). | `zizmor --persona auditor` `secrets-outside-env`. Reading heuristic: see block GHA-TOK-04, then check that each hit sits under a step's `env:` and not at the root or job level. | SHOULD |

```sh
# GHA-TOK-04: every secrets.* expression; read the scope each one sits in
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'secrets\.' --
```

## Environments and OIDC Trust

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-TOK-05 | Every job that uses a publish or deploy secret, or federates to a registry or cloud, names an `environment:`. That environment has a deployment branch or tag policy that pins the release refs, and the secret or OIDC trust is scoped to it. An environment with no rules counts as no gate. A job triggered by a tag needs a tag-pattern deployment policy, and a branch-only policy blocks it. The policy matches the ref name, not the commit's history, so the ancestry job of GHA-FLOW-50 runs before the environment job. On the Free plan, environments can be configured on public repositories only, and a repository converted to private keeps its environments but ignores their protection rules and secrets (as of 2026-12), so a private Free repository has no environment gate. Required reviewers plus "Prevent self-review" are SHOULD wherever the repository has more than one maintainer. | Environment secrets are released only after the job's rules pass. A name alone protects nothing. Required reviewers are SHOULD because a solo maintainer cannot approve their own run. | See block GHA-TOK-05. The `gh api` call prints each environment with its rule types and branch policy (ignore `copilot`, which GitHub creates with a null policy and no rules, unless a job names it; measured in two repositories, 2026-12-11): an environment used by a publish job fails when its `policy` is null, whatever its rules: required reviewers with a null policy (cli `production`) still lets any branch deploy. The file command lists files that federate with `id-token: write` and name no `environment:`: read each job's purpose. An attest-only job (`id-token: write` solely for `actions/attest` or build provenance, no registry or cloud trust: helix `publish`, golangci-lint `release`) is SHOULD; a job that federates to a registry or cloud (crates.io trusted publishing in cargo-binstall `release-cli.yml`, `release-plz.yml`) stays MUST. Whether an environment shows up in the signature identity is UNVERIFIED (2026-12-11). | MUST; SHOULD for an attest-only job |
| GHA-TOK-06 | Write cloud and registry OIDC trust conditions on the exact `aud` and an exact `sub` bound to an environment or a protected ref. Never use `repo:ORG/REPO:*` or a `StringLike` wildcard. Write `sub` in the format the repository emits: repositories created, renamed or transferred after 2026-07-15 emit `repo:OWNER@OWNER_ID/REPO@REPO_ID:...` (as of 2026-12, [GHA-F19]), so re-check the trust after any rename, transfer or opt-in. On PyPI and npm trusted publishers, set the environment. Never write a condition on `ref_protected`: the provider lists it, but the docs claim table omits it and its value in a real token is not measured (as of 2026-12). Also SHOULD: add conditions on `repository_id`, `repository_owner_id` and `job_workflow_ref`. | In TanStack, "The trusted-publisher binding trusted the entire repository rather than a specific workflow on a protected branch" (Unit 42). Valid provenance proves which workflow and ref did the build, not that the build was clean. | See block GHA-TOK-06. The first grep finds an org-wide `repo:ORG/*:...`, an any-branch `...:ref:refs/heads/*`, `repo:ORG/REPO:*` and `StringLike`, and stays quiet on `repo:ORG/REPO:environment:prod`. The second finds `ref_protected` in policies and workflows. Decode a token from a test run and compare its `sub` with the condition. | MUST |

```sh
# GHA-TOK-05: environments, their rule types and branch policy; an environment of a publish job fails when its policy is null, whatever its rules (required reviewers with a null policy still let any branch deploy); only environments that a workflow's `environment:` names count, and GitHub's auto-created `copilot` environment (null policy, no rules) is not a finding unless a job names it
gh api "repos/{owner}/{repo}/environments" --jq '.environments[] | {name, rules: [.protection_rules[]?.type], policy: .deployment_branch_policy}' || echo 'did not run: GHA-TOK-05, no token, no admin right or a variable unset'
# GHA-TOK-05: files that federate with id-token: write and name no environment
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='.?id-token.?:[[:space:]]*.?write' LACKS='environment:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-TOK-06: wildcard subjects in trust policies; prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' ':(glob)**/*.yml' ':(glob)**/*.yaml' ':(exclude,glob)**/node_modules/**' ':(exclude,glob)**/vendor/**' | xargs -0 -r grep -H -n -E 'repo:[^" ]*\*|StringLike' --
# GHA-TOK-06: ref_protected in trust policies and workflows; prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/*.json' ':(glob)**/*.tf' ':(glob)**/*.yml' ':(glob)**/*.yaml' ':(exclude,glob)**/node_modules/**' ':(exclude,glob)**/vendor/**' | xargs -0 -r grep -H -n -F 'ref_protected' --
# GHA-TOK-06: the customization the repository applies to sub
gh api "repos/{owner}/{repo}/actions/oidc/customization/sub" || echo 'did not run: GHA-TOK-06, no token, no admin right or a variable unset'
```

## App Tokens, Request Tokens and Verification Identity

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-TOK-08 | Mint a GitHub App installation token with `actions/create-github-app-token` only with one `permission-<scope>` input for each scope the job uses and a `repositories:` list of each repository it touches. Never set `owner:` without `repositories:`. Never set `skip-token-revoke: true`. Name `permission-workflows` (and `permission-contents` beyond read) only with a stated reason: a token that can write workflow files and push branches turns one stolen job into a repository takeover (storybook `publish.yml` mints `contents: write` plus `workflows: write` to force-push `next:main` in a release job, 2026-12-11; one repository, so SHOULD). | The action's README: "By default, the token inherits all of the installation's permissions", and `owner` with empty `repositories` is "scoped to all repositories in the provided repository owner's installation" (read 2026-12-11). zizmor `github-app` (since 1.25.0) reports all three, and it fired in the Gate on a deploy job that pushed to a site repository with a token carrying every installation permission (cli `deployment.yml`). The token then lives for the rest of the job, in every later step. | zizmor `github-app`, or block GHA-TOK-08: it lists files with a mint step and no `permission-` input anywhere. Read each listed mint step. | MUST |
| GHA-TOK-09 | Never copy `ACTIONS_ID_TOKEN_REQUEST_URL`, `ACTIONS_ID_TOKEN_REQUEST_TOKEN` or `ACTIONS_RUNTIME_TOKEN` into a step output, into `env:` of a step that builds or runs repository code, or into a builder daemon's options. Request the OIDC token in the job that federates, with `core.getIDToken` or the provider action. | The request token mints ID tokens for the job's `sub` for as long as the job lives. A builder that forwards it to a long-lived build daemon lets any code the build runs mint them, which is the TanStack shape of GHA-TOK-02 (measured in docker/github-builder `bake.yml`: the pair was forwarded through `driver-opts`). `core.setSecret` masks the log only. The row is SHOULD: one repository was measured. | Block GHA-TOK-09: prints nothing when compliant. A hit in an action's own source (the part that federates) is read and passed. | SHOULD |
| GHA-TOK-10 | A keyless-signature or attestation verification names the exact signer identity: the callee workflow path and an exact ref or SHA, with `--certificate-identity` or its library equivalent. Never pass a prefix regular expression that accepts any ref (`.../bake.yml.*`, `.*`). | For a reusable workflow the certificate identity is the callee path plus ref, so a regex that ends in `.*` accepts a signature made from any branch or fork of that workflow (cosign verification docs, `--certificate-identity-regexp`; measured in docker/github-builder `bake.yml`). SHOULD: one repository was measured. | Block GHA-TOK-10: prints nothing when compliant. A regexp hit with an exact anchored ref is read and passed. | SHOULD |
| GHA-TOK-11 | Publish to a registry that supports trusted publishing (PyPI, npm, crates.io, RubyGems) with OIDC and no stored token: the publish job holds `id-token: write`, names an `environment:` (GHA-TOK-05) and passes no `TWINE_PASSWORD`, `NODE_AUTH_TOKEN`, `CARGO_REGISTRY_TOKEN` or API-key secret. Keep a stored token only for a registry with no trusted-publishing support, in the publish step's own `env:` (GHA-TOK-04). Write a new publish workflow with OIDC. | A stored token lives in the secret store, is readable by any step of the job and by any later compromise of the store, and shows nothing in the log. PyPI trusted publishing "avoids this problem because the tokens minted expire automatically" after 15 minutes ([PyPI docs](https://docs.pypi.org/trusted-publishers/), read 2026-12-11); npm documents the same shape (Dates and Versions, "npm trusted publishing"). Measured: httpx `publish.yml` passes `TWINE_PASSWORD: ${{ secrets.PYPI_TOKEN }}` in a job whose environment has no branch policy, while aiohttp, click, vitest and vuejs/core publish through OIDC (2026-12-11). SHOULD for an existing workflow, because a project may not have registered the publisher yet. | See block GHA-TOK-11: it lists registry-token variables and secrets. Read each hit for a registry that offers trusted publishing. | SHOULD |
| GHA-TOK-12 | Never write a token into a git remote URL or a command line: `git remote set-url origin "https://x-access-token:${{ secrets.GITHUB_TOKEN }}@github.com/..."`, `git push "https://${{ vars.USER }}:${{ secrets.PAT }}@github.com/..."`. Authenticate `git` through `actions/checkout` with `persist-credentials: true` in the one job that pushes (GHA-SEC-09), or through an `http.extraheader` set from an `env:` variable. | The credential lands in `.git/config` or the process list, and in the workspace that a later upload step can carry (the ArtiPACKED shape of GHA-SEC-09). Measured in two repositories: peaceiris `update-major-tag.yml` and hashicorp `release.yml` (4 sites), 2026-12-11. SHOULD, because both are well-run and the log masks the value. | See block GHA-TOK-12: it lists a `${{ secrets.* }}` or `github.token` expression inside an `https://...@` URL. | SHOULD |

```sh
# GHA-TOK-08: files with an App-token mint step and no permission- input. Read each mint step
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | HAS='uses:[[:space:]]*["'"'"']?actions/create-github-app-token@' LACKS='permission-[a-z-]+:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-TOK-08: skip-token-revoke and an owner with no repositories (read each owner hit)
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'skip-token-revoke:[[:space:]]*.?true|create-github-app-token' --
# GHA-TOK-09: request-token variables outside the job that federates; prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'ACTIONS_ID_TOKEN_REQUEST_(URL|TOKEN)|ACTIONS_RUNTIME_TOKEN' --
# GHA-TOK-10: a regular-expression signer identity ending in a wildcard; prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(glob)**/*.sh' | xargs -0 -r grep -H -n -E '(certificate-?[Ii]dentity-?([Rr]egexp)?|certificate_identity_regexp)[^#]*\.\*' --
# GHA-TOK-11: stored registry tokens. Read each hit for a registry with trusted publishing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'TWINE_PASSWORD|NODE_AUTH_TOKEN|NPM_TOKEN|CARGO_REGISTRY_TOKEN|RUBYGEMS_API_KEY|PYPI_(API_)?TOKEN' --
# GHA-TOK-12: a token expression inside a URL. Prints nothing when compliant
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'https?://[^/@]*[$][{][{][^}]*(secrets\.|github\.token)[^}]*[}][}][^/@]*@' --
```

## Scope Keys

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-TOK-07 | Spell every `permissions:` scope key as the workflow-syntax table does, with hyphens: `artifact-metadata`, `pull-requests`, `security-events`, `id-token`. Never copy `artifact_metadata` from the changelog prose. `models` takes `read` or `none` only, so never write `models: write`. | The 2026-01-13 changelog writes `artifact_metadata`, and the key the parser accepts is `artifact-metadata` [GHA-F20]. zizmor 1.33.1 reports no unknown scope, so a zizmor-only gate passes the typo. | actionlint `[permissions]` reports the underscore key and `models: write`. See block GHA-TOK-07: it prints nothing when compliant, and it was red on `artifact_metadata: write`, `pull_requests: write` and `models: write` and quiet on the hyphenated forms. A hit on a non-permission key is read and passed, and so is a hit inside an action's `with:` input (a `permissions: \|` string of a token-exchange action is not a workflow scope). actionlint 1.7.12 also rejects `copilot-requests`, `code-quality` and `vulnerability-alerts` [GHA-F03]: that is linter lag, not a reason to drop the scope. | MUST |

```sh
# GHA-TOK-07: underscore scope keys and models: write
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E '^[[:space:]]+([a-z]+_[a-z_]+:[[:space:]]*(read|write|none)|models:[[:space:]]*write)' --
```

## Wrong and Right

Root permissions (GHA-TOK-01).

```yaml
# wrong: no root block, no job block
jobs:
  test:
    runs-on: ubuntu-26.04
# right
permissions: {}
jobs:
  test:
    runs-on: ubuntu-26.04
    permissions:
      contents: read
```

Publish from a pre-built artifact (GHA-TOK-02). Pack in the build job, never in the credentialed one. `pnpm` and changesets need `pnpm pack` first, because publishing rewrites `workspace:` ranges.

```yaml
# wrong: one job installs, builds and holds the OIDC token
jobs:
  publish:
    permissions:
      id-token: write
    steps:
      - run: npm ci && npm run build && npm publish
# right: the build job packs, the publish job installs nothing
jobs:
  build:
    permissions:
      contents: read
    steps:
      - run: npm ci --ignore-scripts && npm run build && npm pack
      - uses: actions/upload-artifact@0000000000000000000000000000000000000000 # v7.0.2
        with:
          name: package
          path: '*.tgz'
  publish:
    needs: build
    permissions:
      id-token: write
    steps:
      - uses: actions/download-artifact@0000000000000000000000000000000000000000 # v8.0.2
        with:
          name: package
      - run: npm publish ./*.tgz
```

Secrets to a reusable workflow (GHA-TOK-03).

```yaml
# wrong
jobs:
  call:
    uses: ./.github/workflows/publish.yml
    secrets: inherit
# right
jobs:
  call:
    uses: ./.github/workflows/publish.yml
    permissions:
      contents: read
    secrets:
      REGISTRY_TOKEN: ${{ secrets.REGISTRY_TOKEN }}
```

Secret scope (GHA-TOK-04).

```yaml
# wrong
env:
  TOKEN: ${{ secrets.REGISTRY_TOKEN }}
# right
steps:
  - env:
      TOKEN: ${{ secrets.REGISTRY_TOKEN }}
    run: ./publish.sh
```

Trust policy (GHA-TOK-06), shown in the AWS IAM condition shape.

```json
{"StringLike": {"token.actions.githubusercontent.com:sub": "repo:ORG/*"}}
{"StringEquals": {"token.actions.githubusercontent.com:aud": "sts.amazonaws.com", "token.actions.githubusercontent.com:sub": "repo:OWNER@OWNER_ID/REPO@REPO_ID:environment:prod"}}
```

The first line is wrong and the second is right. Fill OWNER, OWNER_ID, REPO and REPO_ID from the repository; never invent them.

Scope key (GHA-TOK-07).

```yaml
# wrong
permissions:
  artifact_metadata: write
# right
permissions:
  artifact-metadata: write
```

## What Agents Get Wrong Here

Ranked by how often each bites.

1. **Stale-era idioms.** The agent assumes checkout v6 fixed the credential leak and leaves `persist-credentials` at its default, writes a root `contents: read`, and copies a name-only or wildcard OIDC subject. Check: zizmor `artipacked`, the GHA-TOK-01 and GHA-TOK-06 commands.
2. **Convenience privilege.** The agent writes `secrets: inherit` as "the simple call", `id-token: write` at the root "to make OIDC work", and one publish job that also builds. Check: zizmor auditor `excessive-permissions` and `secrets-inherit`, plus the GHA-TOK-02 reading of every credentialed job.
3. **Identity by label.** The agent takes an environment name as protection, and valid provenance as a clean build. Check: the GHA-TOK-05 `gh api` call, and GHA-TOK-02 for the build.
4. **Silencing the guard.** The agent drops a valid scope (`copilot-requests`, `code-quality`, `vulnerability-alerts`) because actionlint 1.7.12 calls it unknown, or adds a broad ignore to turn the run green. Check: every actionlint ignore matches one exact message, and the scope stays in the file.
5. **Prose over implementation.** The agent copies `artifact_metadata: write` from the changelog, writes `models: write`, or writes a trust condition on `ref_protected` because the provider advertises it. Check: actionlint `[permissions]`, the GHA-TOK-07 command, and the GHA-TOK-06 `ref_protected` command.
6. **Trusting tool silence.** The agent treats a clean zizmor run as proof that every job has a block, though zizmor does not flag a job without a block under root `{}`, and misses `id-token: write` on a build job and an unknown scope key. Check: `job_permissions.awk` and the GHA-TOK-02 reading, whatever zizmor printed.
