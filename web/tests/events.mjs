// The web test of the window backend (crates/rf-platform/src/backend/web):
// send the probe app (examples/web_hello/src/events.rs) what renderfi.js
// sends for DOM events, and check the `rf_platform::Event`s it gets and
// what it asks of the page. Node or Deno; no browser, no GPU.
//
//   node web/tests/events.mjs out/web/web-events/app.wasm
//
// scripts/test_web.sh runs it.

import { readFileSync } from "node:fs";
import { instantiate } from "../renderfi.js";
import { mockGpu, testHost } from "./host.mjs";

const [wasmPath] = process.argv.slice(2);
if (!wasmPath) {
  console.error("usage: events.mjs <app.wasm>");
  process.exit(2);
}

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

const host = testHost(mockGpu());
const calls = [];
for (const name of ["ime", "pointerLock", "fullscreen", "focus"]) host[name] = (...args) => calls.push([name, ...args]);
const runtime = await instantiate(readFileSync(wasmPath), host);
const x = runtime.exports;
const text = (s) => runtime.giveText(s);

/** The lines the app wrote since the last call (its events). */
let read = 0;
const lines = () => {
  const out = host.logs.slice(read).map(([, line]) => line);
  read = host.logs.length;
  return out;
};
/** Run `input`, let the app settle, and compare the lines it wrote. */
async function expect(what, input, want) {
  input();
  await host.settle();
  const got = lines();
  const same = got.length === want.length && got.every((line, i) => (want[i] instanceof RegExp ? want[i].test(line) : line === want[i]));
  check(same, same ? what : `${what}\n     got  ${got.join("\n          ")}\n     want ${want.join("\n          ")}`);
}

const W = "window: WindowId(1)";
const mods = (shift = false, ctrl = false, alt = false, logo = false) => `mods: Modifiers { shift: ${shift}, ctrl: ${ctrl}, alt: ${alt}, logo: ${logo} }`;
const key = (name, code, pressed, bits = 0, repeat = 0) => x.rf_web_key(pressed ? 1 : 0, repeat, bits, ...text(name), ...text(code));

