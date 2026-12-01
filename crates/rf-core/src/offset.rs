//! CSS motion paths (Motion Path 1): `offset-path`, `offset-distance`,
//! `offset-rotate`, `offset-anchor` and `offset-position`.
//!
//! The node moves along a path in the box of its parent. The result is one
//! 2D matrix, applied after `translate`, `rotate` and `scale` and before
//! `transform` (CSS Transforms 2). It depends on the layout (the sizes of
//! the node and of its parent box, the node's place in it), so the engine
//! works it out after the layout ([`Offset::resolve`]) and keeps it in
//! [`Offset::resolved`].

use crate::effects::Len;
use crate::style::TransformFn;

/// A size of `ray()`, or a radius of `circle()` and `ellipse()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Extent {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    /// `sides` (ray only): to where the ray leaves the box.
    Sides,
    /// px plus a percentage (of the box's diagonal over the root of 2 for
    /// a circle; of the width or height for an ellipse).
    Len(Len),
}

/// One segment of `path()`, in absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// The shape of `offset-path`.
#[derive(Clone, Debug, PartialEq)]
pub enum Path {
    /// `path("M 0 0 L 100 0")`.
    Svg(Vec<Seg>),
    /// `ray(angle [size] [contain] [at position])`. The angle is in
    /// degrees, 0 up and clockwise.
    Ray { angle: f32, size: Extent, contain: bool, at: Option<[Len; 2]> },
    Circle { radius: Extent, at: Option<[Len; 2]> },
    Ellipse { rx: Extent, ry: Extent, at: Option<[Len; 2]> },
    /// `inset()`, `rect()` and `xywh()`: the box less top, right, bottom,
    /// left, with round corners.
    Inset { sides: [Len; 4], round: Len },
    Polygon(Vec<[Len; 2]>),
    /// A box alone (`offset-path: border-box`): the box with the corners
    /// of the parent's `border-radius`.
    Box,
}

/// The box of the parent the path is in (`<coord-box>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CoordBox {
    #[default]
    Border,
    Padding,
    Content,
}

/// `offset-rotate`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotate {
    /// `auto`: along the path.
    pub auto: bool,
    /// `reverse`: against it (with `auto`).
    pub reverse: bool,
    /// Degrees, added.
    pub angle: f32,
}

impl Rotate {
    pub const AUTO: Rotate = Rotate { auto: true, reverse: false, angle: 0.0 };

    /// `auto`, `reverse`, an angle, or `auto` or `reverse` with an angle.
    pub fn parse(s: &str) -> Result<Rotate, String> {
        let bad = || format!("offset-rotate: '{s}' is not auto, reverse, an angle, or auto or reverse with an angle");
        let (mut out, mut angle) = (Rotate { auto: false, reverse: false, angle: 0.0 }, None);
        for w in crate::style::split_spaces(s.trim()) {
            match w.to_ascii_lowercase().as_str() {
                "auto" if !out.auto => out.auto = true,
                "reverse" if !out.auto => (out.auto, out.reverse) = (true, true),
                lower if angle.is_none() => angle = Some(crate::style::parse_angle(lower).ok_or_else(bad)?),
                _ => return Err(bad()),
            }
        }
        if !out.auto && angle.is_none() {
            return Err(bad());
        }
        out.angle = angle.unwrap_or(0.0);
        Ok(out)
    }

    /// The angle between `self` and `to`; `auto` with a fixed angle has
    /// nothing in between (it switches half way).
    pub fn mix(&self, to: &Rotate, t: f32) -> Rotate {
        if self.auto != to.auto || self.reverse != to.reverse {
            return if t < 0.5 { *self } else { *to };
        }
        Rotate { angle: self.angle + (to.angle - self.angle) * t, ..*self }
    }
}

/// `offset-position`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Position {
    /// No start of its own: `ray()` starts in the middle of the box.
    #[default]
    Normal,
    /// The node's own top left corner.
    Auto,
    At([Len; 2]),
}

impl Position {
    pub fn parse(s: &str) -> Result<Position, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Ok(Position::Normal),
            "auto" => Ok(Position::Auto),
            p => parse_place(p).map(Position::At).ok_or_else(|| format!("offset-position: '{s}' is not normal, auto or a position")),
        }
    }

    pub fn mix(&self, to: &Position, t: f32) -> Position {
        match (self, to) {
            (Position::At(a), Position::At(b)) => Position::At([a[0].mix(b[0], t), a[1].mix(b[1], t)]),
            _ if t < 0.5 => *self,
            _ => *to,
        }
    }
}

/// `offset-anchor`: `None` is `auto` (the `transform-origin`).
pub fn parse_anchor(s: &str) -> Result<Option<[Len; 2]>, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(None),
        p => parse_place(p).map(Some).ok_or_else(|| format!("offset-anchor: '{s}' is not auto or a position")),
    }
}

