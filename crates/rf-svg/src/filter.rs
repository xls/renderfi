//! Filters: an SVG `<filter>` (or a CSS filter list) turned into the few
//! steps the renderer has: blur, colour matrix and drop shadow on the
//! picture of a group.
//!
//! The primitives are evaluated with symbols instead of pixels. A result is
//! the source picture with steps on it, the source's alpha in one colour
//! (moved and blurred: a shadow), a flood of one colour, or a stack of
//! these. The final stack becomes passes: a pass draws the content once
//! with its own steps. The common cases need one pass: a blur, a colour
//! change, or a shadow under the source (one `DropShadow` step).
//!
//! What works: `feGaussianBlur`, `feOffset`, `feFlood`, `feColorMatrix`,
//! `feComponentTransfer` (linear functions), `feComposite` (`over`, and
//! `in` / `out` for the usual shadow graphs), `feMerge`, `feBlend` (as
//! `normal`), `feDropShadow`, and the CSS functions `blur()`,
//! `drop-shadow()`, `grayscale()`, `saturate()`, `hue-rotate()`,
//! `invert()`, `brightness()`, `contrast()` and `opacity()`. Other
//! primitives pass their input on unchanged; a result that cannot be
//! written as passes (an inner shadow) is left out.

use crate::FilterOp;
use crate::build::{Builder, scale_of};
use crate::color::{Col, parse_color};
use crate::num::{length, parse_number};
use crate::style::{get, parse_opacity, props, url_id};
use crate::transform::M;
use crate::xml::Element;

/// One copy of the content, drawn with its own steps, bottom first.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Pass {
    /// The content moved by `(dx, dy)` with steps on it.
    Source { dx: f32, dy: f32, ops: Vec<FilterOp> },
    /// The content's alpha in `color`, moved and blurred.
    Shadow { dx: f32, dy: f32, blur: f32, color: u32 },
    /// A rectangle of one colour (viewport coordinates).
    Flood { rect: [f32; 4], color: u32 },
}

/// A colour as straight `[r, g, b, a]`, 0 to 1.
type Rgba = [f64; 4];

#[derive(Clone, Debug)]
enum V {
    Empty,
    Src { dx: f64, dy: f64, ops: Vec<FilterOp> },
    Alpha { dx: f64, dy: f64, blur: f64, color: Rgba },
    Flood(Rgba),
    /// Bottom first.
    Stack(Vec<V>),
    /// Cannot be written as passes.
    Unknown,
}

/// The colour matrix that paints everything in `color` (straight 0xAARRGGBB),
/// keeping the alpha shape: the step of a shadow pass.
pub(crate) fn colorize(color: u32) -> [f32; 20] {
    let c = |s: u32| ((color >> s) & 0xff) as f32 / 255.0;
    [0.0, 0.0, 0.0, 0.0, c(16), 0.0, 0.0, 0.0, 0.0, c(8), 0.0, 0.0, 0.0, 0.0, c(0), 0.0, 0.0, 0.0, c(24), 0.0]
}

fn pack(c: Rgba) -> u32 {
    crate::color::pack(c[0] * 255.0, c[1] * 255.0, c[2] * 255.0, c[3])
}

fn unpack(c: u32) -> Rgba {
    let f = |s: u32| ((c >> s) & 0xff) as f64 / 255.0;
    [f(16), f(8), f(0), f(24)]
}

/// A 4 x 5 matrix on one straight colour, cut to 0..1.
fn apply_matrix(m: &[f32; 20], c: Rgba) -> Rgba {
    std::array::from_fn(|r| {
        let row = &m[r * 5..r * 5 + 5];
        (row[0] as f64 * c[0] + row[1] as f64 * c[1] + row[2] as f64 * c[2] + row[3] as f64 * c[3] + row[4] as f64).clamp(0.0, 1.0)
    })
}

const IDENTITY: [f32; 20] = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// Numbers in a list (`1 0 0, 0.5`).
fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|t| !t.is_empty()).map_while(parse_number).collect()
}

