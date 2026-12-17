#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
mpv_fork="${MPV_FORK:-$HOME/projects-i-made/mpv-fork}"
mpv_build="${MPV_BUILD:-sim-build}"
abi="${ABI:-t9}"
dump="${DUMP:-$HOME/.cache/claude-tmp/esplus-sim/dump}"
tmp="${TMPDIR:-$HOME/.cache/claude-tmp}"
mkdir -p "$tmp"

if [[ $# -lt 1 ]]; then
    echo "usage: $0 <media-file> [mpv options...]" >&2
    echo "env: ABI=t9|t10|t5 MPV_FORK=... MPV_BUILD=sim-build DUMP=... ESPLUS_FAKE_VERBOSE=1" >&2
    exit 2
fi
media="$1"
shift

"$here/build.sh" >/dev/null

if [[ ! -x "$mpv_fork/$mpv_build/mpv" ]]; then
    echo "building $mpv_fork/$mpv_build/mpv" >&2
    TMPDIR="$tmp" meson setup "$mpv_fork/$mpv_build" \
        -Dtizen-esplus=enabled -Dcplayer=true -Dlibmpv=false -Dmanpage-build=disabled >/dev/null
    TMPDIR="$tmp" ninja -C "$mpv_fork/$mpv_build" mpv >/dev/null
fi

libdir="$here/build/host/$abi"
widfile="$(TMPDIR="$tmp" mktemp)"
rm -rf "$dump"
mkdir -p "$dump"

export LD_LIBRARY_PATH="$libdir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export ESPLUS_FAKE_DUMP="$dump"

xvfb-run -a -s "-screen 0 1280x720x24" bash -c '
    xwin="$1" widfile="$2" mpv="$3" media="$4"
    shift 4
    "$xwin" 640 360 > "$widfile" &
    xw=$!
    trap "kill $xw 2>/dev/null || true" EXIT
    for _ in $(seq 50); do [[ -s "$widfile" ]] && break; sleep 0.05; done
    wid="$(cat "$widfile")"
    exec "$mpv" --no-config --vo=gpu --gpu-context=x11egl --wid="$wid" \
        --hwdec=auto-safe --ao=esplus \
        --msg-level=all=info,esplus=v "$@" "$media"
' _ "$here/build/host/xwin" "$widfile" "$mpv_fork/$mpv_build/mpv" "$media" "$@"

echo "dumped: $(ls "$dump" 2>/dev/null | tr '\n' ' ')" >&2
