# Goal: Build legs — packages the mirror builds, with `cargo` and `build.command` as the two build kinds

Source: .claude/artifacts/adr_build_legs.md · Written: 2026-12-03 by /hex-loop

## Definition of done

- [x] Generic sections moved from the cargo ADR into adr_build_legs.md — evidence: pipeline P1 records, merge
  `cc3df7a`; `.claude/artifacts/adr_build_legs.md` holds the shared contract, the cargo ADR keeps the cargo
  kind.
- [x] v1 shared contract: BuildStep, build: block, build host L13, plan.json v5 — evidence: contract wave plus
  merges `9050537` (build module), `5e0fda1` (plan v5), `837bdda` (renderer); goldens `mirror-cargo.txt`,
  `mirror-build-command.txt`, `mirror-cargo-build-runner.txt`; integration gate on `fcf95de` (`task
  bazel:test:unit` 14 targets / 2701 cases, `task rust:verify`, `task bazel:test:accept` all exit 0).
- [x] v1 cargo build kind per adr_cargo_source_kind.md — evidence: merges `86397bd` (cargo source), `52a0148`
  (prepare), `14c26ac` (push); native acceptance `test_mirror_cargo.py` 39 passed and
  `test_harness_cargo_index.py` 3 passed on `fcf95de`.
- [x] v1.1 command build kind: build.command, BC2 — evidence: merge `fda2945`; native acceptance
  `test_mirror_build_command.py` 7 passed on `fcf95de` (strict xfail removed in `d802b2d`);
  `test_reference_pipeline.py` 3 passed.
- [x] SBOM is a build artifact for both kinds (L10) — evidence: `4f2605e` (`cargo cyclonedx --spec-version
  1.5`, accepted by push); the cargo `sbom_world` cases in `test_mirror_cargo.py` and the command SBOM cases
  in `test_mirror_build_command.py` pass on `fcf95de`.
- [x] Renderer, error mapping, docs (BC4-BC6) — evidence: merges `837bdda` (renderer), `0692db3` (docs),
  `8b75452` (round-2 docs fixes); new page `docs/non-github-ci.md`; decisions D14, D15, D21 fix the exit
  codes; integration gate on `fcf95de` (`task bazel:test:unit` 14 targets / 2701 cases, `task rust:verify`,
  `task bazel:test:accept` all exit 0).
- [x] ADR Validation list green — evidence: all 12 rows of `adr_build_legs.md` § Validation and all 9 rows of
  `adr_cargo_source_kind.md` § Validation are ticked, each with its test or run. The last row closed on
  verify-basic run 47264540431 (`lint`, `test`, `build`, `docs` success on `7bc000b`) and the release gate
  `task verify:scoped`, exit 0. The check runs of the final head are in the DONE block.
- [x] e2e-mirror tier 2 green: cargo-build, command-build zstd — evidence: fixture `ocx-sh/e2e-mirror`,
  generation `g9`, dev build `0.6.5-pr131_20261204041019` of `7bc000b`. Runs `cargo-build` 47300645362 (15
  jobs green), `cargo-build-sbom` 47300651038 (12), `command-build` 47300658002 (12, zstd 1.5.7); the one red
  job in each is the fixture's `notify` webhook, classified below. Client checks green: `b01` 47303878032 (6
  platforms verify), `b02` 47303891472 (5 platforms, attestation verifies and the SBOM reads), `b03`
  47303905220 (5 platforms). Designed reds on `g8`: `cargo-build-libonly` 47269057439, `command-build-partial`
  47269064480 and its second run 47271825975.
- [ ] PR merge-ready (DONE block only) — evidence: the PR URL, and the
  PR is not a draft.
- [ ] CI green per job (DONE block only) — evidence: every check run on
  the PR head SHA with its conclusion; every skipped job states its
  skip reason (its `if:` or path filter).
  A skip with no reason is not green.
- [ ] Deep verify passed (DONE block only) — evidence: the full documented verification result.

## Autonomy

- Prompting: never — no question waits for a human; a doubt runs
  § Issue resolution.
- Granted acts (authority: the pasted prompt): You can use the E2E mirror repository, create a new E2E
  repository in the ocx.sh; You can push force to feature branches of the ocx mirror as well as one of ocx
  itself if you need adoptions there; You can create the pull request, you can push, you can run deep
  verification
- Forbidden or narrowed acts: None.

