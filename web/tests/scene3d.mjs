// The WebGPU test of the built-in 3D pipeline: the 3D views of
// examples/web_3d (the program web-3d-views) run as WebAssembly with no browser and draw with a real
// WebGPU into a texture. Their pixels are compared with the picture
// rf-vulkan made of the same views (examples/web_3d/examples/web_3d_reference.rs).
//
//   deno run -A web/tests/scene3d.mjs out/web/web-3d-views/app.wasm DIR
//
// DIR has the reference's picture (views.bgra) and its output
// (reference.txt: the box of each view).
//
// The views use every part of the pipeline: the shadings, lines, points,
// outlines, depth states, depth bias, base color textures (repeat, clamp,
// mirror, nearest), materials with all five maps, alpha mask and blend,
// double sided faces, 4x MSAA and scenes with one sample per pixel. The
// WGSL shaders are made from the GLSL ones (rf-shadergen) and the WebGPU
// passes are the ones of rf-vulkan, so every pixel must be the same.
//
// Node has no WebGPU: there the test only says so.

import { readFileSync, writeFileSync } from "node:fs";
import { instantiate } from "../renderfi.js";
import { offscreenGpu, testHost } from "./host.mjs";

// examples/web_3d/src/pipeline.rs: SIZE
const [WIDTH, HEIGHT] = [960, 480];
// The id view has four ids and the black around them; the others have many colors.
const fewest = (name) => (name === "ids" ? 5 : 9);

const [wasmPath, dir] = process.argv.slice(2);
if (!wasmPath || !dir) {
  console.error("usage: scene3d.mjs <app.wasm> <DIR>");
  process.exit(2);
}
const adapter = await globalThis.navigator?.gpu?.requestAdapter();
const device = await adapter?.requestDevice();
if (!device) {
  console.log("SKIPPED: this runtime has no WebGPU (Deno has one)");
  process.exit(0);
}
const views = readFileSync(`${dir}/reference.txt`, "utf8")
  .split("\n")
  .filter((l) => l.startsWith("view "))
  .map((l) => {
    const [, name, ...box] = l.split(" ");
    return { name, box: box.map(Number) };
  });

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

const errors = [];
device.addEventListener("uncapturederror", (e) => errors.push(e.error.message));
const gpu = offscreenGpu(device);
const host = testHost(gpu);
const runtime = await instantiate(readFileSync(wasmPath), host);
const x = runtime.exports;
x.rf_web_resize(WIDTH, HEIGHT, 1);
x.rf_web_appearance(0, 0, 0);
runtime.run();
await host.settle(8);

const got = await gpu.read();
writeFileSync(`${dir}/views.web.bgra`, got);
check(views.length === 6, `${views.length} views`);
let want = null;
try {
  want = readFileSync(`${dir}/views.bgra`);
} catch {
  console.log("SKIPPED the comparison: no native picture (no Vulkan?)");
}
// every view drew something: not all of it is one color
for (const { name, box } of views) {
  const [x0, y0, x1, y1] = box;
  const colors = new Set();
  for (let y = y0; y < y1; y += 7) for (let px = x0; px < x1; px += 7) colors.add(new DataView(got.buffer).getUint32((y * WIDTH + px) * 4, true));
  check(colors.size >= fewest(name), `${name}: the view has a picture (${colors.size} colors in a sample of its pixels)`);
}
if (want) {
  check(want.length === got.length, `${gpu.width} x ${gpu.height} pixels`);
  for (const { name, box } of views) {
    const [x0, y0, x1, y1] = box;
    let [off, worst, first] = [0, 0, null];
    for (let y = y0; y < y1; y++) {
      for (let px = x0; px < x1; px++) {
        const i = (y * WIDTH + px) * 4;
        const d = Math.max(Math.abs(got[i] - want[i]), Math.abs(got[i + 1] - want[i + 1]), Math.abs(got[i + 2] - want[i + 2]), Math.abs(got[i + 3] - want[i + 3]));
        if (d === 0) continue;
        off++;
        if (d > worst) [worst, first] = [d, `${px},${y}`];
      }
    }
    const pixels = (x1 - x0) * (y1 - y0);
    console.log(`     ${name}: ${off} of ${pixels} pixels differ from rf-vulkan's${off ? `, the worst by ${worst} (at ${first})` : ""}`);
    check(off === 0, `${name}: the same pixels as rf-vulkan's picture`);
  }
}
await device.queue.onSubmittedWorkDone?.();
check(errors.length === 0, errors.length ? `WebGPU errors: ${errors.slice(0, 4).join("; ")}` : "no WebGPU validation errors");
const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
