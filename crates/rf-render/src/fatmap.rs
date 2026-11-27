//! fatmap backend: the display list on the CPU, multithreaded and deterministic.

use crate::damage::{DamageTracker, Hash128, Item, PixelRect, TextBounds, View};
use crate::glyph::TextRender;
use crate::{Cmd, DisplayList, Fill, FillRule, GlyphInstance, LineCap, LineJoin, Paint, PathVerb, Rect, Spread, StrokeStyle, Transform};
use fatmap_sys as fm;
use rf_text::{FontCollection, OutlineSink};
use std::collections::HashMap;
use std::ffi::CString;
use std::path::Path;

/// An owned ARGB32 (premultiplied) pixel buffer.
pub struct Surface {
    raw: *mut fm::fm_surface,
    /// A number no other surface of this process has.
    id: u64,
    /// The pixels, when fatmap does not own them (`Surface::untouched`).
    _own: Option<Vec<u64>>,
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
    pub fn new(width: u32, height: u32) -> Surface {
        assert!(width > 0 && height > 0 && width <= 32767 && height <= 32767, "surface size out of range");
        unsafe { fm::fm_init() };
        let raw = unsafe { fm::fm_surface_create(width as i32, height as i32, fm::FM_FORMAT_ARGB32) };
        assert!(!raw.is_null(), "out of memory");
        Surface { raw, id: Self::next_id(), _own: None }
    }
    fn next_id() -> u64 {
        SURFACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }
    /// A transparent surface whose memory the system gives only when a
    /// pixel is written: a large surface that is used in small parts
    /// costs only those parts. (`Surface::new` writes every pixel once.)
    pub(crate) fn untouched(width: u32, height: u32) -> Surface {
        assert!(width > 0 && height > 0 && width <= 32767 && height <= 32767, "surface size out of range");
        unsafe { fm::fm_init() };
        // rows start on 64 bytes, like the rows of `Surface::new`
        let stride = (width as usize * 4 + 63) & !63;
        // zeroed memory from the system is not touched; 8 more words to line up
        let mut own = vec![0u64; stride * height as usize / 8 + 8];
        let skip = own.as_ptr().align_offset(64).min(7 * 8);
        let data = unsafe { own.as_mut_ptr().cast::<u8>().add(skip) };
        let raw = unsafe { fm::fm_surface_wrap(data.cast(), width as i32, height as i32, stride as i32, fm::FM_FORMAT_ARGB32) };
        assert!(!raw.is_null(), "out of memory");
        Surface { raw, id: Self::next_id(), _own: Some(own) }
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
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for row in self.rows() {
            for &p in row {
                h ^= p as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01B3);
            }
        }
        h
    }
    pub fn write_png(&self, path: &Path) -> std::io::Result<()> {
        let c = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains NUL"))?;
        if unsafe { fm::fm_surface_write_png(self.raw, c.as_ptr()) } == 1 {
            Ok(())
        } else {
            Err(std::io::Error::other("fm_surface_write_png failed"))
        }
    }

    /// The surface as the bytes of a PNG file. fatmap writes PNG files, so
    /// this goes through a file in the temp directory.
    pub fn png_bytes(&self) -> std::io::Result<Vec<u8>> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!("rf-png-{}-{}.png", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let result = self.write_png(&path).and_then(|_| std::fs::read(&path));
        let _ = std::fs::remove_file(&path);
        result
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
/// thread), the images of text lines, shadows, paths and app images. A
/// frame that shows what the last one showed allocates nothing.
///
/// # Drawing only what changed
///
/// [`FatmapRenderer::render_changes`] compares the display list with the
/// one of the frame before ([`crate::damage`]) and draws only the boxes
/// that differ. The result is the same, bit for bit, as a full render.
///
/// fatmap cuts shapes at the clip before it computes their coverage, so a
/// shape drawn under a smaller clip can get pixels that differ in the last
/// bit. So a changed box is not drawn with a clip on the target. It is
/// drawn into a second surface of the same size (`work`), where shapes are
/// drawn with the same clips as in a full frame, and then the box is
/// copied to the target. Commands that fatmap draws pixel by pixel
/// (whole-pixel rectangles, text and shadow images) are exact under a
/// clip, and they are clipped to the box: they are most of a UI, and the
/// large ones. The other shapes (round rectangles, borders, paths, scaled
/// images) are drawn whole; what they draw outside the box in `work` is
/// never shown.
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
    /// Where changed boxes are drawn before they are copied to the target.
    work: Option<Surface>,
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
}

