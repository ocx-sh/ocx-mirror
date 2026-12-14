# Component contract

What a component project promises its consumers and how to prove it: the README checklist, the
generator that keeps the input table honest, the publication prerequisites, and the breaking-change
table that picks the version. Read it in steps 6 and 7 of `gitlab-component-author`. The rows are
in the `gitlab-ci-quality-reference` skill. GL-COMP-09 owns the MAJOR list and this file cites it.

Contents: [README checklist](#readme-checklist) · [Input table generator](#input-table-generator) ·
[Publication prerequisites](#publication-prerequisites) · [Breaking-change table](#breaking-change-table) ·
[Release order](#release-order) · [Dates](#dates)

## README checklist

Every item is a yes or no. A `no` is a defect of the README, not of the component.

| Check | Row |
|---|---|
| The root holds a `README.md` at the commit that is tagged | GL-COMP-01 |
| Each component has a usage block that starts `component: $CI_SERVER_FQDN/...` and pins an exact version or SHA | GL-COMP-05, GL-CAT-10, GL-CAT-11 |
| No literal instance host, no `@~latest`, no partial version in any snippet | GL-COMP-05, GL-CAT-11 |
| Each component has one generated input table between `<!-- inputs:NAME -->` and `<!-- /inputs -->` | GL-CAT-09 |
| The README names the `rules` default, and the guard a credential job carries | GL-COMP-07, GL-SEC-05 |
| It states the minimum GitLab version, runner and tier, or says `none` | GL-COMP-09 |
| It states that the consumer adds the `workflow:rules` block when the component offers MR behaviour | GL-FLOW-04 |
| A `run:` path, if any, sits behind an opt-in input and the README says "Experiment" and the Runner 18.9 floor | GL-FUNC-15 |
| It states the tag form, with or without `v`, once | GL-CAT-06 |
| A license file sits at the root | GL-COMP-01 |

## Input table generator

`templates/gen-readme-inputs.py` in this skill is the generator. Copy it to
`.gitlab/scripts/gen-readme-inputs.py` and run it with `python3`. It rewrites the block between the
markers from the first YAML document of `templates/NAME.yml` or `templates/NAME/template.yml` (the
`spec`), and `--check` exits 1 without writing when the README would change. It needs PyYAML.

An edit to one `description:` makes `--check` fail. Run it without `--check` after every spec
change, and commit the result with the spec.

## Publication prerequisites

Dated facts as of 2026-12-11, read from the GitLab documentation source.

| Prerequisite | Note |
|---|---|
| Maintainer or Owner role | to publish and to set the project as a catalog project |
| The project is a catalog project | an Owner action in the project settings, not a file in the repository |
| A non-empty project description | the docs list it as a prerequisite |
| `README.md` at the root of the tagged commit | missing at the tag SHA means no publication |
| At least one component under `templates/` at that SHA | the layout is GL-COMP-01 |
| A `release:` keyword job creates the release | the docs require the keyword and not the Releases API (GL-CAT-04); one project's API-made releases were listed (2026-12-11), so this is the documented path, not a measured gate |

Settings are the owner's. List each unmet prerequisite in the hand-off. Never try to change a
project setting.

## Breaking-change table

All components in a project share one version, so one breaking change forces a MAJOR for the whole
project (GL-COMP-10 says when to split). Rows marked inference are not stated by the platform docs.

| Change | Bump | Row or note |
|---|---|---|
| New input with no `default` | MAJOR | GL-COMP-09 |
| Remove or rename an input | MAJOR | GL-COMP-09 |
| Tighter `type`, `options` or `regex` | MAJOR | GL-COMP-09 |
| Rename the default `job_name`, a hidden job or the default `stage` | MAJOR | GL-COMP-09 |
| New overridable node in a job (`before_script`, `after_script`, `variables`, `cache`, `image`) | MAJOR | GL-COMP-09 |
| Newer runner, newer GitLab or higher tier required | MAJOR | GL-COMP-09 |
| New input with a `default` | MINOR | |
| Looser validation or a new `options` value | MINOR | |
| New component in the project | MINOR | |
| Change an input default so behaviour changes (image tag, rules, stage) | MAJOR | inference |
| Add a job emitted at default inputs that can collide or lengthen the pipeline | MAJOR | inference |
| A fix, a patch bump of the default image tag, documentation | PATCH | |

Consumers on `@1` or `@1.2` receive every MINOR and PATCH automatically, and no partial-version
consumer receives a pre-release. A `1.0.1-rc.1` tag is how early adopters test.

To list what changed since the last tag, read the header and the column-0 keys of each template:

```sh
git diff "$(git describe --tags --abbrev=0)"..HEAD -- templates/
```

Read every header hunk and every column-0 key hunk against the table (GL-COMP-09).

## Release order

1. Every self-test job is green at the commit.
2. The owner approves that exact SHA (GL-CAT-08).
3. The tag matches the SemVer gate, and the ancestry job passes (GL-CAT-06, GL-FLOW-50).
4. The release job publishes, and the version appears in the Catalog.
5. A tag the gate rejected is deleted only after the owner approves the deletion, and its number is
   never reused for different code (GL-CAT-17).
6. A release job that fails after the release exists cannot be re-run into an update: the release
   keyword fails on an existing release. Delete the release (not the tag) in the UI, then re-run.

## Dates

Read 2026-12-11. [GL-F12] glab image, [GL-F13] glab floor for `release:`, [GL-F09] Catalog tag
acceptance, [GL-F11] `release-cli` deprecation, [GL-F10] tag mutability.
