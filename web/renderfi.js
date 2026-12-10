// renderfi.js: the loader of a renderfi app in a browser.
//
// A renderfi app for the web is one WebAssembly file (`app.wasm`), built for
// `wasm32-unknown-unknown` with no crates and no generated bindings. This
// file is the page's side, written by hand: it gives the program the few
// things a browser has and Rust's standard library has not (the clock, the
// canvas, the DOM events, the clipboard, `fetch`, WebGPU), and calls the
// program's exported functions when something happens.
//
//   <canvas id="app" style="width: 100vw; height: 100vh"></canvas>
//   <script type="module">
//     import { start } from "./renderfi.js";
//     start({ wasm: "app.wasm", canvas: "app" });
//   </script>
//
// The names: the program imports `env.rf_*` (Rust asks the page) and
// exports `rf_web_*`, `rf_http_*`, `rf_net_*` and others (the page tells Rust). The
// Rust side is crates/rf-platform/src/backend/web, crates/rf-webgpu/src/js.rs,
// crates/rf-http/src/web.rs, crates/rf-net/src/web.rs,
// crates/rf-router/src/web.rs, crates/rf-services/src/backend/web.rs,
// crates/rf-audio/src/device/web.rs and crates/rf-util/src/time.rs.
//
// Two layers, so tests can run a program without a browser:
// - `instantiate(wasm, host)`: the program with a *host*, an object with
//   the functions of the page it needs (see `domHost`). Tests give their own.
// - `start(options)`: `instantiate` with the host of a real page.

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/**
 * Load and prepare the program. `wasm` is a `Response` (or a promise of
 * one), a URL, or the bytes. Nothing runs yet: call `run()` on the result.
 */
