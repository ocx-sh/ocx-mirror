#!/bin/sh
# selftest.sh: runs every check in this directory over its fixtures.
# For each awk check, `awk -f STEM.awk fixtures/STEM/bad.*` must print exactly fixtures/STEM/bad.expected,
# and `awk -f STEM.awk fixtures/STEM/good.*` must print nothing. Each .sh check runs its own --self-test,
# and gl_lint.py runs its own too.
# usage: sh selftest.sh        AWK='busybox awk' sh selftest.sh   (default: awk; also run it under mawk and gawk)
# Prints `selftest ok: N checks` and exits 0, or prints the first mismatch and exits 1. A check that exits 2 ("did not run") is named as skipped, never counted as a pass.

cd "$(dirname "$0")" || exit 1
LC_ALL=C
export LC_ALL
AWK="${AWK:-awk}"
n=0

fail() {
  echo "selftest failed: $1"
  exit 1
}

# files_of STEM PREFIX: the fixture files that start with PREFIX. (bad. or good.), without .expected.
files_of() {
  for f in fixtures/"$1"/"$2".*; do
    case $f in *.expected) ;; *) printf '%s ' "$f" ;; esac
  done
}

tmp=$(mktemp) || exit 1
trap 'rm -f "$tmp"' EXIT

for stem in file_gate gljobs workflow_rules changes_paths include_vars \
  func_job_scripts func_default_scripts func_script_inject func_exec_inject input_script include_ref trigger_files image_refs; do
  # file_gate reads its patterns from the environment, like every use of it.
  if [ "$stem" = file_gate ]; then
    HAS='^[[:space:]]+release:'
    LACKS='is-ancestor'
    export HAS LACKS
  else
    unset HAS LACKS
  fi
  bad=$(files_of "$stem" bad)
  good=$(files_of "$stem" good)
  [ -n "$bad" ] && [ -n "$good" ] || fail "$stem: fixtures missing"
  # shellcheck disable=SC2086
  $AWK -f "$stem.awk" $bad > "$tmp" || fail "$stem: awk failed on the bad fixtures"
  cmp -s "$tmp" "fixtures/$stem/bad.expected" || {
    echo "selftest failed: $stem: bad output differs from fixtures/$stem/bad.expected"
    diff "fixtures/$stem/bad.expected" "$tmp"
    exit 1
  }
  # shellcheck disable=SC2086
  $AWK -f "$stem.awk" $good > "$tmp" || fail "$stem: awk failed on the good fixtures"
  [ ! -s "$tmp" ] || {
    echo "selftest failed: $stem: good fixtures must print nothing, got:"
    cat "$tmp"
    exit 1
  }
  n=$((n + 1))
done
unset HAS LACKS

# fixtures/shipped_config/.gitlab-ci.yml is the workflow-rules template at the path its header says to copy it to, so the rule's globs have a real file to match. A copy that drifted from its template fails here.
cmp -s ../templates/workflow-rules.yml fixtures/shipped_config/.gitlab-ci.yml || fail "fixtures/shipped_config/.gitlab-ci.yml differs from templates/workflow-rules.yml"
n=$((n + 1))

skipped=""
for script in func_yml server_lint gl_files local_gate; do
  sh "$script.sh" --self-test > "$tmp" 2>&1
  rc=$?
  case $rc in
    0) n=$((n + 1)) ;;
    2) skipped="$skipped $script.sh"; echo "selftest skipped: $script.sh: $(cat "$tmp")" ;;
    *)
      echo "selftest failed: $script.sh --self-test"
      cat "$tmp"
      exit 1
      ;;
  esac
done

if command -v python3 >/dev/null 2>&1; then
  python3 -I gl_lint.py --self-test > "$tmp" 2>&1 || {
    echo "selftest failed: gl_lint.py --self-test"
    cat "$tmp"
    exit 1
  }
  n=$((n + 1))
else
  skipped="$skipped gl_lint.py"
  echo "selftest skipped: gl_lint.py: did not run: python3 absent"
fi

if [ -n "$skipped" ]; then
  echo "selftest ok: $n checks, skipped:$skipped"
  exit 0
fi
echo "selftest ok: $n checks"
