//! Markers (`marker-start`, `marker-mid`, `marker-end`): a small picture
//! drawn at the vertices of a path, turned with the path when `orient` is
//! `auto`. Arrow heads of diagrams and dots of charts.

use crate::build::{Builder, parse_viewbox, viewbox_matrix};
use crate::num::{length, parse_number};
use crate::style::{Style, props};
use crate::transform::{self as tf, IDENTITY, M, mul};
use crate::{Node, PathCmd};

/// Most vertices that get markers on one path.
const MAX_VERTICES: usize = 10_000;

/// A vertex: where it is and the directions (radians) of the segments
/// that come in and go out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Vertex {
    pub x: f64,
    pub y: f64,
    pub incoming: Option<f64>,
    pub outgoing: Option<f64>,
}

fn dir(from: (f64, f64), to: (f64, f64)) -> Option<f64> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    (dx != 0.0 || dy != 0.0).then(|| dy.atan2(dx))
}

/// The vertices of a path in order.
pub(crate) fn vertices(path: &[PathCmd]) -> Vec<Vertex> {
    let mut out: Vec<Vertex> = Vec::new();
    let mut cur = (0.0f64, 0.0f64);
    let mut start = cur;
    // index of the subpath's first vertex and the direction of its first segment
    let mut first = 0usize;
    let mut first_dir: Option<f64> = None;
    let p = |x: f32, y: f32| (x as f64, y as f64);
    for c in path {
        if out.len() >= MAX_VERTICES {
            break;
        }
        let (end, d0, d1) = match *c {
            PathCmd::MoveTo(x, y) => {
                cur = p(x, y);
                start = cur;
                first = out.len();
                first_dir = None;
                out.push(Vertex { x: cur.0, y: cur.1, incoming: None, outgoing: None });
                continue;
            }
            PathCmd::LineTo(x, y) => {
                let e = p(x, y);
                let d = dir(cur, e);
                (e, d, d)
            }
            PathCmd::QuadTo(ax, ay, x, y) => {
                let (a, e) = (p(ax, ay), p(x, y));
                (e, dir(cur, a).or(dir(cur, e)), dir(a, e).or(dir(cur, e)))
            }
            PathCmd::CubicTo(ax, ay, bx, by, x, y) => {
                let (a, b, e) = (p(ax, ay), p(bx, by), p(x, y));
                (e, dir(cur, a).or(dir(cur, b)).or(dir(cur, e)), dir(b, e).or(dir(a, e)).or(dir(cur, e)))
            }
            PathCmd::Close => {
                let d = dir(cur, start);
                let e = start;
                if let Some(v) = out.last_mut() {
                    v.outgoing = d.or(first_dir);
                }
                out.push(Vertex { x: e.0, y: e.1, incoming: d.or(out.last().and_then(|v| v.incoming)), outgoing: first_dir });
                if let Some(v) = out.get_mut(first) {
                    v.incoming = d;
                }
                cur = start;
                continue;
            }
        };
        if let Some(v) = out.last_mut() {
            v.outgoing = d0;
        }
        if first_dir.is_none() {
            first_dir = d0;
        }
        out.push(Vertex { x: end.0, y: end.1, incoming: d1, outgoing: None });
        cur = end;
    }
    out
}

/// The direction that halves the turn at a vertex.
fn bisector(v: &Vertex) -> f64 {
    match (v.incoming, v.outgoing) {
        (Some(a), Some(b)) => {
            let (x, y) = (a.cos() + b.cos(), a.sin() + b.sin());
            if x.abs() < 1e-9 && y.abs() < 1e-9 { a } else { y.atan2(x) }
        }
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => 0.0,
    }
}

/// Draw the markers of a path whose user space `m` maps to the viewport.
pub(crate) fn place(b: &mut Builder, path: &[PathCmd], st: &Style, m: M, depth: usize, out: &mut Vec<Node>) {
    let verts = vertices(path);
    let n = verts.len();
    if n == 0 {
        return;
    }
    for (i, v) in verts.iter().enumerate() {
        let which = if i == 0 {
            0
        } else if i == n - 1 {
            2
        } else {
            1
        };
        let Some(id) = &st.markers[which] else { continue };
        let angle = match which {
            0 => v.outgoing.or(v.incoming).unwrap_or(0.0),
            2 => v.incoming.or(v.outgoing).unwrap_or(0.0),
            _ => bisector(v),
        };
        marker(b, id, v, angle, which == 0, st.stroke_width, m, depth, out);
    }
}

#[allow(clippy::too_many_arguments)]
fn marker(b: &mut Builder, id: &str, v: &Vertex, path_angle: f64, start: bool, stroke_width: f64, m: M, depth: usize, out: &mut Vec<Node>) {
    let Some(el) = b.ids.get(id).copied().filter(|e| e.name == "marker") else { return };
    let num = |name: &str, def: f64| el.attr(name).and_then(|v| length(v, 0.0)).unwrap_or(def);
    let (mw, mh) = (num("markerWidth", 3.0), num("markerHeight", 3.0));
    if mw <= 0.0 || mh <= 0.0 {
        return;
    }
    let k = if el.attr("markerUnits").map(str::trim) == Some("userSpaceOnUse") { 1.0 } else { stroke_width };
    let deg = match el.attr("orient").map(str::trim) {
        Some("auto") => path_angle.to_degrees(),
        Some("auto-start-reverse") => path_angle.to_degrees() + if start { 180.0 } else { 0.0 },
        Some(a) => parse_number(a.trim_end_matches("deg")).unwrap_or(0.0),
        None => 0.0,
    };
    let vb = match parse_viewbox(el.attr("viewBox")) {
        Some(vb) => viewbox_matrix(&vb, el.attr("preserveAspectRatio"), mw, mh),
        None => IDENTITY,
    };
    let (rx, ry) = (num("refX", 0.0), num("refY", 0.0));
    let (ox, oy) = (vb[0] * rx + vb[2] * ry + vb[4], vb[1] * rx + vb[3] * ry + vb[5]);
    let (s, c) = deg.to_radians().sin_cos();
    let at = mul(m, mul(tf::translate(v.x, v.y), mul([c, s, -s, c, 0.0, 0.0], tf::scale(k, k))));
    let content = mul(at, mul(tf::translate(-ox, -oy), vb));
    let mut st = Style::initial();
    let p = props(el);
    st.apply_all(&p, b.diag());
    if !b.enter(el) {
        return;
    }
    let mut nodes = Vec::new();
    b.children(el, &st, content, depth + 1, &mut nodes);
    b.leave();
    let visible = matches!(crate::style::get(&p, "overflow").map(str::trim), Some("visible" | "auto"));
    out.extend(b.viewport_clip(nodes, [-ox, -oy, mw, mh], at, visible));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertices_of_open_and_closed_paths() {
        let v = vertices(&crate::parse_path("M0 0 L10 0 L10 10").unwrap());
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].outgoing, Some(0.0));
        assert_eq!(v[2].incoming, Some(std::f64::consts::FRAC_PI_2));
        assert!((bisector(&v[1]) - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
        let v = vertices(&crate::parse_path("M0 0 L10 0 L10 10 Z").unwrap());
        assert_eq!(v.len(), 4);
        assert!(v[0].incoming.is_some());
        assert_eq!(v[3].outgoing, Some(0.0));
    }
}