/// Blend two `offset-anchor` values: `auto` has nothing in between.
pub fn mix_anchor(a: Option<[Len; 2]>, b: Option<[Len; 2]>, t: f32) -> Option<[Len; 2]> {
    match (a, b) {
        (Some(a), Some(b)) => Some([a[0].mix(b[0], t), a[1].mix(b[1], t)]),
        _ if t < 0.5 => a,
        _ => b,
    }
}

/// A CSS `<position>` (`left top`, `20% 30px`, `center`).
fn parse_place(s: &str) -> Option<[Len; 2]> {
    let (x, y) = crate::deco::parse_position(&s.to_ascii_lowercase())?;
    Some([x, y])
}

impl Path {
    /// An `offset-path` value: `none` (None), a shape with an optional box,
    /// or a box alone.
    pub fn parse(s: &str) -> Result<Option<(Path, CoordBox)>, String> {
        let s = s.trim();
        let bad = |why: &str| format!("offset-path: '{s}' {why}");
        if s.eq_ignore_ascii_case("none") || s.is_empty() {
            return Ok(None);
        }
        let mut shape = None;
        let mut coord = None;
        for w in crate::style::split_spaces(s) {
            let lower = w.to_ascii_lowercase();
            match lower.as_str() {
                "border-box" | "padding-box" | "content-box" | "margin-box" | "fill-box" | "stroke-box" | "view-box" if coord.is_none() => {
                    coord = Some(match lower.as_str() {
                        "padding-box" => CoordBox::Padding,
                        "content-box" => CoordBox::Content,
                        _ => CoordBox::Border,
                    })
                }
                _ if shape.is_none() && w.ends_with(')') => shape = Some(Path::shape(w).ok_or_else(|| bad("is not path(), ray(), circle(), ellipse(), inset(), polygon(), rect() or xywh()"))?),
                _ => return Err(bad("is not none, a shape, a box, or a shape and a box")),
            }
        }
        Ok(Some((shape.unwrap_or(Path::Box), coord.unwrap_or_default())))
    }

