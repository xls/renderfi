//! Guide: an inspector with the property-grid widget (docs/guide/widgets.md).
//!
//!   cargo run --release -p renderfi --example guide_propgrid   # -> out/guide/property-grid.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::Widgets;
use rf_widgets::property_grid::{Category, Field, PropValue, PropertyEvent, PropertyObject, PropertySchema};

pub fn main() {
    inspector();
    node_inspector();
}

// region: schema
/// What the app edits. The grid never sees this type: it knows fields by id.
#[derive(Clone, Debug, PartialEq)]
pub struct Lamp {
    pub name: String,
    pub position: [f64; 3],
    pub kind: String,
    pub color: u32,
    pub power: f64,
    pub cone: f64,
    pub shadows: bool,
}

/// The rows of the inspector: categories with fields. A field has an id
/// (yours), a label, a kind and options.
pub fn lamp_schema() -> PropertySchema {
    PropertySchema::new()
        .category(
            Category::new("object", "Object")
                .field(Field::text("name", "Name"))
                .field(Field::vec3("position", "Position").unit(" m").step(0.1).precision(2).labels(&["X", "Y", "Z"]).default([0.0, 0.0, 0.0])),
        )
        .category(
            Category::new("light", "Light")
                .field(Field::choice("kind", "Type", &[("point", "Point"), ("spot", "Spot")]).default("point"))
                .field(Field::color("color", "Color").default(0xFFFF_FFFFu32))
                .field(Field::number("power", "Power").range(0.0, 2000.0).step(10.0).precision(0).unit(" W").slider().default(100.0))
                // shown only while Type is Spot
                .field(Field::angle("cone", "Cone").range(1.0, 180.0).default(45.0).visible_when("kind", "spot"))
                .field(Field::bool("shadows", "Shadows").default(true)),
        )
}

/// How the grid reads an object: one value per field id.
impl PropertyObject for Lamp {
    fn property(&self, id: &str) -> Option<PropValue> {
        Some(match id {
            "name" => self.name.as_str().into(),
            "position" => self.position.into(),
            "kind" => self.kind.as_str().into(),
            "color" => self.color.into(),
            "power" => self.power.into(),
            "cone" => self.cone.into(),
            "shadows" => self.shadows.into(),
            _ => return None,
        })
    }
}

impl Lamp {
    /// Apply a change from the grid. `component`: one number of a vector.
    pub fn set(&mut self, id: &str, component: Option<usize>, value: &PropValue) {
        match (id, component, value) {
            ("name", _, PropValue::Text(s)) => self.name = s.clone(),
            ("position", Some(i), PropValue::Number(x)) => self.position[i] = *x,
            ("position", None, PropValue::Vec3(v)) => self.position = *v,
            ("kind", _, PropValue::Text(s)) => self.kind = s.clone(),
            ("color", _, PropValue::Color(c)) => self.color = *c,
            ("power", _, PropValue::Number(x)) => self.power = *x,
            ("cone", _, PropValue::Number(x)) => self.cone = *x,
            ("shadows", _, PropValue::Bool(b)) => self.shadows = *b,
            _ => {}
        }
    }
}
// endregion

// region: events
const INSPECTOR: &str = r##"
<box class="app">
  <property-grid id="props" class="card grow" search on-change="props" style="padding: 6; min-height: 0"/>
  <text class="muted" text={props.status}/>
</box>"##;

/// The selected lamps and the undo stack: the app owns both.
pub struct Scene {
    pub lamps: Vec<Lamp>,
    pub selected: Vec<usize>,
    /// One entry per finished change: the lamps as they were before it.
    pub undo: Vec<Vec<Lamp>>,
    /// The lamps before the change in progress (a drag, typing).
    before: Option<Vec<Lamp>>,
    /// What "Copy value" put on the clipboard (a real app calls the window's clipboard).
    pub clipboard: String,
}

