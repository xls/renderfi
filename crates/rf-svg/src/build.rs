//! Walks the element tree and produces the flat item list.

use crate::num::{Scanner, length};
use crate::paint::{Env, bbox, href, resolve};
use crate::style::{Style, get, parse_opacity, props};
use crate::transform::{self as tf, IDENTITY, M, mul};
use crate::xml::Element;
use crate::{Error, Item, PathCmd, Stroke, Svg};
use std::collections::HashMap;

const KAPPA: f64 = 0.552_284_749_830_793_4;
const MAX_DEPTH: usize = 300;
const MAX_NODES: usize = 200_000;
const MAX_ITEMS: usize = 100_000;
/// Most path commands in all items together. `<use>` draws a shape again
/// and again: without this, 1 KB of nested `<use>` around one long path
/// made gigabytes of path data.
const MAX_COMMANDS: usize = 2_000_000;

struct ViewBox {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn parse_viewbox(s: Option<&str>) -> Option<ViewBox> {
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

/// The matrix that maps a viewBox into a `w` by `h` viewport.
fn viewbox_matrix(vb: &ViewBox, par: Option<&str>, w: f64, h: f64) -> M {
    let mut align = "xMidYMid";
    let mut slice = false;
    if let Some(p) = par {
        let mut it = p.split_ascii_whitespace().filter(|t| *t != "defer");
        if let Some(a) = it.next().filter(|a| *a == "none" || is_align(a)) {
            align = a;
        }
        slice = it.next() == Some("slice");
    }
    let (sx, sy) = (w / vb.w, h / vb.h);
    if align == "none" {
        return mul(tf::scale(sx, sy), tf::translate(-vb.x, -vb.y));
    }
    let s = if slice { sx.max(sy) } else { sx.min(sy) };
    let frac = |c: &str| match c {
        "Min" => 0.0,
        "Max" => 1.0,
        _ => 0.5,
    };
    let tx = (w - vb.w * s) * frac(&align[1..4]);
    let ty = (h - vb.h * s) * frac(&align[5..8]);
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
        ids.entry(id.to_string()).or_insert(el);
    }
    for c in &el.children {
        collect_ids(c, ids);
    }
}

struct Builder<'a> {
    ids: HashMap<String, &'a Element>,
    items: Vec<Item>,
    vw: f64,
    vh: f64,
    nodes: usize,
    /// Path commands in `items`.
    commands: usize,
}

pub(crate) fn build(root: &Element, src: &str) -> Result<Svg, Error> {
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
        (Some(w), None, None) => (w, 100.0),
        (None, Some(h), None) => (100.0, h),
        (None, None, None) => (100.0, 100.0),
    };
    let mut ids = HashMap::new();
    collect_ids(root, &mut ids);
    let (vw, vh) = vb.as_ref().map_or((width, height), |v| (v.w, v.h));
    let mut b = Builder { ids, items: Vec::new(), vw, vh, nodes: 0, commands: 0 };
    let mut ctm = match &vb {
        Some(v) => viewbox_matrix(v, root.attr("preserveAspectRatio"), width, height),
        None => IDENTITY,
    };
    if let Some(Ok(t)) = root.attr("transform").map(tf::parse) {
        ctm = mul(ctm, t);
    }
    let p = props(root);
    let mut st = Style::initial();
    let base = b.diag();
    for (k, v) in &p {
        st.apply(k, v, base);
    }
    if get(&p, "display") != Some("none") {
        let op = get(&p, "opacity").and_then(parse_opacity).unwrap_or(1.0);
        b.children(root, &st, ctm, op, 0);
    }
    Ok(Svg { width: width as f32, height: height as f32, items: b.items })
}

impl<'a> Builder<'a> {
    fn diag(&self) -> f64 {
        ((self.vw * self.vw + self.vh * self.vh) / 2.0).sqrt()
    }

    fn lx(&self, el: &Element, name: &str) -> Option<f64> {
        length(el.attr(name)?, self.vw)
    }
    fn ly(&self, el: &Element, name: &str) -> Option<f64> {
        length(el.attr(name)?, self.vh)
    }

    fn children(&mut self, el: &'a Element, st: &Style, m: M, op: f64, depth: usize) {
        for c in &el.children {
            if c.name != "symbol" {
                self.walk(c, st, m, op, depth + 1);
            }
        }
    }