    #[cfg(feature = "motion-path")]
    fn parse_shape(f: &str) -> Option<Path> {
        let open = f.find('(')?;
        let name = f[..open].trim().to_ascii_lowercase();
        let inner = f[open + 1..f.len() - 1].trim();
        // (`at <position>`, the rest before it)
        let split_at = |inner: &str| -> Option<(String, Option<[Len; 2]>)> {
            let words = crate::style::split_spaces(inner);
            match words.iter().position(|w| w.eq_ignore_ascii_case("at")) {
                Some(i) => Some((words[..i].join(" "), Some(parse_place(&words[i + 1..].join(" "))?))),
                None => Some((inner.to_string(), None)),
            }
        };
        let extent = |w: &str| -> Option<Extent> {
            Some(match w.to_ascii_lowercase().as_str() {
                "closest-side" => Extent::ClosestSide,
                "farthest-side" => Extent::FarthestSide,
                "closest-corner" => Extent::ClosestCorner,
                "farthest-corner" => Extent::FarthestCorner,
                "sides" => Extent::Sides,
                other => Extent::Len(Len::parse(other).filter(|l| l.px >= 0.0 && l.percent >= 0.0)?),
            })
        };
        // `round <radius>` at the end of inset(), rect() and xywh()
        let round = |words: &[&str]| -> Option<(usize, Len)> {
            match words.iter().position(|w| w.eq_ignore_ascii_case("round")) {
                Some(i) => Some((i, Len::parse(words.get(i + 1)?)?)),
                None => Some((words.len(), Len::ZERO)),
            }
        };
        let full = |l: Len| Len { px: -l.px, percent: 100.0 - l.percent, expr: 0 };
        Some(match name.as_str() {
            "path" => {
                // (a fill rule first does not matter for a path to move on)
                let text = match inner.split_once(',') {
                    Some((rule, d)) if matches!(rule.trim().to_ascii_lowercase().as_str(), "nonzero" | "evenodd") => d,
                    _ => inner,
                }
                .trim();
                let d = text.strip_prefix(['"', '\''])?.strip_suffix(['"', '\''])?;
                let cmds = rf_svg::parse_path(d).ok()?;
                Path::Svg(
                    cmds.into_iter()
                        .map(|c| match c {
                            rf_svg::PathCmd::MoveTo(x, y) => Seg::Move(x, y),
                            rf_svg::PathCmd::LineTo(x, y) => Seg::Line(x, y),
                            rf_svg::PathCmd::QuadTo(a, b, x, y) => Seg::Quad(a, b, x, y),
                            rf_svg::PathCmd::CubicTo(a, b, c, d, x, y) => Seg::Cubic(a, b, c, d, x, y),
                            rf_svg::PathCmd::Close => Seg::Close,
                        })
                        .collect(),
                )
            }
            "ray" => {
                let (rest, at) = split_at(inner)?;
                let (mut angle, mut size, mut contain) = (None, None, false);
                for w in crate::style::split_spaces(&rest) {
                    if w.eq_ignore_ascii_case("contain") && !contain {
                        contain = true;
                    } else if let (None, Some(a)) = (angle, crate::style::parse_angle(&w.to_ascii_lowercase()).filter(|_| !w.ends_with("px") && !w.ends_with('%'))) {
                        angle = Some(a);
                    } else if size.is_none() && !matches!(extent(w)?, Extent::Len(_)) {
                        size = extent(w);
                    } else {
                        return None;
                    }
                }
                Path::Ray { angle: angle?, size: size.unwrap_or(Extent::ClosestSide), contain, at }
            }
            "circle" => {
                let (rest, at) = split_at(inner)?;
                let radius = match crate::style::split_spaces(&rest)[..] {
                    [] => Extent::ClosestSide,
                    [r] => extent(r).filter(|e| *e != Extent::Sides)?,
                    _ => return None,
                };
                Path::Circle { radius, at }
            }
            "ellipse" => {
                let (rest, at) = split_at(inner)?;
                let (rx, ry) = match crate::style::split_spaces(&rest)[..] {
                    [] => (Extent::ClosestSide, Extent::ClosestSide),
                    [a, b] => (extent(a).filter(|e| *e != Extent::Sides)?, extent(b).filter(|e| *e != Extent::Sides)?),
                    _ => return None,
                };
                Path::Ellipse { rx, ry, at }
            }
            "inset" | "rect" | "xywh" => {
                let words = crate::style::split_spaces(inner);
                let (end, r) = round(&words)?;
                let v: Vec<Len> = words[..end].iter().map(|w| Len::parse(w)).collect::<Option<_>>()?;
                let sides = match (name.as_str(), &v[..]) {
                    ("inset", [a]) => [*a; 4],
                    ("inset", [a, b]) => [*a, *b, *a, *b],
                    ("inset", [a, b, c]) => [*a, *b, *c, *b],
                    ("inset", [a, b, c, d]) => [*a, *b, *c, *d],
                    // rect(top right bottom left): edges from the top and the left
                    ("rect", [t, r, b, l]) => [*t, full(*r), full(*b), *l],
                    // xywh(x y width height)
                    ("xywh", [x, y, w, h]) => [*y, full(Len { px: x.px + w.px, percent: x.percent + w.percent, expr: 0 }), full(Len { px: y.px + h.px, percent: y.percent + h.percent, expr: 0 }), *x],
                    _ => return None,
                };
                Path::Inset { sides, round: r }
            }
            "polygon" => {
                let mut points = Vec::new();
                for (i, p) in crate::style::split_commas(inner).into_iter().enumerate() {
                    if i == 0 && matches!(p.to_ascii_lowercase().as_str(), "nonzero" | "evenodd") {
                        continue;
                    }
                    match crate::style::split_spaces(p)[..] {
                        [x, y] => points.push([Len::parse(x)?, Len::parse(y)?]),
                        _ => return None,
                    }
                }
                if points.is_empty() {
                    return None;
                }
                Path::Polygon(points)
            }
            _ => return None,
        })
    }

    /// A shape function (`circle(10px)`).
    #[cfg(feature = "motion-path")]
    fn shape(f: &str) -> Option<Path> {
        Path::parse_shape(f)
    }

    /// Without the motion-path feature there is no shape: every one is
    /// an error.
    #[cfg(not(feature = "motion-path"))]
    fn shape(_: &str) -> Option<Path> {
        None
    }

