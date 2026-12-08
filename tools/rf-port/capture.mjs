// Captures a page, or one component of it, from a running web app in
// headless Chromium, for rf-port (docs/guide/howto-port-by-diff.md).
// It needs Node 22 or later and a Chromium or Chrome. No npm package:
// it talks to the browser over the DevTools protocol.
//
//   node tools/rf-port/capture.mjs <url> <out>/<name> [options]
//
// It writes, next to each other:
//   <name>.html  the element (outerHTML), with what the page holds in
//                properties written as attributes (an input's value, a
//                checkbox's checked, a box's scroll as data-scroll="x y");
//                no script, noscript or template
//   <name>.txt   one line an element of the .html, in document order:
//                `tag .class [x y wxh] display=flex` (T: under a transform)
//   <name>.css   every stylesheet of the page, in the page's order
//   <name>.json  how it was taken, and the attributes of <html> and <body>
//   <name>.png   the picture
//
// Options:
//   --select <css>      the element to capture (default: body)
//   --size <w>x<h>      the window in CSS pixels (default: 412x839)
//   --scale <n>         device pixels for each CSS pixel (default: 1)
//   --mobile            a phone: touch, and the mobile viewport rules
//   --dark, --light     prefers-color-scheme (default: light)
//   --motion            let animations run (default: prefers-reduced-motion
//                       is reduce, and every animation is finished first)
//   --time <iso>        the page's clock starts at this time (default:
//                       2025-06-02T09:41:00Z, the date of rf-app's test
//                       driver, rf_app::testing::DEFAULT_DATE); --real-time: no
//   --zone <tz>         the time zone (default: UTC)
//   --locale <tag>      the language (default: en-US)
//   --storage <k>=<v>   a key of localStorage before the page starts (repeat it)
//   --click <css>       press this element before the capture (repeat it)
//   --wait <ms>         wait between the presses (repeat it, in their order)
//   --wait-for <css>    wait until an element matches
//   --clip              the picture is the captured element only
//   --full              the picture is the whole page
//   --chrome <path>     the browser (default: $CHROME, else the usual places)
//   --timeout <s>       how long to wait for the page to settle (default: 60)

import { spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

// region: options
const args = process.argv.slice(2);
const words = [];
const opts = { select: "body", size: "412x839", scale: "1", time: "2025-06-02T09:41:00Z", zone: "UTC", locale: "en-US", timeout: "60" };
const steps = [];
const storage = {};
const flags = new Set();
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (!a.startsWith("--")) { words.push(a); continue; }
  const name = a.slice(2);
  if (["motion", "mobile", "dark", "light", "full", "clip", "real-time"].includes(name)) { flags.add(name); continue; }
  const value = args[++i];
  if (value === undefined) fail(`--${name} needs a value`);
  if (name === "click") steps.push({ click: value });
  else if (name === "wait") steps.push({ wait: +value });
  else if (name === "storage") { const at = value.indexOf("="); storage[value.slice(0, at)] = value.slice(at + 1); }
  else opts[name] = value;
}
if (words.length !== 2) fail("node tools/rf-port/capture.mjs <url> <out>/<name> [options]: see the top of the file");
const [url, outBase] = words;
const [width, height] = opts.size.split("x").map(Number);
const scale = Number(opts.scale);
// endregion

function fail(message) {
  console.error(`capture: ${message}`);
  process.exit(1);
}

