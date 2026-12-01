//! Walks the element tree and produces the picture.
//!
//! Each element makes its own nodes first (a shape, or its children), then
//! the element's effects wrap them: a filter, a mask, a clip path, group
//! opacity and a blend mode ([`Builder::effects`]). An effect that a single
//! shape can carry itself (opacity on a shape with one paint) needs no
//! group.

use crate::num::{Scanner, length, parse_number};
use crate::paint::{Env, bbox, href, pattern_of, resolve};
use crate::style::{Style, get, parse_opacity, props, url_id};
use crate::transform::{self as tf, IDENTITY, M, mul};
use crate::xml::Element;
use crate::{BlendMode, Error, FillRule, Group, Image, Item, Mask, Node, Paint, PathCmd, Stroke, Svg, Text, TextSpan};
use std::collections::HashMap;

const KAPPA: f64 = 0.552_284_749_830_793_4;
const MAX_DEPTH: usize = 300;
const MAX_NODES: usize = 200_000;
const MAX_ITEMS: usize = 100_000;
/// Most path commands in all items together. `<use>`, patterns, markers
/// and shadows draw a shape again and again: without this, 1 KB of nested
/// `<use>` around one long path made gigabytes of path data.
const MAX_COMMANDS: usize = 2_000_000;
/// Most tiles of one pattern.
const MAX_TILES: usize = 2_000;
/// How deep SVG pictures can be inside `<image>` elements.
const MAX_IMAGE_NESTING: usize = 2;
/// Most bytes of SVG text inside `<image>` elements that one picture
/// parses, in all and at every depth. `<use>` shows an `<image>` again and
/// each copy is parsed again, so without this a short text asks for hours
/// of parsing.
const MAX_NESTED_BYTES: usize = 8 << 20;

pub(crate) struct ViewBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub(crate) fn parse_viewbox(s: Option<&str>) -> Option<ViewBox> {
    let mut sc = Scanner::new(s?);
    let mut v = [0.0; 4];
    for (i, slot) in v.iter_mut().enumerate() {
        if i > 0 {
            sc.skip_sep();
        } else {
            sc.skip_ws();
        }
        *slot = sc.number()?;
    }
    sc.skip_ws();
    (v[2] > 0.0 && v[3] > 0.0).then(|| ViewBox { x: v[0], y: v[1], w: v[2], h: v[3] })
}

/// `preserveAspectRatio`: the alignment (fractions, `None` for `none`)
/// and `slice`.
pub(crate) fn parse_par(par: Option<&str>) -> (Option<(f64, f64)>, bool) {
    let mut align = Some((0.5, 0.5));
    let mut slice = false;
    if let Some(p) = par {
        let mut it = p.split_ascii_whitespace().filter(|t| *t != "defer");
        match it.next() {
            Some("none") => align = None,
            Some(a) if is_align(a) => {
                let frac = |c: &str| match c {
                    "Min" => 0.0,
                    "Max" => 1.0,
                    _ => 0.5,
                };
                align = Some((frac(&a[1..4]), frac(&a[5..8])));
            }
            _ => {}
        }
        slice = it.next() == Some("slice");
    }
    (align, slice)
}

/// The matrix that maps a viewBox into a `w` by `h` viewport.
pub(crate) fn viewbox_matrix(vb: &ViewBox, par: Option<&str>, w: f64, h: f64) -> M {
    let (align, slice) = parse_par(par);
    let (sx, sy) = (w / vb.w, h / vb.h);
    let Some((fx, fy)) = align else {
        return mul(tf::scale(sx, sy), tf::translate(-vb.x, -vb.y));
    };
    let s = if slice { sx.max(sy) } else { sx.min(sy) };
    let tx = (w - vb.w * s) * fx;
    let ty = (h - vb.h * s) * fy;
    mul(tf::translate(tx, ty), mul(tf::scale(s, s), tf::translate(-vb.x, -vb.y)))
}

fn is_align(a: &str) -> bool {
    let ok = |s: &str| matches!(s, "Min" | "Mid" | "Max");
    a.len() == 8 && a.is_ascii() && a.starts_with('x') && ok(&a[1..4]) && &a[4..5] == "Y" && ok(&a[5..8])
}

fn abs_len(s: Option<&str>) -> Option<f64> {
    let s = s?.trim();
    if s.ends_with('%') {
        return None;
    }
    length(s, 0.0).filter(|v| *v > 0.0)
}

fn collect_ids<'a>(el: &'a Element, ids: &mut HashMap<String, &'a Element>) {
    if let Some(id) = el.attr("id") {
        ids.entry(id.trim().to_string()).or_insert(el);
    }
    for c in &el.children {
        collect_ids(c, ids);
    }
}

/// The scale of a matrix: the square root of the area it gives a unit square.
pub(crate) fn scale_of(m: &M) -> f64 {
    (m[0] * m[3] - m[1] * m[2]).abs().sqrt()
}

/// `[x, y, w, h]` when the path is an axis-aligned rectangle (four lines,
/// closed): the shape of a plain clip.
pub(crate) fn axis_rect(path: &[PathCmd]) -> Option<[f32; 4]> {
    let pts: Vec<(f32, f32)> = match path {
        [PathCmd::MoveTo(ax, ay), PathCmd::LineTo(bx, by), PathCmd::LineTo(cx, cy), PathCmd::LineTo(dx, dy), PathCmd::Close] => {
            vec![(*ax, *ay), (*bx, *by), (*cx, *cy), (*dx, *dy)]
        }
        [PathCmd::MoveTo(ax, ay), PathCmd::LineTo(bx, by), PathCmd::LineTo(cx, cy), PathCmd::LineTo(dx, dy), PathCmd::LineTo(ex, ey), PathCmd::Close]
            if (ex, ey) == (ax, ay) =>
        {
            vec![(*ax, *ay), (*bx, *by), (*cx, *cy), (*dx, *dy)]
        }
        _ => return None,
    };
    let axis = |a: (f32, f32), b: (f32, f32)| a.0 == b.0 || a.1 == b.1;
    let ring = (0..4).all(|i| axis(pts[i], pts[(i + 1) % 4]));
    // the sides go round: neighbours share one coordinate, opposite corners none
    if !ring || pts[0].0 == pts[2].0 || pts[0].1 == pts[2].1 {
        return None;
    }
    let (x0, x1) = (pts[0].0.min(pts[2].0), pts[0].0.max(pts[2].0));
    let (y0, y1) = (pts[0].1.min(pts[2].1), pts[0].1.max(pts[2].1));
    Some([x0, y0, x1 - x0, y1 - y0])
}

/// The box of each element drawn, by its address (`Builder::record_box`).
pub(crate) type Boxes = HashMap<*const Element, [f64; 4]>;

pub(crate) struct Builder<'a> {
    pub ids: HashMap<String, &'a Element>,
    /// The viewport size, for percentages.
    pub vw: f64,
    pub vh: f64,
    nodes: usize,
    /// Shapes made.
    items: usize,
    /// Path commands in all shapes.
    commands: usize,
    /// Elements in use now (the target of a `use`, a mask, a clip path, a
    /// pattern, a marker): a reference back to one of them is a loop.
    active: Vec<*const Element>,
    /// How deep this picture is inside `<image>` elements of other SVGs.
    image_nesting: usize,
    /// Bytes of nested SVG text that may still be parsed (`MAX_NESTED_BYTES`).
    nested_bytes: usize,
    /// The file of each `<image>` element with pixels, decoded from its
    /// data URL once: the copies that `<use>` makes share the bytes.
    image_files: HashMap<*const Element, std::sync::Arc<[u8]>>,
    /// The box of each element drawn, by its address, in viewport
    /// coordinates (`crate::element_boxes`). `None`: not asked for, so a
    /// plain build pays nothing.
    boxes: Option<Boxes>,
    /// The box of a `text` (see `crate::TextMeasure`) for the boxes; None:
    /// a rough guess.
    measure: Option<&'a crate::TextMeasure<'a>>,
}

pub(crate) fn build(root: &Element, src: &str, host: &crate::Host) -> Result<Svg, Error> {
    let mut nested_bytes = MAX_NESTED_BYTES;
    build_nested(root, src, 0, &mut nested_bytes, host, None, None).map(|(svg, _)| svg)
}

