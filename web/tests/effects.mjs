// The WebGPU test of effect layers: the effects gallery (examples/web_effects,
// the page of examples/effects) runs as WebAssembly with no browser and
// draws with a real WebGPU into a texture. Its pixels are compared with the
// pictures rf-vulkan made of the same steps
// (examples/web_effects/examples/web_effects_reference.rs).
//
//   deno run -A web/tests/effects.mjs out/web/web-effects/app.wasm DIR
//
// DIR has the reference's pictures (<step>.bgra) and its output
// (reference.txt: the places it clicked, and the boxes of vector paths).
//
// What must match: every pixel outside the boxes of vector paths, exactly.
// The GPU builder makes the same instances in WebAssembly as natively, and
// the WGSL shaders compute what the GLSL ones do, so blur passes, colour
// matrices, blend modes, masks, opacity, backdrops and 3D give the same
// bytes. Inside the box of a path the pixels may differ a little: the web
// build draws paths into the atlas with its own rasterizer
// (rf-render/src/raster.rs), native builds with fatmap. In the gallery
// those are the two masks (paths filled with a gradient: a step of 1 or 2
// here and there) and the carousel's arrows (icons: a few edge pixels).
//
// The steps: the gallery at rest
// (glass that blurs a picture with backdrop-filter, group opacity, four
// blend modes, two masks, styled boxes, box shadows, a carousel with 3D
// slides), after a click on "Go" (a pill that blurs the stripes behind it),
// after a click on the card (it turns over in 3D), and two demos of the
// showcase (the key D: a cube in 3D, and dashed, dotted and per-side
// borders). Every animation runs to its end before a picture is taken.
//
// Node has no WebGPU: there the test only says so.

import { readFileSync, writeFileSync } from "node:fs";
import { instantiate } from "../renderfi.js";
import { offscreenGpu, testHost } from "./host.mjs";

// examples/effects/demo.rs: SIZE
const [WIDTH, HEIGHT] = [1100, 800];
// Frames for one step: more than every transition of the gallery takes.
const FRAMES = 180;

const [wasmPath, dir] = process.argv.slice(2);
if (!wasmPath || !dir) {
  console.error("usage: effects.mjs <app.wasm> <DIR>");
  process.exit(2);
}
const adapter = await globalThis.navigator?.gpu?.requestAdapter();
const device = await adapter?.requestDevice();
if (!device) {
  console.log("SKIPPED: this runtime has no WebGPU (Deno has one)");
  process.exit(0);
}
const lines = readFileSync(`${dir}/reference.txt`, "utf8").split("\n");
const clicks = lines
  .filter((l) => l.startsWith("click "))
  .map((l) => {
    const [, name, x, y] = l.split(" ");
    return { name, x: Number(x), y: Number(y) };
  });
/** The boxes of the vector paths of a step: x0 y0 x1 y1. */
const loose = (name) =>
  lines
    .filter((l) => l.startsWith(`loose ${name} `))
    .map((l) => l.split(" ").slice(2).map(Number));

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

/** Compare the canvas with rf-vulkan's picture of the step. */
async function compare(name) {
  const got = await gpu.read();
  writeFileSync(`${dir}/${name}.web.bgra`, got);
  let want;
  try {
    want = readFileSync(`${dir}/${name}.bgra`);
  } catch {
    console.log(`SKIPPED ${name}: no native picture (no Vulkan?)`);
    return;
  }
  check(want.length === got.length, `${name}: ${gpu.width} x ${gpu.height} pixels`);
  const boxes = loose(name);
  // [outside the boxes of paths, inside them]: pixels that differ, the worst difference
  const off = [0, 0];
  const worst = [0, 0];
  let first = null;
  for (let i = 0; i < got.length; i += 4) {
    const d = Math.max(Math.abs(got[i] - want[i]), Math.abs(got[i + 1] - want[i + 1]), Math.abs(got[i + 2] - want[i + 2]), Math.abs(got[i + 3] - want[i + 3]));
    if (d === 0) continue;
    const [px, py] = [(i / 4) % gpu.width, Math.floor(i / 4 / gpu.width)];
    const inside = boxes.some(([x0, y0, x1, y1]) => px >= x0 && px < x1 && py >= y0 && py < y1) ? 1 : 0;
    off[inside]++;
    worst[inside] = Math.max(worst[inside], d);
    if (!inside) first ??= `${px},${py}`;
  }
  const pixels = got.length / 4;
  console.log(`     ${name}: outside the ${boxes.length} boxes of paths ${off[0]} pixels differ; inside them ${off[1]} (the worst by ${worst[1]})`);
  check(off[0] === 0, `${name}: the same pixels as rf-vulkan's picture outside the paths${off[0] ? ` (the first that differs: ${first}, the worst by ${worst[0]})` : ""}`);
  check(off[1] < pixels * 0.01, `${name}: in the paths, less than 1% of all pixels differ`);
}

await host.settle(FRAMES);
await compare("start");
for (const { name, x: px, y: py } of clicks) {
  x.rf_web_pointer(0, px, py, 0, 0);
  x.rf_web_pointer(1, px, py, 0, 0);
  x.rf_web_pointer(2, px, py, 0, 0);
  await host.settle(FRAMES);
  await compare(name);
}
check(clicks.length === 2, `${clicks.length} clicks`);
// the key D: two demos of the showcase (a cube in 3D; dashed, dotted and per-side borders)
for (const pressed of [1, 0]) x.rf_web_key(pressed, 0, 0, ...runtime.giveText("d"), ...runtime.giveText("KeyD"));
await host.settle(FRAMES);
await compare("demos");
await device.queue.onSubmittedWorkDone?.();
check(errors.length === 0, errors.length ? `WebGPU errors: ${errors.slice(0, 4).join("; ")}` : "no WebGPU validation errors");
const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
