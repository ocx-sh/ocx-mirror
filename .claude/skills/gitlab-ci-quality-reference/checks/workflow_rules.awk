# workflow_rules.awk: GL-FLOW-03 aid for MR mode. Observed 2026-12-11 on guard-only (red),
# guard after an MR when: never (red) and the recommended block (green).
# Scope: reads the root workflow: block with comment lines removed and looks one line past each
# match, so a rule that writes when: before if: needs a read. Tag jobs means a CI_COMMIT_TAG
# test or a release: key outside workflow:. MR jobs means a job rule that names merge_request_event.
# An accept written as $CI_MERGE_REQUEST_IID counts as the MR accept. A final bare `- when: always` rule
# admits every pipeline, tags included; with no open-MR guard above it and MR jobs present it prints a `read:` line, because the
# push and the MR pipeline then both start unless each job guards itself. Files with no workflow:
# block print nothing. A workflow: with no rules: (a name: only) restricts nothing: MR jobs then print one `read:` line, because
# one pipeline per push then holds only when no job rule matches a push on a non-default branch (GL-FLOW-03, the GL-FLOW-19 matrix).
# A top-level job with script:, run: or trigger: and no rules:, only:, extends: or << is listed when the workflow accepts MR events
# (GL-FLOW-02): it never runs in an MR pipeline, and an MR-only job that needs it fails pipeline creation.
# Usage: awk -f workflow_rules.awk FILE...   Prints FILE: finding, and nothing when clean.
function window(pat, n,   i, j, w, c) {
  for (i = 1; i <= n; i++) if (wl[i] ~ pat) { w[i] = 1; w[i + 1] = 1 }
  for (j in w) if (wl[j] ~ /when:[[:space:]]*never/) c++
  return c + 0
}
function count(pat, n,   i, c) {
  for (i = 1; i <= n; i++) if (wl[i] ~ pat) c++
  return c + 0
}
function jobend() { if (jn != "" && jscript && !jrules) { nr++; nrl[nr] = jline ": " jn } jn = "" }
function flush(   guard, mr, tagw, catchall, mre, i) {
  if (file == "" || n == 0) return
  mre = "merge_request_event|CI_MERGE_REQUEST_I[DI]"
  if (count("^[[:space:]]*rules:", n) == 0) {
    if (mrjobs) print file ": read: workflow has no rules: and MR jobs exist; one pipeline per push holds only if no job rule matches a push on a non-default branch (GL-FLOW-03)"
    return
  }
  guard = count("CI_OPEN_MERGE_REQUESTS", n)
  catchall = count("^[[:space:]]*-[[:space:]]*when:[[:space:]]*always", n)
  if (guard && window("CI_OPEN_MERGE_REQUESTS", n) == 0) print file ": open-MR guard without when: never"
  if (guard && ((count(mre, n) == 0 && !catchall) || window(mre, n) > 0))
    print file ": guard without MR accept"
  if (tagjobs && window("CI_COMMIT_TAG", n) > 0) print file ": tag rule is when: never"
  if (tagjobs && count("CI_COMMIT_TAG", n) == 0 && !catchall) print file ": tag jobs but workflow admits no tag pipeline"
  if (mrjobs && count(mre, n) == 0 && !catchall) print file ": MR jobs but workflow has no merge_request_event accept"
  if (catchall && !guard && mrjobs && window(mre, n) == 0)
    print file ": read: workflow ends in a bare when: always with no open-MR guard and no MR-event when: never; a push and an MR pipeline both start for one commit unless every job carries the guard itself (GL-FLOW-03, prove it with the GL-FLOW-19 matrix)"
  if ((count(mre, n) > 0 && window(mre, n) == 0) || catchall)
    for (i = 1; i <= nr; i++) print file ":" nrl[i] ": job has no rules under an MR workflow (GL-FLOW-02)"
}
FNR == 1 { jobend(); flush(); file = FILENAME; n = 0; inwf = 0; tagjobs = 0; mrjobs = 0; nr = 0; split("", wl); split("", nrl) }
/^workflow:/ { inwf = 1; next }
/^[^[:space:]#]/ { inwf = 0 }
/^[[:space:]]*#/ { next }
inwf && /[^[:space:]]/ { wl[++n] = $0; next }
/^[^[:space:]#-]/ { jobend(); if ($0 !~ /^(\.|workflow:|stages:|variables:|include:|spec:|default:|image:|services:|cache:|before_script:|after_script:)/) { jn = $0; sub(/:[[:space:]].*$/, "", jn); sub(/:$/, "", jn); jline = FNR; jscript = jrules = 0 } }
jn != "" && /^  (script|run|trigger):/ { jscript = 1 }
jn != "" && /^  (rules|only|except|extends|<<):/ { jrules = 1 }
/CI_COMMIT_TAG|^[[:space:]]+release:/ { tagjobs = 1 }
/merge_request_event/ { mrjobs = 1 }
END { jobend(); flush() }