function findChrome() {
  if (opts.chrome) return opts.chrome;
  if (process.env.CHROME) return process.env.CHROME;
  const places = [
    "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  ];
  const found = places.find((p) => existsSync(p));
  if (!found) fail("no Chromium found: give --chrome <path> or set CHROME");
  return found;
}

// ---- the browser and the DevTools protocol -------------------------------------------

const profile = mkdtempSync(join(tmpdir(), "rf-capture-"));
const browser = spawn(findChrome(), [
  "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run",
  "--no-default-browser-check", "--hide-scrollbars", "--mute-audio", "--disable-extensions", "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
let done = false;
function finish(code) {
  if (done) return;
  done = true;
  try { browser.kill(); } catch {}
  // the browser lets go of its profile when it ends
  setTimeout(() => { try { rmSync(profile, { recursive: true, force: true }); } catch {} process.exit(code); }, 300);
}
process.on("uncaughtException", (e) => { console.error(`capture: ${e.message}`); finish(1); });

const wsUrl = await new Promise((resolve, reject) => {
  let text = "";
  browser.stderr.on("data", (chunk) => {
    text += chunk;
    const m = text.match(/DevTools listening on (ws:\/\/\S+)/);
    if (m) resolve(m[1]);
  });
  browser.on("exit", (code) => reject(new Error(`the browser ended (${code}) before it listened:\n${text}`)));
  setTimeout(() => reject(new Error("the browser did not start in 20 s")), 20000);
});

const ws = new WebSocket(wsUrl);
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = () => reject(new Error("no connection to the browser")); });
let nextId = 0;
const pending = new Map();
const listeners = new Set();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p.reject(new Error(`${p.method}: ${msg.error.message}`));
    else p.resolve(msg.result);
  } else {
    for (const l of listeners) l(msg);
  }
};
function send(method, params = {}, sessionId) {
  const id = ++nextId;
  ws.send(JSON.stringify({ id, method, params, sessionId }));
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject, method }));
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const { targetId } = await send("Target.createTarget", { url: "about:blank" });
const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
const page = (method, params) => send(method, params, sessionId);

// requests in flight, to know when the page has settled
const inflight = new Set();
let lastNetwork = Date.now();
let loaded = false;
listeners.add((msg) => {
  if (msg.sessionId !== sessionId) return;
  const p = msg.params ?? {};
  if (msg.method === "Network.requestWillBeSent") { inflight.add(p.requestId); lastNetwork = Date.now(); }
  if (msg.method === "Network.loadingFinished" || msg.method === "Network.loadingFailed") { inflight.delete(p.requestId); lastNetwork = Date.now(); }
  if (msg.method === "Page.loadEventFired") loaded = true;
  if (msg.method === "Runtime.exceptionThrown") console.error("page error:", p.exceptionDetails?.exception?.description?.split("\n")[0] ?? p.exceptionDetails?.text);
});

