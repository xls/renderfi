//! The property grid: schemas, lazy rows, values of several objects, the
//! two-step change events, the filter, keys, the context menu, and the
//! reflected properties of nodes.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton};
use rf_widgets::property_grid::{Category, Field, MIXED, PropValue, PropertyChange, PropertyEvent, PropertyObject, PropertySchema};
use rf_widgets::{check, color, number, select, slider};

const PAGE: &str = r#"
<box style="flex-direction: column; width: 320; height: 400">
  <input id="outside" style="height: 20"/>
  <property-grid id="grid" on-change="props" style="flex-grow: 1; min-height: 0"/>
</box>"#;

fn schema() -> PropertySchema {
    PropertySchema::new()
        .category(
            Category::new("transform", "Transform")
                .field(Field::vec3("location", "Location").unit(" m").step(0.1).precision(2).default([0.0, 0.0, 0.0]))
                .field(Field::angle("spin", "Spin").default(0.0))
                .field(Field::int("copies", "Copies").range(1.0, 10.0).default(1)),
        )
        .category(
            Category::new("material", "Material")
                .field(Field::color("color", "Base Color").default(0xFF80_8080u32))
                .field(Field::number("roughness", "Roughness").range(0.0, 1.0).step(0.05).slider().default(0.5))
                .field(Field::choice("shading", "Shading", &[("flat", "Flat"), ("smooth", "Smooth")]).default("flat"))
                .field(Field::bool("bevel", "Bevel").default(false))
                .field(Field::number("bevel-width", "Bevel Width").visible_when("bevel", true))
                .field(Field::text("name", "Name"))
                .field(Field::path("texture", "Texture"))
                .field(Field::number("mass", "Mass").read_only())
                .field(Field::number("secret", "Secret").hidden()),
        )
        .category(Category::new("more", "More").collapsed().field(Field::group("light", "Light", vec![Field::number("power", "Power"), Field::bool("shadow", "Shadow")])))
}

fn open() -> (Test, NodeId) {
    let mut t = Test::open(PAGE);
    let grid = t.by_id("grid");
    t.app.set_property_schema(&mut t.ui, grid, schema()).unwrap();
    let g = t.app.property_grid_mut(grid).unwrap();
    g.set_value("location", [1.0, 2.0, 3.0]);
    g.set_value("spin", 45.0);
    g.set_value("copies", 2);
    g.set_value("color", 0xFFB8_7333u32);
    g.set_value("roughness", 0.35);
    g.set_value("shading", "smooth");
    g.set_value("bevel", false);
    g.set_value("bevel-width", 0.1);
    g.set_value("name", "Cube");
    g.set_value("texture", "wood.png");
    g.set_value("mass", 12.0);
    t.update();
    (t, grid)
}

fn editor(t: &Test, grid: NodeId, id: &str, cell: usize) -> NodeId {
    t.app.property_grid(grid).unwrap().editors(id)[cell]
}

fn changes(events: Vec<PropertyEvent>) -> Vec<PropertyChange> {
    events
        .into_iter()
        .filter_map(|e| match e {
            PropertyEvent::Change(c) => Some(c),
            _ => None,
        })
        .collect()
}

fn shown(t: &Test, node: NodeId) -> bool {
    t.ui.layout(node).is_some_and(|l| l.rect.height > 0.0 && l.rect.width > 0.0)
}

#[test]
fn a_second_widgets_in_the_ui_does_not_leave_stale_nodes() {
    let (mut t, grid) = open();
    assert!(t.app.property_grid_mut(grid).unwrap().built_rows() > 0);
    // takes the grid over: its old rows (with their number fields) are
    // destroyed while the new `Widgets` syncs; this once hit a stale handle
    let other = rf_widgets::Widgets::new(&mut t.ui).expect("second widgets");
    drop(other);
    // a `Syncer` takes nothing over
    let syncer = rf_widgets::Syncer::new(&mut t.ui).expect("syncer");
    let ty = t.ui.context().registry().find(t.ui.context().intern("number-field")).unwrap();
    let field = t.ui.context().tree().iter().find(|n| n.ty == ty).map(|n| n.id);
    if let Some(field) = field {
        syncer.sync(&mut t.ui, field).unwrap();
    }
}