/// Show the selected lamps: values that differ between them show as "—".
pub fn show_selection(widgets: &mut Widgets, grid: NodeId, scene: &Scene) {
    let lamps: Vec<&dyn PropertyObject> = scene.selected.iter().map(|&i| &scene.lamps[i] as &dyn PropertyObject).collect();
    widgets.property_grid_mut(grid).unwrap().show(&lamps);
}

/// Call it for every action named "props". The grid changed nothing in
/// the scene: the app applies each change to every selected lamp.
pub fn props_action(ui: &mut Ui, widgets: &mut Widgets, grid: NodeId, scene: &mut Scene) {
    for event in widgets.property_events(grid) {
        match event {
            PropertyEvent::Change(c) => {
                // the first step of a change remembers the scene for undo
                let before = scene.before.take().unwrap_or_else(|| scene.lamps.clone());
                for &i in &scene.selected {
                    scene.lamps[i].set(&c.field, c.component, &c.value);
                }
                if c.commit {
                    scene.undo.push(before); // one undo step per drag
                } else {
                    scene.before = Some(before); // a live preview: more will follow
                }
            }
            PropertyEvent::Copy { text, .. } => scene.clipboard = text,
            PropertyEvent::Paste { field } => {
                // the grid sends a Change if the text fits the field
                widgets.paste_property(ui, grid, &field, &scene.clipboard);
            }
            PropertyEvent::Browse { .. } => {} // open a file dialog, then set the value
        }
    }
    ui.set_data("props.status", format!("{} undo steps", scene.undo.len()));
}
// endregion

fn lamp(name: &str, x: f64, power: f64) -> Lamp {
    Lamp { name: name.into(), position: [x, 2.0, 0.5], kind: "spot".into(), color: 0xFFFF_D28A, power, cone: 45.0, shadows: true }
}

/// Feed events and hand every "props" action to the app.
fn run(h: &mut Harness, grid: NodeId, scene: &mut Scene, events: Vec<Input>) {
    for e in events {
        let actions: Vec<Action> = h.input(e);
        if actions.iter().any(|a| &*a.name == "props") {
            props_action(&mut h.ui, &mut h.widgets, grid, scene);
        }
        // paste_property queues its own action
        if h.widgets.take_actions().iter().any(|a| &*a.name == "props") {
            props_action(&mut h.ui, &mut h.widgets, grid, scene);
        }
    }
}

