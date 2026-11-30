//! Text on the CPU backend.
//!
//! The glyph pixels come from `crate::glyph`, the same as on the GPU
//! backends. One line of a run is blended into an image (or two, for LCD
//! text) that fatmap then draws, so clips and the order of the display list
//! work as for everything else. The images are kept: a run that shows the
//! same glyphs at the same place in the next frame is not blended again,
//! and no memory is allocated for it.
//!
//! Text inside a transform is not drawn from masks: its outlines are filled
//! through the transform, exact and gray, with no hinting (`draw_outlines`).
//!
//! LCD text blends each color channel with its own coverage:
//! `target * (1 - alpha * coverage) + color * alpha * coverage`. fatmap has
//! no such blend, but it is a multiply by the first term followed by an add
//! of the second, and fatmap has both.

use crate::damage::{Hash128, PixelRect};
use crate::fatmap::{Path2D, PathSink, Surface};
use crate::{GlyphInstance, Transform};
use crate::color_glyph::{self, ColorGlyphKey};
use crate::glyph::{self, GlyphKey, GlyphMask, GlyphRun, TextRender, coverage_gamma, gamma_table};
use fatmap_sys as fm;
use rf_text::{FontCollection, FontId, GlyphId};
use rf_util::FastMap;

/// A glyph larger than this (pixels) is not drawn.
const MAX_GLYPH: u32 = 4096;
/// Drop all masks when they use more bytes than this.
const BUDGET: usize = 64 << 20;
/// Line images may use this many bytes. Above it only the runs of the
/// last frame stay. (The runs a frame draws always stay, however many
/// they are: the budget is for the ones that are not shown any more.
/// Text that moves in every frame leaves one such run per frame, so a
/// big budget is memory for nothing: with 128 MB, 500 moving cards held
/// 210 MB.)
const RUN_BUDGET: usize = 32 << 20;
const MAX_RUNS: usize = 1 << 16;

/// A glyph of a line: the device position of its mask and the mask's index
/// (with `COLOR` for a colour glyph: its mask holds premultiplied pixels).
type Placed = (i32, i32, u32);
const COLOR: u32 = 1 << 31;

/// The glyph masks of the CPU backend.
#[derive(Default)]
pub(crate) struct TextCache {
    /// Index into `masks`. `None`: the glyph has no pixels.
    index: FastMap<GlyphKey, Option<u32>>,
    /// The same for colour glyphs (emoji). Their masks are in `masks` too.
    color_index: FastMap<ColorGlyphKey, Option<u32>>,
    masks: Vec<GlyphMask>,
    bytes: usize,
    /// Scratch: the glyphs of one line.
    line: Vec<Placed>,
    /// Outlines in font units (y up) for text inside a transform. `None`:
    /// the glyph has no outline.
    outlines: FastMap<(FontId, GlyphId), Option<Path2D>>,
    /// The runs of the last frames, by what they show and where: text that
    /// stays is blended once, not in every frame.
    runs: FastMap<Hash128, Run>,
    run_bytes: usize,
    frame: u64,
}

/// A run of glyphs (`Cmd::Glyphs`) as it is drawn.
struct Run {
    /// The device pixels it touches, inside the target.
    bounds: PixelRect,
    lines: Vec<Line>,
    /// `lines` are made. A run that was only measured has none yet.
    built: bool,
    /// The frame that asked for it last.
    used: u64,
    /// The bytes of the line images.
    bytes: usize,
}

/// One line of a run: its images (one, or two for LCD text) with the way
/// each is blended, and the device pixel of their top left corner.
struct Line {
    x: i32,
    y: i32,
    images: [Option<(Surface, i32)>; 2],
}

