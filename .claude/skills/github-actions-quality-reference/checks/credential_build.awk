# credential_build.awk: GHA-TOK-02, a build, install or test command inside a job that holds a credential. Block-style YAML only (quoted keys and values read); the job indent is read from the first key under jobs:. Observed 2026-12-11 under gawk, mawk and busybox awk.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk.
# A job holds a credential when its own permissions: block grants id-token: write or a contents, packages, pages, deployments or attestations write, or it names an environment:, or (no permissions block of its own) the workflow root grants such a scope.
# Prints FILE:LINE: job NAME (credential at line C): COMMAND   for each build, install or test command line inside such a job (npm ci/install, pnpm, yarn, pip install, uv sync, cargo build/test, go build/test, make, gradle, mvn, dotnet build/test, npx). Reading step the script cannot do: whether the command runs after the credential is in scope, and whether a reusable call hides the build.
# Prints nothing when no credential job holds a build command.
FNR == 1 { flushjob(); file = FILENAME; injobs = 0; ji = 0; rootcred = 0; inroot = 0; job = "" }
/^["']?permissions["']?:/ { inroot = 1; if ($0 ~ /write-all|["']?(id-token|contents|packages|pages|deployments|attestations)["']?:[[:space:]]*["']?write/) rootcred = 1; next }
inroot && /^[[:space:]]+["']?[A-Za-z-]+["']?:/ { if ($0 ~ /["']?(id-token|contents|packages|pages|deployments|attestations)["']?:[[:space:]]*["']?write/) rootcred = 1; next }
/^[^[:space:]#]/ { inroot = 0 }
/^jobs:/ { injobs = 1; ji = 0; next }
injobs && /^[^[:space:]#]/ { flushjob(); injobs = 0 }
injobs && /^[[:space:]]*(#|$)/ { next }
injobs {
  match($0, /^[[:space:]]*/); n = RLENGTH
  if (!ji) ji = n
  if (n == ji && $0 ~ /^[[:space:]]*[A-Za-z0-9_-]+:/) {
    flushjob()
    job = $0; sub(/^[[:space:]]*/, "", job); sub(/:.*/, "", job)
    hasperm = 0; cred = 0; credl = 0; nb = 0; next
  }
  if (job == "") next
  if ($0 ~ /^[[:space:]]*["']?permissions["']?:/) hasperm = 1
  if ($0 ~ /["']?(id-token|contents|packages|pages|deployments|attestations)["']?:[[:space:]]*["']?write|permissions:[[:space:]]*["']?write-all|^[[:space:]]*["']?environment["']?:/ && !credl) { cred = 1; credl = FNR }
  if ($0 ~ /npm (ci|install)|pnpm |yarn |pip install|uv sync|cargo (build|test)|go (build|test)|gradle|mvn |dotnet (build|test)|actions\/cache@|rust-cache@|(run:[[:space:]]*|[|&;(][[:space:]]*|^[[:space:]]+(-[[:space:]]+)?)(make|npx)([[:space:]]|$)/ && $0 !~ /^[[:space:]]*#/) { nb++; bl[nb] = FNR; bt[nb] = $0 }
}
END { flushjob() }
function flushjob(   i, t) {
  if (job != "" && nb > 0 && (cred || (!hasperm && rootcred))) {
    if (!cred) credl = 0
    for (i = 1; i <= nb; i++) { t = bt[i]; sub(/^[[:space:]]*(-[[:space:]]+)?/, "", t); print file ":" bl[i] ": job " job " (credential " (credl ? "at line " credl : "inherited from the root") "): " t }
  }
  job = ""; nb = 0
}
