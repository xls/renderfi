//! rf-render: the display list every backend consumes, and the fatmap CPU backend.
//!
//! The display list is plain data in logical pixels. Backends map it to their
//! API: fatmap draws it directly (multithreaded, deterministic); GPU backends
//! (Vulkan / Metal / D3D12, later) will batch rects into instanced quads and
//! glyphs into atlas draws.

pub mod camera;
pub mod color_glyph;
pub mod damage;
#[cfg(test)]
mod damage_tests;
#[cfg(not(target_arch = "wasm32"))]
mod fatmap;
#[cfg(not(target_arch = "wasm32"))]
mod fatmap_text;
#[cfg(any(target_arch = "wasm32", test))]
mod raster;
pub mod glyph;
pub mod gpu;
pub mod mesh3d;
pub mod mip;
pub mod scene3d;
pub mod shadow;
pub mod soft3d;
pub mod svg;

pub use damage::{DamageTracker, PixelRect};
#[cfg(not(target_arch = "wasm32"))]
pub use fatmap::{FatmapRenderer, Surface, cpu_info, surfaces_created};
#[cfg(target_arch = "wasm32")]
pub use raster::{Surface, surfaces_created};

/// The CPU drawing that makes the sprites of the GPU builder (glyphs and
/// paths): fatmap, or the rasterizer in Rust where fatmap is not built
/// (the web).
mod cpu {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) use crate::fatmap::{Path2D, PathSink, build_path, clamp_radius, rasterize_path};
    #[cfg(target_arch = "wasm32")]
    pub(crate) use crate::raster::{Path2D, PathSink, build_path, clamp_radius, rasterize_path};
}

/// FNV-1a over rows of pixels: the fingerprint of a surface.
pub(crate) fn hash_rows<'a>(rows: impl Iterator<Item = &'a [u32]>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for row in rows {
        for &p in row {
            h ^= p as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    h
}
pub use glyph::{Smoothing, SubpixelOrder, TextRender};

/// A tool's picture drawn over a frame (the profiler's overlay), from a UI
/// of its own. The backends draw it after the frame's list and do its work
/// on the tool's trace lane, so it does not count as the app's.
pub struct Overlay<'a> {
    pub list: &'a DisplayList,
    /// Where the CPU work of drawing it is recorded (`rf_trace::Lane::enter`).
    pub lane: &'a mut rf_trace::Lane,
}

