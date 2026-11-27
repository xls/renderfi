# Benchmark results 2026-11-27

Made by `bench/run.py`. Medians; see bench/README.md for the method.

- Machine: AMD RYZEN AI MAX+ 395 w/ Radeon 8060S, 32 threads, 62 GB, Linux 7.2.8-9-omarchy, wayland Hyprland
- Settings: vsync off, 3 starts, 1 scripted runs, idle 10 s, 1280x800
- renderfi-headless: renderfi 632c3fe (2026-11-27), release profile, CPU renderer, no window

## hello

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 2.64 | 17.2 | 300 | 0.03 | 0.04 | 0.19 | 0.01 | 1.82 | 9.0 |

## list

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 22.1 | 86.2 | 600 | 0.97 | 1.35 | 3.84 | 0.25 | 15.3 | 9.0 |

## form

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 9.87 | 28.1 | 600 | 0.08 | 0.21 | 0.26 | 0.02 | 8.78 | 9.0 |

## dashboard

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 4.74 | 32.6 | 600 | 0.99 | 1.30 | 1.62 | 0.06 | 3.46 | 9.0 |

## editor

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 17.1 | 60.2 | 600 | 0.21 | 0.37 | 0.75 | 0.00 | 15.5 | 9.0 |

## cards

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 12.8 | 231.6 | 600 | 4.12 | 5.56 | 6.36 | 0.63 | 11.8 | 9.0 |

## app

| toolkit | warm start ms | peak RSS MB | frames | frame p50 ms | frame p95 ms | frame p99 ms | work p50 ms | in-process start ms | ship MB |
|---|---|---|---|---|---|---|---|---|---|
| renderfi-headless | 13.0 | 34.3 | 300 | 0.17 | 0.28 | 0.39 | 0.07 | 11.2 | 9.0 |

<!-- RFBENCH-JSON
{"date": "2026-11-27", "machine": {"cpu": "AMD RYZEN AI MAX+ 395 w/ Radeon 8060S", "cores": 32, "memory_gb": 62, "kernel": "7.2.8-9-omarchy", "os": "Linux", "session": "wayland Hyprland", "python": "3.14.8"}, "scenarios": ["hello", "list", "form", "dashboard", "editor", "cards", "app"], "versions": {"renderfi-headless": "renderfi 632c3fe (2026-11-27), release profile, CPU renderer, no window"}, "results": {"renderfi-headless": {"hello": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 2.63623046875, "warm_p95": 2.652099609375, "frame_p50": 0.025, "frame_p95": 0.036, "frame_p99": 0.187, "frame_max": 0.34, "frames": 300, "peak_rss": 17190912, "runs": 1, "startup_in_process": 1.817, "work_p50": 0.01, "work_p95": 0.012, "work_p99": 0.019}, "list": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 22.06396484375, "warm_p95": 22.142333984375, "frame_p50": 0.972, "frame_p95": 1.352, "frame_p99": 3.843, "frame_max": 4.744, "frames": 600, "peak_rss": 86192128, "runs": 1, "startup_in_process": 15.281, "work_p50": 0.246, "work_p95": 0.415, "work_p99": 0.514}, "form": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 9.8720703125, "warm_p95": 9.91943359375, "frame_p50": 0.082, "frame_p95": 0.211, "frame_p99": 0.26, "frame_max": 0.765, "frames": 600, "peak_rss": 28061696, "runs": 1, "startup_in_process": 8.784, "work_p50": 0.02, "work_p95": 0.024, "work_p99": 0.035}, "dashboard": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 4.739990234375, "warm_p95": 5.48974609375, "frame_p50": 0.9904999999999999, "frame_p95": 1.302, "frame_p99": 1.619, "frame_max": 2.954, "frames": 600, "peak_rss": 32559104, "runs": 1, "startup_in_process": 3.455, "work_p50": 0.058, "work_p95": 0.09, "work_p99": 0.126}, "editor": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 17.115966796875, "warm_p95": 17.718017578125, "frame_p50": 0.2135, "frame_p95": 0.366, "frame_p99": 0.75, "frame_max": 1.217, "frames": 600, "peak_rss": 60203008, "runs": 1, "startup_in_process": 15.508, "work_p50": 0.003, "work_p95": 0.007, "work_p99": 0.017}, "cards": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 12.8203125, "warm_p95": 13.11767578125, "frame_p50": 4.115, "frame_p95": 5.563, "frame_p99": 6.36, "frame_max": 37.367, "frames": 600, "peak_rss": 231563264, "runs": 1, "startup_in_process": 11.844, "work_p50": 0.632, "work_p95": 1.018, "work_p99": 1.312}, "app": {"status": "ok", "ship_bytes": 9001896, "warm_p50": 13.00146484375, "warm_p95": 13.624755859375, "frame_p50": 0.171, "frame_p95": 0.277, "frame_p99": 0.39, "frame_max": 2.682, "frames": 300, "peak_rss": 34295808, "runs": 1, "startup_in_process": 11.213, "work_p50": 0.071, "work_p95": 0.089, "work_p99": 0.121}}}, "settings": "vsync off, 3 starts, 1 scripted runs, idle 10 s, 1280x800"}
-->
