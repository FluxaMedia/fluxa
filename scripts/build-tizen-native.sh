#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
sdk="${WEBOS_SDK:-$HOME/.cache/webos-toolchain/sdk/arm-webos-linux-gnueabi_sdk-buildroot}"

export PATH="$sdk/bin:$PATH"
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=arm-linux-gcc
export CC_armv7_unknown_linux_gnueabi=arm-linux-gcc
export BINDGEN_EXTRA_CLANG_ARGS="--target=arm-linux-gnueabi --sysroot=$sdk/arm-webos-linux-gnueabi/sysroot"
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_SYSROOT_DIR="$sdk/arm-webos-linux-gnueabi/sysroot"
export PKG_CONFIG_LIBDIR="$PKG_CONFIG_SYSROOT_DIR/usr/lib/pkgconfig:$PKG_CONFIG_SYSROOT_DIR/usr/share/pkgconfig"
export RUSTFLAGS="-C target-cpu=cortex-a9 -C target-feature=-soft-float,+neon ${RUSTFLAGS:-}"
case "${TIZEN_BUILD:-ship}" in
    ship)
        export CARGO_PROFILE_RELEASE_LTO=fat
        export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
        flags=(--release)
        ;;
    fast)
        export CARGO_PROFILE_RELEASE_LTO=off
        export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
        export CARGO_PROFILE_RELEASE_INCREMENTAL=true
        flags=(--release)
        ;;
    debug)
        flags=()
        ;;
    *)
        echo "TIZEN_BUILD must be ship, fast or debug" >&2
        exit 1
        ;;
esac
# The log page also takes test commands (native/fluxa-tizen/src/remote.rs): anyone in the
# home network can then drive the app. FLUXA_TV_TESTS=0 leaves them out.
if [[ "${FLUXA_TV_TESTS:-1}" == 1 ]]; then
    flags+=(--features tv-tests)
fi
export TMPDIR="${TMPDIR:-$HOME/.cache/claude-tmp}"
mkdir -p "$TMPDIR"

cd "$root/native"
cargo build -p fluxa-tizen --target armv7-unknown-linux-gnueabi "${flags[@]}" "$@"
