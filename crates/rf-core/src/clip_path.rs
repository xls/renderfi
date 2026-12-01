//! CSS `clip-path`: a basic shape (`inset()`, `rect()`, `xywh()`,
//! `circle()`, `ellipse()`, `polygon()`, `path()`, `shape()`) in a
//! reference box, the reference box alone, or `url()` to an SVG
//! `clipPath`. Only what is inside the shape is drawn and can be hit.
//!
//! [`ClipPath::geometry_in`] turns a value into a [`ClipShape`] in px for
//! the boxes of one node. A rounded box is a plain clip for the
//! renderers; the other shapes are masks.

use crate::effects::{lerp, split_top};
use crate::style::split_spaces;
use rf_layout::{DimExpr, Dimension};
use rf_svg::PathCmd;
use std::sync::Arc;

/// The box a shape is measured in (CSS `<geometry-box>`). For a box
/// that is not SVG, `fill-box` is the content box and `stroke-box` and
/// `view-box` are the border box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum RefBox {
    #[default]
    Border,
    Padding,
    Content,
    Margin,
}

impl RefBox {
    pub fn parse(s: &str) -> Option<RefBox> {
        Some(match s {
            "border-box" | "stroke-box" | "view-box" => RefBox::Border,
            "padding-box" => RefBox::Padding,
            "content-box" | "fill-box" => RefBox::Content,
            "margin-box" => RefBox::Margin,
            _ => return None,
        })
    }
}

/// The boxes of a node, with the corner of its border box at 0,0: each
/// x0 y0 x1 y1. `radii` are the corners of the border box (across, down;
/// top left first, then clockwise).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ClipBoxes {
    pub border: [f32; 4],
    pub padding: [f32; 4],
    pub content: [f32; 4],
    pub margin: [f32; 4],
    pub radii: [[f32; 2]; 4],
}

impl ClipBoxes {
    /// Only a border box `width x height`, without corners: the other
    /// boxes are the same box.
    pub fn border(width: f32, height: f32) -> ClipBoxes {
        let b = [0.0, 0.0, width, height];
        ClipBoxes { border: b, padding: b, content: b, margin: b, radii: [[0.0; 2]; 4] }
    }

    pub fn rect(&self, b: RefBox) -> [f32; 4] {
        match b {
            RefBox::Border => self.border,
            RefBox::Padding => self.padding,
            RefBox::Content => self.content,
            RefBox::Margin => self.margin,
        }
    }

    /// The corners of the box `b`: those of the border box, made smaller
    /// inside it (by the distance to its edge) and larger outside it, as
    /// CSS does for the padding box and the margin box.
    pub fn radii(&self, b: RefBox) -> [[f32; 2]; 4] {
        let r = self.rect(b);
        let o = self.border;
        // how far the box is inside the border box at each side: top, right, bottom, left
        let d = [r[1] - o[1], o[2] - r[2], o[3] - r[3], r[0] - o[0]];
        // the sides that meet at each corner (across, down)
        let sides = [(3, 0), (1, 0), (1, 2), (3, 2)];
        std::array::from_fn(|i| {
            let (a, b) = sides[i];
            let grow = |v: f32, by: f32| if by < 0.0 && v > 0.0 { v - by } else { (v - by).max(0.0) };
            [grow(self.radii[i][0], d[a]), grow(self.radii[i][1], d[b])]
        })
    }
}

/// A length of a shape: px plus a percentage, or a math expression
/// (`min()`, `max()`, `clamp()`, ... with a percentage inside) from the
/// table of rf-layout. A percentage is of the reference box (the width
/// for x, the height for y), as `calc()` and the rest of CSS.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ShapeLen {
    pub px: f32,
    pub percent: f32,
    /// 0: none, else the number of the expression plus 1 (then `px` and
    /// `percent` are 0).
    pub expr: u32,
}

impl ShapeLen {
    pub const ZERO: ShapeLen = ShapeLen { px: 0.0, percent: 0.0, expr: 0 };
    pub const HALF: ShapeLen = ShapeLen::percent(50.0);

    pub const fn px(px: f32) -> ShapeLen {
        ShapeLen { px, percent: 0.0, expr: 0 }
    }

    pub const fn percent(percent: f32) -> ShapeLen {
        ShapeLen { px: 0.0, percent, expr: 0 }
    }

    fn from_dimension(d: Dimension) -> Option<ShapeLen> {
        Some(match d {
            Dimension::Expr(id) => ShapeLen { px: 0.0, percent: 0.0, expr: id + 1 },
            d => {
                let (percent, px) = d.linear()?;
                ShapeLen { px, percent, expr: 0 }
            }
        })
    }

    /// `12px`, `50%`, `calc(100% - 14px)`, `min(100%, 40px)`, ...
    pub fn parse(s: &str) -> Option<ShapeLen> {
        ShapeLen::from_dimension(crate::style::dimension(crate::value::Length::parse(s.trim())?))
    }

    /// False for a length that is below 0 for every box (`-5px`, `-10%`).
    /// A mixed one (`calc(50% - 10px)`) and an expression are cut at 0
    /// when they are used.
    pub fn not_negative(&self) -> bool {
        self.px >= 0.0 || self.percent > 0.0
    }

    /// The length in px, with percentages of `base`.
    pub fn resolve(self, base: f32) -> f32 {
        if self.expr == 0 { self.px + self.percent * base / 100.0 } else { rf_layout::eval_expr(self.expr - 1, base).unwrap_or(0.0) }
    }