/// See `crate::element_boxes`: the picture, and the box of each element
/// drawn by its address.
pub(crate) fn build_boxes<'a>(root: &'a Element, src: &str, host: &crate::Host, measure: Option<&'a crate::TextMeasure<'a>>) -> Result<(Svg, Boxes), Error> {
    let mut nested_bytes = MAX_NESTED_BYTES;
    build_nested(root, src, 0, &mut nested_bytes, host, Some(HashMap::new()), measure).map(|(svg, b)| (svg, b.unwrap_or_default()))
}

/// `nested_bytes`: what is left of `MAX_NESTED_BYTES` for the whole
/// picture; the pictures inside take from the same count.
fn build_nested<'a>(root: &'a Element, src: &str, image_nesting: usize, nested_bytes: &mut usize, host: &crate::Host, boxes: Option<Boxes>, measure: Option<&'a crate::TextMeasure<'a>>) -> Result<(Svg, Option<Boxes>), Error> {
    if root.name != "svg" {
        return Err(crate::error_at(src, root.pos, format!("root element is <{}>, expected <svg>", root.name)));
    }
    let vb = parse_viewbox(root.attr("viewBox"));
    let (w, h) = (abs_len(root.attr("width")), abs_len(root.attr("height")));
    let (width, height) = match (w, h, &vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(v)) => (w, w * v.h / v.w),
        (None, Some(h), Some(v)) => (h * v.w / v.h, h),
        (None, None, Some(v)) => (v.w, v.h),
        // (no size and no viewBox: 300 x 150, as browsers do)
        (Some(w), None, None) => (w, 150.0),
        (None, Some(h), None) => (300.0, h),
        (None, None, None) => (300.0, 150.0),
    };
    let mut ids = HashMap::new();
    collect_ids(root, &mut ids);
    let (vw, vh) = vb.as_ref().map_or((width, height), |v| (v.w, v.h));
    let mut b = Builder { ids, vw, vh, nodes: 0, items: 0, commands: 0, active: Vec::new(), image_nesting, nested_bytes: *nested_bytes, image_files: HashMap::new(), boxes, measure };
    let mut ctm = match &vb {
        Some(v) => viewbox_matrix(v, root.attr("preserveAspectRatio"), width, height),
        None => IDENTITY,
    };
    let mut p = props(root);
    if let Some(Ok(t)) = get(&p, "transform").map(tf::parse) {
        ctm = mul(ctm, t);
    }
    // CSS from the page: the inherited values are where the root starts
    // from; the values set on the root win over its attributes
    let mut st = Style::initial();
    st.apply_all(&host.inherited, b.diag());
    p.extend(host.own.iter().cloned());
    st.apply_all(&p, b.diag());
    let mut nodes = Vec::new();
    if get(&p, "display").map(str::trim) != Some("none") {
        let mut inner = Vec::new();
        b.children(root, &st, ctm, 0, &mut inner);
        // Unlike a browser, the outer viewport does not cut: a stroke on
        // the edge of an icon stays whole. The node that shows the picture
        // cuts with its own `overflow`.
        b.effects(&p, ctm, inner, &mut nodes, 0);
    }
    *nested_bytes = b.nested_bytes;
    Ok((Svg { width: width as f32, height: height as f32, nodes }, b.boxes))
}

