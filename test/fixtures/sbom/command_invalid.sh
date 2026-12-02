#!/bin/sh
# SBOM command fixture: succeeds and writes a document that is not CycloneDX.
printf '{"hello":"world"}\n' > "$OCX_MIRROR_SBOM_OUTPUT"
