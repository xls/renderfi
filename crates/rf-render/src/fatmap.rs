//! fatmap backend: the display list on the CPU, multithreaded and deterministic.

use rf_util::mem;
use crate::damage::{DamageTracker, Hash128, Item, PixelRect, TextBounds, View};
use crate::effect::{self, BlendMode, FilterOp, Layer, Matrix3d};
use crate::effect_cpu::{self, Edge, Pixels};
use crate::glyph::TextRender;
use crate::styled::{BorderStyle, BoxFill, BoxShadow, Radii, ShadowCut, StyledBox};
use crate::{Cmd, DisplayList, Fill, FillRule, GlyphInstance, LineCap, LineJoin, Paint, PathVerb, Rect, Spread, StrokeStyle, Transform};
use fatmap_sys as fm;
use rf_text::{FontCollection, OutlineSink};
use std::collections::HashMap;

/// An owned ARGB32 (premultiplied) pixel buffer.
pub struct Surface {
    raw: *mut fm::fm_surface,
    /// A number no other surface of this process has.
    id: u64,
}

static SURFACES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many surfaces this process made so far: a bench counts the new
/// ones of a frame with it.
pub fn surfaces_created() -> u64 {
    SURFACES.load(std::sync::atomic::Ordering::Relaxed)
}

// The surface is plain memory owned by this value.
unsafe impl Send for Surface {}

impl Surface {
    /// The most pixels a surface has on one side.
    pub const MAX_SIDE: u32 = 32767;

    /// A new surface. Panics for a side of 0 or more than
    /// [`Surface::MAX_SIDE`]: check a size that comes from outside first.
    pub fn new(width: u32, height: u32) -> Surface {
        assert!(width > 0 && height > 0 && width <= Self::MAX_SIDE && height <= Self::MAX_SIDE, "surface size out of range");
        unsafe { fm::fm_init() };
        let raw = unsafe { fm::fm_surface_create(width as i32, height as i32, fm::FM_FORMAT_ARGB32) };
        assert!(!raw.is_null(), "out of memory");
        Surface { raw, id: Self::next_id() }
    }
    fn next_id() -> u64 {
        SURFACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }
    /// A number no other surface of this process has, also not a later
    /// one at the same address.
    pub fn id(&self) -> u64 {
        self.id
    }
    /// The bytes of the pixels.
    pub(crate) fn bytes(&self) -> usize {
        self.width() as usize * self.height() as usize * 4
    }
    /// Copy the box `r` of `from` (a surface of the same size) to the same place here.
    pub fn copy_rect(&mut self, from: &Surface, r: PixelRect) {
        assert!((self.width(), self.height()) == (from.width(), from.height()));
        let r = r.intersect(&PixelRect::new(0, 0, self.width() as i32, self.height() as i32));
        if r.is_empty() {
            return;
        }
        let (src, src_stride) = from.pixels();
        let (dst, dst_stride) = self.pixels_mut();
        let (x0, x1) = (r.x0 as usize, r.x1 as usize);
        for y in r.y0 as usize..r.y1 as usize {
            dst[y * dst_stride as usize..][x0..x1].copy_from_slice(&src[y * src_stride as usize..][x0..x1]);
        }
    }
    /// Blend `color` (straight 0xAARRGGBB) over the box `r`: marks what
    /// was drawn again (`RF_SHOW_DAMAGE`).
    pub(crate) fn tint(&mut self, r: PixelRect, color: u32) {
        let r = r.intersect(&PixelRect::new(0, 0, self.width() as i32, self.height() as i32));
        if r.is_empty() {
            return;
        }
        let a = color >> 24;
        let (pixels, stride) = self.pixels_mut();
        for y in r.y0 as usize..r.y1 as usize {
            for p in &mut pixels[y * stride as usize..][r.x0 as usize..r.x1 as usize] {
                let ch = |shift: u32| ((((color >> shift) & 0xFF) * a + ((*p >> shift) & 0xFF) * (255 - a) + 127) / 255) << shift;
                *p = (*p & 0xFF00_0000) | ch(16) | ch(8) | ch(0);
            }
        }
    }
    pub fn width(&self) -> u32 {
        unsafe { (*self.raw).width as u32 }
    }
    pub fn height(&self) -> u32 {
        unsafe { (*self.raw).height as u32 }
    }
    /// Straight alpha 0xAARRGGBB at (x, y).
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        unsafe { fm::fm_surface_get_pixel(self.raw, x as i32, y as i32) }
    }
    pub fn clear(&mut self, color: u32) {
        unsafe { fm::fm_surface_clear(self.raw, color) }
    }
    /// Rows of premultiplied 0xAARRGGBB pixels.
    pub fn rows(&self) -> impl Iterator<Item = &[u32]> {
        let s = unsafe { &*self.raw };
        (0..s.height as usize).map(move |y| unsafe {
            std::slice::from_raw_parts((s.data as *const u8).add(y * s.stride as usize) as *const u32, s.width as usize)
        })
    }
    /// All pixels (premultiplied 0xAARRGGBB) and the row stride in pixels.
    pub fn pixels(&self) -> (&[u32], u32) {
        let s = unsafe { &*self.raw };
        let stride = s.stride as usize / 4;
        let len = stride * (s.height as usize - 1) + s.width as usize;
        (unsafe { std::slice::from_raw_parts(s.data as *const u32, len) }, stride as u32)
    }

    /// FNV-1a over the pixels: a cheap fingerprint for golden tests.
    pub fn hash(&self) -> u64 {
        crate::hash_rows(self.rows())
    }
    /// All pixels, writable (premultiplied 0xAARRGGBB), and the row stride in
    /// pixels. GPU backends copy their read-back image into this.
    pub fn pixels_mut(&mut self) -> (&mut [u32], u32) {
        let s = unsafe { &*self.raw };
        let stride = s.stride as usize / 4;
        let len = stride * (s.height as usize - 1) + s.width as usize;
        (unsafe { std::slice::from_raw_parts_mut(s.data as *mut u32, len) }, stride as u32)
    }
    pub(crate) fn raw(&mut self) -> *mut fm::fm_surface {
        self.raw
    }
    pub(crate) fn raw_const(&self) -> *const fm::fm_surface {
        self.raw
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe { fm::fm_surface_destroy(self.raw) }
    }
}

pub(crate) struct Path2D(*mut fm::fm2d_path);
impl Path2D {
    pub(crate) fn new() -> Path2D {
        Path2D(unsafe { fm::fm2d_path_create() })
    }
    pub(crate) fn raw(&self) -> *mut fm::fm2d_path {
        self.0
    }
}
impl Drop for Path2D {
    fn drop(&mut self) {
        unsafe { fm::fm2d_path_destroy(self.0) }
    }
}
unsafe impl Send for Path2D {}

pub(crate) struct PathSink<'a>(pub(crate) &'a Path2D);
impl OutlineSink for PathSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        unsafe { fm::fm2d_path_move_to(self.0.0, x, y) }
    }
    fn line_to(&mut self, x: f32, y: f32) {
        unsafe { fm::fm2d_path_line_to(self.0.0, x, y) }
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        unsafe { fm::fm2d_path_quad_to(self.0.0, cx, cy, x, y) }
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        unsafe { fm::fm2d_path_bezier_to(self.0.0, c1x, c1y, c2x, c2y, x, y) }
    }
    fn close(&mut self) {
        unsafe { fm::fm2d_path_close(self.0.0) }
    }
}

/// Renders display lists with fatmap's 2D canvas engine.
///
/// # Frames and memory
///
/// The renderer keeps what a frame needs for the next one: the fatmap
/// canvas (its command list, the rasterizers and buffers of every worker
/// thread, the masks of round clips), the images of text lines, shadows,
/// paths and app images. A frame that shows what the last one showed
/// allocates nothing large. `RF_CPU_CACHE_MB=<n>` sets how many megabytes
/// of unused clip masks fatmap keeps (96 by default).
///
/// # Drawing only what changed
///
/// [`FatmapRenderer::render_changes`] compares the display list with the
/// one of the frame before ([`crate::damage`]) and draws only the boxes
/// that differ. The result is the same, bit for bit, as a full render.
///
/// fatmap cuts shapes at the clip before it computes their coverage, so a
/// shape drawn under a smaller clip can get pixels that differ in the last
/// bit. So a changed box is not drawn with a clip. It is drawn with
/// fatmap's scissor (`fm2d_set_scissor`): the commands that can touch the
/// box are drawn into the target with the same clips as in a full frame,
/// and fatmap writes only the pixels of the box. It skips the rows, the
/// strips and the parts of clip masks outside the box.
pub struct FatmapRenderer {
    executor: *mut fm::fm_executor,
    /// The canvas, kept for all frames. It has no target between frames.
    ctx: *mut fm::fm2d_ctx,
    /// Glyph masks and line images (see `crate::fatmap_text`).
    text: crate::fatmap_text::TextCache,
    /// Vector paths by `Path::id`, with the frame they were last used in.
    paths: HashMap<u64, (Path2D, u64)>,
    /// Shadow images, with the frame they were last used in.
    shadows: HashMap<ShadowKey, (Surface, u64)>,
    shadow_bytes: usize,
    /// App images by id.
    images: HashMap<u64, CachedImage>,
    frame: u64,
    stats: RenderStats,
    /// What the last frame of `render_changes` showed.
    tracker: DamageTracker,
    /// The surface (`Surface::id`) that frame is in.
    shown: Option<u64>,
    /// The records of the frames of `render` and `render_over` (their
    /// boxes say which clips a command needs).
    plain: DamageTracker,
    /// Leave out clips that change nothing (see [`Pass::begin`]). Tests
    /// turn it off to compare.
    pub(crate) skip_clips: bool,
    /// The boxes the last `render_changes` drew.
    damage: Vec<PixelRect>,
    /// `RF_SHOW_DAMAGE=1`: tint what is drawn again. The tinted boxes of
    /// the last frame are in `tinted`: the next frame draws them again.
    show_damage: bool,
    tinted: Vec<PixelRect>,
    // paths, images and paints of commands that are recorded but not drawn yet
    keep_paths: Vec<Path2D>,
    keep_images: Vec<Surface>,
    keep_paints: KeptPaints,
    /// This renderer's share of the memory counters, made once someone
    /// looks at memory (`rf_util::mem::watched`).
    mem: Option<Box<CpuMemory>>,
    /// What was behind the glass that asked for it (`Glass::stats`), since
    /// the last `take_glass_stats`.
    glass_stats: Vec<crate::GlassStats>,
}

unsafe impl Send for FatmapRenderer {}

static GLYPH_MASKS: mem::Counter = mem::Counter::new("text/glyph masks (cpu)");
static GLYPH_RUNS: mem::Counter = mem::Counter::new("text/glyph runs (cpu)");
static IMAGE_COPIES: mem::Counter = mem::Counter::new("images/cpu renderer copies");
static SHADOWS: mem::Counter = mem::Counter::new("cpu renderer/shadows");
static PATHS: mem::Counter = mem::Counter::new("cpu renderer/paths");

/// What one CPU renderer holds, as shares of the process's counters.
struct CpuMemory {
    masks: mem::Gauge,
    runs: mem::Gauge,
    images: mem::Gauge,
    shadows: mem::Gauge,
    paths: mem::Gauge,
}

/// The pixels of an app image as fatmap draws them.
struct CachedImage {
    version: u64,
    surface: Surface,
    /// Smaller copies (`crate::mip`), made when the image is first shown
    /// that small: the image halved once, twice, and so on.
    levels: Vec<Surface>,
    /// The image as a paint (fatmap's copy of the pixels), made when the
    /// image first fills a round clip. Null until then.
    pattern: *mut fm::fm2d_paint,
    /// The frame that drew it last.
    used: u64,
}

impl Drop for CachedImage {
    fn drop(&mut self) {
        self.drop_pattern();
    }
}

/// A surface with the given pixels (`width * height`, rows top to bottom).
fn surface_of(width: u32, height: u32, pixels: &[u32]) -> Surface {
    let mut surface = Surface::new(width.max(1), height.max(1));
    let (dst, stride) = surface.pixels_mut();
    for (y, row) in pixels.chunks(width.max(1) as usize).enumerate() {
        let o = y * stride as usize;
        dst[o..o + row.len()].copy_from_slice(row);
    }
    surface
}

impl CachedImage {
    fn drop_pattern(&mut self) {
        if !self.pattern.is_null() {
            // fatmap keeps it alive for commands that are recorded and not drawn yet
            unsafe { fm::fm2d_paint_release(self.pattern) };
            self.pattern = std::ptr::null_mut();
        }
    }

