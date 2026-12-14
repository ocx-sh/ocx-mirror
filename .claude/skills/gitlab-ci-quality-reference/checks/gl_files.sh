#!/bin/sh
# gl_files.sh: the NUL-separated GitLab CI file lists that the Gate and the depth blocks read.
# usage: sh gl_files.sh KIND        (run from the repository root; KIND is one of)
#   pipeline   .gitlab-ci.yml and .gitlab-ci.yaml anywhere, .gitlab/ci/** (any letter case), plus every file
#              that a pipeline file reaches through include:local or trigger:include:local, to a depth of 5
#   templates  a Catalog component layout at the repository root: templates/*.yml, templates/*/template.yml
#   all        pipeline + templates, plus every file either reaches through include:local (to a depth of 5)
#   schema     pipeline files that check-jsonschema can read; each other file prints
#              `SKIP check-jsonschema FILE: reason` on stderr (two documents, or !reference as a mapping value:
#              rules, if, changes, variables, image, a matrix value; a `- !reference` list item stays checked, or an
#              environment: mapping with action: and no name:, whose name comes through extends)
#   func       func.yml and step.yml anywhere, plus every file or directory a `func:` or `step:` value names
#              with a ./ or / path (a directory contributes its func.yml and step.yml)
#   scripts    all + func: every file whose script bodies a block reads
#   runs       func + the files of `all` that hold a run: job: the files whose `${{ }}` GL-FUNC-05 reads (a classic
#              script: elsewhere never substitutes it, and a Python f-string `${{VAR}}` there is not a finding)
# usage: sh gl_files.sh --self-test
# Lists existing, git-listed files (tracked, or untracked and not ignored). A file name with a newline is not supported.
# Exit 0 (an empty list is exit 0: run the canary), 2 on a usage error.

LC_ALL=C
export LC_ALL

ls_z() { git ls-files -z --cached --others --exclude-standard -- "$@" | tr '\0' '\n'; }

# A .gitlab-ci.yml under templates/ or an examples/ directory is an example or a fixture, never the project's pipeline (the files it
# includes by local: are still reached through `all`).
base_pipeline() {
  ls_z ':(glob,icase)**/.gitlab-ci.yml' ':(glob,icase)**/.gitlab-ci.yaml' \
    ':(glob,icase)**/.gitlab/ci/**/*.yml' ':(glob,icase)**/.gitlab/ci/**/*.yaml' \
    ':(exclude,glob)templates/**' ':(exclude,glob)**/examples/**' ':(exclude,glob)**/example/**'
}

templates() {
  ls_z ':(glob)templates/*.yml' ':(glob)templates/*/template.yml'
}

