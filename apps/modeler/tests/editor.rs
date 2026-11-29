//! The layout editor over the modeler: Edit Layout at run time, a pick
//! and the handles in the app (which keeps its other input), the panel's
//! editor parts, a save into a copy of
//! the modeler's files, and goldens of the pictures (dark theme).

mod harness;

use harness::{App, H, W, check, key, modeler};
use renderfi::{DirAssets, Input, Key, Mode, Modifiers, NodeId, PointerButton, Ui};
use rf_app::rf_inspect::Json;
use std::path::{Path, PathBuf};

fn call(app: &mut App, method: &str, params: &[(&str, Json)]) -> Json {
    app.inspector.agent.call(&mut app.ui, method, &Json::obj(params.iter().cloned())).unwrap_or_else(|e| panic!("{method}: {}", e.message))
}

/// The modeler with the layout editor turned on at run time (Ctrl+Shift+E).
fn editing(mut app: App) -> App {
    assert_eq!(app.ui.mode(), Mode::Debug);
    app.send(key('E'));
    assert!(app.inspector.is_editing() && app.ui.is_editor() && app.inspector.is_open());
    app
}

fn middle(ui: &Ui, node: NodeId) -> (f32, f32) {
    let r = ui.box_model(node).expect("laid out").border;
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn selection(app: &mut App) -> Vec<u64> {
    call(app, "Editor.getState", &[]).get("selection").items().iter().filter_map(Json::as_u64).collect()
}

fn markup(app: &mut App, node: NodeId) -> String {
    call(app, "Editor.getSource", &[("nodeId", node.0.into())]).get("markup").as_str().unwrap_or_default().to_string()
}

fn enter() -> Input {
    Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() }
}

/// Press at `from`, move to `to` in a few steps, release.
fn drag(app: &mut App, from: (f32, f32), to: (f32, f32)) {
    app.send(Input::PointerMove { x: from.0, y: from.1 });
    app.send(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
    for k in 1..=4 {
        let t = k as f32 / 4.0;
        app.send(Input::PointerMove { x: from.0 + (to.0 - from.0) * t, y: from.1 + (to.1 - from.1) * t });
    }
    app.send(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary });
}

