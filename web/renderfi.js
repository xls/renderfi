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
// exports `rf_web_*` and `rf_http_*` (the page tells Rust). The Rust side is
// crates/rf-platform/src/backend/web, crates/rf-webgpu/src/js.rs,
// crates/rf-http/src/web.rs and crates/rf-util/src/time.rs.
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
    rf_web_set_cursor: (ptr, len) => host.setCursor(text(ptr, len)),
    rf_web_clipboard_write: (ptr, len) => host.clipboardWrite(text(ptr, len)),
    rf_web_clipboard_read: () =>
      host.clipboardRead((value) => {
        const [ptr, len] = giveText(value);
        exports.rf_web_clipboard_text(value == null ? 0 : 1, ptr, len);
      }),
    rf_web_ime: (allowed, x, y, width, height) => host.ime(allowed !== 0, x, y, width, height),
    rf_web_pointer_lock: (lock) => host.pointerLock(lock !== 0),
    rf_web_fullscreen: (on) => host.fullscreen(on !== 0),
    rf_web_focus_canvas: () => host.focus(),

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

    // WebGPU (crates/rf-webgpu/src/js.rs)
    rf_gpu_create: (kind, ptr, len) => keep(makers[kind](JSON.parse(text(ptr, len), revive))),
    rf_gpu_destroy: (id) => {
      objects[id]?.destroy?.();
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
    rf_gpu_set_pipeline: (pipeline) => pass.setPipeline(objects[pipeline]),
    // (u32::MAX, which arrives as -1: the group has no dynamic offset)
    rf_gpu_set_bind_group: (index, group, offset) => pass.setBindGroup(index, objects[group], offset === -1 ? [] : [offset]),
    rf_gpu_set_vertex_buffer: (slot, buffer) => pass.setVertexBuffer(slot, objects[buffer]),
    rf_gpu_draw: (vertices, instances, firstInstance) => pass.draw(vertices, instances, 0, firstInstance),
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
export function domHost(canvas, gpu) {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform ?? "");
  // The keyboard focus is on a hidden text field: only a text field gets
  // `input` and composition events (typed text, IME, phone keyboards).
  const field = document.createElement("textarea");
  field.setAttribute("aria-hidden", "true");
  field.autocapitalize = "off";
  field.autocomplete = "off";
  field.spellcheck = false;
  // no on-screen keyboard until the app says that text can be typed
  field.inputMode = "none";
  field.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;padding:0;border:0;opacity:0;pointer-events:none;resize:none;font-size:16px";
  document.body.appendChild(field);

  const channel = new MessageChannel();
  let woken = null;
  channel.port1.onmessage = () => {
    const f = woken;
    woken = null;
    f?.();
  };
  let timer = 0;
  let frame = false;
  // paste: while the paste keys are down, the `paste` event brings the text
  let pasteKey = false;
  let reads = [];

  const host = {
    gpu,
    field,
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
      if (x >= 0) {
        // the IME's window opens at the field: put it at the caret
        const r = canvas.getBoundingClientRect();
        field.style.left = `${r.left + x}px`;
        field.style.top = `${r.top + y + height}px`;
      }
    },
    pointerLock: (lock) => (lock ? canvas.requestPointerLock?.() : document.exitPointerLock?.()),
    fullscreen: (on) => (on ? canvas.requestFullscreen?.().catch(() => {}) : document.fullscreenElement && document.exitFullscreen()),
    focus: () => field.focus({ preventScroll: true }),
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
      };
      size();
      new ResizeObserver(size).observe(canvas);
      // the scale changes when the window moves to another screen or the page is zoomed
      const watchScale = () => {
        matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`).addEventListener("change", () => (size(), watchScale()), { once: true });
      };
      watchScale();

      const queries = ["(prefers-color-scheme: dark)", "(prefers-reduced-motion: reduce)", "(prefers-contrast: more)"].map((q) => matchMedia(q));
      const appearance = () => x.rf_web_appearance(...queries.map((q) => (q.matches ? 1 : 0)));
      appearance();
      queries.forEach((q) => q.addEventListener("change", appearance));

      canvas.style.touchAction = "none";
      // the press must not move the focus away from the text field
      canvas.addEventListener("mousedown", (e) => e.preventDefault());
      canvas.addEventListener("contextmenu", (e) => e.preventDefault());
      canvas.addEventListener("pointerdown", (e) => {
        canvas.setPointerCapture(e.pointerId);
        host.focus();
        x.rf_web_pointer(1, ...at(e), e.button, modifiers(e, mac));
      });
      canvas.addEventListener("pointerup", (e) => x.rf_web_pointer(2, ...at(e), e.button, modifiers(e, mac)));
      canvas.addEventListener("pointercancel", () => x.rf_web_pointer(3, 0, 0, 0, 0));
      canvas.addEventListener("pointerleave", () => x.rf_web_pointer(3, 0, 0, 0, 0));
      canvas.addEventListener("pointermove", (e) => {
        if (document.pointerLockElement === canvas) x.rf_web_pointer_delta(e.movementX, e.movementY);
        else x.rf_web_pointer(0, ...at(e), 0, modifiers(e, mac));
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

      const key = (pressed) => (e) => {
        // keys that the IME takes are not the app's
        if (e.isComposing || e.keyCode === 229) return;
        const mods = modifiers(e, mac);
        pasteKey = pressed && (mods & 2) !== 0 && e.key.toLowerCase() === "v";
        const handled = x.rf_web_key(pressed ? 1 : 0, e.repeat ? 1 : 0, mods, ...runtime.giveText(e.key), ...runtime.giveText(e.code));
        pasteKey = false;
        if (handled) e.preventDefault();
      };
      field.addEventListener("keydown", key(true));
      field.addEventListener("keyup", key(false));
      let composed = false;
      field.addEventListener("input", (e) => {
        const composing = e.isComposing || e.inputType === "insertCompositionText" || e.inputType === "insertFromComposition";
        if (!composing && !composed && e.inputType === "insertText" && e.data) x.rf_web_text(...runtime.giveText(e.data));
        if (!composing) field.value = "";
      });
      field.addEventListener("compositionupdate", (e) => x.rf_web_composition(0, ...runtime.giveText(e.data)));
      field.addEventListener("compositionend", (e) => {
        x.rf_web_composition(1, ...runtime.giveText(e.data));
        field.value = "";
        // some browsers send the composed text once more as an `input` event
        composed = true;
        setTimeout(() => (composed = false), 0);
      });
      field.addEventListener("paste", (e) => {
        e.preventDefault();
        const read = reads.shift();
        if (read) {
          clearTimeout(read.timer);
          read.answer(e.clipboardData?.getData("text/plain") ?? null);
        }
      });
      field.addEventListener("focus", () => x.rf_web_focus(1));
      field.addEventListener("blur", () => x.rf_web_focus(0));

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
  const host = domHost(canvas, gpu);
  host.imports = options.imports;
  const runtime = await instantiate(options.wasm, host);
  host.connect(runtime);
  runtime.run();
  return runtime;
}