/// See `crate::clip_path`.
pub(crate) fn clip_shapes(root: &Element, id: &str, bbox: [f64; 4]) -> Option<Vec<(Vec<PathCmd>, bool)>> {
    let mut ids = HashMap::new();
    collect_ids(root, &mut ids);
    let mut b = Builder { ids, vw: bbox[2].max(1.0), vh: bbox[3].max(1.0), nodes: 0, items: 0, commands: 0, active: Vec::new(), image_nesting: 0, nested_bytes: MAX_NESTED_BYTES, image_files: HashMap::new(), boxes: None, measure: None };
    let mask = b.clip(id, IDENTITY, Some(bbox), 0)?;
    fn walk(nodes: &[Node], out: &mut Vec<(Vec<PathCmd>, bool)>) {
        for n in nodes {
            match n {
                Node::Shape(it) => {
                    let [a, b, c, d, e, f] = it.transform;
                    let m = |x: f32, y: f32| (a * x + c * y + e, b * x + d * y + f);
                    let path = it
                        .path
                        .iter()
                        .map(|p| match *p {
                            PathCmd::MoveTo(x, y) => {
                                let (x, y) = m(x, y);
                                PathCmd::MoveTo(x, y)
                            }
                            PathCmd::LineTo(x, y) => {
                                let (x, y) = m(x, y);
                                PathCmd::LineTo(x, y)
                            }
                            PathCmd::QuadTo(x1, y1, x, y) => {
                                let ((x1, y1), (x, y)) = (m(x1, y1), m(x, y));
                                PathCmd::QuadTo(x1, y1, x, y)
                            }
                            PathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                                let ((x1, y1), (x2, y2), (x, y)) = (m(x1, y1), m(x2, y2), m(x, y));
                                PathCmd::CubicTo(x1, y1, x2, y2, x, y)
                            }
                            PathCmd::Close => PathCmd::Close,
                        })
                        .collect();
                    out.push((path, it.fill_rule == FillRule::EvenOdd));
                }
                // (a clip path on a part of the clip path is left out: its parts count whole)
                Node::Group(g) => walk(&g.children, out),
                Node::Image(_) | Node::Text(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&mask.nodes, &mut out);
    Some(out)
}

fn overflow_visible(p: &[(String, String)]) -> bool {
    matches!(get(p, "overflow").map(str::trim), Some("visible" | "auto"))
}

/// Move nodes by `(dx, dy)` in viewport coordinates.
pub(crate) fn translate_nodes(nodes: &mut [Node], dx: f32, dy: f32) {
    for n in nodes {
        match n {
            Node::Shape(it) => {
                it.transform[4] += dx;
                it.transform[5] += dy;
            }
            Node::Group(g) => {
                g.bounds[0] += dx;
                g.bounds[1] += dy;
                if let Some(m) = &mut g.mask {
                    translate_nodes(&mut m.nodes, dx, dy);
                }
                translate_nodes(&mut g.children, dx, dy);
            }
            Node::Image(i) => {
                i.transform[4] += dx;
                i.transform[5] += dy;
            }
            Node::Text(t) => {
                t.transform[4] += dx;
                t.transform[5] += dy;
            }
        }
    }
}

/// Shapes and path commands in nodes (masks included).
fn cost(nodes: &[Node]) -> (usize, usize) {
    let mut c = (0, 0);
    for n in nodes {
        match n {
            Node::Shape(it) => {
                c.0 += 1;
                c.1 += it.path.len();
            }
            Node::Group(g) => {
                let a = cost(&g.children);
                let b = g.mask.as_ref().map_or((0, 0), |m| cost(&m.nodes));
                c.0 += a.0 + b.0;
                c.1 += a.1 + b.1;
            }
            Node::Image(_) | Node::Text(_) => c.0 += 1,
        }
    }
    c
}

/// Grow `acc` by the box `b`.
fn union(acc: &mut Option<[f64; 4]>, b: [f64; 4]) {
    *acc = Some(match *acc {
        None => b,
        Some(a) => {
            let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
            let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
            [x0, y0, x1 - x0, y1 - y0]
        }
    });
}

/// The box `[x, y, w, h]` mapped by `m` (the box around the four corners).
fn map_box(m: &M, b: [f64; 4]) -> [f64; 4] {
    let mut out = None;
    for (x, y) in [(b[0], b[1]), (b[0] + b[2], b[1]), (b[0], b[1] + b[3]), (b[0] + b[2], b[1] + b[3])] {
        let p = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        union(&mut out, [p.0, p.1, 0.0, 0.0]);
    }
    out.unwrap_or(b)
}

fn m64(t: &[f32; 6]) -> M {
    t.map(|v| v as f64)
}

/// A rough box of a text: the font size high, 0.6 of it wide per letter.
fn text_box(t: &Text) -> Option<[f64; 4]> {
    let mut acc = None;
    let (mut x, mut y) = (0.0f64, 0.0f64);
    for s in &t.spans {
        x = s.x.map_or(x, |v| v as f64) + s.dx as f64;
        y = s.y.map_or(y, |v| v as f64) + s.dy as f64;
        let size = s.font_size as f64;
        let w = s.text.chars().count() as f64 * size * 0.6;
        let pad = s.stroke.as_ref().map_or(0.0, |st| st.width as f64);
        // the anchor can put the run on either side of x
        union(&mut acc, [x - w - pad, y - size * 1.1 - pad, 2.0 * w + 2.0 * pad, size * 1.5 + 2.0 * pad]);
        x += w;
    }
    acc
}

/// What the nodes can touch, in viewport coordinates (strokes included).
pub(crate) fn nodes_bounds(nodes: &[Node]) -> Option<[f64; 4]> {
    let mut acc = None;
    for n in nodes {
        match n {
            Node::Shape(it) => {
                let Some(b) = bbox(&it.path) else { continue };
                let t = m64(&it.transform);
                let mut r = map_box(&t, b);
                if let Some(s) = &it.stroke {
                    let join = if s.join == crate::LineJoin::Miter { (s.miter_limit as f64).clamp(1.5, 4.0) } else { 1.5 };
                    let pad = s.width as f64 * 0.5 * join * scale_of(&t).max(t[0].abs().max(t[3].abs()));
                    r = [r[0] - pad, r[1] - pad, r[2] + 2.0 * pad, r[3] + 2.0 * pad];
                }
                union(&mut acc, r);
            }
            Node::Group(g) => union(&mut acc, g.bounds.map(|v| v as f64)),
            Node::Image(i) => {
                let r = i.rect.map(|v| v as f64);
                // an image without a size shows at its own size: unknown here
                let r = if r[2] > 0.0 && r[3] > 0.0 { r } else { [r[0], r[1], 1e4, 1e4] };
                union(&mut acc, map_box(&m64(&i.transform), r));
            }
            Node::Text(t) => {
                if let Some(b) = text_box(t) {
                    union(&mut acc, map_box(&m64(&t.transform), b));
                }
            }
        }
    }
    acc
}

/// The box of drawn nodes in viewport coordinates: their geometry, no
/// stroke (as `getBoundingClientRect`). For `Builder::record_box`.
fn drawn_box(nodes: &[Node], measure: Option<&crate::TextMeasure>) -> Option<[f64; 4]> {
    let mut acc = None;
    for n in nodes {
        match n {
            Node::Shape(it) => {
                let t = m64(&it.transform);
                let pts: Vec<PathCmd> = it.path.iter().map(|c| map_cmd(&t, *c)).collect();
                let Some(b) = bbox(&pts) else { continue };
                union(&mut acc, b);
            }
            Node::Group(g) => {
                if let Some(b) = drawn_box(&g.children, measure) {
                    union(&mut acc, b);
                }
            }
            Node::Image(i) => union(&mut acc, map_box(&m64(&i.transform), i.rect.map(|v| v as f64))),
            Node::Text(t) => {
                if let Some(b) = measure.and_then(|f| f(t)).map(|b| b.map(f64::from)).or_else(|| text_box(t)) {
                    union(&mut acc, map_box(&m64(&t.transform), b));
                }
            }
        }
    }
    acc
}

/// The geometry box of nodes in the user space that `inv` maps to (no strokes).
fn nodes_bbox(nodes: &[Node], inv: &M) -> Option<[f64; 4]> {
    let mut acc = None;
    for n in nodes {
        match n {
            Node::Shape(it) => {
                let t = mul(*inv, m64(&it.transform));
                let pts: Vec<PathCmd> = it.path.iter().map(|c| map_cmd(&t, *c)).collect();
                if let Some(b) = bbox(&pts) {
                    union(&mut acc, b);
                }
            }
            Node::Group(g) => {
                if let Some(b) = nodes_bbox(&g.children, inv) {
                    union(&mut acc, b);
                }
            }
            Node::Image(i) => union(&mut acc, map_box(&mul(*inv, m64(&i.transform)), i.rect.map(|v| v as f64))),
            Node::Text(t) => {
                if let Some(b) = text_box(t) {
                    union(&mut acc, map_box(&mul(*inv, m64(&t.transform)), b));
                }
            }
        }
    }
    acc
}

fn map_cmd(m: &M, c: PathCmd) -> PathCmd {
    let p = |x: f32, y: f32| {
        let (x, y) = (x as f64, y as f64);
        ((m[0] * x + m[2] * y + m[4]) as f32, (m[1] * x + m[3] * y + m[5]) as f32)
    };
    match c {
        PathCmd::MoveTo(x, y) => {
            let (x, y) = p(x, y);
            PathCmd::MoveTo(x, y)
        }
        PathCmd::LineTo(x, y) => {
            let (x, y) = p(x, y);
            PathCmd::LineTo(x, y)
        }
        PathCmd::QuadTo(a, b, x, y) => {
            let (a, b) = p(a, b);
            let (x, y) = p(x, y);
            PathCmd::QuadTo(a, b, x, y)
        }
        PathCmd::CubicTo(a, b, c, d, x, y) => {
            let (a, b) = p(a, b);
            let (c, d) = p(c, d);
            let (x, y) = p(x, y);
            PathCmd::CubicTo(a, b, c, d, x, y)
        }
        PathCmd::Close => PathCmd::Close,
    }
}

/// A group around `children` with its bounds worked out.
pub(crate) fn group(children: Vec<Node>, mask: Option<Mask>, filter: Vec<crate::FilterOp>, opacity: f32, blend: BlendMode) -> Node {
    let b = nodes_bounds(&children).unwrap_or([0.0; 4]);
    let bounds = b.map(|v| v.clamp(-1e30, 1e30) as f32);
    Node::Group(Box::new(Group { opacity, blend, mask, filter, bounds, children }))
}

/// A white shape for a mask or a clip.
fn white(path: Vec<PathCmd>, m: M, rule: FillRule) -> Node {
    Node::Shape(Item {
        path,
        transform: tf::to_f32(m),
        fill: Some(Paint::Color(0xffff_ffff)),
        fill_rule: rule,
        fill_opacity: 1.0,
        stroke: None,
        opacity: 1.0,
        stroke_first: false,
    })
}

fn blend_mode(v: &str) -> BlendMode {
    match v.trim() {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        _ => BlendMode::Normal,
    }
}

/// Decode base64 (whitespace is skipped). `None` for a bad letter.
fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Undo `%xx` escapes.
fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// The media type and bytes of a `data:` URL.
pub(crate) fn data_url(href: &str) -> Option<(String, Vec<u8>)> {
    let rest = href.trim().strip_prefix("data:")?;
    let (head, payload) = rest.split_once(',')?;
    let mime = head.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let bytes = if head.split(';').any(|p| p.trim().eq_ignore_ascii_case("base64")) { base64(payload)? } else { percent_decode(payload) };
    Some((mime, bytes))
}

/// The numbers of a list attribute (`x="1 2 3"`), lengths with percentages.
fn length_list(s: Option<&str>, base: f64) -> Vec<f64> {
    let Some(s) = s else { return Vec::new() };
    s.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|t| !t.is_empty()).map_while(|t| length(t, base)).collect()
}

impl<'a> Builder<'a> {
    #[cfg(test)]
    pub(crate) fn for_tests(ids: HashMap<String, &'a Element>) -> Builder<'a> {
        Builder { ids, vw: 100.0, vh: 100.0, nodes: 0, items: 0, commands: 0, active: Vec::new(), image_nesting: 0, nested_bytes: MAX_NESTED_BYTES, image_files: HashMap::new(), boxes: None, measure: None }
    }

    pub(crate) fn diag(&self) -> f64 {
        ((self.vw * self.vw + self.vh * self.vh) / 2.0).sqrt()
    }

    fn lx(&self, el: &Element, name: &str) -> Option<f64> {
        length(el.attr(name)?, self.vw)
    }
    fn ly(&self, el: &Element, name: &str) -> Option<f64> {
        length(el.attr(name)?, self.vh)
    }

    fn full(&self) -> bool {
        self.nodes > MAX_NODES || self.items >= MAX_ITEMS || self.commands >= MAX_COMMANDS
    }

    /// Room for `nodes` again (a copy for a pattern tile, a marker, a shadow)?
    /// Takes the room when there is.
    fn reserve(&mut self, nodes: &[Node]) -> bool {
        let (items, commands) = cost(nodes);
        if self.items + items > MAX_ITEMS || self.commands + commands > MAX_COMMANDS {
            return false;
        }
        self.items += items;
        self.commands += commands;
        true
    }

    pub(crate) fn enter(&mut self, el: &Element) -> bool {
        let p = el as *const Element;
        if self.active.contains(&p) {
            return false;
        }
        self.active.push(p);
        true
    }

    pub(crate) fn leave(&mut self) {
        self.active.pop();
    }

    pub(crate) fn children(&mut self, el: &'a Element, st: &Style, m: M, depth: usize, out: &mut Vec<Node>) {
        for c in &el.children {
            if c.name != "symbol" {
                self.walk(c, st, m, depth + 1, out);
            }
        }
    }

    pub(crate) fn walk(&mut self, el: &'a Element, parent: &Style, ctm: M, depth: usize, out: &mut Vec<Node>) {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.full() {
            return;
        }
        if !matches!(
            el.name.as_str(),
            "svg" | "g" | "a" | "switch" | "use" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text" | "image"
        ) {
            return;
        }
        let p = props(el);
        if get(&p, "display").map(str::trim) == Some("none") {
            // (for `crate::element_boxes`: hidden, a box of NaN)
            if let Some(boxes) = self.boxes.as_mut() {
                boxes.entry(el as *const Element).or_insert([f64::NAN; 4]);
            }
            return;
        }
        let mut st = parent.clone();
        st.apply_all(&p, self.diag());
        let mut m = ctm;
        let own = get(&p, "transform").map(tf::parse).and_then(Result::ok);
        if let Some(t) = own {
            m = mul(m, t);
        }
        let mut inner = Vec::new();
        match el.name.as_str() {
            "g" | "a" => self.children(el, &st, m, depth, &mut inner),
            "switch" => {
                if let Some(c) = el.children.iter().find(|c| switch_passes(c)) {
                    self.walk(c, &st, m, depth + 1, &mut inner);
                }
            }
            "svg" => self.nested_svg(el, &p, &st, m, depth, &mut inner),
            "use" => self.use_element(el, &st, m, depth, &mut inner),
            "text" => self.text(el, &st, m, &mut inner),
            "image" => self.image(el, &p, &st, m, &mut inner),
            _ => self.shape(el, &p, &st, m, depth, &mut inner),
        }
        // (the origin is `0 0` of the reference box by default: for a
        // `transform-box` other than the view box, its corner)
        let origin = get(&p, "transform-origin").or_else(|| get(&p, "transform-box").filter(|b| b.trim() != "view-box").map(|_| "0 0"));
        if let Some(t) = own
            && let Some(origin) = origin
        {
            m = self.around_origin(&p, origin, ctm, t, m, &mut inner);
        }
        if self.boxes.is_some() {
            self.record_box(el, m, &inner);
        }
        self.effects(&p, m, inner, out, depth);
    }

    /// Keep the box of `el` for `crate::element_boxes`: the box of its
    /// geometry (its fill, no stroke), mapped to the viewport (the box
    /// Chromium gives an SVG element in `getBoundingClientRect`). A shape has it
    /// even with no paint; another element has the boxes of its children
    /// and of what it drew. The first time an element is drawn counts (a
    /// `use` draws it again).
    fn record_box(&mut self, el: &Element, m: M, inner: &[Node]) {
        let key = el as *const Element;
        let Some(boxes) = self.boxes.as_ref() else { return };
        let found = match el.name.as_str() {
            "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => self.geometry(el).and_then(|(path, _)| {
                let pts: Vec<PathCmd> = path.iter().map(|c| map_cmd(&m, *c)).collect();
                bbox(&pts)
            }),
            _ => {
                let mut acc = drawn_box(inner, self.measure);
                for c in &el.children {
                    if let Some(b) = boxes.get(&(c as *const Element)).filter(|b| !b[0].is_nan()) {
                        union(&mut acc, *b);
                    }
                }
                acc
            }
        };
        if let (Some(b), Some(boxes)) = (found, self.boxes.as_mut()) {
            boxes.entry(key).or_insert(b);
        }
    }

    /// `transform-origin` with `transform-box`: the element's transform
    /// `t` turns around that point. The nodes were made with `t` around
    /// 0,0 (`m` is `ctm * t`; a fill box needs the nodes): they are moved.
    /// The matrix of the element after the move.
    fn around_origin(&self, p: &[(String, String)], origin: &str, ctm: M, t: M, m: M, nodes: &mut [Node]) -> M {
        let Some(inv) = tf::invert(m) else { return m };
        // (an element of SVG has no CSS box: content-box is the fill box,
        // and border-box the stroke box, as on the web)
        let reference = match get(p, "transform-box").map(str::trim) {
            Some("fill-box" | "stroke-box" | "content-box" | "border-box") => nodes_bbox(nodes, &inv),
            _ => Some([0.0, 0.0, self.vw, self.vh]),
        };
        let Some((ox, oy)) = reference.and_then(|r| origin_point(origin, r)) else { return m };
        if (ox, oy) == (0.0, 0.0) {
            return m;
        }
        let turned = mul(ctm, mul(tf::translate(ox, oy), mul(t, tf::translate(-ox, -oy))));
        transform_nodes(nodes, &mul(turned, inv));
        turned
    }

    /// Wrap the nodes of an element in its effects and add them to `out`.
    /// `m` is the element's matrix (its user space to the viewport).
    pub(crate) fn effects(&mut self, p: &[(String, String)], m: M, inner: Vec<Node>, out: &mut Vec<Node>, depth: usize) {
        if inner.is_empty() {
            return;
        }
        let opacity = get(p, "opacity").and_then(parse_opacity).unwrap_or(1.0) as f32;
        let blend = get(p, "mix-blend-mode").map_or(BlendMode::Normal, blend_mode);
        let mut nodes = inner;
        let inv = tf::invert(m);
        let bb = inv.and_then(|inv| nodes_bbox(&nodes, &inv));
        // a filter that is not understood (or names nothing) is left out
        if let Some(f) = get(p, "filter").map(str::trim).filter(|f| *f != "none")
            && let Some(passes) = crate::filter::compile(self, f, m, bb)
        {
            nodes = self.filtered(nodes, passes);
            if nodes.is_empty() {
                return;
            }
        }
        if let Some(id) = get(p, "mask").and_then(url_id)
            && let Some(mask) = self.mask(id, m, bb, depth)
        {
            if mask.nodes.is_empty() {
                return;
            }
            nodes = vec![group(nodes, Some(mask), Vec::new(), 1.0, BlendMode::Normal)];
        }
        // two masks multiply, so the clip simply goes around the mask's group
        if let Some(id) = get(p, "clip-path").and_then(url_id)
            && let Some(clip) = self.clip(id, m, bb, depth)
        {
            if clip.nodes.is_empty() {
                return;
            }
            nodes = vec![group(nodes, Some(clip), Vec::new(), 1.0, BlendMode::Normal)];
        }
        if opacity < 1.0 || blend != BlendMode::Normal {
            if blend == BlendMode::Normal && nodes.len() == 1 && fold_opacity(&mut nodes[0], opacity) {
                // carried by the node itself
            } else {
                nodes = vec![group(nodes, None, Vec::new(), opacity, blend)];
            }
        }
        out.extend(nodes);
    }

    /// Nodes for the passes of a compiled filter.
    fn filtered(&mut self, nodes: Vec<Node>, passes: Vec<crate::filter::Pass>) -> Vec<Node> {
        use crate::filter::Pass;
        let still = |dx: &f32, dy: &f32| *dx == 0.0 && *dy == 0.0;
        match passes.as_slice() {
            [] => Vec::new(),
            [Pass::Source { dx, dy, ops }] if ops.is_empty() && still(dx, dy) => nodes,
            [Pass::Source { dx, dy, ops }] if still(dx, dy) => vec![group(nodes, None, ops.clone(), 1.0, BlendMode::Normal)],
            [Pass::Shadow { dx, dy, blur, color }, Pass::Source { dx: sx, dy: sy, ops }] if ops.is_empty() && still(sx, sy) => {
                let op = crate::FilterOp::DropShadow { dx: *dx, dy: *dy, blur: *blur, color: *color };
                vec![group(nodes, None, vec![op], 1.0, BlendMode::Normal)]
            }
            _ => {
                // each pass draws its own copy of the content
                let mut out = Vec::new();
                for (i, pass) in passes.iter().enumerate() {
                    let mut copy = nodes.clone();
                    if i > 0 && !self.reserve(&copy) {
                        continue;
                    }
                    match pass {
                        Pass::Source { dx, dy, ops } => {
                            translate_nodes(&mut copy, *dx, *dy);
                            if ops.is_empty() {
                                out.extend(copy);
                            } else {
                                out.push(group(copy, None, ops.clone(), 1.0, BlendMode::Normal));
                            }
                        }
                        Pass::Shadow { dx, dy, blur, color } => {
                            translate_nodes(&mut copy, *dx, *dy);
                            let mut ops = vec![crate::FilterOp::Matrix(crate::filter::colorize(*color))];
                            if *blur > 0.0 {
                                ops.push(crate::FilterOp::Blur(*blur));
                            }
                            out.push(group(copy, None, ops, 1.0, BlendMode::Normal));
                        }
                        Pass::Flood { rect, color } => {
                            let path = rect_path(rect[0] as f64, rect[1] as f64, rect[2] as f64, rect[3] as f64, 0.0, 0.0);
                            let mut n = white(path, IDENTITY, FillRule::NonZero);
                            if let Node::Shape(it) = &mut n {
                                it.fill = Some(Paint::Color(*color));
                            }
                            out.push(n);
                        }
                    }
                }
                out
            }
        }
    }

    /// Cut `nodes` to the rectangle `r` in the space of `m` when they reach
    /// outside it (a viewport: nested `svg`, `symbol`, `marker`).
    pub(crate) fn viewport_clip(&mut self, nodes: Vec<Node>, r: [f64; 4], m: M, visible: bool) -> Vec<Node> {
        if visible || nodes.is_empty() || r[2] <= 0.0 || r[3] <= 0.0 {
            return nodes;
        }
        let vp = map_box(&m, r);
        let axis = m[1] == 0.0 && m[2] == 0.0;
        if axis && let Some(b) = nodes_bounds(&nodes) {
            let eps = 1e-3;
            if b[0] >= vp[0] - eps && b[1] >= vp[1] - eps && b[0] + b[2] <= vp[0] + vp[2] + eps && b[1] + b[3] <= vp[1] + vp[3] + eps {
                return nodes;
            }
        }
        let clip = Mask { nodes: vec![white(rect_path(r[0], r[1], r[2], r[3], 0.0, 0.0), m, FillRule::NonZero)], luminance: false };
        vec![group(nodes, Some(clip), Vec::new(), 1.0, BlendMode::Normal)]
    }

    fn nested_svg(&mut self, el: &'a Element, p: &[(String, String)], st: &Style, m: M, depth: usize, out: &mut Vec<Node>) {
        let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
        let w = self.lx(el, "width").unwrap_or(self.vw);
        let h = self.ly(el, "height").unwrap_or(self.vh);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let m2 = mul(m, tf::translate(x, y));
        let (old_w, old_h) = (self.vw, self.vh);
        let m3 = match parse_viewbox(el.attr("viewBox")) {
            Some(vb) => {
                (self.vw, self.vh) = (vb.w, vb.h);
                mul(m2, viewbox_matrix(&vb, el.attr("preserveAspectRatio"), w, h))
            }
            None => {
                (self.vw, self.vh) = (w, h);
                m2
            }
        };
        let mut inner = Vec::new();
        self.children(el, st, m3, depth, &mut inner);
        (self.vw, self.vh) = (old_w, old_h);
        out.extend(self.viewport_clip(inner, [0.0, 0.0, w, h], m2, overflow_visible(p)));
    }

    fn use_element(&mut self, el: &'a Element, st: &Style, m: M, depth: usize, out: &mut Vec<Node>) {
        let Some(target) = href(el).and_then(|h| self.ids.get(h)).copied() else { return };
        if !self.enter(target) {
            return;
        }
        let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
        let m2 = mul(m, tf::translate(x, y));
        if target.name == "symbol" {
            let tp = props(target);
            if get(&tp, "display").map(str::trim) != Some("none") {
                let mut st2 = st.clone();
                st2.apply_all(&tp, self.diag());
                let w = self.lx(el, "width").or_else(|| self.lx(target, "width")).unwrap_or(self.vw);
                let h = self.ly(el, "height").or_else(|| self.ly(target, "height")).unwrap_or(self.vh);
                let vb = parse_viewbox(target.attr("viewBox"));
                let mut inner = Vec::new();
                if w > 0.0 && h > 0.0 {
                    let (old_w, old_h) = (self.vw, self.vh);
                    let m3 = match &vb {
                        Some(vb) => {
                            (self.vw, self.vh) = (vb.w, vb.h);
                            mul(m2, viewbox_matrix(vb, target.attr("preserveAspectRatio"), w, h))
                        }
                        None => m2,
                    };
                    self.children(target, &st2, m3, depth, &mut inner);
                    (self.vw, self.vh) = (old_w, old_h);
                }
                // a symbol without a viewBox has no edge of its own here
                let visible = vb.is_none() || overflow_visible(&tp);
                let cut = self.viewport_clip(inner, [0.0, 0.0, w, h], m2, visible);
                self.effects(&tp, m2, cut, out, depth);
            }
        } else {
            self.walk(target, st, m2, depth + 1, out);
        }
        self.leave();
    }

    /// The outline of a basic shape or path. The flag says whether it can
    /// be filled (a `line` cannot).
    fn geometry(&self, el: &Element) -> Option<(Vec<PathCmd>, bool)> {
        let path = match el.name.as_str() {
            "path" => crate::path::parse(el.attr("d").unwrap_or("")).0,
            "rect" => {
                let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
                let (Some(w), Some(h)) = (self.lx(el, "width"), self.ly(el, "height")) else { return None };
                if w <= 0.0 || h <= 0.0 {
                    return None;
                }
                let rx = self.lx(el, "rx").filter(|v| *v >= 0.0);
                let ry = self.ly(el, "ry").filter(|v| *v >= 0.0);
                let (rx, ry) = match (rx, ry) {
                    (None, None) => (0.0, 0.0),
                    (Some(a), None) => (a, a),
                    (None, Some(b)) => (b, b),
                    (Some(a), Some(b)) => (a, b),
                };
                rect_path(x, y, w, h, rx.min(w / 2.0), ry.min(h / 2.0))
            }
            "circle" => {
                let r = length(el.attr("r").unwrap_or(""), self.diag()).unwrap_or(0.0);
                if r <= 0.0 {
                    return None;
                }
                let (cx, cy) = (self.lx(el, "cx").unwrap_or(0.0), self.ly(el, "cy").unwrap_or(0.0));
                ellipse_path(cx, cy, r, r)
            }
            "ellipse" => {
                let rx = self.lx(el, "rx").filter(|v| *v > 0.0);
                let ry = self.ly(el, "ry").filter(|v| *v > 0.0);
                let (Some(rx), Some(ry)) = (rx.or(ry), ry.or(rx)) else { return None };
                let (cx, cy) = (self.lx(el, "cx").unwrap_or(0.0), self.ly(el, "cy").unwrap_or(0.0));
                ellipse_path(cx, cy, rx, ry)
            }
            "line" => {
                let g = |n: &str, y: bool| (if y { self.ly(el, n) } else { self.lx(el, n) }).unwrap_or(0.0);
                let path = vec![
                    PathCmd::MoveTo(g("x1", false) as f32, g("y1", true) as f32),
                    PathCmd::LineTo(g("x2", false) as f32, g("y2", true) as f32),
                ];
                return Some((path, false));
            }
            "polyline" | "polygon" => {
                let pts = parse_points(el.attr("points").unwrap_or(""));
                if pts.len() < 2 {
                    return None;
                }
                let mut v: Vec<PathCmd> = pts
                    .iter()
                    .enumerate()
                    .map(|(i, &(x, y))| if i == 0 { PathCmd::MoveTo(x as f32, y as f32) } else { PathCmd::LineTo(x as f32, y as f32) })
                    .collect();
                if el.name == "polygon" {
                    v.push(PathCmd::Close);
                }
                v
            }
            _ => return None,
        };
        (!path.is_empty()).then_some((path, true))
    }

    fn stroke_of(&self, st: &Style, env: &Env, bb: Option<[f64; 4]>, width_scale: Option<f64>) -> Option<Stroke> {
        let non_scaling = width_scale.is_some();
        let width_scale = width_scale.unwrap_or(1.0);
        if st.stroke_width <= 0.0 {
            return None;
        }
        resolve(&st.stroke, env, bb).map(|paint| Stroke {
            paint,
            width: (st.stroke_width * width_scale) as f32,
            cap: st.cap,
            join: st.join,
            miter_limit: st.miter as f32,
            dash: if width_scale == 1.0 { st.dash.clone() } else { st.dash.iter().map(|d| (*d as f64 * width_scale) as f32).collect() },
            dash_offset: (st.dash_offset * width_scale) as f32,
            opacity: st.stroke_opacity as f32,
            non_scaling,
        })
    }

    fn shape(&mut self, el: &'a Element, p: &[(String, String)], st: &Style, m: M, depth: usize, out: &mut Vec<Node>) {
        let Some((path, fillable)) = self.geometry(el) else { return };
        if m.iter().any(|v| !v.is_finite()) {
            return;
        }
        let bb = bbox(&path);
        if st.visible {
            // non-scaling-stroke: the width is in viewport units (and the
            // drawing takes out the scale of the picture: see `Stroke::non_scaling`)
            let width_scale = (get(p, "vector-effect").map(str::trim) == Some("non-scaling-stroke")).then(|| {
                let s = scale_of(&m);
                if s > 1e-12 { 1.0 / s } else { 1.0 }
            });
            let env = Env { ids: &self.ids, vw: self.vw, vh: self.vh };
            let fill_pattern = if fillable { pattern_of(&st.fill, &env) } else { None };
            let stroke_pattern = if st.stroke_width > 0.0 { pattern_of(&st.stroke, &env) } else { None };
            let fill = if fillable && fill_pattern.is_none() { resolve(&st.fill, &env, bb) } else { None };
            let stroke = if stroke_pattern.is_none() { self.stroke_of(st, &env, bb, width_scale) } else { None };
            let mut paints: Vec<Node> = Vec::new();
            if let Some(pat) = fill_pattern
                && let Some(n) = self.pattern(pat, &path, m, bb, None, st.fill_opacity, st.fill_rule, depth)
            {
                paints.push(n);
            }
            if fill.is_some() || stroke.is_some() {
                self.items += 1;
                self.commands += path.len();
                paints.push(Node::Shape(Item {
                    path: path.clone(),
                    transform: tf::to_f32(m),
                    fill,
                    fill_rule: st.fill_rule,
                    fill_opacity: st.fill_opacity as f32,
                    stroke,
                    opacity: 1.0,
                    stroke_first: st.stroke_first,
                }));
            }
            if let Some(pat) = stroke_pattern {
                // the pattern shows through the outline of the stroke
                let mut outline = Style::initial();
                outline.stroke = crate::style::PaintSpec::Color(0xffff_ffff);
                outline.stroke_width = st.stroke_width;
                outline.cap = st.cap;
                outline.join = st.join;
                outline.miter = st.miter;
                outline.dash = st.dash.clone();
                outline.dash_offset = st.dash_offset;
                let env = Env { ids: &self.ids, vw: self.vw, vh: self.vh };
                let s = self.stroke_of(&outline, &env, bb, width_scale);
                if let Some(n) = self.pattern(pat, &path, m, bb, s, st.stroke_opacity, FillRule::NonZero, depth) {
                    if st.stroke_first {
                        paints.insert(0, n);
                    } else {
                        paints.push(n);
                    }
                }
            }
            out.extend(paints);
        }
        // markers show even when the shape is hidden only if they are visible themselves
        if matches!(el.name.as_str(), "path" | "line" | "polyline" | "polygon") && st.markers.iter().any(Option::is_some) {
            crate::marker::place(self, &path, st, m, depth, out);
        }
    }

    /// Tiles of a pattern, cut to the shape (`stroke`: to its stroke).
    #[allow(clippy::too_many_arguments)]
    fn pattern(
        &mut self,
        pat: &'a Element,
        path: &[PathCmd],
        m: M,
        bb: Option<[f64; 4]>,
        stroke: Option<Stroke>,
        opacity: f64,
        rule: FillRule,
        depth: usize,
    ) -> Option<Node> {
        // attributes and children may come from patterns it links to
        let mut chain: Vec<&Element> = vec![pat];
        while chain.len() < 16 {
            let Some(next) = href(chain[chain.len() - 1]).and_then(|h| self.ids.get(h)).copied() else { break };
            if next.name != "pattern" || chain.iter().any(|c| std::ptr::eq(*c, next)) {
                break;
            }
            chain.push(next);
        }
        let any = |name: &str| chain.iter().find_map(|c| c.attr(name));
        let content_el = *chain.iter().find(|c| c.children.iter().any(|k| k.name != "#text"))?;
        let bbox_units = any("patternUnits").map(str::trim) != Some("userSpaceOnUse");
        let content_bbox = any("patternContentUnits").map(str::trim) == Some("objectBoundingBox");
        let frac = |name: &str| -> f64 {
            let v = any(name).unwrap_or("0").trim();
            match v.strip_suffix('%') {
                Some(p) => parse_number(p).map_or(0.0, |n| n / 100.0),
                None => parse_number(v).unwrap_or(0.0),
            }
        };
        let [bx, by, bw, bh] = bb.unwrap_or([0.0; 4]);
        let (x, y, w, h) = if bbox_units {
            if bw <= 0.0 || bh <= 0.0 {
                return None;
            }
            (bx + frac("x") * bw, by + frac("y") * bh, frac("width") * bw, frac("height") * bh)
        } else {
            let l = |name: &str, base: f64| any(name).and_then(|v| length(v, base)).unwrap_or(0.0);
            (l("x", self.vw), l("y", self.vh), l("width", self.vw), l("height", self.vh))
        };
        if w <= 0.0 || h <= 0.0 || !w.is_finite() || !h.is_finite() {
            return None;
        }
        let pt = any("patternTransform").and_then(|t| tf::parse(t).ok()).unwrap_or(IDENTITY);
        let pm = mul(m, pt);
        let content = match parse_viewbox(any("viewBox")) {
            Some(vb) => viewbox_matrix(&vb, any("preserveAspectRatio"), w, h),
            None if content_bbox => [bw, 0.0, 0.0, bh, 0.0, 0.0],
            None => IDENTITY,
        };
        // the tiles that cover the shape, in pattern space
        let area = map_box(&tf::invert(pt)?, bb?);
        let (i0, i1) = (((area[0] - x) / w).floor(), ((area[0] + area[2] - x) / w).ceil());
        let (j0, j1) = (((area[1] - y) / h).floor(), ((area[1] + area[3] - y) / h).ceil());
        let count = (i1 - i0).max(0.0) * (j1 - j0).max(0.0);
        if !(1.0..=MAX_TILES as f64).contains(&count) {
            return None;
        }
        if !self.enter(pat) {
            return None;
        }
        let mut st = Style::initial();
        st.apply_all(&props(content_el), self.diag());
        let mut tile = Vec::new();
        let tm = mul(pm, mul(tf::translate(x, y), content));
        self.children(content_el, &st, tm, depth, &mut tile);
        let tile = self.viewport_clip(tile, [0.0, 0.0, w, h], mul(pm, tf::translate(x, y)), overflow_visible(&props(pat)));
        self.leave();
        if tile.is_empty() {
            return None;
        }
        let mut tiles = Vec::new();
        for j in j0 as i64..j1 as i64 {
            for i in i0 as i64..i1 as i64 {
                let mut copy = tile.clone();
                if (i, j) != (i0 as i64, j0 as i64) && !self.reserve(&copy) {
                    break;
                }
                let (ox, oy) = (i as f64 * w, j as f64 * h);
                translate_nodes(&mut copy, (pm[0] * ox + pm[2] * oy) as f32, (pm[1] * ox + pm[3] * oy) as f32);
                tiles.extend(copy);
            }
        }
        let mut shape = white(path.to_vec(), m, rule);
        if let (Some(s), Node::Shape(it)) = (stroke, &mut shape) {
            it.fill = None;
            it.stroke = Some(s);
        }
        let mask = Mask { nodes: vec![shape], luminance: false };
        Some(group(tiles, Some(mask), Vec::new(), opacity as f32, BlendMode::Normal))
    }

    /// A clip path as a mask of white shapes. `bb` is the geometry box of
    /// the element in its user space.
    fn clip(&mut self, id: &str, m: M, bb: Option<[f64; 4]>, depth: usize) -> Option<Mask> {
        // (a chain of clip paths that name each other is one call per link)
        if depth > MAX_DEPTH {
            return None;
        }
        let el = self.ids.get(id).copied().filter(|e| e.name == "clipPath")?;
        if !self.enter(el) {
            return None;
        }
        let p = props(el);
        let mut st = Style::initial();
        st.apply_all(&p, self.diag());
        let mut cm = m;
        if el.attr("clipPathUnits").map(str::trim) == Some("objectBoundingBox") {
            match bb {
                Some([x, y, w, h]) if w > 0.0 && h > 0.0 => cm = mul(m, [w, 0.0, 0.0, h, x, y]),
                _ => {
                    self.leave();
                    return Some(Mask { nodes: Vec::new(), luminance: false });
                }
            }
        }
        if let Some(Ok(t)) = get(&p, "transform").map(tf::parse) {
            cm = mul(cm, t);
        }
        let mut nodes = Vec::new();
        for c in &el.children {
            self.clip_child(c, &st, cm, depth + 1, &mut nodes);
        }
        let mut mask = Mask { nodes, luminance: false };
        // a clip path on the clip path: both cut
        if let Some(inner) = get(&p, "clip-path").and_then(url_id)
            && let Some(m2) = self.clip(inner, m, bb, depth + 1)
        {
            mask.nodes = if mask.nodes.is_empty() || m2.nodes.is_empty() { Vec::new() } else { vec![group(mask.nodes, Some(m2), Vec::new(), 1.0, BlendMode::Normal)] };
        }
        self.leave();
        Some(mask)
    }

    fn clip_child(&mut self, el: &'a Element, parent: &Style, m: M, depth: usize, out: &mut Vec<Node>) {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.full() {
            return;
        }
        let p = props(el);
        if get(&p, "display").map(str::trim) == Some("none") {
            return;
        }
        let mut st = parent.clone();
        st.apply_all(&p, self.diag());
        let mut m = m;
        if let Some(Ok(t)) = get(&p, "transform").map(tf::parse) {
            m = mul(m, t);
        }
        if el.name == "use" {
            let Some(target) = href(el).and_then(|h| self.ids.get(h)).copied() else { return };
            if !matches!(target.name.as_str(), "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text") || !self.enter(target) {
                return;
            }
            let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
            self.clip_child(target, &st, mul(m, tf::translate(x, y)), depth + 1, out);
            self.leave();
            return;
        }
        if !st.visible {
            return;
        }
        if el.name == "text" {
            let mut st = st.clone();
            st.fill = crate::style::PaintSpec::Color(0xffff_ffff);
            st.stroke = crate::style::PaintSpec::None;
            st.fill_opacity = 1.0;
            self.text(el, &st, m, out);
            return;
        }
        if let Some((path, _)) = self.geometry(el) {
            self.items += 1;
            self.commands += path.len();
            out.push(white(path, m, st.clip_rule));
        }
    }

    /// An SVG mask. Its content is in the user space of the element that
    /// uses it (or in the element's box: `maskContentUnits`).
    fn mask(&mut self, id: &str, m: M, bb: Option<[f64; 4]>, depth: usize) -> Option<Mask> {
        let el = self.ids.get(id).copied().filter(|e| e.name == "mask")?;
        if !self.enter(el) {
            return None;
        }
        let p = props(el);
        let mut st = Style::initial();
        st.apply_all(&p, self.diag());
        let empty = Mask { nodes: Vec::new(), luminance: false };
        let frac = |name: &str, def: f64| -> f64 {
            match el.attr(name).map(str::trim) {
                Some(v) => match v.strip_suffix('%') {
                    Some(p) => parse_number(p).map_or(def, |n| n / 100.0),
                    None => parse_number(v).unwrap_or(def),
                },
                None => def,
            }
        };
        let region = if el.attr("maskUnits").map(str::trim) == Some("userSpaceOnUse") {
            let l = |name: &str, base: f64, def: f64| el.attr(name).and_then(|v| length(v, base)).unwrap_or(def);
            Some([l("x", self.vw, -0.1 * self.vw), l("y", self.vh, -0.1 * self.vh), l("width", self.vw, 1.2 * self.vw), l("height", self.vh, 1.2 * self.vh)])
        } else {
            bb.filter(|b| b[2] > 0.0 && b[3] > 0.0)
                .map(|[x, y, w, h]| [x + frac("x", -0.1) * w, y + frac("y", -0.1) * h, frac("width", 1.2) * w, frac("height", 1.2) * h])
        };
        let Some(region) = region else {
            self.leave();
            return Some(empty);
        };
        let cm = if el.attr("maskContentUnits").map(str::trim) == Some("objectBoundingBox") {
            match bb {
                Some([x, y, w, h]) if w > 0.0 && h > 0.0 => mul(m, [w, 0.0, 0.0, h, x, y]),
                _ => {
                    self.leave();
                    return Some(empty);
                }
            }
        } else {
            m
        };
        let mut nodes = Vec::new();
        self.children(el, &st, cm, depth + 1, &mut nodes);
        let nodes = self.viewport_clip(nodes, region, m, false);
        self.leave();
        let luminance = get(&p, "mask-type").map(str::trim) != Some("alpha");
        Some(Mask { nodes, luminance })
    }

    fn text(&mut self, el: &'a Element, st: &Style, m: M, out: &mut Vec<Node>) {
        let mut spans = Vec::new();
        let mut pending_space = false;
        self.text_spans(el, st, &mut spans, &mut pending_space, 0);
        if let Some(last) = spans.last_mut() {
            let t = last.text.trim_end().len();
            last.text.truncate(t);
        }
        spans.retain(|s| !s.text.is_empty());
        if spans.is_empty() || !spans.iter().any(|s| s.fill.is_some() || s.stroke.is_some()) {
            return;
        }
        self.items += 1;
        out.push(Node::Text(Box::new(Text { spans, anchor: st.anchor, transform: tf::to_f32(m), opacity: 1.0 })));
    }

    /// The runs of a `text` or `tspan`, with white space collapsed.
    fn text_spans(&mut self, el: &'a Element, st: &Style, spans: &mut Vec<TextSpan>, space: &mut bool, depth: usize) {
        if depth > 32 || spans.len() > 10_000 {
            return;
        }
        let xs = length_list(el.attr("x"), self.vw);
        let ys = length_list(el.attr("y"), self.vh);
        let dxs = length_list(el.attr("dx"), self.vw);
        let dys = length_list(el.attr("dy"), self.vh);
        let mut index = 0usize;
        for c in &el.children {
            if c.name == "#text" {
                let mut s = String::new();
                for ch in c.text.chars() {
                    let ch = if ch.is_whitespace() { ' ' } else { ch };
                    if ch == ' ' {
                        if !*space && !(spans.is_empty() && s.is_empty()) {
                            s.push(' ');
                        }
                        *space = true;
                    } else {
                        s.push(ch);
                        *space = false;
                    }
                }
                // one position per letter while the lists have numbers
                let lists = xs.len().max(ys.len()).max(dxs.len()).max(dys.len());
                let mut chars = s.chars().peekable();
                while chars.peek().is_some() {
                    let text: String = if index + 1 < lists { chars.next().into_iter().collect() } else { chars.by_ref().collect() };
                    let span = self.span(st, text, xs.get(index), ys.get(index), dxs.get(index), dys.get(index));
                    index += span.text.chars().count();
                    spans.push(span);
                }
            } else if c.name == "tspan" || c.name == "a" {
                let p = props(c);
                if get(&p, "display").map(str::trim) == Some("none") {
                    continue;
                }
                let mut st2 = st.clone();
                st2.apply_all(&p, self.diag());
                self.text_spans(c, &st2, spans, space, depth + 1);
            }
        }
    }

    fn span(&self, st: &Style, text: String, x: Option<&f64>, y: Option<&f64>, dx: Option<&f64>, dy: Option<&f64>) -> TextSpan {
        let env = Env { ids: &self.ids, vw: self.vw, vh: self.vh };
        let size = st.font_size;
        // gradients in box units need a box: a rough one
        let bb = Some([x.copied().unwrap_or(0.0), y.copied().unwrap_or(0.0) - size, (text.chars().count() as f64 * size * 0.6).max(1.0), size * 1.2]);
        let visible = st.visible;
        TextSpan {
            x: x.map(|v| *v as f32),
            y: y.map(|v| *v as f32),
            dx: dx.map_or(0.0, |v| *v as f32),
            dy: dy.map_or(0.0, |v| *v as f32),
            font_size: size as f32,
            family: st.font_family.clone(),
            weight: st.font_weight,
            italic: st.italic,
            letter_spacing: st.letter_spacing as f32,
            fill: if visible { resolve(&st.fill, &env, bb) } else { None },
            fill_opacity: st.fill_opacity as f32,
            stroke: if visible { self.stroke_of(st, &env, bb, None) } else { None },
            text,
        }
    }

    fn image(&mut self, el: &'a Element, p: &[(String, String)], st: &Style, m: M, out: &mut Vec<Node>) {
        if !st.visible {
            return;
        }
        let href = el.attr("href").or_else(|| el.attr("xlink:href"));
        // a copy of an image with pixels (`<use>`): the file is known
        let key = el as *const Element;
        let known = self.image_files.get(&key).cloned();
        let (mime, data) = match &known {
            Some(_) => (String::new(), Vec::new()),
            None => match href.and_then(data_url) {
                Some(found) => found,
                None => return,
            },
        };
        let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
        let w = self.lx(el, "width").filter(|v| *v > 0.0);
        let h = self.ly(el, "height").filter(|v| *v > 0.0);
        let par = get(p, "preserveAspectRatio");
        if mime == "image/svg+xml" {
            // an SVG inside: its shapes join this picture
            if self.image_nesting >= MAX_IMAGE_NESTING || data.len() > self.nested_bytes {
                return;
            }
            self.nested_bytes -= data.len();
            let Ok(text) = String::from_utf8(data) else { return };
            let Ok(mut root) = crate::xml::parse(&text) else { return };
            crate::css::apply_style_sheets(&mut root);
            let Ok(svg) = build_nested(&root, &text, self.image_nesting + 1, &mut self.nested_bytes, &crate::Host::default(), None, None) else { return };
            let svg = svg.0;
            let (iw, ih) = (svg.width as f64, svg.height as f64);
            let (w, h) = (w.unwrap_or(iw), h.unwrap_or(ih));
            let vb = ViewBox { x: 0.0, y: 0.0, w: iw, h: ih };
            let place = mul(m, mul(tf::translate(x, y), viewbox_matrix(&vb, par, w, h)));
            let mut nodes = svg.nodes;
            if !self.reserve(&nodes) {
                return;
            }
            transform_nodes(&mut nodes, &place);
            out.extend(self.viewport_clip(nodes, [x, y, w, h], m, false));
            return;
        }
        let (align, slice) = parse_par(par);
        self.items += 1;
        let data = match known {
            Some(d) => d,
            None => {
                let d: std::sync::Arc<[u8]> = data.into();
                self.image_files.insert(key, d.clone());
                d
            }
        };
        out.push(Node::Image(Box::new(Image {
            data,
            rect: [x as f32, y as f32, w.unwrap_or(0.0) as f32, h.unwrap_or(0.0) as f32],
            transform: tf::to_f32(m),
            align: align.map(|(a, b)| (a as f32, b as f32)),
            slice,
            opacity: 1.0,
        })));
    }
}