/// What decides the pixels of a run drawn from masks.
pub(crate) struct RunArgs<'a> {
    pub fonts: &'a FontCollection,
    pub color: u32,
    pub glyphs: &'a [GlyphInstance],
    pub render: &'a TextRender,
    pub scale: f32,
    /// The target is opaque, so LCD text can be drawn as such.
    pub lcd: bool,
    /// The target in pixels.
    pub size: (u32, u32),
    /// Added to the place of every glyph (logical pixels).
    pub offset: (f32, f32),
}

fn div255(v: u32) -> u32 {
    (v + 127) / 255
}

/// Straight 0xAARRGGBB times `coverage` (0..=255), premultiplied.
fn premultiplied(color: u32, coverage: u32) -> u32 {
    let a = div255((color >> 24) * coverage);
    let channel = |shift: u32| div255(((color >> shift) & 0xFF) * a) << shift;
    a << 24 | channel(16) | channel(8) | channel(0)
}

impl TextCache {
    pub fn len(&self) -> usize {
        self.masks.len()
    }

    /// For memory reports: (mask bytes, masks), (line image bytes, runs).
    pub fn memory(&self) -> ((usize, usize), (usize, usize)) {
        ((self.bytes, self.masks.len()), (self.run_bytes, self.runs.len()))
    }

    pub fn clear(&mut self) {
        self.clear_masks();
        self.runs.clear();
        self.run_bytes = 0;
    }

    /// Drop the glyph masks. The line images made from them stay.
    fn clear_masks(&mut self) {
        self.index.clear();
        self.color_index.clear();
        self.masks.clear();
        self.bytes = 0;
        self.outlines.clear();
    }