use rf_text::{FontId, GlyphId};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect { x, y, width, height }
    }
    pub fn is_empty(&self) -> bool {
        !(self.width > 0.0 && self.height > 0.0)
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.width).min(o.x + o.width);
        let y1 = (self.y + self.height).min(o.y + o.height);
        Rect { x: x0, y: y0, width: (x1 - x0).max(0.0), height: (y1 - y0).max(0.0) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// Straight alpha 0xAARRGGBB.
    Solid(u32),
    /// Top to bottom.
    VerticalGradient(u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInstance {
    pub font: FontId,
    pub glyph: GlyphId,
    /// Pen position on the baseline, logical pixels.
    pub x: f32,
    pub y: f32,
    /// Pixels per em.
    pub size: f32,
}

/// One path command, absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathVerb {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// An immutable path. The id lets backends cache their converted form
/// (fatmap flattens it once; GPU backends tessellate or rasterize it once).
#[derive(Debug, PartialEq)]
pub struct Path {
    id: u64,
    pub verbs: Vec<PathVerb>,
    volatile: bool,
}

impl Path {
    pub fn new(verbs: Vec<PathVerb>) -> Path {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Path { id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed), verbs, volatile: false }
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    /// A path the app replaces often (a live curve, a waveform): backends
    /// draw it each frame and do not keep it, so it fills no caches.
    pub fn set_volatile(&mut self, volatile: bool) {
        self.volatile = volatile;
    }
    pub fn is_volatile(&self) -> bool {
        self.volatile
    }
}

/// Pixels the app provides (a 3D view, a photo, a video frame).
/// Premultiplied 0xAARRGGBB, `width * height` pixels, rows top to bottom.
/// Backends cache an image by (`id`, `version`): updating it (`next`) keeps
/// the id and bumps the version, so only changed images are uploaded again.
///
/// An image can also stand for a **render target** ([`Image::target`]): a
/// texture the GPU backend owns and fills (a 3D view, UI drawn to a texture).
/// It is drawn like any other image. See [`gpu::RenderTargets`].
#[derive(Debug, PartialEq)]
pub struct Image {
    id: u64,
    version: u64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    /// The name of the render target this image shows.
    target: Option<Arc<str>>,
}

impl Image {
    /// `pixels.len()` must be `width * height` (missing pixels are transparent).
    pub fn new(width: u32, height: u32, mut pixels: Vec<u32>) -> Image {
        pixels.resize(width as usize * height as usize, 0);
        Image { id: Self::new_id(), version: 1, width, height, pixels, target: None }
    }
    fn new_id() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }
    /// The render target `name`, `width x height` device pixels. It has no
    /// CPU pixels: a GPU backend draws the target's texture. The CPU backend
    /// draws it only once it got pixels (`next`).
    pub fn target(name: &str, width: u32, height: u32) -> Image {
        Image { id: Self::new_id(), version: 1, width, height, pixels: Vec::new(), target: Some(name.into()) }
    }
    /// The name of the render target this image shows, if it is one.
    pub fn target_name(&self) -> Option<&Arc<str>> {
        self.target.as_ref()
    }
    /// The next version of this image (same id).
    pub fn next(&self, width: u32, height: u32, mut pixels: Vec<u32>) -> Image {
        pixels.resize(width as usize * height as usize, 0);
        Image { id: self.id, version: self.version + 1, width, height, pixels, target: self.target.clone() }
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn version(&self) -> u64 {
        self.version
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Spread {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

/// Affine transform a b c d e f: x' = a x + c y + e, y' = b x + d y + f.
pub type Transform = [f32; 6];
pub const IDENTITY: Transform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Multiply: `m` after `n` (n is applied first).
pub fn mul(m: &Transform, n: &Transform) -> Transform {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

/// The point (x, y) after `t`.
pub fn map_point(t: &Transform, x: f32, y: f32) -> (f32, f32) {
    (t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5])
}

/// The upright box around `r` after `t`.
pub fn map_rect(t: &Transform, r: &Rect) -> Rect {
    if only_moves(t) {
        return Rect::new(r.x + t[4], r.y + t[5], r.width, r.height);
    }
    let corners = [(r.x, r.y), (r.x + r.width, r.y), (r.x, r.y + r.height), (r.x + r.width, r.y + r.height)].map(|(x, y)| map_point(t, x, y));
    let min = corners.iter().fold((f32::MAX, f32::MAX), |a, c| (a.0.min(c.0), a.1.min(c.1)));
    let max = corners.iter().fold((f32::MIN, f32::MIN), |a, c| (a.0.max(c.0), a.1.max(c.1)));
    Rect::new(min.0, min.1, max.0 - min.0, max.1 - min.1)
}

/// The transform that undoes `t`. `None` when `t` squashes everything into a
/// line or a point (like `scale(0)`): nothing of it can be seen or hit.
pub fn invert(t: &Transform) -> Option<Transform> {
    let det = t[0] * t[3] - t[1] * t[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (t[3] / det, -t[1] / det, -t[2] / det, t[0] / det);
    Some([a, b, c, d, -(a * t[4] + c * t[5]), -(b * t[4] + d * t[5])])
}

/// True when `t` only moves: no turn, no scale.
pub fn only_moves(t: &Transform) -> bool {
    t[..4] == IDENTITY[..4]
}

/// True when `t` keeps the x and y axes apart (only scales and moves).
pub fn is_axis_aligned(t: &Transform) -> bool {
    t[1] == 0.0 && t[2] == 0.0
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// Straight alpha 0xAARRGGBB.
    Solid(u32),
    /// Stops: (offset, color). Coordinates are in path space, then `transform`.
    Linear { x1: f32, y1: f32, x2: f32, y2: f32, stops: Arc<[(f32, u32)]>, spread: Spread, transform: Transform },
    /// Two-point radial: focal (fx, fy, radius 0) to circle (cx, cy, r).
    Radial { cx: f32, cy: f32, r: f32, fx: f32, fy: f32, stops: Arc<[(f32, u32)]>, spread: Spread, transform: Transform },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    pub dash: Arc<[f32]>,
    pub dash_offset: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Rect { rect: Rect, radius: f32, fill: Fill },
    Border { rect: Rect, radius: f32, width: f32, color: u32 },
    Glyphs { color: u32, glyphs: Vec<GlyphInstance>, render: TextRender },
    /// A vector path (SVG icons, canvas drawing). Fill first, then stroke.
    Path {
        path: Arc<Path>,
        transform: Transform,
        fill: Option<(Paint, FillRule)>,
        stroke: Option<(Paint, StrokeStyle)>,
    },
    PushClip { rect: Rect, radius: f32 },
    PopClip,
    /// Draw everything up to the matching `PopTransform` through `transform`
    /// (CSS `transform`). It maps the coordinates of the commands inside to
    /// the coordinates around the push, so nested transforms compose. Clips
    /// pushed inside are transformed too; clips pushed before stay as they are.
    ///
    /// `animating`: the transform changes from frame to frame. A backend that
    /// keeps rasterized glyphs and paths then reuses the untransformed ones
    /// (filtered) instead of drawing sharp ones for a transform it sees once.
    PushTransform { transform: Transform, animating: bool },
    PopTransform,
    /// An image scaled into `rect`. `opacity` (0 to 1) multiplies its pixels.
    /// An image shown smaller than it is, is read from smaller copies of
    /// itself (mipmaps), so it does not flicker.
    Image { rect: Rect, image: Arc<Image>, opacity: f32 },
    /// A blurred rounded-box shadow (CSS box-shadow). `rect` is the shadow's
    /// box (offset and spread applied); the blur reaches outside it.
    Shadow { rect: Rect, radius: f32, blur: f32, color: u32 },
    /// Another display list drawn in place, moved by `offset`: a cached
    /// drawing (a native widget's paint, a canvas) that the frame's list
    /// shares instead of copying. The picture is the same as with the
    /// commands of `list` copied here and moved by `offset`
    /// ([`DisplayList::flatten`]). Clips and transforms open at this point
    /// apply to it. `list` should close every clip and transform it opens.
    /// With offset zero it is the same as its commands written here (the
    /// kept pieces of a frame's list are such lists).
    List { list: Arc<DisplayList>, offset: (f32, f32) },
}

impl Cmd {
    /// The command moved by (dx, dy). Do not use it on a command inside a
    /// `PushTransform`: those are in the transform's coordinates.
    fn moved(&self, dx: f32, dy: f32) -> Cmd {
        let mut c = self.clone();
        match &mut c {
            Cmd::Rect { rect, .. } | Cmd::Border { rect, .. } | Cmd::PushClip { rect, .. } | Cmd::Image { rect, .. } | Cmd::Shadow { rect, .. } => {
                rect.x += dx;
                rect.y += dy;
            }
            Cmd::Glyphs { glyphs, .. } => {
                for g in glyphs {
                    g.x += dx;
                    g.y += dy;
                }
            }
            Cmd::Path { transform, .. } | Cmd::PushTransform { transform, .. } => {
                transform[4] += dx;
                transform[5] += dy;
            }
            Cmd::List { offset, .. } => *offset = (offset.0 + dx, offset.1 + dy),
            Cmd::PopClip | Cmd::PopTransform => {}
        }
        c
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    pub cmds: Vec<Cmd>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        self.cmds.clear();
    }
    pub fn rect(&mut self, rect: Rect, radius: f32, fill: Fill) {
        let visible = match fill {
            Fill::Solid(c) => c >> 24 != 0,
            Fill::VerticalGradient(a, b) => (a >> 24) | (b >> 24) != 0,
        };
        if visible && !rect.is_empty() {
            self.cmds.push(Cmd::Rect { rect, radius, fill });
        }
    }
    pub fn border(&mut self, rect: Rect, radius: f32, width: f32, color: u32) {
        if width > 0.0 && color >> 24 != 0 && !rect.is_empty() {
            self.cmds.push(Cmd::Border { rect, radius, width, color });
        }
    }
    /// Glyphs drawn the default way: hinted, gray smoothing.
    pub fn glyphs(&mut self, color: u32, glyphs: Vec<GlyphInstance>) {
        self.glyphs_with(color, glyphs, TextRender::default());
    }
    pub fn glyphs_with(&mut self, color: u32, glyphs: Vec<GlyphInstance>, render: TextRender) {
        if color >> 24 != 0 && !glyphs.is_empty() {
            self.cmds.push(Cmd::Glyphs { color, glyphs, render });
        }
    }
    pub fn path(&mut self, path: Arc<Path>, transform: Transform, fill: Option<(Paint, FillRule)>, stroke: Option<(Paint, StrokeStyle)>) {
        if (fill.is_some() || stroke.is_some()) && !path.verbs.is_empty() {
            self.cmds.push(Cmd::Path { path, transform, fill, stroke });
        }
    }
    pub fn image(&mut self, rect: Rect, image: Arc<Image>) {
        self.image_with_opacity(rect, image, 1.0);
    }
    /// An image with `opacity` (0 to 1) applied to its pixels.
    pub fn image_with_opacity(&mut self, rect: Rect, image: Arc<Image>, opacity: f32) {
        if !rect.is_empty() && image.width > 0 && image.height > 0 && opacity > 0.0 {
            self.cmds.push(Cmd::Image { rect, image, opacity: opacity.min(1.0) });
        }
    }
    pub fn shadow(&mut self, rect: Rect, radius: f32, blur: f32, color: u32) {
        if color >> 24 != 0 && !rect.is_empty() {
            self.cmds.push(Cmd::Shadow { rect, radius, blur, color });
        }
    }
    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.cmds.push(Cmd::PushClip { rect, radius });
    }
    pub fn pop_clip(&mut self) {
        self.cmds.push(Cmd::PopClip);
    }
    pub fn push_transform(&mut self, transform: Transform, animating: bool) {
        self.cmds.push(Cmd::PushTransform { transform, animating });
    }
    pub fn pop_transform(&mut self) {
        self.cmds.push(Cmd::PopTransform);
    }
    /// Draw `list` here, moved by `offset`, without copying its commands
    /// (see [`Cmd::List`]).
    pub fn list(&mut self, list: Arc<DisplayList>, offset: (f32, f32)) {
        if !list.is_empty() {
            self.cmds.push(Cmd::List { list, offset });
        }
    }
    /// The same picture with no `Cmd::List` in it: the commands of nested
    /// lists copied and moved. This defines what a nested list means;
    /// backends draw nested lists in place and must match it. For tests
    /// and tools.
    pub fn flatten(&self) -> DisplayList {
        let mut out = DisplayList::new();
        self.flatten_into(&mut out, (0.0, 0.0), &mut 0);
        out
    }
    /// `transforms`: how many `PushTransform` are open. Inside one, an
    /// offset is a transform of its own, because the commands there are in
    /// the transform's coordinates.
    fn flatten_into(&self, out: &mut DisplayList, offset: (f32, f32), transforms: &mut u32) {
        for c in &self.cmds {
            let (dx, dy) = if *transforms == 0 { offset } else { (0.0, 0.0) };
            match c {
                // (a list that is not moved needs no transform of its own)
                Cmd::List { list, offset: o } if *transforms == 0 || *o == (0.0, 0.0) => list.flatten_into(out, (dx + o.0, dy + o.1), transforms),
                Cmd::List { list, offset: o } => {
                    out.push_transform([1.0, 0.0, 0.0, 1.0, o.0, o.1], false);
                    list.flatten_into(out, (0.0, 0.0), transforms);
                    out.pop_transform();
                }
                Cmd::PushTransform { .. } => {
                    out.cmds.push(c.moved(dx, dy));
                    *transforms += 1;
                }
                Cmd::PopTransform => {
                    *transforms = transforms.saturating_sub(1);
                    out.cmds.push(Cmd::PopTransform);
                }
                _ => out.cmds.push(c.moved(dx, dy)),
            }
        }
    }
    /// Commands in this list and in the lists nested in it.
    pub fn total_len(&self) -> usize {
        self.cmds.iter().map(|c| if let Cmd::List { list, .. } = c { list.total_len() } else { 1 }).sum()
    }
    pub fn len(&self) -> usize {
        self.cmds.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }
}

/// Multiply a straight-alpha color's alpha by `opacity`.
pub fn with_opacity(color: u32, opacity: f32) -> u32 {
    if opacity >= 1.0 {
        return color;
    }
    let a = ((color >> 24) as f32 * opacity.max(0.0)).round() as u32;
    (a.min(255) << 24) | (color & 0x00FF_FFFF)
}