/// Apply `m` before every node's own transform (map them into another space).
fn transform_nodes(nodes: &mut [Node], m: &M) {
    let f = |t: &mut [f32; 6]| *t = tf::to_f32(mul(*m, m64(t)));
    for n in nodes {
        match n {
            Node::Shape(it) => f(&mut it.transform),
            Node::Group(g) => {
                if let Some(mask) = &mut g.mask {
                    transform_nodes(&mut mask.nodes, m);
                }
                transform_nodes(&mut g.children, m);
                let s = scale_of(m) as f32;
                for op in &mut g.filter {
                    match op {
                        crate::FilterOp::Blur(b) => *b *= s,
                        crate::FilterOp::DropShadow { dx, dy, blur, .. } => {
                            let (x, y) = (*dx as f64, *dy as f64);
                            *dx = (m[0] * x + m[2] * y) as f32;
                            *dy = (m[1] * x + m[3] * y) as f32;
                            *blur *= s;
                        }
                        _ => {}
                    }
                }
                g.bounds = nodes_bounds(&g.children).unwrap_or([0.0; 4]).map(|v| v.clamp(-1e30, 1e30) as f32);
            }
            Node::Image(i) => f(&mut i.transform),
            Node::Text(t) => f(&mut t.transform),
        }
    }
}

