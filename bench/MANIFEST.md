# bench.json: how the harness runs a toolkit

Each toolkit folder (`bench/electron`, `bench/flutter`, `bench/qt`,
`bench/slint`, `bench/egui`, `bench/renderfi`) has a `bench.json`. The
harness (`bench/run.py`) reads it, so it needs no code per toolkit.

```json
{
  "toolkit": "electron",
  "version": ["node_modules/electron/dist/electron", "--version"],
  "check": ["node_modules/electron/dist/electron"],
  "build": [["npm", "install"]],
  "run": ["node_modules/electron/dist/electron", ".", "{scenario}"],
  "env": {},
  "env_vsync_off": {},
  "size": ["node_modules/electron/dist", "main.js", "preload.js", "src"],
  "scenarios": ["hello", "list", "form", "dashboard", "editor", "cards", "app"]
}
```

| key | meaning |
|---|---|
| `toolkit` | the name in the result tables |
| `version` | a command that prints the toolkit version (run in the folder) |
| `check` | files that must exist before the harness can run the toolkit (the built binaries). Missing: the toolkit is listed as "not built" |
| `build` | commands that build everything, in order, run in the folder (`run.py --build`) |
| `run` | the command for one scenario. `{scenario}`, `{mode}`, `{frames}`, `{vsync}` and `{idle}` (idle seconds) are replaced. Paths are relative to the folder |
| `env` | extra environment variables for every run |
| `env_vsync_off` | extra environment variables for the scripted runs when vsync is off (start, idle and memory runs never get them; for toolkits that only take it from the environment, like Mesa's `vblank_mode=0`) |
| `size` | files and folders a user must ship for one app. `{scenario}` is replaced. The harness adds up their sizes |
| `scenarios` | the scenarios this toolkit has |
| `frames` | optional: fewer script frames for a scenario the toolkit is very slow in, like `{"editor": 20}`. The result tables show the frame count |

The harness always sets `BENCH_SCENARIO`, `BENCH_MODE`, `BENCH_FRAMES`,
`BENCH_VSYNC` and `BENCH_IDLE_S` in the environment too, so an app can
read either its arguments or the environment. It reads `RFBENCH ` lines
from both stdout and stderr, anywhere in the line (QML's `console.log`
writes to stderr with a prefix).
