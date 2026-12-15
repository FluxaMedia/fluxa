#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
sdk="${WEBOS_SDK:-$HOME/.cache/webos-toolchain/sdk/arm-webos-linux-gnueabi_sdk-buildroot}"

export PATH="$sdk/bin:$PATH"
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=arm-linux-gcc
export CC_armv7_unknown_linux_gnueabi=arm-linux-gcc
export BINDGEN_EXTRA_CLANG_ARGS="--target=arm-linux-gnueabi --sysroot=$sdk/arm-webos-linux-gnueabi/sysroot"
export RUSTFLAGS="-C target-cpu=cortex-a9 -C target-feature=-soft-float,+neon ${RUSTFLAGS:-}"
export CARGO_PROFILE_RELEASE_LTO=fat
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export TMPDIR="${TMPDIR:-$HOME/.cache/claude-tmp}"
mkdir -p "$TMPDIR"

cd "$root/native"
cargo build -p fluxa-tizen --target armv7-unknown-linux-gnueabi --release "$@"
