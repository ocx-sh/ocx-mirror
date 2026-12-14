# image_refs.awk: GL-SEC-18, image references that float. Observed 2026-12-11.
# Reads an `image:` value, a `name:` under an `image:` mapping or a `services:` item, and a variables: value whose key holds
# IMAGE or IMG (`CI_IMAGE: "$CI_REGISTRY_IMAGE/x:latest"`). Every other `name:` (artifacts, environment, a release asset, a
# label, a job or step name) is skipped, as is everything under `run:`. A line ends in a class:
#   [MUST]    no tag, or `:latest` (GL-SEC-18); a bare name in a variables: value is not read
#   [SHOULD]  a tag with no digit and no variable (slim, stable, jammy, main): it floats, but the row is MUST for latest and bare only
# A tag that holds a digit or a variable passes: a digit says nothing about whether the tag moves (`debian:12` is rebuilt), so
# the digest of GL-SEC-19 is the only pin. A `@sha256:` reference and a line with $[[ inputs.* ]] are skipped.
# Usage: awk -f image_refs.awk FILE...   Prints FILE:LINE: LINE [CLASS], and nothing when clean.
function judge(v, strict,   t) {
  sub(/[[:space:]]+#.*$/, "", v)
  gsub(/["']/, "", v)
  if (v == "" || v ~ /@sha256:/ || v ~ /\$\[\[/) return
  t = v; sub(/^.*\//, "", t)
  if (t !~ /:/) { if (!strict) cls = "MUST"; else return }
  else {
    sub(/^[^:]*:/, "", t)
    if (t == "latest") cls = "MUST"
    else if (t ~ /[0-9]|\$[{A-Za-z]/) return
    else cls = "SHOULD"
  }
  print FILENAME ":" FNR ": " $0 " [" cls "]"
}
FNR == 1 { run = img = svc = vars = 0 }
/^[[:space:]]*(#|$)/ { next }
{ ind = match($0, /[^ ]/) - 1 }
run && ind <= ri { run = 0 }
img && ind <= ii { img = 0 }
svc && ind <= si { svc = 0 }
vars && ind <= vi { vars = 0 }
/^[[:space:]]*(-[[:space:]]+)?run:[[:space:]]*(#.*)?$/ { run = 1; ri = ind; next }
run { next }
/^[[:space:]]*image:[[:space:]]*(#.*)?$/ { img = 1; ii = ind; next }
/^[[:space:]]*services:[[:space:]]*(#.*)?$/ { svc = 1; si = ind; next }
/^[[:space:]]*variables:[[:space:]]*(#.*)?$/ { vars = 1; vi = ind; next }
{ cls = ""; v = "" }
/^[[:space:]]*(-[[:space:]]+)?image:[[:space:]]+[^[:space:]#]/ { v = $0; sub(/^[[:space:]]*(-[[:space:]]+)?image:[[:space:]]+/, "", v); judge(v, 0); next }
(img || svc) && /^[[:space:]]*(-[[:space:]]+)?name:[[:space:]]+[^[:space:]#]/ { v = $0; sub(/^[[:space:]]*(-[[:space:]]+)?name:[[:space:]]+/, "", v); judge(v, 0); next }
vars && /^[[:space:]]*[A-Z0-9_]*(IMAGE|IMG)[A-Z0-9_]*:[[:space:]]+[^[:space:]#]/ { v = $0; sub(/^[[:space:]]*[A-Z0-9_]+:[[:space:]]+/, "", v); judge(v, 1) }
