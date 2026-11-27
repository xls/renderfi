#!/usr/bin/env python3
"""The benchmark harness: runs the seven scenarios of each toolkit and
measures them from outside the process.

It measures:
  - start to first frame, warm and cold (the app prints the time of its
    first frame; the harness takes the time just before it starts the app);
  - memory: resident (RSS) and proportional (PSS) set, summed over all the
    processes of the app, after the first frame (steady) and the peak
    during the script;
  - idle CPU time and wake-ups (context switches) over 10 s;
  - frame times of the scripted interaction (the app logs them);
  - the size of what a user must ship, and of all files the running app
    maps (its libraries included).

It never sends input to the desktop: each app runs its script itself.
Plain Python 3, no packages. Linux only for now (see README for Windows
and macOS).

  python3 bench/run.py                         # every toolkit that is built
  python3 bench/run.py --toolkit renderfi --scenario hello list
  python3 bench/run.py --renderfi-only         # the headless regression set
  python3 bench/run.py --build --toolkit egui  # build first
"""

import argparse
import datetime
import json
import os
import platform
import re
import signal
import statistics
import subprocess
import sys
import threading
import time

BENCH = os.path.dirname(os.path.abspath(__file__))
SCENARIOS = ["hello", "list", "form", "dashboard", "editor", "cards", "app"]
TOOLKITS = ["renderfi", "electron", "flutter", "qt", "slint", "egui"]
CLK_TCK = os.sysconf("SC_CLK_TCK")
# --env KEY=VALUE: added to every run (for example to show the cost of a
# system setting); the toolkit's name then gets the --tag.
EXTRA_ENV = {}


# ---- the toolkits ---------------------------------------------------------

def load_manifest(folder):
    with open(os.path.join(folder, "bench.json")) as f:
        m = json.load(f)
    m["folder"] = folder
    return m


def fill(parts, **values):
    out = []
    for p in parts:
        for k, v in values.items():
            p = p.replace("{" + k + "}", str(v))
        out.append(p)
    return out


def built(m, scenario):
    for path in fill(m.get("check", []), scenario=scenario):
        if not os.path.exists(os.path.join(m["folder"], path)):
            return False
    return True


def version(m):
    cmd = m.get("version")
    if not cmd:
        return ""
    try:
        r = subprocess.run(cmd, cwd=m["folder"], capture_output=True, text=True, timeout=60)
        return (r.stdout.strip() or r.stderr.strip()).splitlines()[0] if (r.stdout or r.stderr) else ""
    except (OSError, subprocess.TimeoutExpired):
        return ""


def build(m):
    for cmd in m.get("build", []):
        print("  build:", " ".join(cmd), flush=True)
        env = dict(os.environ, CARGO_BUILD_JOBS=os.environ.get("CARGO_BUILD_JOBS", "6"))
        subprocess.run(cmd, cwd=m["folder"], check=True, env=env)


def path_size(path):
    if os.path.isfile(path):
        return os.path.getsize(path)
    total = 0
    for root, _dirs, files in os.walk(path):
        for f in files:
            p = os.path.join(root, f)
            if not os.path.islink(p):
                total += os.path.getsize(p)
    return total


def ship_size(m, scenario):
    return sum(path_size(os.path.join(m["folder"], p)) for p in fill(m.get("size", []), scenario=scenario))


# ---- /proc ------------------------------------------------------------------

def read(path):
    try:
        with open(path) as f:
            return f.read()
    except OSError:
        return ""


def children_map():
    kids = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        stat = read(f"/proc/{name}/stat")
        if not stat:
            continue
        # the name can hold spaces and brackets: the fields start after the last ')'
        fields = stat[stat.rfind(")") + 2:].split()
        kids.setdefault(int(fields[1]), []).append(int(name))
    return kids


def tree(pid):
    """The process and all its descendants."""
    kids = children_map()
    out, todo = [], [pid]
    while todo:
        p = todo.pop()
        out.append(p)
        todo.extend(kids.get(p, []))
    return out


def cpu_ticks(pid):
    stat = read(f"/proc/{pid}/stat")
    if not stat:
        return 0
    fields = stat[stat.rfind(")") + 2:].split()
    return int(fields[11]) + int(fields[12])  # utime + stime (all threads)