export async function instantiate(wasm, host) {
  let exports = null;
  const memory = () => new Uint8Array(exports.memory.buffer);
  const text = (ptr, len) => decoder.decode(memory().subarray(ptr, ptr + len));
  /** Copy bytes into the program's memory. The program frees them. */
  const give = (bytes) => {
    const ptr = exports.rf_web_alloc(bytes.length);
    memory().set(bytes, ptr);
    return [ptr, bytes.length];
  };
  const giveText = (s) => give(encoder.encode(s ?? ""));

  // ---- WebGPU objects, named by number (see crates/rf-webgpu/src/js.rs) ----
  const objects = [null];
  const freeSlots = [];
  const keep = (object) => {
    const id = freeSlots.length ? freeSlots.pop() : objects.length;
    objects[id] = object;
    return id;
  };
  const revive = (_key, value) => (value && typeof value === "object" && "$" in value ? objects[value.$] : value);
  let pass = null;
  let commands = null;
  const gpu = () => host.gpu;
  const makers = [
    (d) => {
      const module = gpu().device.createShaderModule(d);
      // a shader that does not compile says so in the console
      module.getCompilationInfo?.().then((info) => {
        for (const m of info.messages) {
          if (m.type === "error") host.log(2, `renderfi: shader: ${m.lineNum}:${m.linePos} ${m.message}`);
        }
      });
      return module;
    },
    (d) => gpu().device.createBindGroupLayout(d),
    (d) => gpu().device.createPipelineLayout(d),
    (d) => gpu().device.createRenderPipeline(d),
    (d) => gpu().device.createSampler(d),
    (d) => gpu().device.createBindGroup(d),
    (d) => gpu().device.createTexture(d),
    (d) => d.texture.createView(d.view),
    (d) => gpu().device.createBuffer(d),
  ];

  // IndexedDB of rf-store: id -> a promise of the database; writes are
  // chained on it, so they happen in order and after the open
  const idb = {};
  const idbWrite = (id, bytes, replace) => {
    idb[id] = (idb[id] ?? Promise.resolve(null)).then(
      (db) =>
        new Promise((resolve) => {
          if (!db) return resolve(db);
          const tx = db.transaction("frames", "readwrite");
          const store = tx.objectStore("frames");
          if (replace) store.clear();
          store.add(bytes.buffer);
          tx.oncomplete = () => resolve(db);
          tx.onerror = tx.onabort = () => {
            host.log(2, `renderfi: IndexedDB: ${tx.error}`);
            resolve(db);
          };
        }),
    );
  };

  let routerListening = false;
  let localeListening = false;
  /** Write a text into the program's buffer at `ptr` (at most `cap` bytes); gives its length. */
  const putText = (ptr, cap, s) => {
    const bytes = encoder.encode(s ?? "").subarray(0, cap);
    memory().set(bytes, ptr);
    return bytes.length;
  };
  /** The offset of a zone in minutes east of UTC at a time; NaN for a zone the browser does not know. */
  const tzFormats = new Map();
  const tzOffset = (zone, ms) => {
    try {
      let f = tzFormats.get(zone);
      if (!f) {
        f = new Intl.DateTimeFormat("en-US", { timeZone: zone, hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric" });
        tzFormats.set(zone, f);
      }
      const p = {};
      for (const { type, value } of f.formatToParts(ms)) p[type] = Number(value);
      const local = Date.UTC(p.year, p.month - 1, p.day, p.hour % 24, p.minute, p.second);
      return Math.round((local - Math.floor(ms / 1000) * 1000) / 60000);
    } catch {
      return NaN;
    }
  };
  const env = {
    // the clock (crates/rf-util/src/time.rs)
    rf_now: () => host.now(),
    rf_unix_ms: () => Date.now(),

    // the window (crates/rf-platform/src/backend/web)
    rf_web_log: (level, ptr, len) => host.log(level, text(ptr, len)),
    rf_web_request_frame: () => host.requestFrame(() => exports.rf_web_frame()),
    rf_web_wake: () => host.wake(() => exports.rf_web_wake_up()),
    rf_web_timer: (ms) => host.setTimer(ms, () => exports.rf_web_wake_up()),
    rf_web_set_title: (ptr, len) => host.setTitle(text(ptr, len)),
    // a delay: setTimeout (the answer is then only whether the browser can vibrate)
    rf_web_vibrate: (ms, delay) => {
        if (typeof navigator === "undefined" || !navigator.vibrate) return 0;
        if (delay > 0) { setTimeout(() => navigator.vibrate(ms), delay); return 1; }
        return navigator.vibrate(ms) ? 1 : 0;
    },
    rf_web_set_cursor: (ptr, len) => host.setCursor(text(ptr, len)),
    rf_web_clipboard_write: (ptr, len) => host.clipboardWrite(text(ptr, len)),
    rf_web_clipboard_read: () =>
      host.clipboardRead((value) => {
        const [ptr, len] = giveText(value);
        exports.rf_web_clipboard_text(value == null ? 0 : 1, ptr, len);
      }),
    rf_web_ime: (allowed, x, y, width, height) => host.ime(allowed !== 0, x, y, width, height),
    rf_web_ime_reset: () => host.imeReset?.(),
    rf_web_pointer_lock: (lock) => host.pointerLock(lock !== 0),
    rf_web_fullscreen: (on) => host.fullscreen(on !== 0),
    rf_web_focus_canvas: () => host.focus(),
    // the hidden <form> of autofill (a host without `form`, a test, has none)
    rf_web_form: (ptr, len) => host.form?.(JSON.parse(text(ptr, len))),
    // the page's life: beforeunload asks the user while the app has unsaved work
    rf_web_prevent_quit: (on) => host.preventQuit?.(on !== 0),
    rf_web_online: () => ((host.online?.() ?? globalThis.navigator?.onLine ?? true) ? 1 : 0),
    // the device's tilt: deviceorientation events while the app wants them
    rf_web_device_orientation: (on) => (host.deviceOrientation?.(on !== 0) ? 1 : 0),
    // saved state (window and dock layouts) in localStorage
    rf_web_storage_get: (kp, kl, out) => {
      let v = null;
      try {
        v = (host.localStorage ?? globalThis.localStorage)?.getItem(text(kp, kl)) ?? null;
      } catch {
        v = null; // storage turned off
      }
      if (v == null) return 0;
      const [p, n] = giveText(v);
      new DataView(memory().buffer).setUint32(out, p, true);
      new DataView(memory().buffer).setUint32(out + 4, n, true);
      return 1;
    },
    rf_web_storage_set: (kp, kl, vp, vl) => {
      try {
        (host.localStorage ?? globalThis.localStorage).setItem(text(kp, kl), text(vp, vl));
        return 1;
      } catch {
        return 0; // full, or no storage
      }
    },

    // the screen reader's copy of the tree (crates/rf-access/src/backend/web.rs);
    // a host without `access` (a test) has none
    rf_access_ready: (active) => host.access?.ready(active !== 0),
    rf_access_apply: (ptr, len) => host.access?.apply(text(ptr, len)),
    rf_access_timer: (ms) => (host.accessTimer ?? accessTimer)(ms, () => exports.rf_access_refresh()),

    // fetch (crates/rf-http/src/web.rs)
    rf_http_fetch: (id, ptr, len) => {
      const url = text(ptr, len);
      host
        .fetch(url)
        .then(({ status, bytes }) => {
          const [p, n] = give(bytes);
          exports.rf_http_fetch_done(id, status, p, n);
        })
        .catch((error) => {
          const [p, n] = giveText(String(error?.message ?? error));
          exports.rf_http_fetch_done(id, 0, p, n);
        });
    },

    // the router (crates/rf-router/src/web.rs): the History API and the URL.
    // Each entry keeps its index in history.state.rf; a popstate gives it back.
    rf_router_push: (index, ptr, len, replace) => {
      const h = host.history ?? globalThis.history;
      if (!h) return;
      (replace ? h.replaceState : h.pushState).call(h, { rf: index }, "", text(ptr, len));
    },
    rf_router_go: (delta) => (host.history ?? globalThis.history)?.go(delta),
    rf_router_location: () => {
      const loc = host.location ?? globalThis.location;
      const h = host.history ?? globalThis.history;
      if (!routerListening) {
        routerListening = true;
        (host.window ?? globalThis).addEventListener?.("popstate", (e) => {
          const l = host.location ?? globalThis.location;
          const [p, n] = giveText(l ? l.pathname + l.search + l.hash : "/");
          exports.rf_router_popstate(e.state?.rf ?? 0, p, n);
          exports.rf_web_wake_up?.();
        });
      }
      const [p, n] = giveText(loc ? loc.pathname + loc.search + loc.hash : "/");
      exports.rf_router_location_text(h?.state?.rf ?? 0, p, n);
    },

    // file dialogs (crates/rf-services/src/backend/web.rs): the file picker
    // gives blob: URLs with the file's name after the `#`; a save is a
    // download. A host may give its own `openFiles` and `download` (tests).
    rf_services_open: (id, ptr, len, multiple) => {
      const answer = (files) => {
        const list = files.map((f) => `${URL.createObjectURL(f)}#${encodeURIComponent(f.name)}`).join("\r\n");
        const [p, n] = list ? giveText(list) : [0, 0];
        exports.rf_services_files(id, p, n);
        exports.rf_web_wake_up?.();
      };
      (host.openFiles ?? pickFiles)(text(ptr, len), multiple !== 0, answer);
    },
    rf_services_download: (np, nl, dp, dl) => (host.download ?? downloadFile)(text(np, nl), memory().slice(dp, dp + dl)),
    rf_services_open_url: (ptr, len) => (host.openUrl ?? ((url) => globalThis.open?.(url, "_blank", "noopener")))(text(ptr, len)),
    // sharing: navigator.share; the answer is rf_services_shared (1, or 0
    // and why). A host may give its own `share` (tests).
    rf_services_share: (id, tp, tl, xp, xl, up, ul, fp, fl) => {
      const done = (ok, error) => {
        const [p, n] = error ? giveText(String(error)) : [0, 0];
        exports.rf_services_shared(id, ok ? 1 : 0, p, n);
        exports.rf_web_wake_up?.();
      };
      const data = { title: text(tp, tl), text: text(xp, xl), url: text(up, ul) };
      const files = text(fp, fl).split("\n").filter((f) => f);
      (host.share ?? shareData)(data, files, done);
    },
    rf_services_can_share: () => (host.share || (host.navigator ?? globalThis.navigator)?.share ? 1 : 0),

    // time zones (crates/rf-intl/src/tz.rs): the browser's own, through Intl
    rf_tz_offset: (ptr, len, ms) => tzOffset(text(ptr, len), ms),
    rf_tz_local: (ptr, cap) => putText(ptr, cap, Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC"),
    // the user's languages (crates/rf-platform/src/locale.rs); a change
    // of them counts up the locale serial
    rf_locale_list: (ptr, cap) => {
      if (!localeListening) {
        localeListening = true;
        (host.window ?? globalThis).addEventListener?.("languagechange", () => {
          exports.rf_locale_changed?.();
          exports.rf_web_wake_up?.();
        });
      }
      const nav = host.navigator ?? globalThis.navigator;
      return putText(ptr, cap, (nav?.languages ?? [nav?.language ?? "en"]).join(","));
    },

    // text that no font of the program has (crates/rf-app/src/web_text.rs)
    ...textImports({ memory, text, give, host }),
    // rf-net (crates/rf-net/src/web.rs): fetch, WebSocket, localStorage
    ...netImports({ memory, text, give, giveText, exports: () => exports, host }),
    // rf-audio (crates/rf-audio/src/device/web.rs): Web Audio output
    ...audioImports({ exports: () => exports, host }),
    // IndexedDB (crates/rf-store/src/persist/web.rs): one database of
    // frames per store, written in order; a page without IndexedDB loads
    // and saves nothing
    rf_store_idb_open: (id, ptr, len) => {
      const name = text(ptr, len);
      const open = new Promise((resolve, reject) => {
        if (typeof indexedDB === "undefined") return resolve(null);
        const req = indexedDB.open(name, 1);
        req.onupgradeneeded = () => req.result.createObjectStore("frames", { autoIncrement: true });
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      });
      idb[id] = open;
      open
        .then(
          (db) =>
            new Promise((resolve, reject) => {
              if (!db) return resolve(new Uint8Array(0));
              const req = db.transaction("frames").objectStore("frames").getAll();
              req.onsuccess = () => {
                const parts = req.result.map((b) => new Uint8Array(b));
                const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
                let at = 0;
                for (const p of parts) {
                  all.set(p, at);
                  at += p.length;
                }
                resolve(all);
              };
              req.onerror = () => reject(req.error);
            }),
        )
        .then((bytes) => {
          const [p, n] = give(bytes);
          exports.rf_store_idb_loaded(id, 1, p, n);
        })
        .catch((error) => {
          const [p, n] = giveText(String(error?.message ?? error));
          exports.rf_store_idb_loaded(id, 0, p, n);
        });
    },
    rf_store_idb_append: (id, ptr, len) => idbWrite(id, memory().slice(ptr, ptr + len), false),
    rf_store_idb_replace: (id, ptr, len) => idbWrite(id, memory().slice(ptr, ptr + len), true),

    // WebGPU (crates/rf-webgpu/src/js.rs)
    rf_gpu_create: (kind, ptr, len) => keep(makers[kind](JSON.parse(text(ptr, len), revive))),
    rf_gpu_destroy: (id) => {
      // 0 is no object (a field that was never made), and a slot that is
      // free already must not be given out twice
      if (!id || objects[id] == null) return;
      objects[id].destroy?.();
      objects[id] = null;
      freeSlots.push(id);
    },
    rf_gpu_write_buffer: (buffer, offset, ptr, len) => gpu().device.queue.writeBuffer(objects[buffer], offset, memory(), ptr, len),
    rf_gpu_write_texture: (texture, x, y, width, height, ptr, len, bytesPerRow) =>
      gpu().device.queue.writeTexture({ texture: objects[texture], origin: [x, y] }, memory().subarray(ptr, ptr + len), { bytesPerRow, rowsPerImage: height }, [width, height]),
    rf_gpu_canvas: (width, height) => {
      if (width > 0 && height > 0) gpu().resize(width, height);
      return gpu().format === "rgba8unorm" ? 1 : 0;
    },
    rf_gpu_canvas_transparent: (on) => gpu().setTransparent?.(on !== 0),
    rf_gpu_begin: (view, load, r, g, b, a) => {
      commands ??= gpu().device.createCommandEncoder();
      pass = commands.beginRenderPass({
        colorAttachments: [
          { view: view ? objects[view] : gpu().currentView(), clearValue: [r, g, b, a], loadOp: load ? "load" : "clear", storeOp: "store" },
        ],
      });
    },
    // a pass of the 3D pipeline: color (multisampled, averaged into
    // `resolve`; or the target itself) and depth, both cleared
    rf_gpu_begin_3d: (color, resolve, depth, r, g, b, a) => {
      commands ??= gpu().device.createCommandEncoder();
      const attachment = { view: objects[color], clearValue: [r, g, b, a], loadOp: "clear", storeOp: resolve ? "discard" : "store" };
      if (resolve) attachment.resolveTarget = objects[resolve];
      pass = commands.beginRenderPass({
        colorAttachments: [attachment],
        depthStencilAttachment: { view: objects[depth], depthClearValue: 1, depthLoadOp: "clear", depthStoreOp: "discard" },
      });
    },
    rf_gpu_set_pipeline: (pipeline) => pass.setPipeline(objects[pipeline]),
    // (u32::MAX, which arrives as -1: the group has no dynamic offset)
    rf_gpu_set_bind_group: (index, group, offset) => pass.setBindGroup(index, objects[group], offset === -1 ? [] : [offset]),
    rf_gpu_set_vertex_buffer: (slot, buffer) => pass.setVertexBuffer(slot, objects[buffer]),
    rf_gpu_draw: (vertices, instances, firstInstance) => pass.draw(vertices, instances, 0, firstInstance),
    rf_gpu_set_index_buffer: (buffer, offset) => pass.setIndexBuffer(objects[buffer], "uint32", offset),
    rf_gpu_draw_indexed: (count) => pass.drawIndexed(count),
    rf_gpu_end: () => {
      pass.end();
      pass = null;
    },
    rf_gpu_copy: (from, to, x, y, width, height, toX, toY) => {
      commands ??= gpu().device.createCommandEncoder();
      commands.copyTextureToTexture({ texture: objects[from], origin: [x, y] }, { texture: objects[to], origin: [toX, toY] }, [width, height]);
    },
    rf_gpu_submit: () => {
      if (commands) gpu().device.queue.submit([commands.finish()]);
      commands = null;
    },
    // reading pixels of render targets back (crates/rf-webgpu/src/js.rs)
    rf_gpu_copy_to_buffer: (texture, x, y, width, height, buffer, bytesPerRow) => {
      commands ??= gpu().device.createCommandEncoder();
      commands.copyTextureToBuffer({ texture: objects[texture], origin: [x, y] }, { buffer: objects[buffer], bytesPerRow, rowsPerImage: height }, [width, height]);
    },
    rf_gpu_map_read: (buffer) => {
      const b = objects[buffer];
      b.rfMapped = false;
      b.mapAsync(GPUMapMode.READ).then(() => (b.rfMapped = true), () => {});
    },
    rf_gpu_mapped: (buffer) => (objects[buffer]?.rfMapped ? 1 : 0),
    rf_gpu_read_mapped: (buffer, ptr, len) => {
      const b = objects[buffer];
      memory().set(new Uint8Array(b.getMappedRange(0, len)), ptr);
      b.unmap();
      b.rfMapped = false;
    },
  };

  // Imports of the app itself (its own `extern "C"` functions) come from
  // `host.imports`. A function nobody gave stops with its name.
  const imports = { env: { ...env, ...(host.imports ?? {}) } };
  let module;
  if (wasm instanceof WebAssembly.Module) {
    module = wasm;
  } else if (wasm instanceof ArrayBuffer || ArrayBuffer.isView(wasm)) {
    module = await WebAssembly.compile(wasm);
  } else {
    const response = await (typeof wasm === "string" ? fetch(wasm) : wasm);
    module = await (WebAssembly.compileStreaming && response.headers?.get("content-type")?.startsWith("application/wasm")
      ? WebAssembly.compileStreaming(response)
      : WebAssembly.compile(await response.arrayBuffer()));
  }
  for (const item of WebAssembly.Module.imports(module)) {
    if (item.kind === "function" && !(item.name in imports.env)) {
      imports.env[item.name] = () => {
        throw new Error(`renderfi: the program needs the import ${item.name}, which this loader does not have`);
      };
    }
  }
  const instance = await WebAssembly.instantiate(module, imports);
  exports = instance.exports;

  return {
    exports,
    /** The WebGPU object with this number (for an app's custom target renderer). */
    gpuObject: (id) => objects[id],
    /** Text for a function of the program that takes (pointer, length). */
    giveText,
    /** Start the program: its `main`. It returns at once; the page's events drive it from here. */
    run() {
      exports.main(0, 0);
    },
  };
}

// ---- text that the program's fonts do not have ----

/** The CSS font of a text (`flags`: crates/rf-platform's `TextFlags`); the emoji fonts come first for emoji. */
const EMOJI_FONTS = '"Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"';
function textFont(flags, size) {
  const weight = flags & 0x3ff || 400;
  const italic = flags & (1 << 10) ? "italic " : "";
  const base = flags & (1 << 11) ? "ui-monospace, monospace" : "system-ui, sans-serif";
  const stack = flags & (1 << 12) ? `${EMOJI_FONTS}, ${base}` : `${base}, ${EMOJI_FONTS}`;
  return `${italic}${weight} ${size}px ${stack}`;
}

/**
 * The imports for text that no font of the program has (emoji, other
 * scripts): the browser measures it and draws it with its own fonts on an
 * `OffscreenCanvas`. Rust calls them once per new text and once per size
 * and colour it draws (crates/rf-app/src/web_text.rs), never per frame.
 * A host may give `textCanvas(width, height)` (tests); without a canvas
 * the program keeps its boxes for missing glyphs.
 */
function textImports({ memory, text, give, host }) {
  let canvas = null;
  let ctx = null;
  /** The 2D context, on a canvas of at least this size; null: none. */
  const context = (width, height) => {
    if (ctx === null) {
      const make = host.textCanvas ?? ((w, h) => (typeof OffscreenCanvas === "function" ? new OffscreenCanvas(w, h) : null));
      try {
        canvas = make(64, 64);
        ctx = canvas?.getContext("2d", { willReadFrequently: true }) ?? false;
      } catch {
        ctx = false;
      }
    }
    if (!ctx) return null;
    if (canvas.width < width || canvas.height < height) {
      canvas.width = Math.max(canvas.width, width);
      canvas.height = Math.max(canvas.height, height);
    }
    return ctx;
  };
  return {
    rf_web_text_ok: () => (context(1, 1) ? 1 : 0),
    rf_web_text_measure: (ptr, len, flags, out) => {
      const c = context(1, 1);
      if (!c) return 0;
      c.font = textFont(flags, 100);
      new DataView(memory().buffer).setFloat32(out, c.measureText(text(ptr, len)).width, true);
      return 1;
    },
    rf_web_text_draw: (ptr, len, flags, size, color, out) => {
      const s = text(ptr, len);
      let c = context(1, 1);
      if (!c) return 0;
      c.font = textFont(flags, size);
      const m = c.measureText(s);
      // the box of the ink, one pixel more on each side for the edges
      const left = Math.max(0, Math.ceil(m.actualBoundingBoxLeft ?? 0)) + 1;
      const right = Math.max(0, Math.ceil(m.actualBoundingBoxRight ?? m.width)) + 1;
      const up = Math.max(0, Math.ceil(m.actualBoundingBoxAscent ?? size)) + 1;
      const down = Math.max(0, Math.ceil(m.actualBoundingBoxDescent ?? 0)) + 1;
      const w = left + right;
      const h = up + down;
      if (!(w <= 2048 && h <= 2048)) return 0;
      c = context(w, h);
      // (a new size of the canvas resets the state of its context: set it all)
      c.clearRect(0, 0, w, h);
      c.font = textFont(flags, size);
      c.textBaseline = "alphabetic";
      c.textAlign = "left";
      c.fillStyle = "#" + (color & 0xffffff).toString(16).padStart(6, "0");
      c.fillText(s, left, up);
      const pixels = c.getImageData(0, 0, w, h).data;
      const [p] = give(new Uint8Array(pixels.buffer, pixels.byteOffset, w * h * 4));
      const v = new DataView(memory().buffer);
      [p, w, h, -left, -up].forEach((n, i) => v.setInt32(out + 4 * i, n, true));
      return 1;
    },
  };
}

/**
 * The imports of rf-net (crates/rf-net/src/web.rs). A host may give its own
 * `netFetch`, `WebSocket`, `setTimer` and `localStorage` (tests); else the
 * page's are used. Answers go back through the exports `rf_net_*`.
 */
function netImports({ memory, text, give, giveText, exports, host }) {
  const fetches = new Map();
  const sockets = new Map();
  const storage = () => host.localStorage ?? globalThis.localStorage;
  /** Bytes into the program's memory; nothing for no bytes. */
  const giveBytes = (bytes) => (bytes.length ? give(bytes) : [0, 0]);
  /** (pointer, length) of a string into `out` (two u32). */
  const writeOut = (out, s) => {
    const [p, n] = giveText(s);
    new DataView(memory().buffer).setUint32(out, p, true);
    new DataView(memory().buffer).setUint32(out + 4, n, true);
    return 1;
  };
  const wsEvent = (id, kind, code, bytes) => {
    const [p, n] = giveBytes(bytes);
    exports().rf_net_ws_event(id, kind, code, p, n);
  };
  const encode = (s) => new TextEncoder().encode(s ?? "");
  return {
    rf_net_fetch: (id, sp, sl, bp, bl, hasBody) => {
      const spec = JSON.parse(text(sp, sl));
      const body = hasBody ? memory().slice(bp, bp + bl) : undefined;
      const controller = new AbortController();
      fetches.set(id, controller);
      const timer = spec.timeout ? setTimeout(() => controller.abort("timeout"), spec.timeout) : 0;
      const done = (ok, why) => {
        clearTimeout(timer);
        fetches.delete(id);
        const [p, n] = giveBytes(encode(why));
        exports().rf_net_fetch_done(id, ok, p, n);
      };
      const run = host.netFetch ?? globalThis.fetch;
      run(spec.url, { method: spec.method, headers: spec.headers, body, redirect: spec.redirect, credentials: spec.credentials, signal: controller.signal })
        .then(async (r) => {
          const head = { statusText: r.statusText, url: r.url, redirected: r.redirected, headers: [...r.headers] };
          const [hp, hl] = giveText(JSON.stringify(head));
          exports().rf_net_fetch_head(id, r.status, hp, hl);
          if (r.body?.getReader) {
            const reader = r.body.getReader();
            for (;;) {
              const { done: end, value } = await reader.read();
              if (end) break;
              const [p, n] = giveBytes(value);
              if (n) exports().rf_net_fetch_data(id, p, n);
            }
          } else {
            const [p, n] = giveBytes(new Uint8Array(await r.arrayBuffer()));
            if (n) exports().rf_net_fetch_data(id, p, n);
          }
          done(1, "");
        })
        .catch((e) => {
          const reason = controller.signal.aborted ? (controller.signal.reason === "timeout" ? "timeout" : "abort") : String(e?.message ?? e);
          done(0, reason);
        });
    },
    rf_net_fetch_abort: (id) => fetches.get(id)?.abort("abort"),

    rf_net_ws_open: (id, up, ul, pp, pl) => {
      const protocols = text(pp, pl).split(",").filter((p) => p);
      let ws;
      try {
        ws = new (host.WebSocket ?? globalThis.WebSocket)(text(up, ul), protocols);
      } catch (e) {
        wsEvent(id, 3, 0, encode(String(e?.message ?? e)));
        wsEvent(id, 5, 1006, encode(""));
        return;
      }
      ws.binaryType = "arraybuffer";
      // messages sent while it connects wait here
      const waiting = [];
      sockets.set(id, { ws, waiting });
      ws.onopen = () => {
        for (const m of waiting) ws.send(m);
        waiting.length = 0;
        wsEvent(id, 0, 0, encode(ws.protocol));
      };
      ws.onmessage = (m) => (typeof m.data === "string" ? wsEvent(id, 1, 0, encode(m.data)) : wsEvent(id, 2, 0, new Uint8Array(m.data)));
      ws.onerror = () => wsEvent(id, 3, 0, encode("the WebSocket failed"));
      ws.onclose = (c) => {
        sockets.delete(id);
        wsEvent(id, c.wasClean ? 4 : 5, c.code, encode(c.reason));
      };
    },
    rf_net_ws_send: (id, binary, p, n) => {
      const s = sockets.get(id);
      if (!s || s.ws.readyState > 1) return 0;
      const data = binary ? memory().slice(p, p + n) : text(p, n);
      if (s.ws.readyState === 0) s.waiting.push(data);
      else s.ws.send(data);
      return 1;
    },
    rf_net_ws_close: (id, code, p, n) => sockets.get(id)?.ws.close(code, text(p, n)),

    rf_net_timer: (id, ms) => (host.setTimer ?? ((t, f) => setTimeout(f, t)))(ms, () => exports().rf_net_timer_due(id)),

    rf_net_storage_get: (kp, kl, out) => {
      const v = storage()?.getItem(text(kp, kl));
      return v == null ? 0 : writeOut(out, v);
    },
    rf_net_storage_set: (kp, kl, vp, vl) => {
      try {
        storage().setItem(text(kp, kl), text(vp, vl));
        return 1;
      } catch {
        return 0; // full, or no storage
      }
    },
    rf_net_storage_remove: (kp, kl) => storage()?.removeItem(text(kp, kl)),
    rf_net_storage_clear: () => storage()?.clear(),
    rf_net_storage_len: () => storage()?.length ?? 0,
    rf_net_storage_key: (i, out) => {
      const k = storage()?.key(i);
      return k == null ? 0 : writeOut(out, k);
    },
  };
}

// ---- sound (rf-audio's web host) ----

/**
 * The worklet of an output stream, on the browser's audio thread. It plays
 * from a queue of interleaved samples and asks the main thread for more
 * when the queue holds less than `lead` frames: `{ buffers, xruns }`, the
 * whole buffers it wants and the times it ran dry since it last asked.
 */
const AUDIO_WORKLET = `
class RfOutput extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const o = options.processorOptions;
    this.channels = o.channels;
    this.buffer = o.buffer;
    this.lead = o.lead;
    this.queue = [];
    this.head = 0;
    this.queued = 0;
    this.asked = 0;
    this.started = false;
    this.xruns = 0;
    this.port.onmessage = (e) => {
      const frames = e.data.length / this.channels;
      this.queue.push(e.data);
      this.queued += frames;
      this.asked = Math.max(0, this.asked - frames);
    };
  }
  process(inputs, outputs) {
    const out = outputs[0];
    const n = out[0].length;
    const ch = this.channels;
    let i = 0;
    while (i < n && this.queue.length) {
      const b = this.queue[0];
      const frames = b.length / ch;
      const take = Math.min(n - i, frames - this.head);
      for (let c = 0; c < out.length; c++) {
        const o = out[c];
        for (let f = 0; f < take; f++) o[i + f] = b[(this.head + f) * ch + c];
      }
      i += take;
      this.head += take;
      this.queued -= take;
      if (this.head === frames) {
        this.queue.shift();
        this.head = 0;
      }
    }
    if (i > 0) this.started = true;
    if (i < n) {
      for (const o of out) o.fill(0, i);
      if (this.started) this.xruns++;
    }
    const want = this.lead - this.queued - this.asked;
    if (want >= this.buffer) {
      const buffers = Math.floor(want / this.buffer);
      this.asked += buffers * this.buffer;
      this.port.postMessage({ buffers, xruns: this.xruns });
      this.xruns = 0;
    }
    return true;
  }
}
registerProcessor("rf-output", RfOutput);
`;

/** The events that let a page start its sound (user activation). */
const AUDIO_GESTURES = ["pointerdown", "pointerup", "keydown", "touchend"];

/**
 * The imports of rf-audio's web host (crates/rf-audio/src/device/web.rs).
 * One `AudioContext` for the page, made when the first stream opens; it
 * starts suspended, and the first pointer down, key down or touch end in
 * the page resumes it (browsers play nothing before). One
 * `AudioWorkletNode` per stream; its samples come from the export
 * `rf_audio_render`, on this thread. Until the context first runs, a
 * timer renders and drops the samples, so sounds asked for before the
 * gesture play silently. A host may give `AudioContext` and
 * `AudioWorkletNode` (tests); else the page's are used.
 */
function audioImports({ exports, host }) {
  const Context = () => host.AudioContext ?? globalThis.AudioContext;
  const Node = () => host.AudioWorkletNode ?? globalThis.AudioWorkletNode;
  let ctx = null;
  let module = null;
  let everRan = false;
  const streams = new Map();
  const resume = () => {
    if (ctx && ctx.state !== "running") ctx.resume().catch(() => {});
  };
  /** The samples of `frames` frames of stream `s`, or null when it closed. */
  const render = (s, frames) => {
    const p = exports().rf_audio_render(s.id, frames);
    return p ? new Float32Array(exports().memory.buffer, p, frames * s.channels) : null;
  };
  /** Before the context first runs: render at the clock's speed and drop it. */
  const pump = (s) => {
    const now = performance.now();
    let due = Math.min(Math.round(((now - s.last) / 1000) * s.rate), s.rate / 2);
    s.last = now;
    for (; due > 0; due -= s.buffer) if (!render(s, Math.min(due, s.buffer))) return;
  };
  const stopPumps = () => {
    for (const s of streams.values()) {
      clearInterval(s.pump);
      s.pump = 0;
    }
  };
  const context = () => {
    if (ctx) return ctx;
    const c = new (Context())({ latencyHint: "interactive" });
    const url = URL.createObjectURL(new Blob([AUDIO_WORKLET], { type: "text/javascript" }));
    module = c.audioWorklet.addModule(url);
    ctx = c;
    const target = host.window ?? globalThis;
    for (const g of AUDIO_GESTURES) target.addEventListener?.(g, resume, { capture: true, passive: true });
    ctx.addEventListener("statechange", () => {
      if (ctx.state === "running" && !everRan) {
        everRan = true;
        stopPumps();
      }
    });
    if (ctx.state === "running") everRan = true;
    return ctx;
  };
  return {
    rf_audio_available: () => (Context() && Node() && (host.window ?? globalThis).isSecureContext !== false ? 1 : 0),
    rf_audio_rate: () => {
      try {
        return context().sampleRate;
      } catch (e) {
        console.error(`renderfi: no AudioContext: ${e}`);
        return 0;
      }
    },
    rf_audio_latency: () => (ctx ? (ctx.baseLatency ?? 0) + (ctx.outputLatency ?? 0) : 0),
    rf_audio_open: (id, channels, buffer, lead) => {
      const s = { id, channels, buffer, rate: ctx.sampleRate, node: null, pump: 0, last: performance.now() };
      streams.set(id, s);
      if (!everRan) s.pump = setInterval(() => pump(s), 100);
      module.then(
        () => {
          if (streams.get(id) !== s) return;
          const node = new (Node())(ctx, "rf-output", {
            numberOfInputs: 0,
            numberOfOutputs: 1,
            outputChannelCount: [channels],
            processorOptions: { channels, buffer, lead },
          });
          node.port.onmessage = (e) => {
            const { buffers, xruns } = e.data;
            if (xruns) exports().rf_audio_xruns(id, xruns);
            const data = new Float32Array(buffers * buffer * channels);
            for (let k = 0; k < buffers; k++) {
              const v = render(s, buffer);
              if (!v) return;
              data.set(v, k * buffer * channels);
            }
            node.port.postMessage(data, [data.buffer]);
          };
          node.connect(ctx.destination);
          s.node = node;
        },
        (e) => {
          console.error(`renderfi: the AudioWorklet did not load: ${e}`);
          if (streams.get(id) === s) exports().rf_audio_failed(id);
        },
      );
    },
    rf_audio_close: (id) => {
      const s = streams.get(id);
      if (!s) return;
      streams.delete(id);
      clearInterval(s.pump);
      if (s.node) {
        s.node.port.onmessage = null;
        s.node.disconnect();
      }
    },
  };
}

/**
 * The page's file picker: an `<input type="file">`. `answer` gets the
 * chosen files (none when the user cancels). Without a document (a test
 * host) the answer is no files.
 */
function pickFiles(accept, multiple, answer) {
  const doc = globalThis.document;
  if (!doc) {
    queueMicrotask(() => answer([]));
    return;
  }
  const input = doc.createElement("input");
  input.type = "file";
  input.accept = accept;
  input.multiple = multiple;
  let done = false;
  const finish = (files) => {
    if (done) return;
    done = true;
    input.remove();
    answer(files);
  };
  input.addEventListener("change", () => finish(Array.from(input.files ?? [])));
  input.addEventListener("cancel", () => finish([]));
  input.style.display = "none";
  doc.body.append(input);
  input.click();
}

/**
 * `navigator.share` with `data` (title, text, url; empty ones left out)
 * and `files`, the blob: URLs of the picker (`blob:...#name`), given as
 * `File`s. `done(true)` when it resolves; `done(false, why)` when it is
 * rejected (the user cancelled) or the browser cannot share.
 */
async function shareData(data, files, done) {
  const nav = globalThis.navigator;
  if (!nav?.share) {
    done(false, "this browser cannot share (no navigator.share)");
    return;
  }
  const d = {};
  for (const k of ["title", "text", "url"]) if (data[k]) d[k] = data[k];
  try {
    if (files.length) {
      d.files = await Promise.all(
        files.map(async (f) => {
          const [url, name] = f.split("#");
          const blob = await (await fetch(url)).blob();
          return new File([blob], decodeURIComponent(name ?? url.split("/").pop()), { type: blob.type });
        }),
      );
    }
    if (nav.canShare && !nav.canShare(d)) {
      done(false, "the browser cannot share this");
      return;
    }
    await nav.share(d);
    done(true);
  } catch (e) {
    done(false, `${e?.name ?? "Error"}: ${e?.message ?? e}`);
  }
}

/** A download of `bytes` named `name` (a save on the web). */
function downloadFile(name, bytes) {
  const doc = globalThis.document;
  if (!doc) return;
  const url = URL.createObjectURL(new Blob([bytes]));
  const a = doc.createElement("a");
  a.href = url;
  a.download = name;
  a.style.display = "none";
  doc.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}

/** One timer of the page: a new call replaces the last one. */
let accessTimerId = 0;
function accessTimer(ms, f) {
  clearTimeout(accessTimerId);
  accessTimerId = setTimeout(f, ms);
}

/** Modifier keys as the bits of `rf_web_pointer` and `rf_web_key`. */
function modifiers(e, mac) {
  // On a Mac the Command key does what Ctrl does elsewhere (copy, paste,
  // undo), so the two change places: apps test one modifier everywhere.
  const ctrl = mac ? e.metaKey : e.ctrlKey;
  const logo = mac ? e.ctrlKey : e.metaKey;
  return (e.shiftKey ? 1 : 0) | (ctrl ? 2 : 0) | (e.altKey ? 4 : 0) | (logo ? 8 : 0);
}

/**
 * The host of a real page: the canvas, a hidden text field for the
 * keyboard, and the browser's own functions. `connect(runtime)` adds the
 * DOM event listeners once the program exists.
 */
export function domHost(canvas, gpu, options = {}) {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform ?? "");
  // The keyboard focus is on a hidden text field: only a text field gets
  // `input` and composition events (typed text, IME, phone keyboards).
  const field = document.createElement("textarea");
  // (not aria-hidden: the field takes the focus, and a hidden element must
  // not hold it; screen readers get the tree from `screenReader` below)
  field.setAttribute("aria-label", "Keyboard input");
  field.autocapitalize = "off";
  field.autocomplete = "off";
  field.spellcheck = false;
  // no on-screen keyboard until the app says that text can be typed
  field.inputMode = "none";
  field.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;padding:0;border:0;opacity:0;pointer-events:none;resize:none;font-size:16px";
  document.body.appendChild(field);
  // the screen reader's copy of the tree (see `screenReader`)
  const access = options.accessibility === "off" ? null : screenReader(canvas, field, options);

  // Autofill (crates/rf-platform/src/backend/web/mod.rs): while a field
  // with an `autocomplete` field name is edited, a hidden <form> has one
  // <input> per field of its form, over the field the app draws. Browsers
  // fill in and save logins only for real inputs of a real form. They are
  // almost transparent but not display:none or visibility:hidden (the
  // browser must count them as shown), and take no pointer events.
  let form = null;
  const inputs = new Map(); // slot -> <input>
  let formSlot = null; // the slot whose input takes the keyboard
  let imeOn = false;
  let inputEvents = null; // (input, slot) => adds the listeners (connect)
  const formStyle = "position:fixed;left:0;top:0;width:0;height:0;margin:0;padding:0;border:0;opacity:0.01;pointer-events:none;overflow:visible";
  // (16px: Safari on a phone zooms into a smaller text field that gets the focus)
  const inputStyle = "position:absolute;margin:0;padding:0;border:0;outline:none;box-sizing:border-box;background:transparent;color:transparent;caret-color:transparent;pointer-events:none;font-size:16px";
  /** Where the keyboard focus belongs: the input of the edited field, else the text area. */
  const keyTarget = () => (imeOn && formSlot != null && inputs.get(formSlot)) || field;
  const own = (el) => el != null && (el === field || (form?.contains(el) ?? false));
  /** Move the keyboard focus to `keyTarget()`, when the page has it (from input to input at once: no blur between, so a phone's keyboard stays). */
  const retarget = () => {
    const t = keyTarget();
    const active = document.activeElement;
    if (active !== t && own(active)) t.focus({ preventScroll: true });
  };
  const placeForm = () => {
    if (!form) return;
    const r = canvas.getBoundingClientRect();
    form.style.left = `${r.left}px`;
    form.style.top = `${r.top}px`;
  };
  const setAttrs = (input, a) => {
    input.type = a.type;
    for (const name of ["inputmode", "autocomplete", "name", "autocapitalize", "autocorrect", "enterkeyhint"]) {
      if (a[name] == null) input.removeAttribute(name);
      else input.setAttribute(name, a[name]);
    }
    input.spellcheck = !!a.spellcheck;
  };
  const setRect = (input, [x, y, w, h]) => {
    input.style.left = `${x}px`;
    input.style.top = `${y}px`;
    input.style.width = `${Math.max(w, 1)}px`;
    input.style.height = `${Math.max(h, 1)}px`;
  };
  /** An input that goes: the text area takes the keyboard focus first, so the app keeps it. */
  const leave = (input) => {
    if (document.activeElement === input) field.focus({ preventScroll: true });
  };
  const endForm = (save) => {
    if (!form) return;
    for (const input of inputs.values()) leave(input);
    if (save) {
      // the browser sees the form sent and offers to save the password;
      // the submit handler stops the navigation
      if (form.requestSubmit) form.requestSubmit();
      else form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    } else {
      for (const input of inputs.values()) input.value = "";
    }
    form.remove();
    form = null;
    inputs.clear();
    formSlot = null;
  };

  const channel = new MessageChannel();
  let woken = null;
  channel.port1.onmessage = () => {
    const f = woken;
    woken = null;
    f?.();
  };
  let timer = 0;
  let frame = false;
  // a phone shows its keyboard for a focus inside a tap's event only: the
  // field is focused again then (`showKeyboard`), and the blur of that
  // second focus is not a loss of the keyboard focus
  let keyboardOpen = false;
  let refocus = false;
  // beforeunload asks the user first (Platform::set_prevent_quit)
  let preventQuit = false;
  // paste: while the paste keys are down, the `paste` event brings the text
  let pasteKey = false;
  let reads = [];
  // deviceorientation on or off (set by `connect`)
  let orientationSwitch = null;

  const host = {
    gpu,
    field,
    access,
    now: () => performance.now(),
    log: (level, s) => [console.log, console.warn, console.error][level]?.(s),
    requestFrame(f) {
      if (!frame) {
        frame = true;
        requestAnimationFrame(() => {
          frame = false;
          f();
        });
      }
    },
    wake(f) {
      if (!woken) channel.port2.postMessage(0);
      woken = f;
    },
    setTimer(ms, f) {
      clearTimeout(timer);
      if (ms >= 0) timer = setTimeout(f, ms);
    },
    setTitle: (s) => (document.title = s),
    preventQuit: (on) => (preventQuit = on),
    setCursor: (s) => (canvas.style.cursor = s),
    clipboardWrite: (s) => navigator.clipboard?.writeText(s).catch(() => {}),
    clipboardRead(answer) {
      if (pasteKey) {
        // the `paste` event follows; ask the clipboard itself if it does not
        const read = { answer, timer: setTimeout(() => host.readClipboard(read), 250) };
        reads.push(read);
      } else {
        host.readClipboard({ answer });
      }
    },
    readClipboard(read) {
      reads = reads.filter((r) => r !== read);
      const text = navigator.clipboard?.readText ? navigator.clipboard.readText() : Promise.reject();
      text.then(
        (s) => read.answer(s),
        () => read.answer(null),
      );
    },
    ime(allowed, x, y, _width, height) {
      // a phone shows its keyboard only where text can be typed
      field.inputMode = allowed ? "text" : "none";
      if (!allowed) keyboardOpen = false;
      imeOn = allowed;
      retarget();
      if (x >= 0) {
        // the IME's window opens at the field: put it at the caret
        const r = canvas.getBoundingClientRect();
        field.style.left = `${r.left + x}px`;
        field.style.top = `${r.top + y + height}px`;
      }
    },
    /**
     * The program kept the IME's composition as typed text (its field lost
     * the focus, the caret moved): the hidden field ends the composition by
     * a blur and takes the focus again at once.
     */
    imeReset() {
      const target = keyTarget();
      if (document.activeElement !== target) return;
      refocus = true;
      target.blur();
      target.focus({ preventScroll: true });
      refocus = false;
      if (target === field) field.value = "";
    },
    pointerLock: (lock) => (lock ? canvas.requestPointerLock?.() : document.exitPointerLock?.()),
    fullscreen: (on) => (on ? canvas.requestFullscreen?.().catch(() => {}) : document.fullscreenElement && document.exitFullscreen()),
    focus: () => keyTarget().focus({ preventScroll: true }),
    /** The steps for the hidden <form> of autofill (rf_platform::autofill::web_steps). */
    form(steps) {
      for (const s of steps) {
        const input = inputs.get(s.slot);
        switch (s.op) {
          case "add": {
            if (!form) {
              form = document.createElement("form");
              form.style.cssText = formStyle;
              form.noValidate = true;
              form.setAttribute("autocomplete", "on");
              form.addEventListener("submit", (e) => e.preventDefault());
              document.body.appendChild(form);
              placeForm();
            }
            const el = document.createElement("input");
            el.id = `rf-autofill-${s.slot}`;
            el.style.cssText = inputStyle;
            el.tabIndex = -1;
            setAttrs(el, s.attrs);
            el.value = s.text;
            el.readOnly = s.readonly;
            setRect(el, s.rect);
            inputEvents?.(el, s.slot);
            form.appendChild(el);
            inputs.set(s.slot, el);
            break;
          }
          case "rect":
            if (input) setRect(input, s.rect);
            break;
          case "hints":
            if (input) setAttrs(input, s.attrs);
            break;
          case "text":
            if (input) input.value = s.text;
            break;
          case "select":
            try {
              input?.setSelectionRange(s.start, s.end);
            } catch {
              // (an input type without a caret)
            }
            break;
          case "focus":
            formSlot = s.slot;
            break;
          case "remove":
            if (input) {
              leave(input);
              input.value = "";
              input.remove();
              inputs.delete(s.slot);
            }
            break;
          case "end":
            endForm(s.save);
            break;
        }
      }
      retarget();
    },
    /**
     * After a tap of a finger or a pen: when the tap gave a text field the
     * focus (the app turned text input on while it handled the tap), focus
     * the hidden field again, so the phone shows its keyboard. Browsers
     * show it only for a focus inside the tap's own event.
     */
    /**
     * Send `deviceorientation` events to the program (on) or stop. False
     * when the browser has none.
     */
    deviceOrientation(on) {
      if (typeof DeviceOrientationEvent === "undefined") return false;
      orientationSwitch?.(on);
      return true;
    },
    showKeyboard() {
      const target = keyTarget();
      if ((target === field && field.inputMode !== "text") || keyboardOpen) return;
      keyboardOpen = true;
      refocus = document.activeElement === target;
      if (refocus) target.blur();
      target.focus({ preventScroll: true });
      refocus = false;
    },
    async fetch(url) {
      const response = await fetch(url);
      return { status: response.status, bytes: new Uint8Array(await response.arrayBuffer()) };
    },

    /** Send the page's events to the program. */
    connect(runtime) {
      const x = runtime.exports;
      const at = (e) => {
        const r = canvas.getBoundingClientRect();
        return [e.clientX - r.left, e.clientY - r.top];
      };
      const size = () => {
        const r = canvas.getBoundingClientRect();
        x.rf_web_resize(r.width, r.height, window.devicePixelRatio || 1);
        access?.place();
        placeForm();
      };
      size();
      new ResizeObserver(size).observe(canvas);
      window.addEventListener(
        "scroll",
        () => {
          access?.place();
          placeForm();
        },
        { passive: true, capture: true },
      );
      // the scale changes when the window moves to another screen or the page is zoomed
      const watchScale = () => {
        matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`).addEventListener("change", () => (size(), watchScale()), { once: true });
      };
      watchScale();

      // the page's own env(safe-area-inset-*): the padding of a hidden element
      const probe = document.createElement("div");
      probe.style.cssText = "position: fixed; visibility: hidden; pointer-events: none; padding: env(safe-area-inset-top, 0px) env(safe-area-inset-right, 0px) env(safe-area-inset-bottom, 0px) env(safe-area-inset-left, 0px)";
      document.body.appendChild(probe);
      const safeArea = () => {
        // (a test's small DOM has no computed styles)
        const s = globalThis.getComputedStyle?.(probe);
        if (!s) return;
        x.rf_web_safe_area(...["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"].map((p) => parseFloat(s[p]) || 0));
      };
      safeArea();
      window.addEventListener("resize", safeArea);
      window.addEventListener("orientationchange", safeArea);

      // The keyboard on the screen covers a part of the page; the page keeps
      // its size, as on iOS and Android, and the app scrolls the focused
      // field above the keyboard (env(keyboard-inset-*)). Chrome tells the
      // keyboard's box (VirtualKeyboard API, once its keyboard overlays the
      // page); Safari makes the visual viewport shorter.
      const keyboard = (r) => x.rf_web_keyboard?.(...(r && r.height > 0 ? [r.x, r.y, r.width, r.height] : [0, 0, 0, 0]));
      const vk = globalThis.navigator?.virtualKeyboard;
      if (vk) {
        vk.overlaysContent = true;
        vk.addEventListener("geometrychange", () => keyboard(vk.boundingRect));
      } else if (globalThis.visualViewport) {
        const viewport = () => {
          const bottom = visualViewport.offsetTop + visualViewport.height;
          const h = window.innerHeight - bottom;
          // (a small gap is a bar of the browser, not a keyboard)
          keyboard(h > 80 ? { x: 0, y: bottom, width: window.innerWidth, height: h } : null);
        };
        visualViewport.addEventListener("resize", viewport);
        visualViewport.addEventListener("scroll", viewport);
      }

      // The device's tilt (rf-platform's Platform::device_tilt): the
      // deviceorientation events while the app wants them, at most 30 a
      // second, with the screen's turn. iOS Safari sends them only after
      // the user allowed it (DeviceOrientationEvent.requestPermission), and
      // asks only inside a tap: the first tap after the app wants the tilt
      // asks. Until then, and when the user says no, env(device-tilt-*)
      // gives its fallback.
      let orientationOn = false;
      let orientationAsk = false;
      let orientationLast = -1e9;
      const orientation = (e) => {
        if (e.beta == null || e.gamma == null) return;
        const now = performance.now();
        if (now - orientationLast < 33) return;
        orientationLast = now;
        const angle = globalThis.screen?.orientation?.angle ?? window.orientation ?? 0;
        x.rf_web_device_tilt(e.alpha ?? 0, e.beta, e.gamma, angle);
      };
      orientationSwitch = (on) => {
        if (on === orientationOn) return;
        orientationOn = on;
        if (!on) {
          window.removeEventListener("deviceorientation", orientation);
          orientationAsk = false;
          return;
        }
        window.addEventListener("deviceorientation", orientation);
        // (iOS: the events come only once the user allowed them)
        if (typeof DeviceOrientationEvent.requestPermission === "function") orientationAsk = true;
      };
      const askOrientation = () => {
        if (!orientationAsk) return;
        orientationAsk = false;
        DeviceOrientationEvent.requestPermission()
          .then((state) => {
            if (state === "granted" && orientationOn) window.addEventListener("deviceorientation", orientation);
          })
          .catch(() => {});
      };

      const queries = ["(prefers-color-scheme: dark)", "(prefers-reduced-motion: reduce)", "(prefers-contrast: more)"].map((q) => matchMedia(q));
      // the pointing devices, for the UI's @media (pointer), (hover), (any-pointer), (any-hover)
      const pointers = ["(pointer: coarse)", "(pointer: fine)", "(hover: hover)", "(any-pointer: coarse)", "(any-pointer: fine)", "(any-hover: hover)"].map((q) => matchMedia(q));
      const pointerBits = () => pointers.reduce((bits, q, i) => bits | (q.matches ? 2 << i : 0), 1);
      // (less transparency: a browser that does not know the query says no)
      const transparency = matchMedia("(prefers-reduced-transparency: reduce)");
      const appearance = () => x.rf_web_appearance(...queries.map((q) => (q.matches ? 1 : 0)), pointerBits(), transparency.matches ? 1 : 0);
      appearance();
      [...queries, ...pointers, transparency].forEach((q) => q.addEventListener("change", appearance));

      // The app decides what a finger does (scroll, tap, pinch: renderfi's
      // touch.rs), so the browser does nothing with the canvas: no scroll,
      // no zoom, no double-tap wait.
      canvas.style.touchAction = "none";
      // the press must not move the focus away from the text field
      canvas.addEventListener("mousedown", (e) => e.preventDefault());
      canvas.addEventListener("contextmenu", (e) => e.preventDefault());
      // pointerType as the program counts it: 0 mouse, 1 pen, 2 touch
      const device = (e) => (e.pointerType === "touch" ? 2 : e.pointerType === "pen" ? 1 : 0);
      const pointer = (kind, e, button) => x.rf_web_pointer(kind, ...at(e), button, modifiers(e, mac), device(e), e.pointerId >>> 0);
      canvas.addEventListener("pointerdown", (e) => {
        canvas.setPointerCapture?.(e.pointerId);
        host.focus();
        pointer(1, e, e.button);
      });
      canvas.addEventListener("pointerup", (e) => {
        pointer(2, e, e.button);
        // a tap on a text field: the phone's keyboard (iOS also in touchend)
        if (device(e) !== 0) host.showKeyboard();
        askOrientation();
      });
      canvas.addEventListener(
        "touchend",
        () => {
          host.showKeyboard();
          askOrientation();
        },
        { passive: true },
      );
      canvas.addEventListener("pointercancel", (e) => pointer(4, e, 0));
      canvas.addEventListener("pointerleave", (e) => pointer(3, e, 0));
      canvas.addEventListener("pointermove", (e) => {
        if (document.pointerLockElement === canvas) x.rf_web_pointer_delta(e.movementX, e.movementY);
        else pointer(0, e, 0);
      });
      // the user closed the keyboard (the viewport is as high again): a tap opens it again
      globalThis.visualViewport?.addEventListener("resize", () => {
        if (visualViewport.height >= window.innerHeight * 0.9) keyboardOpen = false;
      });
      document.addEventListener("pointerlockchange", () => x.rf_web_pointer_lock_changed(document.pointerLockElement === canvas ? 1 : 0));
      canvas.addEventListener(
        "wheel",
        (e) => {
          e.preventDefault(); // the page does not scroll
          x.rf_web_wheel(e.deltaX, e.deltaY, e.deltaMode, modifiers(e, mac));
        },
        { passive: false },
      );

      // (`inForm`: typed into an input of autofill, which edits by itself)
      const key = (pressed, inForm = false) => (e) => {
        // keys that the IME takes are not the app's
        if (e.isComposing || e.keyCode === 229) return;
        const mods = modifiers(e, mac) | (inForm ? 16 : 0);
        pasteKey = pressed && (mods & 2) !== 0 && e.key.toLowerCase() === "v";
        const handled = x.rf_web_key(pressed ? 1 : 0, e.repeat ? 1 : 0, mods, ...runtime.giveText(e.key), ...runtime.giveText(e.code));
        pasteKey = false;
        if (handled) e.preventDefault();
      };
      // typed text and the IME, from the hidden field or a text field of
      // the screen reader's copy
      let composed = false;
      // half of a character (a high surrogate at the end of the text) waits
      // for the other half: UTF-8 has no halves, they would become U+FFFD
      let half = "";
      const whole = (s) => {
        s = half + s;
        const last = s.charCodeAt(s.length - 1);
        half = last >= 0xd800 && last <= 0xdbff ? s.slice(-1) : "";
        return half ? s.slice(0, -1) : s;
      };
      /** Sends typed text; true while the IME composes (the field keeps its text). */
      const typed = (e) => {
        const composing = e.isComposing || e.inputType === "insertCompositionText" || e.inputType === "insertFromComposition";
        if (!composing && !composed && e.inputType === "insertText" && e.data) {
          const s = whole(e.data);
          if (s) x.rf_web_text(...runtime.giveText(s));
        }
        return composing;
      };
      const composition = (e) => x.rf_web_composition(0, ...runtime.giveText(e.data));
      const compositionEnd = (e) => {
        x.rf_web_composition(1, ...runtime.giveText(e.data));
        // some browsers send the composed text once more as an `input` event
        composed = true;
        setTimeout(() => (composed = false), 0);
      };
      const paste = (e) => {
        e.preventDefault();
        const read = reads.shift();
        if (read) {
          clearTimeout(read.timer);
          read.answer(e.clipboardData?.getData("text/plain") ?? null);
        }
      };
      field.addEventListener("keydown", key(true));
      field.addEventListener("keyup", key(false));
      field.addEventListener("input", (e) => {
        if (!typed(e)) field.value = "";
      });
      field.addEventListener("compositionupdate", composition);
      field.addEventListener("compositionend", (e) => {
        compositionEnd(e);
        field.value = "";
      });
      field.addEventListener("paste", paste);
      // the app has the keyboard while the field, an input of autofill or
      // the copy has the focus
      const ours = (el) => own(el) || (access?.layer.contains(el) ?? false);
      const focus = () => refocus || x.rf_web_focus(1);
      const blur = (e) => {
        if (refocus) return; // (showKeyboard focuses the field again at once)
        if (ours(e.relatedTarget)) return; // (to another of ours: the keyboard stays)
        keyboardOpen = false;
        x.rf_web_focus(0);
      };
      field.addEventListener("focus", focus);
      field.addEventListener("blur", blur);
      // The inputs of autofill: each edits its own text, and its text and
      // caret go to the program after every change (typed, pasted, composed,
      // or filled in by the browser, also into an input without the focus).
      const report = (input, slot) => {
        const caret = document.activeElement === input;
        const start = caret ? (input.selectionStart ?? -1) : -1;
        const end = caret ? (input.selectionEnd ?? -1) : -1;
        x.rf_web_field(slot, ...runtime.giveText(input.value), start, end);
      };
      inputEvents = (input, slot) => {
        input.addEventListener("keydown", key(true, true));
        input.addEventListener("keyup", key(false, true));
        for (const type of ["input", "change", "select"]) input.addEventListener(type, () => report(input, slot));
        input.addEventListener("focus", focus);
        input.addEventListener("blur", blur);
      };
      // the caret moved inside the focused input (arrows, a click of the browser's own)
      document.addEventListener("selectionchange", () => {
        const active = document.activeElement;
        for (const [slot, input] of inputs) if (input === active) report(input, slot);
      });
      access?.connect(runtime, { key, typed, composition, compositionEnd, paste, ours, focus: (on) => x.rf_web_focus(on ? 1 : 0) });

      // the page's life (rf_platform::Lifecycle): 0 shown, 1 hidden, 2
      // frozen, 3 resumed, 4 the page goes, 5 online, 6 offline
      const life = (kind) => x.rf_web_lifecycle?.(kind);
      document.addEventListener("visibilitychange", () => life(document.visibilityState === "hidden" ? 1 : 0));
      document.addEventListener("freeze", () => life(2));
      document.addEventListener("resume", () => life(3));
      let leaving = false;
      window.addEventListener("beforeunload", (e) => {
        leaving = true;
        life(4);
        if (preventQuit) e.preventDefault();
      });
      window.addEventListener("pagehide", (e) => {
        // into the back-forward cache: frozen; else the page goes (once)
        if (e.persisted) life(2);
        else if (!leaving) life(4);
      });
      window.addEventListener("pageshow", (e) => {
        leaving = false;
        if (e.persisted) life(3);
      });
      window.addEventListener("online", () => life(5));
      window.addEventListener("offline", () => life(6));
      if (document.visibilityState === "hidden") life(1);

      // drags from other programs: text, or files as blob: URLs
      const files = (e) => (Array.from(e.dataTransfer?.types ?? []).includes("Files") ? 1 : 0);
      let inside = 0;
      canvas.addEventListener("dragenter", (e) => {
        e.preventDefault();
        if (inside++ === 0) x.rf_web_drag(0, ...at(e), files(e));
      });
      canvas.addEventListener("dragover", (e) => {
        e.preventDefault();
        x.rf_web_drag(1, ...at(e), files(e));
      });
      canvas.addEventListener("dragleave", () => {
        if (--inside === 0) x.rf_web_drag(2, 0, 0, 0);
      });
      canvas.addEventListener("drop", (e) => {
        e.preventDefault();
        inside = 0;
        const list = Array.from(e.dataTransfer?.files ?? []);
        // a file has no path in a browser: the app gets a URL it can fetch,
        // with the file's name after the `#`
        const data = list.length ? list.map((f) => `${URL.createObjectURL(f)}#${encodeURIComponent(f.name)}`).join("\r\n") : (e.dataTransfer?.getData("text/plain") ?? "");
        x.rf_web_drop(...at(e), list.length ? 1 : 0, ...runtime.giveText(data));
      });
      host.focus();
    },
  };
  return host;
}

/**
 * Screen reader support: a copy of the app's accessibility tree in the
 * page, which the browser gives to the screen reader. The program sends
 * edits of the copy (crates/rf-access/src/backend/web_map.rs says what
 * they are) and gets the screen reader's clicks, focus moves and new
 * values back as event lines.
 *
 * - It costs nothing until it is turned on. By default
 *   (`accessibility: "auto"`) the layer has one hidden button, "Turn on
 *   screen reader support", which a screen reader finds first; pressing it
 *   turns the copy on. `"on"` turns it on at the start, `"off"` never.
 * - The layer lies over the canvas with the same box. It is not drawn
 *   (opacity 0) and takes no pointer events, but it is not `display:none`
 *   or `visibility:hidden`, so screen readers read it and their focus box
 *   is where the app draws the node.
 * - The focus follows the app: when the app's focus moves, the element of
 *   the node gets the DOM focus, if the app had the keyboard (the hidden
 *   text field or the layer had the focus).
 * - The keyboard keeps working: keys on the layer go to the same handler
 *   as keys on the hidden field. A text field of the app is a real
 *   `<input>` or `<textarea>` in the copy; typed text and the IME go to the
 *   app as from the hidden field, and the field then shows the app's own
 *   text and caret again (the app decides what a key does).
 * - Two hidden live regions (polite and assertive) say what the app's
 *   live regions (`status`, `alert`) show.
 *
 * `keyboard` (from `domHost`) has the handlers of the hidden field.
 */
export function screenReader(canvas, field, options = {}) {
  const doc = canvas.ownerDocument;
  const mode = options.accessibility ?? "auto";
  const hidden = "position:absolute;left:0;top:0;width:1px;height:1px;margin:0;padding:0;border:0;overflow:hidden;clip-path:inset(50%);white-space:nowrap";
  const layer = doc.createElement("div");
  layer.style.cssText = "position:fixed;left:0;top:0;width:0;height:0;margin:0;padding:0;opacity:0;pointer-events:none";
  const root = doc.createElement("div");
  root.style.cssText = "position:absolute;left:0;top:0;width:0;height:0";
  layer.appendChild(root);
  if (canvas.parentNode) canvas.after(layer);
  else doc.body.appendChild(layer);

  let runtime = null;
  let keyboard = null;
  let ready = false;
  let wanted = mode === "on";
  let on = false;
  let button = null;
  const regions = {};
  const els = new Map();
  let applying = false;
  let appFocus = null;

  const send = (line) => runtime.exports.rf_access_event(...runtime.giveText(line));
  /** The element of the copy at or above `target`. */
  const mirrorOf = (target) => {
    for (let el = target; el && el !== layer; el = el.parentNode) if (el.id && els.get(el.id) === el) return el;
    return null;
  };
  const isField = (el) => el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && el.type !== "range");
  // offsets: the program counts characters, the DOM UTF-16 units
  const units = (s, chars) => {
    let i = 0;
    for (const c of s) {
      if (chars-- <= 0) break;
      i += c.length;
    }
    return i;
  };
  const chars = (s, units) => Array.from(s.slice(0, units)).length;
  const select = (el) => {
    if (el.rfSel && doc.activeElement === el) el.setSelectionRange(units(el.value, el.rfSel[0]), units(el.value, el.rfSel[1]));
  };
  /** A field shows the app's text and caret again (after typing, which the app may refuse). */
  const sync = (el) => {
    if (el.rfComposing) return;
    if (el.value !== (el.rfValue ?? "")) el.value = el.rfValue ?? "";
    select(el);
  };

  const turnOn = () => {
    if (on || !runtime) return;
    on = true;
    button?.remove();
    button = null;
    for (const live of ["polite", "assertive"]) {
      const region = doc.createElement("div");
      region.setAttribute("aria-live", live);
      region.style.cssText = hidden;
      layer.appendChild(region);
      regions[live] = region;
    }
    runtime.exports.rf_access_enable();
  };

  const setAttrs = (el, attrs) => {
    for (const [k, v] of Object.entries(attrs)) {
      if (k === "value" && (el.tagName === "INPUT" || el.tagName === "TEXTAREA")) {
        el.rfValue = v ?? "";
        if (!el.rfComposing && el.value !== el.rfValue) el.value = el.rfValue;
      } else if (v == null) el.removeAttribute(k);
      else el.setAttribute(k, v);
    }
  };
  const place = (el, [x, y, w, h]) => {
    const s = el.style;
    s.left = `${x}px`;
    s.top = `${y}px`;
    s.width = `${w}px`;
    s.height = `${h}px`;
  };
  const setText = (el, text) => {
    if (!el.rfText) el.rfText = el.insertBefore(doc.createTextNode(""), el.firstChild);
    el.rfText.data = text;
  };
  const insert = (el, parent, index) => {
    const p = parent == null ? root : els.get(parent);
    p.insertBefore(el, p.children[index] ?? null);
  };
  const make = (tag) => {
    const el = doc.createElement(tag === "range" ? "input" : tag);
    if (tag === "range") el.type = "range";
    if (tag === "input") el.type = "text";
    el.style.cssText = "position:absolute;margin:0;padding:0;border:0;box-sizing:border-box";
    return el;
  };
  const focus = (id) => {
    appFocus = id;
    const active = doc.activeElement;
    // only when the app has the keyboard: the page's other parts keep theirs
    if (active !== field && !layer.contains(active)) return;
    const el = id == null ? null : els.get(id);
    if (el) {
      if (active !== el) el.focus({ preventScroll: true });
      select(el);
    } else if (active !== field) {
      field.focus({ preventScroll: true });
    }
  };
  const say = (live, text) => {
    const region = regions[live];
    // the same text again: a change the screen reader hears
    region.textContent = region.textContent === text ? `${text} ` : text;
  };
  const run = (op) => {
    const el = typeof op[1] === "string" && op[0] !== "s" ? els.get(op[1]) : null;
    switch (op[0]) {
      case "n": {
        const [, id, parent, index, tag, attrs, rect, text] = op;
        const made = make(tag);
        made.id = id;
        els.set(id, made);
        setAttrs(made, attrs);
        place(made, rect);
        if (text != null) setText(made, text);
        insert(made, parent, index);
        break;
      }
      case "a":
        setAttrs(el, op[2]);
        break;
      case "t":
        setText(el, op[2]);
        break;
      case "b":
        place(el, op[2]);
        break;
      case "m":
        insert(el, op[2], op[3]);
        break;
      case "d":
        el.remove();
        break;
      case "r":
        el.remove();
        els.delete(op[1]);
        break;
      case "c":
        el.rfSel = [op[2], op[3]];
        select(el);
        break;
      case "f":
        focus(op[1]);
        break;
      case "s":
        say(op[1], op[2]);
        break;
      case "z":
        root.replaceChildren();
        els.clear();
        break;
    }
  };

  return {
    layer,
    /** The elements of the copy by id (for tests). */
    elements: els,
    /** True once the copy is turned on. */
    get on() {
      return on;
    },
    /** Put the layer over the canvas (the page calls it when the canvas moves or changes size). */
    place() {
      const r = canvas.getBoundingClientRect();
      const s = layer.style;
      s.left = `${r.left}px`;
      s.top = `${r.top}px`;
      s.width = `${r.width}px`;
      s.height = `${r.height}px`;
    },
    /** Turn it on, as the button does. */
    enable() {
      wanted = true;
      if (ready) turnOn();
    },
    /** The program has a bridge (`active`: it is on already). */
    ready(active) {
      ready = true;
      if (active || wanted) {
        turnOn();
      } else if (mode === "auto" && !button) {
        button = doc.createElement("button");
        button.textContent = options.accessibilityLabel ?? "Turn on screen reader support";
        button.style.cssText = hidden;
        button.addEventListener("click", () => {
          // the keyboard goes to the app; then the focus follows it into the copy
          if (doc.activeElement === button) field.focus({ preventScroll: true });
          wanted = true;
          turnOn();
        });
        layer.insertBefore(button, layer.firstChild);
      }
    },
    /** Apply the program's edits (a JSON array). */
    apply(json) {
      applying = true;
      try {
        for (const op of JSON.parse(json)) run(op);
      } finally {
        applying = false;
      }
    },
    /** Send the layer's events to the program. */
    connect(rt, kb) {
      runtime = rt;
      keyboard = kb;
      const down = kb?.key(true);
      const up = kb?.key(false);
      layer.addEventListener("click", (e) => {
        const el = mirrorOf(e.target);
        if (el && !applying && el.type !== "range") send(`click ${el.id}`);
      });
      layer.addEventListener("focusin", (e) => {
        if (applying) return;
        kb?.focus(true);
        const el = mirrorOf(e.target);
        if (el && el.id !== appFocus) send(`focus ${el.id}`);
      });
      layer.addEventListener("focusout", (e) => {
        if (!applying && kb && !kb.ours(e.relatedTarget)) kb.focus(false);
      });
      layer.addEventListener("keydown", (e) => e.target !== button && down?.(e));
      layer.addEventListener("keyup", (e) => e.target !== button && up?.(e));
      layer.addEventListener("input", (e) => {
        const el = mirrorOf(e.target);
        if (!el || applying) return;
        if (el.type === "range") {
          // without a step the app steps itself, as for the arrow keys
          if (el.getAttribute("step") === "any") {
            const up = Number(el.value) > Number(el.rfValue);
            el.value = el.rfValue;
            send(`step ${el.id} ${up ? "up" : "down"}`);
          } else {
            send(`value ${el.id} ${el.value}`);
          }
        } else if (isField(el)) {
          const typing = e.inputType === "insertText" || e.inputType === "insertCompositionText" || e.inputType === "insertFromComposition" || e.isComposing;
          // typed text goes as from the hidden field; another change (a
          // screen reader's or the phone's own) sets the whole text
          if (typing) kb?.typed(e);
          else send(`text ${el.id} ${el.value}`);
          sync(el);
        }
      });
      layer.addEventListener("compositionupdate", (e) => {
        const el = mirrorOf(e.target);
        if (el) el.rfComposing = true;
        kb?.composition(e);
      });
      layer.addEventListener("compositionend", (e) => {
        kb?.compositionEnd(e);
        const el = mirrorOf(e.target);
        if (el) {
          el.rfComposing = false;
          sync(el);
        }
      });
      layer.addEventListener("paste", (e) => kb?.paste(e));
      // the screen reader moved the caret of a field
      doc.addEventListener("selectionchange", () => {
        const el = doc.activeElement;
        if (applying || !el || !isField(el) || els.get(el.id) !== el || el.rfComposing) return;
        const sel = [chars(el.value, el.selectionStart), chars(el.value, el.selectionEnd)];
        if (el.rfSel && el.rfSel[0] === sel[0] && el.rfSel[1] === sel[1]) return;
        el.rfSel = sel;
        send(`select ${el.id} ${sel[0]} ${sel[1]}`);
      });
    },
  };
}

