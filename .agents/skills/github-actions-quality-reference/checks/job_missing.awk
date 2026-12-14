# job_missing.awk: GHA-FLOW-12 and GHA-FLOW-28, every job that has runs-on: and lacks one job-level key (timeout-minutes by default). Block-style YAML only; the job indent is read from the first key under jobs:, so 2- and 4-space files both work. Observed 2026-12-11.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk; gawk, mawk and busybox awk run it.
# KEY (environment, default timeout-minutes) names the job-level key to require.
# Prints FILE:LINE: job NAME has runs-on: and no KEY   for each job with a direct runs-on: and no direct KEY (a job that only uses: a reusable workflow has no runs-on: and is not printed).
# Limit: a runs-on: written as a flow mapping on the job key's own line is not seen. Prints nothing when every runner job carries the key.
BEGIN { K = ENVIRON["KEY"]; if (K == "") K = "timeout-minutes" }
FNR == 1 { flushjob(); injobs = 0; ji = 0 }
/^jobs:/ { injobs = 1; ji = 0; next }
injobs && /^[^[:space:]#]/ { flushjob(); injobs = 0 }
injobs && /^[[:space:]]*(#|$)/ { next }
injobs {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!ji) ji = n
  if (n == ji && $0 ~ /^[[:space:]]*[A-Za-z0-9_-]+:/) {
    flushjob()
    job = $0; sub(/^[[:space:]]*/, "", job); sub(/:.*/, "", job)
    jfile = FILENAME; jline = FNR; ro = 0; hk = 0; ci = 0
    next
  }
  if (job != "" && n > ji) {
    if (!ci) ci = n
    if (n == ci) {
      if ($0 ~ /^[[:space:]]*runs-on:/) ro = 1
      if ($0 ~ ("^[[:space:]]*" K ":")) hk = 1
    }
  }
}
END { flushjob() }
function flushjob() {
  if (job != "" && ro && !hk) print jfile ":" jline ": job " job " has runs-on: and no " K
  job = ""
}
