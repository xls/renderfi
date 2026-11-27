//! fatmap backend: the display list on the CPU, multithreaded and deterministic.

use crate::{Cmd, DisplayList, Fill, FillRule, LineCap, LineJoin, Paint, PathVerb, Rect, Spread, StrokeStyle, Transform};
use fatmap_sys as fm;
use rf_text::{FontCollection, OutlineSink};
use std::collections::HashMap;
use std::ffi::CString;
use std::path::Path;

/// An owned ARGB32 (premultiplied) pixel buffer.
pub struct Surface {
    raw: *mut fm::fm_surface,
}

// The surface is plain memory owned by this value.
unsafe impl Send for Surface {}

impl Surface {
    pub fn new(width: u32, height: u32) -> Surface {
        assert!(width > 0 && height > 0 && width <= 32767 && height <= 32767, "surface size out of range");
        unsafe { fm::fm_init() };
        let raw = unsafe { fm::fm_surface_create(width as i32, height as i32, fm::FM_FORMAT_ARGB32) };
        assert!(!raw.is_null(), "out of memory");
        Surface { raw }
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
pub struct FatmapRenderer {
    executor: *mut fm::fm_executor,
    /// Glyph masks (see `crate::glyph`).
    text: crate::fatmap_text::TextCache,
    /// Vector paths by `Path::id`, with the frame they were last used in.
    paths: HashMap<u64, (Path2D, u64)>,
    /// Shadow images, with the frame they were last used in.
    shadows: HashMap<ShadowKey, (Surface, u64)>,
    /// App images by id.
    images: HashMap<u64, CachedImage>,
    frame: u64,
    stats: RenderStats,
}

unsafe impl Send for FatmapRenderer {}

/// The pixels of an app image as fatmap draws them.
struct CachedImage {
    version: u64,
    surface: Surface,
    /// Smaller copies (`crate::mip`), made when the image is first shown
    /// that small: the image halved once, twice, and so on.
    levels: Vec<Surface>,
    /// The frame that drew it last.
    used: u64,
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
    pub micros: u128,
}

impl FatmapRenderer {
    /// `threads`: 0 = one per CPU core, 1 = render on the calling thread.
    pub fn new(threads: u32) -> FatmapRenderer {
        unsafe { fm::fm_init() };
        let executor = if threads == 1 { std::ptr::null_mut() } else { unsafe { fm::fm_executor_create(threads as i32) } };
        FatmapRenderer {
            executor,
            text: Default::default(),
            paths: HashMap::new(),
            shadows: HashMap::new(),
            images: HashMap::new(),
            frame: 0,
            stats: RenderStats::default(),
        }
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    /// Render `list` into `target`. `scale` = device pixels per logical pixel.
    pub fn render(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: u32) {
        self.render_pass(list, fonts, target, scale, Some(clear));
    }

    /// Render `list` on top of what `target` shows (an overlay): nothing is
    /// cleared. Text is drawn gray, the target may not be opaque.
    pub fn render_over(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32) {
        self.render_pass(list, fonts, target, scale, None);
    }

    fn render_pass(&mut self, list: &DisplayList, fonts: &FontCollection, target: &mut Surface, scale: f32, clear: Option<u32>) {
        let t0 = std::time::Instant::now();
        rf_trace::zone!("cpu.render");
        self.frame += 1;
        self.text.begin_frame();
        let mut pass = Pass {
            ctx: std::ptr::null_mut(),
            fonts,
            scale,
            // LCD text needs an opaque target
            lcd: clear.is_some_and(|c| c >> 24 == 0xFF),
            size: (target.width(), target.height()),
            keep_paths: Vec::new(),
            keep_images: Vec::new(),
            keep_paints: KeptPaints::new(),
            transforms: Vec::new(),
            unmoved_grid: 0,
            glyphs: 0,
            commands: 0,
        };
        unsafe {
            let ctx = fm::fm2d_create(target.raw());
            pass.ctx = ctx;
            if !self.executor.is_null() {
                fm::fm2d_set_executor(ctx, self.executor);
                fm::fm2d_set_deferred(ctx, 1);
            }
            if let Some(clear) = clear {
                fm::fm2d_clear(ctx, clear);
            }
            fm::fm2d_set_transform(ctx, scale, 0.0, 0.0, scale, 0.0, 0.0);
            self.draw(&mut pass, &list.cmds, (0.0, 0.0));
            fm::fm2d_flush(ctx);
            fm::fm2d_destroy(ctx);
            for p in pass.keep_paints.drain(..) {
                fm::fm2d_paint_release(p);
            }
        }
        let (commands, glyphs) = (pass.commands, pass.glyphs);
        drop(pass);
        // forget paths not drawn for a while (their owners were dropped or hidden)
        if self.paths.len() > 256 {
            let keep_after = self.frame.saturating_sub(120);
            self.paths.retain(|_, (_, used)| *used >= keep_after);
        }
        // forget images not drawn for a while
        let keep_after = self.frame.saturating_sub(120);
        self.images.retain(|_, image| image.used >= keep_after);
        if self.shadows.len() > 64 {
            let keep_after = self.frame.saturating_sub(120);
            self.shadows.retain(|_, (_, used)| *used >= keep_after);
        }
        rf_trace::counter!("glyphs", glyphs);
        self.stats = RenderStats { commands, glyphs, cached_glyphs: self.text.len(), micros: t0.elapsed().as_micros() };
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
                        if pass.transforms.is_empty() {
                            self.draw(pass, &list.cmds, (dx + o.0, dy + o.1));
                        } else {
                            // inside a transform the offset is one more transform
                            let t = [1.0, 0.0, 0.0, 1.0, o.0, o.1];
                            fm::fm2d_save(ctx);
                            fm::fm2d_transform(ctx, t[0], t[1], t[2], t[3], t[4], t[5]);
                            let outer = *pass.transforms.last().expect("not empty");
                            if pass.unmoved_grid == pass.transforms.len() {
                                pass.unmoved_grid += 1;
                            }
                            pass.transforms.push(crate::mul(&outer, &t));
                            self.draw(pass, &list.cmds, (0.0, 0.0));
                            pass.transforms.pop();
                            pass.unmoved_grid = pass.unmoved_grid.min(pass.transforms.len());
                            fm::fm2d_restore(ctx);
                        }
                    }
                    Cmd::Rect { rect, radius, fill } => {
                        let rect = &at(rect);
                        match *fill {
                            Fill::Solid(c) => fm::fm2d_set_fill_color(ctx, c),
                            Fill::VerticalGradient(a, b) => {
                                let p = fm::fm2d_paint_linear(0.0, rect.y, 0.0, rect.y + rect.height);
                                fm::fm2d_paint_add_stop(p, 0.0, a);
                                fm::fm2d_paint_add_stop(p, 1.0, b);
                                fm::fm2d_set_fill_paint(ctx, p);
                                pass.keep_paints.push(p);
                            }
                        }
                        if *radius <= 0.0 {
                            fm::fm2d_fill_rect(ctx, rect.x, rect.y, rect.width, rect.height);
                        } else {
                            fm::fm2d_begin_path(ctx);
                            let r = clamp_radius(rect, *radius);
                            fm::fm2d_round_rect(ctx, rect.x, rect.y, rect.width, rect.height, &r, 1);
                            fm::fm2d_fill(ctx, fm::FM_FILL_NONZERO);
                        }
                    }
                    Cmd::Border { rect, radius, width, color } => {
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
                        pass.keep_paths.push(p);
                    }
                    Cmd::Glyphs { color, glyphs, render } => {
                        match pass.transforms.last() {
                            None => self.text.draw(ctx, fonts, *color, glyphs, render, scale, pass.lcd, pass.size, (dx, dy), &mut pass.keep_images),
                            Some(t) => match crate::glyph::moved(glyphs, t, scale) {
                                // Only moved: still on the pixel grid. LCD text stays
                                // LCD when no transform around it turns, scales or
                                // animates (the GPU builder has the same rule).
                                Some(moved) => {
                                    let lcd = pass.lcd && pass.unmoved_grid == pass.transforms.len();
                                    self.text.draw(ctx, fonts, *color, &moved, render, scale, lcd, pass.size, (0.0, 0.0), &mut pass.keep_images)
                                }
                                None => {
                                    pass.keep_paths.push(self.text.draw_outlines(ctx, fonts, *color, glyphs, t));
                                    self.text.draw_color_transformed(ctx, fonts, *color, glyphs, t, scale, &mut pass.keep_images);
                                }
                            },
                        }
                        pass.glyphs += glyphs.len();
                    }
                    Cmd::Path { path, transform, fill, stroke } => {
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
                        draw_path(ctx, &entry.0, &t, fill.as_ref(), stroke.as_ref(), &mut pass.keep_paints);
                    }
                    Cmd::PushClip { rect, radius } => {
                        let rect = &at(rect);
                        fm::fm2d_save(ctx);
                        fm::fm2d_begin_path(ctx);
                        if *radius > 0.0 {
                            let r = clamp_radius(rect, *radius);
                            fm::fm2d_round_rect(ctx, rect.x, rect.y, rect.width, rect.height, &r, 1);
                        } else {
                            fm::fm2d_rect(ctx, rect.x, rect.y, rect.width, rect.height);
                        }
                        fm::fm2d_clip(ctx, fm::FM_FILL_NONZERO);
                    }
                    Cmd::PopClip => fm::fm2d_restore(ctx),
                    Cmd::PushTransform { transform: t, animating } => {
                        let t = [t[0], t[1], t[2], t[3], t[4] + dx, t[5] + dy];
                        fm::fm2d_save(ctx);
                        fm::fm2d_transform(ctx, t[0], t[1], t[2], t[3], t[4], t[5]);
                        let outer = pass.transforms.last().copied().unwrap_or([scale, 0.0, 0.0, scale, 0.0, 0.0]);
                        if pass.unmoved_grid == pass.transforms.len() && crate::only_moves(&t) && !animating {
                            pass.unmoved_grid += 1;
                        }
                        pass.transforms.push(crate::mul(&outer, &t));
                    }
                    Cmd::PopTransform => {
                        if pass.transforms.pop().is_some() {
                            pass.unmoved_grid = pass.unmoved_grid.min(pass.transforms.len());
                            fm::fm2d_restore(ctx);
                        }
                    }
                    // a render target without CPU pixels: only a GPU can show it
                    Cmd::Image { image, .. } if image.pixels.is_empty() => {}
                    Cmd::Image { rect, image, opacity } => {
                        let rect = &at(rect);
                        let frame = self.frame;
                        let entry = self.images.entry(image.id()).or_insert_with(|| CachedImage { version: 0, surface: Surface::new(1, 1), levels: Vec::new(), used: frame });
                        if entry.version != image.version() {
                            // new pixels
                            (entry.surface, entry.version) = (surface_of(image.width, image.height, &image.pixels), image.version());
                            entry.levels.clear();
                        }
                        entry.used = frame;
                        // the size on screen: the transform's axes say how much it scales
                        let (sx, sy) = pass.transforms.last().map_or((scale, scale), |t| (t[0].hypot(t[1]), t[2].hypot(t[3])));
                        let surface = entry.shown_at(image, rect.width * sx, rect.height * sy);
                        fm::fm2d_set_global_alpha(ctx, *opacity);
                        fm::fm2d_draw_image_scaled(ctx, surface, rect.x, rect.y, rect.width, rect.height);
                        fm::fm2d_set_global_alpha(ctx, 1.0);
                    }
                    Cmd::Shadow { rect, radius, blur, color } => {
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
                        let entry = self.shadows.entry(key).or_insert_with(|| (shadow_image(w, h, reach, r, sigma, *color), frame));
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

/// What drawing one display list needs besides the renderer's caches.
struct Pass<'a> {
    ctx: *mut fm::fm2d_ctx,
    fonts: &'a FontCollection,
    scale: f32,
    /// LCD text can be drawn (the target is opaque).
    lcd: bool,
    size: (u32, u32),
    // paths, images and paints referenced by deferred commands stay alive until the flush
    keep_paths: Vec<Path2D>,
    keep_images: Vec<Surface>,
    keep_paints: KeptPaints,
    /// The open `PushTransform`s: logical pixels inside each one to device
    /// pixels. Empty for nearly every command.
    transforms: Vec<Transform>,
    /// How many of `transforms`, counted from the first, only move and do
    /// not animate: inside them the pixel grid is still the screen's.
    unmoved_grid: usize,
    glyphs: usize,
    commands: usize,
}

impl Drop for FatmapRenderer {
    fn drop(&mut self) {
        if !self.executor.is_null() {
            unsafe { fm::fm_executor_destroy(self.executor) }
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
