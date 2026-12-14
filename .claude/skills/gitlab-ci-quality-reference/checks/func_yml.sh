#!/bin/sh
# func_yml.sh: GL-FUNC-07, a func.yml is exactly two documents: spec, then one exec or run definition.
# Splits each file at ---, then validates document 1 against schemas/spec.json and document 2 against
# schemas/step.json with check-jsonschema. The schemas are vendored (see schemas/*.sha) and never fetched.
# Observed 2026-12-11 against step-runner v0.46.0 schemas: planted description, options, regex and
# hyphenated names are schema errors. The runtime (step-runner 0.46.0 run) accepted description, options and regex
# and enforced none of them, and rejected a hyphenated input name (`invalid identifier`). The finding says which.
#
# usage: func_yml.sh [FILE...]    no FILE: every func.yml and step.yml that git lists (tracked or untracked, not ignored)
#        func_yml.sh --self-test  the document split on fixtures; the schema layer too when check-jsonschema is on PATH
# Exit 0 clean, 1 findings, 2 usage error or a layer that did not run. Prints `FILE: finding` per finding.

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2

# split_docs FILE DIR: writes DIR/d1.yaml, DIR/d2.yaml ... one per document that has content.
split_docs() {
  awk -v t="$2" '
    /^---[[:space:]]*$/ { if (st) { n++; st = 0 } next }
    /^[[:space:]]*(#.*)?$/ { if (st) print > (t "/d" n ".yaml"); next }
    { if (!st) { st = 1; if (n == 0) n = 1 } print > (t "/d" n ".yaml") }
  ' "$1"
}

# count_docs DIR: prints how many documents split_docs wrote.
count_docs() {
  n=0
  for x in "$1"/d*.yaml; do
    [ -e "$x" ] && n=$((n + 1))
  done
  echo "$n"
}

# first_error TEXT: the decisive line of a check-jsonschema failure. The pre-rename `type: exec` or `type: steps` key
# shows as `Additional properties are not allowed ('exec', 'type' were unexpected)`: drop type: and keep exec: or run:.
first_error() {
  best=$(printf '%s\n' "$1" | awk '/Best Match:/ { g = 1; next } g && NF { print; exit }')
  [ -n "$best" ] || best=$(printf '%s\n' "$1" | awk 'NR == 2')
  best=$(printf '%s\n' "$best" | sed -e 's/^[[:space:]]*//' -e 's#^/[^:]*::##' | cut -c1-200)
  case $best in
    *"spec.outputs: {"*"is not of type 'string'"*) best="\$.spec.outputs: an output holds a key the schema does not know (a description?)" ;;
  esac
  case $best in
    *"'description' was unexpected"* | *"'options' was unexpected"* | *"'regex' was unexpected"* | *"spec.outputs: an output"*)
      best="$best [SHOULD: step-runner 0.46.0 ignores the key and enforces nothing; the schema rejects it]" ;;
    *"does not match any of the regexes"*) best="$best [MUST: the runtime rejects the name]" ;;
  esac
  printf '%s\n' "$best"
}

# check_file FILE HAVE_TOOL: prints findings, returns 1 when there are any.
check_file() {
  f=$1
  t=$(mktemp -d) || return 2
  split_docs "$f" "$t"
  n=$(count_docs "$t")
  status=0
  if [ "$n" -ne 2 ]; then
    echo "$f: not two documents (found $n)"
    status=1
  elif [ "$2" = yes ]; then
    why=$(check-jsonschema --schemafile "$here/schemas/spec.json" "$t/d1.yaml" 2>&1) \
      || { echo "$f: spec document fails spec.json: $(first_error "$why")"; status=1; }
    why=$(check-jsonschema --schemafile "$here/schemas/step.json" "$t/d2.yaml" 2>&1) \
      || { echo "$f: definition document fails step.json: $(first_error "$why")"; status=1; }
  fi
  rm -r "$t"
  return $status
}

have_tool() {
  if command -v check-jsonschema >/dev/null 2>&1; then echo yes; else echo no; fi
}

