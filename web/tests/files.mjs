// The web test of the file picker, drops of files and downloads
// (crates/rf-services/src/backend/web.rs and `pickFiles` in renderfi.js),
// with the modeler: Node or Deno, no browser.
//
//   deno run -A web/tests/files.mjs out/web/modeler/app.wasm
//
// The loader's own `<input type="file">` code runs on a small fake DOM:
// 1. File > Open with the mouse, and Ctrl+O: the picker must be opened
//    while the page's pointer or key event runs. A browser shows the
//    picker only then ("user activation"); from a later frame or a timer
//    it does nothing.
// 2. The picker's `change` event with a GLB: the model must load (the
//    modeler writes "opened <url>"), and the app must draw a new frame
//    with no further input. After Ctrl+O a `.gltf` and its `.bin` are
//    picked together: the buffer is found by its name.
// 3. A GLB dropped onto the outliner loads too.
// 4. File > Save gives a download with the scene in it.
// No warning and no error may be written (a panic is an error).
//
// scripts/test_web.sh runs it for the modeler. scripts/test_web_browser.sh
// does the same in a real Chromium.

import { readFileSync } from "node:fs";
import { instantiate } from "../renderfi.js";
import { mockGpu, testHost, triangleGlb } from "./host.mjs";

const [wasmPath] = process.argv.slice(2);
if (!wasmPath) {
  console.error("usage: files.mjs <modeler app.wasm>");
  process.exit(2);
}

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

const glb = triangleGlb;

// ---- the fake DOM: what pickFiles uses ----

/** True while the test runs a page event (pointer or key). */
let inEvent = false;
/** The inputs the loader clicked, and whether each click was inside an event. */
const pickers = [];
globalThis.document = {
  body: { append() {} },
  createElement(tag) {
    const listeners = {};
    const el = {
      tag,
      style: {},
      files: null,
      addEventListener: (type, f) => (listeners[type] ??= []).push(f),
      dispatch: (type) => (listeners[type] ?? []).forEach((f) => f({ type, target: el })),
      remove() {},
      click() {
        pickers.push({ input: el, inEvent });
      },
    };
    return el;
  },
};

// ---- the app ----

const [W, H] = [1600, 1000];
const gpu = mockGpu();
const host = testHost(gpu);
// blob: URLs are read with the runtime's own fetch, as in a page
host.fetch = async (url) => {
  const r = await fetch(url);
  return { status: r.status, bytes: new Uint8Array(await r.arrayBuffer()) };
};
const downloads = [];
host.download = (name, bytes) => downloads.push({ name, text: new TextDecoder().decode(bytes) });
const runtime = await instantiate(readFileSync(wasmPath), host);
const x = runtime.exports;
x.rf_web_resize(W, H, 1);
x.rf_web_appearance(1, 0, 0);
runtime.run();

const frames = () => gpu.frames.filter((f) => f.target === "canvas").length;
/** Run what waits; the modeler looks for loaded files on a 20 ms timer. */
async function settle() {
  await host.settle(4);
  for (let i = 0; i < 10; i++) await host.advance(20);
}
const event = (f) => {
  inEvent = true;
  try {
    f();
  } finally {
    inEvent = false;
  }
};
const click = async (px, py) => {
  event(() => x.rf_web_pointer(0, px, py, 0, 0));
  await settle();
  event(() => x.rf_web_pointer(1, px, py, 0, 0));
  event(() => x.rf_web_pointer(2, px, py, 0, 0));
  await settle();
};
const key = (name, code, mods) => {
  event(() => x.rf_web_key(1, 0, mods, ...runtime.giveText(name), ...runtime.giveText(code)));
  event(() => x.rf_web_key(0, 0, mods, ...runtime.giveText(name), ...runtime.giveText(code)));
};
const opened = (name) => host.logs.filter(([, t]) => t.startsWith("opened blob:") && t.endsWith(`#${name}`)).length;

/** Answer the last picker with `files`, as a browser does: `files`, then `change`. */
async function choose(files) {
  const p = pickers.at(-1);
  p.input.files = files;
  p.input.dispatch("change");
  const before = frames();
  // no more input: the answer itself must wake the app
  await settle();
  return frames() - before;
}

await settle();

// 1 and 2. File > Open (the menu bar's "File", then "Open..." in its menu)
const FILE = [141, 13];
await click(...FILE);
await click(FILE[0] + 30, FILE[1] + 49);
check(pickers.length === 1, `File > Open opened the file picker (${pickers.length} picker(s))`);
check(pickers[0]?.inEvent === true, "the picker was opened inside the pointer event (user activation)");
check(pickers[0]?.input.accept.split(",").includes(".glb"), `the picker accepts .glb files ('${pickers[0]?.input.accept}')`);
if (pickers.length) {
  const drawn = await choose([new File([glb("PickedTriangle")], "picked.glb")]);
  check(opened("picked.glb") === 1, "the picked GLB opened");
  check(drawn > 0, `the app drew ${drawn} frame(s) after the answer, with no input`);
}

// Ctrl+O
key("o", "KeyO", 2);
await settle();
check(pickers.length === 2 && pickers[1].inEvent, "Ctrl+O opened the picker inside the key event");
if (pickers.length === 2) {
  // a .gltf with its buffer in a .bin file, chosen together: found by name
  const bytes = glb("SplitTriangle");
  const v = new DataView(bytes.buffer);
  const jsonLength = v.getUint32(12, true);
  const json = JSON.parse(new TextDecoder().decode(bytes.subarray(20, 20 + jsonLength)));
  json.buffers[0].uri = "split%20buffer.bin";
  const bin = bytes.subarray(20 + jsonLength + 8);
  await choose([new File([JSON.stringify(json)], "split.gltf"), new File([bin], "split buffer.bin")]);
  check(opened("split.gltf") === 1, "the .gltf picked with its .bin after Ctrl+O opened");
}

// 3. a GLB dropped onto the outliner: added to the scene
const url = `${URL.createObjectURL(new File([glb("DroppedTriangle")], "dropped.glb"))}#dropped.glb`;
const [dx, dy] = [W - 150, 200];
x.rf_web_drag(0, dx, dy, 1);
await settle();
x.rf_web_drag(1, dx, dy, 1);
await settle();
x.rf_web_drop(dx, dy, 1, ...runtime.giveText(url));
await settle();
check(opened("dropped.glb") === 1, "the dropped GLB opened");

// 4. File > Save: a download
await click(...FILE);
await click(FILE[0] + 30, FILE[1] + 71);
const saved = downloads.at(-1);
check(saved?.name.endsWith(".rfscene"), `File > Save gave a download ('${saved?.name}')`);
check(saved?.text.includes("SplitTriangle") && saved?.text.includes("DroppedTriangle"), "the saved scene has the last opened and the dropped model");

const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
