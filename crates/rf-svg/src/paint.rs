//! Resolving paints. Gradients are turned into user space.

use crate::color::{Col, pack, parse_color};
use crate::num::length;
use crate::style::{PaintSpec, get, parse_opacity, props};
use crate::transform::{self as tf, IDENTITY, M, mul};
use crate::xml::Element;
use crate::{Paint, PathCmd, Spread, Stop};
use std::collections::HashMap;

pub(crate) struct Env<'a, 'e> {
    pub ids: &'e HashMap<String, &'a Element>,
    pub vw: f64,
    pub vh: f64,
}

/// Bounding box `[x, y, w, h]` of a path (curve extremes included).
pub(crate) fn bbox(path: &[PathCmd]) -> Option<[f64; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut add = |x: f64, y: f64| {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    };
    let (mut cx, mut cy) = (0.0f64, 0.0f64);
    for c in path {
        match *c {
            PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => {
                cx = x as f64;
                cy = y as f64;
                add(cx, cy);
            }
            PathCmd::QuadTo(ax, ay, x, y) => {
                let (ax, ay, x, y) = (ax as f64, ay as f64, x as f64, y as f64);
                for (p0, p1, p2, horiz) in [(cx, ax, x, true), (cy, ay, y, false)] {
                    let den = p0 - 2.0 * p1 + p2;
                    if den.abs() > 1e-12 {
                        let t = (p0 - p1) / den;
                        if t > 0.0 && t < 1.0 {
                            let v = (1.0 - t) * (1.0 - t) * p0 + 2.0 * (1.0 - t) * t * p1 + t * t * p2;
                            if horiz {
                                add(v, cy);
                            } else {
                                add(cx, v);
                            }
                        }
                    }
                }
                add(x, y);
                cx = x;
                cy = y;
            }
            PathCmd::CubicTo(ax, ay, bx, by, x, y) => {
                let v = [ax, ay, bx, by, x, y].map(|v| v as f64);
                for (axis, p0) in [(0, cx), (1, cy)] {
                    let (p1, p2, p3) = (v[axis], v[2 + axis], v[4 + axis]);
                    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
                    let b = 2.0 * (p0 - 2.0 * p1 + p2);
                    let c = p1 - p0;
                    let mut roots = [f64::NAN; 2];
                    if a.abs() < 1e-12 {
                        if b.abs() > 1e-12 {
                            roots[0] = -c / b;
                        }
                    } else {
                        let disc = b * b - 4.0 * a * c;
                        if disc >= 0.0 {
                            let s = disc.sqrt();
                            roots = [(-b + s) / (2.0 * a), (-b - s) / (2.0 * a)];
                        }
                    }
                    for t in roots {
                        if t > 0.0 && t < 1.0 {
                            let u = 1.0 - t;
                            let val = u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3;
                            if axis == 0 {
                                add(val, cy);
                            } else {
                                add(cx, val);
                            }
                        }
                    }
                }
                add(x as f64, y as f64);
                cx = x as f64;
                cy = y as f64;
            }
            PathCmd::Close => {}
        }
    }
    (x0 <= x1 && y0 <= y1).then_some([x0, y0, x1 - x0, y1 - y0])
}

pub(crate) fn resolve(spec: &PaintSpec, env: &Env, bb: Option<[f64; 4]>) -> Option<Paint> {
    match spec {
        PaintSpec::None => None,
        PaintSpec::Color(c) => Some(Paint::Color(*c)),
        PaintSpec::Current => Some(Paint::CurrentColor),
        PaintSpec::Url(id, fb) => env
            .ids
            .get(id.as_str())
            .and_then(|e| gradient(e, env, bb))
            .or_else(|| fb.as_ref().and_then(|f| resolve(f, env, bb))),
        PaintSpec::Var(name, fb) => Some(Paint::Var { name: name.clone(), fallback: fb.as_ref().and_then(|f| resolve(f, env, bb)).map(Box::new) }),
    }
}

/// The `pattern` element a paint names, if it names one.
pub(crate) fn pattern_of<'a>(spec: &PaintSpec, env: &Env<'a, '_>) -> Option<&'a Element> {
    let PaintSpec::Url(id, _) = spec else { return None };
    env.ids.get(id.as_str()).copied().filter(|e| e.name == "pattern")
}

fn is_gradient(e: &Element) -> bool {
    e.name == "linearGradient" || e.name == "radialGradient"
}

pub(crate) fn href(e: &Element) -> Option<&str> {
    e.attr("href").or_else(|| e.attr("xlink:href")).map(str::trim).and_then(|h| h.strip_prefix('#'))
}

