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
// Deno only (chromium.mjs). Chromium is the third argument, RF_CHROMIUM,
// or found on the PATH; without one the test is skipped. With a software
// adapter (SwiftShader) the pictures can stay empty: the files are still
// tested.

import { triangleGlb } from "./host.mjs";
import { findChromium, mouseOf, openPage, sleep, until } from "./chromium.mjs";

const [folder, shots, chromiumArg] = Deno.args;
if (!folder || !shots) {
  console.error("usage: browser.mjs <build folder> <shots folder> [chromium]");
  Deno.exit(2);
}
const W = 1600;
const H = 1000;

const glb = triangleGlb;

const chromium = findChromium(chromiumArg);
if (!chromium) {
  console.log("browser test: SKIPPED (no Chromium found)");
  Deno.exit(0);
}
Deno.mkdirSync(shots, { recursive: true });

let failed = false;
function fail(why) {
  console.error(`browser test: ${why}`);
  failed = true;
}

let session = null;
let chooser = null;
let download = null;
try {
  session = await openPage({
    folder,
    chromium,
    W,
    H,
    before: async (s) => {
      s.on("Page.fileChooserOpened", (p) => (chooser = p));
      s.on("Browser.downloadWillBegin", (p) => (download = { name: p.suggestedFilename, guid: p.guid }));
      s.on("Browser.downloadProgress", (p) => {
        if (download && p.guid === download.guid) download.state = p.state;
      });
      await s.page("Page.setInterceptFileChooserDialog", { enabled: true });
    },
  });
  const { page, evaluate, work } = session;
  const console_ = session.console;
  const files = `${work}/files`;
  Deno.mkdirSync(files);
  const openGlb = `${files}/triangle-open.glb`;
  const dropGlb = `${files}/triangle-drop.glb`;
  Deno.writeFileSync(openGlb, glb("OpenedTriangle"));
  Deno.writeFileSync(dropGlb, glb("DroppedTriangle"));
  const downloads = `${work}/downloads`;
  Deno.mkdirSync(downloads);
  await session.send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: downloads, eventsEnabled: true });

  const shot = async (name) => {
    const { data } = await page("Page.captureScreenshot", { format: "png" });
    Deno.writeFileSync(`${shots}/${name}.png`, Uint8Array.from(atob(data), (c) => c.charCodeAt(0)));
  };
  const { click } = mouseOf(session);
  const seen = (re) => console_.some((c) => re.test(c.text));
  const errors = () => console_.filter((c) => c.type === "error" || c.type === "warning");

  // the first frames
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
  await session?.stop();
}
console.log(failed ? "browser test: FAILED" : "browser test: passed");
Deno.exit(failed ? 1 : 0);
