#!/bin/sh
# local_gate.sh: Gate steps 3 and 4 (GL-GATE-01, -04, -06): gitlab-ci-local, with its known misfires named.
# usage: sh local_gate.sh preview | chain | merged      (run from the repository root)
#   preview  gitlab-ci-local --preview
#   chain    timeout -s KILL 30 gitlab-ci-local --validate-dependency-chain </dev/null
#   merged   gitlab-ci-local --preview, then gljobs.awk over the merged result (Gate step 7: it sees the retry, deploy and
#            trigger keys that arrive through extends, !reference and includes). Findings print as merged-preview.yml:LINE: JOB: finding
# usage: sh local_gate.sh --self-test
# Exit 0 clean, after one `ok gitlab-ci-local MODE` line (a silent success cannot be told from a skipped run). Exit 3 after `SKIP gitlab-ci-local: ...` when a pipeline file holds a job-level run: key (GL-GATE-06).
# Exit 1 with the tool output on a failure. Exit 2 after `did not run: ...` when the tool is absent, when a remote
# include or component could not be fetched (offline, or a ref that gitlab-ci-local cannot clone, GL-CAT-01), or when
# the tool rejects a valid file in a known way: a `parallel:matrix` job addressed by its expanded name `job: [value]`,
# or a job whose `variables:` is empty because rules:variables supplies the values, a valid `tags: []` from an included
# component (the tool's schema wants one item), a `key: null` unset of an inherited key, or an input `default: null` on a
# `type: number` input. Prove those with the CI Lint dry run (GL-GATE-09).
# With no .gitlab-ci.yml at the root it runs the first `.gitlab-ci.yml` that gl_files.sh lists, through --file.
# A fetch that the include host rate-limits (HTTP 429) is named as such: steps 3, 4 and merged each refetch every
# remote include, so run them 30 seconds apart, or rerun once after 60 seconds. The tool needs the network for remote includes. It leaves a .gitlab-ci-local/ directory;
# this script removes it when it did not exist before the run.

mode=${1:-}
here=$(cd "$(dirname "$0")" && pwd) || exit 2

classify() { # $1 output file; prints a reason and returns 0 for a known misfire
  if grep -q -E -e 'status code 429' -- "$1"; then
    echo "the include host rate-limited the fetch (HTTP 429): wait 60 seconds and rerun this step once; steps 3, 4 and merged each refetch every remote include, so space them 30 seconds apart"
  elif grep -q -E -e 'Component include could not be fetched|Could not resolve host|unable to access|Remote branch .* not found|could not be fetched' -- "$1"; then
    echo "include or component not fetched (offline, or a ref gitlab-ci-local cannot clone: a self-test at a short SHA, GL-CAT-01)"
  elif grep -q -E -e "'variables' property type must be object" -- "$1"; then
    echo "empty variables: with values from rules:variables (a known gitlab-ci-local misfire, GL-GATE-04)"
  elif grep -q -E -e "property 'tags' must not have fewer than 1 items" -- "$1"; then
    echo "the tool's schema rejects tags: [] from an included component, which GitLab accepts (a known gitlab-ci-local misfire, GL-GATE-04); the component pin is where it is fixed (GL-CAT-14)"
  elif grep -q -E -e "property type must be (string|array|object)" -- "$1" && sh "$here/gl_files.sh" all | xargs -0 -r grep -q -E -e '^[[:space:]]+[A-Za-z_]+:[[:space:]]*(null|~)[[:space:]]*(#.*)?$' --; then
    echo "the tool's schema rejects a key: null unset of an inherited key (before_script, after_script, services), which GitLab documents (a known gitlab-ci-local misfire, GL-GATE-04, GL-COMP-07)"
  elif grep -q -E -e 'input: provided value is not a number' -- "$1"; then
    echo "an input with type: number and default: null (UNVERIFIED on the server: prove it with the CI Lint dry run, GL-GATE-09)"
  elif grep -q -E -e '(could not|cannot) be found' -- "$1" && grep -q -E -e '\[[^][]*: \[' -- "$1"; then
    echo "a parallel:matrix job addressed as job: [value] (a known gitlab-ci-local misfire, GL-GATE-04)"
  else
    return 1
  fi
}