unsafe impl Send for FatmapRenderer {}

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
    /// Round clips that needed a mask of the size of the target (the
    /// costly kind of clip on the CPU), in the last pass.
    pub round_clips: usize,
    pub micros: u128,
}

/// Shadow images may use this many bytes; the ones not used for the
/// longest time go first.
const SHADOW_BUDGET: usize = 64 << 20;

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

fn env_on(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0")
}

impl FatmapRenderer {
    /// `threads`: 0 = one per CPU core, 1 = render on the calling thread.
    /// `RF_CPU_THREADS=<n>` overrides 0 (for comparing machines and
    /// finding thread pool costs).
    pub fn new(threads: u32) -> FatmapRenderer {
        let threads = match std::env::var("RF_CPU_THREADS").ok().and_then(|v| v.trim().parse::<u32>().ok()) {
            Some(n) if threads == 0 => n,
            _ => threads,
        };
        unsafe { fm::fm_init() };
        let executor = if threads == 1 { std::ptr::null_mut() } else { unsafe { fm::fm_executor_create(threads as i32) } };
        static LOGGED: std::sync::Once = std::sync::Once::new();
        if env_on("RF_PLATFORM_LOG") || env_on("RF_RENDER_LOG") {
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
            work: None,
            damage: Vec::new(),
            show_damage: env_on("RF_SHOW_DAMAGE"),
            tinted: Vec::new(),
            keep_paths: Vec::new(),
            keep_images: Vec::new(),
            keep_paints: KeptPaints::new(),
        }
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    /// Render `list` into `target`. `scale` = device pixels per logical pixel.
    pub fn render(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: u32) {
        let t0 = std::time::Instant::now();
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
        let t0 = std::time::Instant::now();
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
        let t0 = std::time::Instant::now();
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
        }
        if full {
            self.pass(list, fonts, target, scale, Some(clear), None, tracker.items());
        } else if !self.damage.is_empty() {
            let mut work = match self.work.take() {
                Some(w) if (w.width(), w.height()) == view.size => w,
                _ => Surface::untouched(view.size.0, view.size.1),
            };
            for i in 0..self.damage.len() {
                let region = self.damage[i];
                self.pass(list, fonts, &mut work, scale, Some(clear), Some(region), tracker.items());
                rf_trace::zone!("cpu.copy");
                target.copy_rect(&work, region);
            }
            self.work = Some(work);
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

    fn end_frame(&mut self, t0: std::time::Instant) {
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
    }

    /// Draw `list` into `target`: all of it, or with `region` only what can
    /// touch that box. `items`: the tracker's records of `list` (the box of
    /// every drawing command). `clear`: the color to start from; `None`
    /// draws over the target.
    #[allow(clippy::too_many_arguments)]
    fn pass(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: Option<u32>, region: Option<PixelRect>, items: &[Item]) {
        let mut pass = Pass {
            ctx: std::ptr::null_mut(),
            fonts,
            scale,
            // LCD text needs an opaque target
            lcd: clear.is_some_and(|c| c >> 24 == 0xFF),
            size: (target.width(), target.height()),
            transforms: Vec::new(),
            unmoved_grid: 0,
            states: Vec::new(),
            applied: 0,
            region,
            region_on: false,
            items,
            item: 0,
            skip_clips: self.skip_clips,
            round_clips: 0,
            glyphs: 0,
            commands: 0,
        };
        unsafe {
            if self.ctx.is_null() {
                self.ctx = fm::fm2d_create(std::ptr::null_mut());
                assert!(!self.ctx.is_null(), "out of memory");
            }
            let ctx = self.ctx;
            pass.ctx = ctx;
            fm::fm2d_set_target(ctx, target.raw());
            fm::fm2d_reset(ctx);
            // a small box is done sooner on this thread alone
            let threaded = !self.executor.is_null() && region.is_none_or(|r| r.area() >= THREADED_PIXELS);
            fm::fm2d_set_executor(ctx, if threaded { self.executor } else { std::ptr::null_mut() });
            fm::fm2d_set_deferred(ctx, 1);
            {
                rf_trace::zone!("cpu.record");
                match (clear, pass.region) {
                    (Some(clear), None) => fm::fm2d_clear(ctx, clear),
                    (Some(clear), Some(r)) => {
                        // what `fm2d_clear` does, for the box only
                        fm::fm2d_set_composite_op(ctx, fm::FM_OP_COPY);
                        fm::fm2d_set_fill_color(ctx, clear);
                        fm::fm2d_fill_rect(ctx, r.x0 as f32, r.y0 as f32, r.width() as f32, r.height() as f32);
                        fm::fm2d_set_composite_op(ctx, fm::FM_OP_SRC_OVER);
                    }
                    (None, _) => {}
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
            for cmd in cmds {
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
                        let rect = &at(rect);
                        let whole = *radius <= 0.0 && whole_pixels(rect, scale);
                        let Some(shape) = pass.begin_filling(whole, whole.then_some(rect)) else { continue };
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
                        if !pass.begin(false) {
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
                    Cmd::Glyphs { color, glyphs, render } => {
                        pass.glyphs += glyphs.len();
                        let content = Some(pass.items[pass.item].content);
                        // text from masks is images on whole pixels; outlines are shapes
                        let moved = pass.transforms.last().map(|t| crate::glyph::moved(glyphs, t, scale));
                        if !pass.begin(!matches!(moved, Some(None))) {
                            continue;
                        }
                        let run = |glyphs, offset, lcd| crate::fatmap_text::RunArgs { fonts, color: *color, glyphs, render, scale, lcd, size: pass.size, offset };
                        match &moved {
                            None => self.text.draw(ctx, content, &run(glyphs, (dx, dy), pass.lcd)),
                            // Only moved: still on the pixel grid. LCD text stays
                            // LCD when no transform around it turns, scales or
                            // animates (the GPU builder has the same rule).
                            Some(Some(moved)) => {
                                let lcd = pass.lcd && pass.unmoved_grid == pass.transforms.len();
                                self.text.draw(ctx, None, &run(moved, (0.0, 0.0), lcd))
                            }
                            Some(None) => {
                                let t = pass.transforms.last().expect("checked");
                                self.keep_paths.push(self.text.draw_outlines(ctx, fonts, *color, glyphs, t));
                                self.text.draw_color_transformed(ctx, fonts, *color, glyphs, t, scale, &mut self.keep_images);
                            }
                        }
                    }
                    Cmd::Path { path, transform, fill, stroke } => {
                        if !pass.begin(false) {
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
                        pass.states.push(State::Clip(rect, *radius, device));
                    }
                    Cmd::PopClip => pass.pop(true),
                    Cmd::PushTransform { transform: t, animating } => pass.push_transform([t[0], t[1], t[2], t[3], t[4] + dx, t[5] + dy], *animating),
                    Cmd::PopTransform => pass.pop(false),
                    // a render target without CPU pixels: only a GPU can show it
                    Cmd::Image { image, .. } if image.pixels.is_empty() => pass.item += 1,
                    Cmd::Image { rect, image, opacity } => {
                        let rect = &at(rect);
                        // pixel for pixel on whole pixels: a copy, exact under a clip
                        let copied = whole_pixels(rect, scale) && scale * (rect.width / image.width as f32) == 1.0 && scale * (rect.height / image.height as f32) == 1.0;
                        let Some(shape) = pass.begin_filling(copied, copied.then_some(rect)) else { continue };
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
                            fill_round(ctx, &clip, radius);
                            fm::fm2d_set_global_alpha(ctx, 1.0);
                            continue;
                        }
                        // the size on screen: the transform's axes say how much it scales
                        let (sx, sy) = pass.transforms.last().map_or((scale, scale), |t| (t[0].hypot(t[1]), t[2].hypot(t[3])));
                        let surface = entry.shown_at(image, rect.width * sx, rect.height * sy);
                        fm::fm2d_set_global_alpha(ctx, *opacity);
                        fm::fm2d_draw_image_scaled(ctx, surface, rect.x, rect.y, rect.width, rect.height);
                        fm::fm2d_set_global_alpha(ctx, 1.0);
                    }
                    Cmd::Shadow { rect, radius, blur, color } => {
                        // an image on whole pixels, unless a transform moves it
                        if !pass.begin(true) {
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
                        let key = (w, h, r.to_bits(), sigma.to_bits(), *color);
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
    /// The open clips and transforms. The canvas gets one only when a
    /// command needs it (`applied` of them, from the first, are on the
    /// canvas): a clip around nothing, or around commands that are all
    /// well inside it, costs nothing. For fatmap a round clip is a mask of
    /// the size of the target, so this is most of the time of a frame
    /// with many round clips.
    states: Vec<State>,
    applied: usize,
    skip_clips: bool,
    /// Round clips given to the canvas: each one is a mask.
    round_clips: usize,
    /// Draw only what can touch this box.
    region: Option<PixelRect>,
    /// The canvas is clipped to `region` now (on top of `applied`).
    region_on: bool,
    /// The tracker's record of every drawing command, and the next one.
    items: &'a [Item],
    item: usize,
    glyphs: usize,
    commands: usize,
}

impl Pass<'_> {
    /// Get the canvas ready for the next drawing command. False: the
    /// command draws nothing (its box is empty, or outside the box that is
    /// drawn): skip it.
    ///
    /// `exact`: fatmap draws the command pixel by pixel when no transform
    /// is open (a whole-pixel rectangle or an image on whole pixels), so
    /// it may be clipped to the box. Other commands are drawn whole.
    ///
    /// A clip is left out while every command so far is well inside it:
    /// such a command gets the same pixels with and without the clip.
    unsafe fn begin(&mut self, exact: bool) -> bool {
        unsafe { self.begin_filling(exact, None).is_some() }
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
    unsafe fn begin_filling(&mut self, exact: bool, fills: Option<&Rect>) -> Option<Option<(Rect, f32)>> {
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
            (Some(f), Some(State::Clip(rect, radius, Some(clip)))) if needed > self.applied && self.skip_clips && exact && clip.radius > 0.0 && self.transforms.is_empty() => {
                let covers = f.x * scale <= clip.x0.floor() && f.y * scale <= clip.y0.floor() && (f.x + f.width) * scale >= clip.x1.ceil() && (f.y + f.height) * scale >= clip.y1.ceil();
                covers.then_some((*rect, *radius))
            }
            _ => None,
        };
        unsafe {
            self.apply_states(if covered.is_some() { needed - 1 } else { needed });
            let Some(region) = self.region else { return Some(covered) };
            // a shape is drawn whole
            let clip = exact && covered.is_none() && self.transforms.is_empty();
            if clip && !self.region_on {
                let ctx = self.ctx;
                fm::fm2d_save(ctx);
                fm::fm2d_reset_transform(ctx);
                fm::fm2d_begin_path(ctx);
                fm::fm2d_rect(ctx, region.x0 as f32, region.y0 as f32, region.width() as f32, region.height() as f32);
                fm::fm2d_clip(ctx, fm::FM_FILL_NONZERO);
                // no transform is open: this is the transform of the saved state
                fm::fm2d_set_transform(ctx, self.scale, 0.0, 0.0, self.scale, 0.0, 0.0);
                self.region_on = true;
            } else if !clip {
                self.region_off();
            }
        }
        Some(covered)
    }

    unsafe fn region_off(&mut self) {
        if std::mem::take(&mut self.region_on) {
            unsafe { fm::fm2d_restore(self.ctx) };
        }
    }

    /// Give the canvas the first `count` clips and transforms.
    unsafe fn apply_states(&mut self, count: usize) {
        if self.applied >= count {
            return;
        }
        let ctx = self.ctx;
        unsafe {
            self.region_off();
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
        self.states.push(State::Transform(t));
    }

    /// Close the innermost clip (`clip`) or transform. A pop without its
    /// push does nothing.
    unsafe fn pop(&mut self, clip: bool) {
        match self.states.last() {
            Some(State::Clip(..)) if clip => {}
            Some(State::Transform(_)) if !clip => {
                self.transforms.pop();
                self.unmoved_grid = self.unmoved_grid.min(self.transforms.len());
            }
            _ => return,
        }
        if self.applied == self.states.len() {
            unsafe {
                self.region_off();
                fm::fm2d_restore(self.ctx);
            }
            self.applied -= 1;
        }
        self.states.pop();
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

/// (width, height, radius bits, sigma bits, color) of a shadow image.
type ShadowKey = (u32, u32, u32, u32, u32);

/// A shadow image: `color` times the blurred box, premultiplied.
fn shadow_image(w: u32, h: u32, reach: f32, radius: f32, sigma: f32, color: u32) -> Surface {
    let mut s = Surface::new(w.max(1), h.max(1));
    let rect = [reach, reach, w as f32 - reach, h as f32 - reach];
    let ca = (color >> 24) as f32 / 255.0;
    let (pixels, stride) = s.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            let a = crate::shadow::alpha(x as f32 + 0.5, y as f32 + 0.5, rect, radius, sigma) * ca;
            let ch = |shift: u32| (((color >> shift) & 0xFF) as f32 * a).round() as u32;
            pixels[(y * stride + x) as usize] = (((a * 255.0).round() as u32) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0);
        }
    }
    s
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