    /// The surface to draw when the image is shown `width x height` device
    /// pixels: the image, or the smaller copy that fits.
    fn shown_at(&mut self, image: &crate::Image, width: f32, height: f32) -> *const fm::fm_surface {
        let level = crate::mip::level_for(image.width, image.height, width, height) as usize;
        while self.levels.len() < level {
            let from = self.levels.last().unwrap_or(&self.surface);
            let (w, h) = (from.width(), from.height());
            let pixels: Vec<u32> = from.rows().flat_map(|row| row[..w as usize].iter().copied()).collect();
            let half = crate::mip::halve(w, h, &pixels);
            self.levels.push(surface_of(half.width, half.height, &half.pixels));
        }
        if level == 0 { self.surface.raw } else { self.levels[level - 1].raw }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderStats {
    pub commands: usize,
    pub glyphs: usize,
    /// Glyph masks kept for the next frames.
    pub cached_glyphs: usize,
    /// Round clips that needed a mask as large as the clip (the
    /// costly kind of clip on the CPU), in the last pass.
    pub round_clips: usize,
    pub micros: u128,
}

/// Shadow images may use this many bytes; the ones not used for the
/// longest time go first.
const SHADOW_BUDGET: usize = 64 << 20;

/// fatmap keeps the clip masks of a frame for the next one. This is the
/// most bytes of unused masks it keeps: 96 MB, or `RF_CPU_CACHE_MB=<n>`.
/// A mask is as large as its clip (8 MB for a clip over a whole 4K
/// window), so this holds the masks of any usual frame.
fn mask_cache_bytes() -> usize {
    let mb = rf_util::env::number::<usize>("RF_CPU_CACHE_MB").unwrap_or(96);
    mb.saturating_mul(1 << 20)
}

/// A changed box with at least this many pixels is drawn on all threads.
/// Below it, waking the threads costs more than they save.
const THREADED_PIXELS: u64 = 256 * 256;

/// What fatmap runs with: its version, the SIMD kernels it picked for this
/// CPU and the CPU cores it sees. `RF_PLATFORM_LOG=1` (or `RF_RENDER_LOG=1`)
/// prints it when the first CPU renderer is made.
pub fn cpu_info() -> String {
    unsafe {
        fm::fm_init();
        let text = |p: *const std::ffi::c_char| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned();
        format!(
            "fatmap {}, SIMD {} (best for this CPU: {}), {} CPU cores, threads {}",
            text(fm::fm_version_string()),
            text(fm::fm_simd_name(fm::fm_simd_current())),
            text(fm::fm_simd_name(fm::fm_simd_best())),
            fm::fm_cpu_count(),
            if fm::fm_threads_supported() != 0 { "on" } else { "off (built without)" }
        )
    }
}

impl FatmapRenderer {
    /// `threads`: 0 = one per CPU core, 1 = render on the calling thread.
    /// `RF_CPU_THREADS=<n>` overrides 0 (for comparing machines and
    /// finding thread pool costs).
    pub fn new(threads: u32) -> FatmapRenderer {
        let threads = match rf_util::env::number::<u32>("RF_CPU_THREADS") {
            Some(n) if threads == 0 => n,
            _ => threads,
        };
        unsafe { fm::fm_init() };
        let executor = if threads == 1 { std::ptr::null_mut() } else { unsafe { fm::fm_executor_create(threads as i32) } };
        static LOGGED: std::sync::Once = std::sync::Once::new();
        if rf_util::env::on("RF_PLATFORM_LOG") || rf_util::env::on("RF_RENDER_LOG") {
            LOGGED.call_once(|| eprintln!("rf-render: CPU renderer: {}, {} asked for (0 = all cores)", cpu_info(), threads));
        }
        FatmapRenderer {
            executor,
            ctx: std::ptr::null_mut(),
            text: Default::default(),
            paths: HashMap::new(),
            shadows: HashMap::new(),
            shadow_bytes: 0,
            images: HashMap::new(),
            frame: 0,
            stats: RenderStats::default(),
            tracker: DamageTracker::new(),
            shown: None,
            plain: DamageTracker::new(),
            skip_clips: true,
            damage: Vec::new(),
            show_damage: rf_util::env::on("RF_SHOW_DAMAGE"),
            tinted: Vec::new(),
            glass_stats: Vec::new(),
            keep_paths: Vec::new(),
            keep_images: Vec::new(),
            keep_paints: KeptPaints::new(),
            mem: None,
        }
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    /// What the frames drawn since the last call found behind their glass
    /// (each glass with `Glass::stats` whose backdrop was drawn whole), the
    /// newest numbers for each glass. See `crate::glass::stats`.
    pub fn take_glass_stats(&mut self) -> Vec<crate::GlassStats> {
        std::mem::take(&mut self.glass_stats)
    }

    /// Render `list` into `target`. `scale` = device pixels per logical pixel.
    pub fn render(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: u32) {
        let t0 = rf_util::time::Instant::now();
        rf_trace::zone!("cpu.render");
        self.begin_frame();
        // whatever `render_changes` drew into this surface is gone
        if self.shown == Some(target.id()) {
            self.shown = None;
        }
        self.plain_pass(list, fonts, target, scale, Some(clear));
        self.end_frame(t0);
    }

    /// Render `list` on top of what `target` shows (an overlay): nothing is
    /// cleared. Text is drawn gray, the target may not be opaque.
    pub fn render_over(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32) {
        let t0 = rf_util::time::Instant::now();
        rf_trace::zone!("cpu.render");
        self.begin_frame();
        if self.shown == Some(target.id()) {
            self.shown = None;
        }
        self.plain_pass(list, fonts, target, scale, None);
        self.end_frame(t0);
    }

    /// A full frame that is not compared with the one before.
    fn plain_pass(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: Option<u32>) {
        // a target that is drawn over is not opaque for text: no LCD
        let view = View { size: (target.width(), target.height()), scale, clear: clear.unwrap_or(0) };
        let mut tracker = std::mem::take(&mut self.plain);
        tracker.update(list, view, &mut TextSizes { text: &mut self.text, fonts, view });
        self.pass(list, fonts, target, scale, clear, None, tracker.items());
        self.plain = tracker;
    }

    /// Render `list` into `target`, which still shows the frame this
    /// renderer drew into it last: only the pixels that differ are drawn.
    /// `target` then holds the same pixels as after [`FatmapRenderer::render`].
    ///
    /// Returns the boxes that were drawn: what a window has to show again.
    /// They do not overlap. Empty: the frame is the same as the last one.
    /// The first frame, a target of another size, another scale or clear
    /// color, and a frame that changes most pixels are drawn in full (one
    /// box, the whole target).
    ///
    /// Call [`FatmapRenderer::forget_target`] when something else drew into
    /// `target` since the last frame.
    pub fn render_changes(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: u32) -> &[PixelRect] {
        let t0 = rf_util::time::Instant::now();
        rf_trace::zone!("cpu.render");
        self.begin_frame();
        let view = View { size: (target.width(), target.height()), scale, clear };
        if self.shown != Some(target.id()) {
            self.tracker.reset();
            self.shown = Some(target.id());
        }
        let mut tracker = std::mem::take(&mut self.tracker);
        tracker.update(list, view, &mut TextSizes { text: &mut self.text, fonts, view });
        let full = tracker.is_full();
        self.damage.clear();
        self.damage.extend_from_slice(tracker.rects());
        // the tint of the last frame goes away: draw those boxes again
        let tinted = std::mem::take(&mut self.tinted);
        if !full && !tinted.is_empty() {
            self.damage.extend(tinted);
            crate::damage::separate(&mut self.damage);
            tracker.grow_to_backdrops(&mut self.damage);
        }
        if full {
            self.pass(list, fonts, target, scale, Some(clear), None, tracker.items());
        } else {
            for i in 0..self.damage.len() {
                self.pass(list, fonts, target, scale, Some(clear), Some(self.damage[i]), tracker.items());
            }
        }
        if self.show_damage && !full {
            // only what changed in this frame, not the boxes that lost their tint
            self.tinted.extend_from_slice(tracker.rects());
            self.tinted.iter().for_each(|r| target.tint(*r, 0x60FF_00FF));
        }
        self.tracker = tracker;
        self.end_frame(t0);
        &self.damage
    }

    /// The boxes the last [`FatmapRenderer::render_changes`] drew.
    pub fn damage(&self) -> &[PixelRect] {
        &self.damage
    }

    /// The target of [`FatmapRenderer::render_changes`] does not show the
    /// last frame any more (something else drew into it): the next frame is
    /// drawn in full.
    pub fn forget_target(&mut self) {
        self.shown = None;
    }

    fn begin_frame(&mut self) {
        self.frame += 1;
        self.text.begin_frame();
    }

    fn end_frame(&mut self, t0: rf_util::time::Instant) {
        // forget paths not drawn for a while (their owners were dropped or hidden)
        let keep_after = self.frame.saturating_sub(120);
        if self.paths.len() > 256 {
            self.paths.retain(|_, (_, used)| *used >= keep_after);
        }
        // forget images not drawn for a while
        self.images.retain(|_, image| image.used >= keep_after);
        if self.shadows.len() > 64 {
            self.shadows.retain(|_, (_, used)| *used >= keep_after);
            self.shadow_bytes = self.shadows.values().map(|(s, _)| s.bytes()).sum();
        }
        // over the budget: the shadows not used for the longest time go
        while self.shadow_bytes > SHADOW_BUDGET {
            let Some((&key, _)) = self.shadows.iter().filter(|(_, (_, used))| *used < self.frame).min_by_key(|(_, (_, used))| *used) else { break };
            if let Some((s, _)) = self.shadows.remove(&key) {
                self.shadow_bytes -= s.bytes();
            }
        }
        rf_trace::counter!("glyphs", self.stats.glyphs);
        self.stats.cached_glyphs = self.text.len();
        self.stats.micros = t0.elapsed().as_micros();
        if mem::watched() {
            self.report_memory();
        }
    }

    /// Set this renderer's shares of the memory counters (once someone
    /// looks at memory: a few sums over its caches).
    fn report_memory(&mut self) {
        let m = self.mem.get_or_insert_with(|| {
            Box::new(CpuMemory {
                masks: mem::Gauge::new(&GLYPH_MASKS),
                runs: mem::Gauge::new(&GLYPH_RUNS),
                images: mem::Gauge::new(&IMAGE_COPIES),
                shadows: mem::Gauge::new(&SHADOWS),
                paths: mem::Gauge::new(&PATHS),
            })
        });
        let ((mask_bytes, masks), (run_bytes, runs)) = self.text.memory();
        m.masks.set(mask_bytes, masks);
        m.runs.set(run_bytes, runs);
        let images: usize = self.images.values().map(|i| i.surface.bytes() + i.levels.iter().map(Surface::bytes).sum::<usize>()).sum();
        m.images.set(images, self.images.len());
        m.shadows.set(self.shadow_bytes, self.shadows.len());
        // (a path's points live in fatmap: counted by entry)
        m.paths.set(mem::map_bytes(&self.paths), self.paths.len());
    }

    /// Draw `list` into `target`: all of it, or with `region` only what can
    /// touch that box. `items`: the tracker's records of `list` (the box of
    /// every drawing command). `clear`: the color to start from; `None`
    /// draws over the target.
    #[allow(clippy::too_many_arguments)]
    fn pass(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: Option<u32>, region: Option<PixelRect>, items: &[Item]) {
        // LCD text needs an opaque target
        let mut pass = Pass::new(target.raw(), fonts, scale, clear.is_some_and(|c| c >> 24 == 0xFF), region, items, self.skip_clips);
        unsafe {
            if self.ctx.is_null() {
                self.ctx = fm::fm2d_create(std::ptr::null_mut());
                assert!(!self.ctx.is_null(), "out of memory");
                fm::fm2d_set_cache_limit(self.ctx, mask_cache_bytes());
            }
            let ctx = self.ctx;
            pass.ctx = ctx;
            fm::fm2d_set_target(ctx, target.raw());
            fm::fm2d_reset(ctx);
            // a small box is done sooner on this thread alone
            let threaded = !self.executor.is_null() && region.is_none_or(|r| r.area() >= THREADED_PIXELS);
            fm::fm2d_set_executor(ctx, if threaded { self.executor } else { std::ptr::null_mut() });
            fm::fm2d_set_deferred(ctx, 1);
            // only the pixels of the box are written, the clear too
            match region {
                Some(r) => fm::fm2d_set_scissor(ctx, r.x0, r.y0, r.width(), r.height()),
                None => fm::fm2d_clear_scissor(ctx),
            }
            {
                rf_trace::zone!("cpu.record");
                if let Some(clear) = clear {
                    fm::fm2d_clear(ctx, clear);
                }
                fm::fm2d_set_transform(ctx, scale, 0.0, 0.0, scale, 0.0, 0.0);
                self.draw(&mut pass, &list.cmds, (0.0, 0.0));
            }
            {
                rf_trace::zone!("cpu.flush");
                fm::fm2d_flush(ctx);
            }
            // the canvas must not point at a surface that may go away
            fm::fm2d_reset(ctx);
            fm::fm2d_clear_scissor(ctx);
            fm::fm2d_set_target(ctx, std::ptr::null_mut());
            for p in self.keep_paints.drain(..) {
                fm::fm2d_paint_release(p);
            }
            self.keep_paths.clear();
            self.keep_images.clear();
        }
        debug_assert_eq!(pass.items.len(), pass.item, "the tracker and the renderer walk the list alike");
        self.stats.commands = pass.commands;
        self.stats.glyphs = pass.glyphs;
        self.stats.round_clips = pass.round_clips;
    }

    /// Draw `cmds` into a new transparent surface `width x height` (a layer,
    /// a mask, a picture to warp). `scale`: its pixels per logical pixel.
    /// `offset` moves the commands (logical pixels). Text is gray there.
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn draw_into(&mut self, parent: &mut Pass, cmds: &[Cmd], width: u32, height: u32, scale: f32, offset: (f32, f32)) -> Surface {
        let mut target = Surface::new(width, height);
        // no records of the tracker in there: every command is drawn, whole
        let mut pass = Pass::new(target.raw(), parent.fonts, scale, false, None, &[], false);
        pass.untracked = 1;
        unsafe {
            // a canvas of its own: the pass's canvas holds commands that are not drawn yet
            let ctx = fm::fm2d_create(target.raw());
            assert!(!ctx.is_null(), "out of memory");
            pass.ctx = ctx;
            if !self.executor.is_null() {
                fm::fm2d_set_executor(ctx, self.executor);
                fm::fm2d_set_deferred(ctx, 1);
            }
            fm::fm2d_clear(ctx, 0);
            fm::fm2d_set_transform(ctx, scale, 0.0, 0.0, scale, 0.0, 0.0);
            self.draw(&mut pass, cmds, offset);
            fm::fm2d_flush(ctx);
            fm::fm2d_destroy(ctx);
        }
        parent.commands += pass.commands;
        parent.glyphs += pass.glyphs;
        target
    }

    /// A layer: draw `content` into a picture of its own, filter and mask
    /// it, then draw it into the pass with the opacity and the blend mode.
    /// `d` moves the layer (logical pixels, zero inside a transform).
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn draw_layer(&mut self, pass: &mut Pass, layer: &Layer, content: &[Cmd], d: (f32, f32)) {
        if layer.opacity <= 0.0 {
            return;
        }
        let ops: &[FilterOp] = layer.filter.as_deref().unwrap_or(&[]);
        // Without a transform the picture is in device pixels. Inside one it
        // is in the transform's local pixels, as large as the transform
        // shows them (an animating one: as large as without it).
        let flat = pass.transforms.is_empty();
        let s = match pass.transforms.last() {
            None => pass.scale,
            Some(_) if pass.animating.iter().any(|a| *a) => pass.scale,
            Some(t) => t[0].hypot(t[1]).max(t[2].hypot(t[3])),
        };
        let b = &layer.bounds;
        let bounds = [(b.x + d.0) * s, (b.y + d.1) * s, (b.x + d.0 + b.width) * s, (b.y + d.1 + b.height) * s];
        let cut = if flat { pass.clips.last().copied() } else { None };
        let Some([x0, y0, x1, y1]) = effect_cpu::layer_rect_shown(bounds, ops, s, cut) else { return };
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let offset = (d.0 - x0 as f32 / s, d.1 - y0 as f32 / s);
        unsafe {
            let mut picture = self.draw_into(pass, content, w, h, s, offset);
            if !ops.is_empty() || layer.mask.is_some() {
                let mut pixels = pixels_of(&picture);
                if !ops.is_empty() {
                    // (a graph's coordinates start at the corner of the bounds)
                    let origin = [bounds[0] - x0 as f32, bounds[1] - y0 as f32];
                    pixels = effect_cpu::apply_filter_at(&pixels, ops, s, Edge::Transparent, origin, &mut |graph, index| {
                        let list = graph.image(index)?;
                        Some(pixels_of(&self.draw_into(pass, &list.cmds, w, h, s, (origin[0] / s, origin[1] / s))))
                    });
                }
                if let Some(mask) = &layer.mask {
                    let mask = self.draw_into(pass, &mask.cmds, w, h, s, offset);
                    effect_cpu::multiply_alpha(&mut pixels, &pixels_of(&mask));
                }
                picture = surface_of(w, h, &pixels.data);
            }
            let ctx = pass.ctx;
            fm::fm2d_save(ctx);
            fm::fm2d_set_global_alpha(ctx, layer.opacity.min(1.0));
            fm::fm2d_set_composite_op(ctx, blend_op(layer.blend));
            if flat {
                fm::fm2d_reset_transform(ctx);
                fm::fm2d_draw_image(ctx, picture.raw, x0 as f32, y0 as f32);
            } else {
                fm::fm2d_draw_image_scaled(ctx, picture.raw, x0 as f32 / s, y0 as f32 / s, w as f32 / s, h as f32 / s);
            }
            fm::fm2d_set_global_alpha(ctx, 1.0);
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_SRC_OVER);
            fm::fm2d_restore(ctx);
            self.keep_images.push(picture);
        }
    }

    /// `Cmd::Backdrop`: filter the pixels drawn so far under the rounded
    /// box `rect` (already moved) and put them back.
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn draw_backdrop(&mut self, pass: &mut Pass, rect: &Rect, radii: &Radii, ops: &[FilterOp]) {
        // the box in device pixels (its bounding box inside a transform),
        // and how long a logical pixel is there
        let (device, s) = match pass.transforms.last() {
            None => (Rect::new(rect.x * pass.scale, rect.y * pass.scale, rect.width * pass.scale, rect.height * pass.scale), pass.scale),
            Some(t) => (crate::map_rect(t, rect), t[0].hypot(t[1]).max(t[2].hypot(t[3]))),
        };
        let clip = *pass.clips.last().expect("the target is always there");
        let Some([x0, y0, x1, y1]) = effect_cpu::backdrop_rect([device.x, device.y, device.x + device.width, device.y + device.height], clip) else { return };
        unsafe {
            let ctx = pass.ctx;
            // the pixels are only there after a flush
            fm::fm2d_flush(ctx);
            let behind = read_region(pass.target, [x0, y0, x1, y1]);
            // (a graph's coordinates start at the corner of the box)
            let origin = [device.x - x0 as f32, device.y - y0 as f32];
            let (w, h) = (behind.width, behind.height);
            let filtered = effect_cpu::apply_filter_at(&behind, ops, s, Edge::Clamp, origin, &mut |graph, index| {
                let list = graph.image(index)?;
                Some(pixels_of(&self.draw_into(pass, &list.cmds, w, h, s, (origin[0] / s, origin[1] / s))))
            });
            let picture = surface_of(filtered.width, filtered.height, &filtered.data);
            fm::fm2d_save(ctx);
            match radii.as_uniform() {
                Some(radius) => {
                    fm::fm2d_begin_path(ctx);
                    if radius > 0.0 {
                        let r = clamp_radius(rect, radius);
                        fm::fm2d_round_rect(ctx, rect.x, rect.y, rect.width, rect.height, &r, 1);
                    } else {
                        fm::fm2d_rect(ctx, rect.x, rect.y, rect.width, rect.height);
                    }
                    fm::fm2d_clip(ctx, fm::FM_FILL_NONZERO);
                }
                // a radius per corner: the outline of a styled box
                None => {
                    let shape = Path2D::new();
                    path_radii(shape.0, rect, &radii.clamped(rect.width, rect.height));
                    fm::fm2d_clip_path(ctx, shape.0, fm::FM_FILL_NONZERO);
                    self.keep_paths.push(shape);
                }
            }
            fm::fm2d_reset_transform(ctx);
            // replace, do not draw over: the filtered pixels may be less opaque
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_COPY);
            fm::fm2d_draw_image(ctx, picture.raw, x0 as f32, y0 as f32);
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_SRC_OVER);
            fm::fm2d_restore(ctx);
            self.keep_images.push(picture);
        }
    }