struct Ctx {
    m: M,
    /// User space lengths to viewport lengths.
    scale: f64,
    /// `primitiveUnits="objectBoundingBox"`: the box size, else (1, 1).
    unit: (f64, f64),
    had_unknown: bool,
}

impl Ctx {
    fn offset(&self, dx: f64, dy: f64) -> (f64, f64) {
        let (dx, dy) = (dx * self.unit.0, dy * self.unit.1);
        (self.m[0] * dx + self.m[2] * dy, self.m[1] * dx + self.m[3] * dy)
    }
    fn sigma(&self, s: &str) -> f64 {
        let n = numbers(s);
        let (sx, sy) = match n.as_slice() {
            [a] => (*a, *a),
            [a, b, ..] => (*a, *b),
            [] => (0.0, 0.0),
        };
        if sx < 0.0 || sy < 0.0 {
            return 0.0;
        }
        // the renderer blurs the same in both directions: the mean
        (sx * self.unit.0 + sy * self.unit.1) / 2.0 * self.scale
    }
}

fn blur(v: V, s: f64) -> V {
    if s <= 0.0 {
        return v;
    }
    match v {
        V::Src { dx, dy, mut ops } => {
            match ops.last_mut() {
                Some(FilterOp::Blur(b)) => *b = ((*b as f64).powi(2) + s * s).sqrt() as f32,
                _ => ops.push(FilterOp::Blur(s as f32)),
            }
            V::Src { dx, dy, ops }
        }
        V::Alpha { dx, dy, blur, color } => V::Alpha { dx, dy, blur: (blur * blur + s * s).sqrt(), color },
        V::Stack(list) => V::Stack(list.into_iter().map(|v| self::blur(v, s)).collect()),
        other => other,
    }
}

fn offset(v: V, ox: f64, oy: f64) -> V {
    match v {
        V::Src { dx, dy, ops } => V::Src { dx: dx + ox, dy: dy + oy, ops },
        V::Alpha { dx, dy, blur, color } => V::Alpha { dx: dx + ox, dy: dy + oy, blur, color },
        V::Stack(list) => V::Stack(list.into_iter().map(|v| offset(v, ox, oy)).collect()),
        other => other,
    }
}

fn matrix(v: V, op: FilterOp) -> V {
    match v {
        V::Src { dx, dy, mut ops } => {
            ops.push(op);
            V::Src { dx, dy, ops }
        }
        V::Alpha { dx, dy, blur, color } => {
            let FilterOp::Matrix(m) = op else { return V::Alpha { dx, dy, blur, color } };
            // the colour is the same everywhere; the alpha is the colour's
            // alpha times the source's: keep that shape
            let rgb = apply_matrix(&m, [color[0], color[1], color[2], color[3]]);
            let base = m[15] as f64 * color[0] + m[16] as f64 * color[1] + m[17] as f64 * color[2] + m[19] as f64;
            if base.abs() > 1e-3 {
                // the alpha does not follow the source: a flood
                return V::Flood([rgb[0], rgb[1], rgb[2], (base + m[18] as f64 * color[3]).clamp(0.0, 1.0)]);
            }
            let a = (m[18] as f64 * color[3]).clamp(0.0, 1.0);
            V::Alpha { dx, dy, blur, color: [rgb[0], rgb[1], rgb[2], a] }
        }
        V::Flood(c) => match op {
            FilterOp::Matrix(m) => V::Flood(apply_matrix(&m, c)),
            _ => V::Flood(c),
        },
        V::Stack(list) => V::Stack(list.into_iter().map(|v| matrix(v, op)).collect()),
        other => other,
    }
}

/// The source's alpha (of a result) as a shadow: moved, blurred, coloured.
fn alpha_of(v: &V) -> V {
    match v {
        V::Src { dx, dy, ops } => {
            let b = ops.iter().map(|o| if let FilterOp::Blur(b) = o { *b as f64 } else { 0.0 }).fold(0.0f64, |a, b| (a * a + b * b).sqrt());
            V::Alpha { dx: *dx, dy: *dy, blur: b, color: [0.0, 0.0, 0.0, 1.0] }
        }
        V::Alpha { dx, dy, blur, color } => V::Alpha { dx: *dx, dy: *dy, blur: *blur, color: [0.0, 0.0, 0.0, color[3]] },
        V::Flood(c) => V::Flood([0.0, 0.0, 0.0, c[3]]),
        V::Stack(list) => V::Stack(list.iter().map(alpha_of).collect()),
        other => other.clone(),
    }
}