    /// The path between `self` and `to`: shapes of the same kind blend
    /// their numbers (paths with the same commands point by point); other
    /// pairs switch half way.
    pub fn mix(&self, to: &Path, t: f32) -> Path {
        let l = |a: f32, b: f32| a + (b - a) * t;
        let place = |a: &Option<[Len; 2]>, b: &Option<[Len; 2]>| match (a, b) {
            (Some(a), Some(b)) => Some(Some([a[0].mix(b[0], t), a[1].mix(b[1], t)])),
            (None, None) => Some(None),
            _ => None,
        };
        let extent = |a: Extent, b: Extent| match (a, b) {
            (Extent::Len(a), Extent::Len(b)) => Some(Extent::Len(a.mix(b, t))),
            (a, b) if a == b => Some(a),
            _ => None,
        };
        let mixed = match (self, to) {
            (Path::Svg(a), Path::Svg(b)) if a.len() == b.len() => a
                .iter()
                .zip(b)
                .map(|(p, q)| {
                    Some(match (*p, *q) {
                        (Seg::Move(x, y), Seg::Move(x1, y1)) => Seg::Move(l(x, x1), l(y, y1)),
                        (Seg::Line(x, y), Seg::Line(x1, y1)) => Seg::Line(l(x, x1), l(y, y1)),
                        (Seg::Quad(a, b, x, y), Seg::Quad(a1, b1, x1, y1)) => Seg::Quad(l(a, a1), l(b, b1), l(x, x1), l(y, y1)),
                        (Seg::Cubic(a, b, c, d, x, y), Seg::Cubic(a1, b1, c1, d1, x1, y1)) => Seg::Cubic(l(a, a1), l(b, b1), l(c, c1), l(d, d1), l(x, x1), l(y, y1)),
                        (Seg::Close, Seg::Close) => Seg::Close,
                        _ => return None,
                    })
                })
                .collect::<Option<Vec<_>>>()
                .map(Path::Svg),
            (Path::Ray { angle, size, contain, at }, Path::Ray { angle: a1, size: s1, contain: c1, at: at1 }) if contain == c1 => {
                (|| Some(Path::Ray { angle: l(*angle, *a1), size: extent(*size, *s1)?, contain: *contain, at: place(at, at1)? }))()
            }
            (Path::Circle { radius, at }, Path::Circle { radius: r1, at: at1 }) => (|| Some(Path::Circle { radius: extent(*radius, *r1)?, at: place(at, at1)? }))(),
            (Path::Ellipse { rx, ry, at }, Path::Ellipse { rx: rx1, ry: ry1, at: at1 }) => (|| Some(Path::Ellipse { rx: extent(*rx, *rx1)?, ry: extent(*ry, *ry1)?, at: place(at, at1)? }))(),
            (Path::Inset { sides, round }, Path::Inset { sides: s1, round: r1 }) => Some(Path::Inset { sides: [0, 1, 2, 3].map(|i| sides[i].mix(s1[i], t)), round: round.mix(*r1, t) }),
            (Path::Polygon(a), Path::Polygon(b)) if a.len() == b.len() => Some(Path::Polygon(a.iter().zip(b).map(|(p, q)| [p[0].mix(q[0], t), p[1].mix(q[1], t)]).collect())),
            (Path::Box, Path::Box) => Some(Path::Box),
            _ => None,
        };
        mixed.unwrap_or_else(|| if t < 0.5 { self.clone() } else { to.clone() })
    }
}

/// All the offset properties of a node, and the matrix they give.
#[derive(Clone, Debug, PartialEq)]
pub struct Offset {
    /// `offset-path` (None: `none`) and its box.
    pub path: Option<Path>,
    pub coord: CoordBox,
    /// `offset-distance`: px plus a percentage of the path's length.
    pub distance: Len,
    pub rotate: Rotate,
    /// `offset-anchor` (None: `auto`).
    pub anchor: Option<[Len; 2]>,
    pub position: Position,
    /// The matrix the path gives, around the `transform-origin`, as the
    /// last layout placed the node (`TransformFn::None` before that).
    pub resolved: TransformFn,
}

impl Default for Offset {
    fn default() -> Self {
        Offset { path: None, coord: CoordBox::Border, distance: Len::ZERO, rotate: Rotate::AUTO, anchor: None, position: Position::Normal, resolved: TransformFn::None }
    }
}

/// What [`Offset::resolve`] needs to know from the layout.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// The node's border box: its top left corner in the coordinates of
    /// the parent's box (the one `coord` picks), then its size.
    pub node: [f32; 4],
    /// The size of the parent's box.
    pub area: [f32; 2],
    /// The parent's `border-radius` (for a box alone).
    pub radius: f32,
    /// The `transform-origin` in the node's border box, in px.
    pub origin: [f32; 2],
}

/// A path made of straight pieces: the points, and whether it closes.
#[cfg(feature = "motion-path")]
struct Lines {
    /// Each piece goes from the point before to this one; `true` starts a
    /// new piece of the path there (a move: no length).
    points: Vec<([f32; 2], bool)>,
    closed: bool,
}

#[cfg(feature = "motion-path")]
fn flatten_svg(segs: &[Seg]) -> Lines {
    let (mut points, mut at, mut start) = (Vec::new(), [0.0f32; 2], [0.0f32; 2]);
    let mut closed = false;
    for s in segs {
        closed = false;
        match *s {
            Seg::Move(x, y) => {
                at = [x, y];
                start = at;
                points.push((at, true));
            }
            Seg::Line(x, y) => {
                at = [x, y];
                points.push((at, false));
            }
            Seg::Quad(a, b, x, y) => {
                let p0 = at;
                for i in 1..=16 {
                    let t = i as f32 / 16.0;
                    let u = 1.0 - t;
                    points.push(([u * u * p0[0] + 2.0 * u * t * a + t * t * x, u * u * p0[1] + 2.0 * u * t * b + t * t * y], false));
                }
                at = [x, y];
            }
            Seg::Cubic(a, b, c, d, x, y) => {
                let p0 = at;
                for i in 1..=24 {
                    let t = i as f32 / 24.0;
                    let u = 1.0 - t;
                    let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    points.push(([k0 * p0[0] + k1 * a + k2 * c + k3 * x, k0 * p0[1] + k1 * b + k2 * d + k3 * y], false));
                }
                at = [x, y];
            }
            Seg::Close => {
                at = start;
                points.push((at, false));
                closed = true;
            }
        }
    }
    Lines { points, closed }
}