    /// `percent` % + `px` + the sum of `k * term`.
    pub fn affine(percent: f32, px: f32, terms: &[(f32, ShapeLen)]) -> ShapeLen {
        if terms.iter().all(|t| t.1.expr == 0) {
            return terms.iter().fold(ShapeLen { px, percent, expr: 0 }, |a, (k, t)| ShapeLen { px: a.px + k * t.px, percent: a.percent + k * t.percent, expr: 0 });
        }
        let mut sum = vec![DimExpr::Linear(percent, px)];
        for (k, t) in terms {
            let e = if t.expr == 0 { DimExpr::Linear(t.percent, t.px) } else { rf_layout::expr_of(t.expr - 1).unwrap_or(DimExpr::Linear(0.0, 0.0)) };
            sum.push(DimExpr::Scale(*k, Box::new(e)));
        }
        ShapeLen::from_dimension(DimExpr::Sum(sum).dimension()).unwrap_or(ShapeLen::ZERO)
    }

    /// The value between two. `None` when an expression is not the same
    /// in both: it does not blend.
    pub fn mix(self, to: ShapeLen, t: f32) -> Option<ShapeLen> {
        if self.expr == 0 && to.expr == 0 {
            Some(ShapeLen { px: lerp(self.px, to.px, t), percent: lerp(self.percent, to.percent, t), expr: 0 })
        } else if self == to {
            Some(self)
        } else {
            None
        }
    }
}

/// The size of a `circle()` or `ellipse()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeRadius {
    Len(ShapeLen),
    ClosestSide,
    FarthestSide,
}

impl ShapeRadius {
    fn parse(s: &str) -> Option<ShapeRadius> {
        match s {
            "closest-side" => Some(ShapeRadius::ClosestSide),
            "farthest-side" => Some(ShapeRadius::FarthestSide),
            _ => ShapeLen::parse(s).filter(ShapeLen::not_negative).map(ShapeRadius::Len),
        }
    }

    fn mix(self, to: ShapeRadius, t: f32) -> Option<ShapeRadius> {
        match (self, to) {
            (ShapeRadius::Len(a), ShapeRadius::Len(b)) => a.mix(b, t).map(ShapeRadius::Len),
            (a, b) if a == b => Some(a),
            _ => None,
        }
    }

    /// The radius in px: `near` and `far` are the distances to the
    /// nearest and the farthest side, `base` is what a percentage is of.
    fn resolve(self, near: f32, far: f32, base: f32) -> f32 {
        match self {
            ShapeRadius::Len(l) => l.resolve(base).max(0.0),
            ShapeRadius::ClosestSide => near,
            ShapeRadius::FarthestSide => far,
        }
    }
}

/// One command of `shape()`. `by`: the points are from the current point
/// (else from the top left corner of the reference box).
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeCmd {
    pub verb: ShapeVerb,
    pub by: bool,
    /// The end point first, then the control points. `hline` and `vline`
    /// use x and y of the first point only.
    pub points: Vec<(ShapeLen, ShapeLen)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeVerb {
    Move,
    Line,
    HLine,
    VLine,
    /// One or two control points.
    Curve,
    /// No control point, or one.
    Smooth,
    /// `of` radii (in `points[1]`), and how the arc goes.
    Arc { large: bool, clockwise: bool, rotate: f32 },
    Close,
}

/// A basic shape (see the module text).
#[derive(Clone, Debug, PartialEq)]
pub enum BasicShape {
    /// `inset(top right bottom left round radii)`; also `rect()` and
    /// `xywh()`. The corners: top left first, then clockwise, each
    /// (across, down).
    Inset { top: ShapeLen, right: ShapeLen, bottom: ShapeLen, left: ShapeLen, radii: [[ShapeLen; 2]; 4] },
    Circle { radius: ShapeRadius, x: ShapeLen, y: ShapeLen },
    Ellipse { rx: ShapeRadius, ry: ShapeRadius, x: ShapeLen, y: ShapeLen },
    Polygon { even_odd: bool, points: Vec<(ShapeLen, ShapeLen)> },
    /// `path()`: SVG path data in px of the reference box.
    Path { even_odd: bool, cmds: Arc<[PathCmd]> },
    /// `shape()`: commands with lengths and percentages.
    Shape { even_odd: bool, from: (ShapeLen, ShapeLen), cmds: Vec<ShapeCmd> },
}

/// A `clip-path` value.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPath {
    /// A basic shape in a reference box.
    Shape(BasicShape, RefBox),
    /// The reference box alone, with its rounded corners.
    Box(RefBox),
    /// `url(#id)` or `url(file.svg#id)`: an SVG `clipPath`.
    Url(String),
}

/// A part of a [`ClipShape::Path`]: a path in px and its fill rule.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPart {
    pub cmds: Vec<PathCmd>,
    pub even_odd: bool,
}

/// A `clip-path` in px (see [`ClipPath::geometry_in`]), with the corner
/// of the border box at 0,0.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipShape {
    /// A rounded rectangle x0 y0 x1 y1 with one radius: a renderer clips
    /// to it without a mask.
    Round { rect: [f32; 4], radius: f32 },
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
    /// A polygon with the nonzero rule.
    Polygon(Vec<(f32, f32)>),
    /// Paths: what is inside one of them is inside the shape.
    Path(Vec<ClipPart>),
}