    /// `Cmd::Glass`: the glass over the pixels drawn so far (see
    /// `crate::glass`). `off` moves it (logical pixels).
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn draw_glass(&mut self, pass: &mut Pass, glass: &crate::Glass, off: (f32, f32)) {
        let k = pass.scale;
        let shapes = glass.boxes(off, k);
        let numbers = glass.numbers(off, k, true);
        let Some(r) = shapes.iter().map(|s| [s[0], s[1], s[2], s[3]]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { return };
        // (a smooth union reaches a little out of the shapes, so does the
        // bloom of the rim, and the colour that spills onto the glass is
        // read further out)
        let room = numbers.merge * 0.25 + 1.0 + numbers.bloom[2] + numbers.reach;
        let r = Rect::new(r[0] - room, r[1] - room, r[2] - r[0] + 2.0 * room, r[3] - r[1] + 2.0 * room);
        // the pixels of the shapes to device pixels, and how long a
        // logical pixel is on screen
        let (to_device, s) = match pass.transforms.last() {
            None => (crate::IDENTITY, k),
            Some(t) => ([t[0] / k, t[1] / k, t[2] / k, t[3] / k, t[4], t[5]], t[0].hypot(t[1]).max(t[2].hypot(t[3]))),
        };
        let Some(inverse) = crate::invert(&to_device) else { return };
        let device = crate::map_rect(&to_device, &r);
        let clip = *pass.clips.last().expect("the target is always there");
        let Some([x0, y0, x1, y1]) = effect_cpu::backdrop_rect([device.x, device.y, device.x + device.width, device.y + device.height], clip) else { return };
        // a colour matrix at the end of the filter is applied by the glass
        let (ops, matrix) = match glass.filter.split_last() {
            Some((FilterOp::Color(m), rest)) => (rest, Some(*m)),
            _ => (&glass.filter[..], None),
        };
        unsafe {
            let ctx = pass.ctx;
            // the pixels are only there after a flush
            fm::fm2d_flush(ctx);
            let behind = read_region(pass.target, [x0, y0, x1, y1]);
            let filtered = effect_cpu::apply_filter(&behind, ops, s, Edge::Clamp);
            // what is behind the glass, in numbers: only when all of its box was read
            if let (true, Some(key), Some(b)) = (glass.stats, glass.cache, crate::glass::shapes_box(&shapes)) {
                let seen = crate::map_rect(&to_device, &Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]));
                let rect = [seen.x, seen.y, seen.x + seen.width, seen.y + seen.height];
                if rect[0] >= clip[0] && rect[1] >= clip[1] && rect[2] <= clip[2] && rect[3] <= clip[3] {
                    let read = |p: [f32; 2]| {
                        let [b, g, r, a] = effect_cpu::bilinear(&filtered, p[0] - 0.5 - x0 as f32, p[1] - 0.5 - y0 as f32, Edge::Clamp);
                        crate::glass::through([r / 255.0, g / 255.0, b / 255.0, a / 255.0], matrix.as_ref())
                    };
                    let [luminance, contrast] = crate::glass::stats(rect, read);
                    // the colour around the glass, half the reach out (in device pixels)
                    let spill = if numbers.spill[0] > 0.0 { crate::glass::spill_stats(rect, numbers.spill[1] * 0.5 * s / k, read) } else { [0.0; 4] };
                    self.glass_stats.retain(|s| s.key != key);
                    self.glass_stats.push(crate::GlassStats { key, luminance, contrast, spill });
                }
            }
            let out = crate::glass::render(&behind, &filtered, matrix.as_ref(), [x0, y0], &shapes, &numbers, &inverse);
            let picture = surface_of(out.width, out.height, &out.data);
            fm::fm2d_save(ctx);
            fm::fm2d_reset_transform(ctx);
            // replace, do not draw over: the pixels are the final ones
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_COPY);
            fm::fm2d_draw_image(ctx, picture.raw, x0 as f32, y0 as f32);
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_SRC_OVER);
            fm::fm2d_restore(ctx);
            self.keep_images.push(picture);
        }
    }

    /// Draw `cmds` through the 2D transform `t` (logical pixels inside it to
    /// device pixels). `matrix` is the 4 x 4 matrix `t` came from, not made
    /// flat: children that keep 3D multiply with it.
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn draw_transformed(&mut self, pass: &mut Pass, cmds: &[Cmd], t: &Transform, matrix: Matrix3d, animating: bool) {
        unsafe {
            pass.push_absolute(*t, matrix, animating);
            self.draw(pass, cmds, (0.0, 0.0));
            pass.pop(false);
        }
    }

    /// The commands inside a `PushTransform3d` whose matrix is `matrix`
    /// (logical pixels inside it to device pixels, not made flat). `cut`:
    /// the push's own cut. `above`: the lines of the cuts around it, in
    /// device pixels.
    ///
    /// # Safety
    /// As for `draw`.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_3d(&mut self, pass: &mut Pass, cmds: &[Cmd], matrix: &Matrix3d, backface_hidden: bool, animating: bool, cut: Option<&effect::Cut>, above: &Lines) {
        let h = effect::homography(matrix);
        if (backface_hidden && effect::faces_away(&h)) || effect::invert_homography(&h).is_none() {
            return;
        }
        let mut lines = *above;
        if let Some(cut) = cut {
            effect::device_cut(&h, cut, &mut lines.0, &mut lines.1);
        }
        if lines.1 == 0
            && let Some(t) = effect::homography_to_2d(&h)
        {
            // no perspective: the plain 2D way, sharp
            return unsafe { self.draw_transformed(pass, cmds, &t, *matrix, animating) };
        }
        unsafe { self.draw_plane(pass, cmds, matrix, animating, &lines) };
    }

    /// `draw_3d` for a plane with perspective or with a cut: runs of
    /// commands are drawn flat and warped. A child that keeps 3D
    /// (`flatten: false`, not inside a clip or a layer) is drawn by itself
    /// with the two matrices multiplied, also when it is in a nested list.
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn draw_plane(&mut self, pass: &mut Pass, cmds: &[Cmd], matrix: &Matrix3d, animating: bool, lines: &Lines) {
        let h = effect::homography(matrix);
        let (mut run, mut i, mut clips) = (0, 0, 0usize);
        while i < cmds.len() {
            match &cmds[i] {
                Cmd::PushTransform3d { matrix: child, flatten: false, backface_hidden, animating: child_animating, cut } if clips == 0 => {
                    let end = crate::matching_pop(cmds, i);
                    unsafe {
                        self.warp(pass, &cmds[run..i], &h, lines);
                        self.draw_3d(pass, &cmds[i + 1..end], &effect::mul3d(matrix, child), *backface_hidden, animating || *child_animating, cut.as_deref(), lines);
                    }
                    i = end + 1;
                    run = i.min(cmds.len());
                    continue;
                }
                Cmd::List { list, offset } if clips == 0 && keeps_3d(&list.cmds) => {
                    let inside = if *offset == (0.0, 0.0) { *matrix } else { effect::mul3d(matrix, &effect::translate3d(offset.0, offset.1, 0.0)) };
                    unsafe {
                        self.warp(pass, &cmds[run..i], &h, lines);
                        self.draw_plane(pass, &list.cmds, &inside, animating, lines);
                    }
                    run = i + 1;
                }
                // what is behind the box is in the target, not in a flat picture
                Cmd::Backdrop { rect, radii, filter, .. } if clips == 0 => {
                    unsafe {
                        self.warp(pass, &cmds[run..i], &h, lines);
                        self.warp_backdrop(pass, rect, radii, filter, &h);
                    }
                    run = i + 1;
                }
                // (a glass in a perspective: its filter under the box of
                // its shapes, without the glass itself)
                Cmd::Glass(glass) if clips == 0 => {
                    let radius = glass.shapes.first().map_or(0.0, |s| s.radii[0]);
                    unsafe {
                        self.warp(pass, &cmds[run..i], &h, lines);
                        if !glass.filter.is_empty() {
                            self.warp_backdrop(pass, &glass.bounds(), &Radii::uniform(radius), &glass.filter, &h);
                        }
                    }
                    run = i + 1;
                }
                Cmd::PushLayer(_) | Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. } => i = crate::matching_pop(cmds, i),
                Cmd::PushClip { .. } => clips += 1,
                Cmd::PopClip => clips = clips.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
        unsafe { self.warp(pass, &cmds[run.min(cmds.len())..], &h, lines) };
    }

    /// `Cmd::Backdrop` inside a perspective `h` (logical pixels to device
    /// pixels): the pixels under the box's bounding box are filtered and
    /// put back where the turned rounded box is. The box's coverage of a
    /// pixel is counted from 4 x 4 points in it.
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn warp_backdrop(&mut self, pass: &mut Pass, rect: &Rect, radii: &Radii, ops: &[FilterOp], h: &effect::Homography) {
        let Some(back) = effect::invert_homography(h) else { return };
        let clip = *pass.clips.last().expect("the target is always there");
        let (x0, y0, x1, y1) = (rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
        // the box on screen: anywhere when a corner is behind the eye
        let mut device = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
            match effect::map_point3d(h, x, y) {
                Some(p) => device = [device[0].min(p.0), device[1].min(p.1), device[2].max(p.0), device[3].max(p.1)],
                None => device = clip,
            }
            if device == clip {
                break;
            }
        }
        // how long a logical pixel is on screen at the middle of the box
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let (px, py, w) = effect::homography_point(h, cx, cy);
        let s = if w > 1e-6 {
            let (u, v) = (px / w, py / w);
            ((h[0] - u * h[2]).hypot(h[1] - v * h[2]) / w).max((h[3] - u * h[5]).hypot(h[4] - v * h[5]) / w)
        } else {
            pass.scale
        };
        let Some(region) = effect_cpu::backdrop_rect(device, clip) else { return };
        let radii = radii.clamped(rect.width, rect.height).0;
        // is the device point inside the turned rounded box?
        let inside = |dx: f32, dy: f32| {
            let (lx, ly, lw) = effect::homography_point(&back, dx, dy);
            if lw.abs() < 1e-12 {
                return false;
            }
            let (lx, ly) = (lx / lw, ly / lw);
            if effect::homography_point(h, lx, ly).2 <= 1e-6 || lx < x0 || lx > x1 || ly < y0 || ly > y1 {
                return false;
            }
            // relative to the middle of the nearest corner's circle or ellipse
            let [rx, ry] = radii[match (lx > cx, ly > cy) {
                (false, false) => 0,
                (true, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            }];
            let (qx, qy) = ((lx - cx).abs() - (x1 - x0) * 0.5 + rx, (ly - cy).abs() - (y1 - y0) * 0.5 + ry);
            if rx == ry {
                return qx <= 0.0 || qy <= 0.0 || qx * qx + qy * qy <= rx * rx;
            }
            qx <= 0.0 || qy <= 0.0 || (qx / rx) * (qx / rx) + (qy / ry) * (qy / ry) <= 1.0
        };
        unsafe {
            let ctx = pass.ctx;
            fm::fm2d_flush(ctx);
            let behind = read_region(pass.target, region);
            let filtered = effect_cpu::apply_filter(&behind, ops, s, Edge::Clamp);
            let mut out = Pixels::new(behind.width, behind.height);
            for y in 0..out.height {
                for x in 0..out.width {
                    let (dx, dy) = ((region[0] + x as i32) as f32, (region[1] + y as i32) as f32);
                    let hits = (0..16).filter(|i| inside(dx + (i % 4) as f32 * 0.25 + 0.125, dy + (i / 4) as f32 * 0.25 + 0.125)).count();
                    let k = hits as f32 / 16.0;
                    let (a, b) = (effect_cpu::unpack(behind.pixel(x, y)), effect_cpu::unpack(filtered.pixel(x, y)));
                    out.data[(y * out.width + x) as usize] = effect_cpu::pack([0, 1, 2, 3].map(|c| a[c] + (b[c] - a[c]) * k));
                }
            }
            let picture = surface_of(out.width, out.height, &out.data);
            fm::fm2d_save(ctx);
            fm::fm2d_reset_transform(ctx);
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_COPY);
            fm::fm2d_draw_image(ctx, picture.raw, region[0] as f32, region[1] as f32);
            fm::fm2d_set_composite_op(ctx, fm::FM_OP_SRC_OVER);
            fm::fm2d_restore(ctx);
            self.keep_images.push(picture);
        }
    }

    /// Draw `cmds` flat into a picture and draw that picture through the
    /// homography `h` (logical pixels of `cmds` to device pixels): each
    /// device pixel is mapped back to the picture and read with bilinear
    /// filtering. Nothing behind the eye is drawn, and nothing on the
    /// wrong side of a line of `lines` (device pixels: the middle of a
    /// pixel is in or out).
    ///
    /// # Safety
    /// As for `draw`.
    unsafe fn warp(&mut self, pass: &mut Pass, cmds: &[Cmd], h: &effect::Homography, lines: &Lines) {
        let (Some(b), Some(back)) = (crate::bounds_of(cmds), effect::invert_homography(h)) else { return };
        let clip = *pass.clips.last().expect("the target is always there");
        // where the picture's corners land
        let corners = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|(x, y)| effect::map_point3d(h, x, y));
        let mut device = clip;
        let mut s = pass.scale;
        if let [Some(p0), Some(p1), Some(p2), Some(p3)] = corners {
            let pts = [p0, p1, p2, p3];
            let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for p in pts {
                (lo, hi) = ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)));
            }
            device = [lo.0, lo.1, hi.0, hi.1];
            // as sharp as its longest edge on screen needs
            let len = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
            let across = len(p0, p1).max(len(p3, p2)) / (b[2] - b[0]).max(1e-6);
            let down = len(p0, p3).max(len(p1, p2)) / (b[3] - b[1]).max(1e-6);
            s = across.max(down).clamp(pass.scale / 16.0, pass.scale * 16.0);
        }
        let Some([x0, y0, x1, y1]) = effect_cpu::backdrop_rect(device, clip) else { return };
        // the flat picture, at most 4096 pixels long
        s = s.min(4096.0 / (b[2] - b[0]).max(b[3] - b[1]));
        let (px, py) = ((b[0] * s).floor(), (b[1] * s).floor());
        let (pw, ph) = ((((b[2] * s).ceil() - px) as u32).clamp(1, 4096), (((b[3] * s).ceil() - py) as u32).clamp(1, 4096));
        unsafe {
            let flat = self.draw_into(pass, cmds, pw, ph, s, (-px / s, -py / s));
            let flat = pixels_of(&flat);
            let mut out = Pixels::new((x1 - x0) as u32, (y1 - y0) as u32);
            for y in 0..out.height {
                for x in 0..out.width {
                    let (dx, dy) = ((x0 + x as i32) as f32 + 0.5, (y0 + y as i32) as f32 + 0.5);
                    if !lines.0[..lines.1].iter().all(|l| l[0] * dx + l[1] * dy + l[2] >= 0.0) {
                        continue; // cut away
                    }
                    let (lx, ly, lw) = effect::homography_point(&back, dx, dy);
                    if lw.abs() < 1e-12 {
                        continue;
                    }
                    let (lx, ly) = (lx / lw, ly / lw);
                    if effect::homography_point(h, lx, ly).2 <= 1e-6 {
                        continue; // behind the eye
                    }
                    let c = effect_cpu::bilinear(&flat, lx * s - px - 0.5, ly * s - py - 0.5, Edge::Transparent);
                    out.data[(y * out.width + x) as usize] = effect_cpu::pack(c);
                }
            }
            let picture = surface_of(out.width, out.height, &out.data);
            let ctx = pass.ctx;
            fm::fm2d_save(ctx);
            fm::fm2d_reset_transform(ctx);
            fm::fm2d_draw_image(ctx, picture.raw, x0 as f32, y0 as f32);
            fm::fm2d_restore(ctx);
            self.keep_images.push(picture);
        }
    }

    /// Draw `cmds` moved by `offset` (logical pixels). A nested list
    /// (`Cmd::List`) is drawn by a call of this function with its offset
    /// added: nothing is copied. The offset moves what is outside every
    /// transform; inside one, coordinates belong to the transform.
    ///
    /// # Safety
    /// `pass.ctx` must be a live fatmap canvas.
    unsafe fn draw(&mut self, pass: &mut Pass, cmds: &[Cmd], offset: (f32, f32)) {
        let (ctx, fonts, scale) = (pass.ctx, pass.fonts, pass.scale);
        pass.commands += cmds.len();
        unsafe {
            // commands before this index were drawn already (a layer's content)
            let mut skip_to = 0;
            for (i, cmd) in cmds.iter().enumerate() {
                if i < skip_to {
                    continue;
                }
                let (dx, dy) = if pass.transforms.is_empty() { offset } else { (0.0, 0.0) };
                let at = |r: &Rect| Rect::new(r.x + dx, r.y + dy, r.width, r.height);
                match cmd {
                    Cmd::List { list, offset: o } => {
                        pass.commands -= 1; // the list's commands count, not the reference to it
                        if pass.transforms.is_empty() || *o == (0.0, 0.0) {
                            self.draw(pass, &list.cmds, (dx + o.0, dy + o.1));
                        } else {
                            // inside a transform the offset is one more transform
                            pass.push_transform([1.0, 0.0, 0.0, 1.0, o.0, o.1], false);
                            self.draw(pass, &list.cmds, (0.0, 0.0));
                            pass.pop(false);
                        }
                    }
                    Cmd::Rect { rect, radius, fill } => {
                        // under an opaque border of the same shape (the next
                        // command): see `under_border`
                        let (shrunk, radius) = match cmds.get(i + 1) {
                            Some(Cmd::Border { rect: b, radius: br, width, color }) if b == rect && br == radius => under_border(&at(rect), *radius, *width, *color),
                            _ => (at(rect), *radius),
                        };
                        let (rect, radius) = (&shrunk, &radius);
                        let whole = *radius <= 0.0 && whole_pixels(rect, scale);
                        let Some(shape) = pass.begin_filling(whole.then_some(rect)) else { continue };
                        match *fill {
                            Fill::Solid(c) => fm::fm2d_set_fill_color(ctx, c),
                            Fill::VerticalGradient(a, b) => {
                                let p = fm::fm2d_paint_linear(0.0, rect.y, 0.0, rect.y + rect.height);
                                fm::fm2d_paint_add_stop(p, 0.0, a);
                                fm::fm2d_paint_add_stop(p, 1.0, b);
                                fm::fm2d_set_fill_paint(ctx, p);
                                self.keep_paints.push(p);
                            }
                        }
                        if let Some((clip, radius)) = shape {
                            fill_round(ctx, &clip, radius);
                        } else if *radius <= 0.0 {
                            fm::fm2d_fill_rect(ctx, rect.x, rect.y, rect.width, rect.height);
                        } else {
                            fill_round(ctx, rect, *radius);
                        }
                    }
                    Cmd::Border { rect, radius, width, color } => {
                        if !pass.begin() {
                            continue;
                        }
                        let rect = &at(rect);
                        let w = width.min(rect.width / 2.0).min(rect.height / 2.0);
                        let p = Path2D::new();
                        let ro = clamp_radius(rect, *radius);
                        fm::fm2d_path_round_rect(p.0, rect.x, rect.y, rect.width, rect.height, &ro, 1);
                        let inner = Rect::new(rect.x + w, rect.y + w, rect.width - 2.0 * w, rect.height - 2.0 * w);
                        if !inner.is_empty() {
                            let ri = (ro - w).max(0.0);
                            fm::fm2d_path_round_rect(p.0, inner.x, inner.y, inner.width, inner.height, &ri, 1);
                        }
                        fm::fm2d_set_fill_color(ctx, *color);
                        fm::fm2d_fill_path(ctx, p.0, fm::FM_FILL_EVENODD);
                        self.keep_paths.push(p);
                    }
                    Cmd::Glyphs { color, origin, glyphs, render } => {
                        pass.glyphs += glyphs.len();
                        let content = pass.content();
                        // text from masks is images on whole pixels; outlines are shapes
                        let moved = pass.transforms.last().map(|t| crate::glyph::moved(glyphs, *origin, t, scale));
                        if !pass.begin() {
                            continue;
                        }
                        let run = |glyphs, offset, lcd| crate::fatmap_text::RunArgs { fonts, color: *color, glyphs, render, scale, lcd, size: pass.size, offset };
                        match &moved {
                            // (the offset is added to the origin first: see `Cmd::Glyphs`)
                            None => self.text.draw(ctx, content, &run(glyphs, (origin.0 + dx, origin.1 + dy), pass.lcd)),
                            // Only moved: still on the pixel grid. LCD text stays
                            // LCD when no transform around it turns, scales or
                            // animates (the GPU builder has the same rule).
                            Some(Some(moved)) => {
                                let lcd = pass.lcd && pass.unmoved_grid == pass.transforms.len();
                                // (on the pixel grid: the baseline is snapped; in a transform
                                // that animates, the plain glyphs the GPU backends read)
                                let still = !pass.animating.iter().any(|a| *a);
                                let snapped = if still { TextRender { snap: true, ..*render } } else { TextRender::MOVING };
                                let args = crate::fatmap_text::RunArgs { render: &snapped, ..run(moved, (0.0, 0.0), lcd) };
                                self.text.draw(ctx, None, &args)
                            }
                            Some(None) => {
                                let t = pass.transforms.last().expect("checked");
                                let glyphs = crate::glyph::placed(glyphs, *origin);
                                self.keep_paths.push(self.text.draw_outlines(ctx, fonts, *color, &glyphs, t));
                                self.text.draw_color_transformed(ctx, fonts, *color, &glyphs, t, scale, &mut self.keep_images);
                            }
                        }
                    }
                    Cmd::Path { path, transform, fill, stroke } => {
                        if !pass.begin() {
                            continue;
                        }
                        let id = path.id();
                        let entry = self.paths.entry(id).or_insert_with(|| (build_path(&path.verbs), 0));
                        entry.1 = self.frame;
                        let t = match pass.transforms.last() {
                            None => {
                                let t = transform;
                                [t[0], t[1], t[2], t[3], t[4] + dx, t[5] + dy].map(|v| v * scale)
                            }
                            Some(outer) => crate::mul(outer, transform),
                        };
                        draw_path(ctx, &entry.0, &t, fill.as_ref(), stroke.as_ref(), &mut self.keep_paints);
                    }
                    Cmd::PushClip { rect, radius } => {
                        let rect = at(rect);
                        // without a transform the clip is this box of device pixels
                        let device = pass.transforms.is_empty().then(|| ClipBox { x0: rect.x * scale, y0: rect.y * scale, x1: (rect.x + rect.width) * scale, y1: (rect.y + rect.height) * scale, radius: clamp_radius(&rect, *radius) * scale });
                        pass.push_clip_box(&rect);
                        pass.states.push(State::Clip(rect, *radius, device));
                    }
                    // A layer, a backdrop and a 3D transform are one record of
                    // the tracker each. What is inside is drawn whole.
                    Cmd::PushLayer(layer) => {
                        let end = crate::matching_pop(cmds, i);
                        skip_to = end + 1;
                        if pass.begin() {
                            pass.untracked += 1;
                            self.draw_layer(pass, layer, &cmds[i + 1..end], (dx, dy));
                            pass.untracked -= 1;
                        }
                    }
                    Cmd::PopLayer => {}
                    Cmd::Backdrop { rect, radii, filter, .. } => {
                        if pass.begin() {
                            self.draw_backdrop(pass, &at(rect), radii, filter);
                        }
                    }
                    Cmd::Glass(glass) => {
                        if pass.begin() {
                            self.draw_glass(pass, glass, (dx, dy));
                        }
                    }
                    Cmd::PushTransform3d { matrix, flatten, backface_hidden, animating, cut } => {
                        let end = crate::matching_pop(cmds, i);
                        skip_to = end + 1;
                        if pass.begin() {
                            let outer = pass.matrix();
                            let outer = if *flatten { effect::flatten3d(&outer) } else { outer };
                            let matrix = effect::mul3d(&outer, &effect::mul3d(&effect::translate3d(dx, dy, 0.0), matrix));
                            pass.untracked += 1;
                            self.draw_3d(pass, &cmds[i + 1..end], &matrix, *backface_hidden, *animating, cut.as_deref(), &NO_LINES);
                            pass.untracked -= 1;
                        }
                    }
                    Cmd::PopClip => pass.pop(true),
                    Cmd::PushTransform { transform: t, animating } => pass.push_transform([t[0], t[1], t[2], t[3], t[4] + dx, t[5] + dy], *animating),
                    Cmd::PopTransform => pass.pop(false),
                    // a render target without CPU pixels: only a GPU can show it
                    Cmd::Image { image, .. } if image.pixels.is_empty() => pass.skip_item(),
                    // an image with a side that no surface can have is not drawn
                    Cmd::Image { image, .. } if image.width > Surface::MAX_SIDE || image.height > Surface::MAX_SIDE => pass.skip_item(),
                    Cmd::Image { rect, image, opacity, sampling, .. } => {
                        let rect = &at(rect);
                        // pixel for pixel on whole pixels: a copy, exact under a clip
                        let copied = whole_pixels(rect, scale) && scale * (rect.width / image.width as f32) == 1.0 && scale * (rect.height / image.height as f32) == 1.0;
                        let Some(shape) = pass.begin_filling(copied.then_some(rect)) else { continue };
                        let frame = self.frame;
                        let entry = self.images.entry(image.id()).or_insert_with(|| CachedImage { version: 0, surface: Surface::new(1, 1), levels: Vec::new(), pattern: std::ptr::null_mut(), used: frame });
                        if entry.version != image.version() {
                            // new pixels
                            rf_trace::zone!("cpu.image");
                            (entry.surface, entry.version) = (surface_of(image.width, image.height, &image.pixels), image.version());
                            entry.levels.clear();
                            entry.drop_pattern();
                        }
                        entry.used = frame;
                        if let Some((clip, radius)) = shape {
                            // The image as a paint, placed as `fm2d_draw_image_scaled`
                            // places it (the same numbers), fills the clip's shape.
                            if entry.pattern.is_null() {
                                rf_trace::zone!("cpu.image");
                                entry.pattern = fm::fm2d_paint_pattern(entry.surface.raw, fm::FM2D_NO_REPEAT);
                            }
                            let place = fm::fm_affine { a: rect.width / image.width as f32, b: 0.0, c: 0.0, d: rect.height / image.height as f32, e: rect.x, f: rect.y };
                            fm::fm2d_paint_set_transform(entry.pattern, &place);
                            fm::fm2d_set_fill_paint(ctx, entry.pattern);
                            fm::fm2d_set_global_alpha(ctx, *opacity);
                            let nearest = *sampling == crate::Sampling::Nearest;
                            if nearest {
                                fm::fm2d_set_image_smoothing(ctx, 0);
                            }
                            fill_round(ctx, &clip, radius);
                            if nearest {
                                fm::fm2d_set_image_smoothing(ctx, 1);
                            }
                            fm::fm2d_set_global_alpha(ctx, 1.0);
                            continue;
                        }
                        // the size on screen: the transform's axes say how much it scales
                        let (sx, sy) = pass.transforms.last().map_or((scale, scale), |t| (t[0].hypot(t[1]), t[2].hypot(t[3])));
                        let surface = entry.shown_at(image, rect.width * sx, rect.height * sy);
                        fm::fm2d_set_global_alpha(ctx, *opacity);
                        let nearest = *sampling == crate::Sampling::Nearest;
                        if nearest {
                            fm::fm2d_set_image_smoothing(ctx, 0);
                        }
                        fm::fm2d_draw_image_scaled(ctx, surface, rect.x, rect.y, rect.width, rect.height);
                        if nearest {
                            fm::fm2d_set_image_smoothing(ctx, 1);
                        }
                        fm::fm2d_set_global_alpha(ctx, 1.0);
                    }
                    Cmd::StyledBox(b) => {
                        if !pass.begin() {
                            continue;
                        }
                        let mut b = (**b).clone();
                        b.move_by(dx, dy);
                        self.draw_styled_box(ctx, &b, scale);
                    }
                    Cmd::BoxShadow(shadow) => {
                        if !pass.begin() {
                            continue;
                        }
                        let mut shadow = **shadow;
                        shadow.move_by(dx, dy);
                        self.draw_box_shadow(ctx, &shadow, scale, pass.transforms.last());
                    }
                    Cmd::Shadow { rect, radius, blur, color } => {
                        // an image on whole pixels, unless a transform moves it
                        if !pass.begin() {
                            continue;
                        }
                        let rect = &at(rect);
                        // The shadow is an image in device pixels. Its box is snapped to
                        // whole pixels (a blur hides it), unless a transform moves it anyway.
                        let sigma = crate::shadow::sigma(blur * scale);
                        let reach = crate::shadow::reach(sigma).ceil();
                        let snap = |v: f32| if pass.transforms.is_empty() { v.round() } else { v };
                        let (x0, y0) = (snap(rect.x * scale), snap(rect.y * scale));
                        let (bw, bh) = ((rect.width * scale).round().max(1.0), (rect.height * scale).round().max(1.0));
                        let (w, h) = ((bw + 2.0 * reach) as u32, (bh + 2.0 * reach) as u32);
                        let r = radius * scale;
                        if w > 8192 || h > 8192 {
                            continue;
                        }
                        let mut key: ShadowKey = [0; 32];
                        key[..5].copy_from_slice(&[w, h, r.to_bits(), sigma.to_bits(), *color]);
                        let frame = self.frame;
                        let bytes = &mut self.shadow_bytes;
                        let entry = self.shadows.entry(key).or_insert_with(|| {
                            rf_trace::zone!("cpu.shadow");
                            let s = shadow_image(w, h, reach, r, sigma, *color);
                            *bytes += s.bytes();
                            (s, frame)
                        });
                        entry.1 = frame;
                        fm::fm2d_save(ctx);
                        match pass.transforms.last() {
                            None => fm::fm2d_reset_transform(ctx),
                            // the image's pixels are logical pixels times `scale`
                            Some(t) => fm::fm2d_set_transform(ctx, t[0] / scale, t[1] / scale, t[2] / scale, t[3] / scale, t[4], t[5]),
                        }
                        fm::fm2d_draw_image(ctx, entry.0.raw, x0 - reach, y0 - reach);
                        fm::fm2d_restore(ctx);
                    }
                }
            }
        }
    }

    /// `Cmd::StyledBox`: the fill, then the border over it, as fatmap paths.
    /// `scale`: device pixels per logical pixel.
    ///
    /// # Safety
    /// `ctx` must be a live fatmap canvas.
    unsafe fn draw_styled_box(&mut self, ctx: *mut fm::fm2d_ctx, b: &StyledBox, scale: f32) {
        let r = &b.rect;
        let radii = b.radii.clamped(r.width, r.height);
        let widths = b.widths();
        unsafe {
            let outer = Path2D::new();
            path_radii(outer.0, r, &radii);
            if b.fill.is_visible() {
                match &b.fill {
                    BoxFill::None => {}
                    BoxFill::Solid(c) => fm::fm2d_set_fill_color(ctx, *c),
                    BoxFill::Linear { from, to, stops, repeating } => {
                        let (stops, first, last) = fatmap_stops(stops, *repeating);
                        let at = |k: f32| (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
                        let (a, z) = (at(first), at(last));
                        let paint = fm::fm2d_paint_linear(a.0, a.1, z.0, z.1);
                        self.use_gradient(ctx, paint, &stops, *repeating);
                    }
                    BoxFill::Radial { center, radii: (rx, ry), stops, repeating } => {
                        let (stops, first, last) = fatmap_stops(stops, *repeating);
                        // a circle around 0 0, made an ellipse and moved by the paint's transform
                        let paint = fm::fm2d_paint_radial(0.0, 0.0, first, 0.0, 0.0, last);
                        fm::fm2d_paint_set_transform(paint, &fm::fm_affine { a: rx.max(1e-6), b: 0.0, c: 0.0, d: ry.max(1e-6), e: center.0, f: center.1 });
                        self.use_gradient(ctx, paint, &stops, *repeating);
                    }
                }
                // under opaque sides the fill stops in their middle (`under_border`)
                let half = hiding_sides(b, widths);
                if half == [0.0; 4] {
                    fm::fm2d_fill_path(ctx, outer.0, fm::FM_FILL_NONZERO);
                } else {
                    let [t, rt, bt, l] = half;
                    let inner = Rect::new(r.x + l, r.y + t, r.width - l - rt, r.height - t - bt);
                    if !inner.is_empty() {
                        let under = Path2D::new();
                        path_radii(under.0, &inner, &radii.inset(half));
                        fm::fm2d_fill_path(ctx, under.0, fm::FM_FILL_NONZERO);
                        self.keep_paths.push(under);
                    }
                }
            }
            if widths != [0.0; 4] {
                // the ring between the outer and the inner edge
                let ring = Path2D::new();
                path_radii(ring.0, r, &radii);
                let inner = Rect::new(r.x + widths[3], r.y + widths[0], r.width - widths[1] - widths[3], r.height - widths[0] - widths[2]);
                if !inner.is_empty() {
                    path_radii(ring.0, &inner, &radii.inset(widths));
                }
                if let Some((_, color)) = b.uniform_border() {
                    fm::fm2d_set_fill_color(ctx, color);
                    fm::fm2d_fill_path(ctx, ring.0, fm::FM_FILL_EVENODD);
                } else {
                    // Where two sides meet, each covers part of the pixels on
                    // the line between them, and what is under the box shows
                    // through. When every side is opaque, a side reaches one
                    // pixel into the parts of the sides after it (`side_region`
                    // with `grow`): the soft edge of the later side then lies
                    // over the color of the earlier one. Else solid sides of
                    // one color are drawn together, so they join with no seam.
                    let opaque = hides_under(b, widths);
                    let mut done = [false; 4];
                    for side in 0..4 {
                        if done[side] || widths[side] <= 0.0 {
                            continue;
                        }
                        let (style, color) = (b.border[side].style, b.border[side].color);
                        // the part of the box that belongs to this side
                        let part = Path2D::new();
                        for other in side..4 {
                            let same = other == side || (!opaque && style == BorderStyle::Solid && b.border[other].style == BorderStyle::Solid && b.border[other].color == color);
                            if same && !done[other] && widths[other] > 0.0 {
                                done[other] = true;
                                let region = side_region(r, widths, other, if opaque { 1.0 / scale } else { 0.0 });
                                for (i, (x, y)) in region.iter().enumerate() {
                                    if i == 0 { fm::fm2d_path_move_to(part.0, *x, *y) } else { fm::fm2d_path_line_to(part.0, *x, *y) }
                                }
                                fm::fm2d_path_close(part.0);
                            }
                        }
                        fm::fm2d_save(ctx);
                        fm::fm2d_clip_path(ctx, part.0, fm::FM_FILL_NONZERO);
                        if style != BorderStyle::Solid {
                            let pattern = Path2D::new();
                            side_pattern(pattern.0, r, widths[side], side, style);
                            fm::fm2d_clip_path(ctx, pattern.0, fm::FM_FILL_NONZERO);
                            self.keep_paths.push(pattern);
                        }
                        fm::fm2d_set_fill_color(ctx, color);
                        fm::fm2d_fill_path(ctx, ring.0, fm::FM_FILL_EVENODD);
                        fm::fm2d_restore(ctx);
                        self.keep_paths.push(part);
                    }
                }
                self.keep_paths.push(ring);
            }
            self.keep_paths.push(outer);
        }
    }

    /// Give a gradient its stops and make it the fill paint.
    unsafe fn use_gradient(&mut self, ctx: *mut fm::fm2d_ctx, paint: *mut fm::fm2d_paint, stops: &[(f32, u32)], repeating: bool) {
        unsafe {
            for (at, color) in stops {
                fm::fm2d_paint_add_stop(paint, *at, *color);
            }
            fm::fm2d_paint_set_extend(paint, if repeating { fm::FM_EXTEND_REPEAT } else { fm::FM_EXTEND_PAD });
            fm::fm2d_set_fill_paint(ctx, paint);
        }
        self.keep_paints.push(paint);
    }

    /// `Cmd::BoxShadow`: an image in device pixels, made with the formulas
    /// of `styled.rs` (the GPU shader has the same ones) and kept.
    ///
    /// # Safety
    /// `ctx` must be a live fatmap canvas.
    unsafe fn draw_box_shadow(&mut self, ctx: *mut fm::fm2d_ctx, s: &BoxShadow, scale: f32, transform: Option<&Transform>) {
        let px = |r: &Rect| [r.x * scale, r.y * scale, (r.x + r.width) * scale, (r.y + r.height) * scale];
        let fit = |r: &Rect, radii: &Radii| radii.scaled(scale).clamped(r.width * scale, r.height * scale);
        let shape = px(&s.rect);
        let radii = fit(&s.rect, &s.radii);
        let sigma = crate::shadow::sigma(s.blur * scale);
        let cut = match &s.cut {
            ShadowCut::None => None,
            ShadowCut::Inside { rect, radii } => Some((true, px(rect), fit(rect, radii))),
            ShadowCut::Outside { rect, radii } => Some((false, px(rect), fit(rect, radii))),
        };
        // the pixels the shadow can change
        let reach = crate::shadow::reach(sigma);
        let area = match cut {
            Some((true, r, _)) => r,
            _ => [shape[0] - reach, shape[1] - reach, shape[2] + reach, shape[3] + reach],
        };
        // on whole pixels, unless a transform moves the image anyway
        let (x0, y0) = if transform.is_none() { (area[0].floor(), area[1].floor()) } else { (area[0], area[1]) };
        let (w, h) = ((area[2] - x0).ceil(), (area[3] - y0).ceil());
        if !(w >= 1.0 && h >= 1.0) || w > 8192.0 || h > 8192.0 {
            return;
        }
        // everything is seen from the image's corner, so equal shadows share one image
        let rel = |r: [f32; 4]| [r[0] - x0, r[1] - y0, r[2] - x0, r[3] - y0];
        let (shape, cut) = (rel(shape), cut.map(|(inside, r, radii)| (inside, rel(r), radii)));
        let mut key: ShadowKey = [0; 32];
        key[..4].copy_from_slice(&[w as u32, h as u32 | 1 << 31, sigma.to_bits(), s.color]);
        let mut at = 4;
        let mut add = |values: &[f32]| {
            for v in values {
                key[at] = v.to_bits();
                at += 1;
            }
        };
        add(&shape);
        add(&radii.0.concat());
        if let Some((inside, r, cut_radii)) = &cut {
            add(&[if *inside { 1.0 } else { 2.0 }]);
            add(r);
            add(&cut_radii.0.concat());
        }
        let frame = self.frame;
        let bytes = &mut self.shadow_bytes;
        let entry = self.shadows.entry(key).or_insert_with(|| {
            rf_trace::zone!("cpu.shadow");
            let image = box_shadow_image(w as u32, h as u32, shape, &radii, sigma, cut, s.color);
            *bytes += image.bytes();
            (image, frame)
        });
        entry.1 = frame;
        unsafe {
            fm::fm2d_save(ctx);
            match transform {
                None => fm::fm2d_reset_transform(ctx),
                Some(t) => fm::fm2d_set_transform(ctx, t[0] / scale, t[1] / scale, t[2] / scale, t[3] / scale, t[4], t[5]),
            }
            fm::fm2d_draw_image(ctx, entry.0.raw, x0, y0);
            fm::fm2d_restore(ctx);
        }
    }

    /// Drop cached glyphs (e.g. after fonts are unloaded).
    pub fn clear_cache(&mut self) {
        self.text.clear();
    }
}