#[test]
fn editors_follow_the_schema_and_the_values() {
    let (t, grid) = open();
    let g = t.app.property_grid(grid).unwrap();
    assert_eq!(g.len(), 15);
    assert_eq!(g.editors("location").len(), 3);
    assert_eq!(number::value(&t.ui, g.editors("location")[1]), 2.0);
    assert_eq!(t.ui.get(g.editors("location")[1], "value-text").unwrap().as_str(), Some("2.00 m"));
    assert_eq!(t.ui.get(g.editors("spin")[0], "value-text").unwrap().as_str(), Some("45°"));
    assert_eq!(number::value(&t.ui, g.editors("copies")[0]), 2.0);
    assert_eq!(color::value(&t.ui, g.editors("color")[0]), 0xFFB8_7333);
    assert_eq!(slider::value(&t.ui, g.editors("roughness")[0]), 0.35);
    assert_eq!(select::value(&t.ui, g.editors("shading")[0]), "smooth");
    assert_eq!(select::options(&t.ui, g.editors("shading")[0]).len(), 2);
    assert!(!check::checked(&t.ui, g.editors("bevel")[0]));
    assert_eq!(t.ui.get(g.editors("name")[0], "text").unwrap().as_str(), Some("Cube"));
    assert_eq!(g.editors("texture").len(), 2, "an input and a browse button");
    // hidden, conditional and collapsed rows take no room
    assert!(!shown(&t, g.row_node("secret").unwrap()));
    assert!(!shown(&t, g.row_node("bevel-width").unwrap()));
    assert!(shown(&t, g.row_node("mass").unwrap()));
    assert!(g.is_collapsed("more"));
    assert!(g.editors("power").is_empty(), "rows of a closed category are not built");
    // a value of the wrong kind is refused
    let mut t = t;
    let g = t.app.property_grid_mut(grid).unwrap();
    assert!(!g.set_value("spin", "fast"));
    assert!(!g.set_value("nope", 1.0));
    assert_eq!(g.value("spin"), Some(&PropValue::Number(45.0)));
}

#[test]
fn a_drag_previews_and_commits_once() {
    let (mut t, grid) = open();
    let x = editor(&t, grid, "location", 0);
    let from = t.center_of(x);
    let actions = t.drag_mods(from, (from.0 + 40.0, from.1), Modifiers::default());
    let names = Test::names(&actions);
    assert!(names.iter().filter(|n| *n == "props/preview").count() >= 2, "{names:?}");
    assert_eq!(names.iter().filter(|n| *n == "props/change").count(), 1, "{names:?}");
    assert_eq!(names.last().map(String::as_str), Some("props/change"));
    let events = changes(t.app.property_events(grid));
    let (last, previews) = events.split_last().unwrap();
    assert!(previews.iter().all(|c| !c.commit && c.field == "location" && c.component == Some(0)));
    assert!(last.commit);
    assert_eq!(last.old, Some(PropValue::Vec3([1.0, 2.0, 3.0])), "the value before the drag, for undo");
    let PropValue::Number(v) = last.value else { panic!("{last:?}") };
    assert!(v > 1.0, "{v}");
    assert_eq!(t.app.property_grid(grid).unwrap().value("location"), Some(&PropValue::Vec3([v, 2.0, 3.0])));
    assert!(t.app.property_events(grid).is_empty());
}

