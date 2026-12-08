//! Light hinting: fit glyph outlines to the pixel rows.
//!
//! Only `y` moves, like FreeType's "light" mode. Widths, advances and the
//! position within a pixel along `x` stay exact, so layout does not change.
//!
//! Per font (once): the heights that many glyphs share ([`Zones`]) are
//! measured from the outlines of a few letters: Latin ones, or Cyrillic or
//! Greek ones in a font without Latin (those scripts have the same kinds of
//! heights). CJK ideographs have no x-height or cap height; they fill a
//! box, and the bottom and the top of that box are two more zones.
//!
//! Per glyph and size:
//! 1. find the flat parts of the outline (tops and bottoms of bars, bowls
//!    and stems) and group them into edges;
//! 2. pair a bottom edge with the top edge above it: a horizontal stem;
//! 3. give edges a whole-pixel position: edges in a zone go to the zone's
//!    row, stems get a whole number of pixels (at least one) and sit on
//!    whole rows, other edges go to the nearest row;
//! 4. move every point by interpolating between those edges.
//!
//! [`Fit::embolden`] also makes stems a little wider (sideways only), which
//! keeps small text from looking thin.

use crate::{Font, GlyphId, OutlineSink};

/// A height shared by many glyphs, in font units (y up).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Zone {
    /// Where flat shapes end (the top of "x", the bottom of "H").
    pub flat: f32,
    /// Where round shapes end (the top of "o"): a little past `flat`.
    pub round: f32,
}

/// The alignment zones of a font, found from its outlines. `None`: the font
/// has no letters to measure that zone with.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Zones {
    pub baseline: Option<Zone>,
    pub x_height: Option<Zone>,
    pub cap_height: Option<Zone>,
    pub ascender: Option<Zone>,
    pub descender: Option<Zone>,
    /// The bottom of the box CJK ideographs are drawn in (the ideographic
    /// baseline): where the lowest strokes of 口 and 土 end. With this zone
    /// and the next, the strokes at the edges of the box sit on the same
    /// pixel rows all along a line of text.
    pub ideographic: Option<Zone>,
    /// The top of that box: where the highest strokes of 口 and 工 end.
    pub ideographic_top: Option<Zone>,
    /// The usual thickness of horizontal stems (0: unknown).
    pub stem: f32,
}

/// How an outline is fitted to the pixel grid.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Fit {
    /// Size in device pixels per em.
    pub ppem: f32,
    /// Snap heights and horizontal stems to whole pixel rows.
    pub hint: bool,
    /// Make shapes this many device pixels wider (sideways only).
    pub embolden: f32,
}

const MOVE: u8 = 0;
const LINE: u8 = 1;
const QUAD: u8 = 2;
const CUBIC: u8 = 3;
const CLOSE: u8 = 4;

/// A recorded outline: the verbs, and all their points in order.
#[derive(Default, Clone)]
struct Outline {
    verbs: Vec<u8>,
    points: Vec<[f32; 2]>,
    /// Index of the first point of each contour.
    contours: Vec<usize>,
}

impl OutlineSink for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(self.points.len());
        self.verbs.push(MOVE);
        self.points.push([x, y]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.verbs.push(LINE);
        self.points.push([x, y]);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.verbs.push(QUAD);
        self.points.extend([[cx, cy], [x, y]]);
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.verbs.push(CUBIC);
        self.points.extend([[c1x, c1y], [c2x, c2y], [x, y]]);
    }
    fn close(&mut self) {
        self.verbs.push(CLOSE);
    }
}

impl Outline {
    fn of(font: &Font, glyph: GlyphId) -> Option<Outline> {
        let mut o = Outline::default();
        (font.outline(glyph, &mut o) && !o.points.is_empty()).then_some(o)
    }

    fn emit(&self, sink: &mut dyn OutlineSink) {
        let mut p = self.points.iter();
        let mut next = || p.next().copied().unwrap_or_default();
        for &v in &self.verbs {
            match v {
                MOVE => {
                    let [x, y] = next();
                    sink.move_to(x, y)
                }
                LINE => {
                    let [x, y] = next();
                    sink.line_to(x, y)
                }
                QUAD => {
                    let ([cx, cy], [x, y]) = (next(), next());
                    sink.quad_to(cx, cy, x, y)
                }
                CUBIC => {
                    let ([ax, ay], [bx, by], [x, y]) = (next(), next(), next());
                    sink.cubic_to(ax, ay, bx, by, x, y)
                }
                _ => sink.close(),
            }
        }
    }

    /// The points of each contour (the control polygon), without a last
    /// point that repeats the first.
    fn contours(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.contours.iter().enumerate().map(|(i, &start)| {
            let mut end = self.contours.get(i + 1).copied().unwrap_or(self.points.len());
            if end - start > 1 && self.points[end - 1] == self.points[start] {
                end -= 1;
            }
            start..end
        })
    }

