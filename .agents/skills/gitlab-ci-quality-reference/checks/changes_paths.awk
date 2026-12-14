# changes_paths.awk: GL-FLOW-08 changes: path hygiene. Observed 2026-12-11: 5 of 5 planted wrong items, silent on the twin.
# Scope: items of changes: blocks, inline lists and paths: lists. It skips script lines and
# artifacts:paths. An unquoted leading * is also a YAML parse error in the file.
# Usage: awk -f changes_paths.awk FILE...   Prints FILE:LINE: ITEM, and nothing when clean.
BEGIN { bad = "(^|[[:space:]\"[,-])\\./|//|/\"?[[:space:]]*$|-[[:space:]]+\\*" }
FNR == 1 { f = 0 }
/changes:/ {
  f = 1
  if ($0 ~ /\[/ && $0 ~ bad) print FILENAME ":" FNR ": " $0
  next
}
f && /^[[:space:]]*(paths|compare_to):/ { next }
f && /^[[:space:]]*-[[:space:]]/ && !/:[[:space:]]/ {
  if ($0 ~ bad) print FILENAME ":" FNR ": " $0
  next
}
{ f = 0 }
