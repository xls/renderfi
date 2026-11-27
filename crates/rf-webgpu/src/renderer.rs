//! The renderer: frames of the GPU builder as WebGPU calls.

use crate::js::{self, json_string};
use crate::shaders::{self, Variant};
use crate::{layers, targets};
use rf_render::DisplayList;
use rf_render::gpu::{
    BuildStats, Builder, BuilderOptions, Clip, FrameStats, Instance, PageFormat, PageRef, PageUpload, PipelineKind, PresentMode, Step, as_bytes, clear_color, draws,
    pipelines_needed, plan_uploads,
};
use rf_text::FontCollection;
use rf_util::time::Instant;

/// Format of render targets: the bytes are B G R A like `Surface` pixels.
pub(crate) const TARGET_FORMAT: &str = "bgra8unorm";

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 112, "the layouts in shaders/wgsl/ui.vert.wgsl");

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

/// The texture of one atlas page, and the bind group that shows it.
struct PageTexture {
    texture: u32,
    view: u32,
    group: u32,
    format: PageFormat,
}

impl PageTexture {
    fn free(&self) {
        js::destroy(self.group);
        js::destroy(self.view);
        js::destroy(self.texture);
    }
}

/// Where a frame is drawn.
pub(crate) struct Attachment {
    /// The texture view; 0 is the canvas.
    pub view: u32,
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
}

/// The page's canvas as the target of a window's frames.
pub struct CanvasTarget {
    format: &'static str,
    width: u32,
    height: u32,
    transparent: bool,
}

impl CanvasTarget {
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

pub struct WebGpuRenderer {
    pub(crate) builder: Builder,
    vertex: u32,
    /// The fragment shader variants: plain, then with transforms and with
    /// effects once a frame needs them.
    fragments: [u32; 3],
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
    /// The bind group of `clips` and `viewport`.
    frame_group: u32,
    /// Scratch list: the changed atlas regions.
    uploads: Vec<PageUpload>,
    /// By atlas page index.
    pages: Vec<PageTexture>,
    /// Bound for batches that use no page of a format: R8 then BGRA8.
    dummies: [PageTexture; 2],
    pub(crate) targets: targets::Targets,
    /// The pool textures of effect layers.
    pub(crate) layers: layers::Layers,
    stats: FrameStats,
}

impl WebGpuRenderer {
    /// A renderer on the GPU device the page's loader took. A page with no
    /// WebGPU does not get this far (the loader stops with a message).
    pub fn new(options: &WebGpuOptions) -> Result<WebGpuRenderer, Error> {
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
        let mut renderer = WebGpuRenderer {
            builder: Builder::new(options.builder),
            vertex: shader(shaders::variant(shaders::UI_VERTEX, Variant::Plain)),
            fragments: [shader(shaders::variant(shaders::UI_FRAGMENT, Variant::Plain)), 0, 0],
            layouts,
            pipeline_layout,
            sampler,
            pipelines: Vec::new(),
            instances: Buffer::new(js::BUFFER_VERTEX),
            clips: Buffer::new(js::BUFFER_STORAGE),
            viewport: Buffer::new(js::BUFFER_UNIFORM),
            viewports: Vec::new(),
            frame_group: 0,
            uploads: Vec::new(),
            pages: Vec::new(),
            dummies: [PageTexture { texture: 0, view: 0, group: 0, format: PageFormat::A8 }, PageTexture { texture: 0, view: 0, group: 0, format: PageFormat::Bgra8 }],
            targets: targets::Targets::default(),
            layers: layers::Layers::default(),
            stats: FrameStats::default(),
        };
        for format in [PageFormat::A8, PageFormat::Bgra8] {
            // never read, but a bound texture needs defined contents
            let dummy = renderer.page_texture(format, 1, js::TEXTURE_BINDING | js::TEXTURE_COPY_DST);
            js::write_texture(dummy.texture, 0, 0, 1, 1, &[0u8; 4][..format.bytes_per_pixel()], format.bytes_per_pixel());
            renderer.dummies[(format == PageFormat::Bgra8) as usize] = dummy;
        }
        Ok(renderer)
    }

    /// A page has one canvas, so there is no second window to share the
    /// device with: always an error.
    pub fn share_device(&self, _options: &WebGpuOptions) -> Result<WebGpuRenderer, Error> {
        Err(Error("a page has one canvas: no second window".into()))
    }

    /// GPU times are not measured on the web: nothing to set.
    pub fn set_tool_timing(&mut self, _on: bool) {}

