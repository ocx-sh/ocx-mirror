# job_permissions.awk: GHA-TOK-01 and GHA-AGENT-05, every job carries its own permissions block. Block-style YAML only (quoted keys and values, as cargo-dist writes them, are read); the job indent is read from the first key under jobs:, so 2- and 4-space files both work. Observed 2026-12-11.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk; gawk, mawk and busybox awk run it.
# Prints FILE:LINE: job NAME has no permissions block; root grant: CLASS -> MUST|SHOULD   for each job with no direct permissions: key
# (reusable-workflow call jobs included). CLASS is the workflow's root grant: absent, none ({}), read (only read scopes or read-all) or write (any write scope, id-token: write or write-all).
# MUST when the root is absent or write, because the job inherits it (or the repository default). SHOULD when the root is none or read, because the job inherits nothing or read.
# Prints FILE: root permissions absent, every job has a block -> SHOULD   when the root block is absent and no job lacks one (zizmor excessive-permissions names it; GHA-TOK-01 wants permissions: {} at the root).
# Two cases print SHOULD where the root would read MUST. A file with ONE job and a root write that holds no credential scope (issues, pull-requests, statuses...: root and job are one block, GHA-TOK-01 style fix: move the block to the job, root {}); a file whose on: holds only workflow_call and has no root block (the called workflow gets the caller job's token, capped by the caller, GHA-UNIT-07).
# Order: every MUST line first, then at most 3 SHOULD lines per file, then one "N more SHOULD jobs" line (84 SHOULD lines under a read root drowned the MUST lines).
# Prints nothing when every job has a block and the root is set.
FNR == 1 { flush(); file = FILENAME; injobs = 0; ji = 0; root = "absent"; inroot = 0; n_p = 0; n_j = 0; rcred = 0; inon = 0; oi = 0; ntrig = 0; wc = 0 }
/^["']?on["']?:/ {
  v = $0; sub(/^["']?on["']?:[[:space:]]*/, "", v); sub(/[[:space:]]*#.*$/, "", v); inon = 1; oi = 0
  if (v != "") { gsub(/[][,"']/, " ", v); m = split(v, tr, /[[:space:]]+/); for (i = 1; i <= m; i++) if (tr[i] != "") { ntrig++; if (tr[i] == "workflow_call") wc = 1 } }
  next
}
inon && /^[^[:space:]#]/ { inon = 0 }
inon && !/^[[:space:]]*(#|$)/ {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!oi) oi = n
  if (n == oi && $0 ~ /^[[:space:]]*["']?[A-Za-z_]+["']?:/) { k = $0; sub(/^[[:space:]]*["']?/, "", k); sub(/["']?:.*$/, "", k); ntrig++; if (k == "workflow_call") wc = 1 }
}
/^["']?permissions["']?:/ {
  v = $0; sub(/^["']?permissions["']?:[[:space:]]*/, "", v); sub(/[[:space:]]*#.*$/, "", v)
  inroot = 0
  if (v ~ /^\{[[:space:]]*\}$/) root = "none"
  else if (v == "read-all") root = "read"
  else if (v == "write-all") { root = "write"; rcred = 1 }
  else if (v == "") { root = "none"; inroot = 1 }
  else root = "write"
  next
}
inroot && /^[[:space:]]+["']?[A-Za-z-]+["']?:/ { if ($0 ~ /:[[:space:]]*["']?write/) { root = "write"; if ($0 ~ /(id-token|contents|packages|pages|deployments|attestations)["']?:/) rcred = 1 } else if ($0 ~ /:[[:space:]]*["']?read/ && root == "none") root = "read"; next }
/^[^[:space:]#]/ { inroot = 0 }
/^jobs:/ { injobs = 1; ji = 0; next }
injobs && /^[^[:space:]#]/ { flushjob(); injobs = 0 }
injobs && /^[[:space:]]*(#|$)/ { next }
injobs {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!ji) ji = n
  if (n == ji && $0 ~ /^[[:space:]]*[A-Za-z0-9_-]+:/) {
    flushjob()
    job = $0; sub(/^[[:space:]]*/, "", job); sub(/:.*/, "", job)
    jline = FNR; has = 0; ci = 0
    next
  }
  if (job != "" && n > ji) {
    if (!ci) ci = n
    if (n == ci && $0 ~ /^[[:space:]]*["']?permissions["']?:/) has = 1
  }
}
END { flush() }
function flushjob() {
  if (job != "") n_j++
  if (job != "" && !has) { n_p++; p_line[n_p] = jline; p_job[n_p] = job }
  job = ""
}
function flush(   i, sev, nsh, shown) {
  flushjob()
  sev = (root == "absent" || root == "write") ? "MUST" : "SHOULD"
  note = ""
  if (root == "write" && n_j == 1 && !rcred) { sev = "SHOULD"; note = " (single job, no credential scope: move the block to the job, root {})" }
  if (root == "absent" && wc && ntrig == 1) { sev = "SHOULD"; note = " (workflow_call only: inherits the caller's ceiling, GHA-UNIT-07)" }
  if (sev == "MUST") for (i = 1; i <= n_p; i++) print file ":" p_line[i] ": job " p_job[i] " has no permissions block; root grant: " root " -> MUST"
  else {
    for (i = 1; i <= n_p && i <= 3; i++) print file ":" p_line[i] ": job " p_job[i] " has no permissions block; root grant: " root note " -> SHOULD"
    if (n_p > 3) print file ": " n_p - 3 " more jobs without a permissions block, same SHOULD (root grant: " root ")"
  }
  if (root == "absent" && n_j > 0 && n_p == 0) print file ": root permissions absent, every job has a block -> SHOULD"
  n_p = 0
}