#[test]
fn edit_layout_selects_resizes_and_shows_the_changes() {
    let mut app = editing(App::new());
    let button = app.ui.select(".toolbar button").unwrap()[1];
    // (the button's own room, beside the text inside it)
    let (x, y) = (app.ui.box_model(button).unwrap().border.x + 3.0, middle(&app.ui, button).1);

    // a pick selects the element in the editor; the app does not get that click
    app.send(key('C'));
    app.click(x, y);
    assert_eq!(selection(&mut app), [button.0]);
    assert!(!app.inspector.is_picking(), "one pick ends it");
    assert!(app.actions.is_empty(), "the pick's click went to the app: {:?}", app.actions.iter().map(|a| a.name.to_string()).collect::<Vec<_>>());
    assert_eq!(app.inspector.selected(), Some(button));
    // its handles are drawn in the app's own picture
    let handles = call(&mut app, "Editor.getHandles", &[]);
    assert!(handles.get("handles").items().len() >= 3 && !app.ui.marks().is_empty());
    check(&mut app, "editor-select-dark");

    // Props: the element's file, what can be done with it, its classes and attributes
    app.click_part("ins-tab", Some("Props"));
    assert!(app.texts("ins-head").iter().any(|t| t.contains("<button>") && t.contains("modeler.rfml")), "{:?}", app.texts("ins-head"));
    assert!(app.texts("ins-chip").iter().any(|t| t.starts_with(".button")), "{:?}", app.texts("ins-chip"));
    // a class is added in the field: the node has it, and so has the markup
    let ui = app.inspector.ui().unwrap();
    let add = ui.find_by_class("ins-field").into_iter().find(|n| ui.get(*n, "placeholder").unwrap().as_str() == Some("add a class")).expect("the class field");
    let at = app.panel_point(add);
    app.click(at.0, at.1);
    app.send(Input::Text("wide".into()));
    app.send(enter());
    assert!(app.ui.has_class(button, "wide"));
    assert!(markup(&mut app, button).contains("class=\"button wide\""), "{}", markup(&mut app, button));
    check(&mut app, "editor-props-dark");

    // the width handle: the toolbar is a row, so the size along it is flex-basis
    let before = app.ui.box_model(button).unwrap().border;
    let handles = call(&mut app, "Editor.getHandles", &[]);
    let width = handles.get("handles").items().iter().find(|h| h.get("kind").as_str() == Some("width")).expect("the width handle").clone();
    let from = (width.get("x").as_f64().unwrap() as f32, width.get("y").as_f64().unwrap() as f32);
    drag(&mut app, from, (from.0 + 40.0, from.1));
    assert_eq!(app.ui.box_model(button).unwrap().border.width, before.width + 40.0);
    assert!(markup(&mut app, button).contains(&format!("flex-basis: {}", before.width + 40.0)), "{}", markup(&mut app, button));
    // Ctrl+Z in the panel (it has the keyboard after a click) takes the whole drag back
    app.click_part("ins-tab", Some("Props"));
    app.send(Input::Key { key: Key::Char('z'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
    assert_eq!(app.ui.box_model(button).unwrap().border.width, before.width);
    assert!(!markup(&mut app, button).contains("flex-basis"));

    // Changes: the diff of modeler.rfml, with Save, Revert, Undo and Redo
    app.click_part("ins-tab", Some("Changes"));
    let diff = app.texts("ins-diff").join("\n");
    assert!(diff.contains("-    <button class=\"button\" group=\"tool\" checked on-click=\"tool.move\"") && diff.contains("+    <button class=\"button wide\" group=\"tool\" checked on-click=\"tool.move\""), "{diff}");
    assert!(app.texts("ins-btn").iter().any(|t| t == "Undo: Set class") && app.texts("ins-btn").iter().any(|t| t == "Redo: Set flex-basis"), "{:?}", app.texts("ins-btn"));
    check(&mut app, "editor-changes-dark");
    // Revert takes everything back; nothing was written
    app.click_part("ins-btn", Some("Revert"));
    assert!(!app.ui.has_class(button, "wide"));
    assert!(call(&mut app, "Editor.diff", &[]).get("files").items().is_empty());

    // the app keeps its clicks while the editor is on
    app.click(x, y);
    assert!(app.actions.iter().any(|a| &*a.name == "tool.move"), "the click is the app's while editing");
    app.actions.clear();

    // Ctrl+Shift+E again: the app is used as before
    app.send(key('E'));
    assert!(!app.inspector.is_editing() && app.ui.mode() == Mode::Debug && app.ui.marks().is_empty());
    app.click(x, y);
    assert!(app.actions.iter().any(|a| &*a.name == "tool.move"), "the click is the app's again");
    assert!(app.ui.take_warnings().is_empty());
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}

#[test]
fn the_palette_inserts_and_the_tree_moves() {
    let mut app = editing(App::new());
    let toolbar = app.ui.select(".toolbar").unwrap()[0];
    let buttons = app.ui.select(".toolbar button").unwrap();

    // Palette: the entries come from the type registry, with their docs
    app.click_part("ins-tab", Some("Palette"));
    let names = app.texts("ins-pal-name");
    for name in ["box", "text", "button", "view-pane"] {
        assert!(names.iter().any(|n| n == name), "no {name} in the palette: {names:?}");
    }
    assert!(app.texts("ins-head").iter().any(|t| t == "Components") && app.texts("ins-head").iter().any(|t| t == "Widgets"));
    // the filter keeps the entries with "text" in their names
    let ui = app.inspector.ui().unwrap();
    let filter = ui.find_by_class("ins-field").into_iter().find(|n| ui.get(*n, "placeholder").unwrap().as_str() == Some("filter by name")).expect("the filter field");
    let at = app.panel_point(filter);
    app.click(at.0, at.1);
    app.send(Input::Text("text".into()));
    let names = app.texts("ins-pal-name");
    assert!(names.iter().all(|n| n.contains("text")) && names.iter().any(|n| n == "textarea"), "{names:?}");
    // click "text", then click in the app on the left half of the second tool button
    let ui = app.inspector.ui().unwrap();
    let entry = ui.find_by_class("ins-pal-name").into_iter().find(|n| ui.text_content(*n) == "text").expect("the text entry");
    let at = app.panel_point(entry);
    app.click(at.0, at.1);
    assert_eq!(call(&mut app, "Editor.getState", &[]).get("inserting").as_str(), Some("<text>Text</text>"));
    let b = app.ui.box_model(buttons[1]).unwrap().border;
    app.send(Input::PointerMove { x: b.x + 3.0, y: b.y + b.height / 2.0 });
    check(&mut app, "editor-palette-dark");
    app.click(b.x + 3.0, b.y + b.height / 2.0);
    let children = app.ui.context().node(toolbar).unwrap().children.clone();
    let new = children[children.iter().position(|c| *c == buttons[1]).unwrap() - 1];
    assert_eq!(app.ui.get(new, "text").unwrap().as_str(), Some("Text"));
    assert_eq!(selection(&mut app), [new.0]);
    assert!(markup(&mut app, toolbar).contains("</button>\n  <text>Text</text>\n  <button class=\"button\" group=\"tool\" checked"), "{}", markup(&mut app, toolbar));

    // the tree shows the new element selected; drag its row onto the top of the first button's row
    let ui = app.inspector.ui().unwrap();
    let from = ui.find_by_class("sel")[0];
    assert!(ui.text_content(from).contains("\"Text\""), "{}", ui.text_content(from));
    let first = ui.find_by_class("ins-row").into_iter().find(|r| ui.text_content(*r).starts_with("button")).expect("a button's row");
    let (from, to) = (app.panel_point(from), ui.box_model(first).unwrap().border);
    drag(&mut app, from, (to.x + 60.0, to.y + 2.0));
    let children = app.ui.context().node(toolbar).unwrap().children.clone();
    assert_eq!(children.iter().position(|c| *c == new).unwrap() + 1, children.iter().position(|c| *c == buttons[0]).unwrap(), "the new text is before the first button now");

    // an entry can also be dragged from the palette into the app: onto the right half of the last tool button
    app.click_part("ins-tab", Some("Palette"));
    let ui = app.inspector.ui().unwrap();
    let entry = ui.find_by_class("ins-pal-name").into_iter().find(|n| ui.text_content(*n) == "textarea").expect("the textarea entry");
    let (from, last) = (app.panel_point(entry), app.ui.box_model(buttons[3]).unwrap().border);
    drag(&mut app, from, (last.x + last.width - 3.0, last.y + last.height / 2.0));
    let children = app.ui.context().node(toolbar).unwrap().children.clone();
    let dropped = children[children.iter().position(|c| *c == buttons[3]).unwrap() + 1];
    assert_eq!(app.ui.describe(dropped), "textarea");
    assert!(markup(&mut app, toolbar).contains("<textarea/>"), "{}", markup(&mut app, toolbar));
    app.inspector.select(&app.ui, Some(new));
    call(&mut app, "Editor.select", &[("nodeIds", Json::arr([Json::from(new.0)]))]);
    app.turn();

    // Props > Delete takes it away; Changes > Undo brings it back
    app.click_part("ins-tab", Some("Props"));
    app.click_part("ins-btn", Some("Delete"));
    assert!(!app.ui.context().node(toolbar).unwrap().children.contains(&new));
    app.click_part("ins-tab", Some("Changes"));
    app.click_part("ins-btn", Some("Undo: Delete"));
    assert!(app.ui.context().node(toolbar).unwrap().children.contains(&new));
    assert!(app.ui.take_warnings().is_empty());
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}

/// A copy of examples/modeler in the temp folder.
fn copy_of_the_files(name: &str) -> PathBuf {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let (path, target) = (entry.path(), to.join(entry.file_name()));
            if path.is_dir() {
                copy(&path, &target);
            } else {
                std::fs::copy(&path, &target).unwrap();
            }
        }
    }
    let dir = std::env::temp_dir().join(format!("rf-modeler-editor-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&modeler::dir(), &dir);
    dir
}

/// The lines that are only in `a`, and the lines that are only in `b`.
fn changed_lines(a: &str, b: &str) -> (Vec<String>, Vec<String>) {
    let only = |x: &str, y: &str| x.lines().filter(|l| !y.lines().any(|o| o == *l)).map(str::to_string).collect::<Vec<_>>();
    (only(a, b), only(b, a))
}

#[test]
fn a_save_writes_only_what_changed_and_the_files_load_again() {
    let dir = copy_of_the_files("save");
    let mut ui = Ui::with_threads(1);
    ui.set_assets(DirAssets::new(&dir));
    let mut app = editing(App::with_ui(ui));
    let before = (std::fs::read_to_string(dir.join("modeler.rfml")).unwrap(), std::fs::read_to_string(dir.join("modeler.css")).unwrap());
    let toolbar = app.ui.select(".toolbar").unwrap()[0];
    let buttons = app.ui.select(".toolbar button").unwrap();

    // the Scale button before the Select button, a label, and a rule of modeler.css
    call(&mut app, "DOM.moveTo", &[("nodeId", buttons[3].0.into()), ("targetNodeId", toolbar.0.into()), ("insertBeforeNodeId", buttons[0].0.into())]);
    call(&mut app, "DOM.setAttributeValue", &[("nodeId", buttons[3].0.into()), ("name", "label".into()), ("value", "Scale things".into())]);
    let styles = call(&mut app, "CSS.getMatchedStylesForNode", &[("nodeId", toolbar.0.into())]);
    let rule = styles.get("matchedCSSRules").items().iter().rev().map(|r| r.get("rule")).find(|r| r.get("sourceURL").as_str() == Some("modeler.css")).expect("a rule of modeler.css for the toolbar").clone();
    call(&mut app, "CSS.setProperty", &[("styleId", rule.get("styleId").clone()), ("name", "gap".into()), ("value", "9".into())]);
    app.turn();
    assert_eq!(app.ui.computed(toolbar, "gap").map(|v| app.ui.format_value(&v)).as_deref(), Some("9"));

    let saved = call(&mut app, "Editor.save", &[]);
    assert_eq!(saved.get("skipped").items(), [], "{saved}");
    let after = (std::fs::read_to_string(dir.join("modeler.rfml")).unwrap(), std::fs::read_to_string(dir.join("modeler.css")).unwrap());
    // the markup: one line moved and changed, nothing else
    let (gone, new) = changed_lines(&before.0, &after.0);
    assert_eq!(gone.len(), 1, "{gone:?}");
    assert_eq!(new, [gone[0].replace("tooltip-key=\"tip.scale\"", "tooltip-key=\"tip.scale\" label=\"Scale things\"")]);
    assert_eq!(before.0.lines().count(), after.0.lines().count());
    assert!(after.0.find("tool.scale").unwrap() < after.0.find("tool.select").unwrap());
    // the stylesheet: one value
    let (gone, new) = changed_lines(&before.1, &after.1);
    assert_eq!((gone.len(), new.len()), (1, 1), "{gone:?} {new:?}");
    assert!(new[0].contains("gap: 9"), "{new:?}");
    // the app looks the same after the stylesheet came back by hot reload
    app.turn();
    assert_eq!(app.ui.computed(toolbar, "gap").map(|v| app.ui.format_value(&v)).as_deref(), Some("9"));
    assert!(call(&mut app, "Editor.diff", &[]).get("files").items().is_empty());

    // another modeler loads the saved files: the same toolbar
    let mut fresh = Ui::with_threads(1);
    fresh.set_assets(DirAssets::new(&dir));
    let mut m = modeler::open(&mut fresh, "dark", "en");
    m.frame(&mut fresh, W, H);
    let order = |ui: &Ui| ui.select(".toolbar button").unwrap().iter().map(|b| ui.get(*b, "on-click").unwrap().as_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
    assert_eq!(order(&fresh), order(&app.ui));
    assert_eq!(order(&fresh)[0], "tool.scale");
    let fresh_toolbar = fresh.select(".toolbar").unwrap()[0];
    assert_eq!(fresh.layout(fresh_toolbar).unwrap().rect, app.ui.layout(toolbar).unwrap().rect);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What an operation of the editor costs over the modeler (printed, with
/// loose limits).
#[test]
fn an_operation_takes_well_under_a_frame() {
    let mut app = editing(App::new());
    let button = app.ui.select(".toolbar button").unwrap()[0];
    let rounds = 200u32;
    let t = std::time::Instant::now();
    for i in 0..rounds {
        call(&mut app, "Editor.setStyle", &[("nodeId", button.0.into()), ("name", "flex-basis".into()), ("value", format!("{}", 60 + i % 7).into())]);
    }
    let edit = t.elapsed() / rounds;
    // the handles and the box model of one selected element, every turn
    call(&mut app, "Editor.select", &[("nodeIds", Json::arr([Json::from(button.0)]))]);
    assert!(!app.ui.marks().is_empty());
    let t = std::time::Instant::now();
    for _ in 0..rounds {
        app.inspector.agent.edit_frame(&mut app.ui);
    }
    let marks = t.elapsed() / rounds;
    println!("layout editor over the modeler: an attribute edit (the text of modeler.rfml parsed again, the layout brought up to date) {edit:?}, the marks of a turn {marks:?}");
    assert!(edit < std::time::Duration::from_millis(8) && marks < std::time::Duration::from_micros(500), "{edit:?} {marks:?}");
}

/// A text of a language key edited in the panel while editing: the
/// language file is one more file of the Changes tab, and Save writes
/// only that line. A translation costs well under a frame.
#[test]
fn translations_are_saved_to_the_language_files() {
    let dir = copy_of_the_files("lang");
    let mut ui = Ui::with_threads(1);
    ui.set_assets(DirAssets::new(&dir));
    let mut app = editing(App::with_ui(ui));
    let before = std::fs::read_to_string(dir.join("lang/en.lang")).unwrap();
    let de_before = std::fs::read_to_string(dir.join("lang/de.lang")).unwrap();
    let keyed = app.ui.select(".toolbar button text").unwrap()[0];
    call(&mut app, "Editor.select", &[("nodeIds", Json::arr([Json::from(keyed.0)]))]);
    app.turn();
    app.click_part("ins-tab", Some("Props"));
    app.edit_value("text", "Pick");
    assert_eq!(app.ui.shown_text(keyed), "Pick");
    // the Lang tab: the German text beside it
    app.click_part("ins-tab", Some("Lang"));
    app.edit_value("de", "Wählen");
    app.click_part("ins-tab", Some("Changes"));
    app.scroll_to_top();
    let diff = app.texts("ins-diff").join("\n");
    assert!(diff.contains("-tool.select = Select") && diff.contains("+tool.select = Pick") && diff.contains("+tool.select = Wählen"), "{diff}");
    assert!(app.texts("ins-head").iter().any(|t| t == "lang/en.lang") && app.texts("ins-head").iter().any(|t| t == "lang/de.lang"), "{:?}", app.texts("ins-head"));
    // undo takes the German text back, redo brings it again
    app.click_part("ins-btn", Some("Undo: Translate tool.select"));
    assert_eq!(app.ui.language_table("de").unwrap()["tool.select"], "Auswählen");
    app.click_part("ins-btn", Some("Redo: Translate tool.select"));
    app.click_part("ins-btn", Some("Save all"));
    let (gone, new) = changed_lines(&before, &std::fs::read_to_string(dir.join("lang/en.lang")).unwrap());
    assert_eq!((gone, new), (vec!["tool.select = Select".to_string()], vec!["tool.select = Pick".to_string()]));
    let (gone, new) = changed_lines(&de_before, &std::fs::read_to_string(dir.join("lang/de.lang")).unwrap());
    assert_eq!((gone, new), (vec!["tool.select = Auswählen".to_string()], vec!["tool.select = Wählen".to_string()]));
    assert!(std::fs::read_to_string(dir.join("modeler.rfml")).unwrap() == std::fs::read_to_string(modeler::dir().join("modeler.rfml")).unwrap(), "the markup is not touched");
    // what a translation costs: every node with the key laid out again
    let rounds = 100u32;
    let t = std::time::Instant::now();
    for i in 0..rounds {
        call(&mut app, "Language.setTranslation", &[("key", "tool.select".into()), ("text", format!("Pick {}", i % 7).into())]);
        app.ui.update(W, H);
    }
    let each = t.elapsed() / rounds;
    println!("a translation over the modeler (an undo step, the text of lang/en.lang, the nodes with the key laid out again): {each:?}");
    assert!(each < std::time::Duration::from_millis(8), "{each:?}");
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}