## Issue resolution

Every doubt — an ambiguous requirement, a design question, a failure
with an unclear cause — runs this protocol:

1. Delegate the research to a sub-orchestrator.
2. Record question → research → decision in this file or in the PR.
3. Defer to a GitHub issue only in hard cases — the research ends with no
   decision, or the decision needs an act outside the grants; the issue
   link is the recorded decision.
4. Every doubt not deferred ends in an action.
5. A pre-existing failure that blocks done is in scope and runs this
   protocol.
6. Findings outside this goal's scope become follow-up issues.
7. Secrets and credential-bearing logs are never written to any committed
   file, commit message, PR text, PR comment or review comment, or issue.
   Security findings are never filed as issues:
   this file records them by reference only — location and class, no
   secret value or exploit detail — and only the DONE block reports them
   in full.

## Loop shape

- Entry point: Run the /hex-plan skill on "Build legs — packages the mirror builds, with `cargo` and `build.command` as the two build kinds, per .claude/artifacts/adr_build_legs.md".
- Refinement rounds: 3 — counts outer cycles: each review ⇄ execute
  pass is one, and so is every failed repair or retry cycle — a red
  gate's fix pass, an execute or finalize retry, a post-finalize CI fix ⇄
  re-finalize pass. Inner review-fix rounds do not count, and their limit
  is untouched.
  Past `3`, the DONE block reports every remaining criterion `not met`
  and the run stops.
- Inner loop: "If there are, if the loops are converging, you maybe make free loops and also make sure after
  your last review, you can always run and execute and without an additional review at the end to just finish
  everything up before creating tons of stories." Reading by /hex-loop, not the owner's words: "free loops"
  is taken as "three loops", hence the cap above. A review-fix loop that still converges may use its full
  round limit. After the last review of the run, its findings are fixed by one more execute pass and the run
  goes straight to /hex-finalize, with no further review. A finding that can be fixed inside this goal is
  fixed in the run; it does not become an issue.
- Ticks: /hex-loop commits nothing. The session creates or switches to
  the branch the pasted prompt's I9 names and commits this file first on
  it. A box is ticked only between hex-mode runs, never during one, and
  each tick is committed at once; every tick lands before the final
  /hex-finalize, none after it. The `(DONE block only)` criteria are
  evidenced only in the closing DONE block, never ticked.

## Rules

None.

## Emphasis

- "There has been too many loops which kind of Broke as the simple permissions you already always have, as
  well as for your review loops."
- "Also, I really want to make sure that you have all the permissions."

## Context

- Source ADR, the shared build-leg contract: `.claude/artifacts/adr_build_legs.md` (its § Implementation
  Plan, § Validation and the end-to-end table name the work behind each criterion).
- Child ADR, the cargo build kind: `.claude/artifacts/adr_cargo_source_kind.md`.
- Companion design: `.claude/artifacts/system_design_cargo_source_kind.md`.
- Declarative-plan hard rule: `AGENTS.md` § Product; the renderer separation it leaves open is
  https://github.com/ocx-sh/ocx-mirror/issues/129 and is not part of this goal.
- End-to-end tiers: `.claude/skills/e2e-test/SKILL.md`; the fixture repository is `ocx-sh/e2e-mirror`.
- Upstream changes to ocx: `.claude/skills/ocx-upstream-pr/SKILL.md`.
- Threat model every security review reads first: `.claude/rules/security-threat-model.md`.
- The branch `hex/adr-build-legs` already holds the three record commits on top of `origin/main` `520f3ca`.
- Local state set aside at run start (not part of this goal): the worktree held an uncommitted `external/ocx`
  checkout of `9dd9e91` and a one-line `Cargo.lock` change. Both are kept in the ref
  `refs/backup/uno-local-pre-hex-loop` (`20da36e`); the run started from a clean tree at the committed pointer.

## Decisions (question → research → decision)

- Dev-channel build for the end-to-end tier (plan row E-2). Question: is dispatching `release.yml` with
  `mode=dev` on this branch covered by a grant? Research: the ADR's end-to-end table names exactly this act
  for tier 2 ("pinned to a dev build of this branch (`release.yml` `mode=dev`)");
  `.claude/skills/e2e-test/references/dev-channel.md` documents it; `AGENTS.md` § Registries documents the
  workflow, its `mode` input and the pull-request track `ghcr.io/ocx-sh/dev/mirror:<ver>-pr<N>_<TS>`; the
  branch changes no file under `.github/`. Decision: the dispatch runs only inside `/hex-finalize`, under the
  prompt's "dispatch documented release-grade workflows (C-813)", on this branch and never on `main`. The
  research was three file reads, done by the meta-orchestrator and not delegated.