self_test() {
  fx=$here/fixtures/func_yml
  tool=$(have_tool)
  fail() { echo "func_yml self-test failed: $1"; exit 1; }
  for side in good bad; do
    t=$(mktemp -d) || exit 2
    split_docs "$fx/$side/func.yml" "$t"
    n=$(count_docs "$t")
    rm -r "$t"
    want=2
    [ "$side" = bad ] && want=3
    [ "$n" -eq "$want" ] || fail "$side/func.yml splits into $n documents, want $want"
  done
  out=$(first_error "$(printf 'x\n$.spec.outputs: {1: 2} is not of type '"'"'string'"'"'\n')")
  case $out in *"a description?"*"SHOULD"*) ;; *) fail "outputs message: $out" ;; esac
  out=$(first_error "$(printf 'x\n/tmp/q/d1.yaml::$.spec.inputs: '"'"'a-b'"'"' does not match any of the regexes: x\n')")
  case $out in "\$.spec.inputs: 'a-b'"*"MUST"*) ;; *) fail "name message: $out" ;; esac
  out=$(check_file "$fx/bad/func.yml" no) && fail "bad/func.yml must report a finding"
  case $out in *"not two documents (found 3)"*) ;; *) fail "bad/func.yml output: $out" ;; esac
  out=$(check_file "$fx/good/func.yml" no) || fail "good/func.yml must be clean: $out"
  for s in spec step; do
    [ -s "$here/schemas/$s.json" ] || fail "schemas/$s.json is missing"
    read -r sum _ < "$here/schemas/$s.json.sha" || fail "schemas/$s.json.sha is missing"
    case $sum in *[!0-9a-f]* | "") fail "schemas/$s.json.sha does not start with a blob hash" ;; esac
    [ "${#sum}" -eq 40 ] || fail "schemas/$s.json.sha does not start with a 40-hex blob hash"
    if command -v git >/dev/null 2>&1; then
      [ "$(git hash-object --no-filters "$here/schemas/$s.json")" = "$sum" ] \
        || fail "schemas/$s.json does not match its .sha blob hash"
    fi
  done
  if [ "$tool" = yes ]; then
    out=$(check_file "$fx/good/func.yml" yes) || fail "good/func.yml must pass the schemas: $out"
    out=$(check_file "$fx/bad-schema/func.yml" yes) && fail "bad-schema/func.yml must fail the schemas"
    case $out in *"spec document fails spec.json"*) ;; *) fail "bad-schema output: $out" ;; esac
    echo "func_yml self-test ok"
  else
    echo "func_yml self-test ok (schema layer skipped: check-jsonschema absent)"
  fi
}

if [ "${1:-}" = "--self-test" ]; then
  self_test
  exit $?
fi
case ${1:-} in -h | --help) sed -n '2,14p' "$0"; exit 0 ;; esac

list=$(mktemp) || exit 2
trap 'rm -f "$list"' EXIT
if [ $# -gt 0 ]; then
  printf '%s\n' "$@" > "$list"
else
  # this skill's own fixtures hold planted bad func.yml files: never list them
  git ls-files -z --cached --others --exclude-standard -- ':(glob)**/func.yml' ':(glob)**/step.yml' ':(exclude)**/gitlab-ci-quality-reference/checks/fixtures/**' \
    | xargs -0 -r printf '%s\n' > "$list" || { echo "did not run: git ls-files failed"; exit 2; }
  [ -s "$list" ] || { echo "func_yml: no func.yml or step.yml listed" >&2; exit 0; }
fi

tool=$(have_tool)
rc=0
while IFS= read -r f; do
  [ -f "$f" ] || { echo "did not run: $f: no such file"; rc=2; continue; }
  check_file "$f" "$tool"
  [ $? -eq 1 ] && [ "$rc" -lt 1 ] && rc=1
done < "$list"
if [ "$tool" = no ]; then
  echo "did not run: check-jsonschema absent"
  rc=2
fi
exit $rc
