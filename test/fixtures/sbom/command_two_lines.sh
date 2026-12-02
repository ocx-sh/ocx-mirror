#!/bin/sh
# SBOM command fixture: two stderr lines, then fails. The decisive line is the last.
echo "progress: building the generator" >&2
echo "decisive: the generator failed here" >&2
exit 1
