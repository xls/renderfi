//! `rf_svg` pictures as display list commands: path verbs, paints, stroke
//! styles, and [`Picture`]: an SVG made ready once and drawn at any size.
//! Shared by SVG images (the UI), SVG glyphs of colour fonts and the tests.
//!
//! A group of the SVG (group opacity, a mask, a clip path, a filter, a
//! blend mode) becomes a [`Layer`]: the same effect layers the UI uses, so
//! every backend draws SVG filters with the steps it already has. A clip
//! that is one plain rectangle is a cheap `PushClip` instead.

use crate::effect::{self, ColorMatrix, FilterOp, Layer};
use crate::{DisplayList, FillRule, Image, LineCap, LineJoin, Paint, Path, PathVerb, Rect, Spread, StrokeStyle, Transform, map_rect, mul, with_opacity};
use rf_text::{FontCollection, FontId, OutlineSink};
use std::sync::{Arc, OnceLock};

pub fn verbs(path: &[rf_svg::PathCmd]) -> Vec<PathVerb> {
    path.iter()
        .map(|c| match *c {
            rf_svg::PathCmd::MoveTo(x, y) => PathVerb::MoveTo(x, y),
            rf_svg::PathCmd::LineTo(x, y) => PathVerb::LineTo(x, y),
            rf_svg::PathCmd::QuadTo(a, b, x, y) => PathVerb::QuadTo(a, b, x, y),
            rf_svg::PathCmd::CubicTo(a, b, c, d, x, y) => PathVerb::CubicTo(a, b, c, d, x, y),
            rf_svg::PathCmd::Close => PathVerb::Close,
        })
        .collect()
}

pub fn fill_rule(r: rf_svg::FillRule) -> FillRule {
    match r {
        rf_svg::FillRule::NonZero => FillRule::NonZero,
        rf_svg::FillRule::EvenOdd => FillRule::EvenOdd,
    }
}

fn spread(s: rf_svg::Spread) -> Spread {
    match s {
        rf_svg::Spread::Pad => Spread::Pad,
        rf_svg::Spread::Reflect => Spread::Reflect,
        rf_svg::Spread::Repeat => Spread::Repeat,
    }
}

/// `None`: the paint is `currentColor` or a `var()` (the caller knows it).
pub fn paint(p: &rf_svg::Paint) -> Option<Paint> {
    let stops = |s: &[rf_svg::Stop]| -> Arc<[(f32, u32)]> { s.iter().map(|s| (s.offset, s.color)).collect() };
    Some(match p {
        rf_svg::Paint::Color(c) => Paint::Solid(*c),
        rf_svg::Paint::CurrentColor | rf_svg::Paint::Var { .. } => return None,
        rf_svg::Paint::Linear { x1, y1, x2, y2, stops: st, spread: sp, transform } => {
            Paint::Linear { x1: *x1, y1: *y1, x2: *x2, y2: *y2, stops: stops(st), spread: spread(*sp), transform: *transform }
        }
        rf_svg::Paint::Radial { cx, cy, r, fx, fy, stops: st, spread: sp, transform } => {
            Paint::Radial { cx: *cx, cy: *cy, r: *r, fx: *fx, fy: *fy, stops: stops(st), spread: spread(*sp), transform: *transform }
        }
    })
}

pub fn stroke_style(s: &rf_svg::Stroke) -> StrokeStyle {
    StrokeStyle {
        width: s.width,
        cap: match s.cap {
            rf_svg::LineCap::Butt => LineCap::Butt,
            rf_svg::LineCap::Round => LineCap::Round,
            rf_svg::LineCap::Square => LineCap::Square,
        },
        join: match s.join {
            rf_svg::LineJoin::Miter => LineJoin::Miter,
            rf_svg::LineJoin::Round => LineJoin::Round,
            rf_svg::LineJoin::Bevel => LineJoin::Bevel,
        },
        miter_limit: s.miter_limit,
        dash: s.dash.as_slice().into(),
        dash_offset: s.dash_offset,
    }
}

