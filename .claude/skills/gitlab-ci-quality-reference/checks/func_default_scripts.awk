# func_default_scripts.awk: GL-FUNC-04, top level and default:. A file holds a run: job and a top-level or
# default: before_script or after_script, which the server accepts and Runner 19.6.2 skips without a warning.
# Observed 2026-12-11: exactly the five files the server accepts and the runner skips, under gawk and mawk.
# Scope: file level. Read each hit: it is a false hit when those scripts serve only classic jobs.
# Usage: awk -f func_default_scripts.awk FILE...   Prints FILE: finding, and nothing when clean.
function flush() { if (file != "" && r && b) print file ": run: job beside a top-level or default: before_script or after_script" }
FNR == 1 { flush(); r = 0; b = 0; d = 0; file = FILENAME }
/^default:/ { d = 1; next }
/^[^ #]/ { d = 0 }
/^[[:space:]]+run:/ { r = 1 }
d && /^[[:space:]]+(before|after)_script:/ { b = 1 }
/^(before|after)_script:/ { b = 1 }
END { flush() }
