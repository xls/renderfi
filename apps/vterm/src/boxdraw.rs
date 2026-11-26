//! Box drawing, block elements, Powerline symbols and braille, drawn as
//! shapes that fill the cell exactly instead of font glyphs (as kitty,
//! wezterm and ghostty do), so lines join with no gaps between cells and
//! rows at any cell size and scale.
//!
//! Every edge is snapped to device pixels: a cell spans
//! `round((origin + col * cell_w) * scale)` to the same for `col + 1`, so
//! neighbours share their edges exactly; a line is centred in the cell with
//! a whole number of device pixels. Heavy lines are twice as thick as light
//! ones. Straight lines and blocks are filled rectangles (no antialiasing
//! seams); arcs, diagonals and Powerline triangles are paths.
//!
//! Underlines (single, double, curly, dotted, dashed) and strikethrough
//! are drawn here too, snapped the same way, in their own color.

use renderfi::canvas::Drawing;
use rf_term::UnderlineStyle;

/// A line under or through cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Underline(UnderlineStyle),
    Strike,
}

/// A line over `cells` cells from column `col`, in `color`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineRun {
    pub col: usize,
    pub cells: usize,
    pub color: u32,
    pub kind: LineKind,
}

/// True for characters this module draws.
pub fn is_drawn(c: char) -> bool {
    matches!(c as u32, 0x2500..=0x259F | 0x2800..=0x28FF | 0xE0B0..=0xE0BF)
}

/// Where the row is and how big its cells are.
#[derive(Clone, Copy, Debug)]
pub struct RowGeometry {
    /// The row's top left corner in the window, logical pixels.
    pub origin: (f32, f32),
    pub cell_w: f32,
    pub cell_h: f32,
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// A light line, device pixels (heavy is twice that).
    pub light: f32,
    /// The text's baseline from the row's top, logical pixels.
    pub baseline: f32,
}

/// Arms of a box drawing character: left, right, up, down; 0 none,
/// 1 light, 2 heavy, 3 double. Written as decimal digits LRUD; 0 for the
/// characters drawn another way (dashes, arcs, diagonals).
const ARMS: [u16; 128] = [
    1100, 2200, 11, 22, 0, 0, 0, 0, 0, 0, 0, 0, 101, 201, 102, 202, // 2500
    1001, 2001, 1002, 2002, 110, 210, 120, 220, 1010, 2010, 1020, 2020, 111, 211, 121, 112, // 2510
    122, 221, 212, 222, 1011, 2011, 1021, 1012, 1022, 2021, 2012, 2022, 1101, 2101, 1201, 2201, // 2520
    1102, 2102, 1202, 2202, 1110, 2110, 1210, 2210, 1120, 2120, 1220, 2220, 1111, 2111, 1211, 2211, // 2530
    1121, 1112, 1122, 2121, 1221, 2112, 1212, 2221, 2212, 2122, 1222, 2222, 0, 0, 0, 0, // 2540
    3300, 33, 301, 103, 303, 3001, 1003, 3003, 310, 130, 330, 3010, 1030, 3030, 311, 133, // 2550
    333, 3011, 1033, 3033, 3301, 1103, 3303, 3310, 1130, 3330, 3311, 1133, 3333, 0, 0, 0, // 2560
    0, 0, 0, 0, 1000, 10, 100, 1, 2000, 20, 200, 2, 1200, 12, 2100, 21, // 2570
];

/// Dashed lines: (character offset, horizontal, heavy, dashes).
const DASHES: [(u32, bool, bool, u32); 12] = [
    (0x04, true, false, 3),
    (0x05, true, true, 3),
    (0x06, false, false, 3),
    (0x07, false, true, 3),
    (0x08, true, false, 4),
    (0x09, true, true, 4),
    (0x0A, false, false, 4),
    (0x0B, false, true, 4),
    (0x4C, true, false, 2),
    (0x4D, true, true, 2),
    (0x4E, false, false, 2),
    (0x4F, false, true, 2),
];

