// The web test of screen reader support (crates/rf-access/src/backend/web.rs
// and `screenReader` in renderfi.js): run the showcase with the loader's
// real DOM host on a small fake DOM, turn the copy of the tree on as a
// screen reader user does, and check it: roles and names, a click of the
// "screen reader" reaches the app, the focus follows the app, typing in a
// text field of the copy works, a slider takes a new value, and the app's
// status line is said in the polite live region. Node or Deno; no browser.
//
//   node web/tests/access.mjs out/web/showcase/app.wasm
//
// scripts/test_web.sh runs it for the showcase.

import { readFileSync } from "node:fs";
import { domHost, instantiate } from "../renderfi.js";
import { mockGpu, testHost } from "./host.mjs";
import { event, fakePage } from "./fakedom.mjs";

const [wasmPath] = process.argv.slice(2);
if (!wasmPath) {
  console.error("usage: access.mjs <app.wasm>");
  process.exit(2);
}

let failed = 0;
const check = (ok, text) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
  if (!ok) failed++;
};

const [WIDTH, HEIGHT] = [1280, 820];
const { document, canvas } = fakePage(WIDTH, HEIGHT);

// ---- the app with the loader's host; time and tasks from the test's host ----

const host = domHost(canvas, mockGpu(), { accessibility: "auto" });
const clock = testHost(host.gpu);
for (const name of ["now", "log", "logs", "requestFrame", "wake", "setTimer", "clipboardWrite", "clipboardRead", "fetch", "settle", "advance"]) host[name] = clock[name];
const timers = [];
host.accessTimer = (ms, f) => timers.push([ms, f]);
const runtime = await instantiate(readFileSync(wasmPath), host);
host.connect(runtime);
runtime.run();
await host.settle();

const access = host.access;
const layer = access.layer;
/** The elements of the copy that are in the page. */
const shown = () => [...access.elements.values()].filter((el) => layer.contains(el));
const role = (el) => el.getAttribute("role");
/** What a screen reader says as the name: aria-label, else the element's text. */
const nameOf = (el) => el.getAttribute("aria-label") ?? el.textContent;
const find = (f) => shown().find(f);
/** The list items under an element (the demo list holds them in a list of its own). */
const itemsIn = (el) => shown().filter((e) => e !== el && el.contains(e) && role(e) === "listitem");
const keys = (el, key, code = key) => {
  el.dispatchEvent(event("keydown", { key, code }));
  el.dispatchEvent(event("keyup", { key, code }));
};

// 1. off until the user turns it on: one button, no copy
const button = layer.children[0];
check(button?.tagName === "BUTTON" && button.textContent === "Turn on screen reader support", "the layer starts with the button that turns screen reader support on");
check(access.elements.size === 0 && !access.on, "no copy of the tree before it is turned on");

// 2. the screen reader presses it: the copy is built
button.focus();
button.dispatchEvent(event("click"));
await host.settle();
const count = shown().length;
check(access.on && count > 30, `the copy is built: ${count} elements`);
check(!layer.contains(button), "the button is gone");
check(shown().every((el) => el.parentNode === layer.children[0] || access.elements.get(el.parentNode.id) === el.parentNode), "each element is in its parent's element");
const list = find((el) => role(el) === "list" && nameOf(el) === "Demos");
check(!!list && itemsIn(list).length > 3, `the demo list: role list, named "Demos", ${list && itemsIn(list).length} items`);
const replay = find((el) => role(el) === "button" && nameOf(el) === "Replay");
check(!!replay && replay.getAttribute("tabindex") === "-1", "the Replay button: role button, named by its text, focusable");
const status = find((el) => role(el) === "status");
check(status?.getAttribute("aria-live") === "off", "the status line has role status (its text is said by the page's live region)");
const slider = find((el) => el.tagName === "INPUT" && el.type === "range");
check(slider?.getAttribute("min") === "0.1" && slider?.getAttribute("max") === "2" && slider.value === "1", `the speed slider is a range input from 0.1 to 2 at ${slider?.value}`);
const search = find((el) => el.tagName === "INPUT" && el.type === "text" && role(el) === "searchbox");
check(!!search, "the demo filter is a text input with role searchbox");
const tops = shown().filter((el) => el.parentNode === layer.children[0]);
check(tops.length === 1 && tops[0].style.width === `${WIDTH}px`, `one root, as wide as the canvas (${tops[0]?.style.width})`);
check(timers.length > 0 && timers.at(-1)[0] > 100, "a timer brings the snapshots held back during animations");

// 3. a click of the screen reader reaches the app; its status is said
const polite = layer.children.find((el) => el.getAttribute("aria-live") === "polite");
const x50 = find((el) => nameOf(el) === "x50");
check(!!x50, `the stress segment "x50": role ${x50 && role(x50)}`);
x50?.dispatchEvent(event("click"));
await host.settle();
check(/50 copies/.test(polite?.textContent ?? ""), `the polite live region says "${polite?.textContent}"`);
check(x50?.getAttribute("aria-checked") === "true" || x50?.getAttribute("aria-selected") === "true", "the clicked segment is checked");

// 4. the focus follows the app
const before = document.activeElement;
check(access.elements.get(before.id) === before, `after the click the DOM focus is in the copy (${before.id}: ${before && nameOf(before)})`);
keys(document.activeElement, "Tab");
await host.settle();
const after = document.activeElement;
check(after !== before && access.elements.get(after.id) === after && after.getAttribute("tabindex") === "0", `Tab on the copy reaches the app: the focus moved to ${after.id} (${role(after)} "${nameOf(after)}")`);

// 5. typing in a text field of the copy
const items = itemsIn(list).length;
search.dispatchEvent(event("click"));
await host.settle();
check(document.activeElement === search, "a click on the filter field gives it the focus");
for (const c of "zzq") {
  search.dispatchEvent(event("keydown", { key: c, code: `Key${c.toUpperCase()}` }));
  search.value += c; // what the browser does when the key is not taken
  search.dispatchEvent(event("input", { inputType: "insertText", data: c }));
  search.dispatchEvent(event("keyup", { key: c, code: `Key${c.toUpperCase()}` }));
  await host.settle();
}
check(search.value === "zzq", `the field shows the app's text "${search.value}"`);
check(search.selectionStart === 3 && search.selectionEnd === 3, `the caret is at the end (${search.selectionStart})`);
// the field filters after a pause; then the page's timer sends the last snapshot
await host.advance(500);
timers.at(-1)[1]();
await host.settle();
check(itemsIn(list).length < items, `the filter works: ${items} demos, then ${itemsIn(list).length}`);

// 6. a new value of the slider
slider.value = "1.5";
slider.dispatchEvent(event("input"));
await host.settle();
check(slider.value === "1.5" && shown().some((el) => el.textContent === "1.5x"), `the slider takes 1.5 and the app shows "${shown().find((el) => /^\d\.\dx$/.test(el.textContent))?.textContent}"`);

const notes = host.logs.filter(([level]) => level >= 1).map(([, text]) => text);
check(notes.length === 0, notes.length ? `the console has ${notes.length} warning(s) or error(s):\n     ${notes.slice(0, 8).join("\n     ")}` : "no warnings and no errors in the console");

console.log(failed ? `${failed} check(s) FAILED` : "all checks passed");
process.exit(failed ? 1 : 0);
