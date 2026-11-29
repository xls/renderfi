//! A widget written by the app: `<dot-rating value="3" max="5"/>`, for the
//! demo `app/own-widget`. It is a native widget (`Ui::register_native`, the
//! same as `rfRegisterType` with callbacks in C): one node whose painting,
//! input and screen reader text are this code. CSS still sizes and colours
//! it (`--accent`, `--line`, `color`), so it follows every skin.

use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx, prop};
use renderfi::{Atom, Key, Kind, PointerButton, Ui, Value};

/// The size of one dot and the room between two, in pixels.
const DOT: f32 = 18.0;
const GAP: f32 = 6.0;

/// A row of dots: a click sets the value, the pointer shows the value it
/// would set, Left and Right move it.
struct DotRating {
    value: u32,
    max: u32,
    /// The value under the pointer (0: the pointer is not over a dot).
    hover: u32,
    value_atom: Atom,
    max_atom: Atom,
}

impl DotRating {
    /// The value of a press at `x`: the dot under it.
    fn value_at(&self, x: f32) -> u32 {
        ((x / (DOT + GAP)) as u32 + 1).clamp(1, self.max)
    }

    fn set(&mut self, cx: &mut WidgetCx, value: u32) {
        let value = value.min(self.max);
        if value == self.value {
            return;
        }
        self.value = value;
        // the property follows, so bindings and CSS see it; the app gets an action
        cx.set("value", value as f64);
        cx.emit("rating.changed", value.to_string());
        cx.request_repaint();
    }
}

impl NativeWidget for DotRating {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(self.max as f32 * (DOT + GAP) - GAP, DOT))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let accent = cx.color_var("--accent", 0xFF4A_8CFF);
        let line = cx.color_var("--line", 0xFF55_5A64);
        let y = ((cx.size().height - DOT) / 2.0).max(0.0);
        for i in 0..self.max {
            let r = Rect::new(i as f32 * (DOT + GAP), y, DOT, DOT);
            let n = i + 1;
            if n <= self.value {
                p.rounded_rect(r, DOT / 2.0, accent);
            } else if n <= self.hover {
                // the value a click would give, lighter
                p.rounded_rect(r, DOT / 2.0, (accent & 0x00FF_FFFF) | 0x6000_0000);
            }
            p.border(r, DOT / 2.0, 1.5, if n <= self.value { accent } else { line });
        }
        if cx.is_focused() {
            let s = cx.size();
            p.border(Rect::new(-3.0, y - 3.0, s.width + 6.0, DOT + 6.0), DOT / 2.0 + 3.0, 1.0, accent);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { x, button: PointerButton::Primary, .. } => {
                let v = self.value_at(x);
                // a click on the value it has already clears it
                self.set(cx, if v == self.value { 0 } else { v });
                Handled::Yes
            }
            Event::PointerMove { x, .. } => {
                let v = self.value_at(x);
                if v != self.hover {
                    self.hover = v;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerLeave => {
                self.hover = 0;
                cx.request_repaint();
                Handled::No
            }
            Event::Key { key: Key::Right | Key::Up, pressed: true, .. } => {
                self.set(cx, self.value + 1);
                Handled::Yes
            }
            Event::Key { key: Key::Left | Key::Down, pressed: true, .. } => {
                self.set(cx, self.value.saturating_sub(1));
                Handled::Yes
            }
            Event::FocusIn | Event::FocusOut => {
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("pointer")
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.max_atom) {
            self.max = (cx.prop_f32("max") as u32).clamp(1, 10);
            cx.request_layout();
        }
        if changed.contains(&self.value_atom) || changed.contains(&self.max_atom) {
            self.value = (cx.prop_f32("value").max(0.0) as u32).min(self.max);
        }
        cx.request_repaint();
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "slider", "Rating", Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{} of {}", self.value, self.max));
        b.end();
    }
}

/// Register `dot-rating` in this `Ui`: its properties, its defaults (it
/// takes the focus with Tab), and the factory that makes one widget per node.
pub fn register(ui: &mut Ui) -> Result<(), renderfi::Error> {
    let props = vec![prop("value", Kind::Float, 0.0), prop("max", Kind::Float, 5.0)];
    let defaults = [("focusable", Value::Bool(true))];
    ui.register_native("dot-rating", "box", props, &defaults, |cx| {
        let max = (cx.prop_f32("max") as u32).clamp(1, 10);
        Box::new(DotRating { value: (cx.prop_f32("value").max(0.0) as u32).min(max), max, hover: 0, value_atom: cx.atom("value"), max_atom: cx.atom("max") })
    })
    .map(|_| ())
}