/// The tracker asks the text cache how large a run is.
struct TextSizes<'a> {
    text: &'a mut crate::fatmap_text::TextCache,
    fonts: &'a FontCollection,
    view: View,
}

impl TextBounds for TextSizes<'_> {
    fn mask_bounds(&mut self, content: Hash128, color: u32, glyphs: &[GlyphInstance], render: &TextRender, offset: (f32, f32), lcd: bool) -> PixelRect {
        self.text.bounds(Some(content), &crate::fatmap_text::RunArgs { fonts: self.fonts, color, glyphs, render, scale: self.view.scale, lcd, size: self.view.size, offset })
    }
}

/// The lines of the cuts around a plane, in device pixels, and how many
/// of them are in use (`effect::Cut`).
type Lines = (effect::Cut, usize);

const NO_LINES: Lines = ([effect::NO_CUT; effect::MAX_CUT], 0);

/// True when `cmds` has a child that keeps 3D where `draw_plane` finds it:
/// a `PushTransform3d` with `flatten: false` outside every clip, layer and
/// transform, here or in a nested list.
fn keeps_3d(cmds: &[Cmd]) -> bool {
    let (mut i, mut clips) = (0, 0usize);
    while i < cmds.len() {
        match &cmds[i] {
            Cmd::PushTransform3d { flatten: false, .. } if clips == 0 => return true,
            Cmd::List { list, .. } if clips == 0 && keeps_3d(&list.cmds) => return true,
            Cmd::PushLayer(_) | Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. } => i = crate::matching_pop(cmds, i),
            Cmd::PushClip { .. } => clips += 1,
            Cmd::PopClip => clips = clips.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    false
}

/// True when fatmap draws `r` (logical pixels, no transform but the scale)
/// as whole device pixels, without its rasterizer. The same test, with the
/// same arithmetic, as `fm_int_device_rect` in fatmap's fm2d_ctx.c.
fn whole_pixels(r: &Rect, scale: f32) -> bool {
    let (x0, x1) = (scale * r.x + 0.0, scale * (r.x + r.width) + 0.0);
    let (y0, y1) = (scale * r.y + 0.0, scale * (r.y + r.height) + 0.0);
    [x0, x1, y0, y1].iter().all(|v| *v == v.floor() && v.abs() <= 1e8)
}

/// A clip or a transform that the display list opened.
enum State {
    /// The clip's box in the coordinates around it, its corner radius, and
    /// the clip in device pixels when no transform is open.
    Clip(Rect, f32, Option<ClipBox>),
    Transform(Transform),
    /// A transform that replaces the ones around it: logical pixels
    /// inside it to device pixels (from a `PushTransform3d`).
    Absolute(Transform),
}

/// A clip in device pixels: a box with round corners.
struct ClipBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
}

