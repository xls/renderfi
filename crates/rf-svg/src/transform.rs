//! 2D affine matrices `[a b c d e f]` (x' = a x + c y + e, y' = b x + d y + f).

use crate::num::Scanner;

pub(crate) type M = [f64; 6];
pub(crate) const IDENTITY: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a * b`: apply `b` first, then `a`.
pub(crate) fn mul(a: M, b: M) -> M {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub(crate) fn translate(x: f64, y: f64) -> M {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

pub(crate) fn scale(x: f64, y: f64) -> M {
    [x, 0.0, 0.0, y, 0.0, 0.0]
}

pub(crate) fn invert(m: M) -> Option<M> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-14 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

pub(crate) fn to_f32(m: M) -> [f32; 6] {
    m.map(|v| v.clamp(-1e30, 1e30) as f32)
}

/// Parse an SVG transform list. Err carries a message.
pub(crate) fn parse(s: &str) -> Result<M, String> {
    let mut sc = Scanner::new(s);
    let mut total = IDENTITY;
    loop {
        sc.skip_sep();
        if sc.eof() {
            return Ok(total);
        }
        let start = sc.pos;
        while matches!(sc.peek(), Some(c) if c.is_ascii_alphabetic()) {
            sc.pos += 1;
        }
        let name = &s[start..sc.pos];
        sc.skip_ws();
        if sc.peek() != Some(b'(') {
            return Err(format!("expected '(' after transform '{name}'"));
        }
        sc.pos += 1;
        let mut args: Vec<f64> = Vec::new();
        loop {
            sc.skip_ws();
            if sc.peek() == Some(b')') {
                sc.pos += 1;
                break;
            }
            match sc.number() {
                Some(v) if args.len() < 6 => {
                    // CSS `transform` writes units: px, deg, rad, turn
                    let u = sc.pos;
                    while matches!(sc.peek(), Some(c) if c.is_ascii_alphabetic()) {
                        sc.pos += 1;
                    }
                    args.push(match &s[u..sc.pos] {
                        "" | "px" | "deg" => v,
                        "rad" => v.to_degrees(),
                        "turn" => v * 360.0,
                        _ => return Err("bad transform unit".into()),
                    });
                }
                _ => return Err("bad transform argument".into()),
            }
            sc.skip_sep();
        }
        let m = match (name, args.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => [a, b, c, d, e, f],
            ("translate", &[x]) => translate(x, 0.0),
            ("translate", &[x, y]) => translate(x, y),
            ("translateX", &[x]) => translate(x, 0.0),
            ("translateY", &[y]) => translate(0.0, y),
            ("scaleX", &[x]) => scale(x, 1.0),
            ("scaleY", &[y]) => scale(1.0, y),
            ("scale", &[x]) => scale(x, x),
            ("scale", &[x, y]) => scale(x, y),
            ("rotate", &[a]) => rotate(a),
            ("rotate", &[a, cx, cy]) => mul(translate(cx, cy), mul(rotate(a), translate(-cx, -cy))),
            ("skewX", &[a]) | ("skew", &[a]) => [1.0, 0.0, a.to_radians().tan(), 1.0, 0.0, 0.0],
            // (CSS `skew(ax, ay)`)
            ("skew", &[a, b]) => [1.0, b.to_radians().tan(), a.to_radians().tan(), 1.0, 0.0, 0.0],
            ("skewY", &[a]) => [1.0, a.to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => return Err(format!("invalid transform '{name}'")),
        };
        total = mul(total, m);
    }
}

fn rotate(deg: f64) -> M {
    let (s, c) = deg.to_radians().sin_cos();
    [c, s, -s, c, 0.0, 0.0]
}
