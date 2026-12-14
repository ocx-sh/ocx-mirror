# include_ref.awk: GL-CAT-13, a `project:` list item with no `ref:`. An omitted ref is the other project's HEAD.
# Scope: list items (`- project: ...`) of include: and needs:. A `trigger:` job's `project:` key is not a list item and is skipped.
# A ref that is neither a 40-hex SHA nor refs/tags/ is a separate check: see the GL-CAT-13 block.
# Usage: awk -f include_ref.awk FILE...   Prints FILE:LINE: project: NAME has no ref:, and nothing when clean.
function flush() { if (proj != "" && !hasref) print file ":" pl ": project: " pname " has no ref:"; proj = ""; hasref = 0 }
FNR == 1 { flush(); file = FILENAME }
/^[[:space:]]*#/ { next }
/^[^[:space:]-]/ { flush(); next }
/^[[:space:]]*-[[:space:]]/ { flush() }
/^[[:space:]]*-[[:space:]]+project:/ { proj = 1; pl = FNR; pname = $0; sub(/^.*project:[[:space:]]*/, "", pname); next }
proj && /^[[:space:]]+ref:/ { hasref = 1 }
END { flush() }