/** Write a message into the canvas (for a page that cannot run the app). */
export function showMessage(canvas, message) {
  const r = canvas.getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  canvas.width = Math.max(1, Math.round(r.width * scale));
  canvas.height = Math.max(1, Math.round(r.height * scale));
  const c = canvas.getContext("2d");
  if (!c) return;
  c.scale(scale, scale);
  c.fillStyle = "#16181d";
  c.fillRect(0, 0, r.width, r.height);
  c.fillStyle = "#e6e6e6";
  c.font = "16px system-ui, sans-serif";
  c.textBaseline = "top";
  // break the text into lines that fit
  const words = message.split(" ");
  let line = "";
  let y = 24;
  for (const word of words) {
    if (line && c.measureText(`${line} ${word}`).width > r.width - 48) {
      c.fillText(line, 24, y);
      y += 24;
      line = word;
    } else {
      line = line ? `${line} ${word}` : word;
    }
  }
  c.fillText(line, 24, y);
}

/**
 * Why a page has no WebGPU, in words a user can act on, or `null` when it
 * has. Each case is a different fix, so each has its own message.
 */
export function webgpuProblem(step, detail) {
  switch (step) {
    case "insecure":
      return `WebGPU needs a secure page. Open it as http://localhost:${location.port || 80}/ or over https, not as ${location.origin}.`;
    case "api":
      return "This browser has no WebGPU (navigator.gpu is missing). Use a current Chrome, Edge, Firefox or Safari. On Linux, Chrome needs chrome://flags/#enable-unsafe-webgpu and chrome://flags/#enable-vulkan turned on.";
    case "adapter":
      return "The browser has WebGPU but gives no GPU adapter. Open chrome://gpu and look at the WebGPU line. On Linux, turn on chrome://flags/#enable-vulkan, or start Chrome with --enable-unsafe-webgpu --enable-features=Vulkan. A GPU on the browser's block list also gives no adapter (chrome://flags/#ignore-gpu-blocklist).";
    case "device":
      return `The GPU adapter gives no device: ${detail || "no reason given"}.`;
    case "context":
      return "The canvas gives no WebGPU context.";
    default:
      return null;
  }
}