/// Every colour of a paint changed by `f`.
fn map_colors(p: &Paint, f: impl Fn(u32) -> u32) -> Paint {
    let st = |s: &Arc<[(f32, u32)]>| -> Arc<[(f32, u32)]> { s.iter().map(|&(o, c)| (o, f(c))).collect() };
    match p {
        Paint::Solid(c) => Paint::Solid(f(*c)),
        Paint::Linear { x1, y1, x2, y2, stops, spread, transform } => {
            Paint::Linear { x1: *x1, y1: *y1, x2: *x2, y2: *y2, stops: st(stops), spread: *spread, transform: *transform }
        }
        Paint::Radial { cx, cy, r, fx, fy, stops, spread, transform } => {
            Paint::Radial { cx: *cx, cy: *cy, r: *r, fx: *fx, fy: *fy, stops: st(stops), spread: *spread, transform: *transform }
        }
    }
}

/// `p` with its alpha multiplied by `opacity`.
pub fn fade(p: &Paint, opacity: f32) -> Paint {
    if opacity >= 1.0 {
        return p.clone();
    }
    map_colors(p, |c| with_opacity(c, opacity))
}

/// White with the colour's luminance times its alpha as alpha: what a
/// luminance mask of SVG reads.
fn luminance(c: u32) -> u32 {
    let ch = |s: u32| ((c >> s) & 0xff) as f32 / 255.0;
    let l = 0.2125 * ch(16) + 0.7154 * ch(8) + 0.0721 * ch(0);
    let a = (l * ch(24) * 255.0).round().clamp(0.0, 255.0) as u32;
    (a << 24) | 0x00ff_ffff
}

/// A paint that may still need the caller: `currentColor` or a `var()`.
#[derive(Clone, Debug)]
enum Src {
    Current,
    Paint(Paint),
    Var(Arc<str>, Option<Box<Src>>),
}

impl Src {
    fn new(p: &rf_svg::Paint) -> Src {
        match p {
            rf_svg::Paint::CurrentColor => Src::Current,
            rf_svg::Paint::Var { name, fallback } => Src::Var(name.as_str().into(), fallback.as_deref().map(|f| Box::new(Src::new(f)))),
            p => Src::Paint(paint(p).unwrap_or(Paint::Solid(0))),
        }
    }

    /// The paint, or `None` when a `var()` has neither a value nor a fallback.
    fn resolve(&self, env: &DrawEnv) -> Option<Paint> {
        match self {
            Src::Current => Some(Paint::Solid(env.current_color)),
            Src::Paint(p) => Some(p.clone()),
            Src::Var(name, fallback) => {
                let value = (env.var)(name);
                match value.as_deref().map(str::trim) {
                    Some(v) if v.eq_ignore_ascii_case("currentcolor") => Some(Paint::Solid(env.current_color)),
                    Some(v) if v.eq_ignore_ascii_case("none") => None,
                    v => match v.and_then(rf_svg::parse_color) {
                        Some(c) => Some(Paint::Solid(c)),
                        None => fallback.as_ref().and_then(|f| f.resolve(env)),
                    },
                }
            }
        }
    }
}

/// The fonts that draw the text of a picture.
#[derive(Clone, Copy)]
pub struct TextFonts<'a> {
    pub fonts: &'a FontCollection,
    /// The faces for `sans-serif` (and families that are not found) and `monospace`.
    pub sans: FontId,
    pub mono: FontId,
}

/// What a picture needs from the caller when it is drawn.
pub struct DrawEnv<'a> {
    /// The colour of `currentColor` (straight 0xAARRGGBB).
    pub current_color: u32,
    /// Multiplies the whole picture.
    pub opacity: f32,
    /// The value of a CSS custom property (`--name`, with the dashes) on
    /// the node that shows the picture.
    pub var: &'a dyn Fn(&str) -> Option<String>,
}

fn no_vars(_: &str) -> Option<String> {
    None
}

impl DrawEnv<'_> {
    /// `currentColor` and an opacity, no custom properties.
    pub fn plain(current_color: u32, opacity: f32) -> DrawEnv<'static> {
        DrawEnv { current_color, opacity, var: &no_vars }
    }
}

#[derive(Debug)]
struct Shape {
    path: Arc<Path>,
    transform: Transform,
    fill: Option<(Src, FillRule, f32)>,
    stroke: Option<(Src, StrokeStyle, f32)>,
    opacity: f32,
    stroke_first: bool,
    /// `vector-effect: non-scaling-stroke`: the stroke's width is in px of
    /// the place the picture is drawn to (see `rf_svg::Stroke::non_scaling`).
    non_scaling: bool,
}