    /// Lowest and highest y of the curves (not of the control points).
    fn y_range(&self) -> (f32, f32) {
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        let mut add = |y: f32| {
            lo = lo.min(y);
            hi = hi.max(y);
        };
        let (mut i, mut y0) = (0, 0.0);
        for &v in &self.verbs {
            let y = |n: usize| self.points[i + n][1];
            match v {
                MOVE | LINE => {
                    add(y(0));
                    y0 = y(0);
                    i += 1;
                }
                QUAD => {
                    let (c, y1) = (y(0), y(1));
                    let d = y0 - 2.0 * c + y1;
                    let t = if d != 0.0 { (y0 - c) / d } else { -1.0 };
                    if t > 0.0 && t < 1.0 {
                        add(y0 + t * (2.0 * (c - y0) + t * d));
                    }
                    add(y1);
                    y0 = y1;
                    i += 2;
                }
                CUBIC => {
                    let (c1, c2, y1) = (y(0), y(1), y(2));
                    // the derivative is a quadratic: a t^2 + b t + c
                    let (a, b, c) = (-y0 + 3.0 * c1 - 3.0 * c2 + y1, 2.0 * (y0 - 2.0 * c1 + c2), c1 - y0);
                    let at = |t: f32| {
                        let u = 1.0 - t;
                        u * u * u * y0 + 3.0 * u * u * t * c1 + 3.0 * u * t * t * c2 + t * t * t * y1
                    };
                    let roots = if a.abs() < 1e-6 {
                        [if b != 0.0 { -c / b } else { -1.0 }, -1.0]
                    } else {
                        let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
                        [(-b + disc) / (2.0 * a), (-b - disc) / (2.0 * a)]
                    };
                    for t in roots {
                        if t > 0.0 && t < 1.0 {
                            add(at(t));
                        }
                    }
                    add(y1);
                    y0 = y1;
                    i += 3;
                }
                _ => {}
            }
        }
        (lo, hi)
    }

    /// The area of the ink, in font units squared (holes count out).
    fn area(&self) -> f64 {
        /// Adds up the area under each piece of the outline.
        #[derive(Default)]
        struct Sum {
            twice: f64,
            start: [f64; 2],
            at: [f64; 2],
        }
        impl Sum {
            fn chord(&mut self, x: f64, y: f64) {
                self.twice += self.at[0] * y - x * self.at[1];
                self.at = [x, y];
            }
        }
        impl OutlineSink for Sum {
            fn move_to(&mut self, x: f32, y: f32) {
                self.start = [x as f64, y as f64];
                self.at = self.start;
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.chord(x as f64, y as f64);
            }
            fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
                // the chord, and two thirds of the triangle of the control point
                let (a, c, p) = (self.at, [cx as f64, cy as f64], [x as f64, y as f64]);
                self.twice += 2.0 / 3.0 * ((c[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (c[1] - a[1]));
                self.chord(p[0], p[1]);
            }
            fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
                let (a, b, c, p) = (self.at, [c1x as f64, c1y as f64], [c2x as f64, c2y as f64], [x as f64, y as f64]);
                for i in 1..=16 {
                    let t = i as f64 / 16.0;
                    let u = 1.0 - t;
                    let at = |k: usize| u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * p[k];
                    self.chord(at(0), at(1));
                }
            }
            fn close(&mut self) {
                let [x, y] = self.start;
                self.chord(x, y);
            }
        }
        let mut sum = Sum::default();
        self.emit(&mut sum);
        (sum.twice / 2.0).abs()
    }

    /// True when outer contours run clockwise (TrueType); CFF runs the other way.
    fn clockwise(&self) -> bool {
        let mut area = 0.0f64;
        for c in self.contours() {
            let p = &self.points[c];
            for (i, a) in p.iter().enumerate() {
                let b = p[(i + 1) % p.len()];
                area += a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64;
            }
        }
        area < 0.0
    }
}

/// A flat part of the outline, or several at one height.
#[derive(Clone, Copy, Debug)]
struct Edge {
    y: f32,
    /// The ink is below this edge (the top of a shape).
    top: bool,
    x0: f32,
    x1: f32,
    /// Total length of the flat parts.
    len: f32,
    /// The other edge of the stem, as an index.
    partner: Option<usize>,
}

/// Steepest slope that still counts as flat.
const FLAT_SLOPE: f32 = 1.0 / 12.0;

