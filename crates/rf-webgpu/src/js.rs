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
    /// 1: the canvas shows the page through where the frame is not opaque
    /// (`alphaMode: "premultiplied"`); 0: it is opaque.
    fn rf_gpu_canvas_transparent(on: u32);
    /// Start a render pass. It clears to the color, or keeps what the
    /// texture has when `load` is 1. `view` 0: the canvas's texture of this
    /// frame. The first pass or copy after a submit starts a new list of
    /// commands.
    fn rf_gpu_begin(view: u32, load: u32, r: f32, g: f32, b: f32, a: f32);
    /// Start a render pass of the 3D pipeline: it clears `color` to the
    /// color and `depth` to 1 (far). With a `resolve` view (not 0) the
    /// samples of `color` are averaged into it at the end and `color` is
    /// not kept; else `color` is kept. The depth is never kept.
    fn rf_gpu_begin_3d(color: u32, resolve: u32, depth: u32, r: f32, g: f32, b: f32, a: f32);
    fn rf_gpu_set_pipeline(pipeline: u32);
    /// `offset` is the dynamic offset of the group's one dynamic buffer;
    /// `NO_OFFSET` for a group without one.
    fn rf_gpu_set_bind_group(index: u32, group: u32, offset: u32);
    fn rf_gpu_set_vertex_buffer(slot: u32, buffer: u32);
    fn rf_gpu_draw(vertices: u32, instances: u32, first_instance: u32);
    /// Read 32-bit indices from `buffer`, from `offset` bytes on.
    fn rf_gpu_set_index_buffer(buffer: u32, offset: u32);
    /// Draw `count` indices (one instance).
    fn rf_gpu_draw_indexed(count: u32);
    /// A line in the browser's console: `level` 0 is a note, 1 a warning,
    /// 2 an error (the import of rf-platform's `web::log`).
    fn rf_web_log(level: u32, text: *const u8, len: usize);
    /// End the render pass.
    fn rf_gpu_end();
    /// Copy `width x height` texels at (`x`, `y`) of one texture to (`to_x`,
    /// `to_y`) of another (same format). Not inside a render pass.
    fn rf_gpu_copy(from: u32, to: u32, x: u32, y: u32, width: u32, height: u32, to_x: u32, to_y: u32);
    /// Give the commands since the last submit to the GPU.
    fn rf_gpu_submit();
    /// Copy `width x height` texels at (`x`, `y`) of a texture into a
    /// buffer, rows `bytes_per_row` apart. Not inside a render pass.
    fn rf_gpu_copy_to_buffer(texture: u32, x: u32, y: u32, width: u32, height: u32, buffer: u32, bytes_per_row: u32);
    /// Map a buffer to read it (after the submit of the copies into it).
    fn rf_gpu_map_read(buffer: u32);
    /// 1 when the buffer is mapped and can be read.
    fn rf_gpu_mapped(buffer: u32) -> u32;
    /// Copy the first `len` bytes of a mapped buffer to `data` and unmap it.
    fn rf_gpu_read_mapped(buffer: u32, data: *mut u8, len: usize);
}

/// For [`set_bind_group`]: the group has no dynamic offset.
pub const NO_OFFSET: u32 = u32::MAX;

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
pub const BUFFER_MAP_READ: u32 = 1;
pub const BUFFER_COPY_DST: u32 = 8;
pub const BUFFER_INDEX: u32 = 16;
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

/// GPU memory of the buffers and textures made with [`create_sized`].
static BUFFERS: rf_util::mem::Counter = rf_util::mem::Counter::new("gpu/webgpu/buffers");
static TEXTURES: rf_util::mem::Counter = rf_util::mem::Counter::new("gpu/webgpu/textures");
/// The size and counter of each of them, by object number.
type Sizes = std::collections::HashMap<u32, (usize, &'static rf_util::mem::Counter)>;
static SIZES: std::sync::Mutex<Option<Sizes>> = std::sync::Mutex::new(None);

/// [`create`] for a buffer or a texture of `bytes`: counted in the memory
/// counters until it is destroyed.
pub fn create_sized(kind: u32, json: &str, bytes: usize) -> u32 {
    let id = create(kind, json);
    let counter = if kind == KIND_BUFFER { &BUFFERS } else { &TEXTURES };
    if id != 0 {
        counter.add(bytes);
        SIZES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(id, (bytes, counter));
    }
    id
}

pub fn destroy(id: u32) {
    if id != 0 {
        if let Some((bytes, counter)) = SIZES.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&id)) {
            counter.sub(bytes);
        }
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

/// Start a render pass into `view`: cleared to `clear`, or with what the
/// texture has for `None`.
pub fn canvas_transparent(on: bool) {
    unsafe { rf_gpu_canvas_transparent(on as u32) }
}

pub fn begin(view: u32, clear: Option<[f32; 4]>) {
    let c = clear.unwrap_or_default();
    unsafe { rf_gpu_begin(view, clear.is_none() as u32, c[0], c[1], c[2], c[3]) }
}
/// Start a pass of the 3D pipeline (see `rf_gpu_begin_3d`).
pub fn begin_3d(color: u32, resolve: u32, depth: u32, clear: [f32; 4]) {
    unsafe { rf_gpu_begin_3d(color, resolve, depth, clear[0], clear[1], clear[2], clear[3]) }
}
pub fn set_index_buffer(buffer: u32, offset: u32) {
    unsafe { rf_gpu_set_index_buffer(buffer, offset) }
}
pub fn draw_indexed(count: u32) {
    unsafe { rf_gpu_draw_indexed(count) }
}
/// A line in the browser's console: 0 a note, 1 a warning, 2 an error.
pub fn log(level: u32, text: &str) {
    unsafe { rf_web_log(level, text.as_ptr(), text.len()) }
}
pub fn set_pipeline(pipeline: u32) {
    unsafe { rf_gpu_set_pipeline(pipeline) }
}
pub fn set_bind_group(index: u32, group: u32, offset: u32) {
    unsafe { rf_gpu_set_bind_group(index, group, offset) }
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
/// Copy the texels `rect` (x0 y0 x1 y1) of `from` to `to`, top left at `at`.
pub fn copy(from: u32, to: u32, rect: [u32; 4], at: [u32; 2]) {
    unsafe { rf_gpu_copy(from, to, rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1], at[0], at[1]) }
}
pub fn submit() {
    unsafe { rf_gpu_submit() }
}
/// Copy the texels `rect` (x, y, width, height) of `texture` into `buffer`,
/// rows `bytes_per_row` apart.
pub fn copy_to_buffer(texture: u32, rect: [u32; 4], buffer: u32, bytes_per_row: usize) {
    unsafe { rf_gpu_copy_to_buffer(texture, rect[0], rect[1], rect[2], rect[3], buffer, bytes_per_row as u32) }
}
pub fn map_read(buffer: u32) {
    unsafe { rf_gpu_map_read(buffer) }
}
pub fn mapped(buffer: u32) -> bool {
    unsafe { rf_gpu_mapped(buffer) != 0 }
}
/// Fill `data` from the start of a mapped buffer, and unmap it.
pub fn read_mapped(buffer: u32, data: &mut [u8]) {
    unsafe { rf_gpu_read_mapped(buffer, data.as_mut_ptr(), data.len()) }
}
