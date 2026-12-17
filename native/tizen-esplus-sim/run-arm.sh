#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
if [[ $# -lt 1 ]]; then
    echo "usage: $0 <arm-binary> [args...]" >&2
    echo "env: TIZEN_ROOT=... LD_LIBRARY_PATH=... (arm lib dir)" >&2
    exit 2
fi
root="${TIZEN_ROOT:-$here/build/tizen9-root}"

if [[ ! -e "$root/lib/ld-linux.so.3" ]]; then
    echo "fetching Tizen 9 glibc into $root" >&2
    tmp="$(mktemp -d "${TMPDIR:-$HOME/.cache/claude-tmp}/tizen-rpm.XXXXXX")"
    trap 'rm -rf "$tmp"' EXIT
    base="https://download.tizen.org/snapshots/TIZEN/Tizen-9.0/Tizen-9.0-Base/latest/repos/standard/packages/armv7l"
    mkdir -p "$root"
    for f in glibc-2.30-2.8.armv7l.rpm libgcc-9.2.0-2.8.armv7l.rpm; do
        curl -fsSL -o "$tmp/$f" "$base/$f"
        bsdtar -xf "$tmp/$f" -C "$root"
    done
fi

exec qemu-arm -L "$root" "$@"