#[derive(Debug)]
struct Group {
    opacity: f32,
    blend: effect::BlendMode,
    /// A mask that is not a plain rectangle, and whether it is a luminance mask.
    mask: Option<(Vec<Node>, bool)>,
    /// A mask that is a plain rectangle (SVG viewport coordinates).
    clip: Option<Rect>,
    /// The steps in SVG viewport units (scaled when drawn).
    filter: Vec<rf_svg::FilterOp>,
    bounds: Rect,
    children: Vec<Node>,
}

#[derive(Debug)]
struct Raster {
    image: Arc<Image>,
    /// Where the picture goes, in the user space of `transform`.
    rect: Rect,
    /// The image's box when the picture covers it (`slice`): cut to it.
    cut: Option<Rect>,
    transform: Transform,
    opacity: f32,
}

#[derive(Debug)]
enum Node {
    Shape(Shape),
    Group(Box<Group>),
    Image(Box<Raster>),
    /// Laid out into shapes by `Picture::prepare_text`.
    Text(Box<rf_svg::Text>, OnceLock<Vec<Node>>),
}

/// Largest image inside an SVG, in pixels: a bound for hostile files.
const MAX_IMAGE_PIXELS: u64 = 16 << 20;
/// Most pixels of all the pictures inside one SVG together (64 MiB of
/// memory). A picture that would pass it is left out.
const MAX_SVG_PIXELS: u64 = 16 << 20;

/// Where an image of size `(w, h)` goes in `r` for `preserveAspectRatio`.
fn place_image(r: [f32; 4], w: f32, h: f32, align: Option<(f32, f32)>, slice: bool) -> Rect {
    let [x, y, bw, bh] = r;
    let Some((fx, fy)) = align else { return Rect::new(x, y, bw, bh) };
    let s = if slice { (bw / w).max(bh / h) } else { (bw / w).min(bh / h) };
    let (iw, ih) = (w * s, h * s);
    Rect::new(x + (bw - iw) * fx, y + (bh - ih) * fy, iw, ih)
}

/// The pictures inside one SVG while it is prepared: each file is decoded
/// once (the copies that `<use>` makes share the pixels), and all of them
/// together have a pixel limit.
struct Decoded {
    /// The decoded picture of each file (None: it could not be decoded),
    /// by the address of the file's bytes.
    images: std::collections::HashMap<*const u8, Option<Arc<Image>>>,
    /// Pixels that may still be decoded (`MAX_SVG_PIXELS`).
    pixels_left: u64,
}

impl Decoded {
    fn new(max_pixels: u64) -> Decoded {
        Decoded { images: Default::default(), pixels_left: max_pixels.min(MAX_SVG_PIXELS) }
    }

    fn image(&mut self, data: &Arc<[u8]>) -> Option<Arc<Image>> {
        let key = data.as_ptr();
        if let Some(known) = self.images.get(&key) {
            return known.clone();
        }
        // (the decoder checks the limit before it takes memory)
        let limit = MAX_IMAGE_PIXELS.min(self.pixels_left);
        let file = if limit == 0 { None } else { rf_image::with_pixel_limit(Some(limit), || rf_image::decode(data)).ok() };
        let image = file.map(|decoded| {
            let (w, h, pixels) = decoded.into_parts();
            self.pixels_left = self.pixels_left.saturating_sub(w as u64 * h as u64);
            Arc::new(Image::new(w, h, pixels))
        });
        self.images.insert(key, image.clone());
        image
    }
}

fn prepare(nodes: &[rf_svg::Node], decoded: &mut Decoded) -> Vec<Node> {
    nodes.iter().filter_map(|n| prepare_one(n, decoded)).collect()
}

fn shape_of(it: &rf_svg::Item) -> Shape {
    Shape {
        path: Arc::new(Path::new(verbs(&it.path))),
        transform: it.transform,
        fill: it.fill.as_ref().map(|p| (Src::new(p), fill_rule(it.fill_rule), it.fill_opacity)),
        stroke: it.stroke.as_ref().map(|s| (Src::new(&s.paint), stroke_style(s), s.opacity)),
        opacity: it.opacity,
        stroke_first: it.stroke_first,
        non_scaling: it.stroke.as_ref().is_some_and(|s| s.non_scaling),
    }
}