/// An ellipse from its rightmost point, clockwise (y goes down).
#[cfg(feature = "motion-path")]
fn ellipse_lines(c: [f32; 2], rx: f32, ry: f32) -> Lines {
    let n = 96;
    let points = (0..=n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            ([c[0] + rx * a.cos(), c[1] + ry * a.sin()], i == 0)
        })
        .collect();
    Lines { points, closed: true }
}

/// A box with round corners from the left end of its top edge, clockwise.
#[cfg(feature = "motion-path")]
fn rect_lines(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Lines {
    let r = r.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
    let mut points = vec![([x0 + r, y0], true), ([x1 - r, y0], false)];
    // (corner centers and the angles their arcs start at, clockwise)
    let corners = [([x1 - r, y0 + r], -90.0f32), ([x1 - r, y1 - r], 0.0), ([x0 + r, y1 - r], 90.0), ([x0 + r, y0 + r], 180.0)];
    let edges = [[x1, y1 - r], [x0 + r, y1], [x0, y0 + r], [x0 + r, y0]];
    for (([cx, cy], from), edge) in corners.iter().zip(edges) {
        if r > 0.0 {
            for i in 1..=8 {
                let a = (from + 90.0 * i as f32 / 8.0).to_radians();
                points.push(([cx + r * a.cos(), cy + r * a.sin()], false));
            }
        }
        points.push((edge, false));
    }
    Lines { points, closed: true }
}

/// The point at `distance` along `lines` and the direction there (radians).
#[cfg(feature = "motion-path")]
fn along(lines: &Lines, distance: &Len) -> ([f32; 2], f32) {
    let pieces: Vec<([f32; 2], [f32; 2], f32)> = lines
        .points
        .windows(2)
        .filter(|w| !w[1].1)
        .map(|w| (w[0].0, w[1].0, ((w[1].0[0] - w[0].0[0]).powi(2) + (w[1].0[1] - w[0].0[1]).powi(2)).sqrt()))
        .filter(|p| p.2 > 1e-6)
        .collect();
    let total: f32 = pieces.iter().map(|p| p.2).sum();
    let Some(first) = lines.points.first() else { return ([0.0, 0.0], 0.0) };
    if total <= 0.0 {
        return (first.0, 0.0);
    }
    let d = distance.resolve(total);
    let d = if lines.closed { d.rem_euclid(total) } else { d.clamp(0.0, total) };
    let mut left = d;
    for (i, (a, b, len)) in pieces.iter().enumerate() {
        if left <= *len || i == pieces.len() - 1 {
            let t = (left / len).clamp(0.0, 1.0);
            return ([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], (b[1] - a[1]).atan2(b[0] - a[0]));
        }
        left -= len;
    }
    (first.0, 0.0)
}

impl Offset {
    /// The node moves along a path.
    pub fn moves(&self) -> bool {
        self.path.is_some()
    }

    /// The offset starting position (`offset-position`) in the parent's
    /// box, if the node has one.
    #[cfg(feature = "motion-path")]
    fn start(&self, g: &Geometry) -> Option<[f32; 2]> {
        match self.position {
            Position::Normal => None,
            Position::Auto => Some([g.node[0], g.node[1]]),
            Position::At([x, y]) => Some([x.resolve(g.area[0]), y.resolve(g.area[1])]),
        }
    }

    /// The point on the path in the parent's box and the angle of the
    /// path there (degrees, clockwise from the x axis).
    #[cfg(feature = "motion-path")]
    fn place(&self, path: &Path, g: &Geometry) -> ([f32; 2], f32) {
        let [w, h] = g.area;
        let at = |p: &Option<[Len; 2]>| p.map(|[x, y]| [x.resolve(w), y.resolve(h)]).or_else(|| self.start(g)).unwrap_or([w / 2.0, h / 2.0]);
        // distances from a point to the sides and corners of the box
        let sides = |c: [f32; 2]| [c[0].abs(), (w - c[0]).abs(), c[1].abs(), (h - c[1]).abs()];
        let corners = |c: [f32; 2]| [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]].map(|k: [f32; 2]| ((k[0] - c[0]).powi(2) + (k[1] - c[1]).powi(2)).sqrt());
        let min = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
        let max = |v: [f32; 4]| v.into_iter().fold(0.0, f32::max);
        let lines = match path {
            Path::Ray { angle, size, contain, at: from } => {
                let s = at(from);
                let (sin, cos) = angle.to_radians().sin_cos();
                let dir = [sin, -cos];
                let mut length = match size {
                    Extent::ClosestSide => min(sides(s)),
                    Extent::FarthestSide => max(sides(s)),
                    Extent::ClosestCorner => min(corners(s)),
                    Extent::FarthestCorner => max(corners(s)),
                    Extent::Sides => {
                        // where the ray leaves the box
                        let inside = s[0] > 0.0 && s[0] < w && s[1] > 0.0 && s[1] < h;
                        let hit = |p: f32, d: f32, edge: f32| if d.abs() > 1e-6 { Some((edge - p) / d).filter(|t| *t >= 0.0) } else { None };
                        let ts = [hit(s[0], dir[0], 0.0), hit(s[0], dir[0], w), hit(s[1], dir[1], 0.0), hit(s[1], dir[1], h)];
                        if inside { ts.into_iter().flatten().fold(f32::MAX, f32::min) } else { 0.0 }
                    }
                    Extent::Len(l) => l.resolve(((w * w + h * h) / 2.0).sqrt()),
                };
                if *contain {
                    length = (length - g.node[2].max(g.node[3]) / 2.0).max(0.0);
                }
                let mut d = self.distance.resolve(length);
                if *contain {
                    d = d.clamp(0.0, length);
                }
                return ([s[0] + dir[0] * d, s[1] + dir[1] * d], (dir[1]).atan2(dir[0]).to_degrees());
            }
            Path::Svg(segs) => flatten_svg(segs),
            Path::Circle { radius, at: center } => {
                let c = at(center);
                let r = match radius {
                    Extent::ClosestSide => min(sides(c)),
                    Extent::FarthestSide => max(sides(c)),
                    Extent::ClosestCorner => min(corners(c)),
                    Extent::FarthestCorner => max(corners(c)),
                    Extent::Sides => 0.0,
                    Extent::Len(l) => l.resolve(((w * w + h * h) / 2.0).sqrt()),
                };
                ellipse_lines(c, r, r)
            }
            Path::Ellipse { rx, ry, at: center } => {
                let c = at(center);
                let [l, r, t, b] = sides(c);
                let one = |e: &Extent, near: f32, far: f32, base: f32| match e {
                    Extent::ClosestSide | Extent::ClosestCorner => near.min(far),
                    Extent::FarthestSide | Extent::FarthestCorner => near.max(far),
                    Extent::Sides => 0.0,
                    Extent::Len(len) => len.resolve(base),
                };
                ellipse_lines(c, one(rx, l, r, w), one(ry, t, b, h))
            }
            Path::Inset { sides: [t, r, b, l], round } => rect_lines(l.resolve(w), t.resolve(h), w - r.resolve(w), h - b.resolve(h), round.resolve(w.min(h))),
            Path::Polygon(points) => {
                let mut v: Vec<([f32; 2], bool)> = points.iter().enumerate().map(|(i, [x, y])| ([x.resolve(w), y.resolve(h)], i == 0)).collect();
                if let Some(first) = v.first().map(|p| p.0) {
                    v.push((first, false));
                }
                Lines { points: v, closed: true }
            }
            Path::Box => rect_lines(0.0, 0.0, w, h, g.radius),
        };
        let (p, a) = along(&lines, &self.distance);
        (p, a.to_degrees())
    }

    /// The matrix of the motion path for the node as laid out (`g`),
    /// around the `transform-origin` (as the functions of a transform
    /// list are). `TransformFn::None` without a path.
    #[cfg(not(feature = "motion-path"))]
    pub fn resolve(&self, _: &Geometry) -> TransformFn {
        TransformFn::None
    }

    /// See the other `resolve`.
    #[cfg(feature = "motion-path")]
    pub fn resolve(&self, g: &Geometry) -> TransformFn {
        let Some(path) = &self.path else { return TransformFn::None };
        let (point, direction) = self.place(path, g);
        let turn = if self.rotate.auto { direction + if self.rotate.reverse { 180.0 } else { 0.0 } } else { 0.0 } + self.rotate.angle;
        let anchor = self.anchor.map_or(g.origin, |[x, y]| [x.resolve(g.node[2]), y.resolve(g.node[3])]);
        let (sin, cos) = turn.to_radians().sin_cos();
        // The anchor goes to the point, and the node turns around it. In
        // the node's box: q -> point - node + R (q - anchor). Around the
        // origin o: u -> R u + R (o - anchor) + point - node - o.
        let [ox, oy] = g.origin;
        let (dx, dy) = (ox - anchor[0], oy - anchor[1]);
        let e = cos * dx - sin * dy + point[0] - g.node[0] - ox;
        let f = sin * dx + cos * dy + point[1] - g.node[1] - oy;
        // (a size or a length that is not a number: no move)
        let m = [cos, sin, -sin, cos, e, f];
        if m.iter().all(|v| v.is_finite()) { TransformFn::Matrix(m) } else { TransformFn::None }
    }
}

