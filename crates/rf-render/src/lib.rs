//! rf-render: the display list every backend consumes, and the fatmap CPU backend.
//!
//! The display list is plain data in logical pixels. Backends map it to their
//! API: fatmap draws it directly (multithreaded, deterministic); GPU backends
//! (Vulkan / Metal / D3D12, later) will batch rects into instanced quads and
//! glyphs into atlas draws.

pub mod bsp;
#[cfg(test)]
mod bsp_tests;
pub mod camera;
pub mod color_glyph;
pub mod damage;
#[cfg(test)]
mod damage_tests;
pub mod effect;
pub mod effect_cpu;
#[cfg(test)]
mod effect_tests;
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
mod fatmap;
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
mod fatmap_text;
pub mod filter_graph;
/// SVG filter graphs (`FilterOp::Graph`) are drawn: the feature
/// `svg-filters`. Without it a graph in a filter list does nothing, and
/// its code and its shaders are not in the program.
pub const SVG_FILTERS: bool = cfg!(feature = "svg-filters");
#[cfg(any(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))), test))]
mod raster;
pub mod glass;
#[cfg(test)]
mod glass_tests;
pub mod glyph;
pub mod gpu;
pub mod lines;
pub mod mesh3d;
pub mod mip;
pub mod scene3d;
pub mod shadow;
pub mod soft3d;
pub mod styled;
mod surface_file;
pub mod svg;

pub use damage::{DamageTracker, PixelRect};
pub use effect::{BlendMode, ColorMatrix, Filter, FilterOp, Layer, Matrix3d};
pub use glass::{Glass, GlassGlow, GlassShape, GlassStats, Profile as GlassProfile};
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
pub use fatmap::{FatmapRenderer, Surface, cpu_info, surfaces_created};
#[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
pub use raster::{Surface, surfaces_created};

/// True when this build has the CPU renderer (fatmap, the Cargo feature
/// `cpu-renderer`; never on the web): [`FatmapRenderer`] and the CPU 3D
/// renderer `soft3d::Soft3d`.
pub const CPU_RENDERER: bool = cfg!(all(feature = "cpu-renderer", not(target_arch = "wasm32")));

/// The CPU drawing that makes the sprites of the GPU builder (glyphs and
/// paths): fatmap, or the rasterizer in Rust where fatmap is not built
/// (the web, and builds without the feature `cpu-renderer`).
mod cpu {
    #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
    pub(crate) use crate::fatmap::{Path2D, PathSink, build_path, clamp_radius, rasterize_path};
    #[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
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
pub use styled::{BorderSide, BorderStyle, BoxFill, BoxShadow, Radii, ShadowCut, Stops, StyledBox};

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
    /// The size the picture has for layout, when the pixels are a smaller
    /// copy of it (a photo decoded at the size it is shown at, or a tiny
    /// preview). None: `width x height`.
    natural: Option<(u32, u32)>,
}