fn prepare_one(n: &rf_svg::Node, decoded: &mut Decoded) -> Option<Node> {
    Some(match n {
        rf_svg::Node::Shape(it) => Node::Shape(shape_of(it)),
        rf_svg::Node::Group(g) => {
            let r = |b: [f32; 4]| Rect::new(b[0], b[1], b[2], b[3]);
            let clip = g.mask.as_ref().and_then(|m| m.as_rect()).map(r);
            let mask = match (&g.mask, clip) {
                (Some(m), None) => Some((prepare(&m.nodes, decoded), m.luminance)),
                _ => None,
            };
            Node::Group(Box::new(Group {
                opacity: g.opacity,
                blend: blend(g.blend),
                mask,
                clip,
                filter: g.filter.clone(),
                bounds: r(g.bounds),
                children: prepare(&g.children, decoded),
            }))
        }
        rf_svg::Node::Image(i) => {
            let image = decoded.image(&i.data)?;
            let (w, h) = (image.width, image.height);
            let [x, y, bw, bh] = i.rect;
            // no size given: the image's own size
            let r = [x, y, if bw > 0.0 { bw } else { w as f32 }, if bh > 0.0 { bh } else { h as f32 }];
            let rect = place_image(r, w as f32, h as f32, i.align, i.slice);
            let cut = i.slice.then(|| Rect::new(r[0], r[1], r[2], r[3]));
            Node::Image(Box::new(Raster { image, rect, cut, transform: i.transform, opacity: i.opacity }))
        }
        rf_svg::Node::Text(t) => Node::Text(t.clone(), OnceLock::new()),
    })
}

fn blend(b: rf_svg::BlendMode) -> effect::BlendMode {
    use effect::BlendMode as B;
    match b {
        rf_svg::BlendMode::Normal => B::Normal,
        rf_svg::BlendMode::Multiply => B::Multiply,
        rf_svg::BlendMode::Screen => B::Screen,
        rf_svg::BlendMode::Overlay => B::Overlay,
        rf_svg::BlendMode::Darken => B::Darken,
        rf_svg::BlendMode::Lighten => B::Lighten,
        rf_svg::BlendMode::ColorDodge => B::ColorDodge,
        rf_svg::BlendMode::ColorBurn => B::ColorBurn,
        rf_svg::BlendMode::HardLight => B::HardLight,
        rf_svg::BlendMode::SoftLight => B::SoftLight,
        rf_svg::BlendMode::Difference => B::Difference,
        rf_svg::BlendMode::Exclusion => B::Exclusion,
    }
}

/// The renderer's filter for SVG steps, lengths scaled by `s`.
fn filter_of(ops: &[rf_svg::FilterOp], s: f32) -> effect::Filter {
    effect::filter(ops.iter().map(|op| match *op {
        rf_svg::FilterOp::Blur(b) => FilterOp::Blur(b * s),
        rf_svg::FilterOp::Matrix(m) => FilterOp::Color(ColorMatrix(m)),
        rf_svg::FilterOp::Saturate(v) => FilterOp::Color(ColorMatrix::saturate(v)),
        rf_svg::FilterOp::HueRotate(d) => FilterOp::Color(ColorMatrix::hue_rotate(d)),
        rf_svg::FilterOp::DropShadow { dx, dy, blur, color } => FilterOp::DropShadow { dx: dx * s, dy: dy * s, blur: blur * s, color },
    }))
}

/// Glyph outlines into SVG path commands: font units (y up) placed at a
/// pen position and scaled.
struct GlyphSink<'a> {
    out: &'a mut Vec<rf_svg::PathCmd>,
    x: f32,
    y: f32,
    k: f32,
}

impl GlyphSink<'_> {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.k, self.y - y * self.k)
    }
}

impl OutlineSink for GlyphSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.out.push(rf_svg::PathCmd::MoveTo(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.out.push(rf_svg::PathCmd::LineTo(x, y));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (cx, cy) = self.p(cx, cy);
        let (x, y) = self.p(x, y);
        self.out.push(rf_svg::PathCmd::QuadTo(cx, cy, x, y));
    }
    fn cubic_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (ax, ay) = self.p(ax, ay);
        let (bx, by) = self.p(bx, by);
        let (x, y) = self.p(x, y);
        self.out.push(rf_svg::PathCmd::CubicTo(ax, ay, bx, by, x, y));
    }
    fn close(&mut self) {
        self.out.push(rf_svg::PathCmd::Close);
    }
}
/// One span of a `text` laid out (see [`text_runs`]).
struct Run {
    /// The outlines of its glyphs (empty when not asked for).
    cmds: Vec<rf_svg::PathCmd>,
    /// The advance of its glyphs.
    width: f32,
    /// Its chunk: the spans from one with an `x` to the next one with an `x`.
    chunk: usize,
    /// Where it starts on the baseline, in the text's user space.
    x: f32,
    y: f32,
    /// The font's ascent and descent at the span's size.
    ascent: f32,
    descent: f32,
}

