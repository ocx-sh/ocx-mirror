# include_vars.awk: GL-FLOW-17 variables that include: cannot expand. Observed 2026-12-11: red on a planted
# project: $MYVAR, and 2 reads left on a real component repository where a bare grep left 135.
# Scope: top-level include: blocks only. It drops the include-time variables the rule lists, CI_COMMIT_SHA
# inside component:, and $[[ inputs ]] interpolation. Read each remaining hit.
# Usage: awk -f include_vars.awk FILE...   Prints FILE:LINE: LINE, and nothing when clean.
BEGIN {
  want = "(local|project|remote|file|ref|component):[^#]*\\$"
  ok = "\\$\\{?(CI_PROJECT_[A-Z_]+|CI_COMMIT_REF_NAME|CI_PIPELINE_SOURCE|CI_PIPELINE_TRIGGERED|CI_SERVER_FQDN)([^A-Za-z0-9_]|$)"
  okc = "component:.*CI_COMMIT_SHA"
  oki = "\\$\\[\\["
}
FNR == 1 { f = 0 }
/^include:/ { f = 1; next }
/^[^[:space:]#]/ { f = 0 }
f && $0 ~ want && $0 !~ ok && $0 !~ okc && $0 !~ oki { print FILENAME ":" FNR ": " $0 }
