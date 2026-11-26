//! Vector images: SVG parsed once into display-list paths, then reused.

use rf_render::{DisplayList, Rect, FillRule, LineCap, LineJoin, Paint, Path, PathVerb, Spread, StrokeStyle, Transform, mul, with_opacity};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// A paint that may still say "use the node's color".
#[derive(Debug)]
enum Src {
    Current,
    Paint(Paint),
}

#[derive(Debug)]
struct Item {
    path: Arc<Path>,
    transform: Transform,
    fill: Option<(Src, FillRule, f32)>,
    stroke: Option<(Src, StrokeStyle, f32)>,
    opacity: f32,
}

/// A parsed SVG, ready to draw at any size.
#[derive(Debug)]
pub struct VectorImage {
    pub width: f32,
    pub height: f32,
    items: Vec<Item>,
}

impl VectorImage {
    pub fn parse(src: &str) -> Result<VectorImage, rf_svg::Error> {
        let svg = rf_svg::parse(src)?;
        let items = svg
            .items
            .into_iter()
            .map(|it| Item {
                path: Arc::new(Path::new(it.path.iter().map(verb).collect())),
                transform: it.transform,
                fill: it.fill.map(|p| (src_paint(p), rule(it.fill_rule), it.fill_opacity)),
                stroke: it.stroke.map(|s| {
                    let style = StrokeStyle {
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
                        dash: s.dash.into(),
                        dash_offset: s.dash_offset,
                    };
                    (src_paint(s.paint), style, s.opacity)
                }),
                opacity: it.opacity,
            })
            .collect();
        Ok(VectorImage { width: svg.width.max(0.0), height: svg.height.max(0.0), items })
    }


    /// Draw into `dl`, fitted and centered in `rect`.
    pub fn draw(&self, dl: &mut DisplayList, rect: Rect, current_color: u32, opacity: f32) {
        let Rect { x, y, width: w, height: h } = rect;
        if self.width <= 0.0 || self.height <= 0.0 {
            return;
        }
        let s = (w / self.width).min(h / self.height);
        let place: Transform = [s, 0.0, 0.0, s, x + (w - self.width * s) / 2.0, y + (h - self.height * s) / 2.0];
        for it in &self.items {
            let op = opacity * it.opacity;
            let resolve = |p: &Src, extra: f32| match p {
                Src::Current => Paint::Solid(with_opacity(current_color, op * extra)),
                Src::Paint(p) => fade(p, op * extra),
            };
            let fill = it.fill.as_ref().map(|(p, r, o)| (resolve(p, *o), *r));
            let stroke = it.stroke.as_ref().map(|(p, st, o)| (resolve(p, *o), st.clone()));
            dl.path(it.path.clone(), mul(&place, &it.transform), fill, stroke);
        }
    }
}

fn verb(c: &rf_svg::PathCmd) -> PathVerb {
    match *c {
        rf_svg::PathCmd::MoveTo(x, y) => PathVerb::MoveTo(x, y),
        rf_svg::PathCmd::LineTo(x, y) => PathVerb::LineTo(x, y),
        rf_svg::PathCmd::QuadTo(a, b, x, y) => PathVerb::QuadTo(a, b, x, y),
        rf_svg::PathCmd::CubicTo(a, b, c, d, x, y) => PathVerb::CubicTo(a, b, c, d, x, y),
        rf_svg::PathCmd::Close => PathVerb::Close,
    }
}