/// Is `v` the plain source shape (no move, no blur)?
fn plain_source(v: &V) -> bool {
    match v {
        V::Src { dx, dy, ops } => *dx == 0.0 && *dy == 0.0 && !ops.iter().any(|o| matches!(o, FilterOp::Blur(_) | FilterOp::DropShadow { .. })),
        V::Alpha { dx, dy, blur, .. } => *dx == 0.0 && *dy == 0.0 && *blur == 0.0,
        _ => false,
    }
}

fn composite(op: &str, a: V, b: V, ctx: &mut Ctx, el: &Element) -> V {
    match op {
        "in" => match (&a, &b) {
            (V::Flood(c), V::Alpha { dx, dy, blur, color }) => V::Alpha { dx: *dx, dy: *dy, blur: *blur, color: [c[0], c[1], c[2], c[3] * color[3]] },
            (V::Alpha { dx, dy, blur, color }, V::Flood(c)) => V::Alpha { dx: *dx, dy: *dy, blur: *blur, color: [color[0], color[1], color[2], color[3] * c[3]] },
            (V::Src { .. } | V::Alpha { .. }, _) if plain_source(&b) && plain_source(&a) => a,
            // a flood in the shadows of several layers (a second drop shadow)
            (V::Flood(_), V::Stack(list)) => V::Stack(list.iter().map(|x| composite("in", a.clone(), x.clone(), ctx, el)).collect()),
            (_, V::Empty) => V::Empty,
            _ => {
                ctx.had_unknown = true;
                V::Unknown
            }
        },
        // a shadow cut out where the shape is: under the shape it does
        // not show anyway
        "out" => match (&a, &b) {
            (V::Alpha { .. } | V::Src { .. }, _) if plain_source(&b) && !plain_source(&a) => a,
            (_, V::Empty) => a,
            _ => {
                ctx.had_unknown = true;
                V::Unknown
            }
        },
        "atop" => b,
        "arithmetic" => {
            let k = |n: &str| el.attr(n).and_then(parse_number).unwrap_or(0.0);
            match (k("k1"), k("k2"), k("k3"), k("k4")) {
                (0.0, 1.0, 0.0, 0.0) => a,
                (0.0, 0.0, 1.0, 0.0) => b,
                _ => {
                    ctx.had_unknown = true;
                    V::Unknown
                }
            }
        }
        "xor" => {
            ctx.had_unknown = true;
            V::Unknown
        }
        _ => V::Stack(vec![b, a]),
    }
}

