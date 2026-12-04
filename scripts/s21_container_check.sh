#!/usr/bin/env bash
# Proves the S21 single-host checklist on the reference pipeline script: runs the acceptance module in an
# Ubuntu container that has the user `ocx-build`, with `OCX_TEST_BUILD_USER` set, so every unit runs as that user.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
mirror=${OCX_MIRROR_COMMAND:-$root/test/bin/ocx-mirror}
ocx=${OCX_COMMAND:-$root/.ocx/toolchain/links/default/ocx/content/bin/ocx}
zot=${OCX_TEST_ZOT:-$root/.ocx/toolchain/links/default/zot/content/zot}
cosign=${OCX_TEST_COSIGN:-$root/.ocx/toolchain/links/default/cosign/content/cosign}
tmp=$(mktemp -d "${TMPDIR:-/var/tmp}/s21.XXXXXX")   # outside any git repository
trap 'rm -rf "$tmp"' EXIT
chmod 755 "$tmp"
cat > "$tmp/Dockerfile" <<'D'
FROM ubuntu:24.04
ARG PUB_UID
RUN apt-get update && apt-get install -y --no-install-recommends sudo jq ca-certificates && rm -rf /var/lib/apt/lists/* \
 && (userdel -r ubuntu || true) && useradd -m -u 1001 ocx-build && useradd -m -u "$PUB_UID" pub \
 && echo 'pub ALL=(ocx-build) NOPASSWD:ALL' > /etc/sudoers.d/pub
D
docker build -q -t ocx-mirror-s21 --build-arg "PUB_UID=$(id -u)" "$tmp" >/dev/null
docker run --rm --user "$(id -u):$(id -g)" -e HOME="$HOME" -e OCX_TEST_BUILD_USER=ocx-build \
  -e PYTHONDONTWRITEBYTECODE=1 -e OCX_COMMAND="$ocx" -e OCX_MIRROR_COMMAND="$mirror" -e OCX_TEST_ZOT="$zot" -e OCX_TEST_NO_DOCKER=1 -e OCX_TEST_COSIGN="$cosign" -e TMPDIR=/s21tmp -v "$HOME:$HOME:ro" -v "$tmp:/s21tmp" -w "$root/test" \
  ocx-mirror-s21 sh -c 'mkdir -p /s21tmp/run && .venv/bin/python -m pytest -p no:cacheprovider --basetemp=/s21tmp/run/bt tests/test_reference_pipeline.py -v "$@"' _ "$@"
