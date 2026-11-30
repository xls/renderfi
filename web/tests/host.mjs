// A host for tests: what `renderfi.js` needs from a page, with no page.
// Time only moves when the test says so, and nothing runs by itself: the
// test calls `settle()` to run what a page would run next. Node and Deno
// can both use it.
//
// Two GPUs for it:
// - `mockGpu()`: records what the program gives WebGPU and draws nothing.
//   It works everywhere (Node has no WebGPU).
// - `offscreenGpu(device, width, height)`: a real WebGPU device (Deno has
//   one) with a texture in the place of the canvas, which the test reads back.

/** FNV-1a, 64 bits, as 16 hex digits: the hash of the native reference. */
export function fnv(bytes) {
  let h = 0xcbf29ce484222325n;
  for (const b of bytes) h = ((h ^ BigInt(b)) * 0x100000001b3n) & 0xffffffffffffffffn;
  return h.toString(16).padStart(16, "0");
}

export function testHost(gpu, files = {}) {
  let now = 1000;
  let frame = null;
  let wake = null;
  let timer = null;
  const answers = [];
  const host = {
    gpu,
    logs: [],
    title: "",
    cursor: "default",
    clipboard: null,
    now: () => now,
    log(level, text) {
      host.logs.push([level, text]);
      if (level === 2) console.error(text);
    },
    requestFrame: (f) => (frame = f),
    wake: (f) => (wake = f),
    setTimer: (ms, f) => (timer = ms >= 0 ? { at: now + ms, f } : null),
    setTitle: (s) => (host.title = s),
    setCursor: (s) => (host.cursor = s),
    clipboardWrite: (s) => (host.clipboard = s),
    clipboardRead: (answer) => answers.push(() => answer(host.clipboard)),
    ime() {},
    pointerLock() {},
    fullscreen() {},
    focus() {},
    // files of the test in the place of the network
    fetch: async (url) => (url in files ? { status: 200, bytes: files[url] } : { status: 404, bytes: new Uint8Array() }),

    /**
     * Run what waits, as a page would: tasks, answers, and animation
     * frames (each 1/60 s after the last). Stops when nothing waits, or
     * after `frames` animation frames (an animation never stops by itself).
     */
    async settle(frames = 8) {
      for (let guard = 0; guard < 1000; guard++) {
        // promises of the host (fetch) finish between the turns
        await new Promise((done) => setTimeout(done, 0));
        if (wake) {
          const f = wake;
          wake = null;
          f();
        } else if (answers.length) {
          answers.shift()();
        } else if (frame && frames > 0) {
          const f = frame;
          frame = null;
          frames--;
          now += 1000 / 60;
          f();
        } else {
          return;
        }
      }
      throw new Error("settle: the app never comes to rest");
    },
    /** Let `ms` pass: the timer fires when it is due. */
    async advance(ms) {
      now += ms;
      if (timer && timer.at <= now) {
        const f = timer.f;
        timer = null;
        f();
      }
      await host.settle();
    },
  };
  return host;
}

/**
 * A GPU that draws nothing and keeps what it was given. `frames` gets one
 * entry per render pass: where it drew, whether it kept what was there,
 * the bytes of the instance and clip buffers at that time, and the draw
 * calls. `copies` counts the texture copies.
 */