/**
 * Take the GPU for a canvas: the device and the canvas's WebGPU context.
 * On failure: `{ problem }`, a message from `webgpuProblem`.
 */
export async function canvasGpu(canvas) {
  if (globalThis.isSecureContext === false) return { problem: webgpuProblem("insecure") };
  if (!navigator.gpu) return { problem: webgpuProblem("api") };
  const adapter = await navigator.gpu.requestAdapter().catch(() => null);
  if (!adapter) return { problem: webgpuProblem("adapter") };
  let reason = "";
  const device = await adapter.requestDevice().catch((e) => {
    reason = e?.message ?? String(e);
    return null;
  });
  if (!device) return { problem: webgpuProblem("device", reason) };
  const context = canvas.getContext("webgpu");
  if (!context) return { problem: webgpuProblem("context") };
  const format = navigator.gpu.getPreferredCanvasFormat();
  const configure = (alphaMode) => context.configure({ device, format, alphaMode });
  configure("opaque");
  device.addEventListener?.("uncapturederror", (e) => console.error(`renderfi: WebGPU: ${e.error?.message}`));
  return {
    device,
    format,
    resize(width, height) {
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
    },
    currentView: () => context.getCurrentTexture().createView(),
    /** A transparent window: the page shows through where the frame is not opaque. */
    setTransparent: (on) => configure(on ? "premultiplied" : "opaque"),
  };
}

