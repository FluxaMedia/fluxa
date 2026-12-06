#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
route=${1:-discover}
cache=${TMPDIR:-$HOME/.cache/claude-tmp}/fluxa-perf
bin=${FLUXA_PERF_BIN:-${TMPDIR:-$HOME/.cache/claude-tmp}/fluxa-target-perf/release/fluxa-desktop}
rm -rf "$cache/data"
mkdir -p "$cache/data"

env -u WAYLAND_DISPLAY \
  FLUXA_PREVIEW="$route" FLUXA_PREVIEW_SIZE=1920x1080 FLUXA_PREVIEW_FORM=desktop \
  FLUXA_PREVIEW_FIXTURE=1 FLUXA_PREVIEW_FIXTURE_FILE="${FLUXA_PERF_FIXTURE:-$cache/heavy.json}" FLUXA_DATA_DIR="$cache/data" \
  FLUXA_FRAME_STATS=1 FLUXA_FRAME_BENCH=1 \
  xvfb-run -a -s "-screen 0 1920x1080x24" bash -c "
    '$bin' >'$cache/prof.log' 2>&1 &
    app=\$!
    sleep 14
    perf record -F 800 -p \$app -o '$cache/perf.data' -- sleep 10 >/dev/null 2>&1
    kill \$app
  " || true

perf report -i "$cache/perf.data" --no-children --sort sym --stdio 2>/dev/null | grep -v '^#' | grep -v '^$' | head -${FLUXA_PERF_TAIL:-40} | cut -c1-200