impl Image {
    /// `pixels.len()` must be `width * height` (missing pixels are transparent).
    pub fn new(width: u32, height: u32, mut pixels: Vec<u32>) -> Image {
        pixels.resize(width as usize * height as usize, 0);
        Image { id: Self::new_id(), version: 1, width, height, pixels, target: None, natural: None }
    }
    /// The same image with another size for layout ([`Image::natural_size`]):
    /// the pixels are a smaller (or larger) copy of a picture of that size.
    pub fn with_natural_size(mut self, width: u32, height: u32) -> Image {
        self.natural = ((width, height) != (self.width, self.height)).then_some((width, height));
        self
    }
    /// The size of the picture for layout: `width x height`, unless the
    /// pixels stand for a picture of another size (`with_natural_size`).
    /// Drawing scales the pixels to the box either way.
    pub fn natural_size(&self) -> (u32, u32) {
        self.natural.unwrap_or((self.width, self.height))
    }
    fn new_id() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }
    /// The render target `name`, `width x height` device pixels. It has no
    /// CPU pixels: a GPU backend draws the target's texture. The CPU backend
    /// draws it only once it got pixels (`next`).
    pub fn target(name: &str, width: u32, height: u32) -> Image {
        Image { id: Self::new_id(), version: 1, width, height, pixels: Vec::new(), target: Some(name.into()), natural: None }
    }
    /// The name of the render target this image shows, if it is one.
    pub fn target_name(&self) -> Option<&Arc<str>> {
        self.target.as_ref()
    }
    /// The next version of this image (same id), with its natural size
    /// set back to `width x height`.
    pub fn next(&self, width: u32, height: u32, mut pixels: Vec<u32>) -> Image {
        pixels.resize(width as usize * height as usize, 0);
        Image { id: self.id, version: self.version + 1, width, height, pixels, target: self.target.clone(), natural: None }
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

/// How an image is scaled to the size it is drawn at (CSS `image-rendering`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sampling {
    /// Filtered: smooth at any size (CSS `auto`, `smooth`).
    #[default]
    Smooth,
    /// The nearest pixel: pixel art stays sharp (CSS `pixelated`, `crisp-edges`).
    Nearest,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Rect { rect: Rect, radius: f32, fill: Fill },
    Border { rect: Rect, radius: f32, width: f32, color: u32 },
    /// A run of glyphs. A glyph is at `origin` plus its own place:
    /// (`origin.0 + g.x`, `origin.1 + g.y`). A recorder puts the origin on
    /// the pixel grid and keeps the places small and free of the offsets
    /// above (the scrolling). A run that only moves by whole pixels then
    /// has the very same places, and only its origin moves: drawn at an
    /// offset, it is bit for bit the run recorded at the new place
    /// (backends add the offset of a nested list to the origin first).
    /// [`DisplayList::glyphs`] records origin (0, 0) and absolute places.
    Glyphs { color: u32, origin: (f32, f32), glyphs: Vec<GlyphInstance>, render: TextRender },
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
    /// itself (mipmaps), so it does not flicker. `sampling` says how it is
    /// scaled (CSS `image-rendering`).
    ///
    /// `key` names the thing that shows the image (a node of a UI; 0: no
    /// name). It changes no pixel. A GPU renderer that spreads new
    /// pictures over frames uses it to see that a new picture takes the
    /// place of another one (a new `src`), wherever the thing scrolled to:
    /// such a picture comes at once.
    Image { rect: Rect, image: Arc<Image>, opacity: f32, sampling: Sampling, key: u64 },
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
    /// Draw everything up to the matching `PopLayer` into a picture of its
    /// own, then put that picture here with the layer's filter, mask,
    /// opacity and blend mode (see [`Layer`]). Layers nest, and work inside
    /// transforms and around them. Clips and transforms opened inside must
    /// be closed inside, and a push and its pop must be in the same list.
    /// Text inside a layer is gray (no LCD): the picture is not opaque.
    PushLayer(Box<Layer>),
    PopLayer,
    /// CSS `backdrop-filter`: filter what is drawn so far under the rounded
    /// box `rect`, in place. What comes after is drawn over the result.
    /// The filter reads only pixels under the box (edges repeat).
    ///
    /// `cache`: a key that names this backdrop from frame to frame (no two
    /// in a frame have the same). A GPU backend keeps the filtered picture
    /// under it and filters again only when the filter, the box or
    /// something drawn before it under the box changed. `None`: filtered
    /// in every frame.
    Backdrop { rect: Rect, radii: Radii, filter: Filter, cache: Option<u64> },
    /// A sheet of glass over what is drawn so far: one or more rounded
    /// boxes that bend, blur and tint what is under them, with a
    /// highlight on the edge (see [`glass`]). Shapes of one glass that
    /// come close flow together. Like `Backdrop` it reads the pixels drawn
    /// before it; the filter of the glass takes the place of a `Backdrop`.
    Glass(Box<Glass>),
    /// [`Cmd::PushTransform`] with a 4 x 4 matrix (CSS 3D transforms),
    /// closed by `PopTransform`.
    ///
    /// - `flatten: true` (the usual case): the matrix applies to the flat
    ///   picture of what is around the push (CSS `transform-style: flat` on
    ///   the parent). `false`: the matrix is multiplied with the 4 x 4
    ///   matrix of the `PushTransform3d` around it before anything is made
    ///   flat (a child of a `preserve-3d` element). That works for a push
    ///   that sits directly inside the other one, not inside a clip or a
    ///   layer between them. A renderer does not sort by depth: the list's
    ///   order is the paint order.
    /// - `backface_hidden`: nothing inside is drawn while the plane shows
    ///   its back (CSS `backface-visibility: hidden`).
    /// - `animating`: as for `PushTransform`.
    /// - `cut`: only a part of what is inside is drawn (see
    ///   [`effect::Cut`]). It is for planes of one 3D space that cross:
    ///   each plane is drawn in parts, from back to front
    ///   ([`bsp::paint_order`]). `None` nearly always.
    ///
    /// Text inside a transform with perspective is gray and filtered.
    PushTransform3d { matrix: Matrix3d, flatten: bool, backface_hidden: bool, animating: bool, cut: Option<Box<effect::Cut>> },
    /// A box with a radius per corner, a gradient fill and a border per
    /// side (see [`StyledBox`]). Use [`DisplayList::styled_box`]: it makes
    /// the cheaper `Rect` and `Border` when the box needs no more.
    StyledBox(Box<StyledBox>),
    /// A box shadow with a radius per corner, outside or inside (`inset`):
    /// see [`BoxShadow`]. Use [`DisplayList::box_shadow`].
    BoxShadow(Box<BoxShadow>),
}

