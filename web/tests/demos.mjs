// Open demos of the showcase in its web build, one by one, by the page's
// address (`index.html?demo=text/math`), and check each: it draws, it is
// not the first demo, and the console stays clean (the showcase writes the
// problems of a demo there: CSS or markup it does not know, a demo that
// waits for work). With a real WebGPU (Deno) each demo is also drawn by
// the GPU, with no validation error.
//
//   node web/tests/demos.mjs out/web/showcase/app.wasm text/math widgets/charts
//   deno run -A web/tests/demos.mjs out/web/showcase/app.wasm --pixels DIR text/math
//
// `id@x,y` also clicks at x, y (in a 1280 x 820 window) after the start,
// for a button of the demo: the picture must change.
//
// scripts/test_web.sh runs it for the demos that need crates the web build
// once left out (math, charts, Markdown, forms, the store, requests, image
// files and fonts).

import { readFileSync, writeFileSync } from "node:fs";
import { instantiate } from "../renderfi.js";
import { fnv, mockGpu, offscreenGpu, testHost } from "./host.mjs";

const args = process.argv.slice(2);
const wasmPath = args.shift();
let pixelDir = null;
if (args[0] === "--pixels") {
  args.shift();
  pixelDir = args.shift();
}
const demos = args.map((arg) => {
  const [id, at] = arg.split("@");
  return { id, at: at?.split(",").map(Number) };
});
if (!wasmPath || demos.length === 0) {
  console.error("usage: demos.mjs <app.wasm> [--pixels DIR] <demo id>...");
  process.exit(2);
}
const wasm = readFileSync(wasmPath);
const [WIDTH, HEIGHT] = [1280, 820];

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

/** Start the app at `?demo=<id>` (no id: the first demo), let it run a
 * second with two clicks on the stage, and give the host. `after(label)`
 * runs once the start has settled and at the end. */
async function open(gpu, { id, at } = {}, after) {
  const host = testHost(gpu);
  host.location = { pathname: "/", search: id ? `?demo=${encodeURIComponent(id)}` : "", hash: "" };
  const runtime = await instantiate(wasm, host);
  const x = runtime.exports;
  x.rf_web_resize(WIDTH, HEIGHT, 1);
  x.rf_web_appearance(1, 0, 0);
  runtime.run();
  await host.settle(4);
  for (let i = 0; i < 4; i++) await host.advance(1000 / 60);
  await after?.("start", host);
  for (const [fx, fy] of [[0.55, 0.45], [0.7, 0.6]]) {
    x.rf_web_pointer(1, WIDTH * fx, HEIGHT * fy, 0, 0);
    x.rf_web_pointer(2, WIDTH * fx, HEIGHT * fy, 0, 0);
    await host.settle(4);
  }
  for (let i = 0; i < 60; i++) await host.advance(1000 / 60);
  if (at) {
    await after?.("before", host);
    x.rf_web_pointer(0, at[0], at[1], 0, 0);
    x.rf_web_pointer(1, at[0], at[1], 0, 0);
    x.rf_web_pointer(2, at[0], at[1], 0, 0);
    await host.settle(4);
    for (let i = 0; i < 60; i++) await host.advance(1000 / 60);
  }
  await after?.("end", host);
  return host;
}

/** The hash of the first frame drawn on the canvas. */
async function firstPicture(demo) {
  const gpu = mockGpu();
  let first = null;
  const last = {};
  const host = await open(gpu, demo, (label) => {
    const canvas = gpu.frames.filter((f) => f.target === "canvas");
    first ??= canvas[0];
    last[label] = canvas.at(-1) && fnv(canvas.at(-1).instances);
  });
  return { host, gpu, last, first: first ? fnv(first.instances) : null };
}

const home = await firstPicture();
check(home.first !== null, "the first demo draws");

for (const demo of demos) {
  const id = demo.id;
  const { host, gpu, first, last } = await firstPicture(demo);
  const frames = gpu.frames.filter((f) => f.target === "canvas").length;
  check(frames >= 2 && first !== home.first, `${id}: ${frames} frames, and the first is not the first demo's`);
  if (demo.at) check(last.before !== last.end, `${id}: a click at ${demo.at} changes the picture`);
  const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
  check(notes.length === 0, notes.length ? `${id}: the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : `${id}: no warnings and no errors in the console`);
}

if (pixelDir) {
  const adapter = await globalThis.navigator?.gpu?.requestAdapter();
  const device = await adapter?.requestDevice();
  if (!device) {
    console.log("SKIPPED the pixels: this runtime has no WebGPU (Deno has one)");
  } else {
    for (const demo of demos) {
      const id = demo.id;
      const errors = [];
      const listen = (e) => errors.push(e.error.message);
      device.addEventListener("uncapturederror", listen);
      const gpu = offscreenGpu(device);
      await open(gpu, demo, async (label) => {
        if (label !== "end") return;
        const bgra = await gpu.read();
        const rgb = new Uint8Array(gpu.width * gpu.height * 3);
        let ink = 0;
        for (let i = 0, o = 0; i < bgra.length; i += 4, o += 3) {
          rgb[o] = bgra[i + 2];
          rgb[o + 1] = bgra[i + 1];
          rgb[o + 2] = bgra[i];
          if (bgra[i] !== bgra[0] || bgra[i + 1] !== bgra[1] || bgra[i + 2] !== bgra[2]) ink++;
        }
        const header = new TextEncoder().encode(`P6\n${gpu.width} ${gpu.height}\n255\n`);
        const file = new Uint8Array(header.length + rgb.length);
        file.set(header);
        file.set(rgb, header.length);
        writeFileSync(`${pixelDir}/showcase-demo-${id.replace("/", "-")}.ppm`, file);
        check(ink > 5000, `${id}: the GPU drew a picture (${ink} pixels are not background)`);
      });
      await device.queue.onSubmittedWorkDone?.();
      device.removeEventListener("uncapturederror", listen);
      check(errors.length === 0, errors.length ? `${id}: WebGPU errors: ${errors.slice(0, 3).join("; ")}` : `${id}: no WebGPU validation errors`);
    }
  }
}

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