def switches(pid):
    """Context switches of all threads: a stand-in for wake-ups (no perf here)."""
    total = 0
    try:
        tids = os.listdir(f"/proc/{pid}/task")
    except OSError:
        return 0
    for tid in tids:
        for line in read(f"/proc/{pid}/task/{tid}/status").splitlines():
            if line.startswith(("voluntary_ctxt_switches", "nonvoluntary_ctxt_switches")):
                total += int(line.split()[1])
    return total


def memory(pids):
    """(RSS, PSS) in bytes, summed over the processes."""
    rss = pss = 0
    for p in pids:
        for line in read(f"/proc/{p}/smaps_rollup").splitlines():
            if line.startswith("Rss:"):
                rss += int(line.split()[1]) * 1024
            elif line.startswith("Pss:"):
                pss += int(line.split()[1]) * 1024
    return rss, pss


def mapped_files(pids):
    files = set()
    for p in pids:
        for line in read(f"/proc/{p}/maps").splitlines():
            parts = line.split(None, 5)
            if len(parts) == 6 and parts[5].startswith("/") and not parts[5].startswith(("/dev/", "/memfd:", "/proc/")):
                path = parts[5].replace(" (deleted)", "")
                if os.path.isfile(path):
                    files.add(path)
    return files


def evict(files):
    """Drop the files from the page cache, so the next start reads them
    from disk again (a 'cold' start without root). Pages that other
    processes map stay in memory."""
    for path in files:
        try:
            fd = os.open(path, os.O_RDONLY)
        except OSError:
            continue
        try:
            os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
        except OSError:
            pass
        finally:
            os.close(fd)


def kill_tree(pid):
    pids = tree(pid)
    for p in pids:
        try:
            os.kill(p, signal.SIGTERM)
        except OSError:
            pass
    deadline = time.time() + 3
    while time.time() < deadline and any(os.path.exists(f"/proc/{p}") and "zombie" not in read(f"/proc/{p}/status") for p in pids):
        time.sleep(0.05)
    for p in pids:
        try:
            os.kill(p, signal.SIGKILL)
        except OSError:
            pass


# ---- one run ------------------------------------------------------------------

class Run:
    """One start of an app, with its RFBENCH lines read as they come."""

    def __init__(self, m, scenario, mode, frames=None, vsync=False, idle_s=15):
        cmd = fill(m["run"], scenario=scenario, mode=mode, frames=frames or 0, vsync=1 if vsync else 0, idle=int(idle_s))
        env = dict(os.environ)
        env.update(m.get("env", {}))
        env.update(EXTRA_ENV)
        # Only the scripted runs need vsync off. Some toolkits can only turn it
        # off under XWayland; their start and memory runs stay on the
        # native session, like every other toolkit's.
        if not vsync and mode == "script":
            env.update(m.get("env_vsync_off", {}))
        env.update(BENCH_SCENARIO=scenario, BENCH_MODE=mode, BENCH_VSYNC="1" if vsync else "0", BENCH_IDLE_S=str(idle_s))
        if frames:
            env["BENCH_FRAMES"] = str(frames)
        else:
            env.pop("BENCH_FRAMES", None)
        self.lines = {}
        self.stderr = []
        self.first_seen = None
        self.lock = threading.Lock()
        self.launched = time.time()
        exe = cmd[0] if os.path.isabs(cmd[0]) or "/" not in cmd[0] else os.path.join(m["folder"], cmd[0])
        self.proc = subprocess.Popen([exe] + cmd[1:], cwd=m["folder"], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     stdin=subprocess.DEVNULL, text=True, errors="replace", start_new_session=True)
        self.threads = [threading.Thread(target=self._read, args=(s, s is self.proc.stderr), daemon=True) for s in (self.proc.stdout, self.proc.stderr)]
        for t in self.threads:
            t.start()

    def _read(self, stream, is_err):
        for line in stream:
            at = line.find("RFBENCH ")
            if at < 0:
                if is_err:
                    with self.lock:
                        self.stderr.append(line.rstrip())
                continue
            parts = line[at + 8:].split()
            if not parts:
                continue
            with self.lock:
                if parts[0] == "first_frame" and self.first_seen is None:
                    self.first_seen = time.time()
                self.lines[parts[0]] = parts[1:]

    def has(self, key):
        with self.lock:
            return key in self.lines

    def wait_for(self, key, timeout):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.has(key):
                return True
            if self.proc.poll() is not None:
                time.sleep(0.1)  # the reader threads may still hold the last lines
                return self.has(key)
            time.sleep(0.005)
        return False

    def first_frame_ms(self):
        v = self.lines.get("first_frame")
        if not v:
            return None
        return float(v[0]) - self.launched * 1000.0

    def values(self, key):
        v = self.lines.get(key)
        return [float(x) for x in v[1:]] if v else []

    def finish(self, timeout=10):
        try:
            self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            kill_tree(self.proc.pid)
            self.proc.wait()
        for t in self.threads:
            t.join(timeout=1)


