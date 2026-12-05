//! What screen readers ask beyond the basics, over D-Bus on a private bus
//! (never the user's session bus): screen coordinates, character extents,
//! writing from the screen reader, relations, tables, a terminal, several
//! windows, and how often snapshots are sent. The last test runs the real
//! registry and libatspi (Orca's client library) when they are installed.

#![cfg(target_os = "linux")]

mod common;

use common::*;
use renderfi::{Action, ClipboardRequest, Input, Key, Modifiers, NodeId, Ui};
use rf_access::{Bridge, MAIN, Options};
use rf_dbus::{Connection, Message, PrivateBus, Value};
use rf_widgets::Widgets;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const W: f32 = 400.0;
const H: f32 = 600.0;

// AT-SPI numbers the tests check
const ROLE_TABLE: u32 = 55;
const ROLE_TABLE_CELL: u32 = 56;
const ROLE_COLUMN_HEADER: u32 = 57;
const ROLE_TERMINAL: u32 = 60;
const ROLE_TREE_TABLE: u32 = 66;
const ROLE_TREE_ITEM: u32 = 91;
const ROLE_STATUS_BAR: u32 = 54;
const ROLE_PUSH_BUTTON: u32 = 43;
const ROLE_SLIDER: u32 = 51;
const ROLE_FRAME: u32 = 23;
const COORDS_SCREEN: u32 = 0;
const COORDS_WINDOW: u32 = 1;
const LINE_START: u32 = 5;

/// A UI with the widgets, laid out.
fn widgets_ui(markup: &str) -> (Ui, Widgets) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let widgets = Widgets::new(&mut ui).unwrap();
    let mut t = (ui, widgets);
    frame(&mut t);
    t
}

/// Updates until the widgets are done, then draws: native widgets (the
/// data grid) learn their size when they paint, as in an app.
fn frame((ui, widgets): &mut (Ui, Widgets)) {
    for _ in 0..4 {
        ui.update(W, H);
        if !widgets.frame(ui) {
            break;
        }
    }
    ui.render(W as u32, H as u32, 1.0);
}

/// Waits until the screen reader's requests made actions (after the
/// widgets took theirs), and returns those actions.
fn asked(bridge: &mut Bridge, (ui, widgets): &mut (Ui, Widgets), what: &str, done: impl Fn(&Ui, &[Action]) -> bool) -> Vec<Action> {
    let mut got = Vec::new();
    wait_for(what, || {
        let a = bridge.actions(ui);
        got.extend(widgets.handle_all(ui, a));
        ui.update(W, H);
        done(ui, &got)
    });
    got
}

fn ints(v: &[Value]) -> Vec<i32> {
    v.iter().map(|x| x.as_i64().unwrap() as i32).collect()
}

fn rect(ui: &Ui, n: NodeId) -> (i32, i32, i32, i32) {
    let r = ui.layout(n).unwrap().rect;
    (r.x.round() as i32, r.y.round() as i32, r.width.round() as i32, r.height.round() as i32)
}

/// The relations of an object: (type, target paths).
fn relations(sr: &mut Reader, path: &str) -> Vec<(u32, Vec<String>)> {
    let r = sr.call(path, "Accessible", "GetRelationSet", &[]);
    r[0].items().iter().map(|e| (e.items()[0].as_i64().unwrap() as u32, e.items()[1].items().iter().map(|t| t.items()[1].as_str().unwrap().to_string()).collect())).collect()
}

const FORM: &str = r#"<box style="flex-direction: column; width: 300; gap: 4">
  <box id="save" on-click="save" style="height: 20; width: 60"><text>Save</text></box>
  <text id="para" style="width: 90">Hello wide world, this text wraps</text>
  <box style="flex-direction: row; height: 24"><text id="lbl">Name</text><input id="name" text="hello" style="width: 150"/></box>
  <text id="err">Too short</text>
  <input id="mail" text="a@b" described-by="err" labelled-by="mail-label" style="height: 20"/>
  <text id="mail-label">Mail</text>
  <box id="tab" role="tab" on-click="tab" controls="panel" style="height: 20"><text>One</text></box>
  <box id="panel" role="tabpanel" label="Panel" style="height: 10"/>
  <box role="radiogroup" label="Size" style="flex-direction: row">
    <box id="r1" role="radio" on-click="r" label="Small" style="width: 20; height: 20"/>
    <box id="r2" role="radio" on-click="r" label="Large" style="width: 20; height: 20"/>
  </box>
  <slider id="rough" min="0" max="1" step="0.05" value="0.35" label="Roughness" on-change="roughness" style="width: 100"/>