/// Fold an opacity into a node that can carry it without a group.
fn fold_opacity(n: &mut Node, opacity: f32) -> bool {
    match n {
        // fill and stroke overlap: as one picture they need a group
        Node::Shape(it) if it.fill.is_none() || it.stroke.is_none() => {
            it.opacity *= opacity;
            true
        }
        Node::Group(g) if g.blend == BlendMode::Normal => {
            g.opacity *= opacity;
            true
        }
        Node::Image(i) => {
            i.opacity *= opacity;
            true
        }
        Node::Text(t) if t.spans.len() == 1 && (t.spans[0].fill.is_none() || t.spans[0].stroke.is_none()) => {
            t.opacity *= opacity;
            true
        }
        _ => false,
    }
}

/// Should this child of a `switch` be drawn (the first one that passes)?
fn switch_passes(el: &Element) -> bool {
    if el.name == "#text" || el.name == "foreignObject" {
        return false;
    }
    if el.attr("requiredExtensions").is_some_and(|v| !v.trim().is_empty()) {
        return false;
    }
    match el.attr("systemLanguage") {
        None => true,
        Some(l) => l.split(',').any(|t| {
            let t = t.trim();
            t.eq_ignore_ascii_case("en") || t.to_ascii_lowercase().starts_with("en-")
        }),
    }
}