#[test]
fn clicks_keys_and_lists_send_one_commit() {
    let (mut t, grid) = open();
    // a checkbox click: one event, and the row that depends on it shows
    let bevel = editor(&t, grid, "bevel", 0);
    let actions = t.click(t.center_of(bevel));
    assert_eq!(Test::names(&actions), ["props/change"]);
    assert_eq!(changes(t.app.property_events(grid)), [PropertyChange { field: "bevel".into(), component: None, value: PropValue::Bool(true), old: Some(PropValue::Bool(false)), commit: true }]);
    let g = t.app.property_grid(grid).unwrap();
    assert!(shown(&t, g.row_node("bevel-width").unwrap()), "visible_when");
    assert_eq!(number::value(&t.ui, g.editors("bevel-width")[0]), 0.1);
    // a key on a focused number: Right adds one step
    let spin = editor(&t, grid, "spin", 0);
    t.ui.focus(Some(spin));
    let actions = t.key(Key::Right);
    assert_eq!(Test::names(&actions), ["props/change"]);
    assert_eq!(changes(t.app.property_events(grid))[0].value, PropValue::Number(50.0));
    // an int stays whole and in range
    let copies = editor(&t, grid, "copies", 0);
    t.ui.focus(Some(copies));
    for _ in 0..12 {
        t.key(Key::Right);
    }
    assert_eq!(changes(t.app.property_events(grid)).last().unwrap().value, PropValue::Int(10));
    // a list choice
    let shading = editor(&t, grid, "shading", 0);
    t.click(t.center_of(shading));
    let rows = t.rows();
    assert_eq!(t.row_texts(), ["Flat", "Smooth"]);
    let actions = t.click(t.center_of(rows[0]));
    assert_eq!(Test::names(&actions), ["props/change"]);
    assert_eq!(changes(t.app.property_events(grid))[0].value, PropValue::Text("flat".into()));
    // a slider press and drag: previews, then one commit
    let rough = editor(&t, grid, "roughness", 0);
    let r = t.rect_of(rough);
    let actions = t.drag_mods((r.x + 10.0, r.y + r.height / 2.0), (r.x + r.width - 4.0, r.y + r.height / 2.0), Modifiers::default());
    let names = Test::names(&actions);
    assert_eq!(names.iter().filter(|n| *n == "props/change").count(), 1, "{names:?}");
    let events = changes(t.app.property_events(grid));
    assert_eq!(events.last().unwrap().value, PropValue::Number(1.0));
    assert_eq!(events.last().unwrap().old, Some(PropValue::Number(0.35)));
}

#[test]
fn typing_text_previews_and_commits_on_enter_or_blur() {
    let (mut t, grid) = open();
    let name = editor(&t, grid, "name", 0);
    t.ui.focus(Some(name)); // like Tab: the text is selected, typing replaces it
    assert_eq!(t.ui.editing(), Some(name));
    t.input(Input::Text("Ball".into()));
    let events = changes(t.app.property_events(grid));
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].value.clone(), events[0].commit), (PropValue::Text("Ball".into()), false));
    let actions = t.key(Key::Enter);
    assert_eq!(Test::names(&actions), ["props/change"]);
    let events = changes(t.app.property_events(grid));
    assert_eq!(events, [PropertyChange { field: "name".into(), component: None, value: PropValue::Text("Ball".into()), old: Some(PropValue::Text("Cube".into())), commit: true }]);
    // blur commits too
    t.ui.focus(Some(name));
    t.input(Input::Text("Cone".into()));
    t.app.property_events(grid);
    let outside = t.at("outside");
    t.click(outside);
    let events = changes(t.app.property_events(grid));
    assert_eq!(events.last().map(|c| (c.value.clone(), c.commit)), Some((PropValue::Text("Cone".into()), true)));
    // Escape brings the old text back
    t.ui.focus(Some(name));
    t.input(Input::Text("Oops".into()));
    t.key(Key::Escape);
    let events = changes(t.app.property_events(grid));
    assert_eq!(events.last().map(|c| (c.value.clone(), c.commit)), Some((PropValue::Text("Cone".into()), true)));
    assert_eq!(t.ui.get(name, "text").unwrap().as_str(), Some("Cone"));
    // a typed number is one commit
    let spin = editor(&t, grid, "spin", 0);
    t.click(t.center_of(spin));
    t.input(Input::Text("90".into()));
    assert!(t.app.property_events(grid).is_empty());
    let actions = t.key(Key::Enter);
    assert_eq!(Test::names(&actions), ["props/change"]);
    assert_eq!(changes(t.app.property_events(grid))[0].value, PropValue::Number(90.0));
}