export function mockGpu() {
  const gpu = { format: "bgra8unorm", width: 0, height: 0, frames: [], shaders: [], pipelines: [], textureWrites: 0, copies: 0 };
  let next = 1;
  const object = (kind, more = {}) => ({ kind, id: next++, destroy() {}, ...more });
  const encoder = {
    beginRenderPass(d) {
      const a = d.colorAttachments[0];
      if (d.depthStencilAttachment) {
        // a pass of the 3D pipeline: only counted
        gpu.passes3d = (gpu.passes3d ?? 0) + 1;
        return { setPipeline() {}, setBindGroup() {}, setVertexBuffer() {}, setIndexBuffer() {}, drawIndexed() {}, end() {} };
      }
      const pass = { target: a.view === "canvas" ? "canvas" : "texture", load: a.loadOp === "load", clear: Array.from(a.clearValue), groups: [], vertex: null, pipeline: null, draws: [] };
      return {
        setPipeline: (p) => (pass.pipeline = p),
        setBindGroup: (i, g) => (pass.groups[i] = g),
        setVertexBuffer: (_slot, b) => (pass.vertex = b),
        draw: (vertices, instances, firstVertex, firstInstance) => pass.draws.push({ vertices, instances, firstVertex, firstInstance }),
        end() {
          // group 0 has the clip table (binding 0)
          const clips = pass.groups[0].desc.entries[0].resource.buffer;
          gpu.frames.push({
            target: pass.target,
            load: pass.load,
            clear: pass.clear,
            instances: pass.vertex.data.slice(0, pass.vertex.written),
            clips: clips.data.slice(0, clips.written),
            draws: pass.draws,
          });
        },
      };
    },
    copyTextureToTexture() {
      gpu.copies++;
    },
    finish: () => ({}),
  };
  gpu.device = {
    createShaderModule: (d) => (gpu.shaders.push(d.code), object("shader", { getCompilationInfo: async () => ({ messages: [] }) })),
    createBindGroupLayout: (d) => object("layout", { desc: d }),
    createPipelineLayout: (d) => object("pipeline-layout", { desc: d }),
    createRenderPipeline: (d) => (gpu.pipelines.push(d), object("pipeline", { desc: d })),
    createSampler: (d) => object("sampler", { desc: d }),
    createBindGroup: (d) => object("group", { desc: d }),
    createTexture: (d) => object("texture", { desc: d, createView: () => object("view") }),
    createBuffer: (d) => object("buffer", { desc: d, data: new Uint8Array(d.size), written: 0 }),
    createCommandEncoder: () => encoder,
    queue: {
      writeBuffer(buffer, offset, data, dataOffset, size) {
        buffer.data.set(data.subarray(dataOffset, dataOffset + size), offset);
        buffer.written = offset + size;
      },
      writeTexture() {
        gpu.textureWrites++;
      },
      submit() {},
    },
  };
  gpu.resize = (width, height) => ((gpu.width = width), (gpu.height = height));
  gpu.currentView = () => "canvas";
  return gpu;
}

/** A small GLB file: one triangle, in a node and a mesh named `name`. */
export function triangleGlb(name) {
  const bin = new Uint8Array(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]).buffer);
  const json = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [{ name, mesh: 0 }],
    meshes: [{ name, primitives: [{ attributes: { POSITION: 0 } }] }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: "VEC3", min: [0, 0, 0], max: [1, 1, 0] }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: bin.length }],
    buffers: [{ byteLength: bin.length }],
  };
  const text = new TextEncoder().encode(JSON.stringify(json));
  // (chunks are 4-byte aligned; the JSON is padded with spaces)
  const jsonChunk = new Uint8Array(Math.ceil(text.length / 4) * 4).fill(0x20);
  jsonChunk.set(text);
  const out = new Uint8Array(12 + 8 + jsonChunk.length + 8 + bin.length);
  const v = new DataView(out.buffer);
  v.setUint32(0, 0x46546c67, true); // "glTF"
  v.setUint32(4, 2, true);
  v.setUint32(8, out.length, true);
  v.setUint32(12, jsonChunk.length, true);
  v.setUint32(16, 0x4e4f534a, true); // "JSON"
  out.set(jsonChunk, 20);
  const b = 20 + jsonChunk.length;
  v.setUint32(b, bin.length, true);
  v.setUint32(b + 4, 0x004e4942, true); // "BIN"
  out.set(bin, b + 8);
  return out;
}

/** The line of the native reference for a frame of `mockGpu`. */
export function frameLine(name, frame) {
  const draws = frame.draws.map((d) => `${d.firstInstance}:${d.instances}`).join(",");
  return `step ${name} instances=${frame.instances.length / 48} ${fnv(frame.instances)} clips=${frame.clips.length / 128} ${fnv(frame.clips)} draws=${draws}`;
}

/**
 * A real device with a texture where the canvas would be. `read()` gives
 * the texture's pixels as B G R A bytes, rows top to bottom.
 */
export function offscreenGpu(device) {
  const gpu = { device, format: "bgra8unorm", width: 0, height: 0, texture: null };
  gpu.resize = (width, height) => {
    gpu.texture?.destroy();
    gpu.texture = device.createTexture({ size: [width, height], format: gpu.format, usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });
    [gpu.width, gpu.height] = [width, height];
  };
  gpu.currentView = () => gpu.texture.createView();
  gpu.read = async () => {
    const { width, height } = gpu;
    const pitch = Math.ceil((width * 4) / 256) * 256;
    const buffer = device.createBuffer({ size: pitch * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    const commands = device.createCommandEncoder();
    commands.copyTextureToBuffer({ texture: gpu.texture }, { buffer, bytesPerRow: pitch, rowsPerImage: height }, [width, height]);
    device.queue.submit([commands.finish()]);
    await buffer.mapAsync(GPUMapMode.READ);
    const mapped = new Uint8Array(buffer.getMappedRange());
    const pixels = new Uint8Array(width * height * 4);
    for (let y = 0; y < height; y++) pixels.set(mapped.subarray(y * pitch, y * pitch + width * 4), y * width * 4);
    buffer.unmap();
    buffer.destroy();
    return pixels;
  };
  return gpu;
}
