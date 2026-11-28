//! Bug hunt: the property grid when its schema changes under an edit.
//! Each `#[ignore]`d test fails because of a real bug.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton};
use rf_widgets::property_grid::{Category, Field, PropValue, PropertyChange, PropertyEvent, PropertySchema};

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

const PAGE: &str = r#"
<box style="flex-direction: column; width: 320; height: 400">
  <input id="outside" style="height: 20"/>
  <property-grid id="grid" on-change="props" style="flex-grow: 1; min-height: 0"/>
</box>"#;

fn changes(events: Vec<PropertyEvent>) -> Vec<PropertyChange> {
    events
        .into_iter()
        .filter_map(|e| match e {
            PropertyEvent::Change(c) => Some(c),
            _ => None,
        })
        .collect()
}

/// The inspector of object A, then of object B (other fields).
fn schema_a() -> PropertySchema {
    PropertySchema::new().category(Category::new("a", "A").field(Field::text("name", "Name")).field(Field::number("size", "Size")))
}

fn schema_b() -> PropertySchema {
    PropertySchema::new().category(Category::new("b", "B").field(Field::text("title", "Title")).field(Field::text("author", "Author")))
}

/// The user types in "name" of object A; then the app shows object B.
fn typing() -> (Test, NodeId) {
    let mut t = Test::open(PAGE);
    let grid = t.by_id("grid");
    t.app.set_property_schema(&mut t.ui, grid, schema_a()).unwrap();
    let g = t.app.property_grid_mut(grid).unwrap();
    g.set_value("name", "Cube");
    g.set_value("size", 2.0);
    t.update();
    let name = t.app.property_grid(grid).unwrap().editors("name")[0];
    t.ui.focus(Some(name));
    t.input(Input::Text("Ball".into()));
    let events = changes(t.app.property_events(grid));
    assert_eq!(events.len(), 1, "the preview of the typing");
    // the app shows another object in the grid while the user types
    // (the selection changed by a key, an undo, a message from a server)
    t.app.set_property_schema(&mut t.ui, grid, schema_b()).unwrap();
    let g = t.app.property_grid_mut(grid).unwrap();
    g.set_value("title", "Report");
    g.set_value("author", "Ann");
    t.update();
    let _ = t.app.property_events(grid);
    (t, grid)
}

/// BUG: the change in progress of a property grid (a drag, typing in a
/// text field) remembers its row as an index. When the app gives the grid
/// another schema meanwhile, the end of the change is reported for the
/// row with that index in the NEW schema: a commit for a field the user
/// never touched, with the `old` value of the other field. An app that
/// records undo steps from commits gets a step that sets "title" back to
/// "Cube".
#[test]
#[ignore = "bug: a property change in progress commits to another field after set_schema"]
fn typing_ends_after_another_schema() {
    let (mut t, grid) = typing();
    // the typing ends (the editor is gone; any event notices it)
    let outside = t.at("outside");
    t.input(Input::PointerMove { x: outside.0, y: outside.1 });
    t.input(Input::PointerDown { x: outside.0, y: outside.1, button: PointerButton::Primary, mods: NONE });
    t.input(Input::PointerUp { x: outside.0, y: outside.1, button: PointerButton::Primary });
    t.update();
    let events = changes(t.app.property_events(grid));
    assert_eq!(events, [], "nobody edited the fields of the new schema");
}

/// The same with Escape: the old text of the other field is written into
/// the new schema's row.
#[test]
#[ignore = "bug: Escape after set_schema writes the old value of another field into the new row"]
fn escape_after_another_schema() {
    let (mut t, grid) = typing();
    t.input(Input::Key { key: Key::Escape, pressed: true, mods: NONE });
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    assert_eq!(g.value("title"), Some(&PropValue::Text("Report".into())), "the title of the new object");
    let events = changes(t.app.property_events(grid));
    assert_eq!(events, [], "nobody edited the fields of the new schema");
}

/// Probe: a pointer drag in a number field across a schema with fewer rows.
#[test]
fn drag_across_a_smaller_schema() {
    let mut t = Test::open(PAGE);
    let grid = t.by_id("grid");
    t.app.set_property_schema(&mut t.ui, grid, schema_a()).unwrap();
    t.app.property_grid_mut(grid).unwrap().set_value("size", 2.0);
    t.update();
    let size = t.app.property_grid(grid).unwrap().editors("size")[0];
    let at = t.center_of(size);
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    t.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: NONE });
    t.input(Input::PointerMove { x: at.0 + 20.0, y: at.1 });
    t.app.set_property_schema(&mut t.ui, grid, PropertySchema::new().category(Category::new("c", "C").field(Field::bool("on", "On")))).unwrap();
    t.update();
    t.input(Input::PointerMove { x: at.0 + 40.0, y: at.1 });
    t.input(Input::PointerUp { x: at.0 + 40.0, y: at.1, button: PointerButton::Primary });
    t.update();
    t.app.set_property_schema(&mut t.ui, grid, PropertySchema::new()).unwrap();
    t.update();
    for k in [Key::Up, Key::Down, Key::Tab, Key::Escape, Key::Enter] {
        t.input(Input::Key { key: k, pressed: true, mods: NONE });
    }
}