// the page tells the size and the look before the program starts
x.rf_web_resize(800.4, 600, 2);
x.rf_web_appearance(1, 0, 0);
await expect("the first events of the window", () => runtime.run(), [
  "backend Web appearance Appearance { dark: true, accent: None, reduced_motion: false, high_contrast: false, scroll_jump: false, pointer: PointerDevices { pointer: Fine, hover: true, any_fine: true, any_coarse: false, any_hover: true } }",
  `Resized { ${W}, width: 800, height: 600, scale: 2.0 }`,
  `RedrawRequested { ${W} }`,
  /^appearance Appearance \{ dark: true.* size \(800, 600, 2\.0\)$/,
]);
check(host.title === "events", `the title is "${host.title}"`);

await expect("a pointer move", () => x.rf_web_pointer(0, 10.5, 20, 0, 0), [`PointerMoved { ${W}, x: 10.5, y: 20.0 }`]);
await expect("a press of the right button with Shift and Ctrl", () => x.rf_web_pointer(1, 30, 40, 2, 3), [
  `PointerMoved { ${W}, x: 30.0, y: 40.0 }`,
  `PointerButton { ${W}, x: 30.0, y: 40.0, button: Right, pressed: true, ${mods(true, true)} }`,
]);
await expect("its release", () => x.rf_web_pointer(2, 30, 40, 2, 0), [
  `PointerMoved { ${W}, x: 30.0, y: 40.0 }`,
  `PointerButton { ${W}, x: 30.0, y: 40.0, button: Right, pressed: false, ${mods()} }`,
]);
await expect("the back button", () => x.rf_web_pointer(1, 1, 1, 3, 0), [`PointerMoved { ${W}, x: 1.0, y: 1.0 }`, `PointerButton { ${W}, x: 1.0, y: 1.0, button: Other(8), pressed: true, ${mods()} }`]);
await expect("the pointer leaves", () => x.rf_web_pointer(3, 0, 0, 0, 0), [`PointerLeft { ${W} }`]);
// pointerType "touch" (2) and "pen" (1), with their pointerId
const finger = (phase, px, py, id) => `Pointer { ${W}, x: ${px.toFixed(1)}, y: ${py.toFixed(1)}, phase: ${phase}, kind: Touch, id: ${id}, button: Left, ${mods()} }`;
await expect("a finger touches", () => x.rf_web_pointer(1, 5, 6, 0, 0, 2, 7), [finger("Down", 5, 6, 7)]);
await expect("a second finger touches and moves", () => {
  x.rf_web_pointer(1, 50, 6, 0, 0, 2, 8);
  x.rf_web_pointer(0, 52, 9, 0, 0, 2, 8);
}, [finger("Down", 50, 6, 8), finger("Moved", 52, 9, 8)]);
await expect("the fingers lift, one is cancelled", () => {
  x.rf_web_pointer(2, 52, 9, 0, 0, 2, 8);
  x.rf_web_pointer(4, 5, 6, 0, 0, 2, 7);
}, [finger("Up", 52, 9, 8), finger("Cancelled", 5, 6, 7)]);
await expect("a pen hovers and leaves", () => {
  x.rf_web_pointer(0, 3, 4, 0, 0, 1, 2);
  x.rf_web_pointer(3, 3, 4, 0, 0, 1, 2);
}, [`Pointer { ${W}, x: 3.0, y: 4.0, phase: Moved, kind: Pen, id: 2, button: Left, ${mods()} }`, `Pointer { ${W}, x: 3.0, y: 4.0, phase: Left, kind: Pen, id: 2, button: Left, ${mods()} }`]);
await expect("a cancelled mouse pointer leaves", () => x.rf_web_pointer(4, 0, 0, 0, 0, 0, 1), [`PointerLeft { ${W} }`]);

await expect("a wheel in pixels", () => x.rf_web_wheel(1.5, -20, 0, 4), [`Wheel { ${W}, dx: 1.5, dy: -20.0, ${mods(false, false, true)}, source: Unknown }`]);
await expect("a wheel notch (3 lines)", () => x.rf_web_wheel(0, 3, 1, 0), [`Wheel { ${W}, dx: 0.0, dy: 48.0, ${mods()}, source: Wheel }`]);
await expect("a wheel page", () => x.rf_web_wheel(0, 1, 2, 0), [`Wheel { ${W}, dx: 0.0, dy: 600.0, ${mods()}, source: Wheel }`]);

// keys: the answer says whether the page keeps its own handling
let handled;
await expect("a letter key", () => (handled = key("a", "KeyA", true)), [`Key { ${W}, key: Char('a'), pressed: true, repeat: false, ${mods()} }`]);
check(handled === 0, "a key that types text is left to the text field");
await expect("a held key", () => key("A", "KeyA", true, 1, 1), [`Key { ${W}, key: Char('a'), pressed: true, repeat: true, ${mods(true)} }`]);
await expect("a key release", () => key("a", "KeyA", false), [`Key { ${W}, key: Char('a'), pressed: false, repeat: false, ${mods()} }`]);
await expect("Enter", () => (handled = key("Enter", "Enter", true)), [`Key { ${W}, key: Enter, pressed: true, repeat: false, ${mods()} }`]);
check(handled === 1, "a named key is the app's (the page calls preventDefault)");
await expect("an arrow, F5 and the number pad", () => {
  key("ArrowLeft", "ArrowLeft", true);
  handled = key("F5", "F5", true);
  key("7", "Numpad7", true);
}, [`Key { ${W}, key: Left, pressed: true, repeat: false, ${mods()} }`, `Key { ${W}, key: F(5), pressed: true, repeat: false, ${mods()} }`, `Key { ${W}, key: Numpad('7'), pressed: true, repeat: false, ${mods()} }`]);
check(handled === 0, "F5 stays the browser's (reload)");

await expect("typed text", () => x.rf_web_text(...text("é")), [`Text { ${W}, text: "é" }`]);
await expect("typed emoji stay whole (UTF-8, no halves)", () => x.rf_web_text(...text("\u{1F44B}\u{1F3FD}\u{1F1F3}\u{1F1F4}")), [`Text { ${W}, text: "\u{1F44B}\u{1F3FD}\u{1F1F3}\u{1F1F4}" }`]);
await expect("IME: text while it is composed", () => x.rf_web_composition(0, ...text("ni")), [`ImePreedit { ${W}, text: "ni", cursor: Some((2, 2)) }`]);
await expect("IME: the composed text", () => x.rf_web_composition(1, ...text("你")), [`ImePreedit { ${W}, text: "", cursor: None }`, `Text { ${W}, text: "你" }`]);

await expect("the focus comes", () => x.rf_web_focus(1), [`Focused { ${W}, focused: true }`]);
await expect("the same focus again says nothing", () => x.rf_web_focus(1), []);
await expect("IME: a lost focus ends the composition", () => {
  x.rf_web_composition(0, ...text("ha"));
  x.rf_web_focus(0);
}, [`ImePreedit { ${W}, text: "ha", cursor: Some((2, 2)) }`, `ImePreedit { ${W}, text: "", cursor: None }`, `Focused { ${W}, focused: false }`]);

// the clipboard: Ctrl+C writes, Ctrl+V asks and the answer comes later
await expect("Ctrl+C", () => (handled = key("c", "KeyC", true, 2)), [`Key { ${W}, key: Char('c'), pressed: true, repeat: false, ${mods(false, true)} }`]);
check(host.clipboard === "from the app", `the app wrote the clipboard: "${host.clipboard}"`);
check(handled === 1, "Ctrl+C is the app's");
await expect("Ctrl+V", () => (handled = key("v", "KeyV", true, 2)), [`Key { ${W}, key: Char('v'), pressed: true, repeat: false, ${mods(false, true)} }`, `Clipboard { ${W}, text: Some("from the app") }`]);
check(handled === 0, "Ctrl+V is left to the page: its paste event has the text");
host.clipboard = null;
await expect("an empty clipboard", () => key("v", "KeyV", true, 2), [/^Key /, `Clipboard { ${W}, text: None }`]);

// what the app asks of the page
await expect("the keys T, P, I, L and F", () => {
  for (const k of ["t", "p", "i", "l", "f"]) key(k, `Key${k.toUpperCase()}`, true);
}, [/^Key /, /^Key /, /^Key /, /^Key /, /^Key /]);
check(host.title === "a new title", `the title is "${host.title}"`);
check(host.cursor === "pointer", `the cursor is "${host.cursor}"`);
check(JSON.stringify(calls) === JSON.stringify([["ime", true, -1, -1, 0, 0], ["ime", true, 10, 20, 2, 16], ["pointerLock", true], ["fullscreen", true]]), `calls of the page: ${JSON.stringify(calls)}`);

await expect("the browser gives the pointer lock", () => x.rf_web_pointer_lock_changed(1), [`PointerLockChanged { ${W}, locked: true }`]);
await expect("locked: raw motion, no positions", () => {
  x.rf_web_pointer(0, 5, 5, 0, 0);
  x.rf_web_pointer_delta(3, -2);
}, [`PointerDelta { ${W}, dx: 3.0, dy: -2.0 }`]);
await expect("the lock ends", () => x.rf_web_pointer_lock_changed(0), [`PointerLockChanged { ${W}, locked: false }`]);

// drags from other programs
await expect("files are dragged over the canvas", () => {
  x.rf_web_drag(0, 100, 50, 1);
  x.rf_web_drag(1, 110, 60, 1);
}, [`DragEnter { ${W}, x: 100.0, y: 50.0, mimes: ["text/uri-list"] }`, `DragMove { ${W}, x: 110.0, y: 60.0 }`]);
await expect("the files are dropped", () => x.rf_web_drop(110, 60, 1, ...text("blob:x#a.png")), [
  `Drop { ${W}, x: 110.0, y: 60.0, action: Copy, data: Some(DataItem("text/uri-list", "blob:x#a.png")) }`,
]);
await expect("a drag that leaves", () => {
  x.rf_web_drag(0, 1, 1, 0);
  x.rf_web_drag(2, 0, 0, 0);
}, [`DragEnter { ${W}, x: 1.0, y: 1.0, mimes: ["text/plain;charset=utf-8"] }`, `DragLeave { ${W} }`]);

// the page's size, scale and look change
await expect("a new size and scale", () => x.rf_web_resize(1024, 700, 1.5), [`Resized { ${W}, width: 1024, height: 700, scale: 1.5 }`]);
await expect("the same size again says nothing", () => x.rf_web_resize(1024, 700, 1.5), []);
await expect("light mode with reduced motion", () => x.rf_web_appearance(0, 1, 1), [
  `RedrawRequested { ${W} }`,
  "appearance Appearance { dark: false, accent: None, reduced_motion: true, high_contrast: true, scroll_jump: false, pointer: PointerDevices { pointer: Fine, hover: true, any_fine: true, any_coarse: false, any_hover: true } } size (1024, 700, 1.5)",
]);
// the pointing devices: bit 1 the page tells them, then (pointer: coarse), (pointer: fine), (hover: hover),
// (any-pointer: coarse), (any-pointer: fine), (any-hover: hover)
await expect("a phone: (pointer: coarse), (any-pointer: coarse), no hover", () => x.rf_web_appearance(0, 1, 1, 1 | 2 | 16), [
  `RedrawRequested { ${W} }`,
  "appearance Appearance { dark: false, accent: None, reduced_motion: true, high_contrast: true, scroll_jump: false, pointer: PointerDevices { pointer: Coarse, hover: false, any_fine: false, any_coarse: true, any_hover: false } } size (1024, 700, 1.5)",
]);
await expect("a laptop with a touch screen: a fine main pointer that hovers, and a finger", () => x.rf_web_appearance(0, 1, 1, 1 | 4 | 8 | 16 | 32 | 64), [
  `RedrawRequested { ${W} }`,
  "appearance Appearance { dark: false, accent: None, reduced_motion: true, high_contrast: true, scroll_jump: false, pointer: PointerDevices { pointer: Fine, hover: true, any_fine: true, any_coarse: true, any_hover: true } } size (1024, 700, 1.5)",
]);

await expect("Escape ends the app", () => key("Escape", "Escape", true), [/^Key /, "exit"]);
await expect("after the end nothing is handled", () => x.rf_web_pointer(0, 1, 1, 0, 0), []);

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
