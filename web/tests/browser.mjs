// The modeler in a real browser: headless Chromium, driven through the
// DevTools protocol (CDP), the way a user works with the page.
//
//   deno run --allow-all web/tests/browser.mjs <folder of the build> <shots folder> [chromium]
//
// It serves the build (scripts/serve_web.py) on a free port, starts
// Chromium without a window (--headless=new) and then:
// 1. File > Open with the mouse: the click on the menu item must open the
//    browser's file picker (the browser opens it only inside the input
//    event, "user activation"). The test answers the picker with a small
//    GLB (made here) and waits for the model to load ("opened" in the
//    console).
// 2. Drags a second GLB onto the outliner (a drop of files).
// 3. File > Save: the browser gets a download named scene.rfscene.
// Each step takes a picture (Page.captureScreenshot) into the shots folder.
// It fails on an error in the console. It stops the server and Chromium
// (only those, by their process).
//
// 4. Ctrl+O opens the picker too (inside the key event).
//
// Deno only: it needs a WebSocket client and subprocesses. Chromium is
// the third argument, RF_CHROMIUM, or found on the PATH; without one the
// test is skipped. On Linux it draws with the GPU through Vulkan
// (--use-angle=vulkan); RF_CHROMIUM_FLAGS replaces those flags. With a
// software adapter (SwiftShader) the pictures can stay empty: the files
// are still tested.

import { triangleGlb } from "./host.mjs";

const [folder, shots, chromiumArg] = Deno.args;
if (!folder || !shots) {
  console.error("usage: browser.mjs <build folder> <shots folder> [chromium]");
  Deno.exit(2);
}
const W = 1600;
const H = 1000;

const glb = triangleGlb;

// ---- processes ------------------------------------------------------------------

/** Chromium or Chrome: the argument, RF_CHROMIUM, the PATH, or where installers put it. */
function findChromium() {
  const given = chromiumArg ?? Deno.env.get("RF_CHROMIUM");
  if (given) return given;
  const windows = Deno.build.os === "windows";
  const candidates = [];
  for (const dir of (Deno.env.get("PATH") ?? "").split(windows ? ";" : ":")) {
    for (const name of ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome"]) {
      candidates.push(windows ? `${dir}\\${name}.exe` : `${dir}/${name}`);
    }
  }
  if (windows) {
    for (const base of [Deno.env.get("ProgramFiles"), Deno.env.get("ProgramFiles(x86)"), Deno.env.get("LOCALAPPDATA")]) {
      if (base) candidates.push(`${base}\\Google\\Chrome\\Application\\chrome.exe`, `${base}\\Chromium\\Application\\chrome.exe`);
    }
  }
  if (Deno.build.os === "darwin") {
    candidates.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium");
  }
  for (const file of candidates) {
    try {
      if (Deno.statSync(file).isFile) return file;
    } catch {
      // not here
    }
  }
  return null;
}

const chromium = findChromium();
if (!chromium) {
  console.log("browser test: SKIPPED (no Chromium found)");
  Deno.exit(0);
}

const work = Deno.makeTempDirSync({ prefix: "rf-browser-" });
const files = `${work}/files`;
Deno.mkdirSync(files);
const openGlb = `${files}/triangle-open.glb`;
const dropGlb = `${files}/triangle-drop.glb`;
Deno.writeFileSync(openGlb, glb("OpenedTriangle"));
Deno.writeFileSync(dropGlb, glb("DroppedTriangle"));
const downloads = `${work}/downloads`;
Deno.mkdirSync(downloads);
Deno.mkdirSync(shots, { recursive: true });