fn rule(r: rf_svg::FillRule) -> FillRule {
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

fn src_paint(p: rf_svg::Paint) -> Src {
    let stops = |s: &[rf_svg::Stop]| -> Arc<[(f32, u32)]> { s.iter().map(|s| (s.offset, s.color)).collect() };
    match p {
        rf_svg::Paint::Color(c) => Src::Paint(Paint::Solid(c)),
        rf_svg::Paint::CurrentColor => Src::Current,
        rf_svg::Paint::Linear { x1, y1, x2, y2, stops: st, spread: sp, transform } => {
            Src::Paint(Paint::Linear { x1, y1, x2, y2, stops: stops(&st), spread: spread(sp), transform })
        }
        rf_svg::Paint::Radial { cx, cy, r, fx, fy, stops: st, spread: sp, transform } => {
            Src::Paint(Paint::Radial { cx, cy, r, fx, fy, stops: stops(&st), spread: spread(sp), transform })
        }
    }
}

/// Apply opacity to a paint.
fn fade(p: &Paint, op: f32) -> Paint {
    if op >= 1.0 {
        return p.clone();
    }
    let f = |s: &Arc<[(f32, u32)]>| -> Arc<[(f32, u32)]> { s.iter().map(|&(o, c)| (o, with_opacity(c, op))).collect() };
    match p {
        Paint::Solid(c) => Paint::Solid(with_opacity(*c, op)),
        Paint::Linear { x1, y1, x2, y2, stops, spread, transform } => {
            Paint::Linear { x1: *x1, y1: *y1, x2: *x2, y2: *y2, stops: f(stops), spread: *spread, transform: *transform }
        }
        Paint::Radial { cx, cy, r, fx, fy, stops, spread, transform } => {
            Paint::Radial { cx: *cx, cy: *cy, r: *r, fx: *fx, fy: *fy, stops: f(stops), spread: *spread, transform: *transform }
        }
    }
}

/// Something with a natural size drawn into a box: an SVG or app pixels.
#[derive(Clone, Debug)]
pub enum Graphic {
    Vector(Arc<VectorImage>),
    Pixels(Arc<rf_render::Image>),
}

impl Graphic {
    pub fn natural_size(&self) -> (f32, f32) {
        match self {
            Graphic::Vector(v) => (v.width, v.height),
            Graphic::Pixels(p) => (p.width as f32, p.height as f32),
        }
    }

    /// Size for a layout box: the natural size, or one side given and the
    /// other from the aspect ratio.
    pub fn size_for(&self, width: Option<f32>, height: Option<f32>) -> (f32, f32) {
        let (nw, nh) = self.natural_size();
        let aspect = if nh > 0.0 { nw / nh } else { 1.0 };
        match (width, height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, if aspect > 0.0 { w / aspect } else { 0.0 }),
            (None, Some(h)) => (h * aspect, h),
            (None, None) => (nw, nh),
        }
    }
}

/// Where an image of natural size `(nw, nh)` goes in `box_` for a CSS `fit`.
/// `cover` returns a rect larger than the box (the caller clips).
pub fn fit_rect(box_: Rect, nw: f32, nh: f32, fit: &str) -> Rect {
    if nw <= 0.0 || nh <= 0.0 {
        return box_;
    }
    let s = match fit {
        "fill" => return box_,
        "none" => 1.0,
        "cover" => (box_.width / nw).max(box_.height / nh),
        _ => (box_.width / nw).min(box_.height / nh), // contain
    };
    let (w, h) = (nw * s, nh * s);
    Rect::new(box_.x + (box_.width - w) / 2.0, box_.y + (box_.height - h) / 2.0, w, h)
}

/// Named images plus a cache of inline sources (parsed once).
#[derive(Default)]
pub(crate) struct VectorStore {
    named: HashMap<String, Arc<VectorImage>>,
    inline: RefCell<HashMap<String, Option<Arc<VectorImage>>>>,
}

impl VectorStore {
    pub fn add(&mut self, name: &str, image: VectorImage) {
        self.named.insert(name.to_string(), Arc::new(image));
    }

    /// Resolve a `src` value: inline source or a registered name.
    pub fn get(&self, src: &str) -> Result<Arc<VectorImage>, String> {
        let s = src.trim_start();
        if !s.starts_with('<') {
            return self.named.get(src).cloned().ok_or_else(|| format!("svg: no image named '{src}' (register it with Ui::add_svg)"));
        }
        if let Some(hit) = self.inline.borrow().get(src) {
            return hit.clone().ok_or_else(|| "svg: invalid inline source".into());
        }
        let parsed = VectorImage::parse(src);
        let err = parsed.as_ref().err().map(|e| format!("svg: {}:{}: {}", e.line, e.col, e.message));
        self.inline.borrow_mut().insert(src.to_string(), parsed.ok().map(Arc::new));
        match err {
            Some(e) => Err(e),
            None => Ok(self.inline.borrow()[src].clone().unwrap()),
        }
    }
}