/// One cell in device pixels.
#[derive(Clone, Copy)]
struct Cell {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
}

/// Shapes by color, then turned into a drawing.
#[derive(Default)]
struct Shapes {
    /// Filled shapes per color (straight alpha 0xAARRGGBB), device pixels.
    fills: Vec<(u32, Vec<Shape>)>,
    /// Stroked paths: color, width, path.
    strokes: Vec<(u32, f32, Vec<Shape>)>,
}

enum Shape {
    Rect(f32, f32, f32, f32),
    /// A closed polygon, or an open polyline when stroked.
    Poly(Vec<(f32, f32)>),
    /// Move, then cubic curves: start, then (c1, c2, end) triples.
    Curve((f32, f32), Vec<[(f32, f32); 3]>),
}

impl Shapes {
    fn fill(&mut self, color: u32, s: Shape) {
        match self.fills.iter_mut().find(|(c, _)| *c == color) {
            Some((_, v)) => v.push(s),
            None => self.fills.push((color, vec![s])),
        }
    }
    fn rect(&mut self, color: u32, x0: f32, y0: f32, x1: f32, y1: f32) {
        if x1 > x0 && y1 > y0 {
            self.fill(color, Shape::Rect(x0, y0, x1, y1));
        }
    }
    fn stroke(&mut self, color: u32, width: f32, s: Shape) {
        self.strokes.push((color, width, vec![s]));
    }
}

/// Draw the cells of one row: (column, character, color) for each drawn
/// character, and the lines. Coordinates in `d` are logical pixels from
/// the row's corner.
pub fn draw_row(d: &mut Drawing, cells: &[(usize, char, u32)], lines: &[LineRun], g: &RowGeometry) {
    let s = g.scale;
    let mut shapes = Shapes::default();
    let y0 = (g.origin.1 * s).round();
    let y1 = ((g.origin.1 + g.cell_h) * s).round();
    let x = |col: usize| ((g.origin.0 + col as f32 * g.cell_w) * s).round();
    let light = g.light.max(1.0).round();
    for &(col, ch, color) in cells {
        draw_cell(&mut shapes, Cell { x0: x(col), x1: x(col + 1), y0, y1 }, ch, color, light);
    }
    let baseline = ((g.origin.1 + g.baseline) * s).round();
    for l in lines {
        draw_line(&mut shapes, l, (x(l.col), x(l.col + l.cells)), (y0, y1), baseline, light, (g.cell_w * s).round());
    }
    // device pixels to the row's logical coordinates
    let (ox, oy) = g.origin;
    let p = |x: f32, y: f32| (x / s - ox, y / s - oy);
    let emit = |d: &mut Drawing, sh: &Shape| match sh {
        Shape::Rect(x0, y0, x1, y1) => {
            let (a, b) = p(*x0, *y0);
            let (c, e) = p(*x1, *y1);
            d.rect(a, b, c - a, e - b);
        }
        Shape::Poly(pts) => {
            let pts: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| p(x, y)).collect();
            d.polyline(&pts);
        }
        Shape::Curve(start, segs) => {
            let (x, y) = p(start.0, start.1);
            d.move_to(x, y);
            for [c1, c2, e] in segs {
                let (a, b, c) = (p(c1.0, c1.1), p(c2.0, c2.1), p(e.0, e.1));
                d.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1);
            }
        }
    };
    for (color, list) in &shapes.fills {
        for sh in list {
            emit(d, sh);
            if !matches!(sh, Shape::Rect(..)) {
                d.close();
            }
        }
        d.fill(*color);
    }
    for (color, width, list) in &shapes.strokes {
        for sh in list {
            emit(d, sh);
        }
        d.stroke(*color, width / s);
    }
}