impl Cmd {
    /// The command moved by (dx, dy). Do not use it on a command inside a
    /// `PushTransform`: those are in the transform's coordinates.
    fn moved(&self, dx: f32, dy: f32) -> Cmd {
        let mut c = self.clone();
        c.move_by(dx, dy);
        c
    }

    /// Move the command by (dx, dy). Do not use it on a command inside a
    /// `PushTransform`: those are in the transform's coordinates.
    pub fn move_by(&mut self, dx: f32, dy: f32) {
        match self {
            Cmd::Rect { rect, .. } | Cmd::Border { rect, .. } | Cmd::PushClip { rect, .. } | Cmd::Image { rect, .. } | Cmd::Shadow { rect, .. } => {
                rect.x += dx;
                rect.y += dy;
            }
            Cmd::Glyphs { origin, .. } => *origin = (origin.0 + dx, origin.1 + dy),
            Cmd::Path { transform, .. } | Cmd::PushTransform { transform, .. } => {
                transform[4] += dx;
                transform[5] += dy;
            }
            Cmd::List { offset, .. } => *offset = (offset.0 + dx, offset.1 + dy),
            Cmd::Backdrop { rect, .. } => {
                rect.x += dx;
                rect.y += dy;
            }
            Cmd::PushLayer(layer) => {
                layer.bounds.x += dx;
                layer.bounds.y += dy;
                if let Some(mask) = layer.mask.take() {
                    // the mask's commands are shared: move them as a nested list
                    layer.mask = Some(Arc::new(DisplayList { cmds: vec![Cmd::List { list: mask, offset: (dx, dy) }] }));
                }
            }
            Cmd::PushTransform3d { matrix, .. } => *matrix = effect::mul3d(&effect::translate3d(dx, dy, 0.0), matrix),
            Cmd::StyledBox(b) => b.move_by(dx, dy),
            Cmd::BoxShadow(s) => s.move_by(dx, dy),
            Cmd::Glass(g) => g.move_by(dx, dy),
            Cmd::PopClip | Cmd::PopTransform | Cmd::PopLayer => {}
        }
    }
}