/// A place (`x y`, as `background-position`): keywords or lengths with math.
fn place(s: &str) -> Option<(ShapeLen, ShapeLen)> {
    crate::deco::parse_position_with(s, ShapeLen::parse, [ShapeLen::ZERO, ShapeLen::HALF, ShapeLen::percent(100.0)])
}

/// The words before `at`, and the place after it (the middle without one).
fn shape_and_place(args: &str) -> Option<(Vec<&str>, ShapeLen, ShapeLen)> {
    let words: Vec<&str> = split_spaces(args);
    let at = words.iter().position(|w| *w == "at").unwrap_or(words.len());
    let (x, y) = if at == words.len() { (ShapeLen::HALF, ShapeLen::HALF) } else { place(&words[at + 1..].join(" ")).filter(|_| at + 1 < words.len())? };
    Some((words[..at].to_vec(), x, y))
}

/// The corners of `round ...` (the syntax of `border-radius`).
fn parse_radii(words: &[&str]) -> Option<[[ShapeLen; 2]; 4]> {
    let four = |v: &[&str]| -> Option<[ShapeLen; 4]> {
        let l: Vec<ShapeLen> = v.iter().map(|w| ShapeLen::parse(w).filter(ShapeLen::not_negative)).collect::<Option<_>>()?;
        Some(match l[..] {
            [a] => [a; 4],
            [a, b] => [a, b, a, b],
            [a, b, c] => [a, b, c, b],
            [a, b, c, d] => [a, b, c, d],
            _ => return None,
        })
    };
    let slash = words.iter().position(|w| *w == "/");
    let (across, down) = match slash {
        Some(i) => (four(&words[..i])?, four(&words[i + 1..])?),
        None => {
            let a = four(words)?;
            (a, a)
        }
    };
    Some(std::array::from_fn(|i| [across[i], down[i]]))
}

/// A fill rule at the start of the arguments (`evenodd,` or `nonzero,`),
/// and the arguments after it.
fn fill_rule(args: &str) -> (bool, &str) {
    let parts = split_top(args, ',');
    match parts.first().map(|p| p.trim()) {
        Some("evenodd") => (true, args.split_once(',').map_or("", |(_, r)| r.trim())),
        Some("nonzero") => (false, args.split_once(',').map_or("", |(_, r)| r.trim())),
        _ => (false, args),
    }
}

/// A pair of lengths: `x y`.
fn pair(words: &[&str]) -> Option<(ShapeLen, ShapeLen)> {
    match words {
        [x, y] => Some((ShapeLen::parse(x)?, ShapeLen::parse(y)?)),
        _ => None,
    }
}

/// One command of `shape()`.
fn shape_cmd(text: &str) -> Option<ShapeCmd> {
    let w: Vec<&str> = split_spaces(text);
    let (first, rest) = w.split_first()?;
    if *first == "close" {
        return rest.is_empty().then_some(ShapeCmd { verb: ShapeVerb::Close, by: false, points: Vec::new() });
    }
    let (how, rest) = rest.split_first()?;
    let by = match *how {
        "to" => false,
        "by" => true,
        _ => return None,
    };
    // `to` takes a position (keywords too), `by` lengths
    let end = |w: &[&str]| -> Option<(ShapeLen, ShapeLen)> { if by { pair(w) } else { place(&w.join(" ")) } };
    let with = rest.iter().position(|x| *x == "with" || *x == "of").unwrap_or(rest.len());
    let (head, tail) = rest.split_at(with);
    let (verb, points) = match *first {
        "move" if tail.is_empty() => (ShapeVerb::Move, vec![end(head)?]),
        "line" if tail.is_empty() => (ShapeVerb::Line, vec![end(head)?]),
        "hline" | "vline" if tail.is_empty() => {
            let one = match head {
                ["left" | "top"] => ShapeLen::ZERO,
                ["center"] => ShapeLen::HALF,
                ["right" | "bottom"] => ShapeLen::percent(100.0),
                [v] => ShapeLen::parse(v)?,
                _ => return None,
            };
            if *first == "hline" { (ShapeVerb::HLine, vec![(one, ShapeLen::ZERO)]) } else { (ShapeVerb::VLine, vec![(ShapeLen::ZERO, one)]) }
        }
        "curve" | "smooth" => {
            let mut points = vec![end(head)?];
            if let Some(("with", controls)) = tail.split_first().map(|(a, b)| (*a, b)) {
                for c in controls.split(|x| *x == "/") {
                    points.push(pair(c)?);
                }
            }
            let ok = if *first == "curve" { (2..=3).contains(&points.len()) } else { points.len() <= 2 };
            if !ok {
                return None;
            }
            (if *first == "curve" { ShapeVerb::Curve } else { ShapeVerb::Smooth }, points)
        }
        "arc" => {
            let (of, opts) = tail.split_first()?;
            if *of != "of" {
                return None;
            }
            let lens: Vec<&str> = opts.iter().take_while(|x| ShapeLen::parse(x).is_some()).copied().collect();
            let (rx, ry) = match lens[..] {
                [r] => (ShapeLen::parse(r)?, ShapeLen::parse(r)?),
                [rx, ry] => (ShapeLen::parse(rx)?, ShapeLen::parse(ry)?),
                _ => return None,
            };
            let (mut large, mut clockwise, mut rotate) = (false, false, 0.0);
            let mut i = lens.len();
            while i < opts.len() {
                match opts[i] {
                    "large" => large = true,
                    "small" => large = false,
                    "cw" => clockwise = true,
                    "ccw" => clockwise = false,
                    "rotate" => {
                        rotate = crate::style::parse_angle(opts.get(i + 1)?)?;
                        i += 1;
                    }
                    _ => return None,
                }
                i += 1;
            }
            (ShapeVerb::Arc { large, clockwise, rotate }, vec![end(head)?, (rx, ry)])
        }
        _ => return None,
    };
    Some(ShapeCmd { verb, by, points })
}