/// One underline or strikethrough from `x0` to `x1` in a row `y0..y1`
/// (device pixels). `t` is the line width, `cell` a cell's width.
fn draw_line(out: &mut Shapes, l: &LineRun, (x0, x1): (f32, f32), (y0, y1): (f32, f32), baseline: f32, t: f32, cell: f32) {
    let c = l.color;
    let style = match l.kind {
        LineKind::Strike => {
            let (a, b) = center(y0, y1, t);
            out.rect(c, x0, a, x1, b);
            return;
        }
        LineKind::Underline(s) => s,
    };
    // the room each style needs under its top
    let room = match style {
        UnderlineStyle::Double => 3.0 * t,
        UnderlineStyle::Curly => 3.0 * t,
        _ => t,
    };
    let top = (baseline + t).min(y1 - room).max(y0);
    match style {
        UnderlineStyle::Single => out.rect(c, x0, top, x1, top + t),
        UnderlineStyle::Double => {
            out.rect(c, x0, top, x1, top + t);
            out.rect(c, x0, top + 2.0 * t, x1, top + 3.0 * t);
        }
        UnderlineStyle::Dotted => {
            // square dots with gaps as wide, starting at each cell's left edge
            let mut x = x0;
            while x < x1 {
                out.rect(c, x, top, (x + t).min(x1), top + t);
                x += 2.0 * t;
            }
        }
        UnderlineStyle::Dashed => {
            // one dash per cell, a gap of a third of the cell
            let mut x = x0;
            while x < x1 {
                let gap = (cell / 3.0).round().max(1.0);
                out.rect(c, x, top, (x + cell - gap).min(x1), top + t);
                x += cell;
            }
        }
        UnderlineStyle::Curly => {
            // a wave, one period per cell, stroked
            let amp = t;
            let mid = top + amp + t / 2.0;
            let mut segs = Vec::new();
            let mut x = x0;
            while x < x1 {
                let w = cell.min(x1 - x).max(1.0);
                let q = w / 4.0;
                segs.push([(x + q * 0.55, mid - amp), (x + q * 1.45, mid - amp), (x + 2.0 * q, mid)]);
                segs.push([(x + q * 2.55, mid + amp), (x + q * 3.45, mid + amp), (x + w, mid)]);
                x += w;
            }
            out.stroke(c, t, Shape::Curve((x0, mid), segs));
        }
    }
}

/// `t` device pixels centred in `p0..p1`: (start, end).
fn center(p0: f32, p1: f32, t: f32) -> (f32, f32) {
    let c = p0 + ((p1 - p0 - t) / 2.0).floor();
    (c, c + t)
}

/// The color with its alpha scaled by `k`.
fn alpha(color: u32, k: f32) -> u32 {
    let a = ((color >> 24) as f32 * k).round() as u32;
    (a.min(255) << 24) | (color & 0x00FF_FFFF)
}

fn draw_cell(out: &mut Shapes, c: Cell, ch: char, color: u32, light: f32) {
    let cp = ch as u32;
    match cp {
        0x2500..=0x257F => box_char(out, c, cp - 0x2500, color, light),
        0x2580..=0x259F => block(out, c, cp - 0x2580, color),
        0x2800..=0x28FF => braille(out, c, (cp - 0x2800) as u8, color),
        0xE0B0..=0xE0BF => powerline(out, c, cp, color, light),
        _ => {}
    }
}

