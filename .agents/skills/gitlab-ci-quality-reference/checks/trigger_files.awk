# trigger_files.awk: GL-FLOW-22, the child files a trigger: job reaches. Prints each trigger: line and the .yml or .yaml
# lines inside its block, so an `include: local:` of the root file is not listed.
# Usage: awk -f trigger_files.awk FILE...   Prints FILE:LINE: LINE.
FNR == 1 { t = 0 }
/^[[:space:]]*#/ { next }
t && /[^[:space:]]/ && match($0, /[^ ]/) <= ti { t = 0 }
/^[[:space:]]+trigger:/ { t = 1; ti = match($0, /[^ ]/); print FILENAME ":" FNR ": " $0; next }
t && /\.ya?ml/ { print FILENAME ":" FNR ": " $0 }