impl BasicShape {
    /// A basic shape function, or `None` when `name` is not one.
    fn parse(name: &str, args: &str) -> Option<Result<BasicShape, ()>> {
        let args = args.trim();
        let words: Vec<&str> = split_spaces(args);
        let round = words.iter().position(|w| *w == "round").unwrap_or(words.len());
        let corners = |at: usize| -> Result<[[ShapeLen; 2]; 4], ()> { if at == words.len() { Ok([[ShapeLen::ZERO; 2]; 4]) } else { parse_radii(&words[at + 1..]).ok_or(()) } };
        let full = ShapeLen::percent(100.0);
        if !matches!(name, "inset" | "rect" | "xywh" | "circle" | "ellipse" | "polygon" | "path" | "shape") {
            return None;
        }
        Some((|| -> Result<BasicShape, ()> {
            Ok(match name {
                "inset" => {
                    let sides: Vec<ShapeLen> = words[..round].iter().map(|w| ShapeLen::parse(w)).collect::<Option<_>>().ok_or(())?;
                    let (top, right, bottom, left) = match sides[..] {
                        [a] => (a, a, a, a),
                        [a, b] => (a, b, a, b),
                        [a, b, c] => (a, b, c, b),
                        [a, b, c, d] => (a, b, c, d),
                        _ => return Err(()),
                    };
                    BasicShape::Inset { top, right, bottom, left, radii: corners(round)? }
                }
                // `rect(top right bottom left)`: the edges from the top left corner (`auto` is the box's edge)
                "rect" => {
                    let edge = |w: &str, auto: ShapeLen| if w == "auto" { Some(auto) } else { ShapeLen::parse(w) };
                    let [t, r, b, l] = match words[..round] {
                        [t, r, b, l] => [edge(t, ShapeLen::ZERO), edge(r, full), edge(b, full), edge(l, ShapeLen::ZERO)],
                        _ => return Err(()),
                    };
                    let (t, r, b, l) = (t.ok_or(())?, r.ok_or(())?, b.ok_or(())?, l.ok_or(())?);
                    let from_end = |e: ShapeLen| ShapeLen::affine(100.0, 0.0, &[(-1.0, e)]);
                    BasicShape::Inset { top: t, right: from_end(r), bottom: from_end(b), left: l, radii: corners(round)? }
                }
                // `xywh(x y width height)`
                "xywh" => {
                    let v: Vec<ShapeLen> = words[..round].iter().map(|w| ShapeLen::parse(w)).collect::<Option<_>>().ok_or(())?;
                    let [x, y, w, h] = v[..] else { return Err(()) };
                    if !w.not_negative() || !h.not_negative() {
                        return Err(());
                    }
                    let rest = |a: ShapeLen, b: ShapeLen| ShapeLen::affine(100.0, 0.0, &[(-1.0, a), (-1.0, b)]);
                    BasicShape::Inset { top: y, right: rest(x, w), bottom: rest(y, h), left: x, radii: corners(round)? }
                }
                "circle" => {
                    let (shape, x, y) = shape_and_place(args).ok_or(())?;
                    let radius = match shape[..] {
                        [] => ShapeRadius::ClosestSide,
                        [r] => ShapeRadius::parse(r).ok_or(())?,
                        _ => return Err(()),
                    };
                    BasicShape::Circle { radius, x, y }
                }
                "ellipse" => {
                    let (shape, x, y) = shape_and_place(args).ok_or(())?;
                    let (rx, ry) = match shape[..] {
                        [] => (ShapeRadius::ClosestSide, ShapeRadius::ClosestSide),
                        [rx, ry] => (ShapeRadius::parse(rx).ok_or(())?, ShapeRadius::parse(ry).ok_or(())?),
                        _ => return Err(()),
                    };
                    BasicShape::Ellipse { rx, ry, x, y }
                }
                "polygon" => {
                    let (even_odd, args) = fill_rule(args);
                    let points: Vec<(ShapeLen, ShapeLen)> = split_top(args, ',').into_iter().map(|p| pair(&split_spaces(p))).collect::<Option<_>>().ok_or(())?;
                    if points.len() < 3 {
                        return Err(());
                    }
                    BasicShape::Polygon { even_odd, points }
                }
                "path" => {
                    let (even_odd, args) = fill_rule(args);
                    let d = args.trim();
                    let d = d.strip_prefix('"').and_then(|d| d.strip_suffix('"')).or_else(|| d.strip_prefix('\'').and_then(|d| d.strip_suffix('\''))).ok_or(())?;
                    let cmds = rf_svg::parse_path(d).map_err(|_| ())?;
                    if cmds.is_empty() {
                        return Err(());
                    }
                    BasicShape::Path { even_odd, cmds: cmds.into() }
                }
                "shape" => {
                    let (even_odd, args) = fill_rule(args);
                    let mut parts = split_top(args, ',').into_iter();
                    let from = parts.next().and_then(|f| f.trim().strip_prefix("from ")).and_then(|f| place(f.trim())).ok_or(())?;
                    let cmds: Vec<ShapeCmd> = parts.map(shape_cmd).collect::<Option<_>>().ok_or(())?;
                    if cmds.is_empty() {
                        return Err(());
                    }
                    BasicShape::Shape { even_odd, from, cmds }
                }
                _ => return Err(()),
            })
        })())
    }