struct Obj {
    location: [f64; 3],
    bevel: bool,
    name: &'static str,
}

impl PropertyObject for Obj {
    fn property(&self, id: &str) -> Option<PropValue> {
        Some(match id {
            "location" => self.location.into(),
            "bevel" => self.bevel.into(),
            "name" => self.name.into(),
            "shading" => "flat".into(),
            _ => return None,
        })
    }
}

#[test]
fn several_objects_show_mixed_values() {
    let (mut t, grid) = open();
    let a = Obj { location: [1.0, 2.0, 3.0], bevel: true, name: "A" };
    let b = Obj { location: [1.0, 5.0, 3.0], bevel: false, name: "B" };
    t.app.property_grid_mut(grid).unwrap().show(&[&a, &b]);
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    assert!(g.is_mixed("location") && g.is_mixed("bevel") && g.is_mixed("name"));
    assert!(!g.is_mixed("shading"));
    let text = |n: NodeId| t.ui.get(n, "value-text").unwrap().as_str().unwrap().to_string();
    assert_eq!(text(g.editors("location")[0]), "1.00 m", "x is the same in both");
    assert_eq!(text(g.editors("location")[1]), MIXED);
    assert!(t.ui.has_class(g.editors("location")[1], "mixed") && !t.ui.has_class(g.editors("location")[0], "mixed"));
    assert_eq!(t.ui.get(g.editors("name")[0], "placeholder").unwrap().as_str(), Some(MIXED));
    assert_eq!(t.ui.get(g.editors("name")[0], "text").unwrap().as_str(), Some(""));
    assert!(t.ui.has_class(g.editors("bevel")[0], "mixed"));
    // the conditional row hides while its field is mixed
    assert!(!shown(&t, g.row_node("bevel-width").unwrap()));
    // editing a mixed number: one value for all objects
    let y = editor(&t, grid, "location", 1);
    t.click(t.center_of(y));
    t.input(Input::Text("7".into()));
    t.key(Key::Enter);
    let events = changes(t.app.property_events(grid));
    assert_eq!(events, [PropertyChange { field: "location".into(), component: Some(1), value: PropValue::Number(7.0), old: None, commit: true }]);
    let g = t.app.property_grid(grid).unwrap();
    assert!(!g.is_mixed("location"));
    assert_eq!(t.ui.get(g.editors("location")[1], "value-text").unwrap().as_str(), Some("7.00 m"));
}

#[test]
fn categories_and_groups_open_and_close() {
    let (mut t, grid) = open();
    let header = t.app.property_grid(grid).unwrap().category_node("more").unwrap();
    assert!(t.ui.has_class(header, "closed"));
    t.click(t.center_of(header));
    t.ui.set_time(1.0); // past the slide
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    assert!(!g.is_collapsed("more"));
    assert!(!t.ui.has_class(header, "closed"));
    assert_eq!(g.editors("power").len(), 1, "the rows were built when the category opened");
    // the group row closes its rows
    let light = g.row_node("light").unwrap();
    let power = g.row_node("power").unwrap();
    assert!(shown(&t, power));
    t.click(t.center_of(light));
    t.ui.set_time(2.0);
    t.update();
    assert!(t.app.property_grid(grid).unwrap().is_collapsed("light"));
    assert_eq!(t.rect_of(t.ui.context().node(power).unwrap().parent.unwrap()).height, 0.0);
    // from code
    assert!(t.app.property_grid_mut(grid).unwrap().set_collapsed("transform", true));
    t.ui.set_time(3.0);
    t.update();
    assert!(t.ui.has_class(t.app.property_grid(grid).unwrap().category_node("transform").unwrap(), "closed"));
}

