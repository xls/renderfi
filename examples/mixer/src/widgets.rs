//! Three native widgets for the mixer: a vertical fader, a pan knob and a
//! stereo meter. They use only renderfi's public native-widget API.

use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx, prop};
use renderfi::{Atom, Key, Kind, PointerButton, Ui, Value};

/// Fader position (0 to 1) to linear gain: a cube curve, 0 dB at about
/// 79% of the travel and +6 dB at the top.
pub fn fader_gain(pos: f32) -> f32 {
    let p = pos.clamp(0.0, 1.0);
    2.0 * p * p * p
}

/// The other way: linear gain to fader position.
pub fn fader_pos(gain: f32) -> f32 {
    (gain.max(0.0) / 2.0).cbrt().min(1.0)
}

/// `<mix-fader value="0.79" strip="3"/>`: drag up and down; the arrow keys
/// move it a little; a double press puts it at 0 dB. Emits `fader` with
/// "strip:position".
pub struct Fader {
    value: f32,
    value_atom: Atom,
    grab: Option<(f32, f32)>,
    last_down: f64,
}

impl Fader {
    fn set(&mut self, cx: &mut WidgetCx, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if v == self.value {
            return;
        }
        self.value = v;
        cx.set("value", v as f64);
        let strip = cx.prop_f32("strip") as i32;
        cx.emit("fader", format!("{strip}:{v}"));
        cx.request_repaint();
    }
}

const THUMB: f32 = 22.0;