fn inspector() {
    let mut h = Harness::new(base_ui(), INSPECTOR, (380.0, 360.0));
    let grid = h.ui.find("props").unwrap();
    h.widgets.set_property_schema(&mut h.ui, grid, lamp_schema()).unwrap();
    let mut scene = Scene { lamps: vec![lamp("Key", -1.0, 800.0), lamp("Fill", 3.0, 300.0)], selected: vec![0, 1], undo: Vec::new(), before: None, clipboard: String::new() };
    show_selection(&mut h.widgets, grid, &scene);
    h.frame();
    let g = h.widgets.property_grid(grid).unwrap();
    assert!(g.is_mixed("name") && g.is_mixed("position") && g.is_mixed("power") && !g.is_mixed("kind"));
    let (x, y_field, shadows) = (g.editors("position")[0], g.editors("position")[1], g.editors("shadows")[0]);

    // drag the mixed X of both lamps: many previews, one undo step, both lamps get the value
    let (px, py) = h.center_of(x);
    let none = Modifiers::default();
    let mut drag = vec![Input::PointerMove { x: px, y: py }, Input::PointerDown { x: px, y: py, button: PointerButton::Primary, mods: none }];
    drag.extend((1..=5).map(|i| Input::PointerMove { x: px + 8.0 * i as f32, y: py }));
    drag.push(Input::PointerUp { x: px + 40.0, y: py, button: PointerButton::Primary });
    run(&mut h, grid, &mut scene, drag);
    assert_eq!(scene.undo.len(), 1);
    assert_eq!(scene.lamps[0].position[0], scene.lamps[1].position[0]);
    assert_ne!(scene.lamps[0].position[0], -1.0);
    assert_eq!(scene.undo[0][0].position[0], -1.0, "undo has the lamps from before the drag");
    assert!(!h.widgets.property_grid(grid).unwrap().is_mixed("position"));

    // a click is one step
    let (cx, cy) = h.center_of(shadows);
    run(&mut h, grid, &mut scene, vec![Input::PointerMove { x: cx, y: cy }, Input::PointerDown { x: cx, y: cy, button: PointerButton::Primary, mods: none }, Input::PointerUp { x: cx, y: cy, button: PointerButton::Primary }]);
    assert_eq!((scene.undo.len(), scene.lamps[0].shadows, scene.lamps[1].shadows), (2, false, false));

    // Down goes to the next row; typing a number and Enter is one step
    h.ui.focus(Some(y_field));
    let key = |key: Key| Input::Key { key, pressed: true, mods: none };
    run(&mut h, grid, &mut scene, vec![key(Key::Down), key(Key::Down)]); // Position -> Type -> Color
    assert_eq!(h.ui.focused(), Some(h.widgets.property_grid(grid).unwrap().editors("color")[0]));
    h.ui.focus(Some(y_field));
    run(&mut h, grid, &mut scene, vec![key(Key::Enter), Input::Text("7.5".into()), key(Key::Enter)]);
    assert_eq!((scene.undo.len(), scene.lamps[1].position[1]), (3, 7.5));

    // copy and paste go through the app
    assert!(h.widgets.paste_property(&mut h.ui, grid, "power", "650 W"));
    props_action(&mut h.ui, &mut h.widgets, grid, &mut scene);
    assert_eq!((scene.lamps[0].power, scene.lamps[1].power), (650.0, 650.0));
    assert_eq!(h.ui.data("props.status"), Some(&renderfi::Value::from("4 undo steps")));

    // the app changed its objects (undo): show them again; only changed rows are touched
    scene.lamps = scene.undo.pop().unwrap();
    show_selection(&mut h.widgets, grid, &scene);
    h.frame();
    assert!(h.widgets.property_grid(grid).unwrap().is_mixed("power"));
    h.png("property-grid");
}

// region: nodes
const NODE_PAGE: &str = r##"
<box class="app" style="flex-direction: row">
  <box class="card" style="width: 150"><slider id="volume" max="10" value="4"/></box>
  <property-grid id="inspect" class="card grow" filter="m" style="padding: 6; min-height: 0"/>
</box>"##;

/// Show the reflected properties of a UI node. The grid reads the values
/// from the node and sets them when the user edits.
pub fn inspect_node(ui: &mut Ui, widgets: &mut Widgets) {
    let (grid, volume) = (ui.find("inspect").unwrap(), ui.find("volume").unwrap());
    widgets.inspect(ui, grid, &[volume]).unwrap();
}
// endregion

fn node_inspector() {
    let mut h = Harness::new(base_ui(), NODE_PAGE, (520.0, 340.0));
    inspect_node(&mut h.ui, &mut h.widgets);
    h.ui.set(h.ui.find("inspect").unwrap(), "filter", "max").unwrap();
    h.frame();
    let (grid, volume) = (h.ui.find("inspect").unwrap(), h.ui.find("volume").unwrap());
    let g = h.widgets.property_grid(grid).unwrap();
    assert_eq!(g.value("max"), Some(&PropValue::Number(10.0)));
    // the slider's own properties are a category named "slider"; the others come from the spec
    assert!(g.category_node("slider").is_some() && g.category_node("Layout").is_some());
    // typing in the grid sets the node's property
    let max = g.editors("max")[0];
    h.ui.focus(Some(max));
    let none = Modifiers::default();
    h.press(Key::Enter, none);
    h.input(Input::Text("20".into()));
    h.press(Key::Enter, none);
    assert_eq!(h.ui.get(volume, "max").unwrap().as_f32(), Some(20.0));
    h.png("property-grid-node");
}
