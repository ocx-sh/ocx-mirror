#!/bin/sh
# SBOM command fixture: writes a valid CycloneDX 1.6 document to
# $OCX_MIRROR_SBOM_OUTPUT whose `metadata.properties` record what the command
# could see (the six OCX_MIRROR_SBOM_* variables, HOME, any secret-looking
# variable name, the working directory). Test-only; never run outside pytest.
set -eu

# Names, never values, of the variables a command must not see.
leaked=$(env | cut -d= -f1 | grep -E '^(GITHUB_TOKEN|OCX_AUTH_.*|SENTINEL_.*)$' | tr '\n' ',' || true)

# JSON-escape the value: a Windows path carries backslashes.
prop() { printf '{"name":"probe:%s","value":"%s"}' "$1" "$(printf '%s' "$2" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
# `$PWD` is a POSIX path under MSYS; `cygpath -m` is the Windows spelling (absent elsewhere).
cwd=$(cygpath -m "$PWD" 2>/dev/null || printf '%s' "$PWD")
val() { eval "printf '%s' \"\${$1-<unset>}\""; }

{
  printf '{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,'
  printf '"metadata":{"component":{"type":"application","name":"command-fixture"},"properties":['
  prop content "$(val OCX_MIRROR_SBOM_CONTENT)"; printf ','
  prop output "$(val OCX_MIRROR_SBOM_OUTPUT)"; printf ','
  prop package "$(val OCX_MIRROR_SBOM_PACKAGE)"; printf ','
  prop version "$(val OCX_MIRROR_SBOM_VERSION)"; printf ','
  prop platform "$(val OCX_MIRROR_SBOM_PLATFORM)"; printf ','
  prop lock "$(val OCX_MIRROR_SBOM_LOCK)"; printf ','
  prop home "$(val HOME)"; printf ','
  prop cwd "$cwd"; printf ','
  prop output-existed-before "$([ -e "$OCX_MIRROR_SBOM_OUTPUT" ] && echo yes || echo no)"; printf ','
  prop leaked "$leaked"
  printf ']}}\n'
} > "$OCX_MIRROR_SBOM_OUTPUT.tmp"
mv "$OCX_MIRROR_SBOM_OUTPUT.tmp" "$OCX_MIRROR_SBOM_OUTPUT"
