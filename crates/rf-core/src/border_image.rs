//! CSS `border-image` and `mask-border`: a picture cut into nine parts
//! (four corners, four edges and the middle) that are drawn over the
//! border area of a box. The corners are stretched; the edges and the
//! middle are stretched or repeated as `-repeat` says.

use crate::effects::{Len, MaskImage, lerp};

/// One side of `-slice`, `-width` or `-outset`: a number, a length or
/// percentage, or `auto`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    /// `-slice`: pixels of the picture. `-width` and `-outset`: times the
    /// border width of that side.
    Number(f32),
    Len(Len),
    /// `-width`: the size of the slice.
    Auto,
}

impl Side {
    fn mix(self, to: Side, t: f32) -> Option<Side> {
        Some(match (self, to) {
            (Side::Number(a), Side::Number(b)) => Side::Number(lerp(a, b, t)),
            (Side::Len(a), Side::Len(b)) => Side::Len(a.mix(b, t)),
            (Side::Auto, Side::Auto) => Side::Auto,
            _ => return None,
        })
    }
}

/// Four sides between `a` and `b`, side by side; `None` when a pair has
/// other kinds (a number and a length).
pub fn mix_sides(a: &[Side; 4], b: &[Side; 4], t: f32) -> Option<[Side; 4]> {
    let v: Option<Vec<Side>> = a.iter().zip(b).map(|(a, b)| a.mix(*b, t)).collect();
    v.and_then(|v| v.try_into().ok())
}

/// One to four sides (numbers, lengths, percentages or `auto`) as top,
/// right, bottom, left; `fill` is left out (for keyframes).
pub fn parse_sides(s: &str) -> Option<[Side; 4]> {
    let v: Option<Vec<Side>> = s.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("fill")).map(|w| side(&w.to_ascii_lowercase(), true, true)).collect();
    four(&v?)
}

/// How the edges and the middle fill their part (`-repeat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Fit {
    /// One piece, made as long as the part.
    #[default]
    Stretch,
    /// Pieces of their own size, from the middle of the part out; the
    /// ones at the ends are cut.
    Repeat,
    /// Whole pieces, made longer or shorter so that they fill the part.
    Round,
    /// Whole pieces, with the room that is left shared out between them.
    Space,
}

impl Fit {
    fn parse(s: &str) -> Option<Fit> {
        Some(match s {
            "stretch" => Fit::Stretch,
            "repeat" => Fit::Repeat,
            "round" => Fit::Round,
            "space" => Fit::Space,
            _ => return None,
        })
    }
}

/// A `border-image` (or a `mask-border`). The sides are top, right,
/// bottom, left.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderImage {
    pub source: MaskImage,
    /// Where the picture is cut, from each edge: numbers (pixels of the
    /// picture) or percentages of its size.
    pub slice: [Side; 4],
    /// `fill`: the middle part is drawn too.
    pub fill: bool,
    /// How wide each edge part is drawn.
    pub width: [Side; 4],
    /// How far the drawing reaches out of the border box.
    pub outset: [Side; 4],
    /// Across, then down.
    pub repeat: (Fit, Fit),
    /// `mask-border-mode: luminance` (for `mask-border` only).
    pub luminance: bool,
}

