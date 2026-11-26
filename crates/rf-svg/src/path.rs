//! Path data parser (`d` attribute). Output is absolute commands.

use crate::PathCmd;
use crate::num::Scanner;

fn f(v: f64) -> f32 {
    v.clamp(-1e30, 1e30) as f32
}

/// Parse path data. Returns the commands read so far and the first error
/// (byte offset and message), if any.
pub(crate) fn parse(d: &str) -> (Vec<PathCmd>, Option<(usize, String)>) {
    let mut out: Vec<PathCmd> = Vec::new();
    let mut sc = Scanner::new(d);
    let (mut cx, mut cy, mut sx, mut sy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut last_c: Option<(f64, f64)> = None;
    let mut last_q: Option<(f64, f64)> = None;
    let mut need_move = false;
    let mut cmd: Option<u8> = None;
    let mut first = true;
    macro_rules! fail {
        ($pos:expr, $msg:expr) => {
            return (out, Some(($pos, $msg.to_string())))
        };
    }
    loop {
        sc.skip_ws();
        let Some(c) = sc.peek() else { break };
        if c.is_ascii_alphabetic() {
            if !b"MmLlHhVvCcSsQqTtAaZz".contains(&c) {
                fail!(sc.pos, format!("unknown path command '{}'", c as char));
            }
            if first && c != b'M' && c != b'm' {
                fail!(sc.pos, "path data must start with a moveto");
            }
            first = false;
            cmd = Some(c);
            sc.pos += 1;
            if c == b'Z' || c == b'z' {
                if !matches!(out.last(), None | Some(PathCmd::Close)) {
                    out.push(PathCmd::Close);
                }
                cx = sx;
                cy = sy;
                need_move = true;
                last_c = None;
                last_q = None;
                continue;
            }
        } else {
            match cmd {
                None => fail!(sc.pos, "expected a path command"),
                Some(b'Z' | b'z') => fail!(sc.pos, "unexpected number after closepath"),
                _ => {}
            }
        }
        let c = cmd.unwrap_or(b'M');
        let rel = c.is_ascii_lowercase();
        let n = match c.to_ascii_lowercase() {
            b'm' | b'l' | b't' => 2,
            b'h' | b'v' => 1,
            b'c' => 6,
            b's' | b'q' => 4,
            _ => 7,
        };
        let mut a = [0.0f64; 7];
        let mut fl = [false; 2];
        for i in 0..n {
            if i > 0 {
                sc.skip_sep();
            } else {
                sc.skip_ws();
            }
            if c.eq_ignore_ascii_case(&b'A') && (i == 3 || i == 4) {
                match sc.flag() {
                    Some(v) => fl[i - 3] = v,
                    None => fail!(sc.pos, "expected arc flag 0 or 1"),
                }
            } else {
                match sc.number() {
                    Some(v) => a[i] = v,
                    None => fail!(sc.pos, "expected a number"),
                }
            }
        }
        // A comma may follow the last number.
        sc.skip_ws();
        if sc.peek() == Some(b',') {
            sc.pos += 1;
        }
        let lc = c.to_ascii_lowercase();
        let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
        if lc == b'm' {
            let (x, y) = (a[0] + ox, a[1] + oy);
            out.push(PathCmd::MoveTo(f(x), f(y)));
            cx = x;
            cy = y;
            sx = x;
            sy = y;
            last_c = None;
            last_q = None;
            need_move = false;
            cmd = Some(if rel { b'l' } else { b'L' });
            continue;
        }
        if need_move {
            out.push(PathCmd::MoveTo(f(cx), f(cy)));
            need_move = false;
        }
        match lc {
            b'l' | b'h' | b'v' => {
                let (x, y) = match lc {
                    b'l' => (a[0] + ox, a[1] + oy),
                    b'h' => (a[0] + ox, cy),
                    _ => (cx, a[0] + oy),
                };
                out.push(PathCmd::LineTo(f(x), f(y)));
                cx = x;
                cy = y;
                last_c = None;
                last_q = None;
            }
            b'c' | b's' => {
                let (x1, y1, k) = if lc == b'c' {
                    (a[0] + ox, a[1] + oy, 2)
                } else {
                    let (px, py) = last_c.unwrap_or((cx, cy));
                    (2.0 * cx - px, 2.0 * cy - py, 0)
                };
                let (x2, y2) = (a[k] + ox, a[k + 1] + oy);
                let (x, y) = (a[k + 2] + ox, a[k + 3] + oy);
                out.push(PathCmd::CubicTo(f(x1), f(y1), f(x2), f(y2), f(x), f(y)));
                last_c = Some((x2, y2));
                last_q = None;
                cx = x;
                cy = y;
            }
            b'q' | b't' => {
                let (x1, y1, k) = if lc == b'q' {
                    (a[0] + ox, a[1] + oy, 2)
                } else {
                    let (px, py) = last_q.unwrap_or((cx, cy));
                    (2.0 * cx - px, 2.0 * cy - py, 0)
                };
                let (x, y) = (a[k] + ox, a[k + 1] + oy);
                out.push(PathCmd::QuadTo(f(x1), f(y1), f(x), f(y)));
                last_q = Some((x1, y1));
                last_c = None;
                cx = x;
                cy = y;
            }
            _ => {
                let (x, y) = (a[5] + ox, a[6] + oy);
                arc_to(&mut out, cx, cy, a[0], a[1], a[2], fl[0], fl[1], x, y);
                cx = x;
                cy = y;
                last_c = None;
                last_q = None;
            }
        }
    }
    (out, None)
}

/// Append an SVG elliptical arc as cubic curves (each at most 90 degrees).
#[allow(clippy::too_many_arguments)]
pub(crate) fn arc_to(out: &mut Vec<PathCmd>, x1: f64, y1: f64, rx: f64, ry: f64, phi_deg: f64, fa: bool, fs: bool, x2: f64, y2: f64) {
    if x1 == x2 && y1 == y2 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 {
        out.push(PathCmd::LineTo(f(x2), f(y2)));
        return;
    }
    let (sin, cos) = phi_deg.to_radians().sin_cos();
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let x1p = cos * dx + sin * dy;
    let y1p = -sin * dx + cos * dy;
    let lambda = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den > 0.0 { (num / den).max(0.0).sqrt() } else { 0.0 };
    if fa == fs {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos * cxp - sin * cyp + (x1 + x2) / 2.0;
    let cy = sin * cxp + cos * cyp + (y1 + y2) / 2.0;
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = uy.atan2(ux);
    let mut dtheta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    if !fs && dtheta > 0.0 {
        dtheta -= std::f64::consts::TAU;
    } else if fs && dtheta < 0.0 {
        dtheta += std::f64::consts::TAU;
    }
    let n = ((dtheta.abs() / std::f64::consts::FRAC_PI_2) - 1e-9).ceil().max(1.0) as usize;
    let delta = dtheta / n as f64;
    let t = 4.0 / 3.0 * (delta / 4.0).tan();
    let map = |ux: f64, uy: f64| (cx + rx * ux * cos - ry * uy * sin, cy + rx * ux * sin + ry * uy * cos);
    let mut segs = Vec::with_capacity(n);
    for i in 0..n {
        let a1 = theta1 + delta * i as f64;
        let a2 = a1 + delta;
        let (s1, c1) = a1.sin_cos();
        let (s2, c2) = a2.sin_cos();
        let p1 = map(c1 - t * s1, s1 + t * c1);
        let p2 = map(c2 + t * s2, s2 - t * c2);
        let p3 = if i + 1 == n { (x2, y2) } else { map(c2, s2) };
        segs.push([p1.0, p1.1, p2.0, p2.1, p3.0, p3.1]);
    }
    if segs.iter().flatten().any(|v| !v.is_finite()) {
        out.push(PathCmd::LineTo(f(x2), f(y2)));
        return;
    }
    for s in segs {
        out.push(PathCmd::CubicTo(f(s[0]), f(s[1]), f(s[2]), f(s[3]), f(s[4]), f(s[5])));
    }
}
