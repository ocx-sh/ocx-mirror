---
title: Cache and Artifact Trust in GitHub Actions
summary: The GHA-CACHE rows for cache-mode on credentialed and low-trust jobs, the caller cap on reusable workflows, cache key shape, matrix artifact names, artifact majors and what an upload may contain
---

# Cache and Artifact Trust in GitHub Actions

Owns which jobs may restore or save a cache, how a caller caps a callee, how a cache key is built, and what an artifact may hold and how long it lives. The credentialed jobs themselves are GHA-TOK-02, and the exit-time cache rows of other skill sets are TEL-CI-10 and TEL-BUILD-01, which GHA-CACHE-04 reconciles. The lint-gate ignore for `cache-mode` belongs to the GHA-GATE rows. Run every command from the repository root. `CHECKS` is `.claude/skills/github-actions-quality-reference/checks` (`$CLAUDE_CONFIG_DIR/skills/github-actions-quality-reference/checks` when installed globally).

Contents: [Dates and Versions](#dates-and-versions) · [Cache Trust](#cache-trust) ·
[Cache Keys and Artifacts](#cache-keys-and-artifacts) · [Wrong and Right](#wrong-and-right) ·
[What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured 2026-12-11 on planted fixtures. Tool versions and platform facts are in [references/facts.md](references/facts.md): `cache-mode` [GHA-F14], the cache default by trigger [GHA-F15], actionlint 1.7.12 and the keywords it rejects [GHA-F03], zizmor 1.33.1 [GHA-F04], the artifact majors [GHA-F40], `actions/cache` [GHA-F41] and the first-party majors [GHA-F42]. IDs in this file are GHA-CACHE-01 to GHA-CACHE-06 with no gap and no retired ID.

| Fact | Value (as of 2026-12) | Source and source date | Rows |
|---|---|---|---|
| `cache-mode` | GA 2026-09-10; values `read`, `write`, `write-only` and `none`; github.com only [GHA-F14]. actionlint 1.7.12 rejects the key (`unexpected key "cache-mode" for "job" section`), which is linter lag: the fix is a named, dated ignore, never deleting the key | [changelog](https://blog.github.com/changelog/2026-09-10-control-github-actions-cache-access-with-cache-mode/), 2026-09-10 | 01, 02, 03 |
| cache default by trigger | `write` on the default branch only for `push`, `workflow_dispatch`, `repository_dispatch`, `delete`, `registry_package`, `page_build` and `schedule`; every other default-branch event (named: `pull_request_target`, `issue_comment`, `workflow_run`) gets `read`; `pull_request` and `release` keep read-write in their own non-default scope [GHA-F15] | [dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching), 2026-12 | 02 |
| read-only token for untrusted triggers | a platform default that shipped before `cache-mode` GA | [changelog](https://blog.github.com/changelog/2026-06-26-read-only-actions-cache-for-untrusted-triggers/), 2026-06-26 | 02 |
| reusable-workflow cache cap | with no caller cap, a callee may request `write` on a low-trust trigger; a callee beyond an explicit cap does not start and GitHub reports a validation error (the error text is not measured) | [dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching), 2026-12 | 02, 03 |
| `ACTIONS_CACHE_MODE` | exported from runner v2.336.0, and set only in `NodeScriptActionHandler.cs:81-83` and `ContainerActionHandler.cs:242-244`, never in `run:` or composite `run:`; the docs say it "is not available to `run` steps"; latest runner v2.339.0 [GHA-F36] | [v2.336.0](https://github.com/actions/runner/releases/tag/v2.336.0), 2026-07-20 | 03 |
| zizmor `cache-poisoning` | knows `cache-mode` since 1.31.0 and goes quiet once `none` is in effect; it reported nothing on an uncapped reusable-workflow call under `pull_request_target` (zizmor 1.33.1, auditor persona) | local run, 2026-12-11 | 01, 02 |
| implicit setup-action caches | `actions/setup-go` `cache` defaults `true`; `astral-sh/setup-uv` `enable-cache` is `auto` and skips release, tag push, `pull_request_target` and `workflow_run`; `actions/setup-node` v7 `package-manager-cache` defaults `true` when `package.json` names npm | each action's `action.yml`, read 2026-12-11 | 01 |
| Clinejection | an agent job and a nightly publish job shared a cache scope; the cache was evicted past 10 GB and refilled with poisoned `node_modules` under the publish job's keys | [Clinejection](https://adnanthekhan.com/posts/clinejection), 2026-02-09 | 01 |
| artifact majors and limits | upload v7 (v7.0.0 2026-02-26), download v8; 500 artifacts per job; retention default 90 days, range 1 to 90; v3 dead since 2025-01-30 [GHA-F40] | [upload-artifact](https://github.com/actions/upload-artifact), 2026-12 | 05, 06 |
| retention setting scope | since 2026-10-01 the setting also covers checks, runs and statuses; the public cap is 90 and the default is unchanged | [changelog](https://blog.github.com/changelog/2026-10-01-actions-retention-now-covers-checks-runs-and-statuses/), 2026-10-01 | 06 |
| `actions/cache` | current v6; v5 needs runner 2.327.1; the legacy service went off 2025-02-01 so v1 and v2 fail [GHA-F41] | [actions/cache](https://github.com/actions/cache), 2026-12 | 05 |

## Cache Trust

Commands that contain a pipe sit in the block under the table, labelled by ID. A command that lists files and then greps is two commands: read each grep hit against the file list printed just before it. Run the canary first. A line that starts with `canary:` means a list is empty and every empty result below is void.

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-CACHE-01 | Release, publish, deploy and attest jobs, and every credential job (the GHA-TOK-02 definition: `id-token: write`, a `contents`, `packages`, `pages` or `deployments` write used to release or publish, or a publish or deploy secret), set `cache-mode: none` (keyword GA 2026-09-10, as of 2026-12, [GHA-F14]). They also switch off the implicit cache of every setup action: setup-node `package-manager-cache: false`, setup-go `cache: false`, setup-uv `enable-cache: false`, setup-gradle `cache-disabled: true`, setup-python with no `cache:`, and no `Swatinem/rust-cache` or `actions/cache` step in the job. | A restore is a blind tar extraction into a job that holds a credential (Clinejection). The setup inputs stay needed because they survive a copy to a host without the keyword. zizmor suppresses `cache-poisoning` once `none` is in effect. actionlint 1.7.12 rejects the keyword, so the gate needs the named ignore owned by the lint-gate rows [GHA-F03]. | See block GHA-CACHE-01. The first command lists files with a credential scope and no `cache-mode: none`: read each credentialed job in them. The second lists every enabled cache value, quoted or not, of any ecosystem. The third lists the setup and cache steps, because a default-on cache has no key to grep: in each credentialed job every setup step carries its off switch and no cache step exists. zizmor `cache-poisoning` reports nothing. A plain `contents: write` or `pull-requests: write` job that only pushes a bot commit or posts a comment is not a credential job in this sense, and a missing `cache-mode: none` there is a SHOULD: the first command lists every file with `contents: write`, so read which job holds the scope before you grade it. | MUST for a credential job, SHOULD for a bot-commit or PR-comment job |
| GHA-CACHE-02 | Never declare `cache-mode: write` or `write-only` on a low-trust trigger. A low-trust trigger is any event that resolves to the default branch other than `push`, `workflow_dispatch`, `repository_dispatch`, `delete`, `registry_package`, `page_build` and `schedule`; the common ones are `pull_request_target`, `workflow_run`, `issue_comment` and `issues` (as of 2026-12, [GHA-F15]). On those triggers use `none` whenever PR or issue content, or a build, is touched, and set `cache-mode: read` or `none` on every job that calls a reusable workflow (the `uses:` job). Only credential-free jobs on the default branch (`push`, `schedule`) seed caches with `write`. PR test jobs use `read`. | An explicit `write` overrides the platform's read default on low-trust events, and a default-branch entry can be restored by every branch. The default does not bind a callee: "If the calling job neither sets nor inherits an explicit `cache-mode`, the called workflow can explicitly request `write` even when the caller's low-trust trigger defaults to `read`". A callee in another file or repository would otherwise bypass the first sentence of this rule. | See block GHA-CACHE-02. The first two commands list low-trust files and then every explicit `write`: a hit in a listed file is the finding, and a `push` seeding job stays green. The third lists low-trust files that call a reusable workflow and carry no `read` or `none` cap anywhere; read each listed call. The fourth lists every call. The file filter names four triggers, so read any workflow on another non-trusted default-branch event (for example `discussion_comment`) by hand. Neither zizmor nor actionlint sees an uncapped call, and neither sees an `actions/cache` save under `pull_request_target` with the default mode, so read for both. | MUST |
| GHA-CACHE-03 | A job that calls a reusable workflow which caches sets `cache-mode` on the `uses:` job to cap the callee; on a low-trust trigger the cap is MUST under GHA-CACHE-02. Keep the callee's own `cache-mode` within the caller's cap: a callee that asks for more is not clamped, the run does not start, and `read` and `write-only` do not overlap, so a `write-only` caller cannot call a callee that declares `read`. Do not set `fail-on-cache-miss: true` in a job whose mode can deny a restore. Never read `ACTIONS_CACHE_MODE` in a `run:` step, a composite action's `run:` included, and never gate logic on it. For diagnostics read the `Cache mode: <mode>` line the runner logs at job start. | The docs say "the run does not start and GitHub reports a validation error" for a callee beyond the cap. A denied restore is a silent miss. The runner sets the variable only for JavaScript and container actions, so in `run:` it is always empty. | See block GHA-CACHE-03: any `ACTIONS_CACHE_MODE` hit in a workflow or `action.yml` is a finding, and both linters stay silent on `$ACTIONS_CACHE_MODE` and `${{ env.ACTIONS_CACHE_MODE }}` in `run:`. Read each `uses:` job that calls a caching callee and compare its cap with the callee's `cache-mode`. | SHOULD |

```sh
# canary: every list must print nothing
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r -n 1 echo | awk 'END { if (NR == 0) print "canary: no workflow files listed" }'
# GHA-CACHE-01: files with a credential scope and no cache-mode: none; read each credentialed job in them
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='.?id-token.?:[[:space:]]*.?write|.?(contents|packages|pages|deployments).?:[[:space:]]*.?write' LACKS='cache-mode:[[:space:]]*.?none' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-CACHE-01: every enabled cache value of any ecosystem, quoted or not; in a credentialed job each hit is a finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E '^[[:space:]]*(cache|enable-cache)[[:space:]]*:' -- | grep -v -E ":[[:space:]]*[\"']?false[\"']?[[:space:]]*$"
# GHA-CACHE-01: setup and cache steps whose default caches no key reveals; check each credentialed job for the off switch
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'actions/setup-node@|actions/setup-go@|setup-gradle@|astral-sh/setup-uv@|Swatinem/rust-cache@|actions/cache(/restore)?@' --
# GHA-CACHE-02: low-trust files, then every explicit write or write-only; a hit in a listed file is the finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*(pull_request_target|workflow_run|issue_comment)[[:space:]]*:|^on:.*(pull_request_target|workflow_run|issue_comment)|^[[:space:]]*issues:[[:space:]]*$|^on:.*issues' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E "cache-mode:[[:space:]]*[\"']?(write|write-only)" --
# GHA-CACHE-02: low-trust files that call a reusable workflow and carry no read or none cap anywhere
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='^[[:space:]]*(pull_request_target|workflow_run|issue_comment)[[:space:]]*:|^on:.*(pull_request_target|workflow_run|issue_comment)|^[[:space:]]*issues:[[:space:]]*$|^on:.*issues' ALSO='^[[:space:]]+uses:[[:space:]]*["'"'"']?[^[:space:]]+\.ya?ml' LACKS='cache-mode:[[:space:]]*.?(read|none)' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-CACHE-02: every reusable-workflow call; each in a low-trust file carries a read or none cap
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E '^[[:space:]]+uses:[[:space:]]*["'"'"']?[^[:space:]]+\.ya?ml' --
# GHA-CACHE-03: fail-on-cache-miss and ACTIONS_CACHE_MODE; an ACTIONS_CACHE_MODE hit is always a finding
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E 'fail-on-cache-miss:[[:space:]]*true|ACTIONS_CACHE_MODE' --
```

## Cache Keys and Artifacts

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GHA-CACHE-04 | Build a dependency or toolchain cache key as `<role>-${{ runner.os }}-${{ runner.arch }}-<toolchain>-${{ hashFiles('<lockfiles>') }}`. Never include `run_id`, `run_attempt`, `github.sha` or trace values, except in the rolling-cache form: a save-only step on the default branch whose key ends in `github.sha`, restored through a `restore-keys` prefix that names no lockfile hash (the shape Rust projects use for a growing `target/`; measured in deno's generated workflow). That form needs a retention note, because every default-branch run writes a new entry. `restore-keys` may drop only the hash segment. On a `pull_request_target` or other low-trust trigger never build the key from an attacker-class value (the PR author's login) together with a prefix `restore-keys`: any PR author writes an entry in the default-branch scope that a later run of the same bot restores (vite `bot.yml`, 2026-12-11; one repository, read with GHA-CACHE-02). Data that hands off within one run goes through an artifact named `...-${{ github.run_id }}-${{ github.run_attempt }}`, not `actions/cache`. | A key scoped to one run never hits, and a key without the attempt makes attempt 2 read attempt 1's leftovers. One rule reconciles TEL-CI-10 (scratch) with TEL-BUILD-01 (build inputs). | See block GHA-CACHE-04. The first command lists a one-line key that names a run or SHA value. The second lists block-form keys, whose value sits on the next lines, so read them. Each hit is either scratch handed through an artifact (passes) or a build cache key (violation). | SHOULD |
| GHA-CACHE-05 | In a matrix job, each `upload-artifact` `name:` includes a `${{ matrix.* }}` value, and downloads use `pattern:` with `merge-multiple: true`. Keep `upload-artifact` and `download-artifact` on paired majors and bump them together [GHA-F40]. Never use artifact v3 (dead since 2025-01-30) or `actions/cache` v1 or v2 (dead since 2025-02-01, [GHA-F41]). | v4 and later artifacts are immutable and unique per run, so the second matrix leg fails at run time. Neither actionlint nor zizmor catches the collision. | See block GHA-CACHE-05. The first command lists matrix files whose uploads never name a matrix value: read the `name:` under each `upload-artifact` of a job with `strategy:`. The second lists the artifact and cache pins to compare majors. | MUST |
| GHA-CACHE-06 | Upload a named output directory. Never upload `.`, `${{ github.workspace }}`, `~` or `$RUNNER_TEMP`, and do not set `include-hidden-files: true` without an exclusion list. Set `retention-days` on every upload: 1 to 7 days for PR and test artifacts, at most 30 for build handoff, and up to 90 only for release evidence. | Artifacts are public on public repositories and have leaked tokens (Unit 42 ArtiPACKED, 2024-08-13). The default retention is 90 days, and the 2026-10-01 change widened what the setting covers, not the default (as of 2026-12). | See block GHA-CACHE-06: the first command lists files with an upload and no `retention-days:`, the second lists whole-directory paths and the hidden-files switch. Read each upload's `path:` and `retention-days:`. | SHOULD |
| GHA-CACHE-07 | Pass the build's digest to the credential job and re-check it there: the build job prints `sha256sum` of `dist/` as a job output, and the publish job re-hashes the downloaded artifact and fails on a mismatch before the publish step. | An artifact is a mutable hand-off between a job that runs build code and a job that holds the credential (GHA-TOK-02): the digest in a job output, which build code cannot rewrite after the job ends, closes that gap. Measured: langchain `_release.yml` (`Verify dist checksums` against `needs.build.outputs.dist-sha256sums`, 2026-12-11). One repository, so CONSIDER. | Reading heuristic: the publish job reads a digest from `needs.<build>.outputs` and compares it. | CONSIDER |

```sh
# GHA-CACHE-04: a one-line key naming a run or SHA value; scratch through an artifact passes, a build cache key fails
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E '^[[:space:]]*key:.*(run_id|run_attempt|github\.sha)' --
# GHA-CACHE-04: block-form keys; read the next lines for run_id, run_attempt and github.sha
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E '^[[:space:]]*key:[[:space:]]*[|>]' --
# GHA-CACHE-05: matrix files whose uploads never name a matrix value
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='upload-artifact@' ALSO='^[[:space:]]+matrix:' LACKS='name:.*matrix\.' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-CACHE-05: artifact and cache pins; compare the majors
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' | xargs -0 -r grep -H -n -E '(upload|download)-artifact@|actions/cache(/(save|restore))?@' --
# GHA-CACHE-06: files with an upload and no retention-days
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | HAS='upload-artifact@' LACKS='retention-days:' xargs -0 -r awk -f "$CHECKS"/file_gate.awk --
# GHA-CACHE-06: whole-directory upload paths and the hidden-files switch
git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | xargs -0 -r grep -H -n -E 'path:[[:space:]]*[[:punct:]]?(\.|~|\$RUNNER_TEMP|\$\{\{[[:space:]]*github\.workspace[[:space:]]*\}\})[[:punct:]]?[[:space:]]*$|include-hidden-files:[[:space:]]*true' --
```

## Wrong and Right

Release job cache (GHA-CACHE-01).

```yaml
# wrong
release:
  steps:
    - uses: actions/setup-node@0000000000000000000000000000000000000000 # v7.2.0
      with:
        cache: npm
# right
release:
  cache-mode: none
  steps:
    - uses: actions/setup-node@0000000000000000000000000000000000000000 # v7.2.0
      with:
        package-manager-cache: false
```

Cache key (GHA-CACHE-04).

```yaml
# wrong
key: deps-${{ github.run_id }}
# right
key: deps-${{ runner.os }}-${{ runner.arch }}-node22-${{ hashFiles('**/package-lock.json') }}
restore-keys: deps-${{ runner.os }}-${{ runner.arch }}-node22-
```

Matrix upload (GHA-CACHE-05).

```yaml
# wrong: every leg uploads the same name, so the second leg fails
- uses: actions/upload-artifact@0000000000000000000000000000000000000000 # v7.0.2
  with:
    name: dist
    path: dist/
# right
- uses: actions/upload-artifact@0000000000000000000000000000000000000000 # v7.0.2
  with:
    name: dist-${{ matrix.os }}
    path: dist/
# in the consuming job
- uses: actions/download-artifact@0000000000000000000000000000000000000000 # v8.0.2
  with:
    pattern: dist-*
    merge-multiple: true
```

Upload scope (GHA-CACHE-06).

```yaml
# wrong
with:
  path: .
# right
with:
  name: dist
  path: dist/
  retention-days: 7
```

## What Agents Get Wrong Here

Ranked by how often each bites.

1. **Stale-era idioms.** The agent writes `actions/cache@v2` or `upload-artifact@v3`, omits `cache-mode`, or deletes it because actionlint 1.7.12 rejects the key. Check: the GHA-CACHE-01 and GHA-CACHE-05 commands, and a diff review for removed keys.
2. **Convenience privilege.** The agent adds `cache: npm` to a release job "for speed", sets `cache-mode: write` on `pull_request_target` "to make the cache work", and calls a caching reusable workflow from a low-trust trigger with no `cache-mode` cap. Check: zizmor auditor `cache-poisoning`, plus the GHA-CACHE-02 caller-cap commands. zizmor is silent on an uncapped call, so the listing is the only check.
3. **Silencing the guard.** The agent drops `cache-mode` or adds a broad actionlint ignore to turn a run green. Check: every actionlint ignore matches one exact message.
4. **Prose over implementation.** The agent reads `$ACTIONS_CACHE_MODE` in a `run:` step because the runner change says it is exported "to steps", and it is always empty there. It also assumes a callee's looser `cache-mode` is clamped, when the run does not start. Check: the GHA-CACHE-03 command, and a comparison of each `uses:` job's cap with the callee's `cache-mode`.
5. **Silent collisions.** The agent uploads a fixed artifact name from a matrix leg, or keys a cache on `run_id` so it never hits. Neither linter flags either one. Check: the GHA-CACHE-04 and GHA-CACHE-05 commands.
6. **Trusting tool silence.** The agent treats a clean zizmor run as proof of cache safety, though zizmor misses a cache save under `pull_request_target` and an uncapped reusable-workflow call. Check: run the GHA-CACHE-02 commands whatever zizmor printed.