/// The tiles of a row of tiles that can touch the room from `lo` to `hi`:
/// the first one and the one after the last (tile 0 starts at `from`, the
/// next one `step` further). Without `repeat`: tile 0 only.
pub fn tile_range(repeat: bool, from: f32, step: f32, lo: f32, hi: f32) -> (i64, i64) {
    if repeat { (((lo - from) / step).floor() as i64, ((hi - from) / step).ceil() as i64) } else { (0, 1) }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    pub cmds: Vec<Cmd>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }
    /// The bytes the list holds: its commands, their glyph runs and boxed
    /// parts, and the nested lists whose address is not in `seen` yet
    /// (they are added to it, so a shared list counts once). Images and
    /// paths are not counted: they belong to their own stores.
    pub fn heap_bytes(&self, seen: &mut rf_util::FastSet<usize>) -> usize {
        let mut bytes = self.cmds.capacity() * size_of::<Cmd>();
        for c in &self.cmds {
            bytes += match c {
                Cmd::Glyphs { glyphs, .. } => glyphs.capacity() * size_of::<GlyphInstance>(),
                Cmd::List { list, .. } if seen.insert(Arc::as_ptr(list) as usize) => size_of::<DisplayList>() + list.heap_bytes(seen),
                Cmd::PushLayer(_) => size_of::<Layer>(),
                Cmd::StyledBox(_) => size_of::<StyledBox>(),
                Cmd::BoxShadow(_) => size_of::<BoxShadow>(),
                Cmd::Glass(g) => size_of::<Glass>() + g.shapes.capacity() * size_of::<GlassShape>(),
                _ => 0,
            };
        }
        bytes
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
        self.glyphs_at(color, (0.0, 0.0), glyphs, render);
    }
    /// Glyphs placed from `origin` (see [`Cmd::Glyphs`]).
    pub fn glyphs_at(&mut self, color: u32, origin: (f32, f32), glyphs: Vec<GlyphInstance>, render: TextRender) {
        if color >> 24 != 0 && !glyphs.is_empty() {
            self.cmds.push(Cmd::Glyphs { color, origin, glyphs, render });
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
        self.image_sampled(rect, image, opacity, Sampling::Smooth);
    }
    /// [`DisplayList::image_with_opacity`], scaled as `sampling` says.
    pub fn image_sampled(&mut self, rect: Rect, image: Arc<Image>, opacity: f32, sampling: Sampling) {
        self.image_keyed(rect, image, opacity, sampling, 0);
    }
    /// [`DisplayList::image_sampled`] with the name of the thing that
    /// shows the image (`Cmd::Image::key`).
    pub fn image_keyed(&mut self, rect: Rect, image: Arc<Image>, opacity: f32, sampling: Sampling, key: u64) {
        if !rect.is_empty() && image.width > 0 && image.height > 0 && opacity > 0.0 {
            self.cmds.push(Cmd::Image { rect, image, opacity: opacity.min(1.0), sampling, key });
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
    /// Close the last clip. A clip with nothing in it is taken out of the
    /// list: it draws nothing, and every list of the same picture is the
    /// same (an incremental update and a full one agree).
    pub fn pop_clip(&mut self) {
        if matches!(self.cmds.last(), Some(Cmd::PushClip { .. })) {
            self.cmds.pop();
        } else {
            self.cmds.push(Cmd::PopClip);
        }
    }
    pub fn push_transform(&mut self, transform: Transform, animating: bool) {
        self.cmds.push(Cmd::PushTransform { transform, animating });
    }
    /// Close the last transform. A transform with nothing in it is taken
    /// out of the list, as in [`DisplayList::pop_clip`].
    pub fn pop_transform(&mut self) {
        if matches!(self.cmds.last(), Some(Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. })) {
            self.cmds.pop();
        } else {
            self.cmds.push(Cmd::PopTransform);
        }
    }
    /// A box with the whole CSS look (see [`StyledBox`]). A box with one
    /// circular radius, one solid border and a plain fill (or a two color
    /// gradient from top to bottom) becomes the plain `Rect` and `Border`
    /// commands: the same picture, and the fastest path.
    pub fn styled_box(&mut self, b: StyledBox) {
        if !b.is_visible() {
            return;
        }
        let plain = match &b.fill {
            BoxFill::None => Some(Fill::Solid(0)),
            BoxFill::Solid(c) => Some(Fill::Solid(*c)),
            BoxFill::Linear { from, to, stops, repeating: false } if stops.len() == 2 && stops[0].0 == 0.0 && stops[1].0 == 1.0 => {
                let middle = b.rect.x + b.rect.width * 0.5;
                let vertical = *from == (middle, b.rect.y) && *to == (middle, b.rect.y + b.rect.height);
                vertical.then_some(Fill::VerticalGradient(stops[0].1, stops[1].1))
            }
            _ => None,
        };
        let radius = b.radii.clamped(b.rect.width, b.rect.height).as_uniform();
        if let (Some(fill), Some(radius), Some((width, color))) = (plain, radius, b.uniform_border()) {
            self.rect(b.rect, radius, fill);
            self.border(b.rect, radius, width, color);
        } else {
            self.cmds.push(Cmd::StyledBox(Box::new(b)));
        }
    }
    /// A box shadow (see [`BoxShadow`]). One that is not cut and has one
    /// circular radius becomes the plain `Shadow` command.
    pub fn box_shadow(&mut self, s: BoxShadow) {
        if s.color >> 24 == 0 || s.reach().is_empty() {
            return;
        }
        match (s.cut, s.radii.clamped(s.rect.width, s.rect.height).as_uniform()) {
            (ShadowCut::None, Some(radius)) => self.shadow(s.rect, radius, s.blur, s.color),
            _ => self.cmds.push(Cmd::BoxShadow(Box::new(s))),
        }
    }
    /// An image laid out as tiles (CSS `background-repeat`). `tile` is one
    /// tile (CSS `background-size` and `background-position` give it); the
    /// tiles that touch `area` are drawn, cut to `area`. `repeat_x` and
    /// `repeat_y`: repeat across and down (false: the one tile only).
    /// `scale` is how many device pixels a logical pixel has where the list
    /// is drawn: the edges of the tiles are put on whole device pixels, and
    /// neighbours share their edge, so no seam shows (0: edges stay where
    /// they are). At most 4096 tiles are drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn image_tiled(&mut self, area: Rect, tile: Rect, image: Arc<Image>, opacity: f32, repeat_x: bool, repeat_y: bool, scale: f32) {
        self.image_tiled_spaced(area, tile, (tile.width, tile.height), image, opacity, repeat_x, repeat_y, scale);
    }
    /// [`DisplayList::image_tiled`] with room between the tiles (CSS
    /// `background-repeat: space`): `step` is how far the next tile is
    /// from a tile, across and down. A step that is the tile's size leaves
    /// no room.
    #[allow(clippy::too_many_arguments)]
    pub fn image_tiled_spaced(&mut self, area: Rect, tile: Rect, step: (f32, f32), image: Arc<Image>, opacity: f32, repeat_x: bool, repeat_y: bool, scale: f32) {
        if area.is_empty() || tile.is_empty() || opacity <= 0.0 || !(step.0 > 0.0 && step.1 > 0.0) {
            return;
        }
        let ((x0, x1), (y0, y1)) = (tile_range(repeat_x, tile.x, step.0, area.x, area.x + area.width), tile_range(repeat_y, tile.y, step.1, area.y, area.y + area.height));
        if x1 <= x0 || y1 <= y0 || (x1 - x0) * (y1 - y0) > 4096 {
            return;
        }
        // one number per edge, so neighbours agree on where it is
        let snap = |at: f32| if scale > 0.0 { (at * scale).round() / scale } else { at };
        let edge = |from: f32, step: f32, i: i64| snap(from + step * i as f32);
        // the far edge of tile `i`: the near edge of the next one when they touch
        let far = |from: f32, step: f32, size: f32, i: i64| if step == size { edge(from, step, i + 1) } else { snap(from + step * i as f32 + size) };
        self.push_clip(area, 0.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let (left, top) = (edge(tile.x, step.0, x), edge(tile.y, step.1, y));
                let r = Rect::new(left, top, far(tile.x, step.0, tile.width, x) - left, far(tile.y, step.1, tile.height, y) - top);
                self.image_with_opacity(r, image.clone(), opacity);
            }
        }
        self.pop_clip();
    }
    /// CSS `text-shadow`: the glyphs once more in `color`, moved by (dx, dy)
    /// and blurred by the CSS blur radius `blur`. Call it before the text
    /// itself. Without a blur these are plain glyphs; with one they are a
    /// blurred layer. The glyphs are placed from `origin` (see
    /// [`Cmd::Glyphs`]).
    #[allow(clippy::too_many_arguments)]
    pub fn text_shadow(&mut self, color: u32, origin: (f32, f32), glyphs: &[GlyphInstance], render: TextRender, dx: f32, dy: f32, blur: f32) {
        if color >> 24 == 0 || glyphs.is_empty() {
            return;
        }
        let moved: Vec<GlyphInstance> = glyphs.iter().map(|g| GlyphInstance { x: g.x + dx, y: g.y + dy, ..*g }).collect();
        let sigma = shadow::sigma(blur);
        if sigma < effect_cpu::MIN_BLUR {
            return self.glyphs_at(color, origin, moved, render);
        }
        let cmd = [Cmd::Glyphs { color, origin, glyphs: moved, render }];
        let Some(b) = bounds_of(&cmd) else { return };
        let [cmd] = cmd;
        let mut layer = Layer::new(Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]));
        layer.filter = Some(effect::filter(vec![FilterOp::Blur(sigma)]));
        self.push_layer(layer);
        self.cmds.push(cmd);
        self.pop_layer();
    }
    /// A clip with a radius per corner (CSS `overflow` with `border-radius`).
    /// One circular radius is the plain, cheap `PushClip`. Other radii are a
    /// layer with the shape as its mask: it costs a picture of its own and
    /// text inside is gray. Close it with [`DisplayList::pop_clip_radii`]
    /// and the value this returns.
    #[must_use]
    pub fn push_clip_radii(&mut self, rect: Rect, radii: &Radii) -> bool {
        if let Some(radius) = radii.clamped(rect.width, rect.height).as_uniform() {
            self.push_clip(rect, radius);
            return false;
        }
        let mut mask = DisplayList::new();
        mask.styled_box(StyledBox { rect, radii: *radii, fill: BoxFill::Solid(0xFFFF_FFFF), ..StyledBox::default() });
        let mut layer = Layer::new(rect);
        layer.mask = Some(Arc::new(mask));
        self.push_layer(layer);
        true
    }
    /// Close [`DisplayList::push_clip_radii`]; `layered` is what it returned.
    pub fn pop_clip_radii(&mut self, layered: bool) {
        if layered { self.pop_layer() } else { self.pop_clip() }
    }
    /// Open a layer (see [`Cmd::PushLayer`]). Close it with `pop_layer`.
    pub fn push_layer(&mut self, layer: Layer) {
        self.cmds.push(Cmd::PushLayer(Box::new(layer)));
    }
    /// Close the last layer. A layer with nothing in it draws nothing, but
    /// for a colour matrix that adds alpha (an SVG `feColorMatrix`): it is
    /// taken out of the list, as in [`DisplayList::pop_clip`].
    pub fn pop_layer(&mut self) {
        let makes_alpha = |l: &Layer| l.filter.as_deref().is_some_and(|f| f.iter().any(|op| matches!(op, FilterOp::Color(m) if m.0[19] > 0.0)));
        if matches!(self.cmds.last(), Some(Cmd::PushLayer(l)) if !makes_alpha(l)) {
            self.cmds.pop();
        } else {
            self.cmds.push(Cmd::PopLayer);
        }
    }
    /// Filter what is drawn so far under the rounded box (see [`Cmd::Backdrop`]).
    pub fn backdrop(&mut self, rect: Rect, radii: Radii, filter: Filter, cache: Option<u64>) {
        if !rect.is_empty() && !filter.is_empty() {
            self.cmds.push(Cmd::Backdrop { rect, radii, filter, cache });
        }
    }
    /// A sheet of glass over what is drawn so far (see [`Cmd::Glass`]).
    /// Without the `liquid-glass` feature it adds nothing.
    pub fn glass(&mut self, glass: Glass) {
        if cfg!(feature = "liquid-glass") && !glass.bounds().is_empty() {
            self.cmds.push(Cmd::Glass(Box::new(glass)));
        }
    }
    /// Open a 3D transform (see [`Cmd::PushTransform3d`]). Close it with
    /// `pop_transform`.
    pub fn push_transform3d(&mut self, matrix: Matrix3d, flatten: bool, backface_hidden: bool, animating: bool) {
        self.cmds.push(Cmd::PushTransform3d { matrix, flatten, backface_hidden, animating, cut: None });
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
                Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. } => {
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

/// The index of the command that closes the push at `cmds[open]` (a
/// `PushLayer`, `PushTransform` or `PushTransform3d`), or `cmds.len()` when
/// nothing closes it.
pub fn matching_pop(cmds: &[Cmd], open: usize) -> usize {
    let layer = matches!(cmds[open], Cmd::PushLayer(_));
    let mut depth = 0usize;
    for (i, c) in cmds.iter().enumerate().skip(open) {
        match c {
            Cmd::PushLayer(_) if layer => depth += 1,
            Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. } if !layer => depth += 1,
            Cmd::PopLayer if layer => depth -= 1,
            Cmd::PopTransform if !layer => depth -= 1,
            _ => continue,
        }
        if depth == 0 {
            return i;
        }
    }
    cmds.len()
}