    /// Call once per frame, before anything is drawn: keeps the caches
    /// within their budgets.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        if self.bytes > BUDGET {
            self.clear_masks();
        }
        // runs that are not shown any more: at once when memory is short,
        // else after a while (text that comes back soon is still there)
        let over = self.run_bytes > RUN_BUDGET || self.runs.len() > MAX_RUNS;
        if over || self.frame.is_multiple_of(64) {
            let keep_after = self.frame.saturating_sub(if over { 1 } else { 120 });
            self.runs.retain(|_, r| r.used >= keep_after);
            self.run_bytes = self.runs.values().map(|r| r.bytes).sum();
        }
    }

    fn mask(&mut self, key: GlyphKey, fonts: &FontCollection) -> Option<u32> {
        if let Some(i) = self.index.get(&key) {
            return *i;
        }
        let i = glyph::rasterize(fonts, &key, MAX_GLYPH).map(|m| {
            self.bytes += m.pixels.len() * 4;
            self.masks.push(m);
            self.masks.len() as u32 - 1
        });
        self.index.insert(key, i);
        i
    }

    #[inline(never)]
    fn color_mask(&mut self, key: ColorGlyphKey, fonts: &FontCollection) -> Option<u32> {
        if let Some(i) = self.color_index.get(&key) {
            return *i;
        }
        let i = color_glyph::rasterize(fonts, &key, MAX_GLYPH).map(|m| {
            self.bytes += m.pixels.len() * 4;
            self.masks.push(m);
            self.masks.len() as u32 - 1
        });
        self.color_index.insert(key, i);
        i
    }

    /// The run of `a` as it is kept: with its box, and with its line images
    /// when `images` is set. `line` and the masks are used as scratch.
    fn build(&mut self, a: &RunArgs, images: bool) -> Run {
        rf_trace::zone!("cpu.text");
        let gamma = gamma_table(coverage_gamma(a.color, a.render.contrast));
        let mut line = std::mem::take(&mut self.line);
        let mut placer = GlyphRun::new(a.render, a.scale, a.lcd).with_offset(a.offset);
        let is_lcd = placer.is_lcd();
        let mut run = Run { bounds: PixelRect::EMPTY, lines: Vec::new(), built: images, used: self.frame, bytes: 0 };
        let mut rest = a.glyphs;
        while let Some(first) = rest.first() {
            // one image per line: the glyphs on one pixel row
            let row = placer.place(first).1[1];
            let mut bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
            let mut count = 0;
            line.clear();
            for g in rest {
                let (key, [x, y]) = placer.place(g);
                if y != row {
                    break;
                }
                count += 1;
                // a colour glyph has its own key, and sits on whole pixels
                // (placed by itself: the run's offset is added here)
                let (i, x) = if g.font.is_color() {
                    let moved = GlyphInstance { x: g.x + a.offset.0, y: g.y + a.offset.1, ..*g };
                    let (key, at) = color_glyph::place(a.fonts, &moved, a.scale, a.color);
                    (self.color_mask(key, a.fonts).map(|i| i | COLOR), at[0])
                } else {
                    (self.mask(key, a.fonts), x)
                };
                let Some(i) = i else { continue };
                let m = &self.masks[(i & !COLOR) as usize];
                let (x, y) = (x + m.offset[0], y + m.offset[1]);
                let b = &mut bounds;
                *b = [b[0].min(x), b[1].min(y), b[2].max(x + m.width as i32), b[3].max(y + m.height as i32)];
                line.push((x, y, i));
            }
            rest = &rest[count..];
            // only the part inside the target
            let b = [bounds[0].max(0), bounds[1].max(0), bounds[2].min(a.size.0 as i32), bounds[3].min(a.size.1 as i32)];
            if b[2] <= b[0] || b[3] <= b[1] {
                continue;
            }
            run.bounds = run.bounds.union(&PixelRect::new(b[0], b[1], b[2], b[3]));
            if images {
                let images = if is_lcd { self.blend_lcd(&line, b, a.color, &gamma) } else { [Some((self.blend_gray(&line, b, a.color, &gamma), fm::FM_OP_SRC_OVER)), None] };
                run.bytes += images.iter().flatten().map(|(s, _)| s.bytes()).sum::<usize>();
                run.lines.push(Line { x: b[0], y: b[1], images });
            }
        }
        self.line = line;
        run
    }

    /// The kept run of `a`, made now if it is new. `content`:
    /// `damage::hash_glyphs` of the run, when the caller has it.
    fn run(&mut self, content: Option<Hash128>, a: &RunArgs, images: bool) -> &Run {
        let content = content.unwrap_or_else(|| crate::damage::hash_glyphs(a.color, a.glyphs, a.render));
        let mut key = Hash128::seed(20).with(content);
        key.f32s(a.offset.0, a.offset.1);
        key.u32s(a.scale.to_bits(), a.lcd as u32);
        key.u32s(a.size.0, a.size.1);
        if !self.runs.get(&key).is_some_and(|r| r.built || !images) {
            let run = self.build(a, images);
            self.run_bytes += run.bytes;
            if let Some(old) = self.runs.insert(key, run) {
                self.run_bytes -= old.bytes;
            }
        }
        let frame = self.frame;
        let run = self.runs.get_mut(&key).expect("made above");
        run.used = frame;
        run
    }

    /// The device pixels the run of `a` touches (inside the target).
    pub fn bounds(&mut self, content: Option<Hash128>, a: &RunArgs) -> PixelRect {
        self.run(content, a, false).bounds
    }

    /// Draw the run of `a`: one image per line (two for LCD text), kept
    /// for the next frames. The images are drawn on whole pixels with no
    /// transform.
    ///
    /// # Safety
    /// `ctx` must be a live fatmap canvas. The kept images must live until
    /// it is flushed: no `begin_frame` before that.
    pub unsafe fn draw(&mut self, ctx: *mut fm::fm2d_ctx, content: Option<Hash128>, a: &RunArgs) {
        let run = self.run(content, a, true);
        if run.lines.is_empty() {
            return;
        }
        unsafe {
            fm::fm2d_save(ctx);
            fm::fm2d_reset_transform(ctx);
            for line in &run.lines {
                for (image, op) in line.images.iter().flatten() {
                    fm::fm2d_set_composite_op(ctx, *op);
                    fm::fm2d_draw_image(ctx, image.raw_const(), line.x as f32, line.y as f32);
                }
            }
            fm::fm2d_restore(ctx);
        }
    }

    /// Fill the outlines of a run through the canvas transform: text inside
    /// a CSS transform. `device` maps the run's pixels to device pixels. The
    /// path that is returned must live until the canvas is flushed.
    ///
    /// # Safety
    /// `ctx` must be a live fatmap canvas.
    pub unsafe fn draw_outlines(&mut self, ctx: *mut fm::fm2d_ctx, fonts: &FontCollection, color: u32, glyphs: &[GlyphInstance], device: &Transform) -> Path2D {
        let run = Path2D::new();
        let t = device;
        for g in glyphs {
            if g.font.is_color() {
                continue; // drawn by `draw_color_transformed`
            }
            let Some(font) = fonts.get(g.font) else { continue };
            let entry = self.outlines.entry((g.font, g.glyph)).or_insert_with(|| {
                let p = Path2D::new();
                fonts.outline(g.font, g.glyph, &rf_text::Fit::default(), &mut PathSink(&p)).then_some(p)
            });
            let Some(outline) = entry else { continue };
            let k = g.size / font.metrics().units_per_em.max(1) as f32;
            // an upright baseline sits on a pixel row; a rotated one has none
            let y = if crate::is_axis_aligned(t) && t[3] != 0.0 { ((t[3] * g.y + t[5]).round() - t[5]) / t[3] } else { g.y };
            let m = fm::fm_affine { a: k, b: 0.0, c: 0.0, d: -k, e: g.x, f: y };
            unsafe { fm::fm2d_path_add_path(run.raw(), outline.raw(), &m) };
        }
        unsafe {
            fm::fm2d_set_fill_color(ctx, color);
            fm::fm2d_fill_path(ctx, run.raw(), fm::FM_FILL_NONZERO);
        }
        run
    }

    /// The colour glyphs of a run inside a transform that turns or scales:
    /// the upright pixels of each glyph, drawn through the transform (what
    /// the GPU backends do too). `device` maps the run's pixels to device
    /// pixels. The images this makes are added to `keep`.
    ///
    /// # Safety
    /// `ctx` must be a live fatmap canvas.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn draw_color_transformed(
        &mut self,
        ctx: *mut fm::fm2d_ctx,
        fonts: &FontCollection,
        color: u32,
        glyphs: &[GlyphInstance],
        device: &Transform,
        scale: f32,
        keep: &mut Vec<Surface>,
    ) {
        let t = device;
        for g in glyphs.iter().filter(|g| g.font.is_color()) {
            let (key, [x, y]) = color_glyph::place(fonts, g, scale, color);
            let Some(i) = self.color_mask(key, fonts) else { continue };
            let m = &self.masks[i as usize];
            let mut image = Surface::new(m.width, m.height);
            let (pixels, stride) = image.pixels_mut();
            for (row, src) in m.pixels.chunks(m.width as usize).enumerate() {
                pixels[row * stride as usize..][..src.len()].copy_from_slice(src);
            }
            unsafe {
                fm::fm2d_save(ctx);
                // the image's pixels are the run's pixels times `scale`
                fm::fm2d_set_transform(ctx, t[0] / scale, t[1] / scale, t[2] / scale, t[3] / scale, t[4], t[5]);
                fm::fm2d_draw_image(ctx, image.raw_const(), (x + m.offset[0]) as f32, (y + m.offset[1]) as f32);
                fm::fm2d_restore(ctx);
            }
            keep.push(image);
        }
    }

    /// Call `pixel(target index, mask pixel, is a colour glyph)` for every
    /// pixel of the line's glyphs inside `b`. The target is `b` wide, rows
    /// `stride` apart.
    fn each_pixel(&self, line: &[Placed], b: [i32; 4], stride: usize, mut pixel: impl FnMut(usize, u32, bool)) {
        for &(x, y, i) in line {
            let colored = i & COLOR != 0;
            let m = &self.masks[(i & !COLOR) as usize];
            let (x0, x1) = (x.max(b[0]), (x + m.width as i32).min(b[2]));
            for ty in y.max(b[1])..(y + m.height as i32).min(b[3]) {
                let from = (ty - y) as usize * m.width as usize;
                let to = (ty - b[1]) as usize * stride;
                for tx in x0..x1 {
                    pixel(to + (tx - b[0]) as usize, m.pixels[from + (tx - x) as usize], colored);
                }
            }
        }
    }

    /// The line in its color, premultiplied: drawn with source-over.
    fn blend_gray(&self, line: &[Placed], b: [i32; 4], color: u32, gamma: &[u8; 256]) -> Surface {
        let mut image = Surface::new((b[2] - b[0]) as u32, (b[3] - b[1]) as u32);
        image.clear(0);
        let mut table = [0u32; 256];
        for (coverage, v) in table.iter_mut().enumerate() {
            *v = premultiplied(color, gamma[coverage] as u32);
        }
        let (pixels, stride) = image.pixels_mut();
        self.each_pixel(line, b, stride as usize, |at, mask, colored| {
            // a colour glyph brings its own pixels
            let src = if colored { mask } else { table[(mask >> 24) as usize] };
            let dst = pixels[at];
            // glyphs that overlap: the second one goes over the first
            let keep = 255 - (src >> 24);
            let over = |shift: u32| (((src >> shift) & 0xFF) + div255(((dst >> shift) & 0xFF) * keep)) << shift;
            pixels[at] = if dst == 0 { src } else { over(24) | over(16) | over(8) | over(0) };
        });
        image
    }

    /// The line as two images: what is left of the target per channel
    /// (multiply), then the color to add.
    fn blend_lcd(&self, line: &[Placed], b: [i32; 4], color: u32, gamma: &[u8; 256]) -> [Option<(Surface, i32)>; 2] {
        let (w, h) = ((b[2] - b[0]) as u32, (b[3] - b[1]) as u32);
        let (mut left, mut add) = (Surface::new(w, h), Surface::new(w, h));
        left.clear(0xFFFF_FFFF);
        add.clear(0);
        let alpha = color >> 24;
        let (left_px, stride) = left.pixels_mut();
        let (add_px, _) = add.pixels_mut();
        self.each_pixel(line, b, stride as usize, |at, mask, colored| {
            if colored {
                // a colour glyph goes over what is there, the same for each channel
                let keep = 255 - (mask >> 24);
                let (mut l, mut a) = (0xFF00_0000, 0);
                for shift in [16, 8, 0] {
                    l |= div255(((left_px[at] >> shift) & 0xFF) * keep) << shift;
                    a |= (div255(((add_px[at] >> shift) & 0xFF) * keep) + ((mask >> shift) & 0xFF)).min(255) << shift;
                }
                left_px[at] = l;
                add_px[at] = a | (a >> 16).max((a >> 8) & 0xFF).max(a & 0xFF) << 24;
                return;
            }
            if mask & 0x00FF_FFFF == 0 {
                return;
            }
            let (mut l, mut a, mut most) = (0xFF00_0000, 0, 0);
            for shift in [16, 8, 0] {
                let covered = div255(alpha * gamma[((mask >> shift) & 0xFF) as usize] as u32);
                let keep = 255 - covered;
                let added = div255(((add_px[at] >> shift) & 0xFF) * keep) + div255(((color >> shift) & 0xFF) * covered);
                l |= div255(((left_px[at] >> shift) & 0xFF) * keep) << shift;
                a |= added << shift;
                most = most.max(added);
            }
            left_px[at] = l;
            // a premultiplied pixel needs an alpha that is at least each channel
            add_px[at] = a | most << 24;
        });
        [Some((left, fm::FM_OP_MULTIPLY)), Some((add, fm::FM_OP_LIGHTER))]
    }
}
