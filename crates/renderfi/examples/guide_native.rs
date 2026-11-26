//! A native widget: one node that measures, paints and handles input in
//! Rust (docs/guide/native-widgets.md).
//!
//!   cargo run --release -p renderfi --example guide_native   # -> out/guide/native.png

#[path = "../tests/common/guide.rs"]
mod common;

use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx, prop};
use renderfi::{Atom, Input, Key, Kind, Modifiers, PointerButton, Ui, Value};

pub fn main() {
    let actions = level_meter();
    assert_eq!(actions, ["level.changed 0.5", "level.changed 0.75", "level.changed 0.8"]);
}

// region: widget
/// `<level-meter value="0.4"/>`: a bar the user drags; arrow keys move it.
pub struct LevelMeter {
    value: f32,
    value_atom: Atom,
    dragging: bool,
}

impl LevelMeter {
    fn set(&mut self, cx: &mut WidgetCx, value: f32) {
        self.value = value.clamp(0.0, 1.0);
        cx.set("value", self.value as f64); // the property follows: bindings and CSS see it
        cx.emit("level.changed", format!("{}", self.value)); // an action for the app
        cx.request_repaint();
    }
}

impl NativeWidget for LevelMeter {
    /// The size when CSS gives none.
    fn measure(&mut self, cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        let label = cx.text_layout("100%", &cx.text_style(), None);
        Some(Size::new(160.0, label.height() + 8.0))
    }

    /// Local coordinates: (0, 0) is the top left of the content box.
    /// Called only when something changed; the result is kept.
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let accent = cx.color_var("--accent", 0xFF4A_8CFF); // the theme's color
        p.rounded_rect(Rect::new(0.0, 0.0, s.width, s.height), 4.0, cx.color_var("--field", 0xFF1B_1D21));
        p.push_clip(Rect::new(0.0, 0.0, s.width, s.height), 4.0);
        p.gradient_rect(Rect::new(0.0, 0.0, s.width * self.value, s.height), 0.0, accent, 0xFF20_4080);
        p.pop_clip();
        p.text(&format!("{:.0}%", self.value * 100.0), &cx.text_style(), 6.0, 4.0);
        if cx.is_focused() {
            p.border(Rect::new(0.0, 0.0, s.width, s.height), 4.0, 1.0, accent);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            // a used press captures the pointer: moves arrive until the release
            Event::PointerDown { x, button: PointerButton::Primary, .. } => {
                self.dragging = true;
                self.set(cx, x / cx.size().width);
                Handled::Yes
            }
            Event::PointerMove { x, .. } if self.dragging => {
                self.set(cx, x / cx.size().width);
                Handled::Yes
            }
            Event::PointerUp { .. } => {
                self.dragging = false;
                Handled::Yes
            }
            Event::Key { key: Key::Right, pressed: true, .. } => {
                self.set(cx, self.value + 0.05);
                Handled::Yes
            }
            Event::Key { key: Key::Left, pressed: true, .. } => {
                self.set(cx, self.value - 0.05);
                Handled::Yes
            }
            Event::FocusIn | Event::FocusOut => {
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No, // Tab, the wheel...: the engine handles them
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("ew-resize")
    }

    /// Markup, bindings, `ui.set` and other threads change properties.
    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.value_atom) {
            self.value = cx.prop_f32("value");
        }
    }

    /// What a screen reader sees inside the node.
    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "slider", "Level", Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{:.0}%", self.value * 100.0));
        b.end();
    }
}
// endregion

// region: register
/// Register the type once per `Ui`: its new properties, new defaults for
/// properties it has from `box`, and how to make the widget of a node.
pub fn register(ui: &mut Ui) {
    let props = vec![prop("value", Kind::Float, 0.0)];
    let defaults = [("focusable", Value::Bool(true))];
    ui.register_native("level-meter", "box", props, &defaults, |cx| {
        Box::new(LevelMeter { value: cx.prop_f32("value"), value_atom: cx.atom("value"), dragging: false })
    })
    .expect("level-meter");
}

const PAGE: &str = r##"
<box class="app">
  <text class="title">Input level</text>
  <box class="row">
    <text>Left</text>
    <level-meter id="left" value="0.4" style="flex-grow: 1"/>
  </box>
  <box class="row">
    <text>Right</text>
    <level-meter id="right" value={mix.right} style="width: 200; height: 30; font-size: 15"/>
  </box>
</box>"##;
// endregion

// region: use
/// The widget in a page: drag it, use the keyboard, change it from the app.
pub fn level_meter() -> Vec<String> {
    let mut ui = common::base_ui();
    register(&mut ui);
    let root = ui.load_markup(PAGE).expect("markup");
    ui.set_root(root).unwrap();
    ui.set_data("mix.right", 0.6); // a binding is a property change: the widget hears it
    ui.update(360.0, 140.0);

    // a press in the middle of the left meter, a drag to three quarters
    let r = ui.layout(ui.find("left").unwrap()).unwrap().rect;
    let at = |part: f32| (r.x + r.width * part, r.y + r.height * 0.5);
    let mut actions = Vec::new();
    let ((x0, y), (x1, _)) = (at(0.5), at(0.75));
    actions.extend(ui.input(Input::PointerMove { x: x0, y }));
    actions.extend(ui.input(Input::PointerDown { x: x0, y, button: PointerButton::Primary, mods: Modifiers::default() }));
    actions.extend(ui.input(Input::PointerMove { x: x1, y: y + 60.0 })); // outside the box: still ours
    actions.extend(ui.input(Input::PointerUp { x: x1, y: y + 60.0, button: PointerButton::Primary }));
    // the press gave it the focus: keys go to the widget
    actions.extend(ui.input(Input::Key { key: Key::Right, pressed: true, mods: Modifiers::default() }));

    // what the widget sent: actions with event "emit" and a payload
    let sent: Vec<String> = actions.iter().filter(|a| a.event == "emit").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect();
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_png("out/guide/native.png".as_ref(), 360, 140, 1.0).expect("png");
    assert!(ui.take_warnings().is_empty());
    sent
}
// endregion
