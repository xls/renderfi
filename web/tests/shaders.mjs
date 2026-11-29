// Compile the WGSL shaders (shaders/wgsl) with a real WebGPU: every
// variant, as rf-webgpu cuts them (crates/rf-webgpu/src/shaders.rs). Deno
// has WebGPU; Node has not, and there this script only says so.
//
//   deno run -A web/tests/shaders.mjs
//
// It needs no build of the program, so it is the quick check after a
// change to a shader. scripts/test_web.sh runs it first.

import { readFileSync } from "node:fs";

/** The same cut as `rf_webgpu::shaders::cut`: the lines between
 * `// #ifdef NAME` and `// #endif` stay when NAME is in `defines`. */
function cut(source, defines) {
  const out = [];
  let skip = false;
  for (const line of source.split("\n")) {
    const text = line.trim();
    if (text.startsWith("// #ifdef ")) skip = !defines.includes(text.slice("// #ifdef ".length));
    else if (text === "// #endif") skip = false;
    else if (!skip && text !== "" && !text.startsWith("//")) out.push(line.split(" // ")[0].trimEnd());
  }
  return `${out.join("\n")}\n`;
}

const adapter = await globalThis.navigator?.gpu?.requestAdapter();
const device = await adapter?.requestDevice();
if (!device) {
  console.log("SKIPPED: this runtime has no WebGPU (Deno has one)");
  process.exit(0);
}
const folder = new URL("../../shaders/wgsl/", import.meta.url);
let failed = 0;
// each file with the defines of each variant rf-webgpu makes of it
for (const [file, variants] of [
  ["ui.vert.wgsl", [[]]],
  ["ui.frag.wgsl", [[], ["TRANSFORMS"], ["TRANSFORMS", "EFFECTS"]]],
  ["mesh3d.vert.wgsl", [[], ["MATERIAL"]]],
  ["mesh3d.frag.wgsl", [[], ["TEXTURED"]]],
  ["mesh3d.material.frag.wgsl", [[]]],
]) {
  const source = readFileSync(new URL(file, folder), "utf8");
  for (const defines of variants) {
    const label = `${file}${defines.length ? ` (${defines.join(" ")})` : ""}`;
    device.pushErrorScope("validation");
    const module = device.createShaderModule({ code: cut(source, defines) });
    const info = await module.getCompilationInfo();
    const error = await device.popErrorScope();
    const errors = info.messages.filter((m) => m.type === "error").map((m) => `${m.lineNum}:${m.linePos} ${m.message}`);
    if (error) errors.push(error.message);
    console.log(`${errors.length ? "FAIL" : "ok  "} ${label}${errors.length ? `\n     ${errors.join("\n     ")}` : ""}`);
    failed += errors.length;
  }
}
process.exit(failed ? 1 : 0);
