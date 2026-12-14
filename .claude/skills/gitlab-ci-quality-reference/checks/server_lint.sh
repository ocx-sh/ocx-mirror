#!/bin/sh
# server_lint.sh: the GitLab CI Lint server layer. GL-GATE-05, -09, -13, -15, -16, -17.
# Two GET calls (static at the commit, dry run at the branch), each with include_merged_yaml=true, and an
# optional third call (dry run at a tag) for GL-GATE-15. Fails on valid:false, on any HTTP error and on a
# literal $[[ in merged_yaml. Unquoted variables values in merged_yaml print WARN and never fail (GL-GATE-17 is SHOULD).
# Observed 2026-12-11 on GitLab CE 19.6.3: a valid ref exits 0, a misspelt job key exits 1 on both legs, a
# workflow:rules drop and a needs on a rule-removed job exit 1 on the dry leg only, no token exits 3.
#
# env  GL_LINT_TOKEN  project access token, role Developer, scope read_api (never CI_JOB_TOKEN: the endpoint ignores it)
#      GL_API         API root, default $CI_API_V4_URL
#      GL_PROJECT_ID  default $CI_PROJECT_ID
#      GL_REF         branch under test for the dry run, default $CI_COMMIT_REF_NAME
#      GL_SHA         commit under test for the static call, default $CI_COMMIT_SHA
#      GL_TAG_REF     optional: a tag for a second dry run, needed when any rules read $CI_COMMIT_TAG
# usage: server_lint.sh | server_lint.sh --self-test
# Exit 0 valid, 1 invalid or an HTTP error, 2 usage error or a missing tool, 3 skipped for want of a token.

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2

# static_checks JSON: reads a lint response; prints FAIL lines for a literal $[[ and WARN lines for coerced values.
# Returns 1 on FAIL, 2 when a tool is missing.
static_checks() {
  merged=$(jq -r '.merged_yaml // empty' "$1") || return 2
  [ -n "$merged" ] || { echo "FAIL no merged_yaml in the response (GL-GATE-16)"; return 1; }
  status=0
  if printf '%s\n' "$merged" | grep -F -e '$[[' -- >/dev/null; then
    echo 'FAIL merged_yaml holds a literal $[[ (GL-GATE-16)'
    status=1
  fi
  warn=$(python3 -I "$here/gl_lint.py" vars --merged "$1") || [ $? -eq 1 ] || return 2
  [ -z "$warn" ] || printf '%s\n' "$warn" | sed 's/^[^:]*: /WARN (GL-GATE-17) /'
  return $status
}

# lint_get MODE VALUE...: one GET with the token header; prints the body, returns curl's status.
lint_get() {
  mode=$1
  shift
  if [ "$mode" = static ]; then
    set -- --data-urlencode "content_ref=$1"
  else
    set -- --data-urlencode "dry_run=true" --data-urlencode "dry_run_ref=$1" --data-urlencode "include_jobs=true"
  fi
  curl -sS --fail-with-body -G -H "PRIVATE-TOKEN: $GL_LINT_TOKEN" --data-urlencode "include_merged_yaml=true" "$@" "$GL_API/projects/$GL_PROJECT_ID/ci/lint"
}

self_test() {
  fx=$here/fixtures/server_lint
  fail() { echo "server_lint self-test failed: $1"; exit 1; }
  command -v jq >/dev/null 2>&1 || { echo "did not run: jq absent"; exit 2; }
  command -v python3 >/dev/null 2>&1 || { echo "did not run: python3 absent"; exit 2; }
  out=$(GL_LINT_TOKEN='' sh "$0") && fail "no token must not exit 0"
  rc=$(GL_LINT_TOKEN='' sh "$0" >/dev/null; echo $?)
  [ "$rc" -eq 3 ] || fail "no token must exit 3, got $rc"
  case $out in *"SKIP gitlab-ci-lint: no GL_LINT_TOKEN"*) ;; *) fail "no SKIP line: $out" ;; esac
  case $out in *"NOT RUN (needs a GitLab token):"*) ;; *) fail "no NOT RUN line: $out" ;; esac
  out=$(static_checks "$fx/static-bad.json") && fail "static-bad.json must FAIL"
  case $out in *'FAIL merged_yaml holds a literal $[['*) ;; *) fail "static-bad FAIL line: $out" ;; esac
  case $out in *"WARN (GL-GATE-17)"*"MODE: 493"*) ;; *) fail "static-bad WARN line: $out" ;; esac
  out=$(static_checks "$fx/static-good.json") || fail "static-good.json must pass: $out"
  [ -z "$out" ] || fail "static-good.json must be silent: $out"
  echo "server_lint self-test ok"
}

if [ "${1:-}" = "--self-test" ]; then
  self_test
  exit $?
fi
case ${1:-} in -h | --help) sed -n '2,17p' "$0"; exit 0 ;; esac

if [ -z "${GL_LINT_TOKEN:-}" ]; then
  echo "SKIP gitlab-ci-lint: no GL_LINT_TOKEN"
  echo "NOT RUN (needs a GitLab token): only with rules, trigger with script, an undeclared consumer input, run: with job-level script, a non-duration expire_in, needs on a rule-removed job (dry run)"
  exit 3
fi
GL_API=${GL_API:-${CI_API_V4_URL:-}}
GL_PROJECT_ID=${GL_PROJECT_ID:-${CI_PROJECT_ID:-}}
GL_REF=${GL_REF:-${CI_COMMIT_REF_NAME:-}}
GL_SHA=${GL_SHA:-${CI_COMMIT_SHA:-}}
GL_TAG_REF=${GL_TAG_REF:-}
for v in GL_API GL_PROJECT_ID GL_REF GL_SHA; do
  eval "val=\$$v"
  [ -n "$val" ] || { echo "did not run: $v is empty"; exit 2; }
done
for tool in curl jq python3; do
  command -v "$tool" >/dev/null 2>&1 || { echo "did not run: $tool absent"; exit 2; }
done

rc=0
tmp=$(mktemp) || exit 2
trap 'rm -f "$tmp"' EXIT
for leg in static dry tag; do
  case $leg in
    static) mode=static; ref=$GL_SHA; label=static ;;
    dry) mode=dry; ref=$GL_REF; label="dry run at $GL_REF" ;;
    tag)
      [ -n "$GL_TAG_REF" ] || continue
      mode=dry; ref=$GL_TAG_REF; label="dry run at $GL_TAG_REF"
      ;;
  esac
  if ! lint_get "$mode" "$ref" > "$tmp"; then
    echo "ERROR ($label): $(cat "$tmp")"
    rc=1
    continue
  fi
  if ! jq -e '.valid' "$tmp" >/dev/null; then
    echo "INVALID ($label):"
    jq -r '.errors[]' "$tmp"
    rc=1
    continue
  fi
  if [ "$mode" = static ]; then
    static_checks "$tmp"
    s=$?
    [ "$s" -eq 0 ] || { [ "$s" -eq 1 ] && rc=1 || exit 2; }
  fi
done
[ "$rc" -ne 0 ] || echo "OK gitlab-ci-lint: static call and dry run valid"
exit $rc