#[cfg(all(test, feature = "motion-path"))]
mod tests {
    use super::*;

    fn geo() -> Geometry {
        // a 20 x 10 node at (30, 40) in a 200 x 100 box, origin in its middle
        Geometry { node: [30.0, 40.0, 20.0, 10.0], area: [200.0, 100.0], radius: 0.0, origin: [10.0, 5.0] }
    }

    /// Where the matrix puts a point of the node's box, in the parent's box.
    fn map(m: TransformFn, g: &Geometry, q: [f32; 2]) -> [f32; 2] {
        let TransformFn::Matrix([a, b, c, d, e, f]) = m else { panic!("{m:?}") };
        let u = [q[0] - g.origin[0], q[1] - g.origin[1]];
        let v = [a * u[0] + c * u[1] + e, b * u[0] + d * u[1] + f];
        [v[0] + g.origin[0] + g.node[0], v[1] + g.origin[1] + g.node[1]]
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.05 && (a[1] - b[1]).abs() < 0.05
    }

    fn offset(path: &str, more: impl FnOnce(&mut Offset)) -> Offset {
        let (p, coord) = Path::parse(path).unwrap().unwrap();
        let mut o = Offset { path: Some(p), coord, ..Offset::default() };
        more(&mut o);
        o
    }

    #[test]
    fn values_parse() {
        assert_eq!(Path::parse("none"), Ok(None));
        assert!(matches!(Path::parse("path('M 0 0 L 100 0')"), Ok(Some((Path::Svg(_), CoordBox::Border)))));
        // (commas in the path data; a fill rule first)
        assert!(matches!(Path::parse("path(\"M 20 100 C 60 20, 140 20, 180 100\")"), Ok(Some((Path::Svg(_), _)))));
        assert!(matches!(Path::parse("path(evenodd, 'M 0 0 L 1, 1')"), Ok(Some((Path::Svg(_), _)))));
        assert!(matches!(Path::parse("ray(45deg closest-corner contain at 10px 20%)"), Ok(Some((Path::Ray { size: Extent::ClosestCorner, contain: true, at: Some(_), .. }, _)))));
        assert!(matches!(Path::parse("circle(50%) padding-box"), Ok(Some((Path::Circle { .. }, CoordBox::Padding)))));
        assert!(matches!(Path::parse("content-box"), Ok(Some((Path::Box, CoordBox::Content)))));
        assert!(matches!(Path::parse("xywh(10px 20px 30px 40px round 4px)"), Ok(Some((Path::Inset { .. }, _)))));
        assert!(matches!(Path::parse("polygon(0 0, 100% 0, 50% 100%)"), Ok(Some((Path::Polygon(_), _)))));
        assert!(Path::parse("ray(45deg 10px)").is_err(), "a ray has a size keyword, not a length");
        assert!(Path::parse("square(1px)").is_err());
        assert_eq!(Rotate::parse("auto"), Ok(Rotate::AUTO));
        assert_eq!(Rotate::parse("reverse 45deg"), Ok(Rotate { auto: true, reverse: true, angle: 45.0 }));
        assert_eq!(Rotate::parse("30deg"), Ok(Rotate { auto: false, reverse: false, angle: 30.0 }));
        assert!(Rotate::parse("sideways").is_err());
        assert_eq!(Position::parse("auto"), Ok(Position::Auto));
        assert_eq!(Position::parse("left top"), Ok(Position::At([Len::ZERO, Len::ZERO])));
        assert_eq!(parse_anchor("auto"), Ok(None));
        assert_eq!(parse_anchor("100% 50%"), Ok(Some([Len { px: 0.0, percent: 100.0, expr: 0 }, Len::HALF])));
    }

