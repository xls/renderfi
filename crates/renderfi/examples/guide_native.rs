//! A native widget: one node that measures, paints and handles input in
//! Rust (docs/guide/native-widgets.md).
//!
//!   cargo run --release -p renderfi --example guide_native   # -> out/guide/native.png, native_layout.png

#[path = "../tests/common/guide.rs"]
mod common;

use renderfi::native::{AccessBuilder, ChildSpace, Children, Event, Handled, NativeWidget, Painter, Rect, Selectable, Size, TextLayout, WidgetCx, matrix, prop};
use renderfi::scroll::Kinetic;
use renderfi::{Atom, Clip, Input, Key, Kind, Modifiers, PointerButton, PropDesc, Ui, Value, flags};

pub fn main() {
    let actions = level_meter();
    assert_eq!(actions, ["level.changed 0.5", "level.changed 0.75", "level.changed 0.8"]);
    let (ime, text) = masonry_and_text();
    assert_eq!(text, "Hello there");
    assert!(ime.x > 220.0 && ime.y > 20.0 && ime.width == 2.0, "{ime:?}");
    let (half_way, at_rest) = deck();
    assert!(half_way > 0.2 && half_way < 0.5, "{half_way}");
    assert_eq!(at_rest, (36.0, 288.0), "the second card rests in the middle");
    assert_eq!(mixer_parts(), ["mixer.level 1 0.8"]);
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
        let accent = cx.color_var("--rf-accent", 0xFF4A_8CFF); // the theme's color
        p.rounded_rect(Rect::new(0.0, 0.0, s.width, s.height), 4.0, cx.color_var("--rf-field", 0xFF1B_1D21));
        p.push_clip(Rect::new(0.0, 0.0, s.width, s.height), 4.0);
        p.gradient_rect(Rect::new(0.0, 0.0, s.width * self.value, s.height), 0.0, accent, 0xFF20_4080);
        p.pop_clip();
        p.text(&format!("{:.0}%", self.value * 100.0), &cx.text_style(), 6.0, 4.0);
        // the skin's focus ring, drawn only while the focus shows (it came
        // from the keyboard); the engine paints the widget again when the
        // focus moves
        cx.focus_ring(p, Rect::new(0.0, 0.0, s.width, s.height), 4.0);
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
            // Tab, the wheel, the focus on a press, the edit keys, no input
            // while disabled: the engine does these for every widget
            _ => Handled::No,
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
    ui.render_to_image("out/guide/native.png", &renderfi::ImageOptions::new(360, 140)).expect("png");
    assert!(ui.take_warnings().is_empty());
    sent
}
// endregion

// region: layout
/// `<masonry columns="2">`: each child goes under the shortest column.
pub struct Masonry;

impl Masonry {
    const GAP: f32 = 8.0;

    /// Walk the children for a content box `width` wide: `place` gets the
    /// rectangle of each one; returns the height used.
    fn flow(cx: &WidgetCx, width: f32, mut place: impl FnMut(usize, Rect)) -> f32 {
        let columns = (cx.prop_f32("columns") as usize).max(1);
        let w = (width - Self::GAP * (columns - 1) as f32) / columns as f32;
        let mut heights = vec![0.0f32; columns];
        for (i, &child) in cx.children().iter().enumerate() {
            // the size the child wants in a column: its CSS size, else its content
            let size = cx.measure_child(child, Size::new(w, f32::INFINITY));
            let c = (0..columns).min_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap();
            place(i, Rect::new(c as f32 * (w + Self::GAP), heights[c], w, size.height));
            heights[c] += size.height + Self::GAP;
        }
        heights.iter().fold(0.0f32, |a, h| a.max(h - Self::GAP))
    }
}

impl NativeWidget for Masonry {
    /// This widget places its child nodes itself.
    fn places_children(&self) -> bool {
        true
    }

    /// The height depends on the children: measure may ask them.
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let width = if available.width.is_finite() { available.width } else { 400.0 };
        Some(Size::new(width, Self::flow(cx, width, |_, _| {})))
    }

    /// Give every child a rectangle in local coordinates. The engine lays
    /// out what is inside each child for that size.
    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        Self::flow(cx, size.width, |i, rect| children.place(i, rect));
    }

    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
}
// endregion

// region: editor
/// `<name-tag text="..."/>`: text with a selection and a caret, drawn with
/// a text layout. It tells the input method where the caret is.
pub struct NameTag {
    text: String,
    /// The selection in bytes: from the anchor to the caret.
    anchor: usize,
    caret: usize,
}

