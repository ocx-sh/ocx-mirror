#!/bin/sh
# docker_final_stage.sh: GHA-UNIT-15, the final stage of a Docker action's Dockerfile sets no USER and no WORKDIR. Observed 2026-12-11 on a final-stage USER and WORKDIR, quiet when both sit only in the builder stage.
# Usage: sh docker_final_stage.sh [ACTION.yml ...]   (no argument: every tracked action.yml and action.yaml outside checks/fixtures)
#        sh docker_final_stage.sh --self-test
# A final-stage USER root (or 0, root:root) is not a finding: GitHub's Dockerfile support page asks for root so the action can write GITHUB_WORKSPACE.
# Reads only the Dockerfile that runs.image names, and only the lines after its last FROM. A docker:// image is skipped.
# Prints FILE:LINE: USER in the final stage (MUST)  or  FILE:LINE: WORKDIR in the final stage (SHOULD).
# Exit: 0 clean, 1 findings, 2 usage or a Dockerfile it could not read ("did not run: ..."). POSIX sh and awk.
set -f
case ${1:-} in -h|--help) sed -n '2,8p' "$0"; exit 0;; esac
here=$(cd "$(dirname "$0")" && pwd)

# check_files ACTION...: prints findings, returns 0 clean, 1 findings, 2 did not run
check_files() {
  rc=0
  for f in "$@"; do
    grep -E -q "using:[[:space:]]*['\"]?docker" "$f" || continue
    img=$(awk '/^runs:/ { r = 1; next } /^[^[:space:]#]/ { r = 0 } r' "$f" \
      | sed -n -E "s/^[[:space:]]+image:[[:space:]]*['\"]?([^'\" #]+).*/\1/p" | head -n 1)
    case $img in '' | docker://*) continue ;; esac
    df=$(dirname "$f")/$img
    if [ ! -f "$df" ]; then
      echo "did not run: $f: no Dockerfile at $df"
      [ "$rc" -eq 1 ] || rc=2
      continue
    fi
    out=$(awk 'toupper($1) == "FROM" { s = ""; next }
      toupper($1) == "USER" && $2 !~ /^(root|0)(:(root|0))?$/ { s = s FILENAME ":" FNR ": USER in the final stage (MUST)\n" }
      toupper($1) == "WORKDIR" { s = s FILENAME ":" FNR ": WORKDIR in the final stage (SHOULD)\n" }
      END { printf "%s", s }' "$df")
    if [ -n "$out" ]; then
      printf '%s\n' "$out"
      rc=1
    fi
  done
  return $rc
}

if [ "${1:-}" = "--self-test" ]; then
  cd "$here/fixtures/docker_final_stage" || { echo "did not run: fixtures missing"; exit 2; }
  out=$(check_files bad/action.yml); rc=$?
  [ "$rc" -eq 1 ] || { echo "self-test FAIL: bad exits $rc, want 1"; exit 1; }
  [ "$out" = "$(cat bad.expected)" ] || { echo "self-test FAIL: bad output differs from bad.expected"; printf '%s\n' "$out"; exit 1; }
  out=$(check_files good/action.yml); rc=$?
  { [ "$rc" -eq 0 ] && [ -z "$out" ]; } || { echo "self-test FAIL: good is not silent (exit $rc)"; printf '%s\n' "$out"; exit 1; }
  echo "self-test ok: docker_final_stage.sh"
  exit 0
fi

if [ "$#" -eq 0 ]; then
  command -v git >/dev/null 2>&1 || { echo "did not run: git absent and no ACTION.yml argument"; exit 2; }
  files=$(git ls-files -z --cached --others --exclude-standard -- ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/checks/fixtures/**' | tr '\0' '\n')
  [ -n "$files" ] || { echo "did not run: no action.yml listed"; exit 2; }
  IFS='
'
  # shellcheck disable=SC2086
  set -- $files
fi
check_files "$@"
