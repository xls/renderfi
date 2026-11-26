//! A flame chart: lanes of nested boxes over a time axis. It knows nothing
//! about traces: the boxes come from a [`FlameSource`], the time axis is an
//! `rf_timeline::TimeAxis`, and the drawing goes to a native widget's
//! `Painter`. A timeline or any other view of ranges over time can use it.
//!
//! - [`layout`] stacks the lanes: a header line, then one row per depth.
//! - [`paint`] draws the boxes in view. Boxes narrower than a pixel are
//!   merged into the pixel they share, so a million boxes cost what the
//!   pixels cost. A box gets its label when it is wide enough.
//! - [`hit`] finds the box at a point.
//! - [`wheel_zoom`] and [`drag_pan`] are the navigation of the time axis.
//! - [`fit_text`] cuts a label to a width, measured with the real fonts.

use renderfi::native::{Painter, Rect, TextLayout};
use renderfi::style::{FontFamily, TextStyle};
use rf_timeline::TimeAxis;

/// One box: a range of time and what it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlameBox {
    pub start: f64,
    pub end: f64,
    /// Names the box: its label and color come from this.
    pub id: u32,
}

/// Where the boxes come from.
pub trait FlameSource {
    fn lane_count(&self) -> usize;
    fn lane_name(&self, lane: usize) -> String;
    /// Rows of `lane` that have a box touching `from..to`.
    fn rows_in(&self, lane: usize, from: f64, to: f64) -> usize;
    /// Call `f` for the boxes of a row that touch `from..to`, in time order.
    fn boxes(&self, lane: usize, row: usize, from: f64, to: f64, f: &mut dyn FnMut(FlameBox));
    fn label(&self, id: u32) -> &str;
    /// Extra text after the label when there is room (a duration).
    fn detail(&self, b: &FlameBox) -> String;
}

pub const ROW_HEIGHT: f32 = 18.0;
pub const HEADER_HEIGHT: f32 = 18.0;
const LANE_GAP: f32 = 6.0;
/// A box narrower than this gets no label.
const LABEL_MIN: f32 = 28.0;
const FONT_SIZE: f32 = 11.0;
/// Between a label and its detail.
const DETAIL_GAP: f32 = 12.0;

/// `text` as it fits in `width` pixels, measured with the painter's fonts:
/// whole, or cut with "…" after the last letter that fits. `None` when not
/// even one letter fits. Text layouts are cached by the engine, so labels
/// that stay the same cost little.
pub fn fit_text(p: &Painter, text: &str, style: &TextStyle, width: f32) -> Option<TextLayout> {
    let whole = p.text_layout(text, style, None);
    if whole.width() <= width {
        return Some(whole);
    }
    let room = width - p.text_layout("…", style, None).width();
    if room <= 0.0 {
        return None;
    }
    // the nearest character boundary, moved back until it fits
    let mut cut = whole.hit_test(room, 0.0).min(text.len());
    while cut > 0 && (!text.is_char_boundary(cut) || whole.caret(cut).0 > room) {
        cut -= 1;
    }
    (cut > 0).then(|| p.text_layout(&format!("{}…", &text[..cut]), style, None))
}

/// Where one lane is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneLayout {
    /// The lane in the source.
    pub lane: usize,
    /// Top of the header line.
    pub y: f32,
    pub rows: usize,
}

/// The lanes that have boxes in `from..to`, stacked. Returns the height.
pub fn layout(source: &dyn FlameSource, from: f64, to: f64) -> (Vec<LaneLayout>, f32) {
    let mut lanes = Vec::new();
    let mut y = 0.0;
    for lane in 0..source.lane_count() {
        let rows = source.rows_in(lane, from, to);
        if rows > 0 {
            lanes.push(LaneLayout { lane, y, rows });
            y += HEADER_HEIGHT + rows as f32 * ROW_HEIGHT + LANE_GAP;
        }
    }
    (lanes, y)
}

/// Colors of the chart (straight alpha 0xAARRGGBB).
#[derive(Clone, Copy, Debug)]
pub struct FlameColors {
    pub text: u32,
    pub muted: u32,
    pub line: u32,
    pub header: u32,
    pub accent: u32,
}

/// Colors for boxes: soft enough for a dark and a light page, with dark text on top.
const PALETTE: [u32; 12] = [
    0xFF6F_A8DC, 0xFF76_C7A0, 0xFFE0_B45C, 0xFFDD_8A6A, 0xFFB5_8FDD, 0xFF5F_C4C9, 0xFFD9_7FA6, 0xFF9C_C262, 0xFFE3_9A4F, 0xFF8B_9DE0, 0xFFC9_A27A,
    0xFF74_B7E8,
];
const BOX_TEXT: u32 = 0xFF14_171C;

/// The color of a name: the same name has the same color everywhere and
/// in every run.
pub fn color_of(name: &str) -> u32 {
    // FNV-1a
    let hash = name.bytes().fold(0x811C_9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    PALETTE[(hash >> 8) as usize % PALETTE.len()]
}

fn with_alpha(color: u32, alpha: u32) -> u32 {
    (color & 0x00FF_FFFF) | (alpha << 24)
}

/// What stands out in the chart.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks {
    /// Boxes with this id stay bright; the others fade.
    pub highlight: Option<u32>,
    /// The box under the pointer: lane, row, start.
    pub hover: Option<(usize, usize, f64)>,
}