gcl() { gitlab-ci-local ${file:+--file "$file"} "$@"; }

run() {
  case $mode in preview | chain | merged) ;; *) echo "local_gate: usage: local_gate.sh preview|chain|merged" >&2; return 2 ;; esac
  if ! command -v gitlab-ci-local > /dev/null 2>&1; then
    echo "did not run: gitlab-ci-local is not installed"
    return 2
  fi
  if [ -n "$(sh "$here/gl_files.sh" pipeline | xargs -0 -r grep -l -E -e '^  run:' --)" ]; then
    echo "SKIP gitlab-ci-local: run: job (GL-GATE-06); the classic jobs of that file get no merged preview either, so name them under green does not cover: and read their retry, deploy and trigger keys by hand"
    return 3
  fi
  file=
  if [ ! -f .gitlab-ci.yml ]; then
    file=$(sh "$here/gl_files.sh" pipeline | tr '\0' '\n' | grep -E -e '(^|/)[.]gitlab-ci[.]ya?ml$' | head -n 1)
    if [ -z "$file" ]; then
      echo "did not run: no .gitlab-ci.yml at the root and none listed (a component project has no pipeline of its own to preview)"
      return 2
    fi
  fi
  out=$(mktemp) || return 2
  existed=0
  [ -e .gitlab-ci-local ] && existed=1
  if [ "$mode" = preview ]; then
    gcl --preview > "$out" 2>&1
  elif [ "$mode" = merged ]; then
    gcl --preview > "$out" 2> "$out.err"
  else
    timeout -s KILL 30 gitlab-ci-local ${file:+--file "$file"} --validate-dependency-chain < /dev/null > "$out" 2>&1
  fi
  rc=$?
  [ "$existed" = 0 ] && rm -rf .gitlab-ci-local
  if [ "$mode" = merged ]; then
    [ -s "$out.err" ] && [ "$rc" != 0 ] && cat "$out.err" >> "$out"
    rm -f "$out.err"
  fi
  if [ "$rc" = 0 ] && [ "$mode" = merged ]; then
    md=$(mktemp -d) || return 2
    cp "$out" "$md/merged-preview.yml"
    found=$(cd "$md" && awk -f "$here/gljobs.awk" merged-preview.yml)
    rm -rf "$md"
    rm -f "$out"
    if [ -n "$found" ]; then
      printf '%s\n' "$found"
      echo "read: a finding on a job that an included component or template supplies belongs to that pin (GL-CAT-10, GL-CAT-14), not to this project's file; the preview does not name the origin"
      return 1
    fi
    echo "ok gitlab-ci-local merged"
    return 0
  fi
  if [ "$rc" = 0 ]; then
    rm -f "$out"
    echo "ok gitlab-ci-local $mode"
    return 0
  fi
  if reason=$(classify "$out"); then
    echo "did not run: gitlab-ci-local $mode: $reason"
    rm -f "$out"
    return 2
  fi
  cat "$out"
  rm -f "$out"
  return 1
}