    #[test]
    fn a_path_puts_the_anchor_on_its_point() {
        let g = geo();
        // half way along a line from (0, 50) to (100, 50): (50, 50); the
        // center of the node (the anchor) goes there, not turned
        let o = offset("path('M 0 50 L 100 50')", |o| o.distance = Len { px: 0.0, percent: 50.0, expr: 0 });
        assert!(near(map(o.resolve(&g), &g, [10.0, 5.0]), [50.0, 50.0]));
        // a line going down: auto turns the node a quarter
        let o = offset("path('M 50 0 L 50 100')", |o| o.distance = Len::px(30.0));
        assert!(near(map(o.resolve(&g), &g, [10.0, 5.0]), [50.0, 30.0]));
        assert!(near(map(o.resolve(&g), &g, [20.0, 5.0]), [50.0, 40.0]), "the right end points down the path");
        // reverse: the other way; a fixed angle: not along the path
        let o = offset("path('M 50 0 L 50 100')", |o| (o.distance, o.rotate) = (Len::px(30.0), Rotate { auto: true, reverse: true, angle: 0.0 }));
        assert!(near(map(o.resolve(&g), &g, [20.0, 5.0]), [50.0, 20.0]));
        let o = offset("path('M 50 0 L 50 100')", |o| (o.distance, o.rotate) = (Len::px(30.0), Rotate { auto: false, reverse: false, angle: 0.0 }));
        assert!(near(map(o.resolve(&g), &g, [20.0, 5.0]), [60.0, 30.0]));
        // offset-anchor: the top left corner goes on the path
        let o = offset("path('M 0 50 L 100 50')", |o| o.anchor = Some([Len::ZERO, Len::ZERO]));
        assert!(near(map(o.resolve(&g), &g, [0.0, 0.0]), [0.0, 50.0]));
        // an open path stops at its end, a closed one goes around
        let o = offset("path('M 0 50 L 100 50')", |o| o.distance = Len::px(150.0));
        assert!(near(map(o.resolve(&g), &g, [10.0, 5.0]), [100.0, 50.0]));
        let o = offset("path('M 0 0 L 100 0 L 100 100 Z')", |o| o.distance = Len::px(-10.0));
        let p = map(o.resolve(&g), &g, [10.0, 5.0]);
        assert!((p[0] - 7.07).abs() < 0.1 && (p[1] - 7.07).abs() < 0.1, "{p:?}");
    }