fn box_char(out: &mut Shapes, c: Cell, i: u32, color: u32, light: f32) {
    if let Some(&(_, horizontal, heavy, n)) = DASHES.iter().find(|d| d.0 == i) {
        let t = if heavy { 2.0 * light } else { light };
        let (a0, a1) = if horizontal { (c.x0, c.x1) } else { (c.y0, c.y1) };
        let (l0, l1) = if horizontal { center(c.y0, c.y1, t) } else { center(c.x0, c.x1, t) };
        let len = a1 - a0;
        let gap = (len / n as f32 * 0.4).round().max(1.0);
        for k in 0..n {
            let s0 = a0 + (len * k as f32 / n as f32).round() + (gap / 2.0).floor();
            let s1 = a0 + (len * (k + 1) as f32 / n as f32).round() - (gap / 2.0).ceil();
            if horizontal { out.rect(color, s0, l0, s1, l1) } else { out.rect(color, l0, s0, l1, s1) }
        }
        return;
    }
    match i {
        // rounded corners: a light stroke along the centre lines, curved in the middle
        0x6D..=0x70 => {
            let (vx0, vx1) = center(c.x0, c.x1, light);
            let (hy0, hy1) = center(c.y0, c.y1, light);
            let (cx, cy) = ((vx0 + vx1) / 2.0, (hy0 + hy1) / 2.0);
            let right = i == 0x6D || i == 0x70;
            let down = i == 0x6D || i == 0x6E;
            let (ex, ey) = (if right { c.x1 } else { c.x0 }, if down { c.y1 } else { c.y0 });
            let r = (ex - cx).abs().min((ey - cy).abs());
            let (sx, sy) = (if right { 1.0 } else { -1.0 }, if down { 1.0 } else { -1.0 });
            let k = 0.5523 * r;
            let start = (cx, ey);
            let segs = vec![[(cx, cy + sy * r), (cx, cy + sy * r), (cx, cy + sy * r)], [(cx, cy + sy * (r - k)), (cx + sx * (r - k), cy), (cx + sx * r, cy)], [(ex, cy), (ex, cy), (ex, cy)]];
            out.stroke(color, light, Shape::Curve(start, segs));
        }
        // diagonals
        0x71..=0x73 => {
            if i != 0x72 {
                out.stroke(color, light, Shape::Poly(vec![(c.x1, c.y0), (c.x0, c.y1)]));
            }
            if i != 0x71 {
                out.stroke(color, light, Shape::Poly(vec![(c.x0, c.y0), (c.x1, c.y1)]));
            }
        }
        _ => lines(out, c, ARMS[i as usize], color, light),
    }
}

/// Straight arms from the cell's centre to its edges.
fn lines(out: &mut Shapes, c: Cell, arms: u16, color: u32, l: f32) {
    let (left, right, up, down) = (arms / 1000, arms / 100 % 10, arms / 10 % 10, arms % 10);
    if arms == 0 {
        return;
    }
    let thick = |w: u16| if w == 2 { 2.0 * l } else { l };
    // the vertical lines' columns: a (left line) and b (right line); one line: a == b
    let columns = |p0: f32, p1: f32, a: u16, b: u16| -> ((f32, f32), (f32, f32)) {
        if a == 3 || b == 3 {
            let (d0, _) = center(p0, p1, 3.0 * l);
            ((d0, d0 + l), (d0 + 2.0 * l, d0 + 3.0 * l))
        } else {
            let t = thick(a.max(b));
            let r = center(p0, p1, t);
            (r, r)
        }
    };
    // with no vertical arm the horizontal lines meet at the centre, and the other way round
    let (va, vb) = if up | down != 0 { columns(c.x0, c.x1, up, down) } else { columns(c.x0, c.x1, left, right) };
    let (ht, hb) = if left | right != 0 { columns(c.y0, c.y1, left, right) } else { columns(c.y0, c.y1, up, down) };
    // horizontal arms
    for (w, toward_right) in [(left, false), (right, true)] {
        if w == 0 {
            continue;
        }
        if w == 3 {
            // the top line meets the up side, the bottom line the down side
            for ((y0, y1), side) in [(ht, up), (hb, down)] {
                let (x0, x1) = if toward_right { (if side != 0 { vb.0 } else { va.0 }, c.x1) } else { (c.x0, if side != 0 { va.1 } else { vb.1 }) };
                out.rect(color, x0, y0, x1, y1);
            }
        } else {
            let (y0, y1) = center(c.y0, c.y1, thick(w));
            let (x0, x1) = if toward_right { (va.0, c.x1) } else { (c.x0, vb.1) };
            out.rect(color, x0, y0, x1, y1);
        }
    }
    // vertical arms
    for (w, toward_down) in [(up, false), (down, true)] {
        if w == 0 {
            continue;
        }
        if w == 3 {
            for ((x0, x1), side) in [(va, left), (vb, right)] {
                let (y0, y1) = if toward_down { (if side != 0 { hb.0 } else { ht.0 }, c.y1) } else { (c.y0, if side != 0 { ht.1 } else { hb.1 }) };
                out.rect(color, x0, y0, x1, y1);
            }
        } else {
            let (x0, x1) = center(c.x0, c.x1, thick(w));
            let (y0, y1) = if toward_down { (ht.0, c.y1) } else { (c.y0, hb.1) };
            out.rect(color, x0, y0, x1, y1);
        }
    }
}

