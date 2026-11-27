//! Text contrast: can a user read every text that is drawn?
//!
//! [`low_contrast`] reads the display list of the last update, the same
//! commands the renderers draw. For each run of glyphs it takes the color
//! of the glyphs and the color behind the middle of the run: every filled
//! box drawn before it at that point, blended in order. It then compares
//! the two with the contrast ratio of WCAG 2 (1:1 is no difference, 21:1
//! is black on white). Because it works on what is drawn, it also sees the
//! text of native widgets (a data grid, a code editor) and parts drawn
//! behind a text that are not its parents (the thumb of a segmented
//! control).
//!
//! Faded text (glyph alpha under [`Contrast::faded`]) is not checked: that
//! is how a disabled or an inactive control looks, and WCAG does not ask
//! for contrast there.

use renderfi::{DisplayList, NodeId, Rect, Transform, Ui, map_point, map_rect};
use rf_render::{Cmd, Fill, IDENTITY, mul};
use std::fmt;

/// The smallest contrast ratios a text must have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contrast {
    /// For body text (WCAG AA: 4.5).
    pub body: f32,
    /// For large text: glyphs of [`Contrast::large_size`] pixels or more (WCAG AA: 3).
    pub large: f32,
    /// The size from which text is large, in pixels per em (WCAG: 24, or 18.66 when bold).
    pub large_size: f32,
    /// Glyphs whose alpha (0 to 1, with the opacity of the node) is lower are faded: not checked.
    pub faded: f32,
}

impl Default for Contrast {
    fn default() -> Contrast {
        Contrast { body: 4.5, large: 3.0, large_size: 24.0, faded: 0.6 }
    }
}

/// A text with too little contrast.
#[derive(Clone, Debug, PartialEq)]
pub struct LowContrast {
    /// Where the glyphs are, in window coordinates.
    pub rect: Rect,
    /// The text node there (the deepest one), if any; native widgets draw
    /// text that has no node.
    pub node: Option<NodeId>,
    /// What the node is and what it says, for messages.
    pub what: String,
    /// The glyph color and the color behind it, opaque, `0xRRGGBB`.
    pub color: u32,
    pub background: u32,
    pub ratio: f32,
    pub needed: f32,
}

impl fmt::Display for LowContrast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = self.rect;
        write!(
            f,
            "{} at [{:.0} {:.0} {:.0}x{:.0}]: #{:06x} on #{:06x}, contrast {:.2}:1, needs {}:1",
            self.what, r.x, r.y, r.width, r.height, self.color, self.background, self.ratio, self.needed
        )
    }
}

/// Every drawn text whose contrast is under `min`. Reads the display list
/// of the last update (it builds it if needed).
pub fn low_contrast(ui: &mut Ui, min: Contrast) -> Vec<LowContrast> {
    let runs = text_runs(&ui.display_list().flatten(), min.faded);
    let mut out = Vec::new();
    for run in runs {
        let needed = if run.size >= min.large_size { min.large } else { min.body };
        let ratio = ratio(run.color, run.background);
        if ratio + 0.005 < needed {
            let node = text_node_at(ui, run.rect);
            let what = node.map_or_else(|| "text of a native widget".to_string(), |n| format!("{} {:?}", crate::describe(ui, n), ui.text_content(n)));
            out.push(LowContrast { rect: run.rect, node, what, color: run.color, background: run.background, ratio, needed });
        }
    }
    out
}