/// The spans of a `text` laid out with the fonts (`outlines`: with the
/// outlines of the glyphs), and the move of each chunk for `text-anchor`.
fn text_runs(t: &rf_svg::Text, tf: &TextFonts, outlines: bool) -> (Vec<Run>, Vec<f32>) {
    // first the runs and their advances, then the chunks for `text-anchor`
    let mut runs: Vec<Run> = Vec::new();
    let (mut pen_x, mut pen_y) = (0.0f32, 0.0f32);
    let mut chunk = 0usize;
    for s in &t.spans {
        if s.x.is_some() && !runs.is_empty() {
            chunk += 1;
        }
        pen_x = s.x.unwrap_or(pen_x) + s.dx;
        pen_y = s.y.unwrap_or(pen_y) + s.dy;
        let family = if s.family.is_empty() { "sans-serif" } else { &s.family };
        let font = tf.fonts.match_css_weight(family, s.weight, s.italic, tf.sans, tf.mono);
        let style = rf_text::TextStyle { font, size: s.font_size, letter_spacing: s.letter_spacing, ..Default::default() };
        let layout = rf_text::layout(tf.fonts, &[rf_text::Span { text: &s.text, style }], &rf_text::LayoutOptions::default());
        let baseline = layout.lines.first().map_or(0.0, |l| l.baseline);
        let mut cmds = Vec::new();
        if outlines {
            for g in &layout.glyphs {
                let Some(f) = tf.fonts.get(g.font) else { continue };
                let k = g.size / f.metrics().units_per_em.max(1) as f32;
                let mut sink = GlyphSink { out: &mut cmds, x: pen_x + g.x, y: pen_y + g.y - baseline, k };
                tf.fonts.outline(g.font, g.glyph, &rf_text::Fit::default(), &mut sink);
            }
        }
        let (ascent, descent) = match tf.fonts.get(font) {
            Some(f) => {
                let m = f.metrics();
                let k = s.font_size / m.units_per_em.max(1) as f32;
                (m.ascender * k, -m.descender * k)
            }
            None => (s.font_size * 0.8, s.font_size * 0.2),
        };
        runs.push(Run { cmds, width: layout.width, chunk, x: pen_x, y: pen_y, ascent, descent });
        pen_x += layout.width;
    }
    let shift = |c: usize| -> f32 {
        let w: f32 = runs.iter().filter(|r| r.chunk == c).map(|r| r.width).sum();
        match t.anchor {
            rf_svg::Anchor::Start => 0.0,
            rf_svg::Anchor::Middle => -w / 2.0,
            rf_svg::Anchor::End => -w,
        }
    };
    let shifts: Vec<f32> = (0..=chunk).map(shift).collect();
    (runs, shifts)
}

/// The box of a `text` element as `getBoundingClientRect` gives it in a
/// browser: `[x, y, w, h]` in the text's user space, the advance of its
/// glyphs placed by `text-anchor`, from the font's ascent above the
/// baseline to its descent below. As in Chromium, the ascent and the
/// descent are whole pixels of the font at the size it is drawn
/// (`Text::transform`). The same layout as the drawing.
pub fn text_box(t: &rf_svg::Text, tf: &TextFonts) -> Option<[f32; 4]> {
    let (runs, shifts) = text_runs(t, tf, false);
    // (the size of one user unit in the picture)
    let m = t.transform;
    let scale = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
    let round = |v: f32| if scale > 0.0 && scale.is_finite() { (v * scale).round() / scale } else { v };
    let mut acc: Option<[f32; 4]> = None;
    for r in &runs {
        let (ascent, descent) = (round(r.ascent), round(r.descent));
        let b = [r.x + shifts[r.chunk], r.y - ascent, r.width, ascent + descent];
        acc = Some(match acc {
            None => b,
            Some(a) => {
                let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
                let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
                [x0, y0, x1 - x0, y1 - y0]
            }
        });
    }
    acc
}