/// The horizontal edges of an outline, sorted by height, with stems paired.
fn edges(o: &Outline, upem: f32) -> Vec<Edge> {
    let cw = o.clockwise();
    let min_len = upem * 0.02;
    let mut segments: Vec<Edge> = Vec::new();
    for c in o.contours() {
        let p = &o.points[c];
        let n = p.len();
        if n < 3 {
            continue;
        }
        // 0: not flat, 1: flat to the right, -1: flat to the left
        let dir = |i: usize| {
            let (a, b) = (p[i % n], p[(i + 1) % n]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            if dx != 0.0 && dy.abs() <= FLAT_SLOPE * dx.abs() { dx.signum() as i32 } else { 0 }
        };
        // start where a run starts, so no run is cut in two
        let Some(start) = (0..n).find(|&i| dir(i) != dir(i + n - 1)) else { continue };
        let mut i = 0;
        while i < n {
            let d = dir(start + i);
            let first = i;
            while i < n && dir(start + i) == d {
                i += 1;
            }
            if d == 0 {
                continue;
            }
            let run = (first..=i).map(|j| p[(start + j) % n]);
            let top = (d > 0) == cw;
            let (mut x0, mut x1, mut y) = (f32::INFINITY, f32::NEG_INFINITY, if top { f32::NEG_INFINITY } else { f32::INFINITY });
            for q in run {
                x0 = x0.min(q[0]);
                x1 = x1.max(q[0]);
                y = if top { y.max(q[1]) } else { y.min(q[1]) };
            }
            if x1 - x0 >= min_len {
                segments.push(Edge { y, top, x0, x1, len: x1 - x0, partner: None });
            }
        }
    }
    rf_util::sort::sort_by(&mut segments, |a, b| a.y.total_cmp(&b.y));

    // flat parts of one kind at (nearly) one height are one edge
    let merge = upem / 128.0;
    let mut edges: Vec<Edge> = Vec::new();
    for s in segments {
        match edges.iter_mut().rev().take_while(|e| s.y - e.y <= merge).find(|e| e.top == s.top) {
            Some(e) => {
                if s.len > e.len {
                    e.y = s.y;
                }
                *e = Edge { x0: e.x0.min(s.x0), x1: e.x1.max(s.x1), len: e.len + s.len, ..*e };
            }
            None => edges.push(s),
        }
    }
    rf_util::sort::sort_by(&mut edges, |a, b| a.y.total_cmp(&b.y));

    // a stem: a bottom edge and the nearest top edge above it
    let max_stem = upem * 0.3;
    for b in (0..edges.len()).rev() {
        if edges[b].top {
            continue;
        }
        let e = edges[b];
        let found = (b + 1..edges.len()).find(|&t| {
            let c = &edges[t];
            c.top && c.partner.is_none() && c.y > e.y && c.y - e.y <= max_stem && c.x0.max(e.x0) < c.x1.min(e.x1)
        });
        if let Some(t) = found {
            edges[b].partner = Some(t);
            edges[t].partner = Some(b);
        }
    }
    edges
}

/// An edge with its new position. Heights are in device pixels.
#[derive(Clone, Copy)]
struct Anchor {
    y: f32,
    fit: f32,
    top: bool,
}

/// Edges of different kinds that are this far apart (pixels) keep at least
/// one pixel between them, so stems and gaps do not close.
const KEEP_APART: f32 = 0.6;

/// Add `new` to `anchors` (sorted by `y`) when the order of the edges is
/// kept and nothing closes up. All or nothing.
fn insert(anchors: &mut Vec<Anchor>, new: &[Anchor]) -> bool {
    // is there enough room between `low` and the anchor `high` above it?
    let room = |low: &Anchor, high: &Anchor| {
        let need = if low.top != high.top && high.y - low.y >= KEEP_APART { 1.0 } else { 0.0 };
        high.fit - low.fit >= need
    };
    let place = |anchors: &[Anchor], n: &Anchor| anchors.partition_point(|a| a.y < n.y);
    for n in new {
        let at = place(anchors, n);
        let ok = match anchors.get(at) {
            Some(same) if same.y == n.y => same.fit == n.fit,
            above => (at == 0 || room(&anchors[at - 1], n)) && above.is_none_or(|a| room(n, a)),
        };
        if !ok {
            return false;
        }
    }
    for n in new {
        let at = place(anchors, n);
        if anchors.get(at).is_none_or(|a| a.y != n.y) {
            anchors.insert(at, *n);
        }
    }
    true
}

/// The new height (pixels) of height `y` (pixels): between two anchors it
/// is interpolated, outside them it moves with the nearest one.
fn warp(anchors: &[Anchor], y: f32) -> f32 {
    let at = anchors.partition_point(|a| a.y <= y);
    match (at.checked_sub(1).map(|i| anchors[i]), anchors.get(at)) {
        (Some(a), Some(b)) => a.fit + (y - a.y) * (b.fit - a.fit) / (b.y - a.y),
        (Some(a), None) | (None, Some(&a)) => y + a.fit - a.y,
        (None, None) => y,
    }
}

/// The row of an edge at height `y` (font units) when it is in the zone.
fn zone_row(zone: &Zone, y: f32, k: f32, fuzz: f32) -> Option<f32> {
    if y < zone.flat.min(zone.round) - fuzz || y > zone.flat.max(zone.round) + fuzz {
        return None;
    }
    let flat = (zone.flat * k).round();
    let over = (zone.round - zone.flat) * k;
    // an overshoot under 3/4 pixel is dropped: round and flat letters line up
    let is_round = (y - zone.round).abs() < (y - zone.flat).abs();
    Some(if is_round && over.abs() >= 0.75 { flat + over.round() } else { flat })
}

/// What FreeType adds to the x-height before it cuts it to a row (40/64).
const X_HEIGHT_UP: f32 = 40.0 / 64.0;

/// The vertical scale (pixels per font unit) that hinting fits to, for a
/// size of `k` pixels per font unit. As FreeType's light hinting does
/// (`af_latin_metrics_scale_dim`), the top of round small letters (the
/// x-height with its overshoot) plus 40/64 pixel is cut to a row, and all
/// heights are scaled by as much: the x-height goes up already from 3/8 of
/// a pixel over a row, so small text is as tall as in Chrome and other
/// programs on Linux (12 px Noto Sans: 7 rows, not 6).
pub(crate) fn vertical_scale(zones: &Zones, k: f32) -> f32 {
    let Some(x) = zones.x_height else { return k };
    let shoot = x.flat.max(x.round) * k;
    let fitted = (shoot + X_HEIGHT_UP).floor();
    if shoot > 0.0 && fitted > 0.0 { k * fitted / shoot } else { k }
}

/// Stem thickness in whole pixels, at least one.
fn stem_rows(width: f32) -> f32 {
    width.round().max(1.0)
}

/// Give the edges whole-pixel positions. `k`: pixels per font unit.
fn fit(edges: &[Edge], zones: &Zones, upem: f32, k: f32) -> Vec<Anchor> {
    let fuzz = upem * 0.007;
    let mut anchors: Vec<Anchor> = Vec::with_capacity(edges.len());
    let mut fitted = vec![None; edges.len()];
    let px = |e: &Edge| e.y * k;

    // 1. edges in a zone
    for (i, e) in edges.iter().enumerate() {
        let near = if e.top { [zones.x_height, zones.cap_height, zones.ascender, zones.ideographic_top] } else { [zones.baseline, zones.descender, zones.ideographic, None] };
        let row = near.iter().flatten().find_map(|z| zone_row(z, e.y, k, fuzz));
        if let Some(row) = row
            && insert(&mut anchors, &[Anchor { y: px(e), fit: row, top: e.top }])
        {
            fitted[i] = Some(row);
        }
    }
    // 2. stems, the long ones first
    let mut stems: Vec<(usize, usize)> = edges.iter().enumerate().filter_map(|(b, e)| (!e.top).then_some((b, e.partner?))).collect();
    rf_util::sort::sort_by(&mut stems, |a, b| (edges[b.0].len + edges[b.1].len).total_cmp(&(edges[a.0].len + edges[a.1].len)));
    for (b, t) in stems {
        let (eb, et) = (&edges[b], &edges[t]);
        let width = (et.y - eb.y) * k;
        // stems close to the font's usual stem all get the same thickness
        let usual = zones.stem * k;
        let rows = stem_rows(if (width - usual).abs() < 0.2 * usual { usual } else { width });
        let anchor = |e: &Edge, fit: f32| Anchor { y: px(e), fit, top: e.top };
        match (fitted[b], fitted[t]) {
            (Some(_), Some(_)) => {}
            (Some(row), None) => {
                if insert(&mut anchors, &[anchor(et, row + rows)]) {
                    fitted[t] = Some(row + rows);
                }
            }
            (None, Some(row)) => {
                if insert(&mut anchors, &[anchor(eb, row - rows)]) {
                    fitted[b] = Some(row - rows);
                }
            }
            (None, None) => {
                let exact = (px(eb) + px(et) - rows) * 0.5;
                let row = exact.round();
                // the nearest row first, then the next nearest
                let second = if exact > row { row + 1.0 } else { row - 1.0 };
                for row in [row, second] {
                    if insert(&mut anchors, &[anchor(eb, row), anchor(et, row + rows)]) {
                        (fitted[b], fitted[t]) = (Some(row), Some(row + rows));
                        break;
                    }
                }
            }
        }
    }
    // 3. edges that are alone (the top of "t"): the nearest row from where
    // the other edges put them
    for (i, e) in edges.iter().enumerate() {
        if fitted[i].is_none() && e.partner.is_none() && e.len >= upem * 0.04 {
            let row = warp(&anchors, px(e)).round();
            insert(&mut anchors, &[Anchor { y: px(e), fit: row, top: e.top }]);
        }
    }
    anchors
}

/// Widen the shapes of `o` by `ax` font units sideways and `ay` up and
/// down: every point moves by how much its outline faces that way.
fn embolden(o: &mut Outline, ax: f32, ay: f32) {
    let sign = if o.clockwise() { 1.0 } else { -1.0 };
    let mut moved = o.points.clone();
    let ranges: Vec<_> = o.contours().collect();
    for c in ranges {
        let p = &o.points[c.clone()];
        let n = p.len();
        // unit direction from point i to the next different point
        let dir = |i: usize, step: usize| {
            (1..n).map(|j| p[(i + j * step) % n]).find(|q| *q != p[i]).map(|q| {
                let (dx, dy) = (q[0] - p[i][0], q[1] - p[i][1]);
                let len = (dx * dx + dy * dy).sqrt();
                [dx / len, dy / len]
            })
        };
        for i in 0..n {
            let (Some(out), Some(back)) = (dir(i, 1), dir(i, n - 1)) else { continue };
            let inward = [-back[0], -back[1]]; // direction of travel into the point
            // the outward normal of a clockwise contour is (-dy, dx)
            let dot = inward[0] * out[0] + inward[1] * out[1];
            let k = sign * 0.5 / (1.0 + dot).max(0.5);
            moved[c.start + i][0] -= (inward[1] + out[1]) * k * ax;
            moved[c.start + i][1] += (inward[0] + out[0]) * k * ay;
        }
        // a last point that repeats the first moves with it
        let end = c.end;
        if end < o.points.len() && o.contours.binary_search(&end).is_err() {
            moved[end] = moved[c.start];
        }
    }
    o.points = moved;
}

/// Median of the values (0 when empty).
fn median(mut v: Vec<f32>) -> Option<f32> {
    rf_util::sort::sort_by(&mut v, f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The letters of a script that show its heights. A pair is (letters with
/// a flat end, letters with a round end).
struct Letters {
    baseline: (&'static str, &'static str),
    x_height: (&'static str, &'static str),
    cap_height: (&'static str, &'static str),
    /// Letters that reach above the x-height, and below the baseline.
    ascender: &'static str,
    descender: &'static str,
}

/// Latin first: nearly every font has it. Cyrillic and Greek are built
/// like Latin (small and capital letters on one baseline), so a font with
/// only one of them gets the same zones from its own letters.
const SCRIPTS: [Letters; 3] = [
    Letters { baseline: ("xzHEIL", "oecOCs"), x_height: ("xzvw", "oecs"), cap_height: ("HEITZ", "OCGS"), ascender: "bdhkl", descender: "pq" },
    Letters { baseline: ("хпнгНПГТШ", "оесОСэ"), x_height: ("хпнгтш", "оесэ"), cap_height: ("НПГТШЕ", "ОСЭ"), ascender: "бф", descender: "руф" },
    Letters { baseline: ("ιπτκΗΠΙΕ", "οεσαΟΘ"), x_height: ("πτκι", "οεσα"), cap_height: ("ΗΠΙΕΤΓ", "ΟΘ"), ascender: "βδζθλ", descender: "ρμγηφ" },
];

/// Ideographs whose lowest stroke is a bar at the bottom of the box, and
/// whose highest one is a bar at its top.
const IDEOGRAPH_BOTTOMS: &str = "口日目田土王山工";
const IDEOGRAPH_TOPS: &str = "口日目田工王";

pub(crate) fn find_zones(font: &Font) -> Zones {
    let upem = font.metrics().units_per_em.max(1) as f32;
    zones_from(upem, |ch| font.glyph_id(ch).and_then(|g| Outline::of(font, g)))
}

/// The zones of a font from the outlines of its letters (`None`: the font
/// has no such letter). A script is only looked at when the scripts before
/// it gave nothing, so a Latin font is measured as fast as ever.
fn zones_from(upem: f32, outline: impl Fn(char) -> Option<Outline>) -> Zones {
    // the median top (or bottom) of some letters
    let height = |chars: &str, top: bool| {
        median(chars.chars().filter_map(|ch| outline(ch).map(|o| if top { o.y_range().1 } else { o.y_range().0 })).collect())
    };
    let zone = |(flat, round): (&str, &str), top: bool| {
        let flat = height(flat, top)?;
        let round = height(round, top).unwrap_or(flat);
        // an overshoot is small and points away from the shape
        let ok = (round - flat).abs() < upem * 0.04 && (round >= flat) == top;
        Some(Zone { flat, round: if ok { round } else { flat } })
    };
    // the first script that has letters for a zone
    let of = |letters: fn(&Letters) -> (&'static str, &'static str), top: bool| SCRIPTS.iter().find_map(|s| zone(letters(s), top));
    let stem = "oeETHоеЕТНοεΕΤΗ口日目".chars().find_map(|ch| {
        let e = edges(&outline(ch)?, upem);
        median(e.iter().filter_map(|b| (!b.top).then_some(e[b.partner?].y - b.y)).collect())
    });
    Zones {
        baseline: of(|s| s.baseline, false),
        x_height: of(|s| s.x_height, true),
        cap_height: of(|s| s.cap_height, true),
        ascender: of(|s| (s.ascender, ""), true),
        descender: of(|s| (s.descender, ""), false),
        ideographic: zone((IDEOGRAPH_BOTTOMS, ""), false),
        ideographic_top: zone((IDEOGRAPH_TOPS, ""), true),
        stem: stem.unwrap_or(0.0),
    }
}

pub(crate) fn outline_fitted(font: &Font, glyph: GlyphId, fit_to: &Fit, sink: &mut dyn OutlineSink) -> bool {
    outline_styled(font, glyph, fit_to, 0.0, 0.0, sink)
}

/// The outline of a glyph with its heights on the pixel rows, when
/// `fit_to` asks for that. `None`: the glyph has no outline.
fn hinted(font: &Font, glyph: GlyphId, fit_to: &Fit) -> Option<Outline> {
    let upem = font.metrics().units_per_em.max(1) as f32;
    let k = fit_to.ppem / upem;
    let mut o = Outline::of(font, glyph)?;
    if k > 0.0 && k.is_finite() && fit_to.hint {
        // (the rows are fitted at FreeType's scale; the points go back to this size's units)
        let ky = vertical_scale(font.zones(), k);
        let anchors = fit(&edges(&o, upem), font.zones(), upem, ky);
        if !anchors.is_empty() {
            for p in &mut o.points {
                p[1] = warp(&anchors, p[1] * ky) / k;
            }
        }
    }
    Some(o)
}

/// Two contours that start further apart than this (in em) are not the
/// same contour of two weights of one design.
const SAME_START: f32 = 0.3;

/// The lowest and the highest x of the points of an outline.
fn x_range(o: &Outline) -> (f32, f32) {
    o.points.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])))
}

