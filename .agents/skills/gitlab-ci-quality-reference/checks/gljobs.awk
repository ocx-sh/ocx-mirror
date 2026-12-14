# gljobs.awk: GL-FLOW-01, -21, -23, -26, -27, -29, -31, -32, -33 job-block findings. Observed 2026-12-11.
# Scope: top-level jobs with 2-space indentation, and the retry key of default:. Hidden jobs and the
# other global keys are skipped. It cannot see keys that arrive through extends or !reference, so run it
# on the merged configuration (gitlab-ci-local --preview, or CI Lint include_merged_yaml=true) when a job uses
# them: Gate step 7 does both. A `<<:` merge is seen as a key on the job, not resolved: a trigger finding on such a job
# says to read the anchor, and rules that come through !reference print a read line, never a missing-rule finding.
# Deploy-class means resource_group:, environment:, a Pages job, a run: step that names oci/publish, oci/promote,
# docker/auth, docker-auth or create-gitlab-release or that hands a jobToken, password, project_token or access_token input to a
# function (the function may come from a variable), or a script line that pushes an image (docker, crane, helm, oras, buildah or
# podman push, buildx --push): a registry-push-only job is told to read whether it is a build keyed by SHA or IID (GL-FLOW-29).
# A job that extends a hidden job in a file with a run: job gets a read line: the parent's keys are not seen here, and the merged
# preview is skipped for run: trees (Gate step 7b). A job whose environment: only scopes variables (artifacts, no url:, no
# resource_group:) prints one read line and no deploy findings. A job with only resource_group: (no environment:)
# may be lock-only (GL-FLOW-26): read each such hit; a job that also pushes an image or has release: is not lock-only.
# Usage: awk -f gljobs.awk FILE...   Prints FILE:LINE: JOB: finding, and nothing when clean.
# A job finding names the job header line; a retry or forward finding names the key's own line.
function out(m) { print fn ":" jl ": " job ": " m }
function outk(m) { print fn ":" FNR ": " job ": " m }
function flush(   lock, pub, label, sfx, comp, rp, rv) {
  pub = (isrun && pubhit) || pg || job == "pages" || imgpush
  rp = (imgpush && !(isrun && pubhit) && !pg && !rg && !env && job != "pages") ? " (registry push only: a tag keyed by SHA or IID from an MR build is a build, a tag other pipelines pull is a deploy: read it)" : ""
  rv = (rvar && !guard) ? " (rules test a variable that workflow:rules may set: read workflow:rules)" : ""
  if (job != "" && ext && !pub && !rg && !env) { np++; pend[np] = fn ":" jl ": " job ": read: extends " ext ": the parent may hold the deploy-class keys, which this check does not see (GL-FLOW-26)" }
  label = (env && !rg && !pub && art && !url)
  if (job != "" && job != "default" && label) out("environment: only a label? (artifacts, no url, no resource_group): read it, deploy-class findings withheld (GL-FLOW-26)")
  if (job != "" && job != "default" && actro && !rg && !pub && !pushes) out("environment action verify/access/prepare: a read-only job, read it; interruptible: true is right here (GL-FLOW-26)")
  else if (job != "" && job != "default" && (rg || env || pub) && !label) {
    lock = (rg && !env && !pub && !pushes) ? " (lock-only jobs are exempt)" : ""
    comp = (fn ~ /(^|\/)templates\//) ? " (component: SHOULD, a consumer's rules input may supply it)" : ""
    if (!intf) out("deploy job without interruptible: false" lock rp)
    if (!to) out("deploy job without timeout" lock rp)
    if (rt) out("deploy job with retry")
    if (rref && !guard) out("deploy job whose rules come through !reference: read them (GL-FLOW-29)")
    else if (!guard && !(act && !rg)) out("deploy job without default-branch or tag rule" lock comp rp rv)
    if (env && !rg && !act && !pub) out("environment job without resource_group (read it: a target made per pipeline needs none)")
  }
  if (job != "" && trg) {
    sfx = mrg ? " (a <<: merge may supply it: read the anchor)" : ""
    if (!mir) out("trigger without strategy: mirror" sfx)
    if (!inh) out("trigger without inherit: variables: false or a list" sfx)
  }
}
function drain(   i) { if (frun) for (i = 1; i <= np; i++) print pend[i]; np = 0; frun = 0; split("", pend) }
FNR == 1 { flush(); drain(); job = "" }
/^[^[:space:]#-]/ {
  flush()
  job = ($0 ~ /^["']?(\.|workflow:|stages:|variables:|include:|spec:|image:|services:|cache:)/) ? "" : $0
  sub(/:[[:space:]]*(#.*)?$/, "", job)
  fn = FILENAME; jl = FNR
  rg = env = intf = to = rt = guard = inr = inrules = trg = mir = inh = ininh = act = 0
  mrg = art = url = pg = pushes = rref = isrun = pubhit = imgpush = actro = rvar = 0
  ext = ""
  next
}
job == "" || /^[[:space:]]*#/ { next }
{ ind = match($0, /[^ ]/) - 1 }
ind <= 2 { inr = inrules = ininh = 0 }
/^  (only|except):/ { outk("only/except: write rules: (GL-FLOW-01)") }
/^  resource_group:/ { rg = 1 }
/^  environment:/ { env = 1 }
/^  interruptible:[[:space:]]*false/ { intf = 1 }
/^  timeout:/ { to = 1 }
/^  rules:/ { inrules = 1 }
/^  trigger:/ { trg = 1 }
/^  <<:/ { mrg = 1 }
/^  artifacts:/ { art = 1 }
/^    url:/ { url = 1 }
/^  pages:/ { pg = 1 }
/^  run:/ { isrun = 1; frun = 1 }
/^  extends:/ { ext = $0; sub(/^  extends:[[:space:]]*/, "", ext); sub(/[[:space:]]*#.*$/, "", ext); if (ext == "") ext = "(a list)" }
isrun && /^[[:space:]]+(jobToken|job_token|password|project_token|access_token):/ { pubhit = 1 }
/(docker|crane|helm|oras|buildah|podman)[[:space:]]+push|buildx[^#]*--push([[:space:]]|$)/ { imgpush = 1 }
/(oci\/(publish|promote)|docker\/auth|docker-auth|create-gitlab-release)/ { pubhit = 1 }
/docker[[:space:]]+push|crane[[:space:]]+push|helm[[:space:]]+push|oras[[:space:]]+push|git[[:space:]]+push|^  release:/ { pushes = 1 }
trg && /strategy:[[:space:]]*mirror/ { mir = 1 }
/pipeline_variables:[[:space:]]*true/ { outk("forward: pipeline_variables: true") }
/yaml_variables:[[:space:]]*false/ { outk("forward: yaml_variables: false") }
/action:[[:space:]]*(stop|prepare|verify|access)/ { act = 1 }
/action:[[:space:]]*(prepare|verify|access)/ { actro = 1 }
inrules && /if:[^#]*[$][A-Za-z_]/ && !/CI_(COMMIT|DEFAULT|PIPELINE_SOURCE|MERGE)/ { rvar = 1 }
/^  inherit:/ { ininh = 1 }
ininh && /variables:/ && !/variables:[[:space:]]*true/ { inh = 1 }
(inrules || /^  rules:/) && /!reference/ { rref = 1 }
inrules && /CI_DEFAULT_BRANCH|CI_COMMIT_TAG|CI_COMMIT_REF_PROTECTED|CI_COMMIT_BRANCH[[:space:]]*(==|=~)/ { guard = 1 }
/^  retry:/ { inr = 1; if ($0 !~ /^  retry:[[:space:]]*0[[:space:]]*(#.*)?$/) rt = 1; if ($0 ~ /^  retry:[[:space:]]*[1-9][0-9]*[[:space:]]*(#.*)?$/) outk("bare retry") }
inr && /max:[[:space:]]*[3-9]/ { outk("retry max over 2") }
inr && /stuck_or_timeout_failure/ { outk("retry on stuck_or_timeout_failure: read it (SHOULD only with a job timeout under 60 minutes and a comment that names a stuck start, GL-FLOW-32)") }
inr && /(^|[^a-z_])(always|script_failure|unknown_failure|runner_configuration_error|runner_unsupported|job_execution_timeout|server_timeout_[a-z]+|no_updates_[a-z]+|stuck_pending_[a-z_]+)([^a-z_]|$)/ { outk("retry when value outside the allow-list") }
END { flush(); drain() }