/**
 * Run an app in a page. `options.wasm`: the URL of the program (or a
 * `Response`, or bytes). `options.canvas`: a canvas element or the id of
 * one; without it a canvas that fills the page is made. `options.imports`:
 * functions for the app's own `extern "C"` imports.
 * `options.accessibility`: screen reader support, `"auto"` (the default:
 * a hidden button turns it on), `"on"` or `"off"` (see `screenReader`).
 *
 * Returns the runtime (see `instantiate`), or `null` when the browser has
 * no WebGPU: then the canvas shows a message.
 */
export async function start(options) {
  let canvas = typeof options.canvas === "string" ? document.getElementById(options.canvas) : options.canvas;
  if (!canvas) {
    canvas = document.createElement("canvas");
    canvas.style.cssText = "position:fixed;left:0;top:0;width:100vw;height:100vh;display:block";
    document.body.appendChild(canvas);
  }
  const gpu = await canvasGpu(canvas);
  if (gpu.problem) {
    showMessage(canvas, gpu.problem);
    console.error(`renderfi: ${gpu.problem}`);
    return null;
  }
  const host = domHost(canvas, gpu, options);
  host.imports = options.imports;
  const runtime = await instantiate(options.wasm, host);
  host.connect(runtime);
  runtime.run();
  return runtime;
}