/// A category that is shut and opened again in its slide turns where it
/// is and goes back one way, with no jump (the same transitions as the
/// accordion: height to and from `auto`).
#[test]
fn a_category_turns_back_in_its_slide() {
    let (mut t, grid) = open();
    let body = {
        let row = t.app.property_grid(grid).unwrap().row_node("color").unwrap();
        t.ui.context().node(row).unwrap().parent.unwrap()
    };
    t.ui.set_time(1.0);
    t.update();
    let full = t.rect_of(body).height;
    assert!(full > 60.0, "{full}");
    let heights = |t: &mut Test, from: f64, n: usize| -> Vec<f32> {
        (0..n)
            .map(|i| {
                t.ui.set_time(from + i as f64 / 120.0);
                t.update();
                t.rect_of(body).height
            })
            .collect()
    };
    assert!(t.app.property_grid_mut(grid).unwrap().set_collapsed("material", true));
    let shut = heights(&mut t, 1.0, 9);
    assert!(t.app.property_grid_mut(grid).unwrap().set_collapsed("material", false));
    let back = heights(&mut t, 1.0 + 8.0 / 120.0, 30);
    assert!((back[0] - shut[8]).abs() < 0.01, "turns where it is: {shut:?} then {back:?}");
    // a 200 ms ease-in-out slide over `full`: at most about twice a line's step
    let most = 2.0 * full / 24.0 + 0.5;
    for (what, h, dir) in [("shut", &shut, -1.0f32), ("back", &back, 1.0)] {
        for w in h.windows(2) {
            let d = (w[1] - w[0]) * dir;
            assert!(d > -0.01 && d <= most, "{what}: a jump or a turn: {h:?}");
        }
    }
    assert_eq!(back[29], full, "open again: {back:?}");
}

#[test]
fn the_filter_shows_matching_rows() {
    let (mut t, grid) = open();
    t.ui.set(grid, "filter", "be").unwrap();
    t.ui.set_time(1.0);
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    let visible: Vec<&str> = g.fields().filter(|f| shown(&t, g.row_node(&f.id).unwrap())).map(|f| f.id.as_str()).collect();
    assert_eq!(visible, ["bevel"], "Bevel Width matches too, but its condition hides it");
    assert!(!shown(&t, g.category_node("transform").unwrap()), "a category without rows hides");
    // a closed category shows open while its rows match
    t.ui.set(grid, "filter", "POW").unwrap();
    t.ui.set_time(2.0);
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    assert!(shown(&t, g.row_node("power").unwrap()) && shown(&t, g.row_node("light").unwrap()));
    assert!(!shown(&t, g.row_node("shadow").unwrap()));
    assert_eq!(g.editors("power").len(), 1);
    // no filter: everything is back, More is closed again
    t.ui.set(grid, "filter", "").unwrap();
    t.ui.set_time(3.0);
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    assert!(shown(&t, g.row_node("location").unwrap()));
    assert!(t.ui.has_class(g.category_node("more").unwrap(), "closed"));
}

#[test]
fn the_search_box_sets_the_filter() {
    let (mut t, grid) = open();
    t.ui.set(grid, "search", true).unwrap();
    t.update();
    let search = t.ui.context().node(grid).unwrap().children[0];
    assert!(shown(&t, search));
    t.click(t.center_of(search));
    t.input(Input::Text("rough".into()));
    assert_eq!(t.ui.get(grid, "filter").unwrap().as_str(), Some("rough"));
    let g = t.app.property_grid(grid).unwrap();
    assert!(shown(&t, g.row_node("roughness").unwrap()) && !shown(&t, g.row_node("location").unwrap()));
}

