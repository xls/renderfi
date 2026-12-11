//! The HUD's own native widget: a radial cooldown dial.
//!
//! `<cooldown-dial progress="0.4" seconds="3.1" active="0.5"/>`: a dark disc with a thin
//! track around it. While the ability recharges, a sweep fills the track
//! clockwise from the top and the seconds left show in the middle. When it
//! is ready the sweep closes into a full, bright ring, the disc lights up
//! and a diamond shows in the middle. While the ability works (overdrive
//! lasts some seconds) a second, inner band shows how much of it is left.
//! The game sets `progress` (0 = just used, 1 = ready), `seconds` and
//! `active` (1 = just started, 0 = over); the engine paints the dial again only
//! when a value changed. A dial for a meter (the crush shield's) sets
//! `number` (0 or more) instead of `seconds`: it shows as a whole number. The colours come from CSS variables, so the
//! stylesheet themes it like any element.

use renderfi::native::{NativeWidget, Painter, WidgetCx, prop};
use renderfi::{Error, Kind, PathVerb, Ui};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Points per full turn on each edge of a ring (enough for a smooth edge).
const STEPS: usize = 64;

pub struct CooldownDial;

/// Register the `cooldown-dial` element.
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    let props = vec![prop("progress", Kind::Float, 1.0), prop("seconds", Kind::Float, 0.0), prop("active", Kind::Float, 0.0), prop("number", Kind::Float, -1.0)];
    ui.register_native("cooldown-dial", "box", props, &[], |_| Box::new(CooldownDial))?;
    Ok(())
}

/// A band between the radii `inner` and `outer` from the top, clockwise,
/// `turn` of a full circle (0..1), centred at (cx, cy). With `turn` 1 it is
/// a closed ring (the two edges run in opposite directions, so the non-zero
/// rule leaves the middle empty).
fn band(cx: f32, cy: f32, inner: f32, outer: f32, turn: f32) -> Vec<PathVerb> {
    let steps = ((STEPS as f32 * turn).ceil() as usize).max(1);
    let point = |r: f32, i: usize| {
        let a = TAU * turn * i as f32 / steps as f32 - FRAC_PI_2;
        (cx + r * a.cos(), cy + r * a.sin())
    };
    let mut verbs = Vec::with_capacity(2 * steps + 4);
    for i in 0..=steps {
        let (x, y) = point(outer, i);
        verbs.push(if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) });
    }
    if turn >= 1.0 {
        verbs.push(PathVerb::Close);
        let (x, y) = point(inner, steps);
        verbs.push(PathVerb::MoveTo(x, y));
    }
    for i in (0..=steps).rev() {
        let (x, y) = point(inner, i);
        verbs.push(PathVerb::LineTo(x, y));
    }
    verbs.push(PathVerb::Close);
    verbs
}

impl NativeWidget for CooldownDial {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let (x, y, r) = (s.width / 2.0, s.height / 2.0, s.width.min(s.height) / 2.0);
        let progress = cx.prop_f32("progress").clamp(0.0, 1.0);
        let ready = progress >= 1.0;
        let width = (r * 0.1).max(2.0);
        // the disc, then the track, then the sweep over it
        let disc = cx.color_var("--dial-disc", 0xD8070C12);
        p.fill(band(x, y, 0.0, r - width - 1.0, 1.0), disc);
        p.fill(band(x, y, r - width, r, 1.0), cx.color_var("--dial-track", 0x1CFFFFFF));
        let fill = cx.color_var(if ready { "--dial-ready" } else { "--dial-fill" }, 0xFF5CE1E6);
        if ready {
            // a lit disc: the accent at a low alpha over the dark one
            p.fill(band(x, y, 0.0, r - width - 1.0, 1.0), (fill & 0x00FF_FFFF) | 0x2A00_0000);
            p.fill(band(x, y, r - width, r, 1.0), fill);
        } else if progress > 0.0 {
            // the sweep is a little dimmer than the ready ring
            p.fill(band(x, y, r - width, r, progress), (fill & 0x00FF_FFFF) | 0xC000_0000);
        }
        let active = cx.prop_f32("active").clamp(0.0, 1.0);
        if active > 0.0 {
            p.fill(band(x, y, r - width * 2.6, r - width * 1.5, active), cx.color_var("--dial-active", 0xFFFFC54D));
        }
        // in the middle: a diamond when ready, else the seconds left in
        // the node's own text style
        if ready {
            let d = r * 0.26;
            p.fill(vec![PathVerb::MoveTo(x, y - d), PathVerb::LineTo(x + d, y), PathVerb::LineTo(x, y + d), PathVerb::LineTo(x - d, y), PathVerb::Close], fill);
        } else {
            let (seconds, number) = (cx.prop_f32("seconds"), cx.prop_f32("number"));
            let text = if number >= 0.0 {
                format!("{}", number.round() as u32)
            } else if seconds < 1.0 { format!("{seconds:.1}") } else { format!("{}", seconds.ceil() as u32) };
            let style = cx.text_style();
            let layout = p.text_layout(&text, &style, None);
            let (w, h) = (layout.width(), layout.height());
            p.draw_text(&layout, x - w / 2.0, y - h / 2.0, cx.color_var("--dial-text", 0xFFEEF3F7));
        }
    }
}
