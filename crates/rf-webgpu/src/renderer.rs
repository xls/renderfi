//! The device: the WebGPU calls of the shared frame code
//! (`rf_render::gpu::Device`).

use crate::js::{self, json_string};
use crate::shaders::{self, Variant};
use crate::mesh3d::Mesh3d;
use crate::targets::{TargetPass, TargetTexture};
use rf_render::gpu::{
    Atlas, BuilderOptions, Clip, CopySource, FRAMES_IN_FLIGHT, GpuRenderer, Instance, PageFormat, PageUpload, PassTarget, PipelineKind, PresentHook, PresentMode,
    Step, TargetFill, as_bytes,
};
use rf_render::scene3d::Scene3d;

/// The renderer of this backend: the shared frame code over WebGPU.
pub type WebGpuRenderer = GpuRenderer<WebGpuDevice>;

/// Format of render targets: the bytes are B G R A like `Surface` pixels.
pub(crate) const TARGET_FORMAT: &str = "bgra8unorm";

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 128, "the layouts in shaders/wgsl/ui.vert.wgsl");

/// The vertex buffer layout of [`Instance`] (see `shaders/wgsl/ui.vert.wgsl`).
const INSTANCE_LAYOUT: &str = r#"{"arrayStride":48,"stepMode":"instance","attributes":[
{"shaderLocation":0,"offset":0,"format":"float32x4"},
{"shaderLocation":1,"offset":16,"format":"float32x2"},
{"shaderLocation":2,"offset":24,"format":"unorm8x4"},
{"shaderLocation":3,"offset":28,"format":"unorm8x4"},
{"shaderLocation":4,"offset":32,"format":"unorm8x4"},
{"shaderLocation":5,"offset":36,"format":"uint32x2"},
{"shaderLocation":6,"offset":44,"format":"uint16x2"}]}"#;

/// Premultiplied source-over.
const BLEND: &str = r#"{"color":{"srcFactor":"one","dstFactor":"one-minus-src-alpha"},"alpha":{"srcFactor":"one","dstFactor":"one-minus-src-alpha"}}"#;

/// Bytes from one viewport size to the next in the viewport buffer: a
/// frame with effect layers draws into textures of other sizes, and each
/// render pass picks its size with a dynamic offset (which must be a
/// multiple of 256).
const VIEWPORT_STRIDE: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, Default)]
pub struct WebGpuOptions {
    /// Atlas page size and budget.
    pub builder: BuilderOptions,
}

/// A buffer that grows: a larger one replaces it when the data needs more.
struct Buffer {
    id: u32,
    size: usize,
    usage: u32,
}

impl Buffer {
    fn new(usage: u32) -> Buffer {
        Buffer { id: 0, size: 0, usage }
    }

