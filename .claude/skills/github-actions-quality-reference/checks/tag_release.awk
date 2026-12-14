# tag_release.awk: GHA-FLOW-50 and GHA-FLOW-62, a tag-push or release-event workflow that holds a credential verifies ancestry on a full clone before it publishes. Block-style on: only; quoted keys and values ("contents": "write", as cargo-dist writes them) are read, observed 2026-12-11.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk; gawk, mawk and busybox awk run it.
# Prints  FILE: no ancestry                  a push: tags: trigger and no 'merge-base --is-ancestor' anywhere in the file
#         FILE: no full fetch                a push: tags: trigger and no 'fetch-depth: 0' anywhere in the file
#         FILE: no ancestry (release event, release: line R, credential line C)  an on: release: trigger (GHA-FLOW-62, SHOULD) and no 'merge-base --is-ancestor'; read the credential line: a workflow that publishes nothing (opens a PR, moves a tag) is SHOULD
#         FILE: read: tag namespace only     every push: tags: pattern holds a '/' and no digit and no leading v (ciflow/op-benchmark/*): a PR-trigger tag points at an unmerged head, so ancestry cannot hold; read it under GHA-SEC-05, GHA-SEC-06 and GHA-FLOW-53
#         FILE:LINE: fail-open ancestry test any file: the ancestry call followed on the same line, or within two lines, by a '$?' compare with 1, or by '|| true' (exit 128 passes a [ $? -eq 1 ] guard)
# A trigger alone does not print: the file must also hold a credential (id-token: write, a contents, packages, pages, deployments or attestations write scope, write-all, an environment:, or a secrets. expression other than GITHUB_TOKEN).
# An environment: block that sets deployment: false is not a credential. tags-ignore: alone is not a tag trigger.
# Read before grading: an active tag ruleset restricting creation (GHA-FLOW-53) makes the ancestry lines SHOULD; a docs-only push (gh-pages action, no registry, no release asset) is not a FLOW-50 finding.
# A tag-triggered build with root permissions: {} and no secret is quiet. Quiet on 'workflow_dispatch: inputs: tags:' because only the children of on: push: count. Prints nothing when clean.
# Reading step the script cannot do: the publish jobs name the verify job in needs:.
FNR == 1 { flush(); file = FILENAME; inon = 0; inpush = 0; intags = 0; oi = 0; tagged = 0; rel = 0; rell = 0; anc = 0; full = 0; nc = 0; credl = 0; cred2 = 0; envl = 0; ancl = -9; npat = 0; nsn = 0 }
/^("on"|'on'|on):/ { inon = 1; inpush = 0; intags = 0; oi = 0; next }
inon && /^[^[:space:]#]/ { inon = 0; inpush = 0; intags = 0 }
inon && !/^[[:space:]]*(#|$)/ {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!oi) oi = n
  if (n == oi) { intags = 0; inpush = ($0 ~ /^[[:space:]]*["']?push["']?:/); if ($0 ~ /^[[:space:]]*["']?release["']?:/) { rel = 1; rell = FNR } }
  else if (inpush) {
    if ($0 ~ /^[[:space:]]*["']?tags(-ignore)?["']?:/) { ign = ($0 ~ /tags-ignore/); if (!ign) tagged = 1; ti = n; intags = 1; pats($0) }
    else if (intags && (n > ti || $0 ~ /^[[:space:]]*-/)) pats($0)
    else intags = 0
  }
}
/["']?id-token["']?:[[:space:]]*["']?write|["']?(contents|packages|pages|deployments|attestations)["']?:[[:space:]]*["']?write|permissions:[[:space:]]*["']?write-all|^[[:space:]]*["']?environment["']?:|secrets\.[A-Za-z0-9_]+/ {
  if ($0 !~ /secrets\.GITHUB_TOKEN/ || $0 ~ /(write|environment)/) {
    nc++; if (!credl) credl = FNR; else if (!cred2) cred2 = FNR
    if ($0 ~ /^[[:space:]]*["']?environment["']?:[[:space:]]*(#.*)?$/) { envl = FNR; envi = indent($0) }
  }
}
# an environment block that sets deployment: false is not a deployment target (llvm release-asset-audit.yml): it does not count as a credential
envl && FNR > envl && indent($0) > envi && /^[[:space:]]*["']?deployment["']?:[[:space:]]*["']?false/ { nc--; if (credl == envl) { credl = cred2; cred2 = 0 } else if (cred2 == envl) cred2 = 0; envl = 0 }
envl && FNR > envl && !/^[[:space:]]*(#|$)/ && indent($0) <= envi { envl = 0 }
/merge-base --is-ancestor/ { anc = 1; ancl = FNR }
/fetch-depth:[[:space:]]*0([^0-9]|$)/ { full = 1 }
/is-ancestor[^|]*(;|&&)[[:space:]]*\[+[[:space:]]*\$\?/ || /is-ancestor.*\|\|[[:space:]]*true/ { print FILENAME ":" FNR ": fail-open ancestry test"; ancl = -9; next }
FNR - ancl <= 2 && FNR > ancl && /\$\?"?[[:space:]]*(-eq|==?)[[:space:]]*1([^0-9]|$)/ { print FILENAME ":" FNR ": fail-open ancestry test"; ancl = -9 }
END { flush() }
function indent(l) { match(l, /^[[:space:]]*/); return RLENGTH }
function pats(s,   a, k, m, t) {
  sub(/^[[:space:]]*["']?tags(-ignore)?["']?:/, "", s); sub(/[[:space:]]+#.*$/, "", s); sub(/^[[:space:]]*-[[:space:]]*/, "", s)
  gsub(/[][,"']/, " ", s)
  m = split(s, a, /[[:space:]]+/)
  for (k = 1; k <= m; k++) {
    t = a[k]
    if (t == "" || ign) continue
    npat++
    if (index(t, "/") && t !~ /[0-9]/ && t !~ /(^|\/)v/) nsn++
  }
}
function flush() {
  if (file == "" || nc <= 0) return
  if (tagged) {
    if (npat > 0 && nsn == npat) { print file ": read: tag namespace only"; return }
    if (!anc) print file ": no ancestry"
    if (!full) print file ": no full fetch"
  } else if (rel && !anc) print file ": no ancestry (release event, release: line " rell ", credential line " credl ")"
}
