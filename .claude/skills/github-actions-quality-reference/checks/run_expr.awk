# run_expr.awk: GHA-SEC-01, every ${{ }} expression inside an executable body: a run: body (block or same line) or an actions/github-script script: body, in a workflow or an action.yml. Observed 2026-12-11 under gawk, mawk and busybox awk.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk. Block-style YAML only.
# Prints FILE:LINE: EXPR   for each expression except platform values (github.sha, run_id, run_number, run_attempt, repository, repository_owner, event_name, workspace, action_path, server_url; runner.*; matrix.os; job.status; steps.X.outcome and conclusion; numeric *.number and *.id; github.event.number; the boolean github.event.pull_request.head.repo.fork; a ternary COND && 'literal' || 'literal' whose two arms are quoted literals).
# Each hit is read and classified (Trust Classes): attacker or collaborator class is the finding; a workflow-derived value passes only when its producer is a literal or validated. Key lines (name:, if:, env:, with:, runs-on:) are never printed, so the list is the injection surface, not the whole file.
# Each hit carries a class tag, and the hits of one file print in this order: [event] (github.event.*, head_ref, ref_name, ref, actor), [input] (inputs.*), [output] (steps.*, needs.*), [other], [secret] (secrets.*), [env] (env.*, vars.*), [matrix]. A matrix.* hit prints only when the file's matrix: block holds a ${{ }} or fromJSON value; a literal matrix prints one count line instead (every value is a literal the author wrote).
# Limit: an expression split across lines is not seen. Prints nothing when no executable body holds an expression.
FNR == 1 { flush(); file = FILENAME; inb = 0; inmat = 0; dyn = 0; nl = 0; split("", hit); split("", cnt); nm = 0 }
END { flush() }
!/^[[:space:]]*(#|$)/ { match($0, /^[[:space:]]*(-[[:space:]]+)?/); if (inmat && RLENGTH <= mi) inmat = 0; if ($0 ~ /^[[:space:]]*["']?matrix["']?:/) { inmat = 1; mi = RLENGTH; if ($0 ~ /\$\{\{|fromJSON/) dyn = 1 } else if (inmat && $0 ~ /\$\{\{|fromJSON/) dyn = 1 }
inb && $0 !~ /^[[:space:]]*$/ { match($0, /^[[:space:]]*/); if (RLENGTH <= ki) inb = 0 }
!inb && /^[[:space:]]*(-[[:space:]]+)?(run|script):/ {
  match($0, /^[[:space:]]*(-[[:space:]]+)?/); ki = RLENGTH
  rest = $0; sub(/^[[:space:]]*(-[[:space:]]+)?(run|script):[[:space:]]*/, "", rest)
  if (rest ~ /^[|>][-+0-9]*[[:space:]]*(#.*)?$/ || rest == "") { inb = 1; next }
  scan($0); next
}
inb { scan($0) }
function scan(line,   s, e) {
  s = line
  while (match(s, /\$\{\{[^}]*\}\}/)) {
    e = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
    if (e ~ /^\$\{\{[[:space:]]*(github\.(sha|run_id|run_number|run_attempt|repository|repository_owner|event_name|workspace|action_path|server_url)|runner\.[a-z_]+|matrix\.os|job\.status|steps\.[A-Za-z0-9_-]+\.(outcome|conclusion)|github\.event\.[a-z_]+\.(number|id)|github\.event\.number|github\.event\.pull_request\.head\.repo\.fork)[[:space:]]*\}\}$/) continue
    if (e ~ /^\$\{\{.*&&[[:space:]]*'[^']*'[[:space:]]*\|\|[[:space:]]*'[^']*'[[:space:]]*\}\}$/) continue
    cl = "other"
    if (e ~ /^\$\{\{[^}]*github\.(event\.|head_ref|ref([^A-Za-z_]|$)|ref_name|actor|triggering_actor)/) cl = "event"
    else if (e ~ /^\$\{\{[^}]*inputs\./) cl = "input"
    else if (e ~ /^\$\{\{[^}]*(steps|needs)\./) cl = "output"
    else if (e ~ /^\$\{\{[^}]*secrets\./) cl = "secret"
    else if (e ~ /^\$\{\{[^}]*(env|vars)\./) cl = "env"
    else if (e ~ /^\$\{\{[^}]*matrix\./) cl = "matrix"
    if (cl == "matrix") nm++
    nl++; hl[nl] = FILENAME ":" FNR ": [" cl "] " e; hc[nl] = cl
  }
}
function flush(   i, j, c, order) {
  if (file == "") return
  split("event input output other secret env matrix", order, " ")
  for (j = 1; j <= 7; j++) for (i = 1; i <= nl; i++) {
    c = hc[i]; if (c != order[j]) continue
    if (c == "matrix" && !dyn) continue
    print hl[i]
  }
  if (nm && !dyn) print file ": " nm " matrix.* expression(s) in run bodies; the matrix values are literals (read none)"
  nl = 0; nm = 0
}
