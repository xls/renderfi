// The web test of touch input: run the showcase with the loader's real DOM
// host on a small fake DOM and send the canvas the pointer events a phone
// sends (pointerType "touch", with pointerId). The screen reader's copy of
// the tree (turned on here) tells where things are. Checks: a finger drag
// scrolls the demo list and opens no demo, a tap opens a demo, a tap on
// the filter field turns text input on and focuses the hidden text field
// (the phone's keyboard), and typed text then reaches the field. Node or
// Deno; no browser.
//
//   node web/tests/touch.mjs out/web/showcase-access/app.wasm
//
// scripts/test_web.sh runs it for the showcase (showcase-access).

import { readFileSync } from "node:fs";
import { domHost, instantiate } from "../renderfi.js";
import { PHONE, event, fakePage } from "./fakedom.mjs";
import { mockGpu, testHost } from "./host.mjs";

const [wasmPath] = process.argv.slice(2);
if (!wasmPath) {
  console.error("usage: touch.mjs <app.wasm>");
  process.exit(2);
}

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

// a short window: the demo list is longer than its view
const [WIDTH, HEIGHT] = [1000, 480];
// a phone: (pointer: coarse), no hover
const { document, canvas } = fakePage(WIDTH, HEIGHT, PHONE);

const host = domHost(canvas, mockGpu(), { accessibility: "auto" });
const clock = testHost(host.gpu);
for (const name of ["now", "log", "logs", "requestFrame", "wake", "setTimer", "clipboardWrite", "clipboardRead", "fetch", "settle", "advance"]) host[name] = clock[name];
const timers = [];
host.accessTimer = (ms, f) => timers.push([ms, f]);
const runtime = await instantiate(readFileSync(wasmPath), host);
host.connect(runtime);
runtime.run();
await host.settle();

// the copy of the tree: where things are, and what they say
const access = host.access;
const layer = access.layer;
layer.children[0].dispatchEvent(event("click"));
await host.settle();
const shown = () => [...access.elements.values()].filter((el) => layer.contains(el));
const role = (el) => el.getAttribute("role");
const nameOf = (el) => el.getAttribute("aria-label") ?? el.textContent;
const find = (f) => shown().find(f);
/** The box of an element in the canvas: its place is relative to its parent's element. */
const box = (el) => {
  let [x, y] = [0, 0];
  for (let n = el; n && access.elements.get(n.id) === n; n = n.parentNode) {
    x += parseFloat(n.style.left) || 0;
    y += parseFloat(n.style.top) || 0;
  }
  return { x, y, w: parseFloat(el.style.width) || 0, h: parseFloat(el.style.height) || 0 };
};
/** The copy waits while things move: let the time pass, then take the last snapshot. */
const rest = async () => {
  for (let i = 0; i < 120; i++) await host.advance(1000 / 60);
  timers.at(-1)?.[1]();
  await host.settle();
};

// a finger on the canvas: what a phone's browser sends
const finger = (type, x, y, id = 11) => canvas.dispatchEvent(event(type, { pointerType: "touch", pointerId: id, clientX: x, clientY: y, button: type === "pointermove" ? -1 : 0 }));
const tap = async (x, y) => {
  finger("pointerdown", x, y);
  await host.advance(60);
  finger("pointerup", x, y);
  finger("pointerleave", x, y);
  await host.settle();
};

const list = find((el) => role(el) === "list" && nameOf(el) === "Demos");
check(!!list, "the demo list is in the copy");
const items = () => shown().filter((e) => e !== list && list.contains(e) && role(e) === "listitem");
const lb = box(list);
const last = items().at(-1);
check(items().length > 5 && box(last).y + box(last).h > lb.y + lb.h, `the list is longer than its view: ${items().length} demos in ${lb.h} px`);
const title = () => find((el) => !list.contains(el) && el.textContent && el.textContent === nameOf(items()[0]))?.textContent;
const firstY = box(items()[0]).y;
const shownBefore = title();

// 1. a finger drag up the list scrolls it, and opens no demo
const [sx, sy] = [lb.x + lb.w / 2, lb.y + lb.h * 0.8];
finger("pointerdown", sx, sy);
for (let i = 1; i <= 10; i++) {
  await host.advance(16);
  finger("pointermove", sx, sy - (lb.h * 0.6 * i) / 10);
}
finger("pointerup", sx, sy - lb.h * 0.6);
finger("pointerleave", sx, sy - lb.h * 0.6);
await rest();
const movedBy = firstY - box(items()[0]).y;
check(movedBy > lb.h * 0.5, `a finger drag of ${Math.round(lb.h * 0.6)} px scrolled the list by ${Math.round(movedBy)} px (it flings on)`);
check(title() === shownBefore, "the drag opened no demo");

// 2. a tap on a demo that shows opens it
const target = items().find((el) => box(el).y > lb.y + 10 && box(el).y + box(el).h < lb.y + lb.h - 10);
const name = target && nameOf(target);
const tb = box(target);
await tap(tb.x + tb.w / 2, tb.y + tb.h / 2);
await rest();
const heading = find((el) => !list.contains(el) && el.textContent === name);
check(!!heading, `a tap on "${name}" opened it: its title shows`);

// 3. a tap on the filter field: text input goes on, the hidden field has the focus (the phone's keyboard)
const search = find((el) => el.tagName === "INPUT" && role(el) === "searchbox");
check(host.field.inputMode === "none", `before: no on-screen keyboard (inputmode ${host.field.inputMode})`);
const fb = box(search);
let focusLost = 0;
host.field.addEventListener("blur", () => focusLost++);
await tap(fb.x + fb.w / 2, fb.y + fb.h / 2);
check(host.field.inputMode === "text", `after the tap: inputmode ${host.field.inputMode}`);
check(document.activeElement === host.field && focusLost === 1, `the hidden field was focused again inside the tap (${focusLost} blur): the keyboard opens`);
// 4. what the phone's keyboard types reaches the field
for (const c of "zz") {
  host.field.dispatchEvent(event("input", { inputType: "insertText", data: c }));
  await host.settle();
}
await host.advance(500);
await rest();
check(search.value === "zz", `typed text reaches the field: "${search.value}"`);

const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