fn parse_points(s: &str) -> Vec<(f64, f64)> {
    let mut sc = Scanner::new(s);
    let mut nums = Vec::new();
    loop {
        sc.skip_sep();
        match sc.number() {
            Some(v) => nums.push(v),
            None => break,
        }
    }
    nums.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect()
}

pub(crate) fn rect_path(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<PathCmd> {
    let p = |v: f64| v as f32;
    if rx <= 0.0 || ry <= 0.0 {
        return vec![
            PathCmd::MoveTo(p(x), p(y)),
            PathCmd::LineTo(p(x + w), p(y)),
            PathCmd::LineTo(p(x + w), p(y + h)),
            PathCmd::LineTo(p(x), p(y + h)),
            PathCmd::Close,
        ];
    }
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let (r, b) = (x + w, y + h);
    vec![
        PathCmd::MoveTo(p(x + rx), p(y)),
        PathCmd::LineTo(p(r - rx), p(y)),
        PathCmd::CubicTo(p(r - rx + kx), p(y), p(r), p(y + ry - ky), p(r), p(y + ry)),
        PathCmd::LineTo(p(r), p(b - ry)),
        PathCmd::CubicTo(p(r), p(b - ry + ky), p(r - rx + kx), p(b), p(r - rx), p(b)),
        PathCmd::LineTo(p(x + rx), p(b)),
        PathCmd::CubicTo(p(x + rx - kx), p(b), p(x), p(b - ry + ky), p(x), p(b - ry)),
        PathCmd::LineTo(p(x), p(y + ry)),
        PathCmd::CubicTo(p(x), p(y + ry - ky), p(x + rx - kx), p(y), p(x + rx), p(y)),
        PathCmd::Close,
    ]
}

fn ellipse_path(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<PathCmd> {
    let p = |v: f64| v as f32;
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    vec![
        PathCmd::MoveTo(p(cx + rx), p(cy)),
        PathCmd::CubicTo(p(cx + rx), p(cy + ky), p(cx + kx), p(cy + ry), p(cx), p(cy + ry)),
        PathCmd::CubicTo(p(cx - kx), p(cy + ry), p(cx - rx), p(cy + ky), p(cx - rx), p(cy)),
        PathCmd::CubicTo(p(cx - rx), p(cy - ky), p(cx - kx), p(cy - ry), p(cx), p(cy - ry)),
        PathCmd::CubicTo(p(cx + kx), p(cy - ry), p(cx + rx), p(cy - ky), p(cx + rx), p(cy)),
        PathCmd::Close,
    ]
}

/// The point of a `transform-origin` value (`center`, `left top`, `50% 50%`,
/// `12px 4`) in the box `r` (x, y, width, height). A third value (z) is
/// left out. `None` when the value is not valid.
fn origin_point(v: &str, r: [f64; 4]) -> Option<(f64, f64)> {
    let [x, y, w, h] = r;
    // (a keyword names its axis; the other values are x, then y)
    let (mut ax, mut ay) = (None, None);
    let mut free: Vec<(f64, bool)> = Vec::new();
    for t in v.split_ascii_whitespace().take(2) {
        match t.to_ascii_lowercase().as_str() {
            "left" => ax = Some(0.0),
            "right" => ax = Some(1.0),
            "top" => ay = Some(0.0),
            "bottom" => ay = Some(1.0),
            "center" => free.push((0.5, true)),
            t => match t.strip_suffix('%') {
                Some(p) => free.push((crate::num::parse_number(p)? / 100.0, true)),
                None => free.push((crate::num::parse_number(t.strip_suffix("px").unwrap_or(t))?, false)),
            },
        }
    }
    let mut free = free.into_iter();
    let mut place = |slot: Option<f64>, start: f64, size: f64| match slot {
        Some(f) => start + f * size,
        None => match free.next() {
            Some((f, true)) => start + f * size,
            Some((px, false)) => start + px,
            None => start + 0.5 * size,
        },
    };
    let ox = place(ax, x, w);
    let oy = place(ay, y, h);
    Some((ox, oy))
}
