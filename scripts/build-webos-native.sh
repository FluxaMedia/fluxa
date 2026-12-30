#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
sdk="${WEBOS_SDK:-$HOME/.cache/webos-toolchain/sdk/arm-webos-linux-gnueabi_sdk-buildroot}"
target=armv7-unknown-linux-gnueabi

[ -x "$sdk/bin/arm-linux-gcc" ] || {
  echo "webOS SDK not found at $sdk (set WEBOS_SDK; see github.com/openlgtv/buildroot-nc4 releases)" >&2
  exit 3
}

export PATH="$sdk/bin:$PATH"
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=arm-linux-gcc
export CC_armv7_unknown_linux_gnueabi=arm-linux-gcc
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_SYSROOT_DIR="$sdk/arm-webos-linux-gnueabi/sysroot"
export PKG_CONFIG_LIBDIR="$PKG_CONFIG_SYSROOT_DIR/usr/lib/pkgconfig:$PKG_CONFIG_SYSROOT_DIR/usr/share/pkgconfig"
export RUSTFLAGS="-C target-cpu=cortex-a9 ${RUSTFLAGS:-}"
export TMPDIR="${TMPDIR:-$HOME/.cache/claude-tmp}"
mkdir -p "$TMPDIR"
export BINDGEN_EXTRA_CLANG_ARGS="--target=arm-linux-gnueabi --sysroot=$sdk/arm-webos-linux-gnueabi/sysroot"

cd "$root/native"
cargo build -p fluxa-webos --target "$target" --release --features app "$@"