/// Lay out a `text` element into shapes: one per span (all its glyphs in
/// one path), in the text's user space.
fn layout_text(t: &rf_svg::Text, tf: &TextFonts) -> Vec<Node> {
    let (runs, shifts) = text_runs(t, tf, true);
    let mut out = Vec::new();
    for (run, s) in runs.into_iter().zip(&t.spans) {
        if run.cmds.is_empty() {
            continue;
        }
        let dx = shifts[run.chunk];
        let mut tr = t.transform;
        tr[4] += tr[0] * dx;
        tr[5] += tr[1] * dx;
        let item = rf_svg::Item {
            path: run.cmds,
            transform: tr,
            fill: s.fill.clone(),
            fill_rule: rf_svg::FillRule::NonZero,
            fill_opacity: s.fill_opacity,
            stroke: s.stroke.clone(),
            opacity: t.opacity,
            stroke_first: false,
        };
        out.push(Node::Shape(shape_of(&item)));
    }
    out
}

/// An SVG made ready to draw: paths built once, images decoded once, text
/// laid out once by [`Picture::prepare_text`].
#[derive(Debug)]
pub struct Picture {
    pub width: f32,
    pub height: f32,
    nodes: Vec<Node>,
    has_text: bool,
    /// Bytes of the pictures inside (4 per pixel, each file once).
    pixel_bytes: u64,
}

impl Picture {
    /// About the bytes the picture holds (its top-level nodes), for memory reports.
    pub fn heap_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>()
    }

    /// About all the bytes the picture holds: its nodes, its paths and
    /// the pixels of the pictures inside it. For limits on content that
    /// is not trusted (a walk over the nodes: call it once).
    pub fn memory_bytes(&self) -> u64 {
        fn walk(nodes: &[Node]) -> u64 {
            let mut sum = std::mem::size_of_val(nodes) as u64;
            for n in nodes {
                sum += match n {
                    Node::Shape(s) => std::mem::size_of_val(&s.path.verbs[..]) as u64,
                    Node::Group(g) => size_of::<Group>() as u64 + walk(&g.children) + g.mask.as_ref().map_or(0, |(m, _)| walk(m)),
                    Node::Image(_) => size_of::<Raster>() as u64,
                    Node::Text(..) => size_of::<rf_svg::Text>() as u64,
                };
            }
            sum
        }
        walk(&self.nodes) + self.pixel_bytes
    }
}

fn any_text(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(..) => true,
        Node::Group(g) => any_text(&g.children) || g.mask.as_ref().is_some_and(|(m, _)| any_text(m)),
        _ => false,
    })
}

fn lay_out(nodes: &[Node], tf: &TextFonts) {
    for n in nodes {
        match n {
            Node::Text(t, laid) => {
                laid.get_or_init(|| layout_text(t, tf));
            }
            Node::Group(g) => {
                lay_out(&g.children, tf);
                if let Some((m, _)) = &g.mask {
                    lay_out(m, tf);
                }
            }
            _ => {}
        }
    }
}

impl Picture {
    pub fn new(svg: &rf_svg::Svg) -> Picture {
        Picture::with_pixel_limit(svg, MAX_SVG_PIXELS)
    }

    /// [`Picture::new`] with a lower limit for the pixels of all the
    /// pictures inside the SVG together (never more than 16 million). A
    /// picture inside that would pass the limit is left out.
    pub fn with_pixel_limit(svg: &rf_svg::Svg, max_pixels: u64) -> Picture {
        let mut decoded = Decoded::new(max_pixels);
        let nodes = prepare(&svg.nodes, &mut decoded);
        let pixel_bytes = decoded.images.values().flatten().map(|i| i.pixels.len() as u64 * 4).sum();
        Picture { width: svg.width.max(0.0), height: svg.height.max(0.0), has_text: any_text(&nodes), nodes, pixel_bytes }
    }

    /// The picture has `text` elements (they need [`Picture::prepare_text`]).
    pub fn has_text(&self) -> bool {
        self.has_text
    }

    /// Lay out the `text` elements with these fonts (the first call wins).
    /// Text that was not laid out is not drawn. Cheap when done or when
    /// there is no text.
    pub fn prepare_text(&self, tf: &TextFonts) {
        if self.has_text {
            lay_out(&self.nodes, tf);
        }
    }