    fn mix(&self, to: &BasicShape, t: f32) -> Option<BasicShape> {
        use BasicShape::*;
        let pairs = |a: &[(ShapeLen, ShapeLen)], b: &[(ShapeLen, ShapeLen)]| -> Option<Vec<(ShapeLen, ShapeLen)>> { (a.len() == b.len()).then(|| a.iter().zip(b).map(|(p, q)| Some((p.0.mix(q.0, t)?, p.1.mix(q.1, t)?))).collect::<Option<Vec<_>>>()).flatten() };
        Some(match (self, to) {
            (Inset { top, right, bottom, left, radii }, Inset { top: t2, right: r2, bottom: b2, left: l2, radii: radii2 }) => Inset {
                top: top.mix(*t2, t)?,
                right: right.mix(*r2, t)?,
                bottom: bottom.mix(*b2, t)?,
                left: left.mix(*l2, t)?,
                radii: {
                    let one = |i: usize, k: usize| radii[i][k].mix(radii2[i][k], t);
                    let c = |i: usize| Some([one(i, 0)?, one(i, 1)?]);
                    [c(0)?, c(1)?, c(2)?, c(3)?]
                },
            },
            (Circle { radius, x, y }, Circle { radius: r2, x: x2, y: y2 }) => Circle { radius: radius.mix(*r2, t)?, x: x.mix(*x2, t)?, y: y.mix(*y2, t)? },
            (Ellipse { rx, ry, x, y }, Ellipse { rx: rx2, ry: ry2, x: x2, y: y2 }) => Ellipse { rx: rx.mix(*rx2, t)?, ry: ry.mix(*ry2, t)?, x: x.mix(*x2, t)?, y: y.mix(*y2, t)? },
            (Polygon { even_odd, points }, Polygon { even_odd: e2, points: p2 }) if even_odd == e2 => Polygon { even_odd: *even_odd, points: pairs(points, p2)? },
            (Path { even_odd, cmds }, Path { even_odd: e2, cmds: c2 }) if even_odd == e2 && cmds.len() == c2.len() => {
                let l = |a: f32, b: f32| lerp(a, b, t);
                let cmds: Vec<PathCmd> = cmds
                    .iter()
                    .zip(c2.iter())
                    .map(|(a, b)| {
                        Some(match (*a, *b) {
                            (PathCmd::MoveTo(x, y), PathCmd::MoveTo(x2, y2)) => PathCmd::MoveTo(l(x, x2), l(y, y2)),
                            (PathCmd::LineTo(x, y), PathCmd::LineTo(x2, y2)) => PathCmd::LineTo(l(x, x2), l(y, y2)),
                            (PathCmd::QuadTo(a, b, x, y), PathCmd::QuadTo(a2, b2, x2, y2)) => PathCmd::QuadTo(l(a, a2), l(b, b2), l(x, x2), l(y, y2)),
                            (PathCmd::CubicTo(a, b, c, d, x, y), PathCmd::CubicTo(a2, b2, c2, d2, x2, y2)) => PathCmd::CubicTo(l(a, a2), l(b, b2), l(c, c2), l(d, d2), l(x, x2), l(y, y2)),
                            (PathCmd::Close, PathCmd::Close) => PathCmd::Close,
                            _ => return None,
                        })
                    })
                    .collect::<Option<_>>()?;
                Path { even_odd: *even_odd, cmds: cmds.into() }
            }
            (Shape { even_odd, from, cmds }, Shape { even_odd: e2, from: f2, cmds: c2 }) if even_odd == e2 && cmds.len() == c2.len() => {
                let cmds = cmds
                    .iter()
                    .zip(c2)
                    .map(|(a, b)| {
                        let same_verb = match (a.verb, b.verb) {
                            (ShapeVerb::Arc { large, clockwise, .. }, ShapeVerb::Arc { large: l2, clockwise: c2, .. }) => large == l2 && clockwise == c2,
                            (x, y) => x == y,
                        };
                        if !same_verb || a.by != b.by {
                            return None;
                        }
                        let verb = match (a.verb, b.verb) {
                            (ShapeVerb::Arc { large, clockwise, rotate }, ShapeVerb::Arc { rotate: r2, .. }) => ShapeVerb::Arc { large, clockwise, rotate: lerp(rotate, r2, t) },
                            (v, _) => v,
                        };
                        Some(ShapeCmd { verb, by: a.by, points: pairs(&a.points, &b.points)? })
                    })
                    .collect::<Option<_>>()?;
                Shape { even_odd: *even_odd, from: pairs(&[*from], &[*f2])?[0], cmds }
            }
            _ => return None,
        })
    }

