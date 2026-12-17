#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
mpv_fork="${MPV_FORK:-$HOME/projects-i-made/mpv-fork}"
mpv_bin="${MPV_BIN:-$mpv_fork/tizen-cli-build/mpv}"
abi="${ABI:-t9}"
dump="${DUMP:-$HOME/.cache/claude-tmp/esplus-sim/arm-$abi}"
tmp="${TMPDIR:-$HOME/.cache/claude-tmp}"
mkdir -p "$tmp"

if [[ $# -lt 1 ]]; then
    echo "usage: $0 <media-file> [mpv options...]" >&2
    echo "env: ABI=t9|t10|t5 MPV_FORK=... MPV_BIN=... DUMP=... ESPLUS_FAKE_VERBOSE=1" >&2
    exit 2
fi
media="$1"
shift

"$here/build.sh" >/dev/null
rm -rf "$dump"
mkdir -p "$dump"

export MPV_ESPLUS_HEADLESS=1
export ESPLUS_FAKE_DUMP="$dump"
export LD_LIBRARY_PATH="$here/build/arm/$abi${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export TIZEN_ROOT="${TIZEN_ROOT:-$here/build/tizen9-root}"

"$here/run-arm.sh" "$mpv_bin" --no-config --vo=null --ao=esplus \
    --msg-level=all=info,esplus=v "$@" "$media"

echo "dumped: $(ls "$dump" 2>/dev/null | tr '\n' ' ')" >&2