    pub fn parse(src: &str) -> Result<Picture, rf_svg::Error> {
        Ok(Picture::new(&rf_svg::parse(src)?))
    }

    /// The transform that fits the picture into `rect`, centred.
    pub fn place(&self, rect: Rect) -> Option<Transform> {
        if self.width <= 0.0 || self.height <= 0.0 {
            return None;
        }
        let Rect { x, y, width: w, height: h } = rect;
        let s = (w / self.width).min(h / self.height);
        Some([s, 0.0, 0.0, s, x + (w - self.width * s) / 2.0, y + (h - self.height * s) / 2.0])
    }

    /// Draw into `dl`, fitted and centred in `rect`.
    pub fn draw(&self, dl: &mut DisplayList, rect: Rect, env: &DrawEnv) {
        if let Some(place) = self.place(rect) {
            self.draw_with(dl, &place, env);
        }
    }

    /// Draw into `dl` with SVG viewport coordinates mapped by `place` (a
    /// scale that is the same on both axes, and a move).
    pub fn draw_with(&self, dl: &mut DisplayList, place: &Transform, env: &DrawEnv) {
        let s = (place[0] * place[3] - place[1] * place[2]).abs().sqrt();
        let cx = Cx { place, s, env };
        cx.nodes(dl, &self.nodes, env.opacity);
    }
}

struct Cx<'a> {
    place: &'a Transform,
    s: f32,
    env: &'a DrawEnv<'a>,
}

impl Cx<'_> {
    fn rect(&self, r: &Rect) -> Rect {
        map_rect(self.place, r)
    }

    fn nodes(&self, dl: &mut DisplayList, nodes: &[Node], opacity: f32) {
        for n in nodes {
            match n {
                Node::Shape(sh) => self.shape(dl, sh, opacity, false),
                Node::Group(g) => self.group(dl, g, opacity),
                Node::Image(i) => {
                    let t = mul(self.place, &i.transform);
                    let op = opacity * i.opacity;
                    if op <= 0.0 {
                        continue;
                    }
                    let axis = t[1] == 0.0 && t[2] == 0.0 && t[0] > 0.0 && t[3] > 0.0;
                    if axis {
                        if let Some(c) = &i.cut {
                            dl.push_clip(map_rect(&t, c), 0.0);
                        }
                        dl.image_with_opacity(map_rect(&t, &i.rect), i.image.clone(), op);
                        if i.cut.is_some() {
                            dl.pop_clip();
                        }
                    } else {
                        dl.push_transform(t, false);
                        if let Some(c) = &i.cut {
                            dl.push_clip(*c, 0.0);
                        }
                        dl.image_with_opacity(i.rect, i.image.clone(), op);
                        if i.cut.is_some() {
                            dl.pop_clip();
                        }
                        dl.pop_transform();
                    }
                }
                Node::Text(_, laid) => {
                    if let Some(shapes) = laid.get() {
                        self.nodes(dl, shapes, opacity);
                    }
                }
            }
        }
    }

    fn shape(&self, dl: &mut DisplayList, sh: &Shape, opacity: f32, lum: bool) {
        let op = opacity * sh.opacity;
        if op <= 0.0 {
            return;
        }
        let paint = |src: &Src, extra: f32| -> Option<Paint> {
            let p = fade(&src.resolve(self.env)?, op * extra);
            Some(if lum { map_colors(&p, luminance) } else { p })
        };
        let fill = sh.fill.as_ref().and_then(|(p, r, o)| Some((paint(p, *o)?, *r)));
        let mut stroke = sh.stroke.as_ref().and_then(|(p, st, o)| Some((paint(p, *o)?, st.clone())));
        // non-scaling-stroke: the path is drawn scaled by the place, its
        // stroke width is not
        if sh.non_scaling
            && self.s > 1e-6
            && let Some((_, st)) = &mut stroke
        {
            st.width /= self.s;
            st.dash = st.dash.iter().map(|d| d / self.s).collect();
            st.dash_offset /= self.s;
        }
        let t = mul(self.place, &sh.transform);
        if sh.stroke_first && fill.is_some() && stroke.is_some() {
            dl.path(sh.path.clone(), t, None, stroke);
            dl.path(sh.path.clone(), t, fill, None);
        } else if fill.is_some() || stroke.is_some() {
            dl.path(sh.path.clone(), t, fill, stroke);
        }
    }

    /// The mask of a group with `bounds` (device coordinates) as a drawing
    /// whose alpha is what stays of the group.
    fn mask(&self, nodes: &[Node], luminance: bool, bounds: Rect) -> DisplayList {
        let mut m = DisplayList::new();
        match nodes {
            // one paint of one shape: its colour can become an alpha on its own
            [Node::Shape(sh)] if luminance && sh.fill.is_some() != sh.stroke.is_some() => self.shape(&mut m, sh, 1.0, true),
            _ if luminance => {
                // the luminance of the whole picture of the mask, not of each
                // paint: a black shape over a white one hides what is under it
                let mut picture = DisplayList::new();
                self.nodes(&mut picture, nodes, 1.0);
                let picture = Arc::new(picture);
                let filter = effect::filter([FilterOp::Color(ColorMatrix::LUMINANCE_TO_ALPHA)]);
                // (the picture's own alpha multiplies the luminance)
                m.push_layer(Layer { filter: Some(filter), mask: Some(picture.clone()), ..Layer::new(bounds) });
                m.list(picture, (0.0, 0.0));
                m.pop_layer();
            }
            _ => self.nodes(&mut m, nodes, 1.0),
        }
        m
    }

    fn group(&self, dl: &mut DisplayList, g: &Group, opacity: f32) {
        let op = opacity * g.opacity;
        if op <= 0.0 {
            return;
        }
        if let Some(c) = &g.clip {
            dl.push_clip(self.rect(c), 0.0);
        }
        let layered = op < 1.0 || g.blend != effect::BlendMode::Normal || !g.filter.is_empty() || g.mask.is_some();
        if layered {
            let bounds = self.rect(&g.bounds);
            let mut layer = Layer::new(bounds);
            layer.opacity = op;
            layer.blend = g.blend;
            if !g.filter.is_empty() {
                layer.filter = Some(filter_of(&g.filter, self.s));
            }
            if let Some((nodes, luminance)) = &g.mask {
                layer.mask = Some(Arc::new(self.mask(nodes, *luminance, bounds)));
            }
            dl.push_layer(layer);
            self.nodes(dl, &g.children, 1.0);
            dl.pop_layer();
        } else {
            self.nodes(dl, &g.children, op);
        }
        if g.clip.is_some() {
            dl.pop_clip();
        }
    }
}

