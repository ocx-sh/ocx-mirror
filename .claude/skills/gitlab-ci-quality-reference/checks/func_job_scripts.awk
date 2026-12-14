# func_job_scripts.awk: GL-FUNC-04, job level. A job holds run: and script:, before_script: or after_script:.
# The server rejects this at pipeline creation and the JSON schema accepts it. Observed 2026-12-11 on a planted fixture.
# Scope: top-level jobs with 2-space indentation. Read each hit.
# Usage: awk -f func_job_scripts.awk FILE...   Prints FILE:LINE: JOB: finding, and nothing when clean.
FNR == 1 { job = ""; r = s = p = 0 }
/^[^ #-][^:]*:/ { job = $0; sub(/:[[:space:]]*(#.*)?$/, "", job); jl = FNR; r = s = p = 0 }
/^  run:/ { r = 1 }
/^  (before_|after_)?script:/ { s = 1 }
r && s && !p { print FILENAME ":" jl ": " job ": run: with a job-level script"; p = 1 }
