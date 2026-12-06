#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
route=${1:-home}
seconds=${2:-40}
width=${3:-1920}
height=${4:-1080}
cache=${TMPDIR:-$HOME/.cache/claude-tmp}/fluxa-perf
mkdir -p "$cache"
fixture=${FLUXA_PERF_FIXTURE:-$cache/heavy.json}
log=$cache/$(echo "$route" | tr '/' '-').log
data=$cache/data

[ -f "$fixture" ] || node "$root/scripts/perf-fixture.mjs" "$fixture"
target=${FLUXA_PERF_TARGET:-$HOME/.cache/claude-tmp/fluxa-target-perf}
if [ -z "${FLUXA_PERF_NO_BUILD:-}" ]; then
  CARGO_TARGET_DIR=$target \
    cargo build --release --config 'profile.release.package.fluxa-host.debug-assertions=true' --manifest-path "$root/native/Cargo.toml" -p fluxa-desktop --offline -q
fi
bin=${FLUXA_PERF_BIN:-$target/release/fluxa-desktop}
rm -rf "$data"
mkdir -p "$data"

env -u WAYLAND_DISPLAY \
  FLUXA_PREVIEW="$route" FLUXA_PREVIEW_SIZE="${width}x${height}" FLUXA_PREVIEW_FORM=${FLUXA_PERF_FORM:-desktop} \
  FLUXA_PREVIEW_FIXTURE=1 FLUXA_PREVIEW_FIXTURE_FILE="$fixture" FLUXA_DATA_DIR="$data" \
  FLUXA_FRAME_STATS=1 FLUXA_FRAME_BENCH=1 \
  xvfb-run -a -s "-screen 0 ${width}x${height}x24" bash -c "
    ${FLUXA_PERF_CPUS:+taskset -c $FLUXA_PERF_CPUS} '$bin' >'$log' 2>&1 &
    app=\$!
    sleep 10
    end=\$((SECONDS + $seconds))
    while [ \$SECONDS -lt \$end ]; do
      xdotool mousemove $((width / 2)) $((height / 2)) click --repeat 6 --delay 15 5
      sleep 0.05
      xdotool click --repeat 3 --delay 15 4
    done
    kill \$app
  " || true

grep -E "Frame wake|Skin per frame|Frame stats" "$log" | tail -${FLUXA_PERF_TAIL:-9}
echo "full log: $log"

factor=${FLUXA_PERF_TV_FACTOR:-10}
grep "Frame stats" "$log" | tail -4 | sed -E 's/.*work p50=([0-9.]+)ms p95=([0-9.]+)ms.*/\1 \2/' |
  awk -v factor="$factor" -v route="$route" '
    { if ($1 > p50) p50 = $1; if ($2 > p95) p95 = $2 }
    END {
      budget = 16.67 / factor
      verdict = p95 <= budget ? "PASS" : "FAIL"
      printf "%s %s: work p50=%.2fms p95=%.2fms, budget at %dx slower hardware=%.2fms\n", verdict, route, p50, p95, factor, budget
      exit p95 > budget
    }'