/// A short text that names the commands of a display list: for golden
/// files of drawn SVGs (the kinds of commands in order, nested).
pub fn outline_of(dl: &DisplayList) -> String {
    use crate::Cmd;
    let mut out = String::new();
    let mut depth = 0usize;
    for c in dl.flatten().cmds.iter() {
        let line = match c {
            Cmd::Path { fill, stroke, .. } => {
                let kind = |p: &Paint| match p {
                    Paint::Solid(c) => format!("#{c:08x}"),
                    Paint::Linear { .. } => "linear".into(),
                    Paint::Radial { .. } => "radial".into(),
                };
                format!(
                    "path{}{}",
                    fill.as_ref().map(|(p, _)| format!(" fill {}", kind(p))).unwrap_or_default(),
                    stroke.as_ref().map(|(p, s)| format!(" stroke {} {}", kind(p), s.width)).unwrap_or_default()
                )
            }
            Cmd::PushClip { rect, .. } => format!("clip {} {} {} {}", rect.x, rect.y, rect.width, rect.height),
            Cmd::PushLayer(l) => format!(
                "layer opacity {}{}{}{}",
                l.opacity,
                if l.blend != effect::BlendMode::Normal { format!(" {:?}", l.blend) } else { String::new() },
                l.filter.as_ref().map(|f| format!(" filter {}", f.len())).unwrap_or_default(),
                if l.mask.is_some() { " mask" } else { "" }
            ),
            Cmd::Image { .. } => "image".into(),
            Cmd::PushTransform { .. } => "transform".into(),
            Cmd::PopClip | Cmd::PopLayer | Cmd::PopTransform => {
                depth = depth.saturating_sub(1);
                continue;
            }
            other => format!("{other:?}").split([' ', '(', '{']).next().unwrap_or("").to_string(),
        };
        out.push_str(&"  ".repeat(depth));
        out.push_str(&line);
        out.push('\n');
        if matches!(c, Cmd::PushClip { .. } | Cmd::PushLayer(_) | Cmd::PushTransform { .. }) {
            depth += 1;
        }
    }
    out
}