impl NameTag {
    fn shape(&self, cx: &WidgetCx) -> TextLayout {
        cx.text_layout(&self.text, &cx.text_style(), Some(cx.size().width))
    }

    fn move_caret(&mut self, cx: &mut WidgetCx, to: usize, select: bool) {
        self.caret = to;
        if !select {
            self.anchor = to;
        }
        // the input method opens its candidate window at this rectangle
        let (x, top, height) = self.shape(cx).caret(self.caret);
        cx.set_ime_area(Rect::new(x, top, 2.0, height));
        cx.request_repaint();
    }
}

impl NativeWidget for NameTag {
    // typed text comes here: the app loop passes it on, keys are not shortcuts
    fn takes_text(&self) -> bool {
        true
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let text = self.shape(cx);
        let (a, z) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        for r in text.selection_rects(a, z) {
            p.rounded_rect(r, 2.0, 0x664A_8CFF); // one rectangle per line
        }
        p.draw_text(&text, 0.0, 0.0, cx.text_style().color);
        if cx.is_focused() {
            let (x, top, height) = text.caret(self.caret);
            p.rect(Rect::new(x, top, 1.5, height), cx.text_style().color);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match event {
            // a point to a byte offset
            Event::PointerDown { x, y, .. } => self.move_caret(cx, self.shape(cx).hit_test(*x, *y), false),
            Event::PointerMove { x, y, buttons: 1, .. } => self.move_caret(cx, self.shape(cx).hit_test(*x, *y), true),
            // committed text (typing or an input method) replaces the selection
            Event::Text(t) => {
                let (a, z) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
                self.text.replace_range(a..z, t);
                cx.set("text", self.text.clone());
                self.move_caret(cx, a + t.len(), false);
            }
            Event::FocusIn => self.move_caret(cx, self.caret, true),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    /// The widget keeps a selection of its own, like a text field. With
    /// this and `copy`, Ctrl+C, the edit menu and the primary selection
    /// work: the engine maps the keys and talks to the clipboard.
    fn selectable(&self) -> Selectable<'_> {
        Selectable::Own
    }

    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        let (a, z) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        (a < z).then(|| Clip { text: self.text[a..z].to_string(), html: None })
    }
}
// endregion

// region: layout-use
/// Both in a page: cards in a masonry, one of them with the text view.
pub fn masonry_and_text() -> (Rect, String) {
    let mut ui = common::base_ui();
    ui.register_native("masonry", "box", vec![PropDesc { flags: flags::LAYOUT, ..prop("columns", Kind::Int, 2i64) }], &[], |_| Box::new(Masonry)).expect("masonry");
    let defaults = [("focusable", Value::Bool(true))];
    ui.register_native("name-tag", "box", vec![prop("text", Kind::String, "")], &defaults, |cx| Box::new(NameTag { text: cx.prop_string("text").to_string(), anchor: 0, caret: 0 })).expect("name-tag");
    let root = ui
        .load_markup(
            r##"
<box style="padding: 16; background-color: #101214; color: #c8ccd2; flex-direction: column">
  <style> .card { background-color: #1c2026; border-radius: 6; padding: 10 } </style>
  <masonry columns="2">
    <box class="card" style="height: 64"><text>One</text></box>
    <box class="card"><name-tag id="tag" text="Hello world" style="flex-grow: 1; height: 40"/></box>
    <box class="card"><text>Three: as high as its text, wrapped in the column the widget gave it.</text></box>
    <box class="card"><button>Four</button></box>
  </masonry>
</box>"##,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    ui.update(420.0, 220.0);

    // select "world" with the pointer, then type over it
    let tag = ui.find("tag").unwrap();
    let r = ui.layout(tag).unwrap().content;
    let x_of = |ui: &mut Ui, byte: usize| ui.with_native::<NameTag, _>(tag, |t, cx| t.shape(cx).caret(byte).0).unwrap();
    let (x0, x1) = (r.x + x_of(&mut ui, 6), r.x + x_of(&mut ui, 11));
    ui.input(Input::PointerMove { x: x0, y: r.y + 5.0 });
    ui.input(Input::PointerDown { x: x0, y: r.y + 5.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x: x1, y: r.y + 5.0 });
    ui.input(Input::PointerUp { x: x1, y: r.y + 5.0, button: PointerButton::Primary });
    ui.input(Input::Text("there".into()));
    ui.update(420.0, 220.0);
    // the caret area in window coordinates: give it to the platform window
    let ime = ui.ime_area().expect("the focused widget gave its caret");
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/native_layout.png", &renderfi::ImageOptions::new(420, 220)).expect("png");
    assert!(ui.take_warnings().is_empty());
    (ime, ui.get(tag, "text").unwrap().as_str().unwrap_or("").to_string())
}
// endregion

// region: carousel
/// `<deck>`: one child in the middle, its neighbours smaller and paler at
/// the sides. A swipe moves the children; the nearest one snaps into place.
#[derive(Default)]
pub struct Deck {
    /// Where the track is, in children: 1.5 is half way from child 1 to 2.
    pos: f32,
    /// The scroll physics of the engine: drag speed, fling, spring.
    kinetic: Kinetic,
    /// The x of the last pointer event while the button is down.
    drag: Option<f32>,
    width: f32,
    count: usize,
}

impl Deck {
    /// How child `i` is drawn: a transform around the middle of its box, and an opacity.
    fn look(&self, i: usize) -> ([f32; 16], f32) {
        let d = i as f32 - self.pos;
        let away = d.abs().min(1.0);
        let scale = 1.0 - 0.2 * away;
        (matrix::mul(&matrix::translate(d * self.step(), 0.0, 0.0), &matrix::scale(scale, scale, 1.0)), 1.0 - 0.6 * away)
    }

    /// Pixels from one child to the next.
    fn step(&self) -> f32 {
        self.width * 0.8
    }

    /// Show the children where the track is now. This is no layout: the
    /// engine only draws the children in other places.
    fn show(&self, cx: &mut WidgetCx, moving: bool) {
        for i in 0..self.count {
            let (transform, opacity) = self.look(i);
            cx.move_child(i, transform, opacity);
        }
        // moving: the engine keeps the picture of each child and moves it
        cx.set_child_space(ChildSpace { animating: moving, ..ChildSpace::default() });
        if moving && self.drag.is_none() {
            cx.request_tick(); // an Event::Frame with the next frame, no repaint
        }
    }
}

impl NativeWidget for Deck {
    fn places_children(&self) -> bool {
        true
    }

    /// The pointer over a child comes to the deck too: a swipe starts on a card.
    fn sees_child_pointers(&self) -> bool {
        true
    }

    fn layout(&mut self, _cx: &mut WidgetCx, size: Size, children: &mut Children) {
        (self.width, self.count) = (size.width, children.len());
        let card = Rect::new(size.width * 0.1, 0.0, self.step(), size.height);
        for i in 0..children.len() {
            let (transform, opacity) = self.look(i);
            children.place_with(i, card, transform, opacity);
        }
    }

    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let step = self.step();
        match *event {
            Event::PointerDown { x, .. } => {
                self.kinetic.stop();
                self.drag = Some(x);
            }
            Event::PointerMove { x, buttons, .. } if buttons & 1 != 0 => {
                let Some(last) = self.drag.replace(x) else { return Handled::No };
                self.pos += (last - x) / step;
                self.kinetic.drag(cx.time(), last - x);
                self.show(cx, true);
            }
            Event::PointerUp { .. } if self.drag.take().is_some() => {
                // fling on, and come to rest on a child
                let last = self.count.saturating_sub(1) as f32;
                let rest = self.kinetic.release(cx.time(), self.pos * step, cx.reduced_motion(), |rest| (rest / step).round().min(last).max(0.0) * step);
                if !self.kinetic.is_moving() {
                    self.pos = rest / step;
                }
                self.show(cx, self.kinetic.is_moving());
            }
            Event::Frame { time } => {
                if let Some((px, ended)) = self.kinetic.at(time) {
                    self.pos = px / step;
                    self.show(cx, !ended);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }
}
// endregion

// region: carousel-use
/// Three cards in a deck: swipe from the first to the second. Returns how
/// far the track was when the finger left, and where the second card rests.
pub fn deck() -> (f32, (f32, f32)) {
    let mut ui = common::base_ui();
    ui.register_native("deck", "box", Vec::new(), &[], |_| Box::new(Deck::default())).expect("deck");
    let root = ui
        .load_markup(
            r##"
<box style="background-color: #101214; color: #ffffff">
  <style> .card { border-radius: 10; align-items: center; justify-content: center; font-size: 22 } </style>
  <deck id="deck" style="width: 360; height: 160">
    <box class="card" style="background-color: #c0392b"><text>One</text></box>
    <box id="two" class="card" style="background-color: #2980b9"><text>Two</text></box>
    <box class="card" style="background-color: #27ae60"><text>Three</text></box>
  </deck>
</box>"##,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(360.0, 160.0);

    // a swipe to the left, a quarter of the way: the clock runs, so the deck
    // knows the speed and flings on to the second card
    ui.input(Input::PointerMove { x: 300.0, y: 80.0 });
    ui.input(Input::PointerDown { x: 300.0, y: 80.0, button: PointerButton::Primary, mods: Modifiers::default() });
    for (time, x) in [(0.05, 280.0), (0.10, 255.0), (0.15, 225.0)] {
        ui.set_time(time);
        ui.input(Input::PointerMove { x, y: 80.0 });
    }
    ui.update(360.0, 160.0);
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/native_deck.png", &renderfi::ImageOptions::new(360, 160)).expect("png");
    let half_way = ui.with_native::<Deck, _>(ui.find("deck").unwrap(), |d, _| d.pos).unwrap();
    ui.input(Input::PointerUp { x: 225.0, y: 80.0, button: PointerButton::Primary });

    // frames until the deck rests: each one only moves the kept pictures
    let mut time = 0.15;
    while ui.is_animating() {
        time += 1.0 / 60.0;
        ui.set_time(time);
        ui.update(360.0, 160.0);
        assert!(ui.stats().styled == 0 && !ui.stats().relayout, "no style and no layout work");
        ui.display_list(); // the frame is shown
    }
    assert!(ui.take_warnings().is_empty());
    let two = ui.screen_rect(ui.find("two").unwrap()).unwrap();
    (half_way, (two.x.round(), two.width.round()))
}
// endregion

// region: parts
use renderfi::native::{InspectBuilder, RegionPath};

struct Mixer {
    levels: Vec<f64>,
}

impl NativeWidget for Mixer {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        for (i, level) in self.levels.iter().enumerate() {
            p.rect(Rect::new(i as f32 * 40.0, (1.0 - *level as f32) * 110.0, 32.0, 10.0), 0xFF80_8080);
        }
    }

    // Called only when a tool asks. Describe what is in view.
    fn inspect(&self, _cx: &WidgetCx, b: &mut InspectBuilder) {
        for (i, level) in self.levels.iter().enumerate() {
            b.begin("fader", i, Rect::new(i as f32 * 40.0, 0.0, 32.0, 120.0)); // kind, id, local rect
            b.label(&format!("Channel {}", i + 1));
            b.edit("level", *level); // a tool can change it
            b.prop("peak", *level * 1.2); // a tool can only read it
            b.var("--mixer-fader"); // the CSS variable that styles it
            b.begin("thumb", "", Rect::new(i as f32 * 40.0, (1.0 - *level as f32) * 110.0, 32.0, 10.0));
            b.end();
            b.end();
        }
    }

    // A tool changed `level` of `fader:<i>`. Do what a drag of the user does.
    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let i = part.index("fader").filter(|&i| i < self.levels.len()).ok_or("no such fader")?;
        let (Value::Float(v), "level") = (value, name) else { return Err(format!("{name} cannot be changed")) };
        cx.emit("mixer.level", format!("{i} {v}")); // the action a drag sends: the app's undo sees it
        self.levels[i] = v.clamp(0.0, 1.0);
        cx.request_repaint();
        Ok(())
    }
}

/// A tool reads the faders and moves one, as the inspector does.
pub fn mixer_parts() -> Vec<String> {
    let mut ui = Ui::new();
    ui.register_native("mixer", "box", vec![], &[], |_| Box::new(Mixer { levels: vec![0.5, 0.25] })).expect("mixer");
    let root = ui.load_markup(r#"<box style="padding: 10"><mixer id="m" style="width: 80; height: 120"/></box>"#).expect("markup");
    ui.set_root(root).expect("root");
    ui.update(200.0, 160.0);
    let m = ui.find("m").expect("the mixer");
    let found = ui.select_regions("#m >> fader[level>0.3]").expect("selector");
    assert_eq!(found, vec![(m, "fader:0".to_string())]);
    ui.set_region_property(m, "fader:1", "level", Value::from("0.8")).expect("a change through the widget");
    ui.take_actions().iter().map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect()
}
// endregion
