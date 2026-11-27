//! The WebGPU calls, through the page's loader (`web/renderfi.js`).
//!
//! WebGPU is a JavaScript API of objects. The loader keeps the objects in a
//! table and Rust names them by number (0 is "none"). Objects are made from
//! a descriptor in JSON, which is the descriptor of the WebGPU call itself:
//! the loader parses it, puts the object in for every `{"$": number}` and
//! calls `device.create...`. So the loader knows nothing about renderfi's
//! pipelines, and this crate has no code per kind of object.

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Make an object: `kind` is one of the `KIND_*` constants and `json`
    /// its descriptor. Returns its number.
    fn rf_gpu_create(kind: u32, json: *const u8, len: usize) -> u32;
    /// Forget an object (and destroy a buffer or a texture).
    fn rf_gpu_destroy(id: u32);
    fn rf_gpu_write_buffer(buffer: u32, offset: u32, data: *const u8, len: usize);
    /// Write the texels of a rectangle. `data` has `bytes_per_row` bytes
    /// from one row to the next.
    fn rf_gpu_write_texture(texture: u32, x: u32, y: u32, width: u32, height: u32, data: *const u8, len: usize, bytes_per_row: u32);
    /// Give the canvas this size in device pixels. Returns its texture
    /// format: 0 `bgra8unorm`, 1 `rgba8unorm`.
    fn rf_gpu_canvas(width: u32, height: u32) -> u32;
    /// Start a render pass that clears to this color. `view` 0: the
    /// canvas's texture of this frame.
    fn rf_gpu_begin(view: u32, r: f32, g: f32, b: f32, a: f32);
    fn rf_gpu_set_pipeline(pipeline: u32);
    fn rf_gpu_set_bind_group(index: u32, group: u32);
    fn rf_gpu_set_vertex_buffer(slot: u32, buffer: u32);
    fn rf_gpu_draw(vertices: u32, instances: u32, first_instance: u32);
    /// End the render pass and give its commands to the GPU.
    fn rf_gpu_end();
}

pub const KIND_SHADER: u32 = 0;
pub const KIND_BIND_GROUP_LAYOUT: u32 = 1;
pub const KIND_PIPELINE_LAYOUT: u32 = 2;
pub const KIND_RENDER_PIPELINE: u32 = 3;
pub const KIND_SAMPLER: u32 = 4;
pub const KIND_BIND_GROUP: u32 = 5;
pub const KIND_TEXTURE: u32 = 6;
pub const KIND_TEXTURE_VIEW: u32 = 7;
pub const KIND_BUFFER: u32 = 8;

// `GPUBufferUsage`, `GPUTextureUsage` and `GPUShaderStage` flags.
pub const BUFFER_COPY_DST: u32 = 8;
pub const BUFFER_VERTEX: u32 = 32;
pub const BUFFER_UNIFORM: u32 = 64;
pub const BUFFER_STORAGE: u32 = 128;
pub const TEXTURE_COPY_SRC: u32 = 1;
pub const TEXTURE_COPY_DST: u32 = 2;
pub const TEXTURE_BINDING: u32 = 4;
pub const TEXTURE_RENDER_ATTACHMENT: u32 = 16;
pub const STAGE_VERTEX: u32 = 1;
pub const STAGE_FRAGMENT: u32 = 2;

/// A string as a JSON string (shader code has quotes and line ends).
pub fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push(' '),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn create(kind: u32, json: &str) -> u32 {
    unsafe { rf_gpu_create(kind, json.as_ptr(), json.len()) }
}

pub fn destroy(id: u32) {
    if id != 0 {
        unsafe { rf_gpu_destroy(id) }
    }
}

pub fn write_buffer(buffer: u32, offset: usize, data: &[u8]) {
    if !data.is_empty() {
        unsafe { rf_gpu_write_buffer(buffer, offset as u32, data.as_ptr(), data.len()) }
    }
}

/// Write `width x height` texels at (`x`, `y`). `data` starts at the first
/// texel and has `bytes_per_row` bytes from one row to the next.
pub fn write_texture(texture: u32, x: u32, y: u32, width: u32, height: u32, data: &[u8], bytes_per_row: usize) {
    unsafe { rf_gpu_write_texture(texture, x, y, width, height, data.as_ptr(), data.len(), bytes_per_row as u32) }
}

/// Size the canvas. Returns the name of its texture format.
pub fn canvas(width: u32, height: u32) -> &'static str {
    match unsafe { rf_gpu_canvas(width, height) } {
        1 => "rgba8unorm",
        _ => "bgra8unorm",
    }
}

pub fn begin(view: u32, clear: [f32; 4]) {
    unsafe { rf_gpu_begin(view, clear[0], clear[1], clear[2], clear[3]) }
}
pub fn set_pipeline(pipeline: u32) {
    unsafe { rf_gpu_set_pipeline(pipeline) }
}
pub fn set_bind_group(index: u32, group: u32) {
    unsafe { rf_gpu_set_bind_group(index, group) }
}
pub fn set_vertex_buffer(slot: u32, buffer: u32) {
    unsafe { rf_gpu_set_vertex_buffer(slot, buffer) }
}
pub fn draw(vertices: u32, instances: u32, first_instance: u32) {
    unsafe { rf_gpu_draw(vertices, instances, first_instance) }
}
pub fn end() {
    unsafe { rf_gpu_end() }
}
