// A smoke test for any renderfi web app: start it with no browser, send
// it input, and check that it draws and that nothing fails.
//
//   node web/tests/smoke.mjs out/web/showcase/app.wasm 1280 820
//   deno run -A web/tests/smoke.mjs out/web/showcase/app.wasm 1280 820 --pixels DIR
//
// - Always: the app starts, draws frames, takes pointer, wheel and key
//   input (a click somewhere in the window changes what it draws), asks
//   for no import the loader does not have, and writes no error.
// - With `--pixels DIR` and a real WebGPU (Deno): every frame is drawn by
//   the GPU with no validation error, the picture is not empty, and it is
//   saved as DIR/<name>-<step>.ppm to look at. `--colors N` after DIR: the
//   first picture has at least N different colors (an app whose first
//   frame must already show its 3D views or images).
//
// scripts/test_web.sh runs it for the showcase and the game HUD.

import { readFileSync, writeFileSync } from "node:fs";
import { basename, dirname } from "node:path";
import { instantiate } from "../renderfi.js";
import { fnv, mockGpu, offscreenGpu, testHost } from "./host.mjs";

const [wasmPath, w, h, flag, pixelDir, colorsFlag, minColors] = process.argv.slice(2);
const [WIDTH, HEIGHT] = [Number(w) || 1280, Number(h) || 820];
if (!wasmPath) {
  console.error("usage: smoke.mjs <app.wasm> [width height] [--pixels DIR]");
  process.exit(2);
}
const name = basename(dirname(wasmPath));
const wasm = readFileSync(wasmPath);

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

/** Start the app and run the steps. `after(step, host)` is called when each has settled. */
async function play(gpu, after) {
  const host = testHost(gpu);
  const runtime = await instantiate(wasm, host);
  const x = runtime.exports;
  x.rf_web_resize(WIDTH, HEIGHT, 1);
  x.rf_web_appearance(1, 0, 0);
  runtime.run();
  const step = async (label, input) => {
    input?.();
    await host.settle(4);
    // an app that paces itself with a timer (a game loop) draws when time passes
    for (let i = 0; i < 4; i++) await host.advance(1000 / 60);
    await after(label, host);
  };
  await step("start");
  // the pointer goes across the window, then clicks in four places
  await step("move", () => {
    for (let i = 1; i < 8; i++) x.rf_web_pointer(0, (WIDTH * i) / 8, (HEIGHT * i) / 8, 0, 0);
  });
  let n = 0;
  for (const [fx, fy] of [[0.1, 0.3], [0.1, 0.5], [0.5, 0.5], [0.9, 0.1]]) {
    await step(`click${++n}`, () => {
      x.rf_web_pointer(1, WIDTH * fx, HEIGHT * fy, 0, 0);
      x.rf_web_pointer(2, WIDTH * fx, HEIGHT * fy, 0, 0);
    });
  }
  await step("wheel", () => x.rf_web_wheel(0, 3, 1, 0));
  await step("keys", () => {
    for (const key of ["Tab", "ArrowDown", "Enter", "Escape"]) {
      x.rf_web_key(1, 0, 0, ...runtime.giveText(key), ...runtime.giveText(key));
      x.rf_web_key(0, 0, 0, ...runtime.giveText(key), ...runtime.giveText(key));
    }
  });
  await step("resize", () => x.rf_web_resize(WIDTH - 200, HEIGHT - 100, 2));
  await step("blur", () => x.rf_web_focus(0));
  return host;
}

{
  const gpu = mockGpu();
  const seen = new Set();
  let frames = 0;
  let most = 0;
  const host = await play(gpu, (label) => {
    const canvas = gpu.frames.filter((f) => f.target === "canvas");
    for (const f of canvas.slice(frames)) {
      seen.add(fnv(f.instances));
      most = Math.max(most, f.instances.length / 48);
    }
    console.log(`     ${label}: ${canvas.length - frames} frame(s)`);
    frames = canvas.length;
  });
  check(frames >= 3, `${frames} frames were drawn`);
  check(most >= 10, `the largest frame has ${most} instances`);
  check(seen.size >= 3, `${seen.size} different pictures: input changes what is drawn`);
  check(gpu.width === (WIDTH - 200) * 2 && gpu.height === (HEIGHT - 100) * 2, `after the resize the canvas is ${gpu.width} x ${gpu.height}`);
  // warnings of the UI (markup or CSS it does not know) and errors
  const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
  check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");
}

if (flag === "--pixels") {
  const adapter = await globalThis.navigator?.gpu?.requestAdapter();
  const device = await adapter?.requestDevice();
  if (!device) {
    console.log("SKIPPED the pixels: this runtime has no WebGPU (Deno has one)");
  } else {
    const errors = [];
    device.addEventListener("uncapturederror", (e) => errors.push(e.error.message));
    const gpu = offscreenGpu(device);
    await play(gpu, async (label) => {
      if (!["start", "click2", "keys", "resize"].includes(label)) return;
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
      writeFileSync(`${pixelDir}/${name}-${label}.ppm`, file);
      check(ink > 5000, `${label}: the GPU drew a picture (${ink} pixels are not background)`);
      if (label === "start" && colorsFlag === "--colors") {
        const colors = new Set();
        for (let i = 0; i < bgra.length; i += 4) colors.add((bgra[i] << 16) | (bgra[i + 1] << 8) | bgra[i + 2]);
        check(colors.size >= Number(minColors), `start: the first picture has ${colors.size} colors (at least ${minColors})`);
      }
    });
    await device.queue.onSubmittedWorkDone?.();
    check(errors.length === 0, errors.length ? `WebGPU errors: ${errors.slice(0, 3).join("; ")}` : "no WebGPU validation errors");
  }
}

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
