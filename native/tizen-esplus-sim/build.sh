#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
sdk="${WEBOS_SDK:-$HOME/.cache/webos-toolchain/sdk/arm-webos-linux-gnueabi_sdk-buildroot}"
armcc="$sdk/bin/arm-linux-gcc"
hostcc="${CC:-cc}"
out="$here/build"

build() {
    local arch="$1" cc="$2" abi="$3"
    local dir="$out/$arch/$abi"
    local flags=(-O2 -shared -fPIC -pthread -Wall -Wextra -fvisibility=hidden)
    if [[ "$arch" == arm ]]; then
        flags+=(-march=armv7-a -mfpu=neon -mfloat-abi=softfp)
    fi
    if [[ "$abi" == t5 ]]; then
        flags+=(-DESPLUS_LEGACY)
    fi
    mkdir -p "$dir"
    "$cc" "${flags[@]}" -o "$dir/libesplusplayer.so" "$here/esplusplayer_fake.c"
    local probe_flags=(-O2 -Wall -Wextra)
    if [[ "$abi" == t5 ]]; then
        probe_flags+=(-DESPLUS_LEGACY)
    fi
    if [[ "$arch" == arm ]]; then
        probe_flags+=(-march=armv7-a -mfpu=neon -mfloat-abi=softfp)
    fi
    "$cc" "${probe_flags[@]}" -o "$dir/esplus-probe" "$here/probe.c" -ldl
    echo "built $dir/libesplusplayer.so $dir/esplus-probe"
}

mkdir -p "$out/host"
if [[ -f "$here/xwin.c" ]]; then
    "$hostcc" -O2 -o "$out/host/xwin" "$here/xwin.c" -lX11
    echo "built $out/host/xwin"
fi

build host "$hostcc" t9
build host "$hostcc" t10
build host "$hostcc" t5
if [[ -x "$armcc" ]]; then
    build arm "$armcc" t9
    build arm "$armcc" t10
    build arm "$armcc" t5
else
    echo "arm cross compiler not found at $armcc; skipping arm builds" >&2
fi
