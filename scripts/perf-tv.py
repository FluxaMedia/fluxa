from collections import Counter, defaultdict
import json
import math
import os
from pathlib import Path
import subprocess
import time

fixture = Path(os.environ["FLUXA_PREVIEW_FIXTURE_FILE"])
seed = json.loads(fixture.read_text())
rows = [seed["home"]["continueWatching"]] + [rail["items"] for rail in seed["home"]["categories"]]
for r, items in enumerate(rows):
    for c, item in enumerate(items):
        index = (r * 7 + c) % 32
        item["poster"] = str(fixture.parent / f"poster-{index}.jpg")
        item["background"] = str(fixture.parent / f"hero-{index}.jpg")
fixture.write_text(json.dumps(seed))

log = Path(os.environ["TMPDIR"]) / "frames.log"
cpus = os.getenv("FLUXA_PERF_CPUS") or ",".join(map(str, sorted(os.sched_getaffinity(0))[:2]))
report = {
    "cpus": cpus,
    "graphics": os.environ["FLUXA_GRAPHICS"],
    "skip": os.environ["FLUXA_FRAME_SKIP"],
    "home_row_overscan": float(os.environ.get("FLUXA_HOME_ROW_OVERSCAN", "0.2")),
    "scenarios": {},
    "host_profiles": [],
}


def wait_for_settled_idle(timeout=20, quiet=0.75):
    start = time.monotonic()
    last_change = start
    size = log.stat().st_size
    while time.monotonic() - start < timeout:
        time.sleep(0.1)
        current = log.stat().st_size
        if current != size:
            size = current
            last_change = time.monotonic()
        elif time.monotonic() - last_change >= quiet:
            report["idle_settle_seconds"] = round(time.monotonic() - start, 2)
            return
        if app.poll() is not None:
            raise RuntimeError("Fluxa exited while waiting for settled idle")
    raise RuntimeError(f"Fluxa did not reach settled idle within {timeout}s")


def replay(name, keys, delay=100, idle_seconds=10):
    start = log.stat().st_size
    if keys:
        subprocess.run(["xdotool", "key", "--delay", str(delay), *keys], check=True)
    time.sleep(0.6 if keys else idle_seconds)
    if app.poll() is not None:
        raise RuntimeError("Fluxa exited during " + name)
    samples, positions, routes, focuses = [], set(), set(), set()
    timings = defaultdict(list)
    causes = Counter()
    with log.open("rb") as stream:
        stream.seek(start)
        for line in stream.read().decode(errors="replace").splitlines():
            if "Frame stats:" in line or "Frame wake causes:" in line or "Skin per frame:" in line:
                report["host_profiles"].append({"during": name, "line": line})
            if not line.startswith("TV_FRAME "):
                continue
            _, total, route, modal, focus, row, col, wake, *parts = line.split()
            phases = dict(part.split("=") for part in parts)
            causes[wake] += 1
            for key, value in phases.items():
                timings[key].append(int(value)/1000)
            samples.append((int(total) - int(phases.get("present", 0))) / 1000)
            routes.add(route + ("+modal" if modal == "true" else ""))
            focuses.add(focus)
            if row != "-1":
                positions.add((int(row), int(col)))
    samples.sort()
    result = dict(frames=len(samples), cards=len(positions), focuses=len(focuses),
                  routes=sorted(routes))
    for p in (50, 95, 99):
        if samples:
            result[f"work_p{p}_ms"] = samples[math.ceil(len(samples)*p/100)-1]
    print(name, result, flush=True)
    result["wake"] = dict(causes)
    result["phase_p95_ms"] = {
        key: sorted(values)[math.ceil(len(values)*0.95)-1]
        for key, values in timings.items()
    }
    for key in ("draw", "tessellate", "submit"):
        if key in result["phase_p95_ms"]:
            result[f"{key}_p95_ms"] = result["phase_p95_ms"][key]
    report["scenarios"][name] = result


with log.open("wb") as output:
    app = subprocess.Popen(["taskset", "-c", cpus, os.environ["FLUXA_PERF_BIN"]],
                           stdout=output, stderr=output)
    try:
        window = subprocess.check_output(["timeout", "20", "xdotool", "search", "--sync",
                                          "--onlyvisible", "--name", "^Fluxa$"]).splitlines()[0]
        subprocess.run(["xdotool", "windowfocus", window, "mousemove", "1910", "4"], check=True)
        time.sleep(3)
        replay("artwork", ["Right"]*22 + ["Left"]*22, 90)
        wait_for_settled_idle()
        screenshot = os.getenv("FLUXA_PERF_SCREENSHOT")
        if screenshot:
            subprocess.run(["import", "-window", window, screenshot], check=True)
        replay("idle", [], idle_seconds=2)
        replay("row-entry", ["Down"]*8)
        row_screenshot = os.getenv("FLUXA_PERF_ROW_SCREENSHOT")
        if row_screenshot:
            subprocess.run(["import", "-window", window, row_screenshot], check=True)
        replay("row-return", ["Up"]*8)
        if os.getenv("FLUXA_PERF_ROWS_ONLY") != "1":
            replay("horizontal", (["Right"]*24 + ["Left"]*24)*2)
            replay("vertical", (["Down"]*12 + ["Up"]*12)*4)
            replay("mixed", ["Right", "Down", "Right", "Up", "Left", "Left"]*16)
            replay("sidebar", ["Left", "Right"]*10, 500)
            replay("details", ["Return", "Escape"]*5, 1000)
            for name in ("horizontal", "vertical"):
                if report["scenarios"][name]["cards"] < 2:
                    raise RuntimeError(f"{name} navigation did not change cards")
            if "detail" not in report["scenarios"]["details"]["routes"]:
                raise RuntimeError("details scenario never entered the detail route")
        elif report["scenarios"]["row-entry"]["cards"] < 8:
            raise RuntimeError("row-entry scenario did not reach eight distinct cards")
    except Exception:
        print(log.read_text(errors="replace")[-1500:])
        raise
    finally:
        if app.poll() is None:
            app.terminate()
            app.wait(timeout=5)

Path(os.getenv("FLUXA_PERF_OUT", "dist-web/perf-tv.json")).write_text(json.dumps(report, indent=2)+"\n")