    /// Name of the GPU API in use. (A browser does not name the GPU itself
    /// to a page without asking the user.)
    pub fn device_name(&self) -> &str {
        "the browser's GPU"
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    pub fn build_stats(&self) -> BuildStats {
        self.stats.build
    }

    /// Drop sprites made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.builder.clear_fonts();
    }

    /// The canvas of the page as a window target.
    pub fn create_canvas_target(&mut self) -> Result<CanvasTarget, Error> {
        Ok(CanvasTarget { format: js::canvas(0, 0), width: 0, height: 0, transparent: false })
    }

    /// Draw `list` into the canvas and show it: `width x height` device
    /// pixels (the canvas gets that size), `scale` device pixels per
    /// logical pixel, `clear` straight alpha 0xAARRGGBB. The browser shows
    /// the frame when this turn of the page's loop ends.
    #[allow(clippy::too_many_arguments)]
    pub fn present(&mut self, target: &mut CanvasTarget, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> Result<(), Error> {
        if (target.width, target.height) != (width, height) {
            target.format = js::canvas(width, height);
            (target.width, target.height) = (width, height);
        }
        let attachment = Attachment { view: 0, format: target.format, width, height };
        self.record(&attachment, list, fonts, scale, clear)
    }

    /// The transparent color texture: shown for a target without content.
    pub(crate) fn dummy_color_group(&self) -> u32 {
        self.dummies[1].group
    }

    /// A texture of an atlas page's format with its view and bind group.
    fn page_texture(&self, format: PageFormat, size: u32, usage: u32) -> PageTexture {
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
        PageTexture { texture, view, group, format }
    }

    /// The bind group that shows a texture in the mask slot (group 1).
    pub(crate) fn mask_group(&self, view: u32) -> u32 {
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

    /// Build the frame and draw all of it: the atlas uploads, the fills of
    /// dirty render targets, then the steps of the frame: render passes
    /// into pool textures and copies between them (effect layers, see
    /// rf-render/src/gpu/layers.rs), and the pass into `target`. Without
    /// effect layers there is one step: all batches into `target`.
    pub(crate) fn record(&mut self, target: &Attachment, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        rf_trace::zone!("webgpu.record");
        self.builder.set_lcd(false);
        self.builder.set_clear(clear);
        self.builder.build(list, fonts, target.width, target.height, scale);
        let build = self.builder.stats();
        // The pipelines the steps need, by kind: [0] for the passes into
        // `target`, [1] for the ones into pool textures. Kinds other than
        // the plain one are only made when a frame first needs them.
        let needed = pipelines_needed(&self.builder.frame());
        let mut pipelines = [[0u32; PipelineKind::COUNT]; 2];
        for kind in PipelineKind::ALL {
            for (i, format) in [target.format, TARGET_FORMAT].into_iter().enumerate() {
                if needed[i][kind as usize] {
                    pipelines[i][kind as usize] = self.pipeline(format, kind);
                }
            }
        }
        if self.builder.frame().steps.len() > 1 || !self.layers.textures.is_empty() {
            self.prepare_layers();
        }
        let t0 = Instant::now();
        let shows_targets = !self.builder.targets().is_empty();
        if shows_targets {
            self.prepare_targets()?;
        }
        let atlas_bytes = self.upload_atlas();
        let target_fills = if shows_targets { self.fill_targets(target.view)? } else { 0 };

        // The frame borrows the builder; it was built above, so this is only a view.
        let frame = self.builder.frame();
        // (a frame with nothing to draw still binds a buffer)
        self.instances.write(as_bytes(frame.instances), size_of::<Instance>());
        // (a storage buffer must hold one entry at least)
        let new_clips = self.clips.write(as_bytes(frame.clips), size_of::<Clip>());
        // the size of the target of each render pass, in the order of the steps
        self.viewports.clear();
        for step in frame.steps {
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
        let page = |page: PageRef, dummy: usize| match page {
            PageRef::None => self.dummies[dummy].group,
            PageRef::Target(index) => self.targets.frame_groups[index],
            PageRef::Page(index) => self.pages[index].group,
            PageRef::Layer(slot) => self.layers.group(slot, dummy).unwrap_or(self.dummies[dummy].group),
        };
        let mut passes = 0;
        for step in frame.steps {
            let (to, first, count, clear_to) = match *step {
                Step::Copy { from, to, rect, at } => {
                    if let (Some(from), Some(to)) = (self.layers.textures.get(from as usize), self.layers.textures.get(to as usize)) {
                        js::copy(from.texture, to.texture, rect, at);
                    }
                    continue;
                }
                Step::Draw { target, first, count, clear, .. } => (target, first, count, clear),
            };
            let viewport = (passes * VIEWPORT_STRIDE) as u32;
            passes += 1;
            // where the pass draws, and its pipelines
            let (view, pipelines) = match to {
                None => (target.view, &pipelines[0]),
                Some(slot) => match self.layers.textures.get(slot as usize) {
                    Some(texture) => (texture.view, &pipelines[1]),
                    None => continue,
                },
            };
            js::begin(view, clear_color(clear_to, clear));
            js::set_bind_group(0, self.frame_group, viewport);
            js::set_vertex_buffer(0, self.instances.id);
            let mut bound = [0u32; 2];
            for draw in draws(&frame.batches[first as usize..(first + count) as usize]) {
                if draw.bind_pipeline {
                    js::set_pipeline(pipelines[draw.pipeline as usize]);
                }
                // group 1: the mask page, group 2: the color page
                for (index, group) in [page(draw.mask, 0), page(draw.color, 1)].into_iter().enumerate() {
                    if bound[index] != group {
                        js::set_bind_group(index as u32 + 1, group, js::NO_OFFSET);
                        bound[index] = group;
                    }
                }
                js::draw(4, draw.count, draw.first);
            }
            js::end();
        }
        js::submit();
        self.stats = FrameStats::recorded(build, &frame, atlas_bytes, target_fills, t0);
        Ok(())
    }

    /// Copy the changed atlas regions into the page textures, straight from
    /// the CPU pages. Returns the number of bytes uploaded.
    fn upload_atlas(&mut self) -> usize {
        // No staging buffer: the size of the plan is the number of texel bytes.
        let total = plan_uploads(self.builder.atlas(), 1, 1, &mut self.uploads);
        if total == 0 {
            return 0;
        }
        for i in 0..self.uploads.len() {
            let upload = self.uploads[i];
            let (index, [x0, y0, x1, y1]) = (upload.page, upload.rect);
            let page = &self.builder.atlas().pages()[index];
            let (format, size) = (page.format(), page.size());
            if self.pages.get(index).is_none_or(|t| t.format != format) {
                let texture = self.page_texture(format, size, js::TEXTURE_BINDING | js::TEXTURE_COPY_DST);
                match self.pages.get_mut(index) {
                    // the page changed its format after an atlas reset
                    Some(old) => std::mem::replace(old, texture).free(),
                    None => self.pages.push(texture),
                }
            }
            let page = &self.builder.atlas().pages()[index];
            let bytes_per_pixel = format.bytes_per_pixel();
            let (pixels, row) = (page.pixels(), size as usize * bytes_per_pixel);
            let start = y0 as usize * row + x0 as usize * bytes_per_pixel;
            let last = (y1 - y0 - 1) as usize * row + (x1 - x0) as usize * bytes_per_pixel;
            js::write_texture(self.pages[index].texture, x0, y0, upload.width(), upload.height(), &pixels[start..start + last], row);
        }
        self.builder.uploads_done();
        total
    }

    /// The pipeline that draws batches of `kind` into a target of `format`.
    fn pipeline(&mut self, format: &'static str, kind: PipelineKind) -> u32 {
        if let Some((_, _, p)) = self.pipelines.iter().find(|(f, k, _)| (*f, *k) == (format, kind)) {
            return *p;
        }
        // (the builder never makes LCD batches here: see `record`)
        let (variant, blend) = match kind {
            PipelineKind::Plain | PipelineKind::Lcd => (Variant::Plain, true),
            PipelineKind::Transforms => (Variant::Transforms, true),
            PipelineKind::Effects => (Variant::Effects, true),
            // the effect instance writes the final pixel
            PipelineKind::Replace => (Variant::Effects, false),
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

impl Drop for WebGpuRenderer {
    fn drop(&mut self) {
        for page in self.pages.iter().chain(&self.dummies) {
            page.free();
        }
        self.layers.free();
        for (_, target) in self.targets.table.map.drain() {
            if let Some(texture) = target.texture {
                texture.free();
            }
        }
        for id in [self.frame_group, self.instances.id, self.clips.id, self.viewport.id, self.sampler, self.pipeline_layout, self.vertex] {
            js::destroy(id);
        }
        for id in self.pipelines.iter().map(|p| p.2).chain(self.fragments).chain(self.layouts) {
            js::destroy(id);
        }
    }
}