self_test() {
  tmp=$(mktemp -d) || exit 2
  trap 'rm -rf "$tmp"' EXIT
  mkdir "$tmp/bin"
  # a stand-in tool: prints $STUB_MSG and exits $STUB_RC
  printf '#!/bin/sh\n[ -n "$STUB_MSG" ] && echo "$STUB_MSG"\necho "$*" > "${STUB_ARGS:-/dev/null}"\nmkdir -p .gitlab-ci-local\nexit "${STUB_RC:-0}"\n' > "$tmp/bin/gitlab-ci-local"
  chmod +x "$tmp/bin/gitlab-ci-local"
  cd "$tmp" || exit 2
  git init -q . || { echo "did not run: git init failed"; exit 2; }
  printf 'job:\n  script: [x]\n' > .gitlab-ci.yml
  git add -A
  fail() { echo "local_gate self-test failed: $1"; exit 1; }
  check() { # name want_rc want_text; STUB_MSG and STUB_RC come from the caller
    got=$(PATH="$tmp/bin:$PATH" sh "$here/local_gate.sh" "$mode_t" 2>&1)
    rc=$?
    [ "$rc" = "$2" ] || fail "$1: exit $rc, want $2: $got"
    case $got in *"$3"*) ;; *) fail "$1: output lacks '$3': $got" ;; esac
  }
  mode_t=preview
  STUB_RC=0 STUB_MSG= check "clean" 0 "ok gitlab-ci-local preview"
  [ ! -e .gitlab-ci-local ] || fail "the run left .gitlab-ci-local behind"
  STUB_RC=1 STUB_MSG="Request failed with status code 429" check "rate limit" 2 "HTTP 429"
  export STUB_RC=1
  STUB_MSG="needs: [nothere] for sign3 could not be found" check "a real missing job" 1 "nothere"
  STUB_MSG="needs: [helper images: [alpine alpine-pwsh]] for x could not be found" check "matrix name" 2 "parallel:matrix"
  STUB_MSG="dependencies: [inkscape:windows: [exe]] for y cannot be found" check "matrix dependencies" 2 "parallel:matrix"
  STUB_MSG="'variables' property type must be object at b.variables" check "empty variables" 2 "empty variables"
  STUB_MSG="Component include could not be fetched: fatal: Remote branch 097f775c not found" check "short sha" 2 "GL-CAT-01"
  STUB_MSG="property 'tags' must not have fewer than 1 items at j.tags [#/definitions/tags/minItems]" check "tags: []" 2 "tags: []"
  STUB_MSG="'after_script' property type must be string at j.after_script" check "null misfire without a null key" 1 "after_script"
  printf 'j:\n  after_script: null\n  script: [x]\n' > .gitlab-ci.yml
  git add -A
  STUB_MSG="'after_script' property type must be string at j.after_script" check "key: null unset" 2 "key: null unset"
  STUB_MSG="This GitLab CI configuration is invalid: input: provided value is not a number." check "number input null" 2 "type: number"
  printf 'job:\n  script: [x]\n' > .gitlab-ci.yml
  git add -A
  mode_t=chain
  STUB_MSG="needs: [nothere] for sign3 could not be found" check "chain real failure" 1 "nothere"
  unset STUB_RC STUB_MSG
  mode_t=preview
  git rm -q -f --cached .gitlab-ci.yml
  mv .gitlab-ci.yml .gitlab-ci.yml.keep
  check "no pipeline file" 2 "did not run: no .gitlab-ci.yml at the root"
  mkdir .gitlab
  cp .gitlab-ci.yml.keep .gitlab/.gitlab-ci.yml
  git add -A
  STUB_ARGS="$tmp/args" check "config outside the root" 0 "ok gitlab-ci-local preview"
  grep -q -F -e '--file .gitlab/.gitlab-ci.yml --preview' "$tmp/args" || fail "a config outside the root must run through --file: $(cat "$tmp/args")"
  mv .gitlab-ci.yml.keep .gitlab-ci.yml
  rm -rf .gitlab
  git add -A
  mode_t=merged
  STUB_RC=0 STUB_MSG="$(printf 'job:\n  retry: 2\n  script:\n    - x')" check "merged finding" 1 "merged-preview.yml:2: job: bare retry"
  STUB_RC=0 STUB_MSG="$(printf 'job:\n  retry: 0\n  script:\n    - x')" check "merged clean" 0 "ok gitlab-ci-local merged"
  mode_t=preview
  printf 'job:\n  run:\n    - name: a\n' > .gitlab-ci.yml
  check "run: job" 3 "SKIP gitlab-ci-local: run: job"
  rm .gitlab-ci.yml
  printf 'job:\n  script: [x]\n' > .gitlab-ci.yml
  PATH="/usr/bin:/bin" sh "$here/local_gate.sh" preview 2>&1 | grep -q 'did not run: gitlab-ci-local is not installed' \
    || command -v gitlab-ci-local > /dev/null 2>&1 \
    || fail "a missing tool must print did not run"
  echo "local_gate self-test ok"
}

case $mode in
  --self-test) self_test ;;
  *) run ;;
esac