// region: noise
// The things that make two pictures of the same page differ: the clock (a
// date or "2d left" on the page), animations caught in the middle, pictures
// and fonts that are not decoded yet, and a text caret that blinks.
await page("Page.enable");
await page("Runtime.enable");
await page("Network.enable");
await page("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: scale, mobile: flags.has("mobile") });
if (flags.has("mobile")) await page("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 5 });
await page("Emulation.setEmulatedMedia", { features: [
  { name: "prefers-color-scheme", value: flags.has("dark") ? "dark" : "light" },
  { name: "prefers-reduced-motion", value: flags.has("motion") ? "no-preference" : "reduce" },
] });
await page("Emulation.setTimezoneOverride", { timezoneId: opts.zone });
await page("Emulation.setLocaleOverride", { locale: opts.locale });
// The clock starts at --time and runs from there: a page that shows a date
// or a time left shows the same one in every capture.
const start = flags.has("real-time") ? null : Date.parse(opts.time);
if (start !== null && Number.isNaN(start)) fail(`--time ${opts.time}: not a date`);
await page("Page.addScriptToEvaluateOnNewDocument", { source: `(() => {
  const start = ${JSON.stringify(start)};
  if (start !== null) {
    const Real = Date, t0 = performance.now();
    const now = () => start + (performance.now() - t0);
    class Fixed extends Real { constructor(...a) { if (a.length === 0) super(now()); else super(...a); } static now() { return Math.floor(now()); } }
    globalThis.Date = new Proxy(Fixed, { apply: () => new Fixed().toString() });
  }
  const keys = ${JSON.stringify(storage)};
  try {
    if (Object.keys(keys).length && !sessionStorage.getItem("rf-capture.seeded")) {
      sessionStorage.setItem("rf-capture.seeded", "1");
      for (const [k, v] of Object.entries(keys)) localStorage.setItem(k, v);
    }
  } catch {}
})();` });

/** Waits until no request has been in flight for half a second, the fonts
    are loaded and every picture is decoded. */
async function settle() {
  const end = Date.now() + Number(opts.timeout) * 1000;
  while (Date.now() < end && (inflight.size > 0 || Date.now() - lastNetwork < 500)) await sleep(100);
  if (inflight.size > 0) console.error(`still ${inflight.size} request(s) in flight after ${opts.timeout} s`);
  await evaluate(`(async () => {
    await document.fonts.ready;
    await Promise.all([...document.images].map((img) => img.complete
      ? img.decode().catch(() => {})
      : new Promise((r) => { img.addEventListener("load", r, { once: true }); img.addEventListener("error", r, { once: true }); }).then(() => img.decode().catch(() => {}))));
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  })()`);
}

/** Finishes every animation (an endless one is cancelled), so none is
    caught in the middle, and hides the caret. */
async function still() {
  if (flags.has("motion")) return;
  await evaluate(`(async () => {
    for (const a of document.getAnimations()) { try { a.finish(); } catch { a.cancel(); } }
    const s = document.createElement("style");
    s.dataset.rfCapture = "";
    s.textContent = "*, *::before, *::after { caret-color: transparent !important; }";
    document.head.append(s);
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  })()`);
}
// endregion

async function evaluate(expression) {
  const r = await page("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
}

async function press(css) {
  const at = await evaluate(`(() => {
    const e = document.querySelector(${JSON.stringify(css)});
    if (!e) return null;
    e.scrollIntoView({ block: "center" });
    const r = e.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
  })()`);
  if (!at) { console.error(`--click ${css}: no element matches`); return; }
  // a press of the mouse in the headless page (not on the desktop)
  for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) {
    await page("Input.dispatchMouseEvent", { type, x: at.x, y: at.y, button: "left", clickCount: 1 });
  }
}

// ---- the capture ---------------------------------------------------------------------

await page("Page.navigate", { url });
const end = Date.now() + Number(opts.timeout) * 1000;
while (!loaded && Date.now() < end) await sleep(100);
await settle();
if (opts["wait-for"]) {
  while (Date.now() < end && !(await evaluate(`!!document.querySelector(${JSON.stringify(opts["wait-for"])})`))) await sleep(200);
}
for (const step of steps) {
  if (step.wait !== undefined) { await sleep(step.wait); continue; }
  await press(step.click);
  await sleep(300);
  await settle();
}
await still();

const data = await evaluate(`(() => {
  const root = document.querySelector(${JSON.stringify(opts.select)});
  if (!root) return null;
  const skip = (e) => ["SCRIPT", "NOSCRIPT", "TEMPLATE"].includes(e.tagName) || ((e.tagName === "STYLE" || e.tagName === "LINK") && !e.closest("svg"));
  // what the page holds in properties, as attributes
  for (const e of [root, ...root.querySelectorAll("*")]) {
    if (e.scrollLeft || e.scrollTop) e.setAttribute("data-scroll", e.scrollLeft + " " + e.scrollTop);
    if (e.tagName === "INPUT") {
      if (e.type === "checkbox" || e.type === "radio") e.toggleAttribute("checked", e.checked);
      else if (e.type !== "file" && e.type !== "password") e.setAttribute("value", e.value);
    }
    if (e.tagName === "OPTION") e.toggleAttribute("selected", e.selected);
  }
  const n = (v) => Math.round(v * 100) / 100;
  const moved = new WeakMap();
  const isMoved = (e) => {
    if (!e || e === document.documentElement) return false;
    if (moved.has(e)) return moved.get(e);
    const cs = getComputedStyle(e);
    const own = (cs.transform && cs.transform !== "none") || (cs.translate && cs.translate !== "none") || (cs.scale && cs.scale !== "none") || (cs.rotate && cs.rotate !== "none");
    const v = own || isMoved(e.parentElement);
    moved.set(e, v);
    return v;
  };
  // the boxes, in the order of the elements of the html (the skipped ones left out)
  const lines = [];
  const walk = (e, depth) => {
    if (skip(e)) return;
    const r = e.getBoundingClientRect();
    let sx = 0, sy = 0;
    for (let p = e.parentElement; p; p = p.parentElement) { sx += p.scrollLeft; sy += p.scrollTop; }
    const cls = typeof e.className === "string" ? e.className : e.className.baseVal;
    const classes = cls && cls.trim() ? " ." + cls.trim().split(/\\s+/).join(" .") : "";
    lines.push("  ".repeat(depth) + e.tagName.toLowerCase() + classes + " [" + n(r.x + sx) + " " + n(r.y + sy) + " " + n(r.width) + "x" + n(r.height) + "]" + (isMoved(e) ? " T" : "") + " display=" + getComputedStyle(e).display);
    for (const k of e.children) walk(k, depth + 1);
  };
  walk(root, 0);
  const copy = root.cloneNode(true);
  for (const e of [...copy.querySelectorAll("*")]) if (skip(e)) e.remove();
  const css = [...document.styleSheets].filter((s) => !s.ownerNode?.dataset?.rfCapture).map((sheet) => {
    try { return "/* " + (sheet.href ?? sheet.ownerNode?.dataset?.viteDevId ?? "inline") + " */\\n" + [...sheet.cssRules].map((r) => r.cssText).join("\\n"); } catch { return "/* " + sheet.href + ": not readable */"; }
  }).join("\\n\\n");
  const attrs = (e) => Object.fromEntries([...e.attributes].map((a) => [a.name, a.value]));
  const r = root.getBoundingClientRect();
  return { html: copy.outerHTML, boxes: lines.join("\\n") + "\\n", css, url: location.href, html_attrs: attrs(document.documentElement), body_attrs: attrs(document.body), rect: { x: r.x, y: r.y, width: r.width, height: r.height } };
})()`);
if (!data) { console.error(`--select ${opts.select}: no element matches`); finish(1); }
else {
  mkdirSync(dirname(outBase) || ".", { recursive: true });
  const shot = { format: "png" };
  if (flags.has("clip")) {
    shot.clip = { x: data.rect.x, y: data.rect.y, width: Math.max(1, data.rect.width), height: Math.max(1, data.rect.height), scale: 1 };
    shot.captureBeyondViewport = true;
  } else if (flags.has("full")) {
    const m = await page("Page.getLayoutMetrics");
    shot.clip = { x: 0, y: 0, width: m.cssContentSize.width, height: m.cssContentSize.height, scale: 1 };
    shot.captureBeyondViewport = true;
  }
  const { data: png } = await page("Page.captureScreenshot", shot);
  writeFileSync(`${outBase}.png`, Buffer.from(png, "base64"));
  writeFileSync(`${outBase}.html`, data.html + "\n");
  writeFileSync(`${outBase}.txt`, data.boxes);
  writeFileSync(`${outBase}.css`, data.css);
  const meta = { url: data.url, select: opts.select, size: [width, height], scale, mobile: flags.has("mobile"), scheme: flags.has("dark") ? "dark" : "light", motion: flags.has("motion"), time: start === null ? "real" : opts.time, zone: opts.zone, locale: opts.locale, html: data.html_attrs, body: data.body_attrs };
  writeFileSync(`${outBase}.json`, JSON.stringify(meta, null, 2) + "\n");
  console.log(`${outBase}.html: ${data.html.length} bytes, ${data.boxes.split("\n").length - 1} elements (${data.url})`);
  finish(0);
}