    /// The shape in px, in the box `r` (x0 y0 x1 y1) with corners `radii`.
    fn geometry(&self, r: [f32; 4]) -> ClipShape {
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        let at = |x: ShapeLen, y: ShapeLen| (r[0] + x.resolve(w), r[1] + y.resolve(h));
        match self {
            BasicShape::Inset { top, right, bottom, left, radii } => {
                let (x0, y0) = (r[0] + left.resolve(w), r[1] + top.resolve(h));
                let (x1, y1) = ((r[2] - right.resolve(w)).max(x0), (r[3] - bottom.resolve(h)).max(y0));
                let radii = radii.map(|c| [c[0].resolve(w).max(0.0), c[1].resolve(h).max(0.0)]);
                rounded([x0, y0, x1, y1], radii)
            }
            BasicShape::Circle { radius, x, y } => {
                let (cx, cy) = at(*x, *y);
                let d = [(cx - r[0]).abs(), (r[2] - cx).abs(), (cy - r[1]).abs(), (r[3] - cy).abs()];
                let (near, far) = (d.iter().copied().fold(f32::MAX, f32::min), d.iter().copied().fold(0.0, f32::max));
                // CSS: a percentage radius of a circle is of this length
                let diagonal = (w * w + h * h).sqrt() / std::f32::consts::SQRT_2;
                let r = radius.resolve(near, far, diagonal);
                ClipShape::Round { rect: [cx - r, cy - r, cx + r, cy + r], radius: r }
            }
            BasicShape::Ellipse { rx, ry, x, y } => {
                let (cx, cy) = at(*x, *y);
                let (dx, dy) = ([(cx - r[0]).abs(), (r[2] - cx).abs()], [(cy - r[1]).abs(), (r[3] - cy).abs()]);
                let rx = rx.resolve(dx[0].min(dx[1]), dx[0].max(dx[1]), w);
                let ry = ry.resolve(dy[0].min(dy[1]), dy[0].max(dy[1]), h);
                ClipShape::Ellipse { cx, cy, rx, ry }
            }
            BasicShape::Polygon { even_odd: false, points } => ClipShape::Polygon(points.iter().map(|(x, y)| at(*x, *y)).collect()),
            BasicShape::Polygon { even_odd: true, points } => {
                let mut cmds: Vec<PathCmd> = points.iter().enumerate().map(|(i, (x, y))| {
                    let (x, y) = at(*x, *y);
                    if i == 0 { PathCmd::MoveTo(x, y) } else { PathCmd::LineTo(x, y) }
                }).collect();
                cmds.push(PathCmd::Close);
                ClipShape::Path(vec![ClipPart { cmds, even_odd: true }])
            }
            BasicShape::Path { even_odd, cmds } => {
                let m = |x: f32, y: f32| (x + r[0], y + r[1]);
                let cmds = cmds
                    .iter()
                    .map(|c| match *c {
                        PathCmd::MoveTo(x, y) => {
                            let (x, y) = m(x, y);
                            PathCmd::MoveTo(x, y)
                        }
                        PathCmd::LineTo(x, y) => {
                            let (x, y) = m(x, y);
                            PathCmd::LineTo(x, y)
                        }
                        PathCmd::QuadTo(a, b, x, y) => PathCmd::QuadTo(a + r[0], b + r[1], x + r[0], y + r[1]),
                        PathCmd::CubicTo(a, b, c, d, x, y) => PathCmd::CubicTo(a + r[0], b + r[1], c + r[0], d + r[1], x + r[0], y + r[1]),
                        PathCmd::Close => PathCmd::Close,
                    })
                    .collect();
                ClipShape::Path(vec![ClipPart { cmds, even_odd: *even_odd }])
            }
            BasicShape::Shape { even_odd, from, cmds } => {
                // as SVG path data in px (rf-svg turns arcs and smooth curves into curves)
                let (fx, fy) = at(from.0, from.1);
                let mut d = format!("M {fx} {fy}");
                let (mut px, mut py, mut start) = (fx, fy, (fx, fy));
                for c in cmds {
                    // a point: from the current point (`by`) or from the box's corner
                    let point = |p: (ShapeLen, ShapeLen), px: f32, py: f32| if c.by { (px + p.0.resolve(w), py + p.1.resolve(h)) } else { at(p.0, p.1) };
                    let (ex, ey) = c.points.first().map_or((px, py), |p| point(*p, px, py));
                    // (control points of `by` commands are from the start point)
                    let control = |i: usize| c.points.get(i).map(|p| point(*p, px, py));
                    match c.verb {
                        ShapeVerb::Move => {
                            d += &format!(" M {ex} {ey}");
                            start = (ex, ey);
                        }
                        ShapeVerb::Line => d += &format!(" L {ex} {ey}"),
                        ShapeVerb::HLine => {
                            let x = if c.by { px + c.points[0].0.resolve(w) } else { r[0] + c.points[0].0.resolve(w) };
                            d += &format!(" L {x} {py}");
                            (px, py) = (x, py);
                            continue;
                        }
                        ShapeVerb::VLine => {
                            let y = if c.by { py + c.points[0].1.resolve(h) } else { r[1] + c.points[0].1.resolve(h) };
                            d += &format!(" L {px} {y}");
                            (px, py) = (px, y);
                            continue;
                        }
                        ShapeVerb::Curve => match (control(1), control(2)) {
                            (Some((ax, ay)), Some((bx, by))) => d += &format!(" C {ax} {ay} {bx} {by} {ex} {ey}"),
                            (Some((ax, ay)), None) => d += &format!(" Q {ax} {ay} {ex} {ey}"),
                            _ => d += &format!(" L {ex} {ey}"),
                        },
                        ShapeVerb::Smooth => match control(1) {
                            Some((bx, by)) => d += &format!(" S {bx} {by} {ex} {ey}"),
                            None => d += &format!(" T {ex} {ey}"),
                        },
                        ShapeVerb::Arc { large, clockwise, rotate } => {
                            let radii = c.points.get(1).copied().unwrap_or((ShapeLen::ZERO, ShapeLen::ZERO));
                            d += &format!(" A {} {} {rotate} {} {} {ex} {ey}", radii.0.resolve(w), radii.1.resolve(h), large as u8, clockwise as u8);
                        }
                        ShapeVerb::Close => {
                            d += " Z";
                            (px, py) = start;
                            continue;
                        }
                    }
                    (px, py) = (ex, ey);
                }
                ClipShape::Path(vec![ClipPart { cmds: rf_svg::parse_path(&d).unwrap_or_default(), even_odd: *even_odd }])
            }
        }
    }
}