/// One to four values as top, right, bottom, left.
fn four<T: Copy>(v: &[T]) -> Option<[T; 4]> {
    Some(match *v {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

/// A number, or a length or percentage (`auto` when `auto` is allowed).
fn side(s: &str, auto: bool, percent: bool) -> Option<Side> {
    if s == "auto" {
        return auto.then_some(Side::Auto);
    }
    if let Ok(n) = s.parse::<f32>() {
        return (n.is_finite() && n >= 0.0).then_some(Side::Number(n));
    }
    let l = Len::parse(s)?;
    (l.px >= 0.0 && l.percent >= 0.0 && (percent || l.percent == 0.0)).then_some(Side::Len(l))
}

impl BorderImage {
    /// The value from its longhands (`prefix` is `border-image` or
    /// `mask-border`: the names in errors, and the defaults). An empty
    /// text is the default. `Ok(None)`: no source, so nothing to draw.
    pub fn parse(prefix: &str, source: &str, slice: &str, width: &str, outset: &str, repeat: &str, mode: &str) -> Result<Option<BorderImage>, String> {
        let source = source.trim();
        if source.is_empty() || source.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let Some(source) = MaskImage::parse_as(&format!("{prefix}-source"), source)? else { return Ok(None) };
        let mask = prefix == "mask-border";
        let low = |s: &str| s.trim().to_ascii_lowercase();
        // slice: numbers and percentages, and `fill`
        let slice_text = low(slice);
        let mut fill = false;
        let words: Vec<&str> = slice_text.split_whitespace().filter(|w| if *w == "fill" { fill = true; false } else { true }).collect();
        let slice = if words.is_empty() {
            [if mask { Side::Number(0.0) } else { Side::Len(Len { px: 0.0, percent: 100.0 }) }; 4]
        } else {
            let v: Option<Vec<Side>> = words.iter().map(|w| side(w, false, true).filter(|s| !matches!(s, Side::Len(l) if l.px != 0.0))).collect();
            v.as_deref().and_then(four).ok_or_else(|| format!("{prefix}-slice: '{slice}' is not one to four numbers or percentages, and fill"))?
        };
        let list = |text: &str, name: &str, auto: bool, percent: bool, default: Side| -> Result<[Side; 4], String> {
            let t = low(text);
            if t.is_empty() {
                return Ok([default; 4]);
            }
            let v: Option<Vec<Side>> = t.split_whitespace().map(|w| side(w, auto, percent)).collect();
            v.as_deref().and_then(four).ok_or_else(|| format!("{prefix}-{name}: '{text}' is not one to four numbers or lengths"))
        };
        let width = list(width, "width", true, true, if mask { Side::Auto } else { Side::Number(1.0) })?;
        let outset = list(outset, "outset", false, false, Side::Number(0.0))?;
        let repeat_text = low(repeat);
        let r: Option<Vec<Fit>> = repeat_text.split_whitespace().map(Fit::parse).collect();
        let repeat = match r.as_deref() {
            None | Some([]) if repeat_text.is_empty() => (Fit::Stretch, Fit::Stretch),
            Some([a]) => (*a, *a),
            Some([a, b]) => (*a, *b),
            _ => return Err(format!("{prefix}-repeat: '{repeat}' is not one or two of stretch, repeat, round and space")),
        };
        let luminance = match low(mode).as_str() {
            "" | "alpha" => false,
            "luminance" => true,
            _ => return Err(format!("{prefix}-mode: '{mode}' is not alpha or luminance")),
        };
        Ok(Some(BorderImage { source, slice, fill, width, outset, repeat, luminance }))
    }

    /// Between two values: the sides blend while they have the same
    /// kinds; the source, `fill` and the repeat switch at the middle.
    /// `None` when a side does not blend.
    pub fn mix(&self, to: &BorderImage, t: f32) -> Option<BorderImage> {
        let sides = |a: &[Side; 4], b: &[Side; 4]| mix_sides(a, b, t);
        let base = if t < 0.5 { self } else { to };
        Some(BorderImage { slice: sides(&self.slice, &to.slice)?, width: sides(&self.width, &to.width)?, outset: sides(&self.outset, &to.outset)?, ..base.clone() })
    }
}

/// The parts of a `border-image` drawn over a box, in px.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The border image area: the border box and the outset (x0 y0 x1 y1).
    pub area: [f32; 4],
    /// The size of the picture (for a gradient: the area's size).
    pub image: (f32, f32),
    /// Each part: where it is cut from the picture and where it is drawn
    /// (x0 y0 x1 y1 each), in pieces that are cut to `part`.
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The cut of the picture.
    pub from: [f32; 4],
    /// The part of the area it fills.
    pub part: [f32; 4],
    /// The pieces (each the whole cut, scaled): x0 y0 x1 y1.
    pub pieces: Vec<[f32; 4]>,
}

/// Most pieces of one border image: more are not drawn.
pub const MAX_PIECES: usize = 2048;

/// The pieces along one part of `len` px that starts at `at`, of a
/// tile `tile` px long.
fn tiles(fit: Fit, at: f32, len: f32, tile: f32) -> Vec<(f32, f32)> {
    if len <= 0.0 {
        return Vec::new();
    }
    if fit == Fit::Stretch || tile <= 0.0 || !tile.is_finite() {
        return vec![(at, len)];
    }
    match fit {
        Fit::Repeat => {
            // one piece in the middle, the others out from it
            let first = at + (len - tile) / 2.0;
            let before = ((first - at) / tile).ceil().max(0.0) as i64;
            let count = ((len + 2.0 * tile) / tile).ceil() as i64 + 1;
            (0..count).map(|i| (first + (i - before) as f32 * tile, tile)).filter(|(x, w)| *x < at + len && x + w > at).take(MAX_PIECES).collect()
        }
        Fit::Round => {
            let n = (len / tile).round().max(1.0).min(MAX_PIECES as f32) as usize;
            let t = len / n as f32;
            (0..n).map(|i| (at + i as f32 * t, t)).collect()
        }
        Fit::Space => {
            let n = (len / tile).floor().min(MAX_PIECES as f32) as usize;
            if n == 0 {
                return Vec::new();
            }
            let gap = (len - n as f32 * tile) / (n + 1) as f32;
            (0..n).map(|i| (at + gap + i as f32 * (tile + gap), tile)).collect()
        }
        Fit::Stretch => unreachable!("handled above"),
    }
}

impl BorderImage {
    /// The parts for a border box `width x height` at 0,0 with the border
    /// widths `border` (top, right, bottom, left). `natural`: the size of
    /// the picture, `None` for a gradient (it is as large as the area).
    pub fn plan(&self, width: f32, height: f32, border: [f32; 4], natural: Option<(f32, f32)>) -> Plan {
        let out: [f32; 4] = std::array::from_fn(|i| match self.outset[i] {
            Side::Number(n) => n * border[i],
            Side::Len(l) => l.px,
            Side::Auto => 0.0,
        });
        let area = [-out[3], -out[0], width + out[1], height + out[2]];
        let (aw, ah) = (area[2] - area[0], area[3] - area[1]);
        let (iw, ih) = natural.unwrap_or((aw, ah));
        // the cut, from each edge of the picture
        let along = |i: usize| if i.is_multiple_of(2) { ih } else { iw };
        let cut: [f32; 4] = std::array::from_fn(|i| match self.slice[i] {
            Side::Number(n) => n.min(along(i)),
            Side::Len(l) => l.resolve(along(i)).clamp(0.0, along(i)),
            Side::Auto => 0.0,
        });
        // the width of each edge part
        let area_along = |i: usize| if i.is_multiple_of(2) { ah } else { aw };
        let mut w: [f32; 4] = std::array::from_fn(|i| match self.width[i] {
            Side::Number(n) => n * border[i],
            Side::Len(l) => l.resolve(area_along(i)),
            Side::Auto => cut[i],
        });
        // parts that do not fit are made smaller together
        let k = [(w[1] + w[3], aw), (w[0] + w[2], ah)].iter().filter(|(sum, _)| *sum > 0.0).map(|(sum, room)| room / sum).fold(1.0f32, f32::min);
        if k < 1.0 {
            w.iter_mut().for_each(|v| *v *= k);
        }
        let xs_from = [0.0, cut[3], (iw - cut[1]).max(cut[3]), iw];
        let ys_from = [0.0, cut[0], (ih - cut[2]).max(cut[0]), ih];
        let xs_to = [area[0], area[0] + w[3], area[2] - w[1], area[2]];
        let ys_to = [area[1], area[1] + w[0], area[3] - w[2], area[3]];
        // how much an edge part is scaled across it: the middle takes the
        // scale of the top edge across and of the left edge down
        let scale = |from: f32, to: f32| if from > 0.0 { to / from } else { 0.0 };
        let top_k = scale(cut[0], w[0]);
        let left_k = scale(cut[3], w[3]);
        let mut parts = Vec::new();
        let mut count = 0;
        for row in 0..3 {
            for col in 0..3 {
                if row == 1 && col == 1 && !self.fill {
                    continue;
                }
                let from = [xs_from[col], ys_from[row], xs_from[col + 1], ys_from[row + 1]];
                let part = [xs_to[col], ys_to[row], xs_to[col + 1], ys_to[row + 1]];
                let (fw, fh, pw, ph) = (from[2] - from[0], from[3] - from[1], part[2] - part[0], part[3] - part[1]);
                if fw <= 0.0 || fh <= 0.0 || pw <= 0.0 || ph <= 0.0 {
                    continue;
                }
                // the size of one piece: the corners are stretched
                let (tw, th) = match (col, row) {
                    (1, 1) => (fw * if top_k > 0.0 { top_k } else { ph / fh }, fh * if left_k > 0.0 { left_k } else { pw / fw }),
                    (1, _) => (fw * ph / fh, ph),
                    (_, 1) => (pw, fh * pw / fw),
                    _ => (pw, ph),
                };
                let across = if col == 1 { tiles(self.repeat.0, part[0], pw, tw) } else { vec![(part[0], pw)] };
                let down = if row == 1 { tiles(self.repeat.1, part[1], ph, th) } else { vec![(part[1], ph)] };
                let mut pieces = Vec::with_capacity(across.len() * down.len());
                for (y, h) in &down {
                    for (x, w) in &across {
                        if count < MAX_PIECES {
                            pieces.push([*x, *y, x + w, y + h]);
                            count += 1;
                        }
                    }
                }
                parts.push(Part { from, part, pieces });
            }
        }
        Plan { area, image: (iw, ih), parts }
    }
}
