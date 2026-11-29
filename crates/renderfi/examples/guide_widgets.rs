//! The helper functions of rf-widgets, as used in docs/guide/widgets.md.
//!
//!   cargo run --release -p renderfi --example guide_widgets   # -> out/guide/widgets.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Input, Key, Kind, Modifiers, PointerButton, PropDesc, Row, Ui, Value, flags};
use rf_widgets::dock::{Dock, Zone};
use rf_widgets::widgets::shortcut;
use rf_widgets::{Widgets, WidgetsInfo, check, color, number, select, slider};

pub fn main() {
    wiring_demo();
    knob_demo();
    values_demo();
    select_demo();
    ruler_demo();
    dock_demo();
}

// region: widgets-wiring
/// What an app does with widgets. `events` are the `Input`s of one frame.
pub fn wiring(events: Vec<Input>) -> Vec<String> {
    let mut ui = Ui::new();
    // one call: the widget types, the default look and the widgets' behaviour
    let mut widgets = Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap();
    let root = ui.load_markup(r#"<box><slider id="volume" max="100" step="1" value="50" on-change="volume" style="width: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0); // the widgets need a layout before the first input
    widgets.frame(&mut ui);

    let mut app_actions = Vec::new();
    for event in events {
        // Widgets::input is Ui::input plus the widgets' behavior. It returns the actions for the app:
        // value changes and chosen menu items, but not the widgets' own internal actions.
        for action in widgets.input(&mut ui, event) {
            if &*action.name == "volume" {
                app_actions.push(format!("volume = {}", slider::value(&ui, action.node)));
            }
        }
    }
    ui.update(400.0, 100.0);
    widgets.frame(&mut ui); // after every update: new widgets, popups, tooltips. true = draw again
    app_actions
}
// endregion

// region: widgets-attached
/// The same app with the widgets inside the UI: `Ui::input` and `Ui::update` are all it calls.
pub fn wiring_attached(events: Vec<Input>) -> Vec<String> {
    let mut ui = Ui::new();
    Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap().attach(&mut ui);
    let root = ui.load_markup(r#"<box><slider id="volume" max="100" step="1" value="50" on-change="volume" style="width: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0);

    let mut app_actions = Vec::new();
    for event in events {
        for action in ui.input(event) {
            if &*action.name == "volume" {
                app_actions.push(format!("volume = {}", slider::value(&ui, action.node)));
            }
        }
    }
    ui.update(400.0, 100.0);
    // a call that needs the widgets themselves
    let popup_open = Widgets::with(&mut ui, |widgets, _ui| widgets.popup_open());
    assert_eq!(popup_open, Some(false));
    app_actions
}
// endregion

fn wiring_demo() {
    let click = |x| [Input::PointerMove { x, y: 7.0 }, Input::PointerDown { x, y: 7.0, button: PointerButton::Primary, mods: Modifiers::default() }, Input::PointerUp { x, y: 7.0, button: PointerButton::Primary }];
    let actions = wiring(click(150.0).to_vec());
    assert_eq!(actions, ["volume = 77"], "a press at three quarters of the track, snapped to step");
    assert_eq!(wiring_attached(click(150.0).to_vec()), actions, "the widgets in the UI do the same");
}

// region: widget-values
const WIDGETS: &str = r##"
<box class="app">
  <box class="row"><text class="label">select</text>
    <select id="shading" style="width: 120" value="solid" on-change="shading">
      <option value="solid">Solid</option><option value="wire">Wireframe</option><option value="rendered">Rendered</option>
    </select></box>
  <box class="row"><text class="label">slider</text><slider id="rough" class="grow" min="0" max="1" step="0.05" value="0.35" on-change="rough"/></box>
  <box class="row"><text class="label">number-field</text><number-field id="loc" style="width: 120" value="1.25" step="0.1" precision="2" unit=" m" on-change="loc"/></box>
  <box class="row"><text class="label">color-picker</text><color-picker id="base" style="width: 60" value="#b87333" on-change="base"/></box>
  <checkbox id="smooth" checked on-change="smooth">checkbox</checkbox>
  <toggle id="snap" on-change="snap">toggle</toggle>
</box>"##;

/// Every widget keeps its state in properties. These functions read and write them.
pub fn widget_values(ui: &mut Ui) {
    let id = |ui: &Ui, name: &str| ui.find(name).expect("id in the markup");
    let (shading, rough, loc, base, smooth) = (id(ui, "shading"), id(ui, "rough"), id(ui, "loc"), id(ui, "base"), id(ui, "smooth"));

    // select: the chosen option's value, its place in the list, and a way to choose
    assert_eq!(select::value(ui, shading), "solid");
    assert_eq!(select::index(ui, shading), Some(0));
    assert_eq!(select::options(ui, shading).len(), 3);
    select::set_value(ui, shading, "wire").unwrap();

    // slider and number-field: f64 values, kept inside min and max and snapped to step
    slider::set_value(ui, rough, 0.5).unwrap();
    assert_eq!(slider::value(ui, rough), 0.5);
    number::set_value(ui, loc, 2.0).unwrap();
    assert_eq!(number::value(ui, loc), 2.0);
    assert_eq!(number::format_number(2.0, 2, " m"), "2.00 m"); // how the field shows a number
    assert_eq!(rf_widgets::snap(0.37, 0.0, 1.0, 0.05), 0.35); // the rule behind step

    // color-picker: 0xAARRGGBB, straight alpha
    color::set_value(ui, base, 0xFF33_66CC).unwrap();
    assert_eq!(color::to_hex(color::value(ui, base)), "#3366cc");
    assert_eq!(color::parse_hex("#3366cc"), Some(0xFF33_66CC));

    // checkbox and toggle: the core `checked` property
    check::set_checked(ui, smooth, false).unwrap();
    assert!(!check::checked(ui, smooth));

    // every widget property is also a normal property: ui.set and ui.get work, and so do data bindings
    ui.set(loc, "step", 0.5).unwrap();
    assert_eq!(ui.get(loc, "step"), Ok(Value::Float(0.5)));

    // a shortcut text, as written on a menu-item
    assert_eq!(shortcut::parse("Shift+Ctrl+Z"), Some((Key::Char('z'), Modifiers { shift: true, ctrl: true, ..Default::default() })));
}
// endregion

fn values_demo() {
    let mut h = Harness::new(base_ui(), WIDGETS, (520.0, 300.0));
    widget_values(&mut h.ui);
    h.png("widgets");
}

// region: select-from-data
const MODES: &str = r##"
<box class="app">
  <select id="mode" style="width: 160" value="orbit" on-change="mode">
    <repeat each={modes}><option value={item.id} text={item.name}/></repeat>
  </select>
</box>"##;

/// Options from a list: the options change when the list does.
pub fn show_modes(ui: &mut Ui) {
    let modes = [("orbit", "Orbit"), ("fly", "Fly"), ("walk", "Walk")];
    ui.set_list("modes", modes.iter().map(|(id, name)| Row::new(*id).with("id", *id).with("name", *name)).collect());
}
// endregion

fn select_demo() {
    let mut ui = base_ui();
    show_modes(&mut ui);
    let h = Harness::new(ui, MODES, (520.0, 80.0));
    let mode = h.ui.find("mode").unwrap();
    assert_eq!(select::options(&h.ui, mode).len(), 3);
    assert_eq!(select::index(&h.ui, mode), Some(0));
}

// region: ruler
const TIMELINE: &str = r##"
<box class="app">
  <time-ruler id="ruler" start="1" end="250" fps="24" value="48" format="timecode" on-change="frame"/>
</box>"##;

/// The playhead moved by code (the ruler sends "frame" actions when the user scrubs it).
pub fn set_frame(ui: &mut Ui, frame: f64) {
    let ruler = ui.find("ruler").unwrap();
    ui.set(ruler, "value", frame).unwrap();
}
// endregion

fn ruler_demo() {
    let mut h = Harness::new(base_ui(), TIMELINE, (520.0, 80.0));
    set_frame(&mut h.ui, 120.0);
    h.frame();
    let ruler = h.ui.find("ruler").unwrap();
    assert_eq!(h.ui.get(ruler, "value"), Ok(Value::Float(120.0)));
}

// region: dock-api
/// The dock model is the node tree. These calls read and change it.
pub fn dock_api(ui: &mut Ui, dock: &mut Dock) {
    // read
    let areas = dock.areas(ui); // every tab group, in tree order
    let first = areas[0];
    let panels = dock.panels(ui, first).to_vec(); // the panels of one area, in tab order
    assert_eq!(dock.panel_key(ui, panels[0]), "files"); // `id`, else `title-key`, else `title`
    let editor = dock.find_panel(ui, "editor").expect("a panel with id editor");
    assert_eq!(dock.active_panel(ui, first), Some(panels[0]));

    // change: the panel nodes are moved, never rebuilt, so what is inside keeps its state
    dock.activate(ui, panels[1]).unwrap(); // show a tab
    let target = dock.area_of(ui, editor).unwrap();
    dock.move_panel(ui, panels[1], target, Zone::Right).unwrap(); // a new area right of the editor
    dock.toggle_maximize(ui, target).unwrap(); // fill the dock with one area (again: back)
    dock.toggle_maximize(ui, target).unwrap();

    // save and restore a layout as one line of text
    let saved = dock.save(ui);
    dock.restore(ui, &saved).unwrap();
    assert_eq!(dock.save(ui), saved);
}
// endregion

fn dock_demo() {
    let markup = r##"
    <box class="app" style="padding: 0">
      <dock id="dock" class="grow">
        <dock-split axis="row">
          <dock-area size="150">
            <dock-panel id="files" title="Files"><text>main.rs</text></dock-panel>
            <dock-panel id="search" title="Search"><text>No results</text></dock-panel>
          </dock-area>
          <dock-area><dock-panel id="editor" title="Editor"><text>fn main() &#123;&#125;</text></dock-panel></dock-area>
        </dock-split>
      </dock>
    </box>"##;
    let mut h = Harness::new(base_ui(), markup, (520.0, 240.0));
    let node = h.ui.find("dock").unwrap();
    let mut dock = Dock::attach(&mut h.ui, node).unwrap();
    h.frame();
    dock_api(&mut h.ui, &mut dock);
    h.frame();
    h.no_problems("dock-api");
}

// region: custom-widget
/// Your own widget type: a `box` with a `value` property and defaults for its size, look, cursor
/// and handler. Markup can use it by name, CSS can still change every default, and its events come
/// back as actions like those of any node. (From C: `rfRegisterType`.)
pub fn register_knob(ui: &mut Ui) -> Result<(), renderfi::Error> {
    let value = PropDesc::new("value", Kind::Float, 0.5).with_flags(flags::PAINT).with_doc("0 to 1");
    let defaults: [(&str, Value); 6] = [
        ("width", "24px".into()),
        ("height", "24px".into()),
        ("border-radius", "12".into()),
        ("background-color", "#4a8cff".into()),
        ("on-drag", "knob.turn".into()), // a default handler: every knob sends this action when dragged
        ("role", "slider".into()),
    ];
    ui.context_mut().add_type("knob", "box", "A round knob you drag up and down.", &defaults, vec![value])?;
    Ok(())
}

/// The app turns the value. The knob has no code of its own: it is a node type.
pub fn knob_action(ui: &mut Ui, a: &renderfi::Action, start: &mut f32) {
    if &*a.name != "knob.turn" {
        return;
    }
    if a.event == "drag-start" {
        *start = ui.get(a.node, "value").ok().and_then(|v| v.as_f32()).unwrap_or(0.5);
    }
    let v = (*start - a.dy * 0.01).clamp(0.0, 1.0);
    ui.set(a.node, "value", v).unwrap();
    ui.set(a.node, "opacity", 0.3 + 0.7 * v).unwrap(); // show it
}
// endregion

fn knob_demo() {
    let mut ui = base_ui();
    register_knob(&mut ui).unwrap();
    let mut h = Harness::new(ui, r#"<box class="app"><knob id="gain" value="0.8"/></box>"#, (200.0, 100.0));
    let gain = h.ui.find("gain").unwrap();
    assert_eq!(h.ui.get(gain, "value"), Ok(Value::Float(0.8)));
    let (mut start, from) = (0.0, h.center("gain"));
    for a in h.drag(from, (from.0, from.1 - 30.0)) {
        knob_action(&mut h.ui, &a, &mut start);
    }
    assert!(h.ui.get(gain, "value").unwrap().as_f32().unwrap() > 0.99);
    h.no_problems("knob");
}
