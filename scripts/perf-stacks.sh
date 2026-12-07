#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
route=${1:-home}
samples=${2:-150}
cache=${TMPDIR:-$HOME/.cache/claude-tmp}/fluxa-perf
bin=${FLUXA_PERF_BIN:-${TMPDIR:-$HOME/.cache/claude-tmp}/fluxa-target-perf2/release/fluxa-desktop}
fixture=${FLUXA_PERF_FIXTURE:-$cache/heavy.json}
data=$cache/stacks-$route-$$
out=$cache/stacks-$route.txt
mkdir -p "$data"
: >"$out"

env -u WAYLAND_DISPLAY \
  FLUXA_PREVIEW="$route" FLUXA_PREVIEW_SIZE=1920x1080 FLUXA_PREVIEW_FORM=desktop \
  FLUXA_PREVIEW_FIXTURE=1 FLUXA_PREVIEW_FIXTURE_FILE="$fixture" FLUXA_DATA_DIR="$data" \
  FLUXA_FRAME_BENCH=1 \
  xvfb-run -a -s "-screen 0 1920x1080x24" bash -c "
    python3 '$root/scripts/exec-traceable.py' '$bin' >/dev/null 2>&1 &
    app=\$!
    sleep 14
    (
      xdotool mousemove 960 540
      while true; do
        xdotool click --repeat 6 --delay 15 5
        sleep 0.05
        xdotool click --repeat 3 --delay 15 4
      done
    ) &
    load=\$!
    for i in \$(seq 1 $samples); do
      DEBUGINFOD_URLS= eu-stack -p \$app 2>/dev/null | awk -v pid=\$app '/^TID/ { keep = (\$2 == pid\":\") } keep' >>'$out'
      echo '--SAMPLE--' >>'$out'
    done
    kill \$load \$app
  " || true

python3 - "$out" "${FLUXA_PERF_TAIL:-60}" <<'PY'
import collections
import re
import subprocess
import sys

samples = [s for s in open(sys.argv[1]).read().split('--SAMPLE--') if '#0' in s]
parsed = []
for sample in samples:
    frames = []
    for line in sample.splitlines():
        m = re.match(r'#\d+\s+0x[0-9a-f]+\s+(\S+)', line)
        if m:
            frames.append(m.group(1))
    parsed.append(frames)
names = sorted({name for frames in parsed for name in frames})
demangled = subprocess.run(['llvm-cxxfilt'], input='\n'.join(names), capture_output=True, text=True).stdout.split('\n')
pretty = {}
for raw, name in zip(names, demangled):
    for _ in range(8):
        name = re.sub(r'<[^<>]*>', '', name)
    name = re.sub(r'\{[^{}]*\}', '{}', name)
    pretty[raw] = name[:110]
busy = [frames for frames in parsed if frames and not any('present' in pretty[name] or name == 'writev' for name in frames)]
print(f"{len(parsed)} samples, {len(busy)} on-cpu outside present")
incl = collections.Counter()
selfc = collections.Counter()
for frames in busy:
    selfc[pretty[frames[0]]] += 1
    for name in {pretty[n] for n in frames}:
        incl[name] += 1
print("-- inclusive")
for name, n in incl.most_common(int(sys.argv[2]) if len(sys.argv) > 2 else 60):
    print(f"{100 * n / len(busy):5.1f}%  {name}")
print("-- self")
for name, n in selfc.most_common(20):
    print(f"{100 * n / len(busy):5.1f}%  {name}")
PY