impl ClipBox {
    /// True when every pixel of `b` is fully inside the clip, with a pixel
    /// to spare at round corners: the clip changes nothing for a command
    /// that touches only `b`.
    fn holds(&self, b: &PixelRect) -> bool {
        let (bx0, by0, bx1, by1) = (b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32);
        if !(bx0 >= self.x0.ceil() && by0 >= self.y0.ceil() && bx1 <= self.x1.floor() && by1 <= self.y1.floor()) {
            return false;
        }
        let r = self.radius;
        if r <= 0.0 {
            return true;
        }
        // each corner of the clip: the corner of `b` next to it must be
        // outside the corner's square, or well inside its circle
        let near = |cx: f32, cy: f32, qx: f32, qy: f32, in_square: bool| !in_square || (cx - qx).hypot(cy - qy) <= r - 1.0;
        let (lx, rx, ty, by) = (self.x0 + r, self.x1 - r, self.y0 + r, self.y1 - r);
        near(lx, ty, bx0, by0, bx0 < lx && by0 < ty) && near(rx, ty, bx1, by0, bx1 > rx && by0 < ty) && near(lx, by, bx0, by1, bx0 < lx && by1 > by) && near(rx, by, bx1, by1, bx1 > rx && by1 > by)
    }
}

/// What drawing one display list needs besides the renderer's caches.
struct Pass<'a> {
    /// The surface the pass draws into.
    target: *mut fm::fm_surface,
    ctx: *mut fm::fm2d_ctx,
    fonts: &'a FontCollection,
    scale: f32,
    /// LCD text can be drawn (the target is opaque).
    lcd: bool,
    size: (u32, u32),
    /// The open `PushTransform`s: logical pixels inside each one to device
    /// pixels. Empty for nearly every command.
    transforms: Vec<Transform>,
    /// How many of `transforms`, counted from the first, only move and do
    /// not animate: inside them the pixel grid is still the screen's.
    unmoved_grid: usize,
    /// For each of `transforms`: the 4 x 4 matrix it came from, when that
    /// has more than the 2D transform says (a `PushTransform3d`).
    matrices: Vec<Option<Matrix3d>>,
    /// For each of `transforms`: it changes from frame to frame.
    animating: Vec<bool>,
    /// The open clips: for each, the device pixels (x0, y0, x1, y1) that all
    /// clips so far leave (bounding boxes where they are turned). The first
    /// one is the target. Layers and backdrops are cut to the last one.
    clips: Vec<[f32; 4]>,
    /// Above 0: the commands drawn now have no record in `items` (they are
    /// inside a layer or a 3D transform, which is one record, or the pass
    /// draws a layer's picture). They are all drawn, whole.
    untracked: u32,
    /// The open clips and transforms. The canvas gets one only when a
    /// command needs it (`applied` of them, from the first, are on the
    /// canvas): a clip around nothing, or around commands that are all
    /// well inside it, costs nothing. For fatmap a round clip is a mask as
    /// large as the clip, so this is much of the time of a frame with
    /// many round clips.
    states: Vec<State>,
    applied: usize,
    skip_clips: bool,
    /// Round clips given to the canvas: each one is a mask.
    round_clips: usize,
    /// Draw only what can touch this box (the canvas has it as scissor).
    region: Option<PixelRect>,
    /// The tracker's record of every drawing command, and the next one.
    items: &'a [Item],
    item: usize,
    glyphs: usize,
    commands: usize,
}

