// The web test of the hello app (examples/web_hello): run it as
// WebAssembly with no browser, send it input through the exported
// functions (as renderfi.js does for DOM events), and compare what it draws
// with the native reference (examples/web_hello/examples/web_hello_reference.rs).
//
//   node web/tests/hello.mjs out/web/web-hello/app.wasm reference.txt
//   deno run -A web/tests/hello.mjs out/web/web-hello/app.wasm reference.txt --pixels DIR
//
// - Always (Node or Deno): the bytes the app gives to the GPU for each step
//   must be the bytes of the reference (`step ...` lines in reference.txt).
// - With `--pixels DIR` and a real WebGPU (Deno): the app also draws with
//   the GPU into a texture, and the pixels are compared with the pictures
//   rf-vulkan made of the same steps (DIR/<step>.bgra). Glyph edges come
//   from two rasterizers (fatmap natively, rf-render's own on the web), so
//   a small part of the pixels may differ a little.
//
// scripts/test_web.sh runs both.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { instantiate } from "../renderfi.js";
import { frameLine, mockGpu, offscreenGpu, testHost } from "./host.mjs";

// The same numbers as TEST_SIZE and TEST_CLICK in examples/web_hello/src/lib.rs.
const [WIDTH, HEIGHT] = [640, 400];
const [X, Y] = [60, 110];

const [wasmPath, referencePath, flag, pixelDir] = process.argv.slice(2);
if (!wasmPath || !referencePath) {
  console.error("usage: hello.mjs <app.wasm> <reference.txt> [--pixels DIR]");
  process.exit(2);
}
const wasm = readFileSync(wasmPath);
// The build without the fonts in the program fetches its font from the
// page: here the test's host gives the file that build_web.sh put there.
const files = {};
try {
  files["fonts/NotoSans-Regular.ttf"] = new Uint8Array(readFileSync(`${dirname(wasmPath)}/fonts/NotoSans-Regular.ttf`));
} catch {
  // no such file: the fonts are in the program
}
const reference = readFileSync(referencePath, "utf8")
  .split("\n")
  .filter((l) => l.startsWith("step "));

/** Run the app through the steps of the reference. `after(name)` is called when a step has settled. */
async function play(gpu, after) {
  const host = testHost(gpu, files);
  const runtime = await instantiate(wasm, host);
  const x = runtime.exports;
  x.rf_web_resize(WIDTH, HEIGHT, 1);
  x.rf_web_appearance(0, 0, 0);
  runtime.run();
  const step = async (name, input) => {
    input?.();
    await host.settle();
    await after(name, host);
  };
  await step("start");
  await step("hover", () => x.rf_web_pointer(0, X, Y, 0, 0));
  await step("click", () => {
    x.rf_web_pointer(1, X, Y, 0, 0);
    x.rf_web_pointer(2, X, Y, 0, 0);
  });
  await step("leave", () => x.rf_web_pointer(3, 0, 0, 0, 0));
  return host;
}

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

// ---- the bytes for the GPU ----------------------------------------------------
{
  const gpu = mockGpu();
  const lines = [];
  let seen = 0;
  const host = await play(gpu, (name) => {
    // the last frame of the step is what the page shows after it
    const frames = gpu.frames.slice(seen).filter((f) => f.target === "canvas");
    seen = gpu.frames.length;
    lines.push(frames.length ? frameLine(name, frames.at(-1)) : `step ${name} (no frame)`);
  });
  for (const [i, want] of reference.entries()) {
    check(lines[i] === want, lines[i] === want ? lines[i] : `${lines[i]}\n     want ${want}`);
  }
  check(lines.length === reference.length, `${lines.length} steps`);
  if (lines.length !== reference.length) console.log(lines.map((l) => `     ${l}`).join("\n"));
  check([gpu.width, gpu.height].join() === [WIDTH, HEIGHT].join(), `the canvas is ${gpu.width} x ${gpu.height}`);
  check(host.title === "Hello renderfi", `the title is "${host.title}"`);
  check(host.cursor === "default", `the cursor after the pointer left is "${host.cursor}"`);
  check(gpu.shaders.length >= 2 && gpu.shaders.every((s) => s.includes("fn main(")), `${gpu.shaders.length} shaders`);
  check(gpu.textureWrites > 0, `${gpu.textureWrites} atlas uploads`);
  // warnings of the UI (markup or CSS it does not know) and errors
  const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
  check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");
}

// ---- the pixels of a real GPU ---------------------------------------------------
if (flag === "--pixels") {
  const adapter = await globalThis.navigator?.gpu?.requestAdapter();
  const device = await adapter?.requestDevice();
  if (!device) {
    console.log("SKIPPED the pixels: this runtime has no WebGPU (Deno has one)");
  } else {
    const errors = [];
    device.addEventListener("uncapturederror", (e) => errors.push(e.error.message));
    const gpu = offscreenGpu(device);
    await play(gpu, async (name) => {
      const got = await gpu.read();
      writeFileSync(`${pixelDir}/${name}.web.bgra`, got);
      let want;
      try {
        want = readFileSync(`${pixelDir}/${name}.bgra`);
      } catch {
        console.log(`SKIPPED ${name}: no native picture (no Vulkan?)`);
        return;
      }
      check(want.length === got.length, `${name}: ${gpu.width} x ${gpu.height} pixels`);
      // a pixel is off when a channel differs by more than a rounding step
      let off = 0;
      let worst = 0;
      let ink = 0;
      for (let i = 0; i < got.length; i += 4) {
        const d = Math.max(Math.abs(got[i] - want[i]), Math.abs(got[i + 1] - want[i + 1]), Math.abs(got[i + 2] - want[i + 2]));
        if (d > 2) off++;
        worst = Math.max(worst, d);
        if (got[i] !== got[0] || got[i + 1] !== got[1] || got[i + 2] !== got[2]) ink++;
      }
      const pixels = got.length / 4;
      console.log(`     ${name}: ${off} of ${pixels} pixels differ by more than 2 (${((100 * off) / pixels).toFixed(3)}%), the worst by ${worst}; ${ink} pixels are not background`);
      check(ink > 2000, `${name}: the app drew something`);
      // shapes are exact; only glyph edges differ (two rasterizers)
      check(off < pixels * 0.01, `${name}: at most 1% of the pixels differ from rf-vulkan's picture`);
      check(worst <= 96, `${name}: no pixel is far off (the worst differs by ${worst})`);
    });
    await device.queue.onSubmittedWorkDone?.();
    check(errors.length === 0, errors.length ? `WebGPU errors: ${errors.join("; ")}` : "no WebGPU validation errors");
  }
}

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