#[test]
fn up_and_down_go_between_rows_and_tab_between_editors() {
    let (mut t, grid) = open();
    let y = editor(&t, grid, "location", 1);
    t.ui.focus(Some(y));
    t.key(Key::Down);
    assert_eq!(t.ui.focused(), Some(editor(&t, grid, "spin", 0)));
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.ui.focused(), Some(editor(&t, grid, "color", 0)), "across categories");
    t.key(Key::Up);
    t.key(Key::Up);
    t.key(Key::Up);
    assert_eq!(t.ui.focused(), Some(editor(&t, grid, "location", 0)), "back up: the first number");
    assert!(t.app.property_events(grid).is_empty(), "Up and Down change no value");
    t.key(Key::Tab);
    // (the number is typed in at once: its text field has the keyboard)
    assert_eq!(t.ui.focused().and_then(|f| t.ui.tab_stop(f)), Some(editor(&t, grid, "location", 1)));
    assert!(t.ui.editing().is_some());
    // Down from a text field that is being edited commits it and moves on
    let name = editor(&t, grid, "name", 0);
    t.ui.focus(Some(name));
    t.input(Input::Text("Ball".into()));
    t.key(Key::Down);
    assert_eq!(t.ui.focused(), Some(editor(&t, grid, "texture", 0)));
    assert_eq!(changes(t.app.property_events(grid)).last().map(|c| (c.value.clone(), c.commit)), Some((PropValue::Text("Ball".into()), true)));
    // the conditional row is skipped while hidden
    t.ui.focus(Some(editor(&t, grid, "bevel", 0)));
    t.key(Key::Down);
    assert_eq!(t.ui.focused(), Some(name));
}

#[test]
fn the_context_menu_copies_pastes_and_resets() {
    let (mut t, grid) = open();
    let row = t.app.property_grid(grid).unwrap().row_node("spin").unwrap();
    let r = t.rect_of(row);
    let at = (r.x + 20.0, r.y + r.height / 2.0); // on the label
    let right_click = |t: &mut Test| {
        t.mouse_down_with(at, PointerButton::Secondary, Modifiers::default());
        t.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Secondary });
    };
    right_click(&mut t);
    assert_eq!(t.row_texts(), ["Copy value", "Paste value", "Reset to default"]);
    let rows = t.rows();
    let actions = t.click(t.center_of(rows[0]));
    assert_eq!(Test::names(&actions), ["props/copy"]);
    assert_eq!(t.app.property_events(grid), [PropertyEvent::Copy { field: "spin".into(), text: "45".into() }]);
    // paste: the app answers with its clipboard text
    right_click(&mut t);
    let rows = t.rows();
    t.click(t.center_of(rows[1]));
    assert_eq!(t.app.property_events(grid), [PropertyEvent::Paste { field: "spin".into() }]);
    assert!(!t.app.paste_property(&mut t.ui, grid, "spin", "fast"), "not a number");
    assert!(t.app.paste_property(&mut t.ui, grid, "spin", "90°"));
    assert_eq!(changes(t.app.property_events(grid)), [PropertyChange { field: "spin".into(), component: None, value: PropValue::Number(90.0), old: Some(PropValue::Number(45.0)), commit: true }]);
    assert!(t.app.paste_property(&mut t.ui, grid, "location", "4 5 6"));
    t.update();
    assert_eq!(number::value(&t.ui, editor(&t, grid, "location", 2)), 6.0);
    // reset
    right_click(&mut t);
    let rows = t.rows();
    t.click(t.center_of(rows[2]));
    assert_eq!(changes(t.app.property_events(grid)).last().map(|c| c.value.clone()), Some(PropValue::Number(0.0)));
    assert_eq!(number::value(&t.ui, editor(&t, grid, "spin", 0)), 0.0);
    // a field without a default cannot be reset; a read-only one takes no paste
    assert!(!t.app.reset_property(&mut t.ui, grid, "name"));
    assert!(!t.app.paste_property(&mut t.ui, grid, "mass", "3"));
}