impl<'a> Pass<'a> {
    fn new(target: *mut fm::fm_surface, fonts: &'a FontCollection, scale: f32, lcd: bool, region: Option<PixelRect>, items: &'a [Item], skip_clips: bool) -> Pass<'a> {
        let size = unsafe { ((*target).width as u32, (*target).height as u32) };
        Pass {
            target,
            ctx: std::ptr::null_mut(),
            fonts,
            scale,
            lcd,
            size,
            transforms: Vec::new(),
            unmoved_grid: 0,
            matrices: Vec::new(),
            animating: Vec::new(),
            clips: vec![[0.0, 0.0, size.0 as f32, size.1 as f32]],
            untracked: 0,
            states: Vec::new(),
            applied: 0,
            region,
            items,
            item: 0,
            skip_clips,
            round_clips: 0,
            glyphs: 0,
            commands: 0,
        }
    }

    /// The tracker's hash of the next drawing command, if it has a record.
    fn content(&self) -> Option<Hash128> {
        (self.untracked == 0).then(|| self.items[self.item].content)
    }

    /// The next drawing command draws nothing: go past its record.
    fn skip_item(&mut self) {
        if self.untracked == 0 {
            self.item += 1;
        }
    }

    /// Logical pixels to device pixels as a 4 x 4 matrix, not made flat.
    fn matrix(&self) -> Matrix3d {
        match (self.matrices.last(), self.transforms.last()) {
            (Some(Some(m)), _) => *m,
            (_, Some(t)) => effect::from_2d(t),
            _ => effect::from_2d(&[self.scale, 0.0, 0.0, self.scale, 0.0, 0.0]),
        }
    }

    /// A clip was pushed: `rect` in logical pixels (already moved).
    fn push_clip_box(&mut self, rect: &Rect) {
        let t = self.transforms.last().copied().unwrap_or([self.scale, 0.0, 0.0, self.scale, 0.0, 0.0]);
        let r = crate::map_rect(&t, rect);
        let top = *self.clips.last().expect("the target is always there");
        let (x0, y0) = (top[0].max(r.x), top[1].max(r.y));
        self.clips.push([x0, y0, top[2].min(r.x + r.width).max(x0), top[3].min(r.y + r.height).max(y0)]);
    }

    /// Open a transform that replaces the ones around it: `t` maps the
    /// logical pixels inside it to device pixels. `matrix`: the 4 x 4
    /// matrix it came from.
    fn push_absolute(&mut self, t: Transform, matrix: Matrix3d, animating: bool) {
        self.transforms.push(t);
        self.matrices.push(Some(matrix));
        self.animating.push(animating);
        self.states.push(State::Absolute(t));
    }

    /// Get the canvas ready for the next drawing command. False: the
    /// command draws nothing (its box is empty, or outside the box that is
    /// drawn): skip it.
    ///
    /// A clip is left out while every command so far is well inside it:
    /// such a command gets the same pixels with and without the clip.
    unsafe fn begin(&mut self) -> bool {
        unsafe { self.begin_filling(None).is_some() }
    }

    /// [`Pass::begin`] for a command that fills the box `fills` of whole
    /// device pixels (a rectangle, an image copied pixel for pixel).
    /// `None`: skip the command. `Some(None)`: draw it.
    ///
    /// `Some(Some((rect, radius)))`: the command's box covers a round clip
    /// that is not on the canvas yet. Fill the clip's shape (this box, in
    /// logical pixels, with this corner radius) with the command's paint
    /// instead: the same pixels, and no mask. fatmap makes the mask of a
    /// round clip from the coverage of the same shape, so both ways blend
    /// the same paint with the same coverage. The clip stays off the
    /// canvas for the commands after this one.
    unsafe fn begin_filling(&mut self, fills: Option<&Rect>) -> Option<Option<(Rect, f32)>> {
        if self.untracked > 0 {
            unsafe { self.apply_states(self.states.len()) };
            return Some(None);
        }
        let bounds = self.items[self.item].bounds;
        self.item += 1;
        if bounds.is_empty() || self.region.is_some_and(|region| !bounds.intersects(&region)) {
            return None;
        }
        // the clips and transforms this command needs: all up to the last
        // transform, and up to the last clip that could cut it
        let mut needed = self.applied;
        for (i, state) in self.states.iter().enumerate().skip(self.applied) {
            if !matches!(state, State::Clip(_, _, Some(clip)) if self.skip_clips && clip.holds(&bounds)) {
                needed = i + 1;
            }
        }
        // the last clip it needs is a round one that it covers: fill the clip's shape
        let scale = self.scale;
        let covered = match (fills, needed.checked_sub(1).map(|i| &self.states[i])) {
            (Some(f), Some(State::Clip(rect, radius, Some(clip)))) if needed > self.applied && self.skip_clips && clip.radius > 0.0 && self.transforms.is_empty() => {
                let covers = f.x * scale <= clip.x0.floor() && f.y * scale <= clip.y0.floor() && (f.x + f.width) * scale >= clip.x1.ceil() && (f.y + f.height) * scale >= clip.y1.ceil();
                covers.then_some((*rect, *radius))
            }
            _ => None,
        };
        unsafe { self.apply_states(if covered.is_some() { needed - 1 } else { needed }) };
        Some(covered)
    }

    /// Give the canvas the first `count` clips and transforms.
    unsafe fn apply_states(&mut self, count: usize) {
        if self.applied >= count {
            return;
        }
        let ctx = self.ctx;
        unsafe {
            for state in &self.states[self.applied..count] {
                fm::fm2d_save(ctx);
                match state {
                    State::Clip(rect, radius, _) => {
                        fm::fm2d_begin_path(ctx);
                        if *radius > 0.0 {
                            self.round_clips += 1;
                            let r = clamp_radius(rect, *radius);
                            fm::fm2d_round_rect(ctx, rect.x, rect.y, rect.width, rect.height, &r, 1);
                        } else {
                            fm::fm2d_rect(ctx, rect.x, rect.y, rect.width, rect.height);
                        }
                        fm::fm2d_clip(ctx, fm::FM_FILL_NONZERO);
                    }
                    State::Transform(t) => fm::fm2d_transform(ctx, t[0], t[1], t[2], t[3], t[4], t[5]),
                    State::Absolute(t) => fm::fm2d_set_transform(ctx, t[0], t[1], t[2], t[3], t[4], t[5]),
                }
            }
        }
        self.applied = count;
    }

    fn push_transform(&mut self, t: Transform, animating: bool) {
        let scale = self.scale;
        let outer = self.transforms.last().copied().unwrap_or([scale, 0.0, 0.0, scale, 0.0, 0.0]);
        if self.unmoved_grid == self.transforms.len() && crate::only_moves(&t) && !animating {
            self.unmoved_grid += 1;
        }
        self.transforms.push(crate::mul(&outer, &t));
        self.matrices.push(None);
        self.animating.push(animating);
        self.states.push(State::Transform(t));
    }

    /// Close the innermost clip (`clip`) or transform. A pop without its
    /// push does nothing.
    unsafe fn pop(&mut self, clip: bool) {
        match self.states.last() {
            Some(State::Clip(..)) if clip => {
                self.clips.pop();
            }
            Some(State::Transform(_) | State::Absolute(_)) if !clip => {
                self.transforms.pop();
                self.matrices.pop();
                self.animating.pop();
                self.unmoved_grid = self.unmoved_grid.min(self.transforms.len());
            }
            _ => return,
        }
        if self.applied == self.states.len() {
            unsafe { fm::fm2d_restore(self.ctx) };
            self.applied -= 1;
        }
        self.states.pop();
    }
}