/// A box (x0, y0, x1, y1, logical pixels) around everything `cmds` can
/// draw, or `None` when they draw nothing. It may be larger than needed
/// (text is estimated from its size, clips are not looked at), never smaller.
pub fn bounds_of(cmds: &[Cmd]) -> Option<[f32; 4]> {
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    // the open transforms: local coordinates to the coordinates of `cmds`
    let mut spaces: Vec<effect::Homography> = Vec::new();
    each_bounds(cmds, (0.0, 0.0), &mut spaces, &mut |r| {
        b = [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])];
        false
    });
    (b[0] < b[2] && b[1] < b[3]).then_some(b)
}

/// True when two things that `cmds` draw overlap in a corner of the
/// rounded clip `rect` with `radius` (the square of the radius at each
/// corner), as far as [`bounds_of`] can tell (it may say true for less).
/// A rounded clip cuts each shape on its own: where its edge crosses a
/// pixel, a shape that is covered by another one shows a little through
/// it (both get the same part of the pixel). A browser cuts a scroll
/// container's content as one picture, so nothing below shows there. Such
/// a clip then needs a layer: see `frame.rs`.
pub fn overlap_in_corners(cmds: &[Cmd], rect: Rect, radius: f32) -> bool {
    let radius = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    if radius <= 0.0 {
        return false;
    }
    let (x1, y1) = (rect.x + rect.width, rect.y + rect.height);
    let corners = [
        [rect.x, rect.y, rect.x + radius, rect.y + radius],
        [x1 - radius, rect.y, x1, rect.y + radius],
        [x1 - radius, y1 - radius, x1, y1],
        [rect.x, y1 - radius, rect.x + radius, y1],
    ];
    // the parts of the shapes seen so far in each corner (a few: after
    // that the answer is yes)
    const MANY: usize = 32;
    let mut seen: [Vec<[f32; 4]>; 4] = Default::default();
    let mut spaces: Vec<effect::Homography> = Vec::new();
    let mut found = false;
    each_bounds(cmds, (0.0, 0.0), &mut spaces, &mut |r| {
        for (corner, seen) in corners.iter().zip(seen.iter_mut()) {
            let part = [r[0].max(corner[0]), r[1].max(corner[1]), r[2].min(corner[2]), r[3].min(corner[3])];
            if part[0] >= part[2] || part[1] >= part[3] {
                continue;
            }
            if seen.len() >= MANY || seen.iter().any(|s| part[0] < s[2] && s[0] < part[2] && part[1] < s[3] && s[1] < part[3]) {
                found = true;
                return true;
            }
            seen.push(part);
        }
        false
    });
    found
}

