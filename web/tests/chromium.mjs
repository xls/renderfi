// A headless Chromium for the browser tests (browser.mjs, autofill.mjs):
// it serves a web build (scripts/serve_web.py) on a free port of this
// machine, starts Chromium without a window (--headless=new), opens the
// page in a new tab and talks to it through the DevTools protocol (CDP).
//
// Deno only: it needs a WebSocket client and subprocesses. Chromium is
// the given path, RF_CHROMIUM, or found on the PATH (null: none). On
// Linux it draws with the GPU through Vulkan (--use-angle=vulkan);
// RF_CHROMIUM_FLAGS replaces those flags. `stop()` ends the server and
// Chromium (only those, by their process) and removes the temporary folder.

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Wait until `f()` gives a true value (and give it); throw after `ms`. */
export async function until(what, f, ms = 15000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const v = await f();
    if (v) return v;
    await sleep(100);
  }
  throw new Error(`timed out: ${what}`);
}

/** Chromium or Chrome: `given`, RF_CHROMIUM, the PATH, or where installers put it. */
export function findChromium(given) {
  given = given ?? Deno.env.get("RF_CHROMIUM");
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

/**
 * Serve `folder`, start `chromium` and open the page at width `W` and
 * height `H` (CSS pixels). Gives the session: `send` (a CDP call of the
 * browser), `page` (of the tab), `on` (a CDP event), `evaluate` (a
 * JavaScript expression in the page, by value), `console` (what the page
 * wrote: `{ type, text }`), `work` (a temporary folder), `port`, and
 * `stop`. `before(session)` runs before the page is loaded.
 */
export async function openPage({ folder, chromium, W, H, before }) {
  const work = Deno.makeTempDirSync({ prefix: "rf-browser-" });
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

  let ws = null;
  let nextId = 1;
  const waiting = new Map();
  const listeners = [];
  const send = (method, params = {}, sessionId) => {
    const id = nextId++;
    ws.send(JSON.stringify({ id, method, params, sessionId }));
    return new Promise((resolve, reject) => waiting.set(id, { resolve, reject, method }));
  };
  const on = (method, f) => listeners.push({ method, f });
  const stop = async () => {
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
  };
  const session = { send, on, stop, work, port, console: [] };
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
    const { targetId } = await send("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    session.page = (method, params) => send(method, params, sessionId);
    session.evaluate = async (expression) => (await session.page("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })).result.value;
    on("Runtime.consoleAPICalled", (p) => {
      const text = p.args.map((a) => a.value ?? a.description ?? "").join(" ");
      session.console.push({ type: p.type, text });
    });
    on("Runtime.exceptionThrown", (p) => session.console.push({ type: "error", text: p.exceptionDetails?.exception?.description ?? p.exceptionDetails?.text }));
    on("Log.entryAdded", (p) => {
      // (the page has no icon: the browser's request for one fails)
      if (p.entry.level === "error" && !/\/favicon\.ico$/.test(p.entry.url ?? "")) session.console.push({ type: "error", text: `${p.entry.source}: ${p.entry.text} ${p.entry.url ?? ""}` });
    });
    await session.page("Runtime.enable");
    await session.page("Log.enable");
    await session.page("Page.enable");
    await session.page("DOM.enable");
    await session.page("Emulation.setDeviceMetricsOverride", { width: W, height: H, deviceScaleFactor: 1, mobile: false });
    await before?.(session);
    await session.page("Page.navigate", { url: `http://127.0.0.1:${port}/` });
    // the app runs when the canvas has its size and the first frames are drawn
    await until("the page", () => session.evaluate("document.readyState === 'complete' && !!document.querySelector('canvas')"));
  } catch (e) {
    await stop();
    throw e;
  }
  return session;
}

/** The mouse of a session: a move, a press and a release at (x, y). */
export function mouseOf(session) {
  const mouse = (type, x, y, extra = {}) => session.page("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: 1, pointerType: "mouse", ...extra });
  const click = async (x, y) => {
    await mouse("mouseMoved", x, y, { button: "none" });
    await sleep(50);
    await mouse("mousePressed", x, y);
    await sleep(50);
    await mouse("mouseReleased", x, y);
  };
  return { mouse, click };
}
