#!/usr/bin/env python3
"""Compare two result files of bench/run.py and list the regressions.

  python3 bench/compare.py OLD.md NEW.md [--threshold 10] [--toolkit renderfi]

Each result file ends with its raw numbers (an RFBENCH-JSON comment). For
every toolkit, scenario and number that both files have, it prints the
change. Lower is better for every number. A change worse than the
threshold (percent, default 10) is a regression; the exit code is 1 when
there is one, so CI can fail on it.

Small numbers are noisy: a change smaller than an absolute floor (0.05 ms,
0.5 MB, 1 wake-up per second) never counts as a regression.
"""

import argparse
import json
import re
import sys

# number -> (label, floor in its own unit)
METRICS = {
    "cold_p50": ("cold start ms", 2.0),
    "warm_p50": ("warm start ms", 2.0),
    "startup_in_process": ("in-process start ms", 1.0),
    "rss": ("RSS bytes", 500_000),
    "pss": ("PSS bytes", 500_000),
    "peak_rss": ("peak RSS bytes", 500_000),
    "idle_cpu_ms": ("idle CPU ms", 5.0),
    "idle_wakeups_per_s": ("idle wakeups/s", 1.0),
    "frame_p50": ("frame p50 ms", 0.05),
    "frame_p95": ("frame p95 ms", 0.05),
    "frame_p99": ("frame p99 ms", 0.1),
    "work_p50": ("work p50 ms", 0.05),
    "work_p95": ("work p95 ms", 0.05),
    "ship_bytes": ("ship bytes", 10_000),
}


def load(path):
    text = open(path).read()
    m = re.search(r"<!-- RFBENCH-JSON\n(.*?)\n-->", text, re.S)
    if not m:
        sys.exit(f"{path}: no RFBENCH-JSON block (was it made by bench/run.py?)")
    return json.loads(m.group(1))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("old")
    ap.add_argument("new")
    ap.add_argument("--threshold", type=float, default=10.0, help="percent (default 10)")
    ap.add_argument("--toolkit", nargs="*", help="only these toolkits")
    ap.add_argument("--all", action="store_true", help="print every number, not only changes over the threshold")
    args = ap.parse_args()
    old, new = load(args.old), load(args.new)
    if old["machine"].get("cpu") != new["machine"].get("cpu"):
        print(f"note: different machines ({old['machine'].get('cpu')} / {new['machine'].get('cpu')}); the numbers do not compare well")
    regressions = 0
    print(f"{'toolkit':<18} {'scenario':<10} {'number':<22} {'old':>12} {'new':>12} {'change':>8}")
    for tk, scenarios in new["results"].items():
        if args.toolkit and tk not in args.toolkit:
            continue
        for sc, n in scenarios.items():
            o = old["results"].get(tk, {}).get(sc)
            if not o or o.get("status") != "ok" or n.get("status") != "ok":
                continue
            for key, (label, floor) in METRICS.items():
                a, b = o.get(key), n.get(key)
                if a is None or b is None:
                    continue
                change = (b - a) / a * 100.0 if a else 0.0
                worse = change > args.threshold and (b - a) > floor
                better = change < -args.threshold and (a - b) > floor
                if worse:
                    regressions += 1
                if worse or better or args.all:
                    mark = "REGRESSION" if worse else "better" if better else ""
                    print(f"{tk:<18} {sc:<10} {label:<22} {a:>12.3f} {b:>12.3f} {change:>+7.1f}% {mark}")
    print(f"{regressions} regression(s) over {args.threshold:g}%")
    sys.exit(1 if regressions else 0)


if __name__ == "__main__":
    main()