/// Draw the lanes into a `width` wide view scrolled down by `scroll`;
/// `height` is what shows. `mono` is the widget's text style.
#[allow(clippy::too_many_arguments)]
pub fn paint(p: &mut Painter, source: &dyn FlameSource, lanes: &[LaneLayout], axis: &TimeAxis, width: f32, height: f32, scroll: f32, base: &TextStyle, colors: &FlameColors, marks: Marks) {
    let (from, to) = axis.view();
    let per_ns = axis.pixels_per_unit(width as f64);
    let mut name = *base;
    (name.font_size, name.family, name.color, name.bold) = (FONT_SIZE, FontFamily::Mono, colors.muted, false);
    let mut label = name;
    label.color = BOX_TEXT;
    for l in lanes {
        let top = l.y - scroll;
        let bottom = top + HEADER_HEIGHT + l.rows as f32 * ROW_HEIGHT;
        if bottom < 0.0 || top > height {
            continue;
        }
        p.rect(Rect::new(0.0, top, width, HEADER_HEIGHT - 2.0), colors.header);
        p.text(&source.lane_name(l.lane), &name, 8.0, top + 1.0);
        for row in 0..l.rows {
            let y = top + HEADER_HEIGHT + row as f32 * ROW_HEIGHT;
            if y + ROW_HEIGHT < 0.0 || y > height {
                continue;
            }
            // the right edge of what was drawn last: boxes that end in the
            // same pixel are one box there
            let mut drawn = f32::MIN;
            source.boxes(l.lane, row, from, to, &mut |b| {
                let x0 = ((b.start - from) * per_ns) as f32;
                let x1 = ((b.end - from) * per_ns) as f32;
                let (x0, x1) = (x0.max(-2.0), x1.min(width + 2.0));
                if x1 <= drawn + 0.25 {
                    return;
                }
                let x0 = x0.max(drawn);
                let w = (x1 - x0).max(1.0);
                drawn = x0 + w;
                let hovered = marks.hover == Some((l.lane, row, b.start));
                let dim = marks.highlight.is_some_and(|h| h != b.id);
                let color = color_of(source.label(b.id));
                let rect = Rect::new(x0, y, (w - 1.0).max(1.0), ROW_HEIGHT - 2.0);
                p.rounded_rect(rect, if w > 6.0 { 2.0 } else { 0.0 }, if dim { with_alpha(color, 0x58) } else { color });
                if hovered {
                    p.border(rect, 2.0, 1.5, colors.text);
                } else if marks.highlight == Some(b.id) && w > 3.0 {
                    p.border(rect, 2.0, 1.0, colors.accent);
                }
                if w >= LABEL_MIN && !dim {
                    // as much of the name as fits, then the detail if there is room
                    let room = w - 8.0;
                    if let Some(text) = fit_text(p, source.label(b.id), &label, room) {
                        p.draw_text(&text, x0 + 4.0, y + 1.0, BOX_TEXT);
                        let after = text.width() + DETAIL_GAP;
                        let detail = source.detail(&b);
                        if !detail.is_empty() && after < room {
                            let detail = p.text_layout(&detail, &label, None);
                            if after + detail.width() <= room {
                                p.draw_text(&detail, x0 + 4.0 + after, y + 1.0, BOX_TEXT);
                            }
                        }
                    }
                }
            });
        }
    }
}

/// The box at (x, y) of the view: lane, row and the box.
pub fn hit(source: &dyn FlameSource, lanes: &[LaneLayout], axis: &TimeAxis, width: f32, scroll: f32, x: f32, y: f32) -> Option<(usize, usize, FlameBox)> {
    let y = y + scroll;
    let l = lanes.iter().find(|l| y >= l.y + HEADER_HEIGHT && y < l.y + HEADER_HEIGHT + l.rows as f32 * ROW_HEIGHT)?;
    let row = ((y - l.y - HEADER_HEIGHT) / ROW_HEIGHT) as usize;
    let time = axis.position_at(x as f64, width as f64);
    // a box narrower than a pixel is still easy to hit: half a pixel each way
    let slack = 0.5 / axis.pixels_per_unit(width as f64);
    let mut found = None;
    source.boxes(l.lane, row, time - slack, time + slack, &mut |b| {
        if found.is_none() && b.start <= time + slack && b.end >= time - slack {
            found = Some(b);
        }
    });
    found.map(|b| (l.lane, row, b))
}

/// Zoom the axis with the wheel around the pixel `x`: away from the user
/// zooms in. Returns true if the view changed.
pub fn wheel_zoom(axis: &mut TimeAxis, x: f32, width: f32, dy: f32) -> bool {
    axis.zoom_at(x as f64, width as f64, (dy as f64 * 0.0025).exp())
}

/// Move the axis with a drag of `dx` pixels: the content follows the pointer.
pub fn drag_pan(axis: &mut TimeAxis, dx: f32, width: f32) -> bool {
    axis.pan_pixels(-dx as f64, width as f64)
}
