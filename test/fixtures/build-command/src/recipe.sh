#!/bin/sh
# Fixture build recipe: installs one shell-script binary into the build output.
# The SBOM variant is read from ./sbom-mode (none | cyclonedx | other), a file
# in the source tree, so it does not depend on what env the build leg forwards.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OCX_MIRROR_BUILD_OUTPUT/bin"
cp "$here/hello" "$OCX_MIRROR_BUILD_OUTPUT/bin/fixture-hello"
chmod +x "$OCX_MIRROR_BUILD_OUTPUT/bin/fixture-hello"
case "$(cat "$here/sbom-mode" 2>/dev/null || echo none)" in
cyclonedx)
    printf '%s\n' '{"bomFormat":"CycloneDX","specVersion":"1.5","version":1,"components":[{"type":"application","name":"fixture-hello","version":"1.0.0"}]}' >"$OCX_MIRROR_BUILD_SBOM"
    ;;
other)
    printf '%s\n' '{"spdxVersion":"SPDX-2.3","name":"not-cyclonedx"}' >"$OCX_MIRROR_BUILD_SBOM"
    ;;
esac