/// So large that it stands for "everywhere".
const FAR: f32 = 1.0e7;

/// Call `each` with a box around each thing `cmds` draw (see
/// [`bounds_of`]). It stops, and gives true, when `each` gives true.
fn each_bounds(cmds: &[Cmd], offset: (f32, f32), spaces: &mut Vec<effect::Homography>, each: &mut impl FnMut([f32; 4]) -> bool) -> bool {
    for c in cmds {
        let (dx, dy) = if spaces.is_empty() { offset } else { (0.0, 0.0) };
        let mut stop = false;
        let mut add = |r: [f32; 4], spaces: &[effect::Homography]| {
            let mut r = [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy];
            if let Some(h) = spaces.last() {
                let corners = [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])].map(|(x, y)| effect::map_point3d(h, x, y));
                r = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
                for corner in corners {
                    // a corner behind the eye: the shape can reach anywhere
                    let (x, y) = corner.unwrap_or((FAR, FAR));
                    let (nx, ny) = if corner.is_some() { (x, y) } else { (-FAR, -FAR) };
                    r = [r[0].min(nx), r[1].min(ny), r[2].max(x), r[3].max(y)];
                }
            }
            stop |= each([r[0].max(-FAR), r[1].max(-FAR), r[2].min(FAR), r[3].min(FAR)]);
        };
        let of = |r: &Rect, grow: f32| [r.x - grow, r.y - grow, r.x + r.width + grow, r.y + r.height + grow];
        match c {
            Cmd::Rect { rect, .. } | Cmd::Border { rect, .. } | Cmd::Image { rect, .. } | Cmd::Backdrop { rect, .. } => add(of(rect, 0.0), spaces),
            Cmd::Shadow { rect, blur, .. } => add(of(rect, shadow::reach(shadow::sigma(*blur))), spaces),
            Cmd::StyledBox(b) => add(of(&b.rect, 0.0), spaces),
            Cmd::BoxShadow(s) => add(of(&s.reach(), 0.0), spaces),
            Cmd::Glass(g) => add(of(&g.bounds(), 0.0), spaces),
            Cmd::Glyphs { origin, glyphs, .. } => {
                for g in glyphs {
                    let (x, y) = (origin.0 + g.x, origin.1 + g.y);
                    add([x - g.size, y - 1.5 * g.size, x + 2.0 * g.size, y + g.size], spaces);
                }
            }
            Cmd::Path { path, transform, stroke, .. } => {
                let grow = stroke.as_ref().map_or(0.0, |(_, st)| st.width * st.miter_limit.max(1.0));
                let mut p = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
                let mut point = |x: f32, y: f32| p = [p[0].min(x), p[1].min(y), p[2].max(x), p[3].max(y)];
                for v in &path.verbs {
                    match *v {
                        PathVerb::MoveTo(x, y) | PathVerb::LineTo(x, y) => point(x, y),
                        PathVerb::QuadTo(a, b, x, y) => {
                            point(a, b);
                            point(x, y)
                        }
                        PathVerb::CubicTo(a, b, c, d, x, y) => {
                            point(a, b);
                            point(c, d);
                            point(x, y)
                        }
                        PathVerb::Close => {}
                    }
                }
                if p[0] <= p[2] {
                    let r = map_rect(transform, &Rect::new(p[0] - grow, p[1] - grow, p[2] - p[0] + 2.0 * grow, p[3] - p[1] + 2.0 * grow));
                    add(of(&r, 0.0), spaces);
                }
            }
            Cmd::PushLayer(layer) => {
                // what a filter adds around the content (the content itself follows)
                if let Some(f) = &layer.filter {
                    add(of(&layer.bounds, effect_cpu::filter_reach(f, 1.0) as f32), spaces);
                }
            }
            Cmd::PushTransform { transform, .. } => {
                let t = effect::homography(&effect::from_2d(&[transform[0], transform[1], transform[2], transform[3], transform[4] + dx, transform[5] + dy]));
                spaces.push(spaces.last().map_or(t, |outer| mul_homography(outer, &t)));
            }
            Cmd::PushTransform3d { matrix, .. } => {
                let t = effect::homography(&effect::mul3d(&effect::translate3d(dx, dy, 0.0), matrix));
                spaces.push(spaces.last().map_or(t, |outer| mul_homography(outer, &t)));
            }
            Cmd::PopTransform => {
                spaces.pop();
            }
            Cmd::List { list, offset: o } => {
                if spaces.is_empty() {
                    stop = each_bounds(&list.cmds, (dx + o.0, dy + o.1), spaces, each);
                } else {
                    let t = effect::homography(&effect::translate3d(o.0, o.1, 0.0));
                    spaces.push(mul_homography(spaces.last().expect("not empty"), &t));
                    stop = each_bounds(&list.cmds, (0.0, 0.0), spaces, each);
                    spaces.pop();
                }
            }
            Cmd::PushClip { .. } | Cmd::PopClip | Cmd::PopLayer => {}
        }
        if stop {
            return true;
        }
    }
    false
}