/// The outline of `glyph` at a weight between two faces of one family:
/// `t` of the way (0 to 1) from this font's glyph to `theirs` of `other`.
/// The result is in this font's units.
///
/// When both faces draw the glyph the same way (the same contours, points
/// and kinds of curves, as the faces of one design mostly do), every
/// point moves on a straight line from its place in one face to its place
/// in the other, as in a variable font. Each face is fitted to the pixel
/// rows first, so at 0 and at 1 this is that face as it is drawn alone,
/// and the shape changes evenly in between.
///
/// When they do not, the glyph is made from this face: its strokes get
/// wider or thinner until it has as much ink as the glyph has at this
/// weight (between the ink of the two faces), and it is stretched to the
/// place and the width the glyph has between the two faces. So it sits in
/// its advance like the blended glyphs next to it, and where the nearest
/// face changes the two versions have the same ink and the same width.
///
/// False (and nothing is sent to `sink`) when one of the glyphs has no
/// outline.
pub(crate) fn outline_between(font: &Font, glyph: GlyphId, other: &Font, theirs: GlyphId, t: f32, fit_to: &Fit, sink: &mut dyn OutlineSink) -> bool {
    let (Some(mut o), Some(b)) = (hinted(font, glyph, fit_to), hinted(other, theirs, fit_to)) else { return false };
    let upem = font.metrics().units_per_em.max(1) as f32;
    // (the other face in this font's units)
    let s = upem / other.metrics().units_per_em.max(1) as f32;
    let k = fit_to.ppem / upem;
    let wider = if k > 0.0 && k.is_finite() { fit_to.embolden / k } else { 0.0 };
    let near = |i: usize| (o.points[i][0] - b.points[i][0] * s).abs() < SAME_START * upem && (o.points[i][1] - b.points[i][1] * s).abs() < SAME_START * upem;
    if o.verbs == b.verbs && o.points.len() == b.points.len() && o.contours.iter().all(|&i| near(i)) {
        for (p, q) in o.points.iter_mut().zip(&b.points) {
            p[0] += (q[0] * s - p[0]) * t;
            p[1] += (q[1] * s - p[1]) * t;
        }
        if wider != 0.0 {
            embolden(&mut o, wider, 0.0);
        }
        o.emit(sink);
        return true;
    }
    // not drawn the same way: this face's glyph with the ink and the
    // width of that weight
    let (own, their) = (font.zones().stem, other.zones().stem * s);
    let (ink, their_ink) = (o.area(), b.area() * (s * s) as f64);
    let want = ink + (their_ink - ink) * t as f64;
    let ((l0, r0), (lb, rb)) = (x_range(&o), x_range(&b));
    let (left, right) = (l0 + (lb * s - l0) * t, r0 + (rb * s - r0) * t);
    // this face's glyph with strokes `stroke` wider, in the box of that weight
    let shaped = |stroke: f32| {
        let mut g = o.clone();
        if stroke != 0.0 {
            embolden(&mut g, stroke, stroke * crate::SYNTH_Y_RATIO);
        }
        let (l1, r1) = x_range(&g);
        if r1 - l1 > 1.0 && right > left {
            let scale = (right - left) / (r1 - l1);
            for p in &mut g.points {
                p[0] = left + (p[0] - l1) * scale;
            }
        }
        g
    };
    // A first stroke from the stems of the two fonts (those of horizontal
    // bars; upright strokes change more), or a usual one when they are
    // not known. Then the stroke that gives the ink of that weight: the
    // ink grows nearly evenly with the stroke.
    let guess = if own > 0.0 && their > 0.0 { t * (their - own) / crate::SYNTH_Y_RATIO } else { t * crate::SYNTH_BOLD_EM * upem * if their_ink >= ink { 1.0 } else { -1.0 } };
    let mut g = shaped(guess);
    let got = g.area();
    if guess.abs() > 0.01 && (got - ink).abs() > ink * 1e-4 {
        let mut stroke = guess * ((want - ink) / (got - ink)) as f32;
        // (never the other way, never far from the first one, and never
        // so thin that a stroke breaks)
        stroke = if guess > 0.0 { stroke.clamp(0.0, 3.0 * guess) } else { stroke.clamp(3.0 * guess, 0.0) };
        if own > 0.0 {
            stroke = stroke.max(-crate::SYNTH_THIN_MAX * own / crate::SYNTH_Y_RATIO);
        }
        g = shaped(stroke);
    }
    if wider != 0.0 {
        embolden(&mut g, wider, 0.0);
    }
    g.emit(sink);
    true
}