/// The steps of a CSS filter list (`blur(2px) saturate(0.5)`), or `None`
/// when a function is unknown.
fn css_functions(s: &str, ctx: &Ctx) -> Option<Vec<FilterOp>> {
    let mut ops = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        // the matching `)`: a colour inside has its own
        let mut depth = 0usize;
        let close = rest.bytes().enumerate().skip(open).find_map(|(i, b)| {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
            None
        })?;
        let name = rest[..open].trim().to_ascii_lowercase();
        let arg = rest[open + 1..close].trim();
        rest = rest[close + 1..].trim_start();
        let amount = || -> Option<f64> {
            if arg.is_empty() {
                return Some(1.0);
            }
            match arg.strip_suffix('%') {
                Some(p) => parse_number(p).map(|v| v / 100.0),
                None => parse_number(arg),
            }
        };
        let diag = |v: f64| -> [f32; 20] {
            let v = v as f32;
            [v, 0.0, 0.0, 0.0, 0.0, 0.0, v, 0.0, 0.0, 0.0, 0.0, 0.0, v, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        };
        ops.push(match name.as_str() {
            "blur" => FilterOp::Blur((length(if arg.is_empty() { "0" } else { arg }, 0.0)? * ctx.scale) as f32),
            "grayscale" => FilterOp::Saturate((1.0 - amount()?.clamp(0.0, 1.0)) as f32),
            "saturate" => FilterOp::Saturate(amount()?.max(0.0) as f32),
            "hue-rotate" => {
                let deg = match arg.strip_suffix("deg") {
                    Some(d) => parse_number(d)?,
                    None => match arg.strip_suffix("turn") {
                        Some(t) => parse_number(t)? * 360.0,
                        None => match arg.strip_suffix("rad") {
                            Some(r) => parse_number(r)?.to_degrees(),
                            None => parse_number(if arg.is_empty() { "0" } else { arg })?,
                        },
                    },
                };
                FilterOp::HueRotate(deg as f32)
            }
            "brightness" => FilterOp::Matrix(diag(amount()?.max(0.0))),
            "contrast" => {
                let v = amount()?.max(0.0);
                let mut m = diag(v);
                for row in 0..3 {
                    m[row * 5 + 4] = (0.5 - 0.5 * v) as f32;
                }
                FilterOp::Matrix(m)
            }
            "invert" => {
                let a = amount()?.clamp(0.0, 1.0);
                let mut m = diag(1.0 - 2.0 * a);
                for row in 0..3 {
                    m[row * 5 + 4] = a as f32;
                }
                FilterOp::Matrix(m)
            }
            "opacity" => {
                let mut m = IDENTITY;
                m[18] = amount()?.clamp(0.0, 1.0) as f32;
                FilterOp::Matrix(m)
            }
            "drop-shadow" => {
                // lengths first, a colour anywhere
                let mut lens = Vec::new();
                let mut color = 0xff00_0000;
                let mut toks = arg.split_ascii_whitespace().peekable();
                while let Some(t) = toks.next() {
                    if let Some(l) = length(t, 0.0) {
                        lens.push(l);
                    } else {
                        // a colour may have spaces inside parentheses
                        let mut c = t.to_string();
                        while c.contains('(') && !c.contains(')') {
                            match toks.next() {
                                Some(n) => {
                                    c.push(' ');
                                    c.push_str(n);
                                }
                                None => break,
                            }
                        }
                        if let Some(Col::Rgba(v)) = parse_color(&c) {
                            color = v;
                        }
                    }
                }
                if lens.len() < 2 {
                    return None;
                }
                let (dx, dy) = ctx.offset(lens[0], lens[1]);
                // CSS gives the blur radius: the deviation is half of it
                let blur = lens.get(2).copied().unwrap_or(0.0) / 2.0 * ctx.scale;
                FilterOp::DropShadow { dx: dx as f32, dy: dy as f32, blur: blur as f32, color }
            }
            _ => return None,
        });
    }
    Some(ops)
}