/// The pixels of a surface.
fn pixels_of(surface: &Surface) -> Pixels {
    let w = surface.width();
    Pixels { width: w, height: surface.height(), data: surface.rows().flat_map(|row| row[..w as usize].iter().copied()).collect() }
}

/// The pixels x0, y0, x1, y1 of a surface (inside it).
///
/// # Safety
/// `surface` must be live and nothing may draw into it during the call.
unsafe fn read_region(surface: *const fm::fm_surface, r: [i32; 4]) -> Pixels {
    let s = unsafe { &*surface };
    let (w, h) = ((r[2] - r[0]) as usize, (r[3] - r[1]) as usize);
    let mut out = Pixels::new(w as u32, h as u32);
    for y in 0..h {
        let row = unsafe { std::slice::from_raw_parts((s.data as *const u8).add((r[1] as usize + y) * s.stride as usize) as *const u32, s.width as usize) };
        out.data[y * w..(y + 1) * w].copy_from_slice(&row[r[0] as usize..r[2] as usize]);
    }
    out
}

/// fatmap's operator for a blend mode (the W3C formulas).
fn blend_op(mode: BlendMode) -> std::ffi::c_int {
    match mode {
        BlendMode::Normal => fm::FM_OP_SRC_OVER,
        BlendMode::Multiply => fm::FM_OP_MULTIPLY,
        BlendMode::Screen => fm::FM_OP_SCREEN,
        BlendMode::Overlay => fm::FM_OP_OVERLAY,
        BlendMode::Darken => fm::FM_OP_DARKEN,
        BlendMode::Lighten => fm::FM_OP_LIGHTEN,
        BlendMode::ColorDodge => fm::FM_OP_COLOR_DODGE,
        BlendMode::ColorBurn => fm::FM_OP_COLOR_BURN,
        BlendMode::HardLight => fm::FM_OP_HARD_LIGHT,
        BlendMode::SoftLight => fm::FM_OP_SOFT_LIGHT,
        BlendMode::Difference => fm::FM_OP_DIFFERENCE,
        BlendMode::Exclusion => fm::FM_OP_EXCLUSION,
        BlendMode::Hue => fm::FM_OP_HUE,
        BlendMode::Saturation => fm::FM_OP_SATURATION,
        BlendMode::Color => fm::FM_OP_COLOR,
        BlendMode::Luminosity => fm::FM_OP_LUMINOSITY,
        BlendMode::PlusLighter => fm::FM_OP_LIGHTER,
        BlendMode::SourceIn => fm::FM_OP_SRC_IN,
        BlendMode::SourceOut => fm::FM_OP_SRC_OUT,
        BlendMode::Xor => fm::FM_OP_XOR,
    }
}

impl Drop for FatmapRenderer {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                fm::fm2d_destroy(self.ctx);
            }
            if !self.executor.is_null() {
                fm::fm_executor_destroy(self.executor)
            }
        }
    }
}

pub(crate) fn build_path(verbs: &[PathVerb]) -> Path2D {
    let p = Path2D::new();
    for v in verbs {
        unsafe {
            match *v {
                PathVerb::MoveTo(x, y) => fm::fm2d_path_move_to(p.0, x, y),
                PathVerb::LineTo(x, y) => fm::fm2d_path_line_to(p.0, x, y),
                PathVerb::QuadTo(cx, cy, x, y) => fm::fm2d_path_quad_to(p.0, cx, cy, x, y),
                PathVerb::CubicTo(a, b, c, d, x, y) => fm::fm2d_path_bezier_to(p.0, a, b, c, d, x, y),
                PathVerb::Close => fm::fm2d_path_close(p.0),
            }
        }
    }
    p
}

/// Gradient paints that must stay alive until the canvas is flushed.
pub(crate) type KeptPaints = Vec<*mut fm::fm2d_paint>;

/// Fill, then stroke, one path. `device` maps path space to device pixels.
/// The canvas state is saved and restored around the call.
pub(crate) unsafe fn draw_path(
    ctx: *mut fm::fm2d_ctx,
    path: &Path2D,
    device: &Transform,
    fill: Option<&(Paint, FillRule)>,
    stroke: Option<&(Paint, StrokeStyle)>,
    keep_paints: &mut KeptPaints,
) {
    let (p, t) = (path.0, device);
    unsafe {
        fm::fm2d_save(ctx);
        fm::fm2d_set_transform(ctx, t[0], t[1], t[2], t[3], t[4], t[5]);
        if let Some((paint, rule)) = fill {
            keep_paints.extend(set_paint(ctx, paint, true));
            let r = if *rule == FillRule::EvenOdd { fm::FM_FILL_EVENODD } else { fm::FM_FILL_NONZERO };
            fm::fm2d_fill_path(ctx, p, r);
        }
        if let Some((paint, st)) = stroke {
            keep_paints.extend(set_paint(ctx, paint, false));
            fm::fm2d_set_line_width(ctx, st.width);
            fm::fm2d_set_line_cap(ctx, match st.cap { LineCap::Butt => 0, LineCap::Round => 1, LineCap::Square => 2 });
            fm::fm2d_set_line_join(ctx, match st.join { LineJoin::Miter => 0, LineJoin::Round => 1, LineJoin::Bevel => 2 });
            fm::fm2d_set_miter_limit(ctx, st.miter_limit);
            fm::fm2d_set_line_dash(ctx, st.dash.as_ptr(), st.dash.len() as i32);
            fm::fm2d_set_line_dash_offset(ctx, st.dash_offset);
            fm::fm2d_stroke_path(ctx, p);
        }
        fm::fm2d_restore(ctx);
    }
}

/// Draw one path into a new transparent surface on the calling thread.
/// The GPU backends build their glyph and path atlases with this.
pub(crate) fn rasterize_path(
    width: u32,
    height: u32,
    path: &Path2D,
    device: &Transform,
    fill: Option<&(Paint, FillRule)>,
    stroke: Option<&(Paint, StrokeStyle)>,
) -> Surface {
    let mut target = Surface::new(width, height);
    let mut keep_paints = KeptPaints::new();
    unsafe {
        let ctx = fm::fm2d_create(target.raw());
        fm::fm2d_clear(ctx, 0);
        draw_path(ctx, path, device, fill, stroke, &mut keep_paints);
        fm::fm2d_flush(ctx);
        fm::fm2d_destroy(ctx);
        for p in keep_paints {
            fm::fm2d_paint_release(p);
        }
    }
    target
}

/// Set the fill or stroke paint. Returns a gradient object to release after the flush.
unsafe fn set_paint(ctx: *mut fm::fm2d_ctx, paint: &Paint, fill: bool) -> Option<*mut fm::fm2d_paint> {
    let spread = |s: &Spread| match s {
        Spread::Pad => fm::FM_EXTEND_PAD,
        Spread::Reflect => fm::FM_EXTEND_REFLECT,
        Spread::Repeat => fm::FM_EXTEND_REPEAT,
    };
    let affine = |t: &Transform| fm::fm_affine { a: t[0], b: t[1], c: t[2], d: t[3], e: t[4], f: t[5] };
    unsafe {
        let p = match paint {
            Paint::Solid(c) => {
                if fill {
                    fm::fm2d_set_fill_color(ctx, *c)
                } else {
                    fm::fm2d_set_stroke_color(ctx, *c)
                }
                return None;
            }
            Paint::Linear { x1, y1, x2, y2, stops, spread: sp, transform } => {
                let p = fm::fm2d_paint_linear(*x1, *y1, *x2, *y2);
                for (o, c) in stops.iter() {
                    fm::fm2d_paint_add_stop(p, *o, *c);
                }
                fm::fm2d_paint_set_extend(p, spread(sp));
                fm::fm2d_paint_set_transform(p, &affine(transform));
                p
            }
            Paint::Radial { cx, cy, r, fx, fy, stops, spread: sp, transform } => {
                let p = fm::fm2d_paint_radial(*fx, *fy, 0.0, *cx, *cy, *r);
                for (o, c) in stops.iter() {
                    fm::fm2d_paint_add_stop(p, *o, *c);
                }
                fm::fm2d_paint_set_extend(p, spread(sp));
                fm::fm2d_paint_set_transform(p, &affine(transform));
                p
            }
        };
        if fill {
            fm::fm2d_set_fill_paint(ctx, p)
        } else {
            fm::fm2d_set_stroke_paint(ctx, p)
        }
        Some(p)
    }
}

/// What decides the pixels of a shadow image. A plain shadow uses the first
/// numbers (width, height, radius bits, sigma bits, color); a box shadow
/// all of them (see `box_shadow_key`).
type ShadowKey = [u32; 32];

/// A shadow image: `color` times the blurred box, premultiplied.
///
/// The alpha of each pixel is `shadow::alpha` at its center. `shadow::alphas`
/// gives the same numbers with the work of the picture's border only: the
/// middle of a large shadow is one value, and it is under the box anyway.
fn shadow_image(w: u32, h: u32, reach: f32, radius: f32, sigma: f32, color: u32) -> Surface {
    let mut s = Surface::new(w.max(1), h.max(1));
    let ca = (color >> 24) as f32 / 255.0;
    let alphas = crate::shadow::alphas(w, h, reach, radius, sigma);
    let (pixels, stride) = s.pixels_mut();
    // (the pixel of the alpha before: long runs have one value)
    let mut last = (f32::NAN.to_bits(), 0u32);
    for y in 0..h {
        for x in 0..w {
            let alpha = alphas[(y * w + x) as usize];
            if alpha.to_bits() != last.0 {
                let a = alpha * ca;
                let ch = |shift: u32| (((color >> shift) & 0xFF) as f32 * a).round() as u32;
                last = (alpha.to_bits(), (((a * 255.0).round() as u32) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0));
            }
            pixels[(y * stride + x) as usize] = last.1;
        }
    }
    s
}

/// The image of a box shadow: `color` times `styled::box_shadow_alpha`,
/// premultiplied. The shapes are seen from the image's top left corner.
/// `styled::box_shadow_alphas` gives the same numbers with the work of the
/// borders of the shadow and of its cut only.
fn box_shadow_image(w: u32, h: u32, shape: [f32; 4], radii: &Radii, sigma: f32, cut: Option<(bool, [f32; 4], Radii)>, color: u32) -> Surface {
    let mut s = Surface::new(w.max(1), h.max(1));
    let ca = (color >> 24) as f32 / 255.0;
    let alphas = crate::styled::box_shadow_alphas(w, h, shape, radii, sigma, cut);
    let (pixels, stride) = s.pixels_mut();
    // (the pixel of the alpha before: long runs have one value)
    let mut last = (f32::NAN.to_bits(), 0u32);
    for y in 0..h {
        for x in 0..w {
            let alpha = alphas[(y * w + x) as usize];
            if alpha.to_bits() != last.0 {
                let a = alpha * ca;
                let ch = |shift: u32| (((color >> shift) & 0xFF) as f32 * a).round() as u32;
                last = (alpha.to_bits(), (((a * 255.0).round() as u32) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0));
            }
            pixels[(y * stride + x) as usize] = last.1;
        }
    }
    s
}

