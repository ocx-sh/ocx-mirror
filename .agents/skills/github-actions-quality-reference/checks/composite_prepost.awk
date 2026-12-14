# composite_prepost.awk: GHA-UNIT-11, a composite action declares no pre:, post:, pre-if: or post-if:. Reads only the direct children of runs:, so an input named post or pre-if is quiet. Observed 2026-12-11.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk; gawk, mawk and busybox awk run it.
# Prints FILE:LINE: composite action declares KEY   for each direct child of runs: named pre, post, pre-if or post-if,
# in a file with 'using: composite'. Prints nothing when clean.
FNR == 1 { flush(); file = FILENAME; inruns = 0; ri = 0; composite = 0; buf = "" }
/using:[[:space:]]*['"]?composite/ { composite = 1 }
/^runs:/ { inruns = 1; ri = 0; next }
inruns && /^[^[:space:]#]/ { inruns = 0 }
inruns && !/^[[:space:]]*(#|$)/ {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!ri) ri = n
  if (n == ri && $0 ~ /^[[:space:]]*(pre|post)(-if)?:/) {
    k = $0; sub(/^[[:space:]]*/, "", k); sub(/:.*/, "", k)
    buf = buf file ":" FNR ": composite action declares " k "\n"
  }
}
END { flush() }
function flush() {
  if (composite && buf != "") printf "%s", buf
  buf = ""
}
