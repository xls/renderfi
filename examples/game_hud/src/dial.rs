//! The HUD's own native widget: a radial cooldown dial.
//!
//! `<cooldown-dial progress="0.4" label="Q"/>`: a disc that fills
//! clockwise from the top while an ability recharges, with its key in the
//! middle. The game sets `progress` (0 = just used, 1 = ready) every tick;
//! the engine paints the dial again only when the value changed. The colours
//! come from CSS variables, so the stylesheet themes it like any element.

use renderfi::native::{NativeWidget, Painter, WidgetCx, prop};
use renderfi::{Error, Kind, PathVerb, Ui};

/// Points on the rim of the disc per full turn (enough for a smooth edge).
const STEPS: usize = 48;

pub struct CooldownDial;

/// Register the `cooldown-dial` element.
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    let props = vec![prop("progress", Kind::Float, 1.0), prop("label", Kind::String, "")];
    ui.register_native("cooldown-dial", "box", props, &[], |_| Box::new(CooldownDial))?;
    Ok(())
}

/// The outline of a pie slice from the top, clockwise, `turn` of a full
/// circle (0..1), centred at (cx, cy).
fn slice(cx: f32, cy: f32, r: f32, turn: f32) -> Vec<PathVerb> {
    let steps = ((STEPS as f32 * turn).ceil() as usize).max(1);
    let mut verbs = Vec::with_capacity(steps + 3);
    verbs.push(PathVerb::MoveTo(cx, cy));
    for i in 0..=steps {
        let a = std::f32::consts::TAU * turn * i as f32 / steps as f32 - std::f32::consts::FRAC_PI_2;
        verbs.push(PathVerb::LineTo(cx + r * a.cos(), cy + r * a.sin()));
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
        let track = cx.color_var("--dial-track", 0xC0101418);
        let fill = cx.color_var(if ready { "--dial-ready" } else { "--dial-fill" }, if ready { 0xFF52D273 } else { 0xFF3D7BD9 });
        p.fill(slice(x, y, r, 1.0), track);
        if progress > 0.0 {
            p.fill(slice(x, y, r - 3.0, progress), fill);
        }
        // the key in the middle, in the node's own text style
        let label = cx.prop_string("label");
        if !label.is_empty() {
            let style = cx.text_style();
            let layout = p.text_layout(&label, &style, None);
            let (w, h) = (layout.width(), layout.height());
            p.draw_text(&layout, x - w / 2.0, y - h / 2.0, cx.color_var("--dial-text", 0xFFFFFFFF));
        }
    }
}