# ---- measurements ---------------------------------------------------------------

def median(v):
    return statistics.median(v) if v else None


def pct(v, p):
    if not v:
        return None
    s = sorted(v)
    return s[min(len(s) - 1, int(round((len(s) - 1) * p)))]


def measure_start(m, scenario, runs, cold_files=None):
    times = []
    for _ in range(runs):
        if cold_files:
            evict(cold_files)
        r = Run(m, scenario, "start")
        ok = r.wait_for("first_frame", 60)
        r.finish(timeout=10)
        if ok:
            times.append(r.first_frame_ms())
        else:
            print(f"    no first frame ({scenario}, start): {' | '.join(r.stderr[-3:])}", flush=True)
    return times


def measure_idle(m, scenario, seconds):
    """Steady memory after the first frame, then CPU and wake-ups over `seconds`."""
    r = Run(m, scenario, "idle", idle_s=seconds + 30)
    out = {}
    if not r.wait_for("first_frame", 60):
        r.finish(timeout=1)
        print(f"    no first frame ({scenario}, idle): {' | '.join(r.stderr[-3:])}", flush=True)
        return out, set(), r.stderr
    time.sleep(1.0)  # let it settle
    pids = tree(r.proc.pid)
    out["rss"], out["pss"] = memory(pids)
    out["processes"] = len(pids)
    files = mapped_files(pids)
    out["mapped"] = sum(os.path.getsize(f) for f in files if os.path.exists(f))
    c0 = sum(cpu_ticks(p) for p in pids)
    s0 = sum(switches(p) for p in pids)
    time.sleep(seconds)
    pids = tree(r.proc.pid)
    c1 = sum(cpu_ticks(p) for p in pids)
    s1 = sum(switches(p) for p in pids)
    out["idle_cpu_ms"] = (c1 - c0) * 1000.0 / CLK_TCK * 10.0 / seconds  # per 10 s
    out["idle_wakeups_per_s"] = (s1 - s0) / seconds
    kill_tree(r.proc.pid)
    r.finish(timeout=2)
    return out, files, r.stderr