- Scrub denylist wider than the ADR (plan decision D16). Decision: keep the wider list, since a build child
  needs none of the added names and no ADR-required variable is removed; the ADR text gets a dated
  implementation note. The owner can narrow it back.
- Single-host check S21 (plan row E-6). `sudo` needs a password on this host, and creating a system user is
  not a granted act. Decision: run the reference pipeline as the user `ocx-build` inside a local container,
  which is a host that has that user.
- Workflow stubs on the fixture's default branch (plan row E-3d). `workflow_dispatch` needs the workflow file
  on the default branch, and the README of `ocx-sh/e2e-mirror` states the convention ("main holds one stub
  per workflow"). Decision: the 20 stubs of the five build-leg cases were pushed to its `main` under "You can
  use the E2E mirror repository"; they fail by design when dispatched there. The cases live on its branch
  `hex/signing-dogfood-mirror`, generation `g7`.
- Refinement cycle 1 of 3 (first push, pull request 131). Three red signals, one fix pass:
  the sharded acceptance lane (parallel test workers ran `rustup toolchain install` against one
  `RUSTUP_HOME`); the end-to-end tier (a build leg with no tool group never got `ocx-mirror`, and a leg's tool
  groups were pulled but not put on `PATH`, because the setup action activates the default group only); the
  deep tier (a test certificate without key identifiers and a test spec naming the host platform twice on
  macOS, one skip-ledger row and one floor on Windows and macOS). Deep verification was dispatched early, on
  the first pushed commit, to get the macOS and Windows signal before the end-to-end rerun.
- Classified, not fixed: the fixture's `notify` job exits 69 on a webhook network error. An older run of
  another case there shows the same with a green push, so this branch did not cause it.
- Refinement cycle 2 of 3 (second push, commit `7bc000b`). Deep verification went green on that commit. The
  sharded acceptance lane stayed red on six cargo SBOM tests: CI puts only the default tool table on `PATH`,
  and `cargo-cyclonedx` and `jq` sat in the `test` group alone. Decision: both join `[tools]`, as `zot` and
  `cosign` already do. The dev build's first attempt lost one leg to a download timeout and was rerun once.
- End-to-end rerun on the dev build of `7bc000b`, fixture generation `g8`. The renderer fixes hold. Two more
  reds had fixture causes. A gnu build under a bare `linux/amd64` key fails the default `libc_lint`, so the
  cargo cases name `+libc.glibc`; `docs/reference/mirror-yml.md` says so, and an earlier refusal at
  `pipeline plan` is a follow-up issue, since the cargo record defines the bare key as the gnu triple. The
  pinned `cargo-cyclonedx` package has no `windows/arm64` leaf, so the SBOM case drops that platform.
- Client checks on generation `g8`: the command check passed, the two cargo checks failed. Two causes sat in
  the fixture's check script: it asked for a bare `linux/amd64` where the package now names `+libc.glibc`, and
  the SBOM check still listed `windows/arm64`. A third cause is behaviour already on `main`: the rerun after
  the partial run rebuilt every platform, and a second push of a byte-identical manifest attached a second
  SBOM attestation, which `ocx package sbom` refuses to choose between. Research: one read-only worker, code
  read plus the fixture runs. Decision: out of this goal's scope, follow-up issue
  https://github.com/ocx-sh/ocx-mirror/issues/133; the fixture moves to generation `g9`, a fresh namespace,
  and the three green cases run once more there.
- Refinement cycle 3 of 3 (third push, commit `b962352`; the pull request was ready and both check tiers were
  green). The automated review that the ready flip started raised one finding inside the threat model.
  Recorded by reference only: `crates/ocx_mirror_source/src/cargo/archive.rs`, improper handling of case
  sensitivity (CWE-178) in the unpack filter; the DONE block reports it in full. Decision: fixed in the run,
  test first, then one more gate and push. The end-to-end rows stay on the dev build of `7bc000b`: the fix
  changes a name comparison that the fixture crates do not reach, and unit tests cover it.