    fn walk(&mut self, el: &'a Element, parent: &Style, ctm: M, opacity: f64, depth: usize) {
        self.nodes += 1;
        if self.nodes > MAX_NODES || depth > MAX_DEPTH || self.items.len() >= MAX_ITEMS || self.commands >= MAX_COMMANDS {
            return;
        }
        if !matches!(
            el.name.as_str(),
            "svg" | "g" | "a" | "use" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
        ) {
            return;
        }
        let p = props(el);
        if get(&p, "display").map(str::trim) == Some("none") {
            return;
        }
        let mut st = parent.clone();
        let base = self.diag();
        for (k, v) in &p {
            st.apply(k, v, base);
        }
        let op = opacity * get(&p, "opacity").and_then(parse_opacity).unwrap_or(1.0);
        let mut m = ctm;
        if let Some(Ok(t)) = el.attr("transform").map(tf::parse) {
            m = mul(m, t);
        }
        match el.name.as_str() {
            "g" | "a" => self.children(el, &st, m, op, depth),
            "svg" => {
                let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
                m = mul(m, tf::translate(x, y));
                if let Some(vb) = parse_viewbox(el.attr("viewBox")) {
                    let w = self.lx(el, "width").filter(|v| *v > 0.0).unwrap_or(self.vw);
                    let h = self.ly(el, "height").filter(|v| *v > 0.0).unwrap_or(self.vh);
                    m = mul(m, viewbox_matrix(&vb, el.attr("preserveAspectRatio"), w, h));
                }
                self.children(el, &st, m, op, depth);
            }
            "use" => {
                let Some(target) = href(el).and_then(|h| self.ids.get(h)).copied() else { return };
                let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
                let m2 = mul(m, tf::translate(x, y));
                if target.name == "symbol" {
                    self.children(target, &st, m2, op, depth);
                } else {
                    self.walk(target, &st, m2, op, depth + 1);
                }
            }
            _ => self.shape(el, &st, m, op),
        }
    }

    fn shape(&mut self, el: &Element, st: &Style, m: M, op: f64) {
        let mut fillable = true;
        let path = match el.name.as_str() {
            "path" => crate::path::parse(el.attr("d").unwrap_or("")).0,
            "rect" => {
                let (x, y) = (self.lx(el, "x").unwrap_or(0.0), self.ly(el, "y").unwrap_or(0.0));
                let (Some(w), Some(h)) = (self.lx(el, "width"), self.ly(el, "height")) else { return };
                if w <= 0.0 || h <= 0.0 {
                    return;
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
                    return;
                }
                let (cx, cy) = (self.lx(el, "cx").unwrap_or(0.0), self.ly(el, "cy").unwrap_or(0.0));
                ellipse_path(cx, cy, r, r)
            }
            "ellipse" => {
                let rx = self.lx(el, "rx").filter(|v| *v > 0.0);
                let ry = self.ly(el, "ry").filter(|v| *v > 0.0);
                let (Some(rx), Some(ry)) = (rx.or(ry), ry.or(rx)) else { return };
                let (cx, cy) = (self.lx(el, "cx").unwrap_or(0.0), self.ly(el, "cy").unwrap_or(0.0));
                ellipse_path(cx, cy, rx, ry)
            }
            "line" => {
                fillable = false;
                let g = |n: &str, y: bool| (if y { self.ly(el, n) } else { self.lx(el, n) }).unwrap_or(0.0);
                vec![
                    PathCmd::MoveTo(g("x1", false) as f32, g("y1", true) as f32),
                    PathCmd::LineTo(g("x2", false) as f32, g("y2", true) as f32),
                ]
            }
            _ => {
                let pts = parse_points(el.attr("points").unwrap_or(""));
                if pts.len() < 2 {
                    return;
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
        };
        if path.is_empty() || !st.visible || m.iter().any(|v| !v.is_finite()) {
            return;
        }
        let bb = bbox(&path);
        let env = Env { ids: &self.ids, vw: self.vw, vh: self.vh };
        let fill = if fillable { resolve(&st.fill, &env, bb) } else { None };
        let stroke = if st.stroke_width > 0.0 {
            resolve(&st.stroke, &env, bb).map(|paint| Stroke {
                paint,
                width: st.stroke_width as f32,
                cap: st.cap,
                join: st.join,
                miter_limit: st.miter as f32,
                dash: st.dash.clone(),
                dash_offset: st.dash_offset as f32,
                opacity: st.stroke_opacity as f32,
            })
        } else {
            None
        };
        if fill.is_none() && stroke.is_none() {
            return;
        }
        self.commands += path.len();
        self.items.push(Item {
            path,
            transform: tf::to_f32(m),
            fill,
            fill_rule: st.fill_rule,
            fill_opacity: st.fill_opacity as f32,
            stroke,
            opacity: op as f32,
        });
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

fn rect_path(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<PathCmd> {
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
