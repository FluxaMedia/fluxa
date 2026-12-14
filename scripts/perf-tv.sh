#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${FLUXA_PERF_BIN:-} ]]; then
  cargo build --offline --release --config 'profile.release.package.fluxa-host.debug-assertions=true' \
    --manifest-path native/Cargo.toml -p fluxa-desktop -q
  target=$(cargo metadata --offline --manifest-path native/Cargo.toml --no-deps --format-version 1 |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
  export FLUXA_PERF_BIN="$target/release/fluxa-desktop"
fi
mkdir -p dist-web
run=$(mktemp -d "$PWD/.perf-tv.XXXXXXXX")
trap 'rm -rf -- "$run"' EXIT
export TMPDIR="$run" FLUXA_DATA_DIR="$run/data"
export FLUXA_PREVIEW=home FLUXA_PREVIEW_FORM=tv FLUXA_PREVIEW_SIZE=1920x1080
export FLUXA_PREVIEW_FIXTURE=1 FLUXA_PREVIEW_FIXTURE_FILE="$run/heavy.json"
export FLUXA_HOME_ROW_OVERSCAN=${FLUXA_HOME_ROW_OVERSCAN:-0.2}
node scripts/perf-fixture.mjs "$FLUXA_PREVIEW_FIXTURE_FILE" 10000 32 40
for n in {0..31}; do
  magick -seed "$n" -size 360x540 plasma:fractal -quality 84 "$run/poster-$n.jpg"
  magick -seed "$((n + 80))" -size 960x540 plasma:fractal -quality 84 "$run/hero-$n.jpg"
done
export FLUXA_FRAME_STATS=1 FLUXA_FRAME_TRACE=1 FLUXA_FRAME_BENCH=0
export FLUXA_GRAPHICS=${FLUXA_GRAPHICS:-gles}
export FLUXA_FRAME_SKIP=${FLUXA_FRAME_SKIP:-1} WGPU_GL_DIRECT_PRESENT=1
unset WAYLAND_DISPLAY
xvfb-run -a -s "-screen 0 1920x1080x24" python3 scripts/perf-tv.py