    /// Write `data` at the start. True when the buffer is a new one.
    fn write(&mut self, data: &[u8], least: usize) -> bool {
        let need = data.len().max(least);
        let grown = need > self.size;
        if grown {
            js::destroy(self.id);
            self.size = need.next_power_of_two().max(4096);
            self.id = js::create_sized(js::KIND_BUFFER, &format!(r#"{{"size":{},"usage":{}}}"#, self.size, self.usage | js::BUFFER_COPY_DST), self.size);
        }
        js::write_buffer(self.id, 0, data);
        grown
    }
}

/// An atlas page or a pool texture of effect layers: the texture, its view,
/// and the bind groups that show it in the mask slot (group 1) and in the
/// color slot (group 2). The two groups have different layouts here (in
/// Vulkan one set fits both). A page has one group, for the slot of its
/// format, in both places.
pub struct Texture {
    pub(crate) texture: u32,
    pub(crate) view: u32,
    groups: [u32; 2],
}

impl Texture {
    fn free(&self) {
        js::destroy(self.groups[0]);
        if self.groups[1] != self.groups[0] {
            js::destroy(self.groups[1]);
        }
        js::destroy(self.view);
        js::destroy(self.texture);
    }
}

/// A buffer the GPU copies pixels into and the page maps to read them.
pub struct ReadBuffer {
    id: u32,
    size: usize,
    /// The bytes, once read from the mapped buffer.
    data: Vec<u8>,
}

/// Where a frame is drawn.
pub struct Attachment {
    /// The texture view; 0 is the canvas.
    pub(crate) view: u32,
    /// The texture; 0 is the canvas (it cannot be read back).
    pub(crate) texture: u32,
    pub(crate) format: &'static str,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// The page's canvas as the target of a window's frames.
pub struct CanvasTarget {
    format: &'static str,
    width: u32,
    height: u32,
    transparent: bool,
}

impl CanvasTarget {
    pub(crate) fn new(format: &'static str) -> CanvasTarget {
        CanvasTarget { format, width: 0, height: 0, transparent: false }
    }

    /// A browser shows frames in step with the display; there is no choice.
    pub fn set_present_mode(&mut self, _mode: PresentMode) {}

    /// A transparent window: the page behind the canvas shows through
    /// where the frame is not opaque (the canvas's `alphaMode` is
    /// "premultiplied"; else "opaque").
    pub fn set_transparent(&mut self, on: bool) {
        if self.transparent != on {
            self.transparent = on;
            js::canvas_transparent(on);
        }
    }

    /// True once after a frame that could not be shown. A canvas always
    /// takes the frame.
    pub fn skipped(&self) -> bool {
        false
    }

    /// The size of the canvas in device pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// The WebGPU calls of [`WebGpuRenderer`] (see [`rf_render::gpu::Device`]).
pub struct WebGpuDevice {
    vertex: u32,
    /// The fragment shader variants: plain, then with transforms and with
    /// effects once a frame needs them.
    fragments: [u32; 4],
    /// Group 0 (clips, viewport), 1 (mask page), 2 (color page and sampler).
    layouts: [u32; 3],
    pipeline_layout: u32,
    sampler: u32,
    /// One pipeline per target format and kind of batch.
    pipelines: Vec<(&'static str, PipelineKind, u32)>,
    instances: Buffer,
    clips: Buffer,
    /// The size of each render pass's target, `VIEWPORT_STRIDE` apart.
    viewport: Buffer,
    /// Scratch list: what goes into `viewport`.
    viewports: Vec<u8>,
    /// For each step of the frame: the offset of its size in `viewport`.
    pass_offsets: Vec<u32>,
    /// The bind group of `clips` and `viewport`.
    frame_group: u32,
    /// Bound for batches that use no page of a format: R8 then BGRA8.
    dummies: [Texture; 2],
    /// The read buffers copied into by the frames of each slot that were
    /// not read yet; `true` once their mapping was asked for.
    reads: [Vec<(u32, bool)>; FRAMES_IN_FLIGHT],
    /// The 3D pipeline: made with the first frame that draws a scene.
    mesh3d: Option<Mesh3d>,
}

impl WebGpuDevice {
    /// A texture of an atlas page's format with its view and bind group.
    fn page_texture(&self, format: PageFormat, size: u32, usage: u32) -> Texture {
        let (name, texel) = match format {
            PageFormat::A8 => ("r8unorm", 1),
            PageFormat::Bgra8 => ("bgra8unorm", 4),
        };
        let json = format!(r#"{{"size":[{size},{size}],"format":"{name}","usage":{usage}}}"#);
        let texture = js::create_sized(js::KIND_TEXTURE, &json, size as usize * size as usize * texel);
        let view = js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{texture}}}}}"#));
        let group = match format {
            PageFormat::A8 => self.mask_group(view),
            PageFormat::Bgra8 => self.color_group(view),
        };
        Texture { texture, view, groups: [group; 2] }
    }

    /// The bind group that shows a texture in the mask slot (group 1).
    fn mask_group(&self, view: u32) -> u32 {
        js::create(js::KIND_BIND_GROUP, &format!(r#"{{"layout":{{"$":{}}},"entries":[{{"binding":0,"resource":{{"$":{view}}}}}]}}"#, self.layouts[1]))
    }

    /// The bind group that shows a color texture (an atlas page or a render
    /// target) with the linear sampler.
    pub(crate) fn color_group(&self, view: u32) -> u32 {
        js::create(
            js::KIND_BIND_GROUP,
            &format!(
                r#"{{"layout":{{"$":{}}},"entries":[{{"binding":0,"resource":{{"$":{view}}}}},{{"binding":1,"resource":{{"$":{}}}}}]}}"#,
                self.layouts[2], self.sampler
            ),
        )
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn create_pipeline(&mut self, format: &'static str, kind: PipelineKind) -> u32 {
        // (the builder never makes LCD batches here: see `lcd`)
        let (variant, blend) = match kind {
            PipelineKind::Plain | PipelineKind::Lcd => (Variant::Plain, true),
            PipelineKind::Transforms => (Variant::Transforms, true),
            PipelineKind::Effects => (Variant::Effects, true),
            // the effect instance writes the final pixel
            PipelineKind::Replace => (Variant::Effects, false),
            // a step of an SVG filter graph writes its pixels too
            PipelineKind::Filter => (Variant::Filters, false),
        };
        let index = variant as usize;
        if self.fragments[index] == 0 {
            self.fragments[index] = js::create(js::KIND_SHADER, &format!(r#"{{"code":{}}}"#, json_string(&shaders::variant(shaders::UI_FRAGMENT, variant))));
        }
        let blend = if blend { format!(r#","blend":{BLEND}"#) } else { String::new() };
        let pipeline = js::create(
            js::KIND_RENDER_PIPELINE,
            &format!(
                r#"{{"layout":{{"$":{}}},"vertex":{{"module":{{"$":{}}},"entryPoint":"main","buffers":[{INSTANCE_LAYOUT}]}},"fragment":{{"module":{{"$":{}}},"entryPoint":"main","targets":[{{"format":"{format}"{blend}}}]}},"primitive":{{"topology":"triangle-strip"}}}}"#,
                self.pipeline_layout, self.vertex, self.fragments[index]
            ),
        );
        self.pipelines.push((format, kind, pipeline));
        pipeline
    }
}

impl Drop for WebGpuDevice {
    fn drop(&mut self) {
        self.mesh3d = None;
        for page in &self.dummies {
            page.free();
        }
        for id in [self.frame_group, self.instances.id, self.clips.id, self.viewport.id, self.sampler, self.pipeline_layout, self.vertex] {
            js::destroy(id);
        }
        for id in self.pipelines.iter().map(|p| p.2).chain(self.fragments).chain(self.layouts) {
            js::destroy(id);
        }
    }
}

// SAFETY: a page runs one thread; the objects are numbers in the loader's table.
unsafe impl rf_render::gpu::Device for WebGpuDevice {
    type Error = Error;
    type Options = WebGpuOptions;
    type Texture = Texture;
    type TargetTexture = TargetTexture;
    type Binding = u32;
    type Pipeline = u32;
    type Format = &'static str;
    type Attachment = Attachment;
    type ReadBuffer = ReadBuffer;
    type Window = CanvasTarget;
    type TargetPass = TargetPass;
    type Scope = ();

    /// A page cannot block on the GPU.
    const WAITS: bool = false;
    /// The browser keeps a freed object until the frames that use it are done.
    const KEEPS_ALIVE: bool = true;
    /// `copyTextureToBuffer` wants rows 256 bytes apart.
    const READ_ROW_ALIGN: usize = 256;

    /// A device on the GPU the page's loader took. A page with no WebGPU
    /// does not get this far (the loader stops with a message).
    fn new(_options: &WebGpuOptions) -> Result<WebGpuDevice, Error> {
        let entry = |binding: u32, stages: u32, what: &str| format!(r#"{{"binding":{binding},"visibility":{stages},{what}}}"#);
        let both = js::STAGE_VERTEX | js::STAGE_FRAGMENT;
        let texture = r#""texture":{"sampleType":"float"}"#;
        let layout = |entries: &[String]| js::create(js::KIND_BIND_GROUP_LAYOUT, &format!(r#"{{"entries":[{}]}}"#, entries.join(",")));
        let layouts = [
            layout(&[
                entry(0, both, r#""buffer":{"type":"read-only-storage"}"#),
                entry(1, js::STAGE_VERTEX, r#""buffer":{"type":"uniform","hasDynamicOffset":true}"#),
            ]),
            layout(&[entry(0, js::STAGE_FRAGMENT, texture)]),
            layout(&[entry(0, js::STAGE_FRAGMENT, texture), entry(1, js::STAGE_FRAGMENT, r#""sampler":{"type":"filtering"}"#)]),
        ];
        let refs: Vec<String> = layouts.iter().map(|l| format!(r#"{{"$":{l}}}"#)).collect();
        let pipeline_layout = js::create(js::KIND_PIPELINE_LAYOUT, &format!(r#"{{"bindGroupLayouts":[{}]}}"#, refs.join(",")));
        let sampler = js::create(js::KIND_SAMPLER, r#"{"magFilter":"linear","minFilter":"linear","mipmapFilter":"linear"}"#);
        let shader = |source: String| js::create(js::KIND_SHADER, &format!(r#"{{"code":{}}}"#, json_string(&source)));
        let empty = || Texture { texture: 0, view: 0, groups: [0; 2] };
        let mut device = WebGpuDevice {
            vertex: shader(shaders::variant(shaders::UI_VERTEX, Variant::Plain)),
            fragments: [shader(shaders::variant(shaders::UI_FRAGMENT, Variant::Plain)), 0, 0, 0],
            layouts,
            pipeline_layout,
            sampler,
            pipelines: Vec::new(),
            instances: Buffer::new(js::BUFFER_VERTEX),
            clips: Buffer::new(js::BUFFER_STORAGE),
            viewport: Buffer::new(js::BUFFER_UNIFORM),
            viewports: Vec::new(),
            pass_offsets: Vec::new(),
            frame_group: 0,
            dummies: [empty(), empty()],
            reads: Default::default(),
            mesh3d: None,
        };
        for format in [PageFormat::A8, PageFormat::Bgra8] {
            // never read, but a bound texture needs defined contents
            let dummy = device.page_texture(format, 1, js::TEXTURE_BINDING | js::TEXTURE_COPY_DST);
            js::write_texture(dummy.texture, 0, 0, 1, 1, &[0u8; 4][..format.bytes_per_pixel()], format.bytes_per_pixel());
            device.dummies[(format == PageFormat::Bgra8) as usize] = dummy;
        }
        Ok(device)
    }

    /// A page has one canvas, so there is no second window to share the
    /// device with: always an error.
    fn share(&self, _options: &WebGpuOptions) -> Result<WebGpuDevice, Error> {
        Err(Error("a page has one canvas: no second window".into()))
    }

    fn builder_options(options: &WebGpuOptions) -> BuilderOptions {
        options.builder
    }

    fn error(message: String) -> Error {
        Error(message)
    }

    /// Name of the GPU API in use. (A browser does not name the GPU itself
    /// to a page without asking the user.)
    fn name(&self) -> &str {
        "the browser's GPU"
    }

    /// No dual-source blending here: LCD text is drawn gray.
    fn lcd(&self) -> bool {
        false
    }

    fn texture_format(&self) -> &'static str {
        TARGET_FORMAT
    }

    fn attachment_format(attachment: &Attachment) -> &'static str {
        attachment.format
    }

    fn attachment_size(attachment: &Attachment) -> (u32, u32) {
        (attachment.width, attachment.height)
    }

    fn scope(&self) {}

    // ---- frames ----

    /// A page cannot wait: frames in flight are the browser's business.
    fn wait_slot(&mut self, _slot: usize) -> Result<(), Error> {
        Ok(())
    }

    /// The read buffers the slot's frames copied into are mapped.
    fn slot_done(&self, slot: usize) -> bool {
        self.reads[slot].iter().all(|&(id, asked)| asked && js::mapped(id))
    }

    fn wait_idle(&mut self) {}

    /// The loader starts a list of commands with the first pass or copy.
    fn begin_commands(&mut self, _slot: usize) -> Result<(), Error> {
        Ok(())
    }

    fn submit(&mut self, slot: usize) -> Result<(), Error> {
        js::submit();
        // the copies of target pixels are in the queue: map their buffers
        for (id, asked) in self.reads[slot].iter_mut().filter(|r| !r.1) {
            js::map_read(*id);
            *asked = true;
        }
        Ok(())
    }

    // ---- the canvas ----

    fn acquire(&mut self, window: &mut CanvasTarget, _slot: usize, size: (u32, u32), _scale: f32, _clear: u32) -> Result<Option<Attachment>, Error> {
        if (window.width, window.height) != size {
            window.format = js::canvas(size.0, size.1);
            (window.width, window.height) = size;
        }
        Ok(Some(Attachment { view: 0, texture: 0, format: window.format, width: size.0, height: size.1 }))
    }

    /// The browser shows the frame when this turn of the page's loop ends.
    fn present(&mut self, slot: usize, _window: &mut CanvasTarget, attachment: &Attachment, hook: &mut PresentHook) -> Result<(), Error> {
        hook.run_before(attachment.width, attachment.height);
        self.submit(slot)
    }

    fn offscreen(&mut self, _width: u32, _height: u32) -> Result<Attachment, Error> {
        Err(Error("a page cannot wait for the GPU: no offscreen frames".into()))
    }

    // ---- textures ----

    fn create_page(&mut self, format: PageFormat, size: u32) -> Result<Texture, Error> {
        Ok(self.page_texture(format, size, js::TEXTURE_BINDING | js::TEXTURE_COPY_DST))
    }

    /// A pool texture of effect layers, in the format of render targets,
    /// with a bind group for each slot.
    fn create_layer(&mut self, width: u32, height: u32) -> Result<Texture, Error> {
        let usage = js::TEXTURE_RENDER_ATTACHMENT | js::TEXTURE_BINDING | js::TEXTURE_COPY_SRC | js::TEXTURE_COPY_DST;
        let json = format!(r#"{{"size":[{width},{height}],"format":"{TARGET_FORMAT}","usage":{usage}}}"#);
        let texture = js::create_sized(js::KIND_TEXTURE, &json, width as usize * height as usize * 4);
        let view = js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{texture}}}}}"#));
        Ok(Texture { texture, view, groups: [self.mask_group(view), self.color_group(view)] })
    }

    fn destroy_texture(&mut self, texture: Texture) {
        texture.free();
    }

    /// Straight from the CPU pages: no staging buffer.
    fn upload(&mut self, _slot: usize, atlas: &Atlas, uploads: &[PageUpload], pages: &mut [Texture], _total: usize, _reset: bool) -> Result<(), Error> {
        for upload in uploads {
            let (index, [x0, y0, x1, y1]) = (upload.page, upload.rect);
            let page = &atlas.pages()[index];
            let bytes_per_pixel = page.format().bytes_per_pixel();
            let (pixels, row) = (page.pixels(), page.size() as usize * bytes_per_pixel);
            let start = y0 as usize * row + x0 as usize * bytes_per_pixel;
            let last = (y1 - y0 - 1) as usize * row + (x1 - x0) as usize * bytes_per_pixel;
            js::write_texture(pages[index].texture, x0, y0, upload.width(), upload.height(), &pixels[start..start + last], row);
        }
        Ok(())
    }

    fn create_target(&mut self, width: u32, height: u32) -> Result<TargetTexture, Error> {
        Ok(TargetTexture::new(self, width, height))
    }

    fn destroy_target(&mut self, texture: TargetTexture) {
        texture.free();
    }

    fn target_attachment(&self, texture: &TargetTexture, width: u32, height: u32) -> Attachment {
        Attachment { view: texture.view, texture: texture.texture, format: TARGET_FORMAT, width, height }
    }

    fn draws_into(texture: &TargetTexture, attachment: &Attachment) -> bool {
        texture.view == attachment.view
    }

    fn binding(texture: &Texture, index: usize) -> u32 {
        texture.groups[index]
    }

    fn target_binding(texture: &TargetTexture) -> u32 {
        texture.group
    }

    fn empty_binding(&self, index: usize) -> u32 {
        self.dummies[index].groups[index]
    }

    // ---- render targets ----

    /// The 3D pipeline is made with the first frame that draws a scene.
    fn prepare_scenes(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) -> Result<(), Error> {
        let mut scenes = scenes.peekable();
        if scenes.peek().is_none() {
            return Ok(());
        }
        self.mesh3d.get_or_insert_with(Mesh3d::new).prepare(&mut scenes);
        Ok(())
    }

    fn fill_target(&mut self, _slot: usize, texture: &TargetTexture, width: u32, height: u32, _ready: bool, fill: &mut TargetFill<TargetPass>) -> Result<(), Error> {
        match fill {
            TargetFill::Scene(scene) => self.mesh3d.as_mut().ok_or_else(|| Error("prepare_scenes was not called for this frame".into()))?.draw(scene, texture.view, width, height),
            TargetFill::Custom(renderer) => renderer(&TargetPass { texture: texture.texture, view: texture.view, width, height }),
            TargetFill::None => {}
        }
        Ok(())
    }

    /// A target has one mip level here: it is filtered from its full size.
    fn make_mipmaps(&mut self, _slot: usize, _texture: &TargetTexture, _width: u32, _height: u32) -> Result<(), Error> {
        Ok(())
    }

    // ---- reading pixels back ----

    fn create_read_buffer(&mut self, bytes: usize) -> Result<ReadBuffer, Error> {
        let json = format!(r#"{{"size":{bytes},"usage":{}}}"#, js::BUFFER_MAP_READ | js::BUFFER_COPY_DST);
        Ok(ReadBuffer { id: js::create_sized(js::KIND_BUFFER, &json, bytes), size: bytes, data: Vec::new() })
    }

    fn read_buffer_size(buffer: &ReadBuffer) -> usize {
        buffer.size
    }

    fn destroy_read_buffer(&mut self, buffer: ReadBuffer) {
        js::destroy(buffer.id);
    }

    fn copy_to_buffer(&mut self, slot: usize, from: CopySource<Self>, rect: [u32; 4], buffer: &mut ReadBuffer, pitch: usize) {
        let texture = match from {
            CopySource::Frame(attachment) => attachment.texture,
            CopySource::Target(texture) => texture.texture,
            CopySource::Layer(texture) => texture.texture,
        };
        // the canvas cannot be read
        if texture != 0 {
            js::copy_to_buffer(texture, rect, buffer.id, pitch);
            self.reads[slot].push((buffer.id, false));
        }
    }

    fn read_buffer<'a>(&'a mut self, buffer: &'a mut ReadBuffer, len: usize) -> &'a [u8] {
        buffer.data.resize(len, 0);
        js::read_mapped(buffer.id, &mut buffer.data);
        for reads in &mut self.reads {
            reads.retain(|r| r.0 != buffer.id);
        }
        &buffer.data
    }

    // ---- passes ----

    fn pipeline(&mut self, format: &'static str, kind: PipelineKind) -> Result<u32, Error> {
        Ok(match self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            Some((_, _, p)) => *p,
            None => self.create_pipeline(format, kind),
        })
    }

    fn write_frame(&mut self, _slot: usize, instances: &[u8], clips: &[u8], steps: &[Step]) -> Result<(), Error> {
        // (a frame with nothing to draw still binds a buffer)
        self.instances.write(instances, size_of::<Instance>());
        // (a storage buffer must hold one entry at least)
        let new_clips = self.clips.write(clips, size_of::<Clip>());
        // the size of the target of each render pass, in the order of the steps
        self.viewports.clear();
        self.pass_offsets.clear();
        for step in steps {
            self.pass_offsets.push(self.viewports.len() as u32);
            if let Step::Draw { size, .. } = step {
                let at = self.viewports.len();
                self.viewports.resize(at + VIEWPORT_STRIDE, 0);
                self.viewports[at..at + 8].copy_from_slice(as_bytes(&[size[0] as f32, size[1] as f32]));
            }
        }
        let new_viewport = self.viewport.write(&self.viewports, VIEWPORT_STRIDE);
        if new_clips || new_viewport || self.frame_group == 0 {
            js::destroy(self.frame_group);
            self.frame_group = js::create(
                js::KIND_BIND_GROUP,
                &format!(
                    r#"{{"layout":{{"$":{}}},"entries":[{{"binding":0,"resource":{{"buffer":{{"$":{}}}}}}},{{"binding":1,"resource":{{"buffer":{{"$":{}}},"size":8}}}}]}}"#,
                    self.layouts[0], self.clips.id, self.viewport.id
                ),
            );
        }
        Ok(())
    }

    fn begin_pass(&mut self, _slot: usize, step: usize, to: PassTarget<Self>, clear: Option<[f32; 4]>, _size: [u32; 2]) -> Result<bool, Error> {
        let view = match to {
            PassTarget::Frame(target) => target.view,
            PassTarget::Pool(texture) => texture.view,
        };
        js::begin(view, clear);
        js::set_bind_group(0, self.frame_group, self.pass_offsets[step]);
        js::set_vertex_buffer(0, self.instances.id);
        Ok(true)
    }

    fn set_pipeline(&mut self, _slot: usize, pipeline: u32) {
        js::set_pipeline(pipeline);
    }

    /// Group 1: the mask page, group 2: the color page.
    fn bind(&mut self, _slot: usize, index: usize, group: u32) {
        js::set_bind_group(index as u32 + 1, group, js::NO_OFFSET);
    }

    fn draw(&mut self, _slot: usize, first: u32, count: u32) {
        js::draw(4, count, first);
    }

    fn end_pass(&mut self, _slot: usize) {
        js::end();
    }

    fn copy(&mut self, _slot: usize, from: &Texture, to: &mut Texture, rect: [u32; 4], at: [u32; 2]) {
        js::copy(from.texture, to.texture, rect, at);
    }
}
