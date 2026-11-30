#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The OCX Authors
#
# Package one ocx-mirror binary and push it to an OCI registry.
#
#   scripts/publish_mirror_package.sh --identifier REG/NS/REPO:TAG --platform P --binary PATH
#       [--sbom PATH] [--sign] [--no-keep-tag] [--cascade] [--tags-file F]
#       [--annotation KEY=VALUE]... [--metadata FILE]
#
# The `ocx` on PATH packages and pushes. Layout: bin/ocx-mirror
# (bin/ocx-mirror.exe for a windows/* platform) and nothing else.
# Registry credentials and signing identity come from the environment
# of `ocx` itself; this script reads none and prints none. Exit 64 on a usage error,
# otherwise the exit code of the failing ocx step (a push that exits 75 or 79 is retried first).
set -euo pipefail

usage() {
    sed -n '5,9p' "$0" >&2
    exit 64
}

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
identifier="" platform="" binary="" sbom="" metadata="$root/packaging/metadata.json"
push_flags=()

while (($#)); do
    case "$1" in
        --identifier)
            identifier="${2:?--identifier needs a value}"
            shift 2
            ;;
        --platform)
            platform="${2:?--platform needs a value}"
            shift 2
            ;;
        --binary)
            binary="${2:?--binary needs a value}"
            shift 2
            ;;
        --sbom)
            sbom="${2:?--sbom needs a value}"
            shift 2
            ;;
        --metadata)
            metadata="${2:?--metadata needs a value}"
            shift 2
            ;;
        --tags-file)
            push_flags+=(--tags-file "${2:?--tags-file needs a value}")
            shift 2
            ;;
        --annotation)
            push_flags+=(--annotation "${2:?--annotation needs a value}")
            shift 2
            ;;
        --sign)
            push_flags+=(--sign)
            shift
            ;;
        --no-keep-tag)
            push_flags+=(--no-keep-tag)
            shift
            ;;
        --cascade)
            push_flags+=(--cascade)
            shift
            ;;
        -h | --help) usage ;;
        *)
            echo "publish_mirror_package: unknown argument '$1'" >&2
            usage
            ;;
    esac
done

[[ -n "$identifier" && -n "$platform" && -n "$binary" ]] || usage
[[ -f "$binary" ]] || {
    echo "publish_mirror_package: no such binary: $binary" >&2
    exit 64
}
[[ -z "$sbom" ]] || push_flags+=(--sbom "$sbom")

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/stage/bin"
staged=ocx-mirror
[[ "$platform" == windows/* ]] && staged=ocx-mirror.exe
install -m 0755 "$binary" "$work/stage/bin/$staged"

# `push` derives the metadata sidecar from the bundle `create` wrote, so no --metadata there.
ocx package create "$work/stage" -m "$metadata" -o "$work/ocx-mirror.tar.xz" -p "$platform"
echo "==> Publishing ${identifier} (${platform})" >&2
# Retry on 75 (ocx TempFail, its one automatic-retry code) and 79 (NotFound: the registry lags a just-pushed manifest).
# ocx signs before it writes the tag, so a failed attempt leaves no unsigned tagged manifest: the whole push is the retry unit.
waits=(10 30 90)
attempt=1
while :; do
    rc=0
    ocx package push --identifier "$identifier" --platform "$platform" ${push_flags[@]+"${push_flags[@]}"} "$work/ocx-mirror.tar.xz" || rc=$?
    case "$rc" in
        0) exit 0 ;;
        75 | 79) ;;
        *) exit "$rc" ;;
    esac
    ((attempt <= ${#waits[@]})) || exit "$rc"
    wait_s="${waits[attempt - 1]}"
    echo "publish_mirror_package: push attempt ${attempt} exited ${rc}; retrying in ${wait_s}s" >&2
    sleep "$wait_s"
    attempt=$((attempt + 1))
done
