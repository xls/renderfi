//! The layout editor through the protocol: every operation is a method,
//! and a client that only sends JSON can edit an app and save its files.

use renderfi::{DirAssets, Input, Mode, Modifiers, PointerButton, Ui};
use rf_inspect::{Agent, Json};
use std::path::{Path, PathBuf};

const PAGE: &str = "<box id=\"page\" class=\"page\">
  <box id=\"bar\" class=\"bar\" style=\"gap: 4\">
    <text id=\"one\">One</text>
    <text id=\"two\">Two</text>
  </box>
  <box id=\"side\" class=\"side\"/>
</box>
";

const CSS: &str = ".page { flex-direction: column; width: 400; height: 300 }
.bar { flex-direction: row; height: 40 }
.side { height: 60 }
";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-inspect-editor-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("page.rfml"), PAGE).unwrap();
    std::fs::write(dir.join("page.css"), CSS).unwrap();
    dir
}

/// An app in debug mode (as `cargo run` starts it): the editor is turned
/// on later, at run time.
fn open(dir: &Path) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Debug);
    ui.load_default_fonts();
    ui.set_assets(DirAssets::new(dir));
    ui.set_stylesheet_file("page", "page.css").unwrap();
    let text = String::from_utf8(ui.read_asset("page.rfml").unwrap()).unwrap();
    let root = ui.load_markup_as(&text, "page.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

fn call(agent: &mut Agent, ui: &mut Ui, method: &str, params: &[(&str, Json)]) -> Json {
    agent.call(ui, method, &obj(params)).unwrap_or_else(|e| panic!("{method}: {}", e.message))
}

fn node(agent: &mut Agent, ui: &mut Ui, selector: &str) -> Json {
    call(agent, ui, "DOM.querySelector", &[("selector", selector.into())]).get("nodeId").clone()
}

fn children(agent: &mut Agent, ui: &mut Ui, of: &Json) -> Vec<u64> {
    call(agent, ui, "DOM.requestChildNodes", &[("nodeId", of.clone())]).get("nodes").items().iter().filter_map(|n| n.get("nodeId").as_u64()).collect()
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

#[test]
fn every_editor_operation_is_a_method() {
    let dir = folder("methods");
    let mut ui = open(&dir);
    let mut agent = Agent::new("test");
    let a = &mut agent;
    let (page, bar, one, two, side) = (node(a, &mut ui, "#page"), node(a, &mut ui, "#bar"), node(a, &mut ui, "#one"), node(a, &mut ui, "#two"), node(a, &mut ui, "#side"));
    // outside editor mode the methods say what to do
    let refused = a.call(&mut ui, "DOM.removeNode", &obj(&[("nodeId", two.clone())])).unwrap_err();
    assert!(refused.message.contains("Editor.enable"), "{}", refused.message);
    // the editor goes on at run time
    let state = call(a, &mut ui, "Editor.enable", &[]);
    assert_eq!((state.get("enabled").as_bool(), state.get("mode").as_str()), (Some(true), Some("editor")));
    assert!(ui.is_editor());

    // move, copy, insert
    let moved = call(a, &mut ui, "DOM.moveTo", &[("nodeId", two.clone()), ("targetNodeId", bar.clone()), ("insertBeforeNodeId", one.clone())]);
    assert_eq!(moved.get("nodeId"), &two, "a moved node keeps its id");
    assert_eq!(children(a, &mut ui, &bar), [two.as_u64().unwrap(), one.as_u64().unwrap()]);
    let copy = call(a, &mut ui, "DOM.copyTo", &[("nodeId", one.clone()), ("targetNodeId", side.clone())]).get("nodeId").clone();
    assert_ne!(copy, one);
    let new = call(a, &mut ui, "DOM.insertMarkup", &[("targetNodeId", side.clone()), ("insertBeforeNodeId", copy.clone()), ("markup", "<text class=\"note\">Note</text>".into())]).get("nodeId").clone();
    assert_eq!(children(a, &mut ui, &side), [new.as_u64().unwrap(), copy.as_u64().unwrap()]);

    // attributes and styles go to the markup too
    call(a, &mut ui, "DOM.setAttributeValue", &[("nodeId", new.clone()), ("name", "text".into()), ("value", "A note".into())]);
    call(a, &mut ui, "DOM.setAttributeValue", &[("nodeId", bar.clone()), ("name", "gap".into()), ("value", 8i64.into())]);
    call(a, &mut ui, "CSS.setProperty", &[("styleId", format!("node:{}", bar.as_u64().unwrap()).into()), ("name", "padding".into()), ("value", "6".into())]);
    call(a, &mut ui, "Editor.setStyle", &[("nodeId", side.clone()), ("name", "gap".into()), ("value", "2".into())]);
    call(a, &mut ui, "DOM.removeAttribute", &[("nodeId", copy.clone()), ("name", "id".into())]);
    let source = call(a, &mut ui, "Editor.getSource", &[("nodeId", bar.clone())]);
    assert_eq!(source.get("file").as_str(), Some("page.rfml"));
    assert_eq!(source.get("writable").as_bool(), Some(true));
    assert!(source.get("markup").as_str().unwrap().starts_with("<box id=\"bar\" class=\"bar\" style=\"gap: 8; padding: 6\">"), "{source}");

    // wrap, unwrap, delete
    let row = call(a, &mut ui, "DOM.wrapNodes", &[("nodeIds", Json::arr([new.clone(), copy.clone()])), ("container", "row".into())]).get("nodeId").clone();
    assert_eq!(children(a, &mut ui, &side), [row.as_u64().unwrap()]);
    let inside = call(a, &mut ui, "DOM.unwrapNode", &[("nodeId", row.clone())]);
    assert_eq!(inside.get("nodeIds").items(), [new.clone(), copy.clone()]);
    call(a, &mut ui, "DOM.removeNode", &[("nodeId", copy.clone())]);
    assert_eq!(children(a, &mut ui, &side), [new.as_u64().unwrap()]);

    // a live edit of a rule, and a class from the bar's own style
    let styles = call(a, &mut ui, "CSS.getMatchedStylesForNode", &[("nodeId", bar.clone())]);
    let rule = styles.get("matchedCSSRules").items().iter().map(|r| r.get("rule")).find(|r| r.get("selectorList").get("text").as_str() == Some(".bar")).expect("the .bar rule").get("styleId").clone();
    call(a, &mut ui, "CSS.setProperty", &[("styleId", rule.clone()), ("name", "height".into()), ("value", "44".into())]);
    call(a, &mut ui, "CSS.extractClass", &[("nodeId", bar.clone()), ("className", "roomy".into())]);

    // undo and redo: the newest step is the class
    let state = call(a, &mut ui, "Editor.undo", &[]);
    assert_eq!((state.get("done").as_bool(), state.get("redo").as_str()), (Some(true), Some("Extract to class")));
    assert!(call(a, &mut ui, "Editor.getSource", &[("nodeId", bar.clone())]).get("markup").as_str().unwrap().contains("style=\"gap: 8; padding: 6\""));
    assert_eq!(call(a, &mut ui, "Editor.redo", &[]).get("done").as_bool(), Some(true));
    assert_eq!(call(a, &mut ui, "Editor.getState", &[]).get("dirty").as_bool(), Some(true));

    // the diff before the save
    let diff = call(a, &mut ui, "Editor.diff", &[]);
    assert_eq!(diff.get("notes").items(), []);
    let files: Vec<&str> = diff.get("files").items().iter().filter_map(|f| f.get("file").as_str()).collect();
    assert_eq!(files, ["page.rfml", "page.css"]);
    let text = diff.get("text").as_str().unwrap();
    assert!(text.contains("-.bar { flex-direction: row; height: 40 }\n+.bar { flex-direction: row; height: 44 }") && text.contains("+.roomy {"), "{text}");
    assert_eq!(read(&dir, "page.rfml"), PAGE, "nothing is written before Editor.save");

    // save: only the changed bytes
    let saved = call(a, &mut ui, "Editor.save", &[]);
    assert_eq!(saved.get("saved").items().len(), 2, "{saved}");
    assert_eq!(saved.get("skipped").items(), []);
    assert_eq!(read(&dir, "page.rfml"), "<box id=\"page\" class=\"page\">\n  <box id=\"bar\" class=\"bar roomy\">\n    <text id=\"two\">Two</text>\n    <text id=\"one\">One</text>\n  </box>\n  <box id=\"side\" class=\"side\" style=\"gap: 2\">\n    <text class=\"note\">A note</text>\n  </box>\n</box>\n");
    assert_eq!(read(&dir, "page.css"), CSS.replace("height: 40", "height: 44") + "\n.roomy {\n  gap: 8;\n  padding: 6;\n}\n");
    assert_eq!(call(a, &mut ui, "Editor.getState", &[]).get("dirty").as_bool(), Some(false));
    assert_eq!(call(a, &mut ui, "Editor.diff", &[]).get("files").items(), []);
    // the stylesheet came back by hot reload: no live edit of the file's rule is left
    let edits = call(a, &mut ui, "CSS.getEdits", &[]);
    assert!(edits.get("edits").items().iter().all(|e| e.get("selector").as_str() != Some(".bar")), "{edits}");
    ui.update(400.0, 300.0);
    assert_eq!(call(a, &mut ui, "DOM.getBoxModel", &[("nodeId", bar.clone())]).get("model").get("height").as_f64(), Some(44.0));

    // save as component, revert, export
    let made = call(a, &mut ui, "Editor.saveAsComponent", &[("nodeId", bar.clone()), ("name", "top-bar".into()), ("props", Json::arr(["class"]))]);
    assert_eq!(made.get("file").as_str(), Some("components/top-bar.rfml"));
    assert_eq!(children(a, &mut ui, &page)[0], made.get("nodeId").as_u64().unwrap());
    let out = dir.join("exported.rfml");
    call(a, &mut ui, "Editor.export", &[("file", "components/top-bar.rfml".into()), ("path", out.display().to_string().into())]);
    assert!(read(&dir, "exported.rfml").starts_with("<component name=\"top-bar\">"));
    call(a, &mut ui, "Editor.revert", &[]);
    assert_eq!(children(a, &mut ui, &page)[0], bar.as_u64().unwrap());
    assert_eq!(call(a, &mut ui, "Editor.getState", &[]).get("dirty").as_bool(), Some(false));

    // the palette comes from the type registry
    let palette = call(a, &mut ui, "Editor.getPalette", &[]);
    let entry = |name: &str| palette.get("entries").items().iter().find(|e| e.get("name").as_str() == Some(name)).cloned().unwrap_or_else(|| panic!("no {name} in the palette"));
    assert_eq!(entry("text").get("markup").as_str(), Some("<text>Text</text>"));
    assert_eq!(entry("box").get("group").as_str(), Some("Elements"));
    assert!(!entry("input").get("doc").as_str().unwrap().is_empty());

    // back to using the app
    let state = call(a, &mut ui, "Editor.disable", &[]);
    assert_eq!((state.get("enabled").as_bool(), state.get("mode").as_str()), (Some(false), Some("debug")));
    assert!(ui.marks().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_pointer_edits_through_the_agent() {
    let dir = folder("pointer");
    let mut ui = open(&dir);
    let mut agent = Agent::new("test");
    let a = &mut agent;
    let press = |x: f32, y: f32| Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() };
    let release = |x: f32, y: f32| Input::PointerUp { x, y, button: PointerButton::Primary };
    // not editing: the input is the app's
    assert!(!a.edit_event(&mut ui, &press(20.0, 20.0)));
    call(a, &mut ui, "Editor.enable", &[]);
    let bar = node(a, &mut ui, "#bar");
    let b = ui.box_model(renderfi::NodeId(bar.as_u64().unwrap())).unwrap().border;
    // a click in the app is still the app's: the editor takes only what its marks need
    let (x, y) = (b.x + b.width - 30.0, b.y + b.height / 2.0);
    assert!(!a.edit_event(&mut ui, &press(x, y)) && !a.edit_event(&mut ui, &release(x, y)));
    assert!(call(a, &mut ui, "Editor.getState", &[]).get("selection").items().is_empty());
    // a pick on the bar's free room selects it in the editor; its handles are marks of the app's frame
    a.set_pick_mode(&mut ui, true);
    assert!(a.pick_event(&mut ui, &press(x, y)) && a.pick_event(&mut ui, &release(x, y)));
    assert!(!a.pick_mode(), "one pick ends it");
    assert_eq!(call(a, &mut ui, "Editor.getState", &[]).get("selection").items(), std::slice::from_ref(&bar));
    let handles = call(a, &mut ui, "Editor.getHandles", &[]);
    let height = handles.get("handles").items().iter().find(|h| h.get("kind").as_str() == Some("height")).expect("the height handle").clone();
    assert!(!ui.marks().is_empty());
    // drag the height handle down by 20: the bar is in a column, so its height is flex-basis
    let (hx, hy) = (height.get("x").as_f64().unwrap() as f32, height.get("y").as_f64().unwrap() as f32);
    a.edit_event(&mut ui, &press(hx, hy));
    a.edit_event(&mut ui, &Input::PointerMove { x: hx, y: hy + 20.0 });
    a.edit_event(&mut ui, &release(hx, hy + 20.0));
    assert_eq!(ui.box_model(renderfi::NodeId(bar.as_u64().unwrap())).unwrap().border.height, b.height + 20.0);
    assert!(call(a, &mut ui, "Editor.getSource", &[("nodeId", bar.clone())]).get("markup").as_str().unwrap().contains("flex-basis: 60"));
    // a palette entry: the next click puts it where the pointer is
    call(a, &mut ui, "Editor.beginInsert", &[("markup", "<text id=\"fresh\">Fresh</text>".into())]);
    let side = ui.box_model(ui.find("side").unwrap()).unwrap().border;
    a.edit_event(&mut ui, &Input::PointerMove { x: side.x + 50.0, y: side.y + side.height / 2.0 });
    a.edit_event(&mut ui, &press(side.x + 50.0, side.y + side.height / 2.0));
    let fresh = node(a, &mut ui, "#fresh");
    let side = node(a, &mut ui, "#side");
    assert_eq!(children(a, &mut ui, &side), [fresh.as_u64().unwrap()]);
    // editing ends: the marks go, the input is the app's again
    call(a, &mut ui, "Editor.disable", &[]);
    assert!(ui.marks().is_empty() && !a.edit_event(&mut ui, &press(20.0, 20.0)));
    let _ = std::fs::remove_dir_all(&dir);
}
