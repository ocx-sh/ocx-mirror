---
title: Component Design and Versioning
summary: The GL-COMP rows for component layout, forbidden global keywords, collision-safe names, stage and image inputs, the instance host, rules inputs, component context, and the breaking-change taxonomy
---

# Component Design and Versioning

Owns the body of a Catalog component: what a `templates/` file may emit, how it names what it emits, and which changes need a MAJOR version. A component is an API that merges into a stranger's pipeline. Its public surface is the input ids, types, defaults and validation, plus the job, hidden-job and stage names it emits, plus the runner, GitLab version and tier it needs. The `spec:inputs` header is the GL-INPUT rows. Self-test and release are the GL-CAT rows (GL-CAT-01 to GL-CAT-09, GL-CAT-17). How a consumer pins a component is GL-CAT-10 to GL-CAT-16.

Contents: [Dates and Versions](#dates-and-versions) · [Scope and Canary](#scope-and-canary) ·
[Layout and Body](#layout-and-body) · [Names, Stages and Images](#names-stages-and-images) ·
[Rules, Context and Host](#rules-context-and-host) · [Versioning](#versioning) ·
[Wrong and Right](#wrong-and-right) · [What Agents Get Wrong Here](#what-agents-get-wrong-here)

## Dates and Versions

Measured on a live GitLab CE 19.6.3 with Runner 19.6.2 (docker executor, Linux amd64) [GL-F48]. gitlab.com 19.7 was not measured. Every block below was run on a planted file and its clean twin on 2026-12-11 under GNU tools, mawk and busybox (grep, xargs, awk, sed and sh). The layout, count and size commands ran on a planted repository with 103 components and a 260 KiB spec. Re-check a row when GitLab ships a minor release, or after 6 months. Dated facts live in [references/facts.md](references/facts.md).

| Fact | Value (as of 2026-12) | Rows |
|---|---|---|
| Component limits | 100 per project (since 18.5); `spec` section up to 256 KiB (since 19.7) [GL-F06] | 01 |
| `component.version` | `null` for a SHA or branch pin. `reference` returns the literal text after `@`, such as `~latest` | 08 |
| `default()` in a chain | GA 19.7, flag from 19.6 [GL-F03] | 08 |
| `CI_CATALOG_ROOT` | a gitlab.com-only release note ([issue 479287](https://gitlab.com/gitlab-org/gitlab/-/issues/479287)). Empty on CE 19.6.3: `the component path is not supported`. gitlab.com was not measured | 05 |
| Unsetting a key with `null` | undocumented: issue 440468 open and issue 439524 blocked as of 2026-11-12 | 07 |
| Partial versions and `~latest` | Catalog-published projects only. They never select a pre-release [GL-F08] | 09 |
| `LICENSE` file name | GitLab requires neither `LICENSE` nor `LICENSE.md`. The docs show `LICENSE.md` only as an example | 01 |

No ID is retired in this file. GL-COMP-01 to GL-COMP-12 are all shipped.

## Scope and Canary

Run every block from the root of the component project. `CHECKS=.claude/skills/gitlab-ci-quality-reference/checks` (the rule's Gate section pins it). `git ls-files` prints paths relative to the current directory. A file list that matches nothing prints nothing, which reads as a pass. Run these canaries first. Any output means the scope is empty; the templates canary is the expected output in a project that publishes no component.

```sh
sh "$CHECKS"/gl_files.sh templates | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no component templates listed (expected in a project that publishes none)" }'
sh "$CHECKS"/gl_files.sh pipeline | tr '\0' '\n' | awk 'END { if (NR == 0) print "canary: no pipeline files listed" }'
```

## Layout and Body

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-COMP-01 | Lay out each component as `templates/NAME.yml`. Use `templates/NAME/template.yml` only when sidecar files (a Dockerfile, test data) sit beside it. Keep `README.md` and a self-testing `.gitlab-ci.yml` at the root. Never use `spec:include` in a component. Stay within 100 components per project and 256 KiB per `spec` section (both as of 2026-12, [GL-F06]). SHOULD: also ship a root license file. | Only `template.yml` ships from a directory. A wrong layout, a `spec:include` or an oversized spec blocks publication. 4 of 5 audited components ship `LICENSE`, not `LICENSE.md`, so a MUST on the file name would break them. | See block GL-COMP-01: each of the six commands prints nothing. | MUST |
| GL-COMP-02 | A component body defines only jobs, hidden jobs and `include:` of its own project's files. It has no top-level `default`, `stages`, `workflow`, `variables`, `image`, `services`, `cache`, `before_script` or `after_script`. One exception: an aggregate "full pipeline" component that builds `stages:` from inputs and names the exception in its README. | These keywords hit every job in the consumer pipeline. Measured with two components: the last `default:` set the image for all jobs and injected its `before_script` into the consumer's own job. | See block GL-COMP-02: prints nothing, apart from the documented aggregate. | MUST |
| GL-COMP-12 | Never assign a predefined `CI_*` variable in a component's `variables:` (`CI_REGISTRY`, `CI_REGISTRY_IMAGE`, `CI_DEBUG_TRACE`, `CI_REGISTRY_PROJECT_PATH`), at the top or in a job. A component that needs another registry takes it through an input and reads it under its own name. | Same hazard as GL-COMP-02: a component's top-level `variables:` reaches every consumer job, and an assignment to a name GitLab also sets can change the registry, the image path or the trace level of the consumer's own jobs. Observed in one public component library (2026-12-11): a common template and the project's root pipeline assign `CI_REGISTRY` and `CI_REGISTRY_IMAGE`. Whether the assignment wins over the predefined value was not measured, so this is SHOULD and rests on one repository. | See block GL-COMP-12: prints nothing. GL-COMP-02 lists the top-level `variables:` line, this one the names under it. | SHOULD |

```sh
# GL-COMP-01: README.md and .gitlab-ci.yml at the root (prints a line when one is missing). Component projects only: it prints nothing when the repository has no root templates/ file
git ls-files --cached --others --exclude-standard -- ':(glob)templates/*.yml' ':(glob)templates/*/template.yml' | awk 'END { if (NR == 0) exit 1 }' && git ls-files --cached --others --exclude-standard -- ':(glob)README.md' ':(glob).gitlab-ci.yml' | awk 'END { if (NR != 2) print "root: README.md or .gitlab-ci.yml missing" }'
# GL-COMP-01, SHOULD part: a root license file (LICENSE, LICENCE, COPYING or UNLICENSE; prints a line when none exists). Component projects only, like the line above
git ls-files --cached --others --exclude-standard -- ':(glob)templates/*.yml' ':(glob)templates/*/template.yml' | awk 'END { if (NR == 0) exit 1 }' && git ls-files --cached --others --exclude-standard -- ':(glob)LICEN[CS]E*' ':(glob)COPYING*' ':(glob)UNLICENSE*' | awk 'END { if (NR == 0) print "root: no license file" }'
# GL-COMP-01: a templates/ directory without template.yml (prints a line per directory)
git ls-files --cached --others --exclude-standard -- ':(glob)templates/**' | awk -F/ 'NF >= 3 { d[$2] = 1 } NF == 3 && $3 == "template.yml" { t[$2] = 1 } END { for (k in d) if (!(k in t)) print "templates/" k ": no template.yml" }'
# GL-COMP-01: more than 100 components (prints a line)
sh "$CHECKS"/gl_files.sh templates | tr '\0' '\n' | awk 'END { if (NR > 100) print NR " components, limit 100" }'
# GL-COMP-01: spec:include in a component header (the header ends at the first ---)
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r awk 'FNR == 1 { h = 1 } /^---[[:space:]]*$/ { h = 0 } h && /^  include:/ { print FILENAME ": spec:include" }'
# GL-COMP-01: a spec section of 262144 bytes or more (one line per file)
sh "$CHECKS"/gl_files.sh templates | LC_ALL=C xargs -0 -r awk 'FNR == 1 { n = 0; h = 1 } h && /^---[[:space:]]*$/ { h = 0 } h { n += length($0) + 1; if (n >= 262144 && !p[FILENAME]++) print FILENAME ": spec 262144 bytes or more" }'
# GL-COMP-12: a predefined CI_ name assigned under variables: (prints nothing)
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e '^[[:space:]]+CI_[A-Z0-9_]+:[[:space:]]' --
# GL-COMP-02: forbidden top-level keywords
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e '^(default|image|services|cache|before_script|after_script|variables|stages|workflow):' --
```

## Names, Stages and Images

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-COMP-03 | Make every name the component adds to the shared namespace collision-safe. Each emitted job key comes from an input (`"$[[ inputs.job_name ]]":`), and its default names the component specifically. Never use a generic literal key (`test`, `build`, `lint`, `pip`, `npm`) or a hidden job with no component prefix; prefix each hidden job `.COMPONENT:PURPOSE`. A literal key that carries the component's own name (`pipeintel:`, `nix-ci:build:`) cannot collide in practice and is a SHOULD. | Same-named jobs and hidden jobs merge silently. Hashes merge and arrays are replaced, so a `script` disappears with no warning. Measured: two `.setup` hidden jobs gave both components the second one's `before_script`. Distinct `job_name` inputs with identical defaults still collided. | See block GL-COMP-03: the first and third commands print nothing. The second lists the prefixed literal keys: read each, a name that holds the component's own name is the SHOULD finding and a generic one is the MUST finding. Then run the merge preview with two includes (GL-CAT-02). | MUST for a generic or unprefixed name; SHOULD for a component-specific literal key |
| GL-COMP-04 | Set `stage: $[[ inputs.stage ]]` on every emitted job. | A hard-coded stage forces every consumer to declare that stage or override it. 36 of 82 audited template files do not do this. | See block GL-COMP-04: lists no file that emits a job. | SHOULD |
| GL-COMP-06 | Build `image:` from inputs (`PREFIX/NAME:$[[ inputs.image_tag ]]`) with a concrete default tag: a full version, never `latest`, a floating major (`:1`) or a branch name (`:main`). Offer an optional digest input with default `''`. | A component's image runs in every consumer. The audit found 19 `:latest` references and 0 digest defaults, and the docs' own Go example defaults `golang_version: latest`. | See block GL-COMP-06: prints nothing. | SHOULD |

```sh
# GL-COMP-03: generic literal job keys, one word with no prefix (-H keeps the file name when the repository has one template). Prints nothing
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e '^[A-Za-z0-9_]+:[[:space:]]*(#.*)?$' -- | grep -v -E -e ':[0-9]+:(spec|include|variables|default|workflow|stages|image|services|cache|before_script|after_script):'
# GL-COMP-03: prefixed literal job keys such as docker:build: or nix-ci:build:. Read each: one that holds the component's own name is the SHOULD finding, a generic one is MUST
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e '^[A-Za-z0-9_]+[:-][A-Za-z0-9_:-]*:[[:space:]]*(#.*)?$' --
# GL-COMP-03: hidden jobs without a component prefix. Prints nothing
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e '^\.[A-Za-z0-9_-]+:[[:space:]]*(#.*)?$' --
# GL-COMP-04: template files with no stage input. Read: a file that emits no job needs none
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -L -E -e 'stage: *["'"'"']?\$\[\[ *inputs\.[a-z_-]*stage' --
# GL-COMP-06: a latest tag or a latest default, a floating major or a branch tag in an image default, digest-pinned references excepted. Prints nothing
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e ':latest([^A-Za-z0-9_.-]|$)' -e 'default: *[^[:alnum:]]?latest([^A-Za-z0-9_.-]|$)' -e 'default:[[:space:]]*["'"'"']?[A-Za-z0-9._/-]+/[A-Za-z0-9._/-]+:([0-9]+|main|master|stable)["'"'"']?[[:space:]]*$' -- | grep -v -F -e '@sha256:'
```

## Rules, Context and Host

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-COMP-05 | Never write a literal instance host in templates, README snippets or consumer `component:` lines. Use `$CI_SERVER_FQDN` for components and `$CI_API_V4_URL` for API calls. Accept an optional token input (GL-INPUT-09) for private APIs. In `templates/` and a root `.gitlab-ci.yml` this is MUST; a README snippet that shows the host the project lives on is SHOULD (a project that lives on gitlab.com only writes `gitlab.com/...`). A literal `gitlab.com/api/...` URL is allowed only for a download from a third-party project that exists on that one host, with a pinned version and a checksum (GL-SEC-22); read each hit. Never write `$CI_CATALOG_ROOT` in a `component:` line. | Components resolve only on the instance that runs the pipeline, so a literal `gitlab.com` breaks every mirror and self-managed consumer. The audit found 24 literal-host README lines. `component: $CI_CATALOG_ROOT/root/catalog-demo/lint@1.1.0` failed CI Lint on CE 19.6.3 with `the component path is not supported`. | See block GL-COMP-05: both commands print nothing, and only in a component project: they print nothing without a root `templates/` file, because a consumer's own `include: component:` line is correct. A hit in `README.md` is the SHOULD finding. | MUST for templates and the root pipeline; SHOULD for README text |
| GL-COMP-07 | Expose `rules` as an `array` input with `default: [{when: on_success}]` (flow or block list). An aggregate component may default a `*_rules` input to a real rules list instead. Never leave a rules input without a default, with `[]`, or with `null`. Never write `keyword: null` to unset a key. | The development guide prescribes this shape. Unsetting with `null` is undocumented (issue 440468 open, 439524 blocked as of 2026-11-12). The offline tools reject the form: gitlab-ci-local 4.78.0 fails `before_script: null`, `after_script: null` and `services: null` with a type error, and check-jsonschema reports `None is not of type 'array'` (measured 2026-12-11); `local_gate.sh` names that as a known misfire, never as three findings. A `default: null` under `spec:inputs` is GL-INPUT-11, not this row. | See block GL-COMP-07: no line carries `RULESDEFAULT`, and the grep prints nothing. | SHOULD |
| GL-COMP-08 | Never key an image tag or resource name on `$[[ component.version ]]` alone. Chain `\| default(component.sha)` after it (GitLab 19.7 and later [GL-F03]), or use `component.sha` directly. Declare every field you use in `spec:component`. Do not hand-maintain a `version` input that mirrors the include ref. | `component.version` is `null` for SHA and branch pins, which is the pin GL-CAT-10 requires. `reference` returns the literal text after `@`, such as `~latest`. One audited component's `version` input "has to be the same as the include entry" and drifts by hand. | See block GL-COMP-08: the first command prints nothing. Review each `inputs.version` hit against `spec:component`. | MUST |
| GL-COMP-11 | Declare every value a component's rules or script read as a `spec:inputs` entry. When a component reads a consumer variable instead (`$DEV_BRANCH`, `$SKIP_SECURITY`), list each such variable in the README with its effect when unset, and fail a `.pre` job when a required one is empty. | The server rejects an undeclared input, not an undeclared variable. A `rules:if` on an unset variable is silently false, so the job vanishes with a green pipeline. Observed (2026-12-11): twelve templates of one project read `$DEV_BRANCH`, `$STAGE_BRANCH`, `$PROD_BRANCH`, `$RELEASE_BRANCH`, `$SKIP_SECURITY` and `$DISABLE_JOBS` that no header declares, and two more projects read consumer variables in `rules:` and release jobs. | See block GL-COMP-11: lists each `rules:if` and `when:` line that reads a variable other than a `CI_` predefined one. Read each: it is declared as an input, or documented. | SHOULD |

```sh
# GL-COMP-05: a literal host in a component: line or an API URL (prints nothing). Then CI_CATALOG_ROOT (prints nothing). Component projects only: the first line prints nothing without a root templates/ file
git ls-files --cached --others --exclude-standard -- ':(glob)templates/*.yml' ':(glob)templates/*/template.yml' | awk 'END { if (NR == 0) exit 1 }' && git ls-files -z --cached --others --exclude-standard -- ':(glob)**/templates/*.yml' ':(glob)**/templates/*/template.yml' ':(glob)**/.gitlab-ci.yml' ':(glob).gitlab/ci/**/*.yml' ':(glob)**/README.md' | xargs -0 -r grep -n -H -E -e 'component:[[:space:]]+[^$[:space:]][^[:space:]/]*\.[a-z]{2,}/' -e 'https?://[a-z0-9.-]+/api/v4' --
git ls-files -z --cached --others --exclude-standard -- ':(glob)**/templates/*.yml' ':(glob)**/templates/*/template.yml' ':(glob)**/.gitlab-ci.yml' ':(glob).gitlab/ci/**/*.yml' ':(glob)**/README.md' | xargs -0 -r grep -n -H -F -e 'CI_CATALOG_ROOT' --
# GL-COMP-11: variables read in rules (not CI_ predefined ones); each is an input or documented in the README
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e '(if|when):[^#]*[$][{]?([A-BD-Z][A-Z0-9_]*|C([^I]|I[^_])[A-Z0-9_]*)' --
# GL-COMP-07: RULESDEFAULT is an input used at rules: with no default, an empty default or a null default. Only a RULESDEFAULT line is the finding: the spec run also prints NODESC and VARDEFAULT lines, which the grep drops
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r python3 -I "$CHECKS"/gl_lint.py spec | grep -E -e 'RULESDEFAULT|PARSE|did not run'
# GL-COMP-07: a key set to null to unset it, in any listed file (prints nothing). Gitlab-ci-local and check-jsonschema reject the form with a type error (Gate steps 2, 3, 7b: services, artifacts, before_script, after_script): name it as this one finding, not as three failures
sh "$CHECKS"/gl_files.sh all | xargs -0 -r grep -n -H -E -e '^[[:space:]]+[A-Za-z_]+:[[:space:]]*(null|~)[[:space:]]*(#.*)?$' --
# GL-COMP-08: component.version without a SHA fallback (an echo log line may show the version). Prints nothing
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e 'component\.version' -- | grep -v -F -e 'default(component.sha)' | grep -v -E -e '^[^:]+:[0-9]+:[[:space:]]+- echo '
# GL-COMP-08: hand-kept version inputs. Read each hit against spec:component
sh "$CHECKS"/gl_files.sh templates | xargs -0 -r grep -n -H -E -e 'inputs\.version([^A-Za-z0-9_-]|$)' --
```

## Versioning

| ID | Rule | Rationale | Verification | Severity |
|---|---|---|---|---|
| GL-COMP-09 | Bump MAJOR for any of these: a new input without a default; a removed or renamed input; a tighter `type`, `options` or `regex`; a renamed default job name, hidden job or default stage; a new consumer-overridable node (`before_script`, `after_script`, `variables`, `cache`, `image`); a requirement for a newer runner, a newer GitLab or a higher tier. Bump MINOR for a new defaulted input or a new component. Bump PATCH for a fix that leaves the public surface unchanged. | Consumers on `1` or `1.2` receive MINOR and PATCH releases automatically, and every component in a project shares one version. The rows for a changed default value and a new emitted job are inference: apply them as judgement. | Reading heuristic: `git diff "$LAST"..HEAD -- templates/`, where `LAST` is the previous release tag. Read every header hunk and every column-0 key hunk against the list. | MUST |
| GL-COMP-10 | Put components with different release cadence, runner or tier needs in separate projects. Split one file into several components when a consumer could want one job without the others. | One project means one version, so a breaking change in one component bumps them all. | Reading heuristic: `git log --format=%s -- "$A" "$B"`, where `A` and `B` are two template paths, shows divergent change drivers. | CONSIDER |

## Wrong and Right

```yaml
# GL-COMP-02: no global keyword in a component body
stages: [build]            # wrong: hits every job in the consumer pipeline
'$[[ inputs.job_name ]]':  # right: jobs and hidden jobs only
  stage: $[[ inputs.stage ]]
```

```yaml
# GL-COMP-03: a name an input controls, with a component-specific default
spec:
  inputs:
    job_prefix:
      default: acme-lint
---
build:                                  # wrong: collides with any other component's build
  script: [make]
'$[[ inputs.job_prefix ]]-build':       # right
  script: [make]
```

```yaml
# GL-COMP-05: the instance host comes from the instance
- component: gitlab.example.com/acme/lint/check@1.4.2            # wrong: breaks every mirror
- component: $CI_SERVER_FQDN/acme/lint/check@1.4.2               # right (pin per GL-CAT-10)
```

```yaml
# GL-COMP-06: a concrete default tag, never latest
  image: alpine:latest                                  # wrong
  image: alpine:$[[ inputs.image_tag ]]                 # right, with image_tag defaulting to a concrete tag such as 3.21
```

## What Agents Get Wrong Here

1. **App-pipeline habits inside a component.** A top-level `default:`, `stages:` or `variables:`, jobs named `test` or `build`, a fixed `stage: test`, `.setup` hidden jobs, configuration through variables. Training data is application `.gitlab-ci.yml` files, where globals are normal, so the merge is invisible to the author. Checks: the GL-COMP-02, 03 and 04 blocks, plus the two-include merge preview in GL-CAT-02.
2. **Copying the docs or README example literally.** A literal `gitlab.com/...` host, `golang_version: latest`, and `component: $CI_CATALOG_ROOT/...` copied from a gitlab.com release note. The docs and official READMEs carry these, so the model reproduces trusted text. Checks: the GL-COMP-05 and GL-COMP-06 blocks, including the `CI_CATALOG_ROOT` grep.
3. **A wrong evaluation-time model for component context.** `image: x:$[[ component.version ]]` with no SHA fallback, and a hand-synced `version` input. Check: the GL-COMP-08 block.
4. **Completing the task literally.** Shipping a new required input as a PATCH, and renaming a default job name in a MINOR. Check: the GL-COMP-09 header diff.
5. **Unsetting a key with `null`.** The agent writes `rules: null` or `default: null`, which is undocumented and not stable. Check: the GL-COMP-07 grep.
