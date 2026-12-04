//! Text contrast: can a user read every text that is drawn?
//!
//! [`low_contrast`] reads the display list of the last update, the same
//! commands the renderers draw. For each run of glyphs it takes the color
//! of the glyphs and the color behind the middle of the run: every filled
//! box, shadow and border drawn before it at that point, blended in order.
//! Boxes drawn after the run over that point count too when they belong
//! to the text's own control (the topmost node there is the text, a node
//! above or below it, or a node of the same control): they lie over the
//! glyphs and the background alike, so a box that hides the text fails.
//! A box of something else over the text, or one with other text drawn
//! on it (a popup, a dialog, a badge), hides it on purpose: that text is
//! not checked. The two colors are compared with
//! the contrast ratio of WCAG 2 (1:1 is no difference, 21:1 is black on
//! white). Because it works on what is drawn, it also sees the text of
//! native widgets (a data grid, a code editor) and parts drawn behind a
//! text that are not its parents (the thumb of a segmented control).
//!
//! Faded text (glyph alpha under [`Contrast::faded`]) is not checked: that
//! is how a disabled or an inactive control looks, and WCAG does not ask
//! for contrast there.

use renderfi::{DisplayList, NodeId, Rect, Transform, Ui, Value, map_point, map_rect};
use rf_render::{BoxFill, Cmd, Fill, IDENTITY, ShadowCut, mul};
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

/// A box drawn after a text with at least this alpha hides it.
const NEAR_OPAQUE: u32 = 0xE6;

/// Every drawn text whose contrast is under `min`. Reads the display list
/// of the last update (it builds it if needed).
pub fn low_contrast(ui: &mut Ui, min: Contrast) -> Vec<LowContrast> {
    let (runs, areas) = text_runs(&ui.display_list().flatten(), min.faded);
    let mut out = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        let mut run = *run;
        let node = text_node_at(ui, run.rect);
        let (x, y) = run.at;
        let later: Vec<u32> = areas[run.below..].iter().filter(|a| a.holds(x, y)).map(|a| a.color).collect();
        let cover = areas[run.below..].iter().position(|a| a.holds(x, y) && a.color >> 24 >= NEAR_OPAQUE).map(|k| run.below + k);
        let hides = cover.is_some();
        // A box with other text on it (a popup, a badge, a dialog) hides
        // the text on purpose; so does one of another node.
        // (a native widget's text has no node: only what hides it counts)
        let shows_more = cover.is_some_and(|k| runs[i + 1..].iter().any(|r| r.below > k && !r.rect.intersect(&areas[k].rect).is_empty()));
        let own = !shows_more && node.is_some_and(|n| own_control(ui, n, x, y));
        if own {
            // drawn over the glyphs by the text's own control
            run.color = later.iter().fold(run.color, |c, &a| over(c, a));
            run.background = later.iter().fold(run.background, |c, &a| over(c, a));
        } else if hides {
            // under a popup, a dialog: not seen
            continue;
        }
        let needed = if run.size >= min.large_size { min.large } else { min.body };
        let ratio = ratio(run.color, run.background);
        if ratio + 0.005 < needed {
            let mut what = node.map_or_else(|| "text of a native widget".to_string(), |n| format!("{} {:?}", crate::describe(ui, n), ui.text_content(n)));
            if own && hides {
                what.push_str(" (under a box drawn over it)");
            }
            out.push(LowContrast { rect: run.rect, node, what, color: run.color, background: run.background, ratio, needed });
        }
    }
    out
}

