# func_script_inject.awk: GL-FUNC-05, script bodies. A ${{ }} inside a script: body is substituted before the shell starts.
# Observed 2026-12-11: red on a planted wrong repository, silent on the right one including GitHub workflows.
# Scope: script: bodies of GitLab files. Feed it GitLab files only: a GitHub run: or github-script script: body also uses ${{ }}.
# Exempt, because no one can put text there: the runner paths (export_file, output_file, func_dir, step_dir, work_dir)
# and the predefined variables GitLab sets to a number, a SHA or a fixed value (vars.CI_PIPELINE_ID, _IID, CI_JOB_ID, CI_PROJECT_ID,
# CI_MERGE_REQUEST_IID, CI_COMMIT_SHA, CI_COMMIT_SHORT_SHA, CI_PIPELINE_SOURCE, CI_DEFAULT_BRANCH, CI_PROJECT_PATH, CI_REGISTRY,
# CI_REGISTRY_IMAGE, CI_PROJECT_DIR, CI_PROJECT_NAME), under the `vars.` or the older `job.` prefix, and an expression that holds nothing
# else (`${{ '-' + vars.CI_PIPELINE_IID }}`). A branch, tag, commit-message, MR-text or user variable, an input and a step output are not exempt.
# Usage: awk -f func_script_inject.awk FILE...   Prints FILE:LINE: LINE, and nothing when clean.
function safe(inner,   t) {
  t = inner
  gsub(/(vars|job)\.CI_(PIPELINE_(ID|IID|SOURCE)|JOB_ID|PROJECT_(ID|DIR|NAME|PATH)|MERGE_REQUEST_IID|COMMIT_(SHORT_)?SHA|DEFAULT_BRANCH|REGISTRY(_IMAGE)?)/, "", t)
  gsub(/(export_file|output_file|func_dir|step_dir|work_dir)/, "", t)
  gsub(/\047[^\047]*\047/, "", t)
  gsub(/"[^"]*"/, "", t)
  return t !~ /[A-Za-z_]/
}
function clean(x,   out, m, inner) {
  out = ""
  while (match(x, /\$\{\{[^}]*\}\}/)) {
    m = substr(x, RSTART, RLENGTH)
    inner = substr(m, 4, length(m) - 5)
    out = out substr(x, 1, RSTART - 1) (safe(inner) ? "" : m)
    x = substr(x, RSTART + RLENGTH)
  }
  return out x
}
FNR == 1 { b = 0 }
{ i = match($0, /[^ ]/) }
b && $0 ~ /[^ ]/ && i <= si { b = 0 }
/^[[:space:]]*(-[[:space:]]+)?script:/ { b = 1; si = match($0, /[^ -]/) }
b { x = clean($0)
  if (x ~ /\$\{\{/) print FILENAME ":" FNR ": " $0 }