/// Block elements U+2580..259F.
fn block(out: &mut Shapes, c: Cell, i: u32, color: u32) {
    let (w, h) = (c.x1 - c.x0, c.y1 - c.y0);
    let x = |e: u32| c.x0 + (w * e as f32 / 8.0).round();
    let y = |e: u32| c.y0 + (h * e as f32 / 8.0).round();
    match i {
        0x00 => out.rect(color, c.x0, c.y0, c.x1, y(4)),
        0x01..=0x08 => out.rect(color, c.x0, y(8 - i), c.x1, c.y1),
        0x09..=0x0F => out.rect(color, c.x0, c.y0, x(8 - (i - 0x08)), c.y1),
        0x10 => out.rect(color, x(4), c.y0, c.x1, c.y1),
        0x11..=0x13 => out.rect(alpha(color, (i - 0x10) as f32 * 0.25), c.x0, c.y0, c.x1, c.y1),
        0x14 => out.rect(color, c.x0, c.y0, c.x1, y(1)),
        0x15 => out.rect(color, x(7), c.y0, c.x1, c.y1),
        _ => {
            // quadrants: upper left 1, upper right 2, lower left 4, lower right 8
            let q = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(i - 0x16) as usize];
            let (mx, my) = (x(4), y(4));
            for (bit, (x0, y0, x1, y1)) in [(1, (c.x0, c.y0, mx, my)), (2, (mx, c.y0, c.x1, my)), (4, (c.x0, my, mx, c.y1)), (8, (mx, my, c.x1, c.y1))] {
                if q & bit != 0 {
                    out.rect(color, x0, y0, x1, y1);
                }
            }
        }
    }
}

/// Braille: 2 x 4 dots.
fn braille(out: &mut Shapes, c: Cell, bits: u8, color: u32) {
    let (w, h) = (c.x1 - c.x0, c.y1 - c.y0);
    let d = (w / 4.0).round().max(1.0);
    // dots 1-3 and 7 in the left column, 4-6 and 8 in the right one
    const DOTS: [(u32, u32); 8] = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)];
    for (k, &(col, row)) in DOTS.iter().enumerate() {
        if bits & (1 << k) != 0 {
            let x = c.x0 + (w * (1 + 2 * col) as f32 / 4.0 - d / 2.0).round();
            let y = c.y0 + (h * (1 + 2 * row) as f32 / 8.0 - d / 2.0).round();
            out.rect(color, x, y, x + d, y + d);
        }
    }
}