impl NativeWidget for Fader {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(28.0, 180.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let cxm = s.width / 2.0;
        p.rounded_rect(Rect::new(cxm - 2.0, THUMB / 2.0, 4.0, s.height - THUMB), 2.0, 0xFF10_1114);
        // the 0 dB mark
        let y0 = THUMB / 2.0 + (1.0 - fader_pos(1.0)) * (s.height - THUMB);
        p.rect(Rect::new(2.0, y0, s.width - 4.0, 1.0), 0xFF5A_5E68);
        let y = (1.0 - self.value) * (s.height - THUMB);
        let accent = cx.color_var("--rf-accent", 0xFF4A_8CFF);
        p.rounded_rect(Rect::new(0.0, y, s.width, THUMB), 4.0, 0xFF3A_3E47);
        p.rect(Rect::new(3.0, y + THUMB / 2.0 - 1.0, s.width - 6.0, 2.0), if cx.is_focused() { accent } else { 0xFFE0_E2E8 });
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let travel = (cx.size().height - THUMB).max(1.0);
        match *event {
            Event::PointerDown { y, button: PointerButton::Primary, .. } => {
                let now = cx.time();
                if now - self.last_down < 0.35 {
                    self.set(cx, fader_pos(1.0));
                    self.grab = None;
                } else {
                    // a press on the thumb grabs it; elsewhere the thumb jumps there
                    let thumb_y = (1.0 - self.value) * travel;
                    if y < thumb_y || y > thumb_y + THUMB {
                        self.set(cx, 1.0 - (y - THUMB / 2.0) / travel);
                    }
                    self.grab = Some((y, self.value));
                }
                self.last_down = now;
                Handled::Yes
            }
            Event::PointerMove { y, .. } => match self.grab {
                Some((y0, v0)) => {
                    self.set(cx, v0 - (y - y0) / travel);
                    Handled::Yes
                }
                None => Handled::No,
            },
            Event::PointerUp { .. } => {
                self.grab = None;
                Handled::Yes
            }
            Event::Wheel { dy, .. } => {
                self.set(cx, self.value - dy / travel * 0.25);
                Handled::Yes
            }
            Event::Key { key: Key::Up, pressed: true, .. } => {
                self.set(cx, self.value + 0.01);
                Handled::Yes
            }
            Event::Key { key: Key::Down, pressed: true, .. } => {
                self.set(cx, self.value - 0.01);
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("ns-resize")
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.value_atom) {
            self.value = cx.prop_f32("value");
        }
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "slider", "Volume", Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{:.1} dB", rf_audio::to_db(fader_gain(self.value))));
        b.end();
    }
}

/// `<mix-knob value="0" strip="3"/>`: pan, -1 to 1. Drag up and down;
/// a double press centers it. Emits `pan` with "strip:value".
pub struct Knob {
    value: f32,
    value_atom: Atom,
    grab: Option<(f32, f32)>,
    last_down: f64,
}

impl Knob {
    fn set(&mut self, cx: &mut WidgetCx, v: f32) {
        let v = v.clamp(-1.0, 1.0);
        if v == self.value {
            return;
        }
        self.value = v;
        cx.set("value", v as f64);
        let strip = cx.prop_f32("strip") as i32;
        cx.emit("pan", format!("{strip}:{v}"));
        cx.request_repaint();
    }
}

impl NativeWidget for Knob {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(32.0, 32.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let d = s.width.min(s.height);
        let (x0, y0) = ((s.width - d) / 2.0, (s.height - d) / 2.0);
        p.rounded_rect(Rect::new(x0, y0, d, d), d / 2.0, 0xFF2C_2F36);
        p.border(Rect::new(x0, y0, d, d), d / 2.0, 1.0, 0xFF4A_4E58);
        // the pointer: -135 degrees (left) to +135 (right)
        let a = (self.value * 135.0 - 90.0).to_radians();
        let (c, r) = ((x0 + d / 2.0, y0 + d / 2.0), d / 2.0 - 4.0);
        let accent = cx.color_var("--rf-accent", 0xFF4A_8CFF);
        p.line(c.0, c.1, c.0 + a.cos() * r, c.1 + a.sin() * r, accent, 2.0);
        // the skin's focus ring, while the focus shows (the engine decides)
        cx.focus_ring(p, Rect::new(x0, y0, d, d), d / 2.0);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { y, button: PointerButton::Primary, .. } => {
                let now = cx.time();
                if now - self.last_down < 0.35 {
                    self.set(cx, 0.0);
                }
                self.last_down = now;
                self.grab = Some((y, self.value));
                Handled::Yes
            }
            Event::PointerMove { y, .. } => match self.grab {
                Some((y0, v0)) => {
                    self.set(cx, v0 - (y - y0) / 100.0);
                    Handled::Yes
                }
                None => Handled::No,
            },
            Event::PointerUp { .. } => {
                self.grab = None;
                Handled::Yes
            }
            Event::Wheel { dy, .. } => {
                self.set(cx, self.value - dy / 400.0);
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("ns-resize")
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.value_atom) {
            self.value = cx.prop_f32("value");
        }
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "slider", "Pan", Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{:.0}", self.value * 100.0));
        b.end();
    }
}

/// The scale of the meter, in dB.
pub const METER_FLOOR: f32 = -60.0;
pub const METER_TOP: f32 = 6.0;

/// `<mix-meter/>`: two bars with peak marks. The app gives it levels with
/// [`Meter::show`] through `Ui::with_native`.
#[derive(Default)]
pub struct Meter {
    /// Bar and peak mark of each side, in dB.
    pub levels: [(f32, f32); 2],
    pub clipped: bool,
}

impl Meter {
    /// New levels; true when the picture changes (then ask for a repaint).
    pub fn show(&mut self, levels: [(f32, f32); 2], clipped: bool) -> bool {
        // a change under a tenth of a dB is not seen
        let q = |v: f32| (v.max(METER_FLOOR) * 10.0).round();
        let same = self.levels.iter().zip(&levels).all(|(a, b)| q(a.0) == q(b.0) && q(a.1) == q(b.1)) && self.clipped == clipped;
        self.levels = levels;
        self.clipped = clipped;
        !same
    }
}

fn frac(db: f32) -> f32 {
    ((db - METER_FLOOR) / (METER_TOP - METER_FLOOR)).clamp(0.0, 1.0)
}

impl NativeWidget for Meter {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(14.0, 180.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let w = (s.width - 2.0) / 2.0;
        let h = s.height - 4.0;
        p.rect(Rect::new(0.0, 0.0, s.width, s.height), 0xFF0C_0D10);
        p.rect(Rect::new(0.0, 0.0, s.width, 3.0), if self.clipped { 0xFFE5_484D } else { 0xFF22_2429 });
        let yellow = 1.0 - frac(-12.0);
        let red = 1.0 - frac(0.0);
        for (i, &(level, hold)) in self.levels.iter().enumerate() {
            let x = i as f32 * (w + 2.0);
            let top = 4.0 + (1.0 - frac(level)) * h;
            // green, then yellow over -12 dB, red over 0 dB
            let seg = |p: &mut Painter, from: f32, to: f32, color: u32| {
                let (a, b) = (top.max(4.0 + from * h), 4.0 + to * h);
                if b > a {
                    p.rect(Rect::new(x, a, w, b - a), color);
                }
            };
            seg(p, yellow, 1.0, 0xFF30_A46C);
            seg(p, red, yellow, 0xFFFF_C53D);
            seg(p, 0.0, red, 0xFFE5_484D);
            if hold > METER_FLOOR {
                let y = 4.0 + (1.0 - frac(hold)) * h;
                p.rect(Rect::new(x, y, w, 1.5), 0xFFE8_E8EA);
            }
        }
    }
}

/// Registers the three widgets on a `Ui`.
pub fn register(ui: &mut Ui) {
    let focus = [("focusable", Value::Bool(true))];
    ui.register_native("mix-fader", "box", vec![prop("value", Kind::Float, 0.79), prop("strip", Kind::Float, 0.0)], &focus, |cx| {
        Box::new(Fader { value: cx.prop_f32("value"), value_atom: cx.atom("value"), grab: None, last_down: f64::NEG_INFINITY })
    })
    .expect("mix-fader");
    ui.register_native("mix-knob", "box", vec![prop("value", Kind::Float, 0.0), prop("strip", Kind::Float, 0.0)], &focus, |cx| {
        Box::new(Knob { value: cx.prop_f32("value"), value_atom: cx.atom("value"), grab: None, last_down: f64::NEG_INFINITY })
    })
    .expect("mix-knob");
    // (a name for screen readers: the meter draws no text)
    let meter = [("role", Value::from("progressbar")), ("label", Value::from("Level"))];
    ui.register_native("mix-meter", "box", vec![], &meter, |_| Box::new(Meter { levels: [(METER_FLOOR, METER_FLOOR); 2], clipped: false })).expect("mix-meter");
}