/// The WCAG 2 contrast ratio of two opaque colors (`0xRRGGBB`, alpha ignored).
pub fn ratio(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Relative luminance of an sRGB color.
fn luminance(c: u32) -> f32 {
    let lin = |v: u32| {
        let s = (v & 0xFF) as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c >> 16) + 0.7152 * lin(c >> 8) + 0.0722 * lin(c)
}

/// `top` (straight alpha) over the opaque `bottom`.
fn over(bottom: u32, top: u32) -> u32 {
    let a = (top >> 24) as f32 / 255.0;
    let mix = |s: u32| {
        let (b, t) = (((bottom >> s) & 0xFF) as f32, ((top >> s) & 0xFF) as f32);
        ((b + (t - b) * a).round() as u32) << s
    };
    mix(16) | mix(8) | mix(0)
}

/// The average of a fill: a gradient counts as its middle color.
fn fill_color(fill: Fill) -> u32 {
    match fill {
        Fill::Solid(c) => c,
        Fill::VerticalGradient(a, b) => {
            let avg = |s: u32| ((((a >> s) & 0xFF) + ((b >> s) & 0xFF)) / 2) << s;
            avg(24) | avg(16) | avg(8) | avg(0)
        }
    }
}

struct Run {
    rect: Rect,
    /// The middle of the run, where the background is taken.
    at: (f32, f32),
    /// How many boxes were drawn before the run.
    below: usize,
    size: f32,
    color: u32,
    background: u32,
}

/// The glyph runs that are not faded, clipped away or covered, each with
/// the color behind its middle.
fn text_runs(dl: &DisplayList, faded: f32) -> Vec<Run> {
    let mut boxes: Vec<(Rect, u32)> = Vec::new();
    let mut clips: Vec<Rect> = vec![Rect::new(f32::MIN / 4.0, f32::MIN / 4.0, f32::MAX / 2.0, f32::MAX / 2.0)];
    let mut transforms: Vec<Transform> = vec![IDENTITY];
    let mut runs = Vec::new();
    for cmd in &dl.cmds {
        let t = *transforms.last().unwrap_or(&IDENTITY);
        let clip = *clips.last().unwrap_or(&clips[0]);
        match cmd {
            Cmd::Rect { rect, fill, .. } => {
                let r = map_rect(&t, rect).intersect(&clip);
                if !r.is_empty() {
                    boxes.push((r, fill_color(*fill)));
                }
            }
            Cmd::PushClip { rect, .. } => clips.push(map_rect(&t, rect).intersect(&clip)),
            Cmd::PopClip => {
                if clips.len() > 1 {
                    clips.pop();
                }
            }
            Cmd::PushTransform { transform, .. } => transforms.push(mul(&t, transform)),
            Cmd::PopTransform => {
                if transforms.len() > 1 {
                    transforms.pop();
                }
            }
            Cmd::Glyphs { color, glyphs, .. } => {
                if ((color >> 24) as f32 / 255.0) < faded || glyphs.is_empty() {
                    continue;
                }
                // the ink box of the run: from the first pen position to the last, one em high
                let size = glyphs.iter().fold(0.0f32, |m, g| m.max(g.size));
                let (x0, x1) = glyphs.iter().fold((f32::MAX, f32::MIN), |(a, b), g| (a.min(g.x), b.max(g.x + g.size * 0.5)));
                let y = glyphs[0].y;
                let local = Rect::new(x0, y - size * 0.75, x1 - x0, size);
                let rect = map_rect(&t, &local);
                let (cx, cy) = map_point(&t, (x0 + x1) / 2.0, y - size * 0.3);
                let inside = |r: &Rect| cx >= r.x && cx < r.x + r.width && cy >= r.y && cy < r.y + r.height;
                if !inside(&clip) {
                    continue;
                }
                let background = boxes.iter().filter(|(r, _)| inside(r)).fold(0x000000, |bg, &(_, c)| over(bg, c));
                runs.push(Run { rect, at: (cx, cy), below: boxes.len(), size: size * (t[0] * t[0] + t[1] * t[1]).sqrt(), color: over(background, *color), background });
            }
            _ => {}
        }
    }
    // a run under an opaque box drawn later (a dialog, a popup) is not seen
    runs.retain(|run| {
        let (x, y) = run.at;
        !boxes[run.below..].iter().any(|(r, c)| c >> 24 == 0xFF && x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
    });
    runs
}

/// The deepest text node (or field) whose box holds the middle of `rect`.
fn text_node_at(ui: &Ui, rect: Rect) -> Option<NodeId> {
    let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let ctx = ui.context();
    let reg = ctx.registry();
    let text_ty = reg.find(renderfi::atoms::TEXT)?;
    let mut best = None;
    for n in crate::locator::tree_order(ui) {
        let is_text = ctx.node(n).is_some_and(|x| reg.is_a(x.ty, text_ty));
        if is_text
            && let Some(r) = ui.screen_rect(n)
            && x >= r.x
            && x < r.x + r.width
            && y >= r.y
            && y < r.y + r.height
            && ui.layout(n).is_some_and(|l| l.style.layout.display != rf_layout::Display::None)
        {
            best = Some(n);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratios_follow_wcag() {
        assert!((ratio(0x000000, 0xFFFFFF) - 21.0).abs() < 0.01);
        assert!((ratio(0x777777, 0xFFFFFF) - 4.48).abs() < 0.01);
        assert_eq!(ratio(0x123456, 0x123456), 1.0);
        assert_eq!(over(0x000000, 0x80FF_FFFF), 0x808080);
    }
}
