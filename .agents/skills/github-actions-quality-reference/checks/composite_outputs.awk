# composite_outputs.awk: GHA-UNIT-05, every output of a composite action has a value:. Block-style outputs: at column 0; the output indent is read from the file. Observed 2026-12-11.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk; gawk, mawk and busybox awk run it.
# Prints FILE:LINE: output NAME has no value   for each output key without a value: child, in a file with 'using: composite'.
# Other action types are skipped. Prints nothing when clean. Reading step: each value: names a step id that exists.
FNR == 1 { flush(); file = FILENAME; inout = 0; oi = 0; composite = 0; buf = "" }
/using:[[:space:]]*['"]?composite/ { composite = 1 }
/^outputs:/ { inout = 1; oi = 0; next }
inout && /^[^[:space:]#]/ { close_out(); inout = 0 }
inout && !/^[[:space:]]*(#|$)/ {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!oi) oi = n
  if (n == oi && $0 ~ /^[[:space:]]*[A-Za-z0-9_-]+:/) {
    close_out()
    key = $0; sub(/^[[:space:]]*/, "", key); sub(/:.*/, "", key)
    kline = FNR; val = ($0 ~ /value:/)
    next
  }
  if (n > oi && $0 ~ /^[[:space:]]+value:/) val = 1
}
END { flush() }
function close_out() {
  if (key != "" && !val) buf = buf file ":" kline ": output " key " has no value\n"
  key = ""
}
function flush() {
  close_out()
  if (composite && buf != "") printf "%s", buf
  buf = ""
}