/// Compile the `filter` property of an element whose user space `m` maps
/// to the viewport. `bb` is the element's box in its user space. `None`
/// when there is nothing to do or the filter is not understood (the
/// content is drawn unfiltered).
pub(crate) fn compile(b: &Builder, value: &str, m: M, bb: Option<[f64; 4]>) -> Option<Vec<Pass>> {
    let mut ctx = Ctx { m, scale: scale_of(&m), unit: (1.0, 1.0), had_unknown: false };
    let Some(id) = url_id(value) else {
        let ops = css_functions(value, &ctx)?;
        return (!ops.is_empty()).then(|| vec![Pass::Source { dx: 0.0, dy: 0.0, ops }]);
    };
    let el = b.ids.get(id).copied().filter(|e| e.name == "filter")?;
    if el.attr("primitiveUnits").map(str::trim) == Some("objectBoundingBox") {
        let [_, _, w, h] = bb?;
        ctx.unit = (w, h);
    }
    let mut results: Vec<(String, V)> = Vec::new();
    let mut last = V::Src { dx: 0.0, dy: 0.0, ops: Vec::new() };
    let source = V::Src { dx: 0.0, dy: 0.0, ops: Vec::new() };
    for (i, prim) in el.children.iter().filter(|c| c.name.starts_with("fe")).enumerate() {
        if i >= 64 {
            break;
        }
        let input = |name: &str, last: &V| -> V {
            match prim.attr(name).map(str::trim) {
                None | Some("") => last.clone(),
                Some("SourceGraphic") => source.clone(),
                Some("SourceAlpha") => V::Alpha { dx: 0.0, dy: 0.0, blur: 0.0, color: [0.0, 0.0, 0.0, 1.0] },
                Some(r) => results.iter().rev().find(|(n, _)| n == r).map_or(V::Empty, |(_, v)| v.clone()),
            }
        };
        let p = props(prim);
        let flood = || {
            let c = match get(&p, "flood-color").and_then(parse_color) {
                Some(Col::Rgba(c)) => unpack(c),
                _ => [0.0, 0.0, 0.0, 1.0],
            };
            let o = get(&p, "flood-opacity").and_then(parse_opacity).unwrap_or(1.0);
            [c[0], c[1], c[2], c[3] * o]
        };
        let num = |n: &str, def: f64| prim.attr(n).and_then(parse_number).unwrap_or(def);
        let a = input("in", &last);
        let out = match prim.name.as_str() {
            "feGaussianBlur" => blur(a, ctx.sigma(prim.attr("stdDeviation").unwrap_or("0"))),
            "feOffset" => {
                let (dx, dy) = ctx.offset(num("dx", 0.0), num("dy", 0.0));
                offset(a, dx, dy)
            }
            "feFlood" => V::Flood(flood()),
            "feColorMatrix" => {
                let vals = numbers(prim.attr("values").unwrap_or(""));
                let op = match prim.attr("type").map(str::trim).unwrap_or("matrix") {
                    "saturate" => Some(FilterOp::Saturate(vals.first().copied().unwrap_or(1.0) as f32)),
                    "hueRotate" => Some(FilterOp::HueRotate(vals.first().copied().unwrap_or(0.0) as f32)),
                    "luminanceToAlpha" => {
                        Some(FilterOp::Matrix([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.2125, 0.7154, 0.0721, 0.0, 0.0]))
                    }
                    _ if vals.len() == 20 => {
                        let m: [f32; 20] = std::array::from_fn(|i| vals[i] as f32);
                        (m != IDENTITY).then_some(FilterOp::Matrix(m))
                    }
                    _ => None,
                };
                match op {
                    Some(op) => matrix(a, op),
                    None => a,
                }
            }
            "feComponentTransfer" => {
                // linear functions only: slope and intercept per channel
                let mut m = IDENTITY;
                for f in &prim.children {
                    let row = match f.name.as_str() {
                        "feFuncR" => 0,
                        "feFuncG" => 1,
                        "feFuncB" => 2,
                        "feFuncA" => 3,
                        _ => continue,
                    };
                    if f.attr("type").map(str::trim) == Some("linear") {
                        m[row * 5 + row] = f.attr("slope").and_then(parse_number).unwrap_or(1.0) as f32;
                        m[row * 5 + 4] = f.attr("intercept").and_then(parse_number).unwrap_or(0.0) as f32;
                    }
                }
                if m == IDENTITY { a } else { matrix(a, FilterOp::Matrix(m)) }
            }
            "feComposite" => {
                let b2 = input("in2", &last);
                composite(prim.attr("operator").map(str::trim).unwrap_or("over"), a, b2, &mut ctx, prim)
            }
            "feBlend" => V::Stack(vec![input("in2", &last), a]),
            "feMerge" => {
                let mut list = Vec::new();
                for n in prim.children.iter().filter(|c| c.name == "feMergeNode") {
                    list.push(match n.attr("in").map(str::trim) {
                        None | Some("") => last.clone(),
                        Some("SourceGraphic") => source.clone(),
                        Some("SourceAlpha") => V::Alpha { dx: 0.0, dy: 0.0, blur: 0.0, color: [0.0, 0.0, 0.0, 1.0] },
                        Some(r) => results.iter().rev().find(|(name, _)| name == r).map_or(V::Empty, |(_, v)| v.clone()),
                    });
                }
                V::Stack(list)
            }
            "feDropShadow" => {
                let (dx, dy) = ctx.offset(num("dx", 2.0), num("dy", 2.0));
                let s = ctx.sigma(prim.attr("stdDeviation").unwrap_or("2"));
                let shadow = offset(blur(alpha_of(&a), s), dx, dy);
                let shadow = composite("in", V::Flood(flood()), shadow, &mut ctx, prim);
                V::Stack(vec![shadow, a])
            }
            "feImage" | "feTurbulence" | "feTile" => {
                ctx.had_unknown = true;
                V::Unknown
            }
            // feMorphology, feConvolveMatrix, lighting, feDisplacementMap:
            // the input as it is
            _ => a,
        };
        if let Some(r) = prim.attr("result").map(str::trim).filter(|r| !r.is_empty()) {
            results.push((r.to_string(), out.clone()));
        }
        last = out;
    }
    // the stack, bottom first, without what draws nothing
    let mut leaves = Vec::new();
    fn flatten(v: V, out: &mut Vec<V>) {
        match v {
            V::Stack(list) => list.into_iter().for_each(|v| flatten(v, out)),
            V::Empty | V::Unknown => {}
            V::Flood(c) if c[3] <= 0.0 => {}
            V::Alpha { color, .. } if color[3] <= 0.0 => {}
            v => out.push(v),
        }
    }
    flatten(last, &mut leaves);
    let mut passes: Vec<Pass> = Vec::new();
    for v in leaves {
        match v {
            V::Src { dx, dy, ops } => passes.push(Pass::Source { dx: dx as f32, dy: dy as f32, ops }),
            V::Alpha { dx, dy, blur, color } => passes.push(Pass::Shadow { dx: dx as f32, dy: dy as f32, blur: blur as f32, color: pack(color) }),
            V::Flood(c) => {
                // the filter region: -10% around the box by default
                let Some([x, y, w, h]) = bb else { continue };
                let f = |n: &str, d: f64| el.attr(n).and_then(|v| v.trim().strip_suffix('%').and_then(parse_number).map(|p| p / 100.0).or_else(|| parse_number(v))).unwrap_or(d);
                let r = if el.attr("filterUnits").map(str::trim) == Some("userSpaceOnUse") {
                    let l = |n: &str, d: f64| el.attr(n).and_then(|v| length(v, b.vw)).unwrap_or(d);
                    [l("x", x - 0.1 * w), l("y", y - 0.1 * h), l("width", 1.2 * w), l("height", 1.2 * h)]
                } else {
                    [x + f("x", -0.1) * w, y + f("y", -0.1) * h, f("width", 1.2) * w, f("height", 1.2) * h]
                };
                if m[1] != 0.0 || m[2] != 0.0 {
                    continue;
                }
                let (x0, y0) = (m[0] * r[0] + m[4], m[3] * r[1] + m[5]);
                let (x1, y1) = (m[0] * (r[0] + r[2]) + m[4], m[3] * (r[1] + r[3]) + m[5]);
                let rect = [x0.min(x1) as f32, y0.min(y1) as f32, (x1 - x0).abs() as f32, (y1 - y0).abs() as f32];
                passes.push(Pass::Flood { rect, color: pack(c) });
            }
            _ => {}
        }
    }
    // a part we cannot draw (an inner shadow) must not hide the content
    if ctx.had_unknown && !passes.iter().any(|p| matches!(p, Pass::Source { .. })) {
        passes.push(Pass::Source { dx: 0.0, dy: 0.0, ops: Vec::new() });
    }
    Some(passes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes(filter: &str) -> Vec<Pass> {
        let src = format!(r#"<svg width="10" height="10"><defs><filter id="f">{filter}</filter></defs><rect width="10" height="10"/></svg>"#);
        let root = crate::xml::parse(&src).unwrap();
        let mut ids = std::collections::HashMap::new();
        fn collect<'a>(e: &'a Element, ids: &mut std::collections::HashMap<String, &'a Element>) {
            if let Some(id) = e.attr("id") {
                ids.insert(id.to_string(), e);
            }
            e.children.iter().for_each(|c| collect(c, ids));
        }
        collect(&root, &mut ids);
        let b = Builder::for_tests(ids);
        compile(&b, "url(#f)", crate::transform::IDENTITY, Some([0.0, 0.0, 10.0, 10.0])).unwrap()
    }

    #[test]
    fn blur_alone_is_one_step() {
        assert_eq!(passes(r#"<feGaussianBlur stdDeviation="3"/>"#), vec![Pass::Source { dx: 0.0, dy: 0.0, ops: vec![FilterOp::Blur(3.0)] }]);
    }

    #[test]
    fn the_classic_shadow_graph_is_a_shadow_under_the_source() {
        let p = passes(
            r#"<feGaussianBlur in="SourceAlpha" stdDeviation="2"/><feOffset dx="1" dy="3" result="o"/>
            <feFlood flood-color="red" flood-opacity="0.5"/><feComposite in2="o" operator="in"/>
            <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>"#,
        );
        assert_eq!(p, vec![Pass::Shadow { dx: 1.0, dy: 3.0, blur: 2.0, color: 0x80ff_0000 }, Pass::Source { dx: 0.0, dy: 0.0, ops: vec![] }]);
    }

    #[test]
    fn figma_drop_shadow_is_understood() {
        let p = passes(
            r#"<feFlood flood-opacity="0" result="BackgroundImageFix"/>
            <feColorMatrix in="SourceAlpha" type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0" result="hardAlpha"/>
            <feOffset dy="4"/><feGaussianBlur stdDeviation="2"/><feComposite in2="hardAlpha" operator="out"/>
            <feColorMatrix type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0.25 0"/>
            <feBlend mode="normal" in2="BackgroundImageFix" result="effect1_dropShadow"/>
            <feBlend mode="normal" in="SourceGraphic" in2="effect1_dropShadow" result="shape"/>"#,
        );
        assert_eq!(p, vec![Pass::Shadow { dx: 0.0, dy: 4.0, blur: 2.0, color: 0x4000_0000 }, Pass::Source { dx: 0.0, dy: 0.0, ops: vec![] }]);
    }

    #[test]
    fn fe_drop_shadow_and_colour_matrices() {
        let p = passes(r#"<feDropShadow dx="2" dy="2" stdDeviation="1" flood-color="blue"/>"#);
        assert_eq!(p, vec![Pass::Shadow { dx: 2.0, dy: 2.0, blur: 1.0, color: 0xff00_00ff }, Pass::Source { dx: 0.0, dy: 0.0, ops: vec![] }]);
        let p = passes(r#"<feColorMatrix type="saturate" values="0"/>"#);
        assert_eq!(p, vec![Pass::Source { dx: 0.0, dy: 0.0, ops: vec![FilterOp::Saturate(0.0)] }]);
    }

    #[test]
    fn an_inner_shadow_keeps_the_content() {
        let p = passes(
            r#"<feColorMatrix in="SourceAlpha" type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0" result="hardAlpha"/>
            <feOffset dy="4"/><feGaussianBlur stdDeviation="2"/><feComposite in2="hardAlpha" operator="arithmetic" k2="-1" k3="1"/>"#,
        );
        assert_eq!(p, vec![Pass::Source { dx: 0.0, dy: 0.0, ops: vec![] }]);
    }

    #[test]
    fn css_filter_functions() {
        let ctx = Ctx { m: crate::transform::IDENTITY, scale: 2.0, unit: (1.0, 1.0), had_unknown: false };
        let ops = css_functions("blur(2px) grayscale(100%) drop-shadow(1px 2px 4px rgb(0, 0, 0))", &ctx).unwrap();
        assert_eq!(ops[0], FilterOp::Blur(4.0));
        assert_eq!(ops[1], FilterOp::Saturate(0.0));
        assert_eq!(ops[2], FilterOp::DropShadow { dx: 1.0, dy: 2.0, blur: 4.0, color: 0xff00_0000 });
        assert!(css_functions("sepia(1) nonsense(", &ctx).is_none());
    }
}