def measure_script(m, scenario, runs, frames, vsync):
    intervals, work, peaks, startups = [], [], [], []
    for _ in range(runs):
        r = Run(m, scenario, "script", frames=frames, vsync=vsync)
        peak = 0
        deadline = time.time() + 180
        while r.proc.poll() is None and time.time() < deadline and not r.has("done"):
            rss, _ = memory(tree(r.proc.pid))
            peak = max(peak, rss)
            time.sleep(0.05)
        ok = r.wait_for("done", 5)
        r.finish(timeout=10)
        if not ok:
            print(f"    script did not finish ({scenario}): {' | '.join(r.stderr[-3:])}", flush=True)
            continue
        intervals.append(r.values("frames"))
        if "startup" in r.lines:
            startups.append(float(r.lines["startup"][0]))
        work.append(r.values("work"))
        peaks.append(peak)
    if not intervals:
        return {}
    # The median run (by its median frame) stands for the scenario.
    order = sorted(range(len(intervals)), key=lambda i: median(intervals[i]) or 0)
    mid = order[len(order) // 2]
    f, w = intervals[mid], work[mid]
    out = {"frame_p50": median(f), "frame_p95": pct(f, 0.95), "frame_p99": pct(f, 0.99), "frame_max": max(f) if f else None,
           "frames": len(f), "peak_rss": max(peaks), "runs": len(intervals)}
    if startups:
        out["startup_in_process"] = median(startups)
    if w:
        out.update(work_p50=median(w), work_p95=pct(w, 0.95), work_p99=pct(w, 0.99))
    return out


def run_toolkit(m, scenarios, args):
    results = {}
    for sc in scenarios:
        if sc not in m.get("scenarios", SCENARIOS):
            continue
        if not built(m, sc):
            results[sc] = {"status": "not built"}
            continue
        print(f"  {m['toolkit']} / {sc}", flush=True)
        res = {"status": "ok", "ship_bytes": ship_size(m, sc)}
        measure_start(m, sc, args.warmup)  # warm-up runs, not counted
        files = set()
        if not args.no_idle:
            idle, files, err = measure_idle(m, sc, args.idle_seconds)
            res.update(idle)
            res["renderer"] = next((l.split(":", 1)[1].strip() for l in err if l.startswith("renderer:")), "")
        warm = measure_start(m, sc, args.runs)
        res["warm_p50"], res["warm_p95"] = median(warm), pct(warm, 0.95)
        if not args.no_cold and files:
            cold = measure_start(m, sc, args.runs, cold_files=files)
            res["cold_p50"], res["cold_p95"] = median(cold), pct(cold, 0.95)
        if not args.no_script:
            # a toolkit can lower the frames of a scenario it is very slow in
            frames = args.frames or m.get("frames", {}).get(sc)
            res.update(measure_script(m, sc, args.script_runs, frames, args.vsync))
        results[sc] = res
    return results


# ---- the report ---------------------------------------------------------------

def machine_info():
    cpu = next((l.split(":", 1)[1].strip() for l in read("/proc/cpuinfo").splitlines() if l.startswith("model name")), platform.processor())
    mem = next((int(l.split()[1]) // 1024 // 1024 for l in read("/proc/meminfo").splitlines() if l.startswith("MemTotal")), 0)
    session = os.environ.get("XDG_SESSION_TYPE", "") + " " + os.environ.get("XDG_CURRENT_DESKTOP", "")
    return {"cpu": cpu, "cores": os.cpu_count(), "memory_gb": mem, "kernel": platform.release(), "os": platform.system(), "session": session.strip(),
            "python": platform.python_version()}


def machine_slug(info):
    words = re.sub(r"\(.*?\)|w/.*|cpu|processor|with.*", "", info["cpu"], flags=re.I).lower()
    words = [w for w in re.findall(r"[a-z0-9]+", words) if w not in ("amd", "intel", "apple")]
    return "-".join(words)[:40].strip("-") or "machine"


def fmt(v, unit=""):
    if v is None:
        return "–"
    if unit == "MB":
        return f"{v / 1e6:.1f}"
    if unit == "ms":
        return f"{v:.2f}" if v < 10 else f"{v:.1f}" if v < 100 else f"{v:.0f}"
    return f"{v:.1f}" if isinstance(v, float) else str(v)


COLUMNS = [
    ("cold start ms", "cold_p50", "ms"), ("warm start ms", "warm_p50", "ms"), ("RSS MB", "rss", "MB"), ("PSS MB", "pss", "MB"),
    ("peak RSS MB", "peak_rss", "MB"), ("idle CPU ms per 10 s", "idle_cpu_ms", "ms"), ("idle wakeups/s", "idle_wakeups_per_s", ""),
    ("frames", "frames", ""), ("frame p50 ms", "frame_p50", "ms"), ("frame p95 ms", "frame_p95", "ms"), ("frame p99 ms", "frame_p99", "ms"), ("work p50 ms", "work_p50", "ms"),
    ("in-process start ms", "startup_in_process", "ms"), ("ship MB", "ship_bytes", "MB"), ("mapped MB", "mapped", "MB"),
]


def markdown(data):
    out = [f"# Benchmark results {data['date']}", "", "Made by `bench/run.py`. Medians; see bench/README.md for the method.", ""]
    info = data["machine"]
    out += [f"- Machine: {info['cpu']}, {info['cores']} threads, {info['memory_gb']} GB, {info['os']} {info['kernel']}, {info['session']}",
            f"- Settings: {data['settings']}"]
    for tk, v in data["versions"].items():
        out.append(f"- {tk}: {v or 'version unknown'}")
    out.append("")
    if data.get("summary"):
        out += [data["summary"].rstrip(), ""]
    for sc in data["scenarios"]:
        rows = [(tk, r[sc]) for tk, r in data["results"].items() if sc in r]
        if not rows:
            continue
        # only the columns that have a value for some toolkit
        cols = [c for c in COLUMNS if any(r.get(c[1]) is not None for _, r in rows)]
        out += [f"## {sc}", "", "| toolkit | " + " | ".join(c[0] for c in cols) + " |", "|---|" + "---|" * len(cols)]
        for tk, r in rows:
            if r.get("status") != "ok":
                out.append(f"| {tk} | {r.get('status')} |" + " |" * max(0, len(cols) - 1))
                continue
            out.append(f"| {tk} | " + " | ".join(fmt(r.get(k), u) for _, k, u in cols) + " |")
        out.append("")
    out += ["<!-- RFBENCH-JSON", json.dumps(data), "-->", ""]
    return "\n".join(out)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--toolkit", nargs="*", help=f"toolkits (default: all of {', '.join(TOOLKITS)})")
    ap.add_argument("--scenario", nargs="*", help="scenarios (default: all seven)")
    ap.add_argument("--runs", type=int, default=5, help="starts per measurement (default 5)")
    ap.add_argument("--warmup", type=int, default=2, help="warm-up starts, not counted (default 2)")
    ap.add_argument("--script-runs", type=int, default=3, help="scripted runs (default 3; the median run is reported)")
    ap.add_argument("--frames", type=int, help="frames per script (default: each scenario's own)")
    ap.add_argument("--idle-seconds", type=float, default=10.0)
    ap.add_argument("--vsync", action="store_true", help="vsync on (pacing); the default is off (throughput)")
    ap.add_argument("--no-cold", action="store_true")
    ap.add_argument("--no-idle", action="store_true")
    ap.add_argument("--no-script", action="store_true")
    ap.add_argument("--quick", action="store_true", help="fewer runs: a smoke test, not a result")
    ap.add_argument("--build", action="store_true", help="run each toolkit's build commands first")
    ap.add_argument("--renderfi-only", action="store_true", help="the headless regression set (bench/renderfi-only), under a minute")
    ap.add_argument("--env", nargs="*", default=[], help="KEY=VALUE pairs added to every run")
    ap.add_argument("--tag", help="added to the toolkit names in the result (use it with --env)")
    ap.add_argument("--merge", help="add the results to this earlier result file (and write it back)")
    ap.add_argument("--summary", help="a Markdown file with the written summary to put above the tables (with --merge: no new runs needed)")
    ap.add_argument("--machine", help="the machine name in the result file name")
    ap.add_argument("--out", help="the result file (default: bench/results/<date>-<machine>.md; '-' prints it)")
    args = ap.parse_args()
    if args.quick:
        args.runs, args.warmup, args.script_runs, args.idle_seconds = 2, 1, 1, 3.0
    if args.renderfi_only:
        args.toolkit = ["renderfi-only"]
        args.no_idle = args.no_cold = True
        args.warmup, args.script_runs = 0, 1
        args.runs = min(args.runs, 3)
    for kv in args.env:
        k, _, v = kv.partition("=")
        EXTRA_ENV[k] = v
    toolkits = args.toolkit or TOOLKITS
    scenarios = args.scenario or SCENARIOS
    data = {"date": datetime.date.today().isoformat(), "machine": machine_info(), "scenarios": scenarios, "versions": {}, "results": {},
            "settings": f"vsync {'on' if args.vsync else 'off'}, {args.runs} starts, {args.script_runs} scripted runs, idle {args.idle_seconds:g} s, 1280x800"}
    for tk in toolkits:
        folder = os.path.join(BENCH, tk)
        if not os.path.exists(os.path.join(folder, "bench.json")):
            print(f"{tk}: no bench.json, skipped", file=sys.stderr)
            continue
        m = load_manifest(folder)
        if args.build:
            build(m)
        if args.tag:
            m["toolkit"] += f" ({args.tag})"
        print(m["toolkit"], flush=True)
        data["results"][m["toolkit"]] = run_toolkit(m, scenarios, args)
        data["versions"][m["toolkit"]] = version(m)
    if args.summary:
        data["summary"] = open(args.summary).read()
    if args.merge:
        # add these toolkits to an earlier result file (same machine)
        old = json.loads(re.search(r"<!-- RFBENCH-JSON\n(.*?)\n-->", open(args.merge).read(), re.S).group(1))
        old["results"].update(data["results"])
        old["versions"].update(data["versions"])
        old["scenarios"] = [s for s in SCENARIOS if s in set(old["scenarios"]) | set(scenarios)]
        if data.get("summary"):
            old["summary"] = data["summary"]
        data = old
        args.out = args.out or args.merge
    text = markdown(data)
    if args.out == "-":
        print(text)
        return
    out = args.out or os.path.join(BENCH, "results", f"{data['date']}-{args.machine or machine_slug(data['machine'])}{'-renderfi-only' if args.renderfi_only else ''}.md")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w") as f:
        f.write(text)
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