/// Powerline separators U+E0B0..E0BF.
fn powerline(out: &mut Shapes, c: Cell, cp: u32, color: u32, light: f32) {
    let (x0, x1, y0, y1) = (c.x0, c.x1, c.y0, c.y1);
    let my = (y0 + y1) / 2.0;
    let poly = |pts: &[(f32, f32)]| Shape::Poly(pts.to_vec());
    let k = 0.5523;
    // half circles: centre on one edge, radius the cell width and half the height
    let half_circle = |left_edge: bool| {
        let (e, o) = if left_edge { (x0, x1) } else { (x1, x0) };
        let rx = o - e;
        let ry = my - y0;
        Shape::Curve((e, y0), vec![[(e + k * rx, y0), (o, my - k * ry), (o, my)], [(o, my + k * ry), (e + k * rx, y1), (e, y1)]])
    };
    match cp {
        0xE0B0 => out.fill(color, poly(&[(x0, y0), (x1, my), (x0, y1)])),
        0xE0B1 => out.stroke(color, light, poly(&[(x0, y0), (x1, my), (x0, y1)])),
        0xE0B2 => out.fill(color, poly(&[(x1, y0), (x0, my), (x1, y1)])),
        0xE0B3 => out.stroke(color, light, poly(&[(x1, y0), (x0, my), (x1, y1)])),
        0xE0B4 => out.fill(color, half_circle(true)),
        0xE0B5 => out.stroke(color, light, half_circle(true)),
        0xE0B6 => out.fill(color, half_circle(false)),
        0xE0B7 => out.stroke(color, light, half_circle(false)),
        0xE0B8 => out.fill(color, poly(&[(x0, y0), (x1, y1), (x0, y1)])),
        0xE0BA => out.fill(color, poly(&[(x1, y0), (x1, y1), (x0, y1)])),
        0xE0BC => out.fill(color, poly(&[(x0, y0), (x1, y0), (x0, y1)])),
        0xE0BE => out.fill(color, poly(&[(x0, y0), (x1, y0), (x1, y1)])),
        0xE0B9 | 0xE0BF => out.stroke(color, light, poly(&[(x0, y0), (x1, y1)])),
        _ => out.stroke(color, light, poly(&[(x1, y0), (x0, y1)])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rects(ch: char, cell: Cell) -> Vec<(f32, f32, f32, f32)> {
        let mut s = Shapes::default();
        draw_cell(&mut s, cell, ch, 0xFFFF_FFFF, 1.0);
        s.fills.iter().flat_map(|(_, v)| v.iter()).filter_map(|sh| if let Shape::Rect(a, b, c, d) = sh { Some((*a, *b, *c, *d)) } else { None }).collect()
    }

    #[test]
    fn lines_reach_the_edges_and_meet() {
        let c = Cell { x0: 0.0, x1: 7.0, y0: 0.0, y1: 16.0 };
        // a horizontal line spans the cell, one pixel thick, in the middle
        let r = rects('─', c);
        assert!(r.iter().all(|r| (r.1, r.3) == (7.0, 8.0)));
        assert_eq!((r.iter().map(|r| r.0).fold(f32::MAX, f32::min), r.iter().map(|r| r.2).fold(0.0, f32::max)), (0.0, 7.0));
        // a cross: arms to all four edges
        let r = rects('┼', c);
        assert!(r.iter().any(|r| r.0 == 0.0) && r.iter().any(|r| r.2 == 7.0) && r.iter().any(|r| r.1 == 0.0) && r.iter().any(|r| r.3 == 16.0));
        // heavy is twice as thick
        let h = rects('━', c)[0];
        assert_eq!(h.3 - h.1, 2.0);
        // a double corner: four rectangles, the inner lines shorter
        assert_eq!(rects('╔', c).len(), 4);
    }

    #[test]
    fn every_character_draws_something() {
        let c = Cell { x0: 10.0, x1: 19.0, y0: 20.0, y1: 38.0 };
        for cp in (0x2500..=0x259F).chain(0x2801..=0x28FF).chain(0xE0B0..=0xE0BF) {
            let ch = char::from_u32(cp).unwrap();
            assert!(is_drawn(ch));
            let mut s = Shapes::default();
            draw_cell(&mut s, c, ch, 0xFFFF_FFFF, 1.0);
            assert!(!s.fills.is_empty() || !s.strokes.is_empty(), "U+{cp:04X} draws nothing");
        }
    }
}
