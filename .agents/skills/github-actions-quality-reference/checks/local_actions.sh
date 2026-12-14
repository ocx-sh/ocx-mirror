#!/bin/sh
# local_actions.sh: GHA-PIN-06, every uses: ./PATH names code that git tracks. Observed 2026-12-11: red on a uses: ./missing, quiet on the committed action.
# Usage: sh local_actions.sh [FILE ...]   (no argument: every tracked workflow and action.yml; run it from the repository root)
#        sh local_actions.sh --self-test  (builds a throwaway git repository from the fixtures; needs git, no network)
# PATH counts as tracked when the index holds PATH/action.yml or PATH/action.yaml, or PATH itself when it ends in .yml or .yaml (a local reusable workflow).
# A bare uses: ./ names the root action. A PATH with $ or { in it is skipped: read it by hand.
# A PATH whose first segment is the path: of an actions/checkout step in the same file is not read against the index: a checkout of this repository (no repository:, github.repository, or the PR head repository) prints a SHOULD read line (a self-test of a built unit), any other repository prints a MUST line (foreign code runs in the job).
# A literal repository: equal to this repository's origin (or to OWNER_REPO=owner/name) counts as this repository: a SHOULD read line, not foreign.
# Prints FILE:LINE: uses ./PATH names no tracked action or workflow, or one of the two checkout-path lines.
# Exit: 0 clean, 1 findings, 2 usage or no git work tree ("did not run: ..."). POSIX sh and awk.
set -f
case ${1:-} in -h|--help) sed -n '2,10p' "$0"; exit 0;; esac
here=$(cd "$(dirname "$0")" && pwd)