fn stops_of(el: &Element) -> Vec<Stop> {
    let mut out: Vec<Stop> = Vec::new();
    for s in el.children.iter().filter(|c| c.name == "stop") {
        let p = props(s);
        let mut off = match s.attr("offset").map(str::trim) {
            Some(o) => match o.strip_suffix('%') {
                Some(n) => crate::num::parse_number(n).map(|v| v / 100.0),
                None => crate::num::parse_number(o),
            },
            None => None,
        }
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
        if let Some(prev) = out.last() {
            off = off.max(prev.offset as f64);
        }
        let own_color = get(&p, "color").and_then(parse_color);
        let base = match own_color {
            Some(Col::Rgba(c)) => c,
            _ => 0xff00_0000,
        };
        let color = match get(&p, "stop-color").and_then(parse_color) {
            Some(Col::Rgba(c)) => c,
            Some(Col::Current) => base,
            None => 0xff00_0000,
        };
        let op = get(&p, "stop-opacity").and_then(parse_opacity).unwrap_or(1.0);
        let a = ((color >> 24) as f64) / 255.0 * op;
        let color = (color & 0x00ff_ffff) | (pack(0.0, 0.0, 0.0, a) & 0xff00_0000);
        out.push(Stop { offset: off as f32, color });
    }
    out
}

fn gradient(el: &Element, env: &Env, bb: Option<[f64; 4]>) -> Option<Paint> {
    if !is_gradient(el) {
        return None;
    }
    let linear = el.name == "linearGradient";
    let mut chain: Vec<&Element> = vec![el];
    while chain.len() < 16 {
        let last = chain[chain.len() - 1];
        let Some(next) = href(last).and_then(|h| env.ids.get(h)).copied() else { break };
        if !is_gradient(next) || chain.iter().any(|c| std::ptr::eq(*c, next)) {
            break;
        }
        chain.push(next);
    }
    let same = |name: &str| chain.iter().filter(|c| c.name == el.name).find_map(|c| c.attr(name));
    let any = |name: &str| chain.iter().find_map(|c| c.attr(name));
    let stops = chain
        .iter()
        .map(|c| stops_of(c))
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let last = stops.last()?;
    if stops.len() == 1 {
        return Some(Paint::Color(last.color));
    }
    let spread = match any("spreadMethod").map(str::trim) {
        Some("reflect") => Spread::Reflect,
        Some("repeat") => Spread::Repeat,
        _ => Spread::Pad,
    };
    let bbox_mode = any("gradientUnits").map(str::trim) != Some("userSpaceOnUse");
    let g = any("gradientTransform").and_then(|t| tf::parse(t).ok()).unwrap_or(IDENTITY);
    tf::invert(g)?;
    let diag = ((env.vw * env.vw + env.vh * env.vh) / 2.0).sqrt();
    // A coordinate: in bbox mode it is a fraction, else a user space length.
    let coord = |name: &str, def: &str, base: f64| -> f64 {
        let v = same(name).unwrap_or(def).trim();
        let r = if bbox_mode {
            match v.strip_suffix('%') {
                Some(p) => crate::num::parse_number(p).map(|n| n / 100.0),
                None => crate::num::parse_number(v),
            }
        } else {
            length(v, base)
        };
        r.unwrap_or_else(|| length(def, if bbox_mode { 1.0 } else { base }).unwrap_or(0.0))
    };
    // `b` maps the bounding box unit square to user space.
    let (b, a_map) = if bbox_mode {
        let [x, y, w, h] = bb?;
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let b: M = [w, 0.0, 0.0, h, x, y];
        // Radial gradients use a uniform scale so that `r` stays one number.
        let a: M = if linear { b } else { [w, 0.0, 0.0, w, x, y] };
        (b, a)
    } else {
        (IDENTITY, IDENTITY)
    };
    let transform = if bbox_mode {
        mul(b, mul(g, tf::invert(a_map)?))
    } else {
        g
    };
    let pt = |x: f64, y: f64| (a_map[0] * x + a_map[2] * y + a_map[4], a_map[1] * x + a_map[3] * y + a_map[5]);
    let tfm = tf::to_f32(transform);
    if linear {
        let (x1, y1) = (coord("x1", "0%", env.vw), coord("y1", "0%", env.vh));
        let (x2, y2) = (coord("x2", "100%", env.vw), coord("y2", "0%", env.vh));
        if x1 == x2 && y1 == y2 {
            return Some(Paint::Color(last.color));
        }
        let (px1, py1) = pt(x1, y1);
        let (px2, py2) = pt(x2, y2);
        Some(Paint::Linear { x1: px1 as f32, y1: py1 as f32, x2: px2 as f32, y2: py2 as f32, stops, spread, transform: tfm })
    } else {
        let (cx, cy) = (coord("cx", "50%", env.vw), coord("cy", "50%", env.vh));
        let r = coord("r", "50%", diag);
        if r < 0.0 {
            return None;
        }
        if r == 0.0 {
            return Some(Paint::Color(last.color));
        }
        let mut fx = if same("fx").is_some() { coord("fx", "50%", env.vw) } else { cx };
        let mut fy = if same("fy").is_some() { coord("fy", "50%", env.vh) } else { cy };
        // Keep the focal point inside the circle.
        let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
        if d > r * 0.999 {
            let k = r * 0.999 / d;
            fx = cx + (fx - cx) * k;
            fy = cy + (fy - cy) * k;
        }
        let (pcx, pcy) = pt(cx, cy);
        let (pfx, pfy) = pt(fx, fy);
        let pr = if bbox_mode { r * a_map[0] } else { r };
        Some(Paint::Radial { cx: pcx as f32, cy: pcy as f32, r: pr as f32, fx: pfx as f32, fy: pfy as f32, stops, spread, transform: tfm })
    }
}