/// Like `outline_fitted`, and made bolder all around by `bold` em (a bold
/// face made from a regular one; below 0: thinner), then moved right by
/// `shift` em.
pub(crate) fn outline_styled(font: &Font, glyph: GlyphId, fit_to: &Fit, bold: f32, shift: f32, sink: &mut dyn OutlineSink) -> bool {
    let upem = font.metrics().units_per_em.max(1) as f32;
    let k = fit_to.ppem / upem;
    let fitted = k > 0.0 && k.is_finite() && (fit_to.hint || fit_to.embolden != 0.0);
    if !fitted && bold == 0.0 && shift == 0.0 {
        return font.outline(glyph, sink);
    }
    let Some(mut o) = hinted(font, glyph, fit_to) else { return false };
    let wider = if fitted { fit_to.embolden / k } else { 0.0 };
    if wider != 0.0 || bold != 0.0 {
        embolden(&mut o, wider + bold * upem, bold * crate::SYNTH_Y_RATIO * upem);
    }
    if shift != 0.0 {
        o.points.iter_mut().for_each(|p| p[0] += shift * upem);
    }
    o.emit(sink);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font(name: &str) -> Font {
        let path = format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
        Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
    }

    fn fitted(f: &Font, ch: char, ppem: f32) -> Outline {
        let mut o = Outline::default();
        assert!(f.outline_fitted(f.glyph_id(ch).unwrap(), &Fit { ppem, hint: true, embolden: 0.0 }, &mut o));
        o
    }

    fn whole(v: f32) -> bool {
        (v - v.round()).abs() < 1e-3
    }

    #[test]
    fn zones_of_noto_sans() {
        let z = *font("NotoSans-Regular.ttf").zones();
        // from the font's OS/2 table: sxHeight 536, sCapHeight 714
        assert_eq!(z.baseline.unwrap().flat, 0.0);
        assert_eq!(z.x_height.unwrap().flat, 536.0);
        assert_eq!(z.cap_height.unwrap().flat, 714.0);
        let (x, cap, base) = (z.x_height.unwrap(), z.cap_height.unwrap(), z.baseline.unwrap());
        assert!(x.round > x.flat && x.round < x.flat + 20.0, "{x:?}");
        assert!(cap.round > cap.flat && cap.round < cap.flat + 20.0, "{cap:?}");
        assert!(base.round < 0.0 && base.round > -20.0, "{base:?}");
        assert!(z.ascender.unwrap().flat > cap.flat, "{z:?}");
        assert!(z.descender.unwrap().flat < -150.0, "{z:?}");
        assert!(z.stem > 40.0 && z.stem < 120.0, "{z:?}");
    }

    #[test]
    fn cyrillic_and_greek_letters_give_the_zones_of_a_font_without_latin() {
        let f = font("NotoSans-Regular.ttf");
        let latin = *f.zones();
        assert_eq!((latin.ideographic, latin.ideographic_top), (None, None), "no ideographs in this font");
        // the same font as if it had only one script
        let only = |keep: std::ops::RangeInclusive<char>| zones_from(1000.0, |ch| keep.contains(&ch).then(|| f.glyph_id(ch).and_then(|g| Outline::of(&f, g))).flatten());
        for (script, z) in [("Cyrillic", only('\u{400}'..='\u{4FF}')), ("Greek", only('\u{370}'..='\u{3FF}'))] {
            let near = |a: Option<Zone>, b: Option<Zone>| (a.unwrap().flat - b.unwrap().flat).abs() <= 12.0;
            assert!(near(z.baseline, latin.baseline), "{script}: {:?}", z.baseline);
            assert!(near(z.x_height, latin.x_height), "{script}: {:?} vs {:?}", z.x_height, latin.x_height);
            assert!(near(z.cap_height, latin.cap_height), "{script}: {:?} vs {:?}", z.cap_height, latin.cap_height);
            assert!(z.ascender.unwrap().flat > z.x_height.unwrap().flat + 100.0, "{script}: {:?}", z.ascender);
            assert!(z.descender.unwrap().flat < -100.0, "{script}: {:?}", z.descender);
            assert!(z.x_height.unwrap().round >= z.x_height.unwrap().flat, "{script}");
            assert!(z.stem > 40.0 && z.stem < 120.0, "{script}: {}", z.stem);
        }
        // no letters at all: no zones (stems are still fitted)
        assert_eq!(zones_from(1000.0, |_| None), Zones::default());
        // in a font with Latin, the other scripts sit on the Latin rows
        for ppem in [11.0, 13.0, 16.5] {
            let k = ppem / 1000.0;
            let (x_row, cap_row) = ((latin.x_height.unwrap().flat * k).round(), (latin.cap_height.unwrap().flat * k).round());
            for ch in "хпнгтшоесπτκοεσ".chars() {
                let (lo, hi) = fitted(&f, ch, ppem).y_range();
                assert!((hi * k - x_row).abs() < 1e-3 && (lo * k).abs() < 1e-3, "{ch} at {ppem}: {} {}", lo * k, hi * k);
            }
            for ch in "НПГТШОСΗΠΕΤΟΘ".chars() {
                let (lo, hi) = fitted(&f, ch, ppem).y_range();
                assert!((hi * k - cap_row).abs() < 1e-3 && (lo * k).abs() < 1e-3, "{ch} at {ppem}: {} {}", lo * k, hi * k);
            }
        }
    }

    /// A box of strokes like 口: an outer square with a square hole, `bar`
    /// units thick, from (100, bottom) to (900, top).
    fn ideograph(bottom: f32, top: f32, bar: f32) -> Outline {
        let mut o = Outline::default();
        let mut square = |x0: f32, y0: f32, x1: f32, y1: f32, clockwise: bool| {
            let corners = if clockwise { [(x0, y0), (x0, y1), (x1, y1), (x1, y0)] } else { [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] };
            o.move_to(corners[0].0, corners[0].1);
            for (x, y) in &corners[1..] {
                o.line_to(*x, *y);
            }
            o.close();
        };
        square(100.0, bottom, 900.0, top, true);
        square(100.0 + bar, bottom + bar, 900.0 - bar, top - bar, false);
        o
    }

    #[test]
    fn ideographs_share_the_bottom_and_the_top_of_their_box() {
        // a CJK font: ideographs from -70 to 790 (some a little off), no letters
        let boxes = |ch: char| match ch {
            '口' | '日' | '目' => Some(ideograph(-70.0, 790.0, 80.0)),
            '田' | '工' => Some(ideograph(-72.0, 788.0, 80.0)),
            '土' => Some(ideograph(-66.0, 700.0, 80.0)),
            _ => None,
        };
        let z = zones_from(1000.0, boxes);
        assert_eq!((z.ideographic.unwrap().flat, z.ideographic_top.unwrap().flat), (-70.0, 790.0));
        assert_eq!((z.baseline, z.x_height, z.cap_height), (None, None, None), "no letters: only the box");
        assert_eq!(z.stem, 80.0);
        // every ideograph ends on the rows of the box, and its bars are whole pixels
        for ppem in [12.0, 13.0, 15.0, 16.0, 18.5] {
            let k = ppem / 1000.0;
            let (bottom_row, top_row) = ((-70.0f32 * k).round(), (790.0f32 * k).round());
            for (bottom, top) in [(-70.0, 790.0), (-72.0, 788.0), (-66.0, 792.0)] {
                let o = ideograph(bottom, top, 80.0);
                let anchors = fit(&edges(&o, 1000.0), &z, 1000.0, k);
                let (lo, hi) = (warp(&anchors, bottom * k), warp(&anchors, top * k));
                assert!((lo - bottom_row).abs() < 1e-3 && (hi - top_row).abs() < 1e-3, "{bottom}..{top} at {ppem}: {lo} {hi}");
                let bar = warp(&anchors, (bottom + 80.0) * k) - lo;
                assert!(whole(bar) && bar >= 1.0, "the bottom bar at {ppem}: {bar}");
            }
        }
        let k = 13.0 / 1000.0;
        let rows = |z: &Zones, bottom: f32| warp(&fit(&edges(&ideograph(bottom, 790.0, 80.0), 1000.0), z, 1000.0, k), bottom * k);
        assert_eq!(rows(&z, -40.0), rows(&Zones { stem: 80.0, ..Zones::default() }, -40.0), "an edge far from the zone is fitted as before");
    }

    #[test]
    fn heights_land_on_whole_pixels() {
        for name in ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf", "NotoSansMono-Regular.ttf"] {
            let f = font(name);
            for ppem in [9.0, 11.0, 12.0, 13.0, 14.0, 16.5, 19.25, 22.75] {
                let k = ppem / 1000.0;
                let ky = vertical_scale(f.zones(), k);
                let x_row = (f.zones().x_height.unwrap().flat * ky).round();
                let cap_row = (f.zones().cap_height.unwrap().flat * ky).round();
                for ch in "xzvonesu".chars() {
                    let (lo, hi) = fitted(&f, ch, ppem).y_range();
                    assert!((hi * k - x_row).abs() < 1e-3, "{name} {ch} at {ppem}: top {}", hi * k);
                    assert!((lo * k).abs() < 1e-3, "{name} {ch} at {ppem}: bottom {}", lo * k);
                }
                for ch in "HEOTB".chars() {
                    let (lo, hi) = fitted(&f, ch, ppem).y_range();
                    assert!((hi * k - cap_row).abs() < 1e-3, "{name} {ch} at {ppem}: top {}", hi * k);
                    assert!((lo * k).abs() < 1e-3, "{name} {ch} at {ppem}: bottom {}", lo * k);
                }
                let (lo, hi) = fitted(&f, 'p', ppem).y_range();
                assert!(whole(lo * k) && (hi * k - x_row).abs() < 1e-3, "{name} p at {ppem}: {} {}", lo * k, hi * k);
            }
        }
    }

    #[test]
    fn stems_are_whole_pixels_and_at_least_one() {
        for name in ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf", "NotoSansMono-Regular.ttf"] {
            let f = font(name);
            for ppem in [9.0, 11.0, 12.0, 13.0, 16.0, 21.0] {
                let k = ppem / 1000.0;
                // few stems per letter, so every one has room for whole rows
                for ch in "TLozHtf-=_+".chars() {
                    let e = edges(&fitted(&f, ch, ppem), 1000.0);
                    let stems: Vec<f32> = e.iter().filter_map(|b| (!b.top).then_some((e[b.partner?].y - b.y) * k)).collect();
                    assert!(!stems.is_empty(), "{name} {ch}: no stem found");
                    for w in stems {
                        assert!(w >= 1.0 - 1e-3 && whole(w), "{name} {ch} at {ppem}: stem of {w} px");
                    }
                    for edge in e.iter().filter(|e| e.partner.is_some()) {
                        assert!(whole(edge.y * k), "{name} {ch} at {ppem}: stem edge at {}", edge.y * k);
                    }
                }
            }
        }
    }

    #[test]
    fn stems_and_gaps_do_not_close() {
        // several bars in a small height: they must stay apart and in order
        for name in ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf"] {
            let f = font(name);
            for ppem in [7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 15.0] {
                let k = ppem / 1000.0;
                for ch in "Ee8Bags3$&@#".chars() {
                    let e = edges(&Outline::of(&f, f.glyph_id(ch).unwrap()).unwrap(), 1000.0);
                    let anchors = fit(&e, f.zones(), 1000.0, k);
                    for (a, b) in e.iter().zip(&e[1..]) {
                        let (before, after) = ((b.y - a.y) * k, warp(&anchors, b.y * k) - warp(&anchors, a.y * k));
                        assert!(after > -1e-3, "{name} {ch} at {ppem}: edges changed order ({before} px became {after} px)");
                        if a.top != b.top && before >= KEEP_APART {
                            assert!(after >= 0.4, "{name} {ch} at {ppem}: {before} px became {after} px");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn x_does_not_change_and_advances_stay() {
        let f = font("NotoSans-Regular.ttf");
        for ch in "aegHx&@".chars() {
            let g = f.glyph_id(ch).unwrap();
            let plain = Outline::of(&f, g).unwrap();
            let hinted = fitted(&f, ch, 12.0);
            assert_eq!(plain.verbs, hinted.verbs);
            assert!(plain.points.iter().zip(&hinted.points).all(|(a, b)| a[0] == b[0]), "{ch}: x moved");
            assert!(plain.points.iter().zip(&hinted.points).any(|(a, b)| a[1] != b[1]), "{ch}: nothing was hinted");
            // hinting moves a point by less than a pixel
            let worst = plain.points.iter().zip(&hinted.points).map(|(a, b)| (a[1] - b[1]).abs()).fold(0.0, f32::max);
            assert!(worst * 12.0 / 1000.0 < 1.0, "{ch}: moved {worst} units");
        }
    }

    #[test]
    fn no_fit_is_the_plain_outline() {
        let f = font("NotoSans-Regular.ttf");
        let g = f.glyph_id('g').unwrap();
        let mut o = Outline::default();
        assert!(f.outline_fitted(g, &Fit { ppem: 12.0, hint: false, embolden: 0.0 }, &mut o));
        assert_eq!(o.points, Outline::of(&f, g).unwrap().points);
        // a space has no outline, hinted or not
        let mut o = Outline::default();
        assert!(!f.outline_fitted(f.glyph_id(' ').unwrap(), &Fit { ppem: 12.0, hint: true, embolden: 0.0 }, &mut o));
    }

    #[test]
    fn embolden_widens_sideways_only() {
        let f = font("NotoSans-Regular.ttf");
        for ch in "lHo".chars() {
            let g = f.glyph_id(ch).unwrap();
            let plain = Outline::of(&f, g).unwrap();
            let mut bold = Outline::default();
            f.outline_fitted(g, &Fit { ppem: 10.0, hint: false, embolden: 0.5 }, &mut bold);
            let width = |o: &Outline| {
                let xs = o.points.iter().map(|p| p[0]);
                xs.clone().fold(f32::NEG_INFINITY, f32::max) - xs.fold(f32::INFINITY, f32::min)
            };
            // 0.5 px at 10 px per em is 50 font units: 25 on each side
            assert!((width(&bold) - width(&plain) - 50.0).abs() < 1.0, "{ch}: {} -> {}", width(&plain), width(&bold));
            assert!(plain.points.iter().zip(&bold.points).all(|(a, b)| a[1] == b[1]), "{ch}: y moved");
        }
    }
}