const free = Deno.listen({ hostname: "127.0.0.1", port: 0 });
const port = free.addr.port;
free.close();
const here = new URL(".", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");
const server = new Deno.Command(Deno.build.os === "windows" ? "python" : "python3", {
  args: [`${here}../../scripts/serve_web.py`, folder, String(port)],
  stdout: "null",
  stderr: "null",
}).spawn();

const browser = new Deno.Command(chromium, {
  args: [
    "--headless=new",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    `--user-data-dir=${work}/profile`,
    "--remote-debugging-port=0",
    "--enable-unsafe-webgpu",
    ...(Deno.env.get("RF_CHROMIUM_FLAGS") ?? (Deno.build.os === "linux" ? "--enable-features=Vulkan --use-angle=vulkan" : "")).split(" ").filter(Boolean),
    "--ignore-gpu-blocklist",
    `--window-size=${W},${H}`,
    "about:blank",
  ],
  stdout: "null",
  stderr: "null",
}).spawn();

let failed = false;
function fail(why) {
  console.error(`browser test: ${why}`);
  failed = true;
}

async function stop() {
  // Chromium ends its own child processes when it closes
  if (ws?.readyState === WebSocket.OPEN) await Promise.race([send("Browser.close").catch(() => {}), sleep(2000)]);
  ws?.close();
  for (const p of [browser, server]) {
    try {
      p.kill("SIGTERM");
    } catch {
      // already gone
    }
  }
  await Promise.allSettled([browser.status, server.status]);
  // (Chromium's helper processes may still write a file a moment)
  for (let i = 0; i < 20; i++) {
    try {
      Deno.removeSync(work, { recursive: true });
      break;
    } catch {
      await sleep(250);
    }
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function until(what, f, ms = 15000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const v = await f();
    if (v) return v;
    await sleep(100);
  }
  throw new Error(`timed out: ${what}`);
}

// ---- CDP ------------------------------------------------------------------------

let ws;
let nextId = 1;
const waiting = new Map();
const listeners = [];
function send(method, params = {}, sessionId) {
  const id = nextId++;
  ws.send(JSON.stringify({ id, method, params, sessionId }));
  return new Promise((resolve, reject) => waiting.set(id, { resolve, reject, method }));
}
function on(method, f) {
  listeners.push({ method, f });
}

const console_ = [];

try {
  const portFile = `${work}/profile/DevToolsActivePort`;
  const [cdpPort, path] = (await until("Chromium's DevTools port", () => {
    try {
      const t = Deno.readTextFileSync(portFile).trim().split("\n");
      return t.length === 2 ? t : null;
    } catch {
      return null;
    }
  })).map((s) => s.trim());
  ws = new WebSocket(`ws://127.0.0.1:${cdpPort}${path}`);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && waiting.has(msg.id)) {
      const w = waiting.get(msg.id);
      waiting.delete(msg.id);
      if (msg.error) w.reject(new Error(`${w.method}: ${msg.error.message}`));
      else w.resolve(msg.result);
    } else if (msg.method) {
      for (const l of listeners) if (l.method === msg.method) l.f(msg.params);
    }
  };

  await send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: downloads, eventsEnabled: true });
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const page = (method, params) => send(method, params, sessionId);

  on("Runtime.consoleAPICalled", (p) => {
    const text = p.args.map((a) => a.value ?? a.description ?? "").join(" ");
    console_.push({ type: p.type, text });
  });
  on("Runtime.exceptionThrown", (p) => console_.push({ type: "error", text: p.exceptionDetails?.exception?.description ?? p.exceptionDetails?.text }));
  on("Log.entryAdded", (p) => {
    // (the page has no icon: the browser's request for one fails)
    if (p.entry.level === "error" && !/\/favicon\.ico$/.test(p.entry.url ?? "")) console_.push({ type: "error", text: `${p.entry.source}: ${p.entry.text} ${p.entry.url ?? ""}` });
  });
  let chooser = null;
  on("Page.fileChooserOpened", (p) => (chooser = p));
  let download = null;
  on("Browser.downloadWillBegin", (p) => (download = { name: p.suggestedFilename, guid: p.guid }));
  on("Browser.downloadProgress", (p) => {
    if (download && p.guid === download.guid) download.state = p.state;
  });

  await page("Runtime.enable");
  await page("Log.enable");
  await page("Page.enable");
  await page("DOM.enable");
  await page("Emulation.setDeviceMetricsOverride", { width: W, height: H, deviceScaleFactor: 1, mobile: false });
  await page("Page.setInterceptFileChooserDialog", { enabled: true });
  await page("Page.navigate", { url: `http://127.0.0.1:${port}/` });

  const shot = async (name) => {
    const { data } = await page("Page.captureScreenshot", { format: "png" });
    Deno.writeFileSync(`${shots}/${name}.png`, Uint8Array.from(atob(data), (c) => c.charCodeAt(0)));
  };
  const evaluate = async (expression) => (await page("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })).result.value;
  const mouse = async (type, x, y, extra = {}) => page("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: 1, pointerType: "mouse", ...extra });
  const click = async (x, y) => {
    await mouse("mouseMoved", x, y, { button: "none" });
    await sleep(50);
    await mouse("mousePressed", x, y);
    await sleep(50);
    await mouse("mouseReleased", x, y);
  };
  const seen = (re) => console_.some((c) => re.test(c.text));
  const errors = () => console_.filter((c) => c.type === "error" || c.type === "warning");

  // the app runs when the canvas has its size and the first frames are drawn
  await until("the page", () => evaluate("document.readyState === 'complete' && !!document.querySelector('canvas')"));
  await sleep(4000);
  const adapter = await evaluate("navigator.gpu?.requestAdapter().then((a) => a ? `${a.info.vendor} ${a.info.architecture} ${a.info.description}` : 'none')");
  console.log(`browser test: ${chromium}, WebGPU adapter: ${adapter ?? "no WebGPU"}`);
  if (!adapter || adapter === "none") fail("this Chromium has no WebGPU");
  await shot("browser-0-start");

  // 1. File > Open with the mouse. "File" is the first item of the menu bar
  // after the app's name; "Open..." is the second row of its menu, "Save"
  // the third (the places are those of web/tests/files.mjs).
  const fileAt = { x: 141, y: 13 };
  await click(fileAt.x, fileAt.y);
  await sleep(400);
  await shot("browser-1-menu");
  await click(fileAt.x + 30, fileAt.y + 49);
  try {
    await until("the file picker", () => chooser, 3000);
  } catch {
    fail("File > Open did not open the browser's file picker");
  }
  if (chooser) {
    await page("DOM.setFileInputFiles", { files: [openGlb], backendNodeId: chooser.backendNodeId });
    try {
      await until("the opened model", () => seen(/opened .*triangle-open\.glb/), 10000);
    } catch {
      fail("the picked .glb did not open (no 'opened' line in the console)");
    }
    await sleep(500);
    await shot("browser-2-opened");
  }

  // 2. A .glb dropped onto the outliner (on the right): it is added
  const drop = { x: W - 150, y: 200 };
  const data = { items: [], files: [dropGlb], dragOperationsMask: 1 };
  for (const type of ["dragEnter", "dragOver", "drop"]) {
    await page("Input.dispatchDragEvent", { type, x: drop.x, y: drop.y, data, modifiers: 0 });
    await sleep(100);
  }
  try {
    await until("the dropped model", () => seen(/opened .*triangle-drop\.glb/), 10000);
  } catch {
    fail("the dropped .glb did not open (no 'opened' line in the console)");
  }
  await sleep(500);
  await shot("browser-3-dropped");

  // 3. File > Save: a download
  await click(fileAt.x, fileAt.y);
  await sleep(400);
  await shot("browser-4-menu");
  await click(fileAt.x + 30, fileAt.y + 71);
  try {
    await until("the download", () => download?.state === "completed", 10000);
    if (!/\.rfscene$/.test(download.name)) fail(`the download is named '${download.name}'`);
    const saved = Deno.readTextFileSync(`${downloads}/${download.name}`);
    if (!/OpenedTriangle/.test(saved) || !/DroppedTriangle/.test(saved)) fail("the saved scene does not have both triangles");
  } catch (e) {
    fail(`File > Save gave no download (${e.message})`);
  }

  // 4. Ctrl+O: the key opens the picker too (inside the key event)
  chooser = null;
  const key = { key: "o", code: "KeyO", windowsVirtualKeyCode: 79, modifiers: 2 };
  await page("Input.dispatchKeyEvent", { type: "keyDown", ...key });
  await page("Input.dispatchKeyEvent", { type: "keyUp", ...key });
  try {
    await until("the file picker", () => chooser, 3000);
    const before = console_.filter((c) => /opened .*triangle-open\.glb/.test(c.text)).length;
    await page("DOM.setFileInputFiles", { files: [openGlb], backendNodeId: chooser.backendNodeId });
    await until("the model opened again", () => console_.filter((c) => /opened .*triangle-open\.glb/.test(c.text)).length > before, 10000);
    await sleep(300);
    await shot("browser-5-ctrl-o");
  } catch (e) {
    fail(`Ctrl+O: ${e.message}`);
  }

  // SwiftShader's WebGPU in a headless Chromium loses its device (it says
  // "Instance dropped"): not a fault of the files, which are tested here
  const software = /swiftshader/i.test(adapter ?? "");
  for (const e of errors()) {
    if (software && /Instance dropped/.test(e.text)) console.log(`browser test: (software GPU) ${e.text}`);
    else fail(`console: ${e.text}`);
  }
  if (failed) {
    console.error("the console:");
    for (const c of console_) console.error(`  ${c.type}: ${c.text}`);
  }
} catch (e) {
  fail(e.message);
} finally {
  await stop();
}
console.log(failed ? "browser test: FAILED" : "browser test: passed");
Deno.exit(failed ? 1 : 0);
