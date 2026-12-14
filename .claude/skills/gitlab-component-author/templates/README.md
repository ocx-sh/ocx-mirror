# EXAMPLE components

One sentence that says what the components do for a pipeline. The project description in the
project settings is not empty: the Catalog needs it.

## Requirements

- GitLab EXAMPLE_VERSION or later. State the floor, because a floor that rises is a MAJOR change.
- Runner and tier requirements, or the words `none`.
<!-- Experiment slot: delete this comment. When a `run:` path exists, add this bullet to Requirements: "The `run:` path is an
Experiment feature, subject to breaking changes, and needs Runner 18.9 or newer (as of 2026-12). It is off by default", and name the input that turns it on. -->

## example

Prints a greeting. Pin a SHA or an exact version, never `~latest` or a partial version.

```yaml
include:
  - component: $CI_SERVER_FQDN/EXAMPLE-group/EXAMPLE-project/example@1.0.0
    inputs:
      greeting: hi
```

The job runs on every pipeline that includes it. To change that, set `rules`. The default is
`[{when: on_success}]`.

<!-- inputs:example -->
| Input | Type | Default | Description |
|---|---|---|---|
| `stage` | `string` | `test` | Pipeline stage the job joins. |
| `job_name` | `string` | `example-check` | Name of the generated job. Job names share one namespace with the consumer pipeline. |
| `image` | `string` | `alpine:3.22` | Container image that runs the job. Pin a tag, never latest. |
| `greeting` | `string` | `hello` | Word the job prints. Letters, digits, spaces, dot, underscore and hyphen only. |
| `rules` | `array` | `[{"when": "on_success"}]` | Job rules, as a YAML list of rules. Default: run on success. |
<!-- /inputs -->

## Versioning

Tags are SemVer without a `v` prefix. A new input without a default, a renamed input or job, a
tighter `regex` or `options`, a new top-level node, or a higher GitLab, runner or tier floor is a
MAJOR release. A new input with a default or a new component is MINOR. A fix is PATCH. Every
component in the project shares one version.

## License

State the license and keep a `LICENSE` or `LICENSE.md` file at the root.