/// True when the topmost node at (x, y) belongs to the control of the
/// text node `text`: the text itself, a node above or below it, or a node
/// below the same nearest control (a node that takes the focus or clicks).
fn own_control(ui: &Ui, text: NodeId, x: f32, y: f32) -> bool {
    let Some(top) = ui.node_at(x, y) else { return true };
    let tree = ui.context().tree();
    if top == text || tree.is_ancestor(top, text) || tree.is_ancestor(text, top) {
        return true;
    }
    let takes = |n: NodeId| ui.get(n, "focusable") == Ok(Value::from(true)) || matches!(ui.get(n, "on-click"), Ok(Value::String(s)) if !s.is_empty());
    let mut control = Some(text);
    while let Some(c) = control.filter(|&c| !takes(c)) {
        control = ui.context().node(c).and_then(|n| n.parent);
    }
    control.is_some_and(|c| tree.is_ancestor(c, top))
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
/// The color half way between two colors.
fn middle(a: u32, b: u32) -> u32 {
    let avg = |s: u32| ((((a >> s) & 0xFF) + ((b >> s) & 0xFF)) / 2) << s;
    avg(24) | avg(16) | avg(8) | avg(0)
}

fn fill_color(fill: Fill) -> u32 {
    match fill {
        Fill::Solid(c) => c,
        Fill::VerticalGradient(a, b) => middle(a, b),
    }
}

/// One color for the fill of a styled box: for a gradient, half way
/// between its first and last stop. 0: no fill.
fn box_fill_color(fill: &BoxFill) -> u32 {
    match fill {
        BoxFill::None => 0,
        BoxFill::Solid(c) => *c,
        BoxFill::Linear { stops, .. } | BoxFill::Radial { stops, .. } => match (stops.first(), stops.last()) {
            (Some(a), Some(b)) => middle(a.1, b.1),
            _ => 0,
        },
    }
}

#[derive(Clone, Copy)]
struct Run {
    rect: Rect,
    /// The middle of the run, where the background is taken.
    at: (f32, f32),
    /// How many areas were drawn before the run.
    below: usize,
    size: f32,
    color: u32,
    background: u32,
}

/// A filled part of the picture: a box, the full part of a shadow, or a
/// border (a box with a hole).
struct Area {
    rect: Rect,
    hole: Option<Rect>,
    color: u32,
}

impl Area {
    fn holds(&self, x: f32, y: f32) -> bool {
        let inside = |r: &Rect| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        inside(&self.rect) && !self.hole.as_ref().is_some_and(inside)
    }
}

/// The glyph runs that are not faded or clipped away, each with the color
/// behind its middle; and every filled area, in drawing order.
fn text_runs(dl: &DisplayList, faded: f32) -> (Vec<Run>, Vec<Area>) {
    let mut areas: Vec<Area> = Vec::new();
    let mut clips: Vec<Rect> = vec![Rect::new(f32::MIN / 4.0, f32::MIN / 4.0, f32::MAX / 2.0, f32::MAX / 2.0)];
    let mut transforms: Vec<Transform> = vec![IDENTITY];
    let mut runs = Vec::new();
    for cmd in &dl.cmds {
        let t = *transforms.last().unwrap_or(&IDENTITY);
        let clip = *clips.last().unwrap_or(&clips[0]);
        // (the color behind the middle of a glass box)
        let glass = match cmd {
            Cmd::Backdrop { rect, .. } => {
                let r = map_rect(&t, rect);
                let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
                0xFF00_0000 | areas.iter().filter(|a| a.holds(cx, cy)).fold(0x000000, |bg, a| over(bg, a.color))
            }
            _ => 0,
        };
        // (the glass material: each shape is a box of the color behind its
        // middle, moved toward the tint as the glass does)
        let sheets: Vec<(Rect, u32)> = match cmd {
            Cmd::Glass(g) => g
                .shapes
                .iter()
                .map(|s| {
                    let r = map_rect(&t, &s.rect);
                    let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
                    let behind = areas.iter().filter(|a| a.holds(cx, cy)).fold(0x000000, |bg, a| over(bg, a.color));
                    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
                    let lum = |c: u32| 0.2126 * ch(c, 16) + 0.7152 * ch(c, 8) + 0.0722 * ch(c, 0);
                    let amount = (ch(g.tint, 24) + g.adapt * (lum(behind) - lum(g.tint)).abs()).clamp(0.0, 1.0);
                    let tint = (g.tint & 0x00FF_FFFF) | (((amount * 255.0).round() as u32) << 24);
                    (s.rect, 0xFF00_0000 | over(behind, tint))
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut add = |rect: Rect, hole: Option<Rect>, color: u32| {
            let r = map_rect(&t, &rect).intersect(&clip);
            if !r.is_empty() && color >> 24 != 0 {
                areas.push(Area { rect: r, hole: hole.map(|h| map_rect(&t, &h)), color });
            }
        };
        match cmd {
            Cmd::Rect { rect, fill, .. } => add(*rect, None, fill_color(*fill)),
            // (the full color is where the blur does not reach)
            Cmd::Shadow { rect, blur, color, .. } => add(Rect::new(rect.x + blur, rect.y + blur, rect.width - 2.0 * blur, rect.height - 2.0 * blur), None, *color),
            Cmd::StyledBox(b) => add(b.rect, None, box_fill_color(&b.fill)),
            // an outer shadow of a see-through box is not drawn under the
            // box; an inset one is left out (it is over a background)
            Cmd::BoxShadow(sh) => {
                let full = Rect::new(sh.rect.x + sh.blur, sh.rect.y + sh.blur, sh.rect.width - 2.0 * sh.blur, sh.rect.height - 2.0 * sh.blur);
                match sh.cut {
                    ShadowCut::None => add(full, None, sh.color),
                    ShadowCut::Outside { rect, .. } => add(full, Some(rect), sh.color),
                    ShadowCut::Inside { .. } => {}
                }
            }
            // glass (`backdrop-filter`): what is behind is blurred into its
            // own mean color, so it counts as a box of the color behind its
            // middle; the text under it is not seen on purpose
            Cmd::Backdrop { rect, .. } => add(*rect, None, glass),
            Cmd::Glass(_) => sheets.into_iter().for_each(|(rect, color)| add(rect, None, color)),
            Cmd::Border { rect, width, color, .. } if *width > 0.0 => {
                let hole = Rect::new(rect.x + width, rect.y + width, rect.width - 2.0 * width, rect.height - 2.0 * width);
                add(*rect, (!hole.is_empty()).then_some(hole), *color);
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
            Cmd::Glyphs { color, origin, glyphs, .. } => {
                if ((color >> 24) as f32 / 255.0) < faded || glyphs.is_empty() {
                    continue;
                }
                // the ink box of the run: from the first pen position to the last, one em high
                let size = glyphs.iter().fold(0.0f32, |m, g| m.max(g.size));
                let (x0, x1) = glyphs.iter().fold((f32::MAX, f32::MIN), |(a, b), g| (a.min(origin.0 + g.x), b.max(origin.0 + g.x + g.size * 0.5)));
                let y = origin.1 + glyphs[0].y;
                let local = Rect::new(x0, y - size * 0.75, x1 - x0, size);
                let rect = map_rect(&t, &local);
                let (cx, cy) = map_point(&t, (x0 + x1) / 2.0, y - size * 0.3);
                if !(cx >= clip.x && cx < clip.x + clip.width && cy >= clip.y && cy < clip.y + clip.height) {
                    continue;
                }
                let background = areas.iter().filter(|a| a.holds(cx, cy)).fold(0x000000, |bg, a| over(bg, a.color));
                runs.push(Run { rect, at: (cx, cy), below: areas.len(), size: size * (t[0] * t[0] + t[1] * t[1]).sqrt(), color: over(background, *color), background });
            }
            _ => {}
        }
    }
    (runs, areas)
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

    /// A box the text's own control draws over the text hides it: that
    /// fails. A popup over a text hides it on purpose: that does not.
    #[test]
    fn a_box_drawn_over_a_text_counts() {
        let cover = "position: absolute; left: 0; top: 0; width: 120; height: 40; background-color: #f0f0f0";
        let page = |inside: &str, outside: &str| {
            format!(
                r##"<box style="width: 400; height: 200; background-color: #ffffff">
                     <box focusable="true" style="width: 120; height: 40"><text style="color: #000000">Label</text>{inside}</box>{outside}
                   </box>"##
            )
        };
        let bad = |markup: &str| {
            let mut ui = Ui::with_threads(1);
            let root = ui.load_markup(markup).unwrap();
            ui.set_root(root).unwrap();
            ui.update(400.0, 200.0);
            low_contrast(&mut ui, Contrast::default())
        };
        let own = bad(&page(&format!(r#"<box style="{cover}"/>"#), ""));
        assert_eq!(own.len(), 1, "{own:?}");
        assert!(own[0].what.contains("under a box drawn over it"), "{}", own[0]);
        // a box that is not part of the control: a layer over the page
        assert_eq!(bad(&page("", &format!(r#"<box style="{cover}"/>"#))), []);
    }

    /// A shadow behind a text is part of the background. The shadow of a
    /// see-through box is not drawn under the box (as in CSS): a text in
    /// that box is not on the shadow.
    #[test]
    fn a_shadow_behind_a_text_counts() {
        let bad = |label: &str| {
            let mut ui = Ui::with_threads(1);
            let markup = format!(
                r##"<box style="width: 400; height: 200; background-color: #202020">
                     <box style="position: absolute; left: 40; top: 40; width: 120; height: 40; box-shadow: 0 0 0 30px #ffffff">{label}</box>
                   </box>"##
            );
            let root = ui.load_markup(&markup).unwrap();
            ui.set_root(root).unwrap();
            ui.update(400.0, 200.0);
            low_contrast(&mut ui, Contrast::default()).len()
        };
        // in the box: on the dark page
        assert_eq!(bad(r##"<text style="color: #f5f5f5">Label</text>"##), 0);
        // above the box, on its shadow
        assert_eq!(bad(r##"<text style="position: absolute; left: 10; top: -24; color: #f5f5f5">Label</text>"##), 1);
    }

    /// Glass (`backdrop-filter`) blurs the text behind it on purpose: that
    /// text is not checked. A text on the glass is read against the tint
    /// over the color behind.
    #[test]
    fn a_glass_box_hides_the_text_behind_it() {
        let bad = |on: &str| {
            let mut ui = Ui::with_threads(1);
            let markup = format!(
                r##"<box style="width: 400; height: 200; background-color: #202020">
                     <text style="color: #f5f5f5">Label under the glass</text>
                     <box style="position: absolute; left: 0; top: 0; width: 300; height: 60; backdrop-filter: blur(20px); background-color: #2a2a2ab8">{on}</box>
                   </box>"##
            );
            let root = ui.load_markup(&markup).unwrap();
            ui.set_root(root).unwrap();
            ui.update(400.0, 200.0);
            low_contrast(&mut ui, Contrast::default()).len()
        };
        assert_eq!(bad(r##"<text style="color: #f5f5f5">On the glass</text>"##), 0);
        assert_eq!(bad(r##"<text style="color: #303030">Dark on the glass</text>"##), 1);
    }
}