# refs FILE: prints  LINE <tab> PATH <tab> KIND <tab> REPO  for each uses: ./PATH (a bare ./ prints @: a tab is IFS whitespace, so read would swallow an empty field); KIND is - (read against the index), self or foreign (the first segment of PATH is the path: of a checkout step in FILE)
refs() {
  awk 'function flushblk() { if (co && pth != "") map[pth] = (rep == "" || rep ~ /github\.repository|head\.repo\.full_name|event\.repository\.full_name/) ? "self" : rep; co = 0; pth = ""; rep = "" }
    FNR == NR {
      if ($0 ~ /^[[:space:]]*-[[:space:]]/) flushblk()
      if ($0 ~ /uses:[[:space:]]*["'"'"']?actions\/checkout@/) co = 1
      if ($0 ~ /^[[:space:]-]*path:/) { pth = $0; sub(/^[[:space:]-]*path:[[:space:]]*["'"'"']?/, "", pth); sub(/["'"'"'[:space:]].*$/, "", pth); sub(/\/$/, "", pth); sub(/^\.\//, "", pth) }
      if ($0 ~ /^[[:space:]-]*repository:/) { rep = $0; sub(/^[[:space:]-]*repository:[[:space:]]*/, "", rep); sub(/[[:space:]]+#.*$/, "", rep); gsub(/["'"'"']/, "", rep); sub(/[[:space:]]+$/, "", rep) }
      next
    }
    FNR == 1 { flushblk() }
    /^[[:space:]]*#/ { next }
    match($0, /uses:[[:space:]]*["'"'"']?\.\/[^[:space:]"'"'"'@]*/) {
      m = substr($0, RSTART, RLENGTH); sub(/^uses:[[:space:]]*["'"'"']?\.\//, "", m)
      if (m ~ /[$({]/) next
      if (m == "") m = "@"
      seg = m; sub(/\/.*$/, "", seg)
      k = "-"; r = "-"
      if (seg != "" && (seg in map)) { k = (map[seg] == "self") ? "self" : "foreign"; r = map[seg] }
      printf "%d\t%s\t%s\t%s\t%s\n", FNR, m, k, r, seg
    }
    END { }' "$1" "$1"
}

# check_files FILE...: prints one line per finding; run it inside the work tree
check_files() {
  tab=$(printf '\t')
  # this repository's owner/name, lower case: a literal repository: of that name is a checkout of this repository, not foreign code (OWNER_REPO overrides)
  me=${OWNER_REPO:-$(git remote get-url origin 2>/dev/null | sed -e 's|^.*[:/]\([^/:]*/[^/]*\)$|\1|' -e 's|\.git$||')}
  me=$(printf '%s' "$me" | tr 'A-Z' 'a-z')
  for file in "$@"; do
    refs "$file" | while IFS="$tab" read -r line p kind repo seg; do
      p=${p%/}; [ "$p" = "@" ] && p=
      case $kind in
        self) echo "$file:$line: read: uses ./$p runs the checkout of this repository at path $seg (SHOULD, self-test of a built unit)"; continue ;;
        foreign) [ -n "$me" ] && [ "$(printf '%s' "$repo" | tr 'A-Z' 'a-z')" = "$me" ] && { echo "$file:$line: read: uses ./$p runs the checkout of this repository ($repo) at path $seg (SHOULD, self-test of a built unit; check that ref: is the commit under test, GHA-UNIT-16)"; continue; }
          echo "$file:$line: uses ./$p runs code checked out from $repo at path $seg (MUST)"; continue ;;
      esac
      case $p in
        '') hit=$(GIT_LITERAL_PATHSPECS=1 git ls-files -- action.yml action.yaml) ;;
        *.yml | *.yaml) hit=$(GIT_LITERAL_PATHSPECS=1 git ls-files -- "$p") ;;
        *) hit=$(GIT_LITERAL_PATHSPECS=1 git ls-files -- "$p/action.yml" "$p/action.yaml") ;;
      esac
      [ -n "$hit" ] || echo "$file:$line: uses ./$p names no tracked action or workflow"
    done
  done
}

in_tree() { git rev-parse --is-inside-work-tree >/dev/null 2>&1; }

if [ "${1:-}" = "--self-test" ]; then
  command -v git >/dev/null 2>&1 || { echo "did not run: git absent"; exit 2; }
  tmp=$(mktemp -d) || { echo "did not run: no temporary directory"; exit 2; }
  trap 'rm -rf "$tmp"' EXIT INT TERM
  for side in bad good checkout; do
    mkdir "$tmp/$side"
    cp -R "$here/fixtures/local_actions/$side/." "$tmp/$side/"
    (cd "$tmp/$side" && git init -q . && git add -A) || { echo "did not run: git init failed"; exit 2; }
  done
  out=$(cd "$tmp/bad" && check_files workflow.yml)
  [ "$out" = "$(cat "$here/fixtures/local_actions/bad.expected")" ] || { echo "self-test FAIL: bad output differs from bad.expected"; printf '%s\n' "$out"; exit 1; }
  out=$(cd "$tmp/checkout" && OWNER_REPO=example-org/this-repo check_files workflow.yml)
  [ "$out" = "$(cat "$here/fixtures/local_actions/checkout.expected")" ] || { echo "self-test FAIL: checkout output differs from checkout.expected"; printf '%s\n' "$out"; exit 1; }
  out=$(cd "$tmp/good" && check_files workflow.yml actions/setup/action.yml)
  [ -z "$out" ] || { echo "self-test FAIL: good is not silent"; printf '%s\n' "$out"; exit 1; }
  out=$(cd "$tmp/good" && check_files "$here/fixtures/local_actions/dynamic/workflow.yml")
  [ -z "$out" ] || { echo "self-test FAIL: a uses: path with \${{ }} is not skipped"; printf '%s\n' "$out"; exit 1; }
  echo "self-test ok: local_actions.sh"
  exit 0
fi

if ! { command -v git >/dev/null 2>&1 && in_tree; }; then echo "did not run: not inside a git work tree"; exit 2; fi
if [ "$#" -eq 0 ]; then
  files=$(git ls-files -z --cached --others --exclude-standard -- ':(glob).github/workflow[s]/*.yml' ':(glob).github/workflow[s]/*.yaml' ':(glob)**/action.yml' ':(glob)**/action.yaml' ':(exclude,glob)**/checks/fixtures/**' | tr '\0' '\n')
  [ -n "$files" ] || { echo "did not run: no workflow or action.yml listed"; exit 2; }
  IFS='
'
  # shellcheck disable=SC2086
  set -- $files
fi
out=$(check_files "$@")
[ -z "$out" ] || { printf '%s\n' "$out"; exit 1; }
exit 0
