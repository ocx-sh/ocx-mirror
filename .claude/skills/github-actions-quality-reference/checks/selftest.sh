#!/bin/sh
# selftest.sh: runs every check in this directory on its fixtures. Each awk check must print exactly fixtures/STEM/bad.expected on its bad files and nothing on its good files.
# Usage: sh selftest.sh      Env: AWK (default awk; try AWK=mawk or AWK='busybox awk'), SH (default sh; the shell that runs the .sh checks).
# Prints "selftest ok: N checks" and exits 0, or prints the first mismatch and exits 1. A check that reports "did not run" is counted as skipped and named; it is not a pass.
cd "$(dirname "$0")" || exit 2
set -f
AWK=${AWK:-awk}
SH=${SH:-sh}
n=0
skipped=""

die() { echo "selftest FAIL: $*" >&2; exit 1; }

# awk_check STEM "BAD FILES" "GOOD FILES"; files are relative to this directory
awk_check() {
  stem=$1
  # shellcheck disable=SC2086 # $2 and $3 are file lists
  out=$($AWK -f "$stem.awk" $2) || die "$stem.awk exits non-zero on the bad files"
  [ -n "$out" ] || die "$stem.awk is silent on its bad files"
  [ "$out" = "$(cat "fixtures/$stem/bad.expected")" ] || die "$stem.awk output differs from fixtures/$stem/bad.expected:
$out"
  # shellcheck disable=SC2086
  out=$($AWK -f "$stem.awk" $3) || die "$stem.awk exits non-zero on the good files"
  [ -z "$out" ] || die "$stem.awk prints on its good files:
$out"
  n=$((n + 1))
}

# sh_check SCRIPT: the script's own --self-test
sh_check() {
  out=$($SH "$1" --self-test); rc=$?
  case $rc in
    0) n=$((n + 1)) ;;
    2) skipped="$skipped $1"; echo "selftest skipped: $1: $out" ;;
    *) die "$1 --self-test exits $rc:
$out" ;;
  esac
}

unset HAS ALSO LACKS FOLD
HAS='uses:[[:space:]]*actions/checkout' LACKS='persist-credentials:[[:space:]]*false'
export HAS LACKS
awk_check file_gate fixtures/file_gate/bad.txt fixtures/file_gate/good.txt
unset HAS LACKS

awk_check job_permissions "fixtures/job_permissions/bad.yml fixtures/job_permissions/bad.4space.yml fixtures/job_permissions/bad.rootwrite.yml fixtures/job_permissions/bad.rootabsent.yml fixtures/job_permissions/bad.quoted.yml fixtures/job_permissions/bad.rootmissing.yml fixtures/job_permissions/warn.singlejob.yml fixtures/job_permissions/warn.callonly.yml fixtures/job_permissions/bad.many.yml" "fixtures/job_permissions/good.yml fixtures/job_permissions/good.4space.yml fixtures/job_permissions/good.rootread.yml"
awk_check tag_release "fixtures/tag_release/bad.yml fixtures/tag_release/bad.noancestry.yml fixtures/tag_release/bad.multiline.yml fixtures/tag_release/bad.release.yml fixtures/tag_release/bad.quoted.yml fixtures/tag_release/bad.ciflow.yml" "fixtures/tag_release/good.yml fixtures/tag_release/good.tagignore.yml fixtures/tag_release/dispatch.yml fixtures/tag_release/good.nocred.yml fixtures/tag_release/good.release.yml fixtures/tag_release/good.audit.yml"
awk_check credential_build "fixtures/credential_build/bad.yml fixtures/credential_build/bad.rootwrite.yml" fixtures/credential_build/good.yml
awk_check job_missing "fixtures/job_missing/bad.yml fixtures/job_missing/bad.4space.yml" "fixtures/job_missing/good.yml fixtures/job_missing/good.4space.yml"
awk_check run_expr "fixtures/run_expr/bad.yml fixtures/run_expr/bad.matrixdyn.yml fixtures/run_expr/bad.matrixlit.yml" fixtures/run_expr/good.yml
awk_check composite_outputs fixtures/composite_outputs/bad.yml "fixtures/composite_outputs/good.yml fixtures/composite_outputs/good.node.yml"
awk_check composite_prepost fixtures/composite_prepost/bad.yml fixtures/composite_prepost/good.yml
awk_check agent_prompt fixtures/agent_prompt/bad.yml fixtures/agent_prompt/good.yml
# the agent list in agents-in-workflows.md equals the awk default, and AGENT_ACTIONS extends it
doc=$(sed -n "s/^AGENT_ACTIONS='\(.*\)'\$/\1/p" ../agents-in-workflows.md)
def=$(sed -n 's/^.*AG = "\(anthropics[^"]*\)".*$/\1/p' agent_prompt.awk)
[ -n "$doc" ] && [ "$doc" = "$def" ] || die "agent_prompt.awk default list differs from AGENT_ACTIONS in agents-in-workflows.md"
out=$(AGENT_ACTIONS='example/agent' $AWK -f agent_prompt.awk fixtures/agent_prompt/ext.yml)
[ -n "$out" ] || die "agent_prompt.awk ignores AGENT_ACTIONS"
n=$((n + 1))
awk_check copilot_setup "fixtures/copilot_setup/bad.yml fixtures/copilot_setup/bad.4space.yml fixtures/copilot_setup/bad.perms.yml" fixtures/copilot_setup/good.yml
sh_check docker_final_stage.sh
sh_check local_actions.sh

# the shipped templates pass the checks that apply to them
out=$($AWK -f job_permissions.awk ../templates/lint-workflow.yaml ../templates/gate-job.yaml ../templates/release-verify.yaml
  $AWK -f tag_release.awk ../templates/release-verify.yaml)
[ -z "$out" ] || die "a template trips its own check:
$out"
n=$((n + 1))

# fixtures/shipped_config/ holds each config template at the path its header says to copy it to, so the rule's globs have a real file to match. A copy that drifted from its template fails here.
for pair in dependabot.yaml:dependabot.yml actionlint.yaml:actionlint.yaml zizmor.yaml:zizmor.yml; do
  cmp -s "../templates/${pair%%:*}" "fixtures/shipped_config/.github/${pair##*:}" || die "fixtures/shipped_config/.github/${pair##*:} differs from templates/${pair%%:*}"
done
n=$((n + 1))

if [ -n "$skipped" ]; then
  echo "selftest ok: $n checks, skipped:$skipped"
else
  echo "selftest ok: $n checks"
fi
