#!/bin/sh
# SBOM command fixture: fails unless OCX_MIRROR_SBOM_LOCK opens from this
# process's cwd, then writes a valid document.
cat "$OCX_MIRROR_SBOM_LOCK" > /dev/null || {
    echo "cannot read lock $OCX_MIRROR_SBOM_LOCK" >&2
    exit 1
}
printf '%s' '{"bomFormat":"CycloneDX","specVersion":"1.6","version":1}' > "$OCX_MIRROR_SBOM_OUTPUT"
