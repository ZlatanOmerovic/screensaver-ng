#!/usr/bin/env bash
# Build wrapper: runs cargo build, then copies vidsaver.exe → vidsaver.scr.
#
# Usage:
#   ./build.sh                  # debug build
#   ./build.sh --release        # release build
#   ./build.sh -p vidsaver-scr  # single crate
#
# All arguments are forwarded to `cargo build`.

set -euo pipefail

cargo build --workspace "$@"

# Determine profile from arguments.
profile="debug"
for arg in "$@"; do
    if [[ "$arg" == "--release" || "$arg" == "-r" ]]; then
        profile="release"
    fi
done

target_dir="target/${profile}"
src="${target_dir}/vidsaver.exe"
dst="${target_dir}/vidsaver.scr"

if [[ -f "$src" ]]; then
    cp "$src" "$dst"
    echo "Copied ${dst}"
fi