/// The box `rect` with the corners `radii` (across, down), made smaller
/// together when they do not fit (as CSS does): a [`ClipShape::Round`]
/// when all corners are the same circle, else a path.
pub fn rounded(rect: [f32; 4], radii: [[f32; 2]; 4]) -> ClipShape {
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let mut k = 1.0f32;
    for (sum, side) in [(radii[0][0] + radii[1][0], w), (radii[3][0] + radii[2][0], w), (radii[0][1] + radii[3][1], h), (radii[1][1] + radii[2][1], h)] {
        if sum > side && sum > 0.0 {
            k = k.min(side / sum);
        }
    }
    let radii = radii.map(|c| [c[0] * k, c[1] * k]);
    let r = radii[0][0];
    if radii.iter().all(|c| c[0] == r && c[1] == r) {
        return ClipShape::Round { rect, radius: r };
    }
    // four lines and four quarter ellipses, clockwise from the top left
    const K: f32 = 0.552_284_8;
    let [x0, y0, x1, y1] = rect;
    let [tl, tr, br, bl] = radii;
    let cmds = vec![
        PathCmd::MoveTo(x0 + tl[0], y0),
        PathCmd::LineTo(x1 - tr[0], y0),
        PathCmd::CubicTo(x1 - tr[0] + tr[0] * K, y0, x1, y0 + tr[1] - tr[1] * K, x1, y0 + tr[1]),
        PathCmd::LineTo(x1, y1 - br[1]),
        PathCmd::CubicTo(x1, y1 - br[1] + br[1] * K, x1 - br[0] + br[0] * K, y1, x1 - br[0], y1),
        PathCmd::LineTo(x0 + bl[0], y1),
        PathCmd::CubicTo(x0 + bl[0] - bl[0] * K, y1, x0, y1 - bl[1] + bl[1] * K, x0, y1 - bl[1]),
        PathCmd::LineTo(x0, y0 + tl[1]),
        PathCmd::CubicTo(x0, y0 + tl[1] - tl[1] * K, x0 + tl[0] - tl[0] * K, y0, x0 + tl[0], y0),
        PathCmd::Close,
    ];
    ClipShape::Path(vec![ClipPart { cmds, even_odd: false }])
}

