#!/bin/sh
# Contents: settings, run_tests (run, status, output, misspelt input), self_test (stub step-runner, four twins and the stderr echo), entry point.
# test.sh: test a GitLab Function with step-runner before release (GL-FUNC-13).
# Usage: sh test.sh             run the tests against the function in FN_DIR
#        sh test.sh --self-test run the tests against a stub step-runner: one good twin must pass and three bad twins must fail
# Edit the five settings below, or override them per run (INPUTS=... OUT_VALUE=... sh test.sh), one run per input shape. The self-test follows them. Needs step-runner and jq on PATH. Exit 0 all pass, 1 a test failed, 2 a tool is missing ("did not run: ...").
# A passing run proves the function behaves for these inputs on this machine. It does not prove runner behaviour: step-runner run sees every
# variable you set, while a job sees job variables only through vars (GL-FUNC-06).
set -eu

FN_DIR=${FN_DIR:-.}                    # directory that holds func.yml; a local reference needs a ./ or / prefix (GL-FUNC-13)
INPUTS=${INPUTS-'name=bob
count=3'}                               # one name=value per line, each parsed as YAML; INPUTS='' passes none
OUT_NAME=${OUT_NAME:-summary}          # a declared output
OUT_VALUE=${OUT_VALUE:-'bob x3'}       # its expected value
BAD_INPUT=${BAD_INPUT:-'cuont=3'}      # a misspelt input name that must be rejected

usage() { sed -n '3,7p' "$0"; }

# run_tests: prints one ok or FAIL line per test, returns 0 when all pass, 1 when one fails.
run_tests() {
  fail=0
  results=$(mktemp)
  err=$(mktemp)
  # The results file may hold secrets: delete it on every exit path (GL-FUNC-14). The stderr file can hold them too.
  trap 'rm -f "$results" "$err"' EXIT INT TERM

  set -f
  old_ifs=$IFS
  IFS='
'
  set --
  for line in $INPUTS; do
    set -- "$@" --inputs "$line"
  done
  IFS=$old_ifs
  set +f

  if step-runner run "$FN_DIR" "$@" --step-results-file "$results" >/dev/null 2>"$err"; then
    echo "ok   run exits 0"
  else
    echo "FAIL run exits non-zero"
    # The cause is only on stderr, for example: fork/exec ./random: no such file or directory (a binary that is not built yet).
    sed 's/^/     step-runner: /' "$err"
    fail=1
  fi
  if [ "$(jq -r '.status' "$results" 2>/dev/null)" = "success" ]; then
    echo "ok   status is success"
  else
    echo "FAIL status is not success"
    fail=1
  fi
  got=$(jq -r --arg n "$OUT_NAME" '.subStepResults[0].outputs[$n] // "MISSING"' "$results" 2>/dev/null || echo MISSING)
  if [ "$got" = "$OUT_VALUE" ]; then
    echo "ok   output $OUT_NAME is '$OUT_VALUE'"
  else
    echo "FAIL output $OUT_NAME is '$got', expected '$OUT_VALUE'"
    fail=1
  fi
  # Negative test: the runtime checks names, so a typo must fail (GL-FUNC-13).
  if step-runner run "$FN_DIR" --inputs "$BAD_INPUT" >/dev/null 2>&1; then
    echo "FAIL a misspelt input was accepted"
    fail=1
  else
    echo "ok   a misspelt input is rejected"
  fi
  rm -f "$results" "$err"
  trap - EXIT INT TERM
  return $fail
}

# self_test: build a stub step-runner for each twin and run run_tests against it.
self_test() {
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT INT TERM
  cat > "$dir/step-runner" <<'STUB'
#!/bin/sh
# Stub step-runner. STUB_MODE picks the twin: good, bad-value, bad-status, bad-typo.
# OUT_NAME, OUT_VALUE and BAD_INPUT come from the settings of test.sh through the environment.
out=''
typo=0
while [ $# -gt 0 ]; do
  case $1 in
    --step-results-file) out=$2; shift ;;
    --inputs) [ "$2" = "$BAD_INPUT" ] && typo=1; shift ;;
  esac
  shift
done
if [ "$typo" = 1 ]; then
  [ "$STUB_MODE" = bad-typo ] && exit 0
  echo 'function does not accept that input name' >&2
  exit 1
fi
[ "$STUB_MODE" = bad-status ] && echo 'stub cause: step failed' >&2
value=$OUT_VALUE
status=success
[ "$STUB_MODE" = bad-value ] && value="${OUT_VALUE}-wrong"
[ "$STUB_MODE" = bad-status ] && status=failed
if [ -n "$out" ]; then
  jq -nc --arg s "$status" --arg n "$OUT_NAME" --arg v "$value" '{status: $s, subStepResults: [{outputs: {($n): $v}}]}' > "$out"
fi
[ "$status" = success ] || exit 1
exit 0
STUB
  chmod +x "$dir/step-runner"
  PATH="$dir:$PATH"
  export PATH OUT_NAME OUT_VALUE BAD_INPUT
  cases=0
  bad=0
  for mode in good bad-value bad-status bad-typo; do
    cases=$((cases + 1))
    STUB_MODE=$mode
    export STUB_MODE
    if (run_tests >/dev/null); then rc=0; else rc=1; fi
    if [ "$mode" = good ] && [ "$rc" -ne 0 ]; then
      echo "self-test FAIL: the good twin did not pass"
      bad=1
    fi
    if [ "$mode" != good ] && [ "$rc" -eq 0 ]; then
      echo "self-test FAIL: the $mode twin passed"
      bad=1
    fi
    if [ "$mode" = bad-status ] && ! (run_tests 2>&1 || true) | grep -q 'step-runner: stub cause: step failed'; then
      echo "self-test FAIL: a failed run did not print the step-runner stderr"
      bad=1
    fi
  done
  [ "$bad" -eq 0 ] || exit 1
  echo "selftest ok: $cases cases"
}

case ${1:-} in
  -h|--help) usage; exit 0 ;;
esac
command -v jq >/dev/null 2>&1 || { echo "did not run: jq is not installed" >&2; exit 2; }
case ${1:-} in
  --self-test) self_test; exit 0 ;;
esac
command -v step-runner >/dev/null 2>&1 || { echo "did not run: step-runner is not installed" >&2; exit 2; }
run_tests
