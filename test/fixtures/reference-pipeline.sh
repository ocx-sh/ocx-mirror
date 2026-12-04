#!/usr/bin/env bash
# Runs as the publishing user. as_build runs one unit as BUILD_USER with a fresh HOME (S21).
# The acceptance harness sets BUILD_USER="" (same user, no sudo) and HOST_LABELS to its fixture labels.
set -uo pipefail
HOST_LABELS=${HOST_LABELS:?set to this host runner labels, space-separated}
BUILD_USER=${BUILD_USER-ocx-build}
BUILD_PATH=${BUILD_PATH-/usr/local/bin:/usr/bin:/bin}  # must hold ocx, ocx-mirror, jq, rustup and its proxies
BUILD_ENV=()  # operator-owned NAME=VALUE pairs: proxy, CA, RUSTUP_DIST_SERVER, the cargo read token
as_build() {
  [ -z "$BUILD_USER" ] && { "$@"; return; }
  local home rc=0
  home=$(sudo -u "$BUILD_USER" mktemp -d) || return 1
  [ -z "${CARGO_SEED-}" ] || sudo -u "$BUILD_USER" cp -R "$CARGO_SEED" "$home/.cargo" || return 1
  sudo -u "$BUILD_USER" env -i PATH="$BUILD_PATH" HOME="$home" CARGO_HOME="$home/.cargo" \
    RUSTUP_HOME="$home/.rustup" ${BUILD_ENV[@]+"${BUILD_ENV[@]}"} "$@" || rc=$?
  sudo -u "$BUILD_USER" rm -rf "$home"
  return "$rc"
}

rm -f plan.json   # the previous run left it read-only
ocx-mirror package pipeline plan --format json > plan.json || exit $?
has_new=$(jq -r .has_new plan.json) || exit 65   # a failed jq is not "nothing new"
case $has_new in true) ;; false) exit 0 ;; *) exit 65 ;; esac
# Rule 5: refuse a requires value this script does not implement. It implements `toolchain` (rule 9).
jq -e '[.versions[] | select(((.build.requires // []) - ["toolchain"]) | length > 0)] | length == 0' \
  plan.json >/dev/null || exit 65
# Rules 1 and 2: this host must carry every build-host and test-host label of every planned platform.
missing=$(jq -r --arg have "$HOST_LABELS" '. as $doc | ($have | split(" ")) as $h
  | [$doc.versions[] | select(.kind != "metadata-drift") | .platforms[]] | unique[] as $p
  | ($doc.legs[$p].runner + ($doc.legs[$p].build.runner // []))[] | select(IN($h[]) | not)
  | "\($p) needs runner label \(.)"' plan.json) || exit 65
[ -z "$missing" ] || { printf '%s\n' "$missing" >&2; exit 64; }
PLAN_SHA256=$(sha256sum plan.json) || exit 1; PLAN_SHA256=${PLAN_SHA256%% *}
[[ $PLAN_SHA256 =~ ^[0-9a-f]{64}$ ]] || exit 1; chmod 0444 plan.json   # taken before any unit (S21)
# Units write under OUT. The build user owns OUT and has no write access to this directory, which holds plan.json.
# A failed prepare writes nothing, so a bundle left by an earlier run would otherwise be pushed.
if [ -z "$BUILD_USER" ]; then OUT=$PWD
else OUT=$(as_build sh -c 'd=$(mktemp -d) && chmod 755 "$d" && printf %s "$d"') || exit 1; fi
as_build sh -c 'cd "$1" && rm -rf work/* bundles/* sbom/* junit/* && mkdir -p work bundles sbom junit' _ "$OUT" \
  || exit 1

rc=0
units=$(jq -r '. as $doc | $doc.versions[] | select(.kind != "metadata-drift") | . as $e
  | if .build then (.platforms[] as $p | $doc.legs[$p].build.toolchain as $t
      | [$e.version, $p, ($t.project // ""),
         (if $t then (["default"] + ($t.groups - ["default"]) | join(",")) else "" end)])
    else [$e.version, "", "", ""] end | @tsv' plan.json) || exit 65   # a failed jq must not skip every unit
# Rule 1: one prepare per fetch entry, one per (entry with build, platform). Empty fields only trail.
while IFS=$'\t' read -r v p project groups; do
  [ -n "$v" ] || continue
  set -- ocx-mirror package pipeline prepare --plan plan.json --version "$v" ${p:+--platform "$p"} \
    --work-dir "$OUT/work" --bundles-dir "$OUT/bundles"
  [ -z "$project" ] || set -- ocx --project "$project" exec -g "$groups" -- "$@"   # rule 9
  as_build "$@" || rc=1                         # keep going: push reports what is missing
done <<<"$units"
# Rule 8: one SBOM run per entry with sbom_command, after every prepare of V, failed ones included.
sbom_versions=$(jq -r '.versions[] | select(.sbom_command) | .version' plan.json) || exit 65
sbom_args=()
for v in $sbom_versions; do
  as_build ocx-mirror package pipeline sbom --plan plan.json --version "$v" \
    --bundles-dir "$OUT/bundles" --out-dir "$OUT/sbom" || rc=1
  sbom_args=(--sbom-dir "$OUT/sbom")
done
as_build ./run-tests.sh plan.json "$OUT/bundles" "$OUT/junit" || rc=1   # operator-owned until `pipeline test`
# Rule 3: push runs after every prepare, sbom and test run, failed ones included.
ocx-mirror package pipeline push --plan plan.json --plan-sha256 "$PLAN_SHA256" \
  --bundles-dir "$OUT/bundles" --junit-dir "$OUT/junit" ${sbom_args[@]+"${sbom_args[@]}"} \
  --write-summary run-summary.json
push_rc=$?
[ "$OUT" = "$PWD" ] || as_build rm -rf "$OUT"
exit $(( push_rc != 0 ? push_rc : rc ))