    #[test]
    fn shapes_start_where_the_web_starts() {
        let g = geo();
        let r = |o: Offset| map(o.resolve(&g), &g, [10.0, 5.0]);
        // a circle around the middle (100, 50), radius the closest side 50:
        // it starts at its right and goes clockwise (down first)
        assert!(near(r(offset("circle()", |_| {})), [150.0, 50.0]));
        let quarter = std::f32::consts::PI * 50.0 / 2.0;
        assert!(near(r(offset("circle()", |o| o.distance = Len::px(quarter))), [100.0, 100.0]), "{:?}", r(offset("circle()", |o| o.distance = Len::px(quarter))));
        // offset-position gives the center of a circle without at
        assert!(near(r(offset("circle(10px)", |o| o.position = Position::At([Len::px(20.0), Len::px(30.0)]))), [30.0, 30.0]));
        // inset: from the left end of the top edge, clockwise
        assert!(near(r(offset("inset(10px)", |_| {})), [10.0, 10.0]));
        assert!(near(r(offset("inset(10px)", |o| o.distance = Len::px(190.0))), [190.0, 20.0]));
        // a box alone: the parent's box
        assert!(near(r(offset("border-box", |o| o.distance = Len { px: 0.0, percent: 50.0, expr: 0 })), [200.0, 100.0]));
        // a ray from the middle, 90deg is to the right; it is not clamped
        assert!(near(r(offset("ray(90deg)", |o| o.distance = Len::px(30.0))), [130.0, 50.0]));
        assert!(near(r(offset("ray(180deg)", |o| o.distance = Len { px: 0.0, percent: 100.0, expr: 0 })), [100.0, 100.0]), "closest-side: 50 px");
        // ray(): 90deg is the x axis, so auto does not turn the node
        let o = offset("ray(90deg)", |o| o.distance = Len::px(30.0));
        assert!(near(map(o.resolve(&g), &g, [20.0, 5.0]), [140.0, 50.0]));
        // offset-position: auto starts the ray at the node's own corner
        assert!(near(r(offset("ray(90deg)", |o| (o.position, o.distance) = (Position::Auto, Len::px(10.0)))), [40.0, 40.0]));
        // contain: the node stays in the path
        assert!(near(r(offset("ray(90deg closest-side contain)", |o| o.distance = Len { px: 0.0, percent: 200.0, expr: 0 })), [140.0, 50.0]));
    }

    #[test]
    fn paths_blend() {
        let a = Path::parse("path('M 0 0 L 100 0')").unwrap().unwrap().0;
        let b = Path::parse("path('M 0 100 L 100 100')").unwrap().unwrap().0;
        assert_eq!(a.mix(&b, 0.5), Path::parse("path('M 0 50 L 100 50')").unwrap().unwrap().0);
        let c = Path::parse("circle(10px)").unwrap().unwrap().0;
        assert_eq!(a.mix(&c, 0.4), a, "different kinds switch half way");
        assert_eq!(a.mix(&c, 0.6), c);
        let d = Path::parse("circle(30px)").unwrap().unwrap().0;
        assert_eq!(c.mix(&d, 0.5), Path::parse("circle(20px)").unwrap().unwrap().0);
        assert_eq!(Rotate::AUTO.mix(&Rotate { auto: true, reverse: false, angle: 90.0 }, 0.5).angle, 45.0);
    }
}