</box>"#;

#[test]
fn coordinates_text_writes_and_relations() {
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut t = widgets_ui(FORM);
    let (mut bridge, mut sr) = connect(&bus, Options { snapshots_per_second: u32::MAX, ..Options::new("Test App") });
    bridge.update(&t.0, false);
    let save = sr.find(ROLE_PUSH_BUTTON, "Save");
    let (x, y, w, h) = rect(&t.0, t.0.find("save").unwrap());

    // screen coordinates: X11 tells where the window is, in device pixels
    bridge.set_geometry(Some((100, 50)), 2.0);
    assert_eq!(ints(sr.call(&save, "Component", "GetExtents", &[Value::U32(COORDS_SCREEN)])[0].items()), [100 + 2 * x, 50 + 2 * y, 2 * w, 2 * h]);
    assert_eq!(ints(sr.call(&save, "Component", "GetExtents", &[Value::U32(COORDS_WINDOW)])[0].items()), [2 * x, 2 * y, 2 * w, 2 * h]);
    let hit = sr.call(&save, "Component", "Contains", &[Value::I32(100 + 2 * x + 2), Value::I32(50 + 2 * y + 2), Value::U32(COORDS_SCREEN)]);
    assert_eq!(hit, [Value::Bool(true)]);
    // Wayland does not: the window's own logical pixels
    bridge.set_geometry(None, 2.0);
    assert_eq!(ints(sr.call(&save, "Component", "GetExtents", &[Value::U32(COORDS_SCREEN)])[0].items()), [x, y, w, h]);

    // character extents from the glyphs, lines as drawn (it wraps)
    let para = sr.find(29, "Hello wide world, this text wraps");
    let node_ext = ints(sr.call(&para, "Component", "GetExtents", &[Value::U32(COORDS_WINDOW)])[0].items());
    let c0 = ints(&sr.call(&para, "Text", "GetCharacterExtents", &[Value::I32(0), Value::U32(COORDS_WINDOW)]));
    let c1 = ints(&sr.call(&para, "Text", "GetCharacterExtents", &[Value::I32(1), Value::U32(COORDS_WINDOW)]));
    assert!(c0[2] > 0 && c0[2] < node_ext[2] / 3, "a character is narrow: {c0:?} in {node_ext:?}");
    assert!(c1[0] >= c0[0] + c0[2] - 1, "the next one is to its right: {c0:?} {c1:?}");
    let line = sr.call(&para, "Text", "GetTextAtOffset", &[Value::I32(0), Value::U32(LINE_START)]);
    let first = line[0].as_str().unwrap().to_string();
    assert!(first.starts_with("Hello") && first.len() < 20, "the first drawn line: {first:?}");
    let next = sr.call(&para, "Text", "GetTextAfterOffset", &[Value::I32(0), Value::U32(LINE_START)]);
    assert_eq!(next[1], Value::I32(first.chars().count() as i32), "the next line starts where it ends");
    let at = sr.call(&para, "Text", "GetOffsetAtPoint", &[Value::I32(c1[0] + c1[2] / 2), Value::I32(c1[1] + c1[3] / 2), Value::U32(COORDS_WINDOW)]);
    assert_eq!(at, [Value::I32(1)]);
    let outside = sr.call(&para, "Text", "GetOffsetAtPoint", &[Value::I32(-50), Value::I32(-50), Value::U32(COORDS_WINDOW)]);
    assert_eq!(outside, [Value::I32(-1)]);

    // writing from the screen reader: the caret, the selection, edits
    let name_node = t.0.find("name").unwrap();
    let walk = sr.walk();
    let entry = |name: &str| walk.iter().find(|(_, r, n)| *r == 79 && n == name).unwrap_or_else(|| panic!("no entry {name}: {walk:#?}")).0.clone();
    let (name, mail) = (entry("Name"), entry("Mail"));
    assert_eq!(sr.call(&name, "Text", "SetCaretOffset", &[Value::I32(2)]), [Value::Bool(true)]);
    asked(&mut bridge, &mut t, "the caret", |ui, _| ui.selection() == Some((name_node, 2, 2)));
    assert_eq!(sr.call(&name, "Text", "SetSelection", &[Value::I32(0), Value::I32(1), Value::I32(3)]), [Value::Bool(true)]);
    asked(&mut bridge, &mut t, "the selection", |ui, _| ui.selection() == Some((name_node, 1, 3)));
    let text_of = |ui: &Ui| ui.get(name_node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    assert_eq!(sr.call(&name, "EditableText", "InsertText", &[Value::I32(5), Value::str("!?"), Value::I32(1)]), [Value::Bool(true)]);
    asked(&mut bridge, &mut t, "the insert", |ui, _| text_of(ui) == "hello!");
    assert_eq!(sr.call(&name, "EditableText", "DeleteText", &[Value::I32(0), Value::I32(1)]), [Value::Bool(true)]);
    asked(&mut bridge, &mut t, "the delete", |ui, _| text_of(ui) == "ello!");
    // copy, cut and paste: as the keys, requests of the UI for the
    // window's clipboard
    let mut clips = Vec::new();
    sr.call(&name, "EditableText", "CopyText", &[Value::I32(0), Value::I32(2)]);
    wait_for("the copy's request", || {
        bridge.actions(&mut t.0);
        clips.extend(t.0.take_clipboard_requests());
        !clips.is_empty()
    });
    assert!(matches!(&clips[0], ClipboardRequest::Set { primary: false, clip } if clip.text == "el"), "{clips:?}");
    assert_eq!(t.0.selected_text().as_deref(), Some("el"));
    assert_eq!(sr.call(&name, "EditableText", "PasteText", &[Value::I32(1)]), [Value::Bool(true)]);
    clips.clear();
    wait_for("the paste's request", || {
        bridge.actions(&mut t.0);
        clips.extend(t.0.take_clipboard_requests());
        !clips.is_empty()
    });
    assert!(matches!(clips[0], ClipboardRequest::Paste { primary: false, .. }), "{clips:?}");
    assert_eq!(t.0.selection(), Some((name_node, 1, 1)));

    // a slider's value from the screen reader: the widget sets it and sends on-change
    let rough = sr.find(ROLE_SLIDER, "Roughness");
    let set = Message::call(Some(&sr.app), &rough, rf_dbus::PROPERTIES, "Set").with_args(&[Value::str("org.a11y.atspi.Value"), Value::str("CurrentValue"), Value::variant(Value::F64(0.8))]);
    sr.c.call(set, T).unwrap();
    let got = asked(&mut bridge, &mut t, "the new value", |_, a| !a.is_empty());
    assert_eq!((&*got[0].name, got[0].event), ("roughness", "change"));
    assert_eq!(rf_widgets::slider::value(&t.0, t.0.find("rough").unwrap()), 0.8);

    // relations, both ways
    frame(&mut t);
    bridge.update(&t.0, true);
    let path_of = |sr: &mut Reader, role: u32, name: &str| sr.find(role, name);
    let lbl = path_of(&mut sr, 29, "Name");
    assert!(relations(&mut sr, &name).contains(&(2, vec![lbl.clone()])), "labelled by: {:?}", relations(&mut sr, &name));
    assert!(relations(&mut sr, &lbl).contains(&(1, vec![name.clone()])), "label for");
    let (err, mail_label) = (path_of(&mut sr, 29, "Too short"), path_of(&mut sr, 29, "Mail"));
    let rel = relations(&mut sr, &mail);
    assert!(rel.contains(&(2, vec![mail_label])) && rel.contains(&(18, vec![err.clone()])), "{rel:?}");
    assert_eq!(sr.prop(&mail, "Accessible", "Description"), Value::str("Too short"));
    assert!(relations(&mut sr, &err).contains(&(17, vec![mail.clone()])), "description for");
    let (tab, panel) = (path_of(&mut sr, 37, "One"), path_of(&mut sr, 39, "Panel"));
    assert!(relations(&mut sr, &tab).contains(&(3, vec![panel.clone()])), "controller for");
    assert!(relations(&mut sr, &panel).contains(&(4, vec![tab])), "controlled by");
    let (r1, r2) = (path_of(&mut sr, 44, "Small"), path_of(&mut sr, 44, "Large"));
    assert!(relations(&mut sr, &r2).contains(&(5, vec![r1, r2.clone()])), "member of: {:?}", relations(&mut sr, &r2));
}

const TABLES: &str = r#"<box style="flex-direction: column; width: 400; height: 600">
  <data-grid id="grid" label="Parts" style="height: 200"/>
  <tree-view id="tree" label="Layers" style="width: 380; height: 200" row-height="24">
    <tree-columns>
      <tree-column>Name</tree-column>
      <tree-column width="80">Size</tree-column>
    </tree-columns>
    <tree-template>
      <tree-cell><tree-indent/><tree-twirl/><tree-label/></tree-cell>
      <tree-cell><text text={item.size}/></tree-cell>
    </tree-template>
  </tree-view>
</box>"#;

#[test]
fn grids_and_tree_tables_are_tables() {
    use rf_widgets::datagrid::{self, Column, VecSource};
    use rf_widgets::tree_view::TreeModel;
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut t = widgets_ui(TABLES);
    let grid = t.0.find("grid").unwrap();
    let mut source = VecSource::new(vec![Column::text("Name").width(120.0), Column::number("Qty", 0).width(80.0)]);
    source.extend((0..500i32).map(|i| vec![format!("part {i}").into(), i.into()]));
    assert!(datagrid::set_source(&mut t.0, grid, Box::new(source)));
    let tree = t.0.find("tree").unwrap();
    let mut m = TreeModel::new();
    for i in 0..40 {
        let id = m.add(None, format!("Layer {i}"));
        m.set_field(id, "size", format!("{} KB", i * 3));
    }
    t.1.set_tree_model(&mut t.0, tree, m).unwrap();
    frame(&mut t);
    let (mut bridge, mut sr) = connect(&bus, Options::new("Test App"));
    bridge.update(&t.0, false);

    // the data grid: all its rows, only some made
    let table = sr.find(ROLE_TABLE, "Parts");
    assert_eq!(sr.prop(&table, "Table", "NRows"), Value::I32(500));
    assert_eq!(sr.prop(&table, "Table", "NColumns"), Value::I32(2));
    let cell = sr.call(&table, "Table", "GetAccessibleAt", &[Value::I32(3), Value::I32(1)])[0].items()[1].as_str().unwrap().to_string();
    assert_eq!(sr.role(&cell), ROLE_TABLE_CELL);
    assert_eq!(sr.call(&cell, "Text", "GetText", &[Value::I32(0), Value::I32(-1)]), [Value::str("3")]);
    assert_eq!(sr.prop(&cell, "TableCell", "Position"), Value::Struct(vec![Value::I32(3), Value::I32(1)]));
    assert_eq!(sr.prop(&cell, "TableCell", "Table").items()[1].as_str(), Some(table.as_str()));
    let header = sr.call(&table, "Table", "GetColumnHeader", &[Value::I32(1)])[0].items()[1].as_str().unwrap().to_string();
    assert_eq!((sr.role(&header), sr.name(&header)), (ROLE_COLUMN_HEADER, "Qty".to_string()));
    let headers = sr.call(&cell, "TableCell", "GetColumnHeaderCells", &[]);
    assert_eq!(headers[0].items()[0].items()[1].as_str(), Some(header.as_str()));
    assert_eq!(ints(&sr.call(&cell, "TableCell", "GetRowColumnSpan", &[])), [3, 1, 1, 1]);
    assert_eq!(sr.call(&table, "Table", "GetIndexAt", &[Value::I32(3), Value::I32(1)]), [Value::I32(7)]);
    // a row far below is not made: no object, but it is counted
    assert_eq!(sr.call(&table, "Table", "GetAccessibleAt", &[Value::I32(400), Value::I32(0)])[0].items()[1].as_str(), Some("/org/a11y/atspi/null"));

    // the tree with columns: a tree table
    let tt = sr.find(ROLE_TREE_TABLE, "Layers");
    assert_eq!(sr.prop(&tt, "Table", "NRows"), Value::I32(40));
    assert_eq!(sr.prop(&tt, "Table", "NColumns"), Value::I32(2));
    let size = sr.call(&tt, "Table", "GetAccessibleAt", &[Value::I32(2), Value::I32(1)])[0].items()[1].as_str().unwrap().to_string();
    assert_eq!((sr.role(&size), sr.name(&size)), (ROLE_TABLE_CELL, "6 KB".to_string()));
    assert_eq!(sr.prop(&size, "TableCell", "Position"), Value::Struct(vec![Value::I32(2), Value::I32(1)]));
    let name_header = sr.call(&tt, "Table", "GetColumnHeader", &[Value::I32(0)])[0].items()[1].as_str().unwrap().to_string();
    assert_eq!(sr.name(&name_header), "Name");
}

#[test]
fn a_terminal_is_text_with_a_caret_and_snapshots_are_throttled() {
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="width: 300; height: 200"><box id="term" role="terminal" label="Terminal" focusable value-text="$ ls" caret-offset="4" style="flex-grow: 1"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let term_node = ui.find("term").unwrap();
    ui.focus(Some(term_node));
    ui.update(300.0, 200.0);
    let woken = Arc::new(Mutex::new(0));
    let w = woken.clone();
    let opts = Options { force: true, a11y_address: Some(bus.address().into()), snapshots_per_second: 4, ..Options::new("Test App") };
    let mut bridge = Bridge::start(opts, move || *w.lock().unwrap() += 1);
    wait_for("the bridge to start", || bridge.is_active());
    let mut sr = reader_of(&bus);
    bridge.update(&ui, false);
    let term = sr.find(ROLE_TERMINAL, "Terminal");
    assert_eq!(sr.call(&term, "Text", "GetText", &[Value::I32(0), Value::I32(-1)]), [Value::str("$ ls")]);
    assert_eq!(sr.prop(&term, "Text", "CaretOffset"), Value::I32(4));

    // new output soon after: held back (no input), then sent when the timer wakes the loop
    let output = |ui: &mut Ui, text: &str, caret: i64| {
        ui.set(term_node, "value-text", text).unwrap();
        ui.set(term_node, "caret-offset", caret).unwrap();
        ui.update(300.0, 200.0);
    };
    output(&mut ui, "$ ls\nsrc", 8);
    let before = *woken.lock().unwrap();
    bridge.update(&ui, true);
    assert_eq!(sr.call(&term, "Text", "GetText", &[Value::I32(0), Value::I32(-1)]), [Value::str("$ ls")], "held back");
    wait_for("the timer to wake the loop", || *woken.lock().unwrap() > before);
    bridge.update(&ui, false);
    let ins = sr.event(&term, "TextChanged", "insert");
    assert_eq!((&ins[1], &ins[3]), (&Value::I32(4), &Value::variant(Value::str("\nsrc"))));
    assert_eq!(sr.event(&term, "TextCaretMoved", "")[1], Value::I32(8));

    // after input it goes at once
    output(&mut ui, "$ ls\nsrc\n$ ", 11);
    ui.input(Input::Key { key: Key::Char('x'), pressed: true, mods: Modifiers::default() });
    bridge.update(&ui, true);
    let ins = sr.event(&term, "TextChanged", "insert");
    assert_eq!(ins[3], Value::variant(Value::str("\n$ ")));
}


#[test]
fn each_window_is_a_frame_of_one_app() {
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let make = |markup: &str| {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 100.0);
        ui
    };
    let mut canvas = make(r#"<box style="width: 200"><box id="add" on-click="add" style="height: 20"><text>Add</text></box></box>"#);
    let mut tools = make(r#"<box style="width: 200"><box id="red" on-click="pick" style="height: 20"><text>Red</text></box></box>"#);
    let (mut bridge, mut sr) = connect(&bus, Options { snapshots_per_second: u32::MAX, ..Options::new("Paint") });
    let (k1, k2) = (7, 9);
    for (k, title, ui) in [(k1, "Canvas", &canvas), (k2, "Tools", &tools)] {
        let mut w = bridge.window(k);
        w.set_window(title, k == k1);
        w.update(ui, true);
    }
    let frames = sr.children(ROOT);
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert_eq!((sr.role(&frames[0]), sr.name(&frames[0]), sr.name(&frames[1])), (ROLE_FRAME, "Canvas".to_string(), "Tools".to_string()));
    assert_eq!(sr.call(&frames[1], "Accessible", "GetIndexInParent", &[]), [Value::I32(1)]);
    // a press in the tools window comes back for that window only
    let red = sr.find(ROLE_PUSH_BUTTON, "Red");
    assert!(red.contains("/w9n"), "{red}");
    sr.call(&red, "Action", "DoAction", &[Value::I32(0)]);
    let mut got = Vec::new();
    wait_for("the press", || {
        got.extend(bridge.window(k2).actions(&mut tools));
        !got.is_empty()
    });
    assert_eq!(&*got[0].name, "pick");
    assert!(bridge.window(k1).actions(&mut canvas).is_empty() && bridge.window(MAIN).requests().is_empty());
    // the tools window closes: its frame goes
    bridge.window(k2).close();
    let ev = sr.event(ROOT, "ChildrenChanged", "remove");
    assert_eq!(ev[3].unwrap_variant().items()[1].as_str(), Some(frames[1].as_str()));
    assert_eq!(sr.children(ROOT), [frames[0].clone()]);
}

/// libatspi (what Orca uses), through Python, on the new interfaces.
const LIBATSPI_FEATURES: &str = r#"
import sys, gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
desktop = Atspi.get_desktop(0)
apps = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
app = next((a for a in apps if a is not None and a.get_name() == 'Feature App'), None)
if app is None:
    print('no app'); sys.exit(1)
found = {}
def walk(o):
    found.setdefault((o.get_role_name(), o.get_name()), o)
    for i in range(o.get_child_count()):
        walk(o.get_child_at_index(i))
walk(app)
print('frames', app.get_child_count())
name = next(o for (r, n), o in found.items() if r == 'entry' and n == 'Name')
for rel in name.get_relation_set():
    print('relation', rel.get_relation_type().value_nick, rel.get_target(0).get_name())
mail = next(o for (r, n), o in found.items() if r == 'entry' and n == 'Mail')
print('description', mail.get_description())
for rel in mail.get_relation_set():
    print('relation', rel.get_relation_type().value_nick, rel.get_target(0).get_name())
para = found[('label', 'Hello wide world, this text wraps')]
ext = para.get_extents(Atspi.CoordType.WINDOW)
ch = Atspi.Text.get_character_extents(para, 0, Atspi.CoordType.WINDOW)
print('narrow', 0 < ch.width < ext.width / 3)
line = Atspi.Text.get_string_at_offset(para, 0, Atspi.TextGranularity.LINE)
print('line', repr(line.content))
print('offset', Atspi.Text.get_offset_at_point(para, ch.x + 1, ch.y + 1, Atspi.CoordType.WINDOW))
grid = found[('table', 'Parts')]
print('table', Atspi.Table.get_n_rows(grid), Atspi.Table.get_n_columns(grid))
cell = Atspi.Table.get_accessible_at(grid, 2, 1)
print('cell', Atspi.Text.get_text(cell, 0, -1), Atspi.TableCell.get_position(cell))
print('span', Atspi.TableCell.get_row_column_span(cell))
print('header', Atspi.Table.get_column_header(grid, 0).get_name())
slider = found[('slider', 'Roughness')]
print('set', Atspi.Value.set_current_value(slider, 0.5))
term = found[('terminal', 'Terminal')]
print('terminal', repr(Atspi.Text.get_text(term, 0, -1)), Atspi.Text.get_caret_offset(term))
print('caret', Atspi.Text.set_caret_offset(name, 3))
"#;

/// With the real registry and libatspi: relations, character extents,
/// tables, values, the terminal, and a second window.
#[test]
fn libatspi_reads_the_new_interfaces() {
    let registryd = ["/usr/lib/at-spi2-registryd", "/usr/libexec/at-spi2-registryd", "/usr/lib/at-spi2-core/at-spi2-registryd"].into_iter().find(|p| std::path::Path::new(p).exists());
    let has_gi = std::process::Command::new("python3").args(["-I", "-c", "import gi; gi.require_version('Atspi', '2.0')"]).output().is_ok_and(|o| o.status.success());
    let (Some(registryd), true, Some(bus)) = (registryd, has_gi, PrivateBus::start()) else {
        eprintln!("at-spi2-registryd, python3 gi with Atspi, or dbus-daemon not found: skipped");
        return;
    };
    let env = [("DBUS_SESSION_BUS_ADDRESS", bus.address()), ("AT_SPI_BUS_ADDRESS", bus.address()), ("GSETTINGS_BACKEND", "memory"), ("NO_AT_BRIDGE", "1")];
    let mut registry = std::process::Command::new(registryd).envs(env).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut c = Connection::open(bus.address()).unwrap();
    wait_for("the registry", || {
        let m = Message::call(Some(rf_dbus::BUS_NAME), rf_dbus::BUS_PATH, rf_dbus::BUS_NAME, "NameHasOwner").with_args(&[Value::str("org.a11y.atspi.Registry")]);
        c.call(m, T).is_ok_and(|r| r.args().unwrap()[0] == Value::Bool(true))
    });

    let markup = FORM.replace(r#"<slider"#, r#"<data-grid id="grid" label="Parts" style="height: 120"/><box role="terminal" label="Terminal" value-text="$ make" caret-offset="6" style="height: 20"/><slider"#);
    let mut t = widgets_ui(&markup);
    let mut source = rf_widgets::datagrid::VecSource::new(vec![rf_widgets::datagrid::Column::text("Name").width(120.0), rf_widgets::datagrid::Column::number("Qty", 0).width(80.0)]);
    source.extend((0..100i32).map(|i| vec![format!("part {i}").into(), i.into()]));
    let grid = t.0.find("grid").unwrap();
    rf_widgets::datagrid::set_source(&mut t.0, grid, Box::new(source));
    frame(&mut t);
    let mut second = Ui::with_threads(1);
    let r = second.load_markup(r#"<box><text>Second</text></box>"#).unwrap();
    second.set_root(r).unwrap();
    second.update(100.0, 50.0);
    let opts = Options { force: true, a11y_address: Some(bus.address().into()), ..Options::new("Feature App") };
    let mut bridge = Bridge::start(opts, || {});
    wait_for("the bridge to start", || bridge.is_active());
    bridge.update(&t.0, false);
    bridge.window(5).update(&second, false);

    let mut child = std::process::Command::new("python3").args(["-I", "-c", LIBATSPI_FEATURES]).envs(env).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let mut text = String::new();
    let mut actions = Vec::new();
    loop {
        let a = bridge.actions(&mut t.0);
        actions.extend(t.1.handle_all(&mut t.0, a));
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(line) => {
                text += &line;
                text.push('\n');
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let out = child.wait_with_output().unwrap();
    let _ = registry.kill();
    let _ = registry.wait();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "libatspi client failed:\n{text}\n{errors}");
    assert!(!errors.contains("WARNING"), "libatspi warned:\n{errors}");
    for want in [
        "frames 2",
        "relation labelled-by Name",
        "description Too short",
        "relation described-by Too short",
        "relation labelled-by Mail",
        "narrow True",
        "line 'Hello ",
        "offset 0",
        "table 100 2",
        "cell 2 (1, row=2, column=1)",
        "span (row=2, column=1, row_span=1, column_span=1)",
        "header Name",
        "set True",
        "terminal '$ make' 6",
        "caret True",
    ] {
        assert!(text.contains(want), "{want:?} missing in:\n{text}");
    }
    let name_node = t.0.find("name").unwrap();
    wait_for("the value and the caret", || {
        let a = bridge.actions(&mut t.0);
        actions.extend(t.1.handle_all(&mut t.0, a));
        rf_widgets::slider::value(&t.0, t.0.find("rough").unwrap()) == 0.5 && t.0.selection() == Some((name_node, 3, 3))
    });
}

const MORE: &str = r#"<box style="flex-direction: column; width: 400; height: 600">
  <slider id="rough" min="0" max="1" step="0.05" value="0.35" label="Roughness" on-change="roughness" style="width: 100"/>
  <tree-view id="tree" label="Layers" style="width: 380; height: 120" row-height="24"/>
  <box id="list" style="overflow: scroll; height: 100; flex-direction: column">
    <box style="height: 300; flex-shrink: 0"/>
    <box id="far" on-click="far" style="height: 20; flex-shrink: 0"><text>Far away</text></box>
  </box>
</box>"#;

/// The names of the actions of an object.
fn action_names(sr: &mut Reader, path: &str) -> Vec<String> {
    let r = sr.call(path, "Action", "GetActions", &[]);
    r[0].items().iter().map(|a| a.items()[0].as_str().unwrap().to_string()).collect()
}

fn do_action(sr: &mut Reader, path: &str, name: &str) {
    let at = action_names(sr, path).iter().position(|a| a == name).unwrap_or_else(|| panic!("no action {name} on {path}"));
    assert_eq!(sr.call(path, "Action", "DoAction", &[Value::I32(at as i32)]), [Value::Bool(true)]);
}

#[test]
fn steps_expanding_scrolling_and_announcements() {
    use rf_widgets::tree_view::TreeModel;
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut t = widgets_ui(MORE);
    let tree = t.0.find("tree").unwrap();
    let mut m = TreeModel::new();
    let group = m.add(None, "Group".to_string());
    m.add(Some(group), "Inside".to_string());
    t.1.set_tree_model(&mut t.0, tree, m).unwrap();
    frame(&mut t);
    let (mut bridge, mut sr) = connect(&bus, Options { snapshots_per_second: u32::MAX, ..Options::new("Test App") });
    bridge.update(&t.0, false);

    // a slider steps like the arrow keys
    let rough = sr.find(ROLE_SLIDER, "Roughness");
    assert_eq!(action_names(&mut sr, &rough), ["increment", "decrement"]);
    do_action(&mut sr, &rough, "increment");
    asked(&mut bridge, &mut t, "the step", |ui, _| (rf_widgets::slider::value(ui, ui.find("rough").unwrap()) - 0.40).abs() < 1e-9);

    // a tree item opens and closes
    frame(&mut t);
    bridge.update(&t.0, true);
    let item = sr.find(ROLE_TREE_ITEM, "Group");
    assert!(action_names(&mut sr, &item).contains(&"expand".to_string()));
    do_action(&mut sr, &item, "expand");
    // (the tree-view makes its rows in `Widgets::frame`)
    wait_for("the tree item to open", || {
        let a = bridge.actions(&mut t.0);
        t.1.handle_all(&mut t.0, a);
        frame(&mut t);
        t.0.dump_accessibility().contains("\"Inside\"")
    });
    bridge.update(&t.0, true);
    let item = sr.find(ROLE_TREE_ITEM, "Group");
    assert_eq!(sr.event(&item, "StateChanged", "expanded")[1], Value::I32(1));
    assert!(action_names(&mut sr, &item).contains(&"collapse".to_string()));

    // scroll into view
    let list = t.0.find("list").unwrap();
    let far = sr.find(ROLE_PUSH_BUTTON, "Far away");
    assert_eq!(sr.call(&far, "Component", "ScrollTo", &[Value::U32(0)]), [Value::Bool(true)]);
    asked(&mut bridge, &mut t, "the scrolling", |ui, _| ui.scroll_offset(list).1 > 0.0);

    // a toast is a live region: it is announced, and says it is live
    t.1.toast(&mut t.0, "File saved", rf_widgets::toast::ToastKind::Info, 0.0).unwrap();
    frame(&mut t);
    bridge.update(&t.0, true);
    let toast = sr.walk().into_iter().find(|(_, r, _)| *r == ROLE_STATUS_BAR).expect("the toast").0;
    let said = sr.event(&toast, "Announcement", "");
    assert_eq!((&said[1], &said[3]), (&Value::I32(1), &Value::variant(Value::str("File saved"))));
    let attrs = sr.call(&toast, "Accessible", "GetAttributes", &[]);
    let attr = |k: &str| attrs[0].get(k).and_then(Value::as_str).map(str::to_string);
    assert_eq!((attr("live"), attr("container-live")), (Some("polite".into()), Some("polite".into())), "{attrs:?}");
}