/// Add the box `r` with the corner radii `radii` (they must fit:
/// `Radii::clamped`) to a path. A corner is a quarter ellipse, drawn as one
/// cubic curve (off by less than a thousandth of the radius).
unsafe fn path_radii(p: *mut fm::fm2d_path, r: &Rect, radii: &Radii) {
    // how far the control points of a quarter circle are from its ends
    const K: f32 = 0.552_284_8;
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.width, r.y + r.height);
    let [tl, tr, br, bl] = radii.0;
    unsafe {
        fm::fm2d_path_move_to(p, x0, y0 + tl[1]);
        if tl[0] > 0.0 && tl[1] > 0.0 {
            fm::fm2d_path_bezier_to(p, x0, y0 + tl[1] * (1.0 - K), x0 + tl[0] * (1.0 - K), y0, x0 + tl[0], y0);
        }
        fm::fm2d_path_line_to(p, x1 - tr[0], y0);
        if tr[0] > 0.0 && tr[1] > 0.0 {
            fm::fm2d_path_bezier_to(p, x1 - tr[0] * (1.0 - K), y0, x1, y0 + tr[1] * (1.0 - K), x1, y0 + tr[1]);
        }
        fm::fm2d_path_line_to(p, x1, y1 - br[1]);
        if br[0] > 0.0 && br[1] > 0.0 {
            fm::fm2d_path_bezier_to(p, x1, y1 - br[1] * (1.0 - K), x1 - br[0] * (1.0 - K), y1, x1 - br[0], y1);
        }
        fm::fm2d_path_line_to(p, x0 + bl[0], y1);
        if bl[0] > 0.0 && bl[1] > 0.0 {
            fm::fm2d_path_bezier_to(p, x0 + bl[0] * (1.0 - K), y1, x0, y1 - bl[1] * (1.0 - K), x0, y1 - bl[1]);
        }
        fm::fm2d_path_close(p);
    }
}

/// The stops of a gradient for fatmap: (stops, first, last). fatmap blends
/// straight colors, CSS blends premultiplied ones: where the alpha changes
/// between two stops, steps in between carry the CSS colors. For a
/// repeating gradient the positions are stretched to 0..1, and `first` and
/// `last` say where 0 and 1 are on the gradient's line.
fn fatmap_stops(stops: &[(f32, u32)], repeating: bool) -> (Vec<(f32, u32)>, f32, f32) {
    let stops = crate::styled::usable_stops(stops);
    let mut out = Vec::with_capacity(stops.len());
    for (i, &(at, color)) in stops.iter().enumerate() {
        if let Some(&(before, last)) = i.checked_sub(1).map(|j| &stops[j])
            && last >> 24 != color >> 24
            && at > before
        {
            const STEPS: u32 = 8;
            for k in 1..STEPS {
                let t = before + (at - before) * k as f32 / STEPS as f32;
                let c = crate::styled::gradient_at(&stops, false, t);
                let ch = |v: f32| if c[3] > 0.0 { (v / c[3] * 255.0).round().clamp(0.0, 255.0) as u32 } else { 0 };
                out.push((t, ((c[3] * 255.0).round() as u32) << 24 | ch(c[0]) << 16 | ch(c[1]) << 8 | ch(c[2])));
            }
        }
        out.push((at, color));
    }
    let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
    if repeating && last > first {
        for stop in &mut out {
            stop.0 = (stop.0 - first) / (last - first);
        }
        return (out, first, last);
    }
    (out, 0.0, 1.0)
}

/// The part of the box `r` that belongs to one side of its border (0 top,
/// 1 right, 2 bottom, 3 left): where that side is nearest, counted in
/// widths of each side. Two sides meet on the line from the outer corner
/// to the inner corner. A side without a width has no part. `grow`: the
/// part reaches that far (logical pixels) into the parts of the sides
/// after it, which are drawn over it.
fn side_region(r: &Rect, widths: [f32; 4], side: usize, grow: f32) -> Vec<(f32, f32)> {
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.width, r.y + r.height);
    // how deep a point is in a side, in widths: a x + b y + c
    let depth = |i: usize| {
        let w = widths[i];
        match i {
            0 => (0.0, 1.0 / w, -y0 / w),
            1 => (-1.0 / w, 0.0, x1 / w),
            2 => (0.0, -1.0 / w, y1 / w),
            _ => (1.0 / w, 0.0, -x0 / w),
        }
    };
    let mut polygon = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let mine = depth(side);
    for other in (0..4).filter(|&i| i != side && widths[i] > 0.0) {
        let o = depth(other);
        let (a, b) = (mine.0 - o.0, mine.1 - o.1);
        let shift = if other > side { grow * (a * a + b * b).sqrt() } else { 0.0 };
        // keep where this side is not deeper than the other (or `grow` past
        // that line): f <= 0
        let f = |p: (f32, f32)| a * p.0 + b * p.1 + (mine.2 - o.2) - shift;
        let mut cut = Vec::with_capacity(polygon.len() + 1);
        for (i, &a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            let (fa, fb) = (f(a), f(b));
            if fa <= 0.0 {
                cut.push(a);
            }
            if (fa < 0.0 && fb > 0.0) || (fa > 0.0 && fb < 0.0) {
                let t = fa / (fa - fb);
                cut.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
        polygon = cut;
    }
    polygon
}

/// The dashes or dots of one side of a border, as a path: the part of the
/// side that is drawn. Dashes are bars across the whole box (the side's
/// own part cuts them); dots are circles on the side's middle line.
unsafe fn side_pattern(p: *mut fm::fm2d_path, r: &Rect, width: f32, side: usize, style: BorderStyle) {
    let across = side == 0 || side == 2;
    let length = if across { r.width } else { r.height };
    // a place `along` the side and `deep` into it, in the box's coordinates
    let at = |along: f32, deep: f32| match side {
        0 => (r.x + along, r.y + deep),
        1 => (r.x + r.width - deep, r.y + along),
        2 => (r.x + along, r.y + r.height - deep),
        _ => (r.x + deep, r.y + along),
    };
    unsafe {
        if style == BorderStyle::Dashed {
            let period = crate::styled::dash_period(length, width);
            let count = ((length + period / 3.0) / period).round() as u32;
            for k in 0..count.min(4096) {
                let start = k as f32 * period;
                let (a, b) = (at(start, 0.0), at(start + period * 2.0 / 3.0, if across { r.height } else { r.width }));
                fm::fm2d_path_rect(p, a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs());
            }
        } else {
            let (count, first, step) = crate::styled::dot_places(length, width);
            for k in 0..(count as u32).min(4096) {
                let c = at(first + k as f32 * step, width * 0.5);
                path_radii(p, &Rect::new(c.0 - width * 0.5, c.1 - width * 0.5, width, width), &Radii::uniform(width * 0.5));
            }
        }
    }
}

/// Fill the round rectangle `rect` with the paint the canvas has.
unsafe fn fill_round(ctx: *mut fm::fm2d_ctx, rect: &Rect, radius: f32) {
    unsafe {
        fm::fm2d_begin_path(ctx);
        let r = clamp_radius(rect, radius);
        fm::fm2d_round_rect(ctx, rect.x, rect.y, rect.width, rect.height, &r, 1);
        fm::fm2d_fill(ctx, fm::FM_FILL_NONZERO);
    }
}

/// The fill of a box (`rect`, `radius`) that an opaque border of the same
/// shape covers, `width` wide. CSS draws the background under the border.
/// fatmap draws the two shapes one after the other, and on the pixels of
/// the outer edge each covers only a part: the fill then shows through the
/// border's soft edge as a dark (or light) fringe. So the fill stops in the
/// middle of the border, where the border hides it. The GPU works out both
/// shapes in one pixel and needs no such step (`ui.frag`). A border that
/// lets the fill show keeps the whole fill. (A vertical gradient spans the
/// smaller box.)
fn under_border(rect: &Rect, radius: f32, width: f32, color: u32) -> (Rect, f32) {
    let w = width.min(rect.width / 2.0).min(rect.height / 2.0);
    if color >> 24 != 0xFF || w.is_nan() || w <= 0.0 {
        return (*rect, radius);
    }
    let half = w * 0.5;
    let inner = Rect::new(rect.x + half, rect.y + half, rect.width - w, rect.height - w);
    (inner, (clamp_radius(rect, radius) - half).max(0.0))
}

/// How far the fill of a styled box stops inside its sides (top, right,
/// bottom, left): half the width of each, when every side that shows hides
/// what is under it (solid and opaque); else 0 (the fill shows under a side
/// that lets it through, up to the outer edge, also in the corners).
/// `under_border` says why.
fn hiding_sides(b: &StyledBox, widths: [f32; 4]) -> [f32; 4] {
    if hides_under(b, widths) { widths.map(|w| w.max(0.0) * 0.5) } else { [0.0; 4] }
}

/// Every side of the border that shows is solid and opaque.
fn hides_under(b: &StyledBox, widths: [f32; 4]) -> bool {
    b.border.iter().zip(widths).all(|(side, w)| w <= 0.0 || (side.style == BorderStyle::Solid && side.color >> 24 == 0xFF))
}

pub(crate) fn clamp_radius(r: &Rect, radius: f32) -> f32 {
    radius.min(r.width / 2.0).min(r.height / 2.0).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DisplayList, Fill, Rect};

    #[test]
    fn rects_borders_clips() {
        let mut s = Surface::new(100, 100);
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(10.0, 10.0, 80.0, 80.0), 0.0, Fill::Solid(0xFFFF_0000));
        dl.border(Rect::new(10.0, 10.0, 80.0, 80.0), 0.0, 4.0, 0xFF00_FF00);
        dl.push_clip(Rect::new(0.0, 0.0, 50.0, 100.0), 0.0);
        dl.rect(Rect::new(0.0, 40.0, 100.0, 20.0), 0.0, Fill::Solid(0xFF00_00FF));
        dl.pop_clip();
        let mut r = FatmapRenderer::new(1);
        r.render(&dl, &FontCollection::new(), &mut s, 1.0, 0xFF00_0000);
        assert_eq!(s.pixel(5, 5), 0xFF00_0000);
        assert_eq!(s.pixel(30, 30), 0xFFFF_0000);
        assert_eq!(s.pixel(11, 30), 0xFF00_FF00, "border");
        assert_eq!(s.pixel(30, 50), 0xFF00_00FF, "inside clip");
        assert_eq!(s.pixel(70, 50), 0xFFFF_0000, "outside clip");
    }

    #[test]
    fn transforms_compose_and_turn_clips() {
        let mut s = Surface::new(100, 100);
        let mut dl = DisplayList::new();
        // a quarter turn around (50, 50), then twice the size around the same point
        dl.push_transform([0.0, 1.0, -1.0, 0.0, 100.0, 0.0], false);
        dl.push_transform([2.0, 0.0, 0.0, 2.0, -50.0, -50.0], false);
        dl.rect(Rect::new(50.0, 40.0, 20.0, 4.0), 0.0, Fill::Solid(0xFFFF_0000)); // right of the center: ends up below it
        dl.push_clip(Rect::new(30.0, 50.0, 10.0, 10.0), 0.0);
        dl.rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0, Fill::Solid(0xFF00_00FF));
        dl.pop_clip();
        dl.pop_transform();
        dl.pop_transform();
        dl.rect(Rect::new(0.0, 0.0, 4.0, 4.0), 0.0, Fill::Solid(0xFF00_FF00)); // no transform again
        let mut r = FatmapRenderer::new(1);
        r.render(&dl, &FontCollection::new(), &mut s, 1.0, 0xFF00_0000);
        assert_eq!(s.pixel(66, 70), 0xFFFF_0000, "the turned, scaled rect");
        assert_eq!(s.pixel(70, 40), 0xFF00_0000, "not where it was");
        assert_eq!(s.pixel(40, 20), 0xFF00_00FF, "the clip turned and grew too");
        assert_eq!(s.pixel(20, 20), 0xFF00_0000);
        assert_eq!(s.pixel(2, 2), 0xFF00_FF00);
    }

    #[test]
    fn threaded_output_is_identical() {
        let mut dl = DisplayList::new();
        for i in 0..200 {
            let f = i as f32;
            dl.rect(Rect::new(f * 1.7 % 300.0, f * 2.3 % 200.0, 40.0, 30.0), 6.0, Fill::Solid(0x80FF_8000 | i));
            dl.border(Rect::new(f * 3.1 % 300.0, f * 1.3 % 200.0, 50.0, 25.0), 5.0, 1.5, 0xC000_80FF);
        }
        let fonts = FontCollection::new();
        let mut a = Surface::new(320, 240);
        let mut b = Surface::new(320, 240);
        FatmapRenderer::new(1).render(&dl, &fonts, &mut a, 1.0, 0xFF20_2020);
        FatmapRenderer::new(0).render(&dl, &fonts, &mut b, 1.0, 0xFF20_2020);
        assert_eq!(a.hash(), b.hash());
    }

    #[test]
    fn nested_lists_draw_like_their_commands_copied_and_moved() {
        let mut fonts = FontCollection::new();
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
        let font = fonts.add(rf_text::Font::from_bytes(data).unwrap());
        let dl = crate::gpu::tests::nested_lists(&fonts, font);
        let flat = dl.flatten();
        for (scale, threads) in [(1.0, 1), (1.5, 1), (1.0, 0)] {
            let mut a = Surface::new(400, 300);
            let mut b = Surface::new(400, 300);
            let mut r = FatmapRenderer::new(threads);
            r.render(&dl, &fonts, &mut a, scale, 0xFF20_2020);
            assert_eq!(r.stats().commands, dl.total_len());
            FatmapRenderer::new(threads).render(&flat, &fonts, &mut b, scale, 0xFF20_2020);
            assert_eq!(a.hash(), b.hash(), "scale {scale}, threads {threads}");
        }
        // every copy shows: the list at (10, 5) and the one under the transform that moves
        let mut s = Surface::new(400, 300);
        FatmapRenderer::new(1).render(&dl, &fonts, &mut s, 1.0, 0xFF20_2020);
        assert_ne!(s.pixel(30, 20), 0xFF20_2020);
        assert_ne!(s.pixel(260, 200), 0xFF20_2020);
    }
}
