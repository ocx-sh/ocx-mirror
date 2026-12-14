# func_exec_inject.awk: GL-FUNC-05, exec commands. A command: that holds a -c style shell flag and a ${{ }}.
# Observed 2026-12-11 on a planted fixture. Flow and block-list forms both count.
# Scope: command: keys of func.yml and run: steps. A non-shell -c flag with argv input is a false hit: read each hit.
# Usage: awk -f func_exec_inject.awk FILE...   Prints FILE:LINE: finding, and nothing when clean.
function flush() { if (c && s && e) print f ":" l ": exec command runs a shell with ${{ }}" }
FNR == 1 { flush(); c = 0 }
{ i = match($0, /[^ ]/) }
c && /[^ ]/ && i <= ci { flush(); c = 0 }
/^[[:space:]]*(-[[:space:]]+)?command:/ { c = 1; ci = match($0, /[^ -]/); l = FNR; f = FILENAME; s = 0; e = 0 }
c && /(^|[^A-Za-z0-9_-])-[a-z]*c([^A-Za-z0-9_]|$)/ { s = 1 }
c && /\$\{\{/ { e = 1 }
END { flush() }