# reached: the local include paths named in the files on stdin, one repository-relative path or glob per line: `local:` with or
# without a leading slash, and the shorthand string item (`- .x.yml`, `include: x.yml`), which GitLab reads as local unless it is a URL.
reached() {
  while IFS= read -r f; do
    [ -f "$f" ] || continue
    awk '
      function emit(v) { sub(/^[.]\//, "", v); sub(/^\//, "", v); if (v !~ /[$]/ && v !~ /:\/\//) print v }
      /^[[:space:]]*#/ { next }
      /^[^[:space:]#-]/ { inc = ($0 ~ /^include:/) }
      match($0, /(^|[[:space:]{,-])local:[[:space:]]*["\047]?[^"\047[:space:],}]+/) {
        v = substr($0, RSTART, RLENGTH)
        sub(/^.*local:[[:space:]]*["\047]?/, "", v)
        emit(v)
      }
      inc && /^include:[[:space:]]*["\047]?[^[:space:]#{["\047]+[.]ya?ml["\047]?[[:space:]]*(#.*)?$/ {
        v = $0; sub(/^include:[[:space:]]*["\047]?/, "", v); sub(/["\047]?[[:space:]]*(#.*)?$/, "", v); emit(v)
      }
      inc && /^[[:space:]]*-[[:space:]]+["\047]?[^[:space:]"\047]+[.]ya?ml["\047]?[[:space:]]*(#.*)?$/ {
        v = $0; sub(/^[[:space:]]*-[[:space:]]+["\047]?/, "", v); sub(/["\047]?[[:space:]]*(#.*)?$/, "", v); emit(v)
      }' "$f"
  done
}

# closure: reads seed files on stdin, prints them plus every file they reach through include:local, to a depth of 5.
closure() {
  out=$(mktemp) || exit 2
  sort -u > "$out"
  round=0
  while [ "$round" -lt 5 ]; do
    round=$((round + 1))
    new=$(mktemp) || exit 2
    reached < "$out" | while IFS= read -r p; do ls_z ":(glob)$p"; done | grep -E -e '[.]ya?ml$' > "$new"
    cat "$out" "$new" | sort -u > "$new.all"
    if cmp -s "$out" "$new.all"; then
      rm -f "$new" "$new.all"
      break
    fi
    mv "$new.all" "$out"
    rm -f "$new"
  done
  cat "$out"
  rm -f "$out"
}

pipeline() { base_pipeline | closure; }

# all: pipeline files and component templates, plus the files either reaches through include:local (a component may include its own project's files)
all() { { base_pipeline; templates; } | closure; }

schema() {
  pipeline | while IFS= read -r f; do
    if grep -q -E -e '^---[[:space:]]*$' -- "$f"; then
      echo "SKIP check-jsonschema $f: two documents (a spec header or several documents), GL-GATE-03" >&2
    elif awk '
        /^[[:space:]]*#/ { next }
        { ind = match($0, /[^ ]/) - 1 }
        e && ind <= ei { if (act && !nm) bad = 1; e = 0 }
        /^[[:space:]]+environment:[[:space:]]*(#.*)?$/ { e = 1; ei = ind; act = nm = 0; next }
        e && /^[[:space:]]+action:/ { act = 1 }
        e && /^[[:space:]]+name:/ { nm = 1 }
        END { if (e && act && !nm) bad = 1; exit !bad }' "$f"; then
      echo "SKIP check-jsonschema $f: environment: action: with no name: (the name arrives through extends), a known schema false positive (GL-GATE-03)" >&2
    elif grep -q -E -e '^[^#]*:[[:space:]]+!reference' -- "$f"; then
      echo "SKIP check-jsonschema $f: !reference as a mapping value (rules, if, changes, variables, image, a matrix value), a known schema false positive (GL-GATE-03)" >&2
    else
      echo "$f"
    fi
  done
}

func() {
  out=$(mktemp) || exit 2
  ls_z ':(glob,icase)**/func.yml' ':(glob,icase)**/step.yml' > "$out"
  all | while IFS= read -r f; do
    [ -f "$f" ] || continue
    awk '
      match($0, /(^|[[:space:]{,-])(func|step):[[:space:]]*["\047]?[.]?\/[^"\047[:space:],}]+/) {
        v = substr($0, RSTART, RLENGTH)
        sub(/^.*(func|step):[[:space:]]*["\047]?/, "", v)
        sub(/^[.]\//, "", v); sub(/^\//, "", v); sub(/\/$/, "", v)
        if (v !~ /[$]/) print v
      }' "$f"
  done | while IFS= read -r p; do
    case $p in
      *.yml | *.yaml) ls_z ":(glob)$p" ;;
      *) ls_z ":(glob)$p/func.yml" ":(glob)$p/step.yml" ;;
    esac
  done >> "$out"
  sort -u "$out"
  rm -f "$out"
}

# runs: func files, plus the pipeline and template files that hold a run: job
runs() {
  { func; all | while IFS= read -r f; do [ -f "$f" ] && grep -q -E -e '^[[:space:]]+run:[[:space:]]*(#.*)?$' -- "$f" && echo "$f"; done; } | sort -u
}

emit() { tr '\n' '\0'; }

run() {
  case $1 in
    pipeline) pipeline | emit ;;
    templates) templates | emit ;;
    all) all | sort -u | emit ;;
    schema) schema | emit ;;
    func) func | emit ;;
    scripts) { all; func; } | sort -u | emit ;;
    runs) runs | emit ;;
    *) echo "gl_files: usage: gl_files.sh {pipeline|templates|all|schema|func|scripts|runs}" >&2; return 2 ;;
  esac
}

self_test() {
  here=$(cd "$(dirname "$0")" && pwd) || exit 2
  tmp=$(mktemp -d) || exit 2
  trap 'rm -rf "$tmp"' EXIT
  cd "$tmp" || exit 2
  git init -q . || { echo "did not run: git init failed"; exit 2; }
  mkdir -p examples/x templates/ex .gitlab/CI ci/parts templates/build charts/app/templates steps greeter docs
  printf 'include:\n  - local: /ci/parts/a.yml\n  - local: "/ci/parts/*.yaml"\ntest:\n  run:\n    - func: ./steps/one.yml\n    - func: ./greeter\n    - func: oci://registry.example/x@sha256:0\n' > .gitlab-ci.yml
  printf 'include:\n  - local: /ci/parts/deep.yml\n' > ci/parts/a.yml
  printf 'j: {script: [x]}\n' > ci/parts/deep.yml
  printf 'j2: {script: [x]}\n' > ci/parts/b.yaml
  printf 'j3: {script: [x]}\n' > .gitlab/CI/upper.yml
  printf 'spec:\n  inputs: {}\n---\nbuild:\n  script: [x]\n' > ci/parts/two-docs.yml
  printf 'a:\n  rules: !reference [.r, rules]\n' > ci/parts/ref.yml
  printf 'include:\n  - local: /ci/parts/two-docs.yml\n  - local: /ci/parts/ref.yml\n' > .gitlab/CI/more.yml
  printf 'include:\n  - local: /partials/core.yml\n' > templates/one.yml
  mkdir -p partials
  printf 'j4: {script: [x]}\n' > partials/core.yml
  printf 'a:\n  variables:\n    GO: !reference [.v, go]\n' > ci/parts/var-ref.yml
  printf 'a:\n  script:\n    - !reference [.v, script]\n' > ci/parts/list-ref.yml
  printf 'include:\n  - local: /ci/parts/var-ref.yml\n  - local: /ci/parts/list-ref.yml\n' >> .gitlab/CI/more.yml
  printf 'a: 1\n' > templates/build/template.yml
  printf 'a: 1\n' > charts/app/templates/service.yml
  printf 'a: 1\n' > steps/one.yml
  printf 'a: 1\n' > greeter/func.yml
  printf 'a: 1\n' > docs/not-ci.yml
  printf 'include:\n  - local: /ci/parts/classic.yml\n  - local: /ci/parts/runjob.yml\n' >> .gitlab/CI/more.yml
  printf 'j: {script: [x]}\n' > ci/parts/classic.yml
  printf 'j:\n  run:\n    - name: a\n      script: x\n' > ci/parts/runjob.yml
  printf 'include:\n  - .short.yml\n  - local: rel/one.yml\n  - https://example.com/remote.yml\n  - template: Jobs/Build.gitlab-ci.yml\n  - "/quoted.yml" # c\n' > ci/parts/short.yml
  printf 'include:\n  - local: /ci/parts/short.yml\n' >> .gitlab/CI/more.yml
  mkdir -p rel
  printf 'j5: {script: [x]}\n' > .short.yml
  printf 'j6: {script: [x]}\n' > rel/one.yml
  printf 'j7: {script: [x]}\n' > quoted.yml
  printf 'j8: {script: [x]}\n' > remote.yml
  printf 'include: single.yml\n' > ci/parts/single-inc.yml
  printf 'j9: {script: [x]}\n' > single.yml
  printf 'include:\n  - local: /ci/parts/single-inc.yml\n' >> .gitlab/CI/more.yml
  printf 'a: 1\n' > examples/x/.gitlab-ci.yml
  printf 'a: 1\n' > templates/ex/.gitlab-ci.yml
  printf '.b:\n  environment:\n    name: r/x\nstop:\n  extends: .b\n  environment:\n    action: stop\n  script: [x]\n' > ci/parts/envstop.yml
  printf 'stop:\n  environment:\n    name: r/x\n    action: stop\n  script: [x]\n' > ci/parts/envname.yml
  printf 'include:\n  - local: /ci/parts/envstop.yml\n  - local: /ci/parts/envname.yml\n' >> .gitlab/CI/more.yml
  git add -A
  fail() { echo "gl_files self-test failed: $1"; exit 1; }
  names() { sh "$here/gl_files.sh" "$1" 2>/dev/null | tr '\0' ' '; }
  want_in() { case " $(names "$1") " in *" $2 "*) ;; *) fail "$1 misses $2: $(names "$1")" ;; esac; }
  want_out() { case " $(names "$1") " in *" $2 "*) fail "$1 lists $2" ;; esac; }
  want_in pipeline .gitlab-ci.yml
  want_in pipeline .gitlab/CI/upper.yml
  want_in pipeline ci/parts/a.yml
  want_in pipeline ci/parts/deep.yml
  want_in pipeline ci/parts/b.yaml
  want_out pipeline docs/not-ci.yml
  want_out pipeline templates/one.yml
  want_in templates templates/one.yml
  want_in templates templates/build/template.yml
  want_out templates charts/app/templates/service.yml
  want_in all templates/one.yml
  want_in all ci/parts/deep.yml
  want_in all partials/core.yml
  want_out pipeline partials/core.yml
  want_in scripts partials/core.yml
  want_out schema ci/parts/var-ref.yml
  want_in schema ci/parts/list-ref.yml
  want_in func steps/one.yml
  want_in func greeter/func.yml
  want_in scripts steps/one.yml
  want_in scripts templates/one.yml
  want_in schema ci/parts/a.yml
  want_out schema ci/parts/two-docs.yml
  want_out schema ci/parts/ref.yml
  want_in pipeline .short.yml
  want_in pipeline rel/one.yml
  want_in pipeline quoted.yml
  want_in pipeline single.yml
  want_out pipeline remote.yml
  want_out pipeline examples/x/.gitlab-ci.yml
  want_out pipeline templates/ex/.gitlab-ci.yml
  want_out schema ci/parts/envstop.yml
  want_in schema ci/parts/envname.yml
  skips=$(sh "$here/gl_files.sh" schema 2>&1 >/dev/null | grep -c '^SKIP check-jsonschema')
  [ "$skips" = 4 ] || fail "schema must print 4 SKIP lines, got $skips"
  want_in runs ci/parts/runjob.yml
  want_in runs greeter/func.yml
  want_out runs ci/parts/classic.yml
  want_out runs ci/parts/b.yaml
  sh "$here/gl_files.sh" bogus 2> /dev/null && fail "an unknown kind must exit 2"
  echo "gl_files self-test ok"
}

case ${1:-} in
  --self-test) self_test ;;
  "") run "" ;;
  *) run "$1" ;;
esac