impl ClipPath {
    /// `none` (Ok(None)), a basic shape with an optional reference box
    /// after it (or before it), a reference box alone, or `url(...)`.
    pub fn parse(s: &str) -> Result<Option<ClipPath>, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let bad = || format!("clip-path: '{s}' is not none, inset(...), rect(...), xywh(...), circle(...), ellipse(...), polygon(...), path(...), shape(...), url(...) or a box such as padding-box");
        let wrong = || format!("clip-path: wrong arguments in '{s}'");
        let parts: Vec<&str> = split_top(s, ' ').into_iter().filter(|p| !p.is_empty()).collect();
        let (mut shape, mut reference) = (None, None);
        for p in parts {
            let low = p.to_ascii_lowercase();
            if let Some(b) = RefBox::parse(&low) {
                if reference.replace(b).is_some() {
                    return Err(bad());
                }
                continue;
            }
            let (name, args) = p.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(bad)?;
            let name = name.trim().to_ascii_lowercase();
            if name == "url" {
                let id = args.trim().trim_matches(|c| c == '"' || c == '\'');
                if id.is_empty() || shape.is_some() {
                    return Err(wrong());
                }
                shape = Some(Err(id.to_string()));
                continue;
            }
            let one = BasicShape::parse(&name, args).ok_or_else(bad)?.map_err(|()| wrong())?;
            if shape.replace(Ok(one)).is_some() {
                return Err(bad());
            }
        }
        Ok(Some(match (shape, reference) {
            (Some(Err(url)), None) => ClipPath::Url(url),
            (Some(Err(_)), Some(_)) => return Err(bad()),
            (Some(Ok(shape)), r) => ClipPath::Shape(shape, r.unwrap_or_default()),
            (None, Some(r)) => ClipPath::Box(r),
            (None, None) => return Err(bad()),
        }))
    }

    /// The value between `self` and `to`: shapes of the same kind in the
    /// same box blend (polygons with the same number of points, paths and
    /// `shape()` with the same commands). `None`: they do not match.
    pub fn mix(&self, to: &ClipPath, t: f32) -> Option<ClipPath> {
        match (self, to) {
            (ClipPath::Shape(a, ra), ClipPath::Shape(b, rb)) if ra == rb => Some(ClipPath::Shape(a.mix(b, t)?, *ra)),
            _ => None,
        }
    }

    /// The shape in px for the boxes of a node. `None` for `url()`: the
    /// UI finds the SVG `clipPath` (see [`ClipPath::url`]).
    pub fn geometry_in(&self, boxes: &ClipBoxes) -> Option<ClipShape> {
        match self {
            ClipPath::Shape(shape, b) => Some(shape.geometry(boxes.rect(*b))),
            ClipPath::Box(b) => Some(rounded(boxes.rect(*b), boxes.radii(*b))),
            ClipPath::Url(_) => None,
        }
    }

    /// The shape in px for a border box `width x height` at 0,0 with no
    /// corners (every reference box is the border box).
    pub fn geometry(&self, width: f32, height: f32) -> ClipShape {
        self.geometry_in(&ClipBoxes::border(width, height)).unwrap_or(ClipShape::Path(Vec::new()))
    }

    /// The id or file of a `url()`, else `None`.
    pub fn url(&self) -> Option<&str> {
        match self {
            ClipPath::Url(u) => Some(u),
            _ => None,
        }
    }

    /// A rounded clip with no mask (`inset()` with one round radius,
    /// `circle()`, a box with one radius): no layer is needed. Without the
    /// boxes, the shapes that can be one count.
    pub fn may_be_round(&self) -> bool {
        match self {
            ClipPath::Shape(BasicShape::Inset { .. } | BasicShape::Circle { .. }, _) | ClipPath::Box(_) => true,
            ClipPath::Shape(..) | ClipPath::Url(_) => false,
        }
    }

    /// Is the point (x, y) inside the shape, for a border box
    /// `width x height` at 0,0 (see [`ClipPath::geometry`])?
    pub fn contains(&self, width: f32, height: f32, x: f32, y: f32) -> bool {
        self.geometry(width, height).contains(x, y)
    }
}

/// How many straight pieces a curve becomes for a hit test.
const CURVE_STEPS: usize = 12;

impl ClipShape {
    /// Is the point (x, y) inside the shape?
    pub fn contains(&self, x: f32, y: f32) -> bool {
        match self {
            ClipShape::Round { rect: [x0, y0, x1, y1], radius } => {
                if !(x >= *x0 && y >= *y0 && x < *x1 && y < *y1) {
                    return false;
                }
                let r = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
                // the centre of the nearest corner circle
                // max then min, not clamp: rounding can put x0 + r one step above x1 - r
                let (cx, cy) = (x.max(x0 + r).min(x1 - r), y.max(y0 + r).min(y1 - r));
                (x - cx).hypot(y - cy) <= r || r <= 0.0
            }
            ClipShape::Ellipse { cx, cy, rx, ry } => *rx > 0.0 && *ry > 0.0 && ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0,
            ClipShape::Polygon(points) => winding(points, x, y) != 0,
            ClipShape::Path(parts) => parts.iter().any(|p| {
                let mut w = 0;
                for ring in rings(&p.cmds) {
                    w += winding(&ring, x, y);
                }
                if p.even_odd { w % 2 != 0 } else { w != 0 }
            }),
        }
    }
}

/// The winding number of the closed ring `points` around (x, y).
fn winding(points: &[(f32, f32)], x: f32, y: f32) -> i32 {
    let mut winding = 0;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let side = (b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1);
        if a.1 <= y && b.1 > y && side > 0.0 {
            winding += 1;
        } else if a.1 > y && b.1 <= y && side < 0.0 {
            winding -= 1;
        }
    }
    winding
}

/// The closed rings of a path, its curves made of straight pieces.
pub fn rings(cmds: &[PathCmd]) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut ring: Vec<(f32, f32)> = Vec::new();
    let mut last = (0.0, 0.0);
    for c in cmds {
        match *c {
            PathCmd::MoveTo(x, y) => {
                if ring.len() > 2 {
                    out.push(std::mem::take(&mut ring));
                }
                ring.clear();
                ring.push((x, y));
                last = (x, y);
            }
            PathCmd::LineTo(x, y) => {
                ring.push((x, y));
                last = (x, y);
            }
            PathCmd::QuadTo(ax, ay, x, y) => {
                for i in 1..=CURVE_STEPS {
                    let t = i as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    ring.push((u * u * last.0 + 2.0 * u * t * ax + t * t * x, u * u * last.1 + 2.0 * u * t * ay + t * t * y));
                }
                last = (x, y);
            }
            PathCmd::CubicTo(ax, ay, bx, by, x, y) => {
                for i in 1..=CURVE_STEPS {
                    let t = i as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    ring.push((a * last.0 + b * ax + c * bx + d * x, a * last.1 + b * ay + c * by + d * y));
                }
                last = (x, y);
            }
            PathCmd::Close => {
                if ring.len() > 2 {
                    let first = ring[0];
                    out.push(std::mem::take(&mut ring));
                    ring.push(first);
                    last = first;
                } else {
                    ring.clear();
                }
            }
        }
    }
    if ring.len() > 2 {
        out.push(ring);
    }
    out
}