/// A finger held still on a row opens the row's menu, as a right click.
#[test]
fn a_long_press_opens_the_row_menu() {
    let (mut t, grid) = open();
    let row = t.app.property_grid(grid).unwrap().row_node("spin").unwrap();
    let r = t.rect_of(row);
    let (x, y) = (r.x + 20.0, r.y + r.height / 2.0); // on the label
    let finger = |phase| Input::Pointer(renderfi::PointerEvent { phase, x, y, button: PointerButton::Primary, mods: Modifiers::default(), kind: renderfi::PointerKind::Touch, id: 1 });
    t.input(finger(renderfi::PointerPhase::Down));
    assert!(t.popup().is_none());
    t.advance(0.6);
    assert_eq!(t.row_texts(), ["Copy value", "Paste value", "Reset to default"]);
    t.input(finger(renderfi::PointerPhase::Up));
    let rows = t.rows();
    let actions = t.click(t.center_of(rows[0]));
    assert_eq!(Test::names(&actions), ["props/copy"]);
}

#[test]
fn the_browse_button_asks_the_app() {
    let (mut t, grid) = open();
    let button = editor(&t, grid, "texture", 1);
    let actions = t.click(t.center_of(button));
    assert_eq!(Test::names(&actions), ["props/browse"]);
    assert_eq!(t.app.property_events(grid), [PropertyEvent::Browse { field: "texture".into() }]);
}

#[test]
fn read_only_editors_take_no_input() {
    let (mut t, grid) = open();
    let mass = editor(&t, grid, "mass", 0);
    let from = t.center_of(mass);
    t.drag_mods(from, (from.0 + 40.0, from.1), Modifiers::default());
    assert!(t.app.property_events(grid).is_empty());
    assert_eq!(number::value(&t.ui, mass), 12.0);
    // but its number is text to select and copy, as a browser's readonly input
    let r = t.rect_of(mass);
    t.drag_mods((r.x + 2.0, from.1), (r.x + r.width - 2.0, from.1), Modifiers::default());
    let shown = t.ui.selected_text().unwrap_or_default();
    assert!(shown.starts_with("12"), "{shown:?}");
    // its menu: Copy (the selection) and Select All, then the grid's own items
    t.mouse_down_with(from, PointerButton::Secondary, Modifiers::default());
    t.input(Input::PointerUp { x: from.0, y: from.1, button: PointerButton::Secondary });
    assert_eq!(t.row_texts(), ["Copy", "Select All", "Copy value", "Paste value", "Reset to default"]);
    let rows = t.rows();
    t.click(t.center_of(rows[0]));
    assert_eq!(t.ui.take_clipboard_requests(), [renderfi::ClipboardRequest::Set { primary: false, clip: renderfi::Clip { text: shown, html: None } }]);
    assert!(t.app.property_events(grid).is_empty());
}

#[test]
fn only_rows_in_view_are_built_and_only_changed_rows_sync() {
    let mut t = Test::open(PAGE);
    let grid = t.by_id("grid");
    let mut c = Category::new("all", "All");
    for i in 0..500 {
        c = c.field(Field::number(&format!("f{i}"), &format!("Field {i}")));
    }
    let before = t.ui.context().tree().iter().count();
    t.app.set_property_schema(&mut t.ui, grid, PropertySchema::new().category(c)).unwrap();
    let after = t.ui.context().tree().iter().count();
    assert!(after - before < 510, "one node per row before it shows: {}", after - before);
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    let built = g.built_rows();
    assert!((10..40).contains(&built), "{built} rows built for a 380 px view");
    // a value for a row that is out of view builds nothing
    let nodes = t.ui.context().tree().iter().count();
    t.app.property_grid_mut(grid).unwrap().set_value("f400", 3.0);
    t.app.property_grid_mut(grid).unwrap().set_value("f2", 5.0);
    t.update();
    assert_eq!(t.ui.context().tree().iter().count(), nodes);
    assert_eq!(number::value(&t.ui, editor(&t, grid, "f2", 0)), 5.0);
    // scrolling builds the rows that come into view, with their values
    t.ui.set_scroll_offset(grid, 0.0, 400.0 * 26.0 - 100.0);
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    assert!(g.built_rows() > built && g.built_rows() < 2 * built + 20);
    assert_eq!(number::value(&t.ui, g.editors("f400")[0]), 3.0);
}