/// Multiply two homographies: `m` after `n`.
pub(crate) fn mul_homography(m: &effect::Homography, n: &effect::Homography) -> effect::Homography {
    let mut out = [0.0; 9];
    for col in 0..3 {
        for row in 0..3 {
            out[col * 3 + row] = (0..3).map(|k| m[k * 3 + row] * n[col * 3 + k]).sum();
        }
    }
    out
}

/// `cmds` with `opacity` on every color: what a layer with only an opacity
/// shows when its shapes do not overlap. For a GPU frame that has no
/// texture left for one more layer.
pub(crate) fn faded(cmds: &[Cmd], opacity: f32) -> Vec<Cmd> {
    let fade = |c: u32| with_opacity(c, opacity);
    let fade_stops = |stops: &Arc<[(f32, u32)]>| -> Arc<[(f32, u32)]> { stops.iter().map(|(at, c)| (*at, fade(*c))).collect() };
    let fade_paint = |p: &mut Paint| match p {
        Paint::Solid(c) => *c = fade(*c),
        Paint::Linear { stops, .. } | Paint::Radial { stops, .. } => *stops = fade_stops(stops),
    };
    cmds.iter()
        .map(|cmd| {
            let mut cmd = cmd.clone();
            match &mut cmd {
                Cmd::Rect { fill, .. } => {
                    *fill = match *fill {
                        Fill::Solid(c) => Fill::Solid(fade(c)),
                        Fill::VerticalGradient(a, b) => Fill::VerticalGradient(fade(a), fade(b)),
                    }
                }
                Cmd::Border { color, .. } | Cmd::Glyphs { color, .. } | Cmd::Shadow { color, .. } => *color = fade(*color),
                Cmd::Path { fill, stroke, .. } => {
                    if let Some((paint, _)) = fill {
                        fade_paint(paint);
                    }
                    if let Some((paint, _)) = stroke {
                        fade_paint(paint);
                    }
                }
                Cmd::Image { opacity: o, .. } => *o *= opacity,
                Cmd::List { list, .. } => *list = Arc::new(DisplayList { cmds: faded(&list.cmds, opacity) }),
                Cmd::PushLayer(layer) => layer.opacity *= opacity,
                Cmd::StyledBox(b) => {
                    match &mut b.fill {
                        BoxFill::None => {}
                        BoxFill::Solid(c) => *c = fade(*c),
                        BoxFill::Linear { stops, .. } | BoxFill::Radial { stops, .. } => *stops = fade_stops(stops),
                    }
                    for side in &mut b.border {
                        side.color = fade(side.color);
                    }
                }
                Cmd::BoxShadow(s) => s.color = fade(s.color),
                Cmd::PushClip { .. } | Cmd::PopClip | Cmd::PushTransform { .. } | Cmd::PopTransform | Cmd::PopLayer | Cmd::Backdrop { .. } | Cmd::Glass(_) | Cmd::PushTransform3d { .. } => {}
            }
            cmd
        })
        .collect()
}

/// Multiply a straight-alpha color's alpha by `opacity`.
pub fn with_opacity(color: u32, opacity: f32) -> u32 {
    if opacity >= 1.0 {
        return color;
    }
    let a = ((color >> 24) as f32 * opacity.max(0.0)).round() as u32;
    (a.min(255) << 24) | (color & 0x00FF_FFFF)
}
