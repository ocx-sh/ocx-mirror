# input_script.awk: GL-INPUT-04, inputs inside script bodies. `$[[ inputs.x ]]` is replaced as text before the shell starts.
# Scope: the body of a script:, before_script: or after_script: key (list items and block scalars), so a service name,
# a cache key, a rules entry or an artifact path is never listed. A key whose whole value is one interpolation
# (`before_script: $[[ inputs.hook ]]`) is a script hook the consumer fills with its own script: read it, it is not listed.
# Read each hit against the input's header: it needs a non-string type, options or an anchored regex.
# Usage: awk -f input_script.awk FILE...   Prints FILE:LINE: LINE, and nothing when clean.
FNR == 1 { b = 0 }
{ i = match($0, /[^ ]/) }
b && $0 ~ /[^ ]/ && i <= si { b = 0 }
/^[[:space:]]*(-[[:space:]]+)?(before_|after_)?script:/ {
  b = 1; si = match($0, /[^ -]/)
  if ($0 ~ /script:[[:space:]]*\$\[\[[^]]*\]\][[:space:]]*(#.*)?$/) next
}
b && /\$\[\[[[:space:]]*inputs\./ { print FILENAME ":" FNR ": " $0 }