#[test]
fn a_named_schema_from_the_ui() {
    let mut t = Test::open(r#"<box style="width: 300; height: 300"><property-grid id="grid" schema="thing" style="flex-grow: 1"/></box>"#);
    let grid = t.by_id("grid");
    assert!(t.app.property_grid(grid).unwrap().is_empty());
    t.ui.set_schema("thing", PropertySchema::new().category(Category::new("a", "A").field(Field::bool("on", "On"))));
    t.update();
    assert_eq!(t.app.property_grid(grid).unwrap().len(), 1);
    assert_eq!(t.app.property_grid(grid).unwrap().editors("on").len(), 1);
    // the name gets another schema: the grid follows
    t.ui.set_schema("thing", PropertySchema::new().category(Category::new("a", "A").field(Field::bool("on", "On")).field(Field::text("name", "Name"))));
    t.update();
    assert_eq!(t.app.property_grid(grid).unwrap().len(), 2);
}

#[test]
fn inspecting_nodes_by_reflection() {
    let mut t = Test::open(
        r#"<box style="flex-direction: row; width: 700; height: 500">
             <box style="width: 200; flex-direction: column"><slider id="a" value="0.25"/><slider id="b" value="0.75" max="2"/></box>
             <property-grid id="grid" on-change="props" style="flex-grow: 1"/>
           </box>"#,
    );
    let (grid, a, b) = (t.by_id("grid"), t.by_id("a"), t.by_id("b"));
    t.app.inspect(&mut t.ui, grid, &[a, b]).unwrap();
    t.ui.set(grid, "filter", "max").unwrap(); // a short list: max-width, max-height, max
    t.update();
    let g = t.app.property_grid(grid).unwrap();
    // the type's own properties are a category named like the type
    assert!(g.category_node("slider").is_some() && g.category_node("Layout").is_some());
    assert_eq!(g.value("min"), Some(&PropValue::Number(0.0)));
    assert!(g.is_mixed("max") && g.is_mixed("value") && !g.is_mixed("min"));
    assert_eq!(g.value("width"), Some(&PropValue::Text("auto".into())));
    // an edit sets the property on every node, and the app still hears of it
    let max = editor(&t, grid, "max", 0);
    t.click(t.center_of(max));
    t.input(Input::Text("4".into()));
    let actions = t.key(Key::Enter);
    assert_eq!(Test::names(&actions), ["props/change"]);
    assert_eq!(slider::value(&t.ui, a), 0.25);
    assert_eq!(t.ui.get(a, "max").unwrap().as_f32(), Some(4.0));
    assert_eq!(t.ui.get(b, "max").unwrap().as_f32(), Some(4.0));
    assert!(!t.app.property_grid(grid).unwrap().is_mixed("max"));
    // a change made elsewhere shows in the grid
    t.ui.set(a, "min", -1.0).unwrap();
    t.update();
    assert!(t.app.property_grid(grid).unwrap().is_mixed("min"));
    // an enum of the node type is a list
    assert!(t.app.paste_property(&mut t.ui, grid, "flex-direction", "column"));
    assert_eq!(t.ui.get(b, "flex-direction").unwrap(), renderfi::Value::Atom(t.ui.context().intern("column")));
}

/// A grid whose node was destroyed since the last frame is dropped by the
/// next frame. It once synced the dead node (a debug assert hit it when a
/// page with a grid was replaced).
#[test]
fn a_destroyed_grid_is_dropped_at_the_next_frame() {
    let (mut t, grid) = open();
    assert!(t.app.property_grid(grid).is_some());
    t.ui.destroy(grid).unwrap();
    t.app.frame(&mut t.ui);
    assert!(t.app.property_grid(grid).is_none());
}
