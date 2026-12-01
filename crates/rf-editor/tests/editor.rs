//! The editor on real files: every change is in the running tree and in
//! the text; a saved file loads to the same tree; only the bytes of the
//! change differ.

use renderfi::{DirAssets, EditChange, Input, Mode, Modifiers, NodeId, PointerButton, Ui};
use rf_editor::{Canvas, Editor, HandleKind, handle_at, handles};
use std::path::{Path, PathBuf};

const PAGE: &str = "<!-- The page. -->
<box id=\"page\" class=\"page\">
  <link rel=\"stylesheet\" href=\"page.css\"/>
  <!-- the bar -->
  <box id=\"bar\" class=\"bar\" style=\"gap: 4; padding: 8\">
    <text id=\"one\">One</text>
    <text id='two' class=\"big\">Two</text>
  </box>
  <include src=\"part.rfml\"/>
  <box id=\"empty\"/>
</box>
";

const PART: &str = "<box id=\"part\" class=\"part\">
  <text id=\"p1\">First</text>
  <text id=\"p2\">Second</text>
</box>
";

const CSS: &str = "/* the look */
.page { flex-direction: column; width: 400; height: 300 }
.bar {
  flex-direction: row;   /* side by side */
  height: 40;
}
.big { font-size: 18 }
#empty { min-height: 40 }
";

/// A folder for one test, with the files of the page in it.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-editor-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in [("page.rfml", PAGE), ("part.rfml", PART), ("page.css", CSS)] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

/// A UI in editor mode that shows the page of `dir`.
fn open(dir: &Path) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Editor);
    ui.load_default_fonts();
    ui.set_assets(DirAssets::new(dir));
    let text = String::from_utf8(ui.read_asset("page.rfml").unwrap()).unwrap();
    let root = ui.load_markup_as(&text, "page.rfml").unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    ui
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

/// The tree as text: type, the properties set on each node, children.
fn tree(ui: &Ui) -> String {
    fn walk(ui: &Ui, node: NodeId, depth: usize, out: &mut String) {
        let ctx = ui.context();
        let Some(n) = ctx.node(node) else { return };
        let ty = ctx.type_info(node).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
        let mut props: Vec<String> = n.props.iter().filter_map(|(a, v)| Some(format!("{}={}", ctx.atom_name(*a)?, ui.format_value(v)))).collect();
        props.sort();
        out.push_str(&format!("{}{ty} {}\n", "  ".repeat(depth), props.join(" ")));
        for &c in &n.children {
            walk(ui, c, depth + 1, out);
        }
    }
    let mut out = String::new();
    walk(ui, ui.context().root().unwrap(), 0, &mut out);
    out
}

/// After a save: a new UI that loads the files has the same tree as the
/// edited UI.
fn assert_round_trip(ui: &Ui, dir: &Path) {
    assert_eq!(tree(ui), tree(&open(dir)), "the saved files load to another tree than the edited one");
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no #{name}"))
}

#[test]
fn markup_given_as_text_is_edited_and_exported() {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Editor);
    let root = ui.load_markup("<box id=\"page\">\n  <text>One</text>\n</box>").unwrap();
    ui.set_root(root).unwrap();
    let mut editor = Editor::new();
    let two = editor.insert(&mut ui, root, None, "<text>Two</text>").unwrap();
    editor.set_attribute(&mut ui, two, "class", Some("big")).unwrap();
    let (diffs, notes) = editor.diff(&ui);
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(diffs.len(), 1);
    assert!(diffs[0].path.is_none() && diffs[0].file.starts_with("inline:"), "{diffs:?}");
    assert!(diffs[0].diff.contains("+  <text class=\"big\">Two</text>"), "{}", diffs[0].diff);
    // it has no file: the save skips it and says what to do
    let report = editor.save(&mut ui);
    assert!(report.saved.is_empty() && report.skipped[0].1.contains("Editor.export"), "{report:?}");
    let out = std::env::temp_dir().join(format!("rf-editor-{}-export.rfml", std::process::id()));
    editor.export(&ui, &diffs[0].file, &out).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "<box id=\"page\">\n  <text>One</text>\n  <text class=\"big\">Two</text>\n</box>");
    let _ = std::fs::remove_file(out);
    assert!(editor.undo(&mut ui) && editor.undo(&mut ui));
    assert!(editor.diff(&ui).0.is_empty());
    assert_eq!(ui.context().node(root).unwrap().children.len(), 1);
}

#[test]
fn attribute_and_style_edits_touch_only_their_bytes() {
    let dir = folder("attrs");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let (bar, two) = (id(&ui, "bar"), id(&ui, "two"));
    ed.set_attribute(&mut ui, two, "class", Some("big bold")).unwrap();
    ed.set_attribute(&mut ui, two, "text", Some("Two & more")).unwrap();
    ed.set_style(&mut ui, bar, "gap", Some("12")).unwrap();
    ed.set_style(&mut ui, bar, "width", Some("200")).unwrap();
    ed.set_attribute(&mut ui, bar, "label", Some("The bar")).unwrap();
    // a value the property cannot take changes nothing
    assert!(ed.set_style(&mut ui, bar, "gap", Some("wide")).is_err());
    assert!(ed.set_attribute(&mut ui, bar, "no-such", Some("x")).is_err());
    assert_eq!(ui.get(two, "text").unwrap().as_str(), Some("Two & more"));
    let report = ed.save(&mut ui);
    assert_eq!(report.saved, vec!["page.rfml".to_string()], "{report:?}");
    let want = PAGE.replace("class=\"big\"", "class=\"big bold\"").replace(">Two<", ">Two &amp; more<").replace("gap: 4; padding: 8\"", "gap: 12; padding: 8; width: 200\" label=\"The bar\"");
    assert_eq!(read(&dir, "page.rfml"), want);
    assert_eq!(read(&dir, "part.rfml"), PART);
    assert_round_trip(&ui, &dir);
    assert!(ed.diff(&ui).0.is_empty());
}

#[test]
fn moves_inserts_and_deletes_keep_the_formatting() {
    let dir = folder("tree");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let (page, bar, one, two, empty) = (id(&ui, "page"), id(&ui, "bar"), id(&ui, "one"), id(&ui, "two"), id(&ui, "empty"));
    // "two" before "one"; a new element at the end of the bar; "one" into the empty box
    ed.move_to(&mut ui, &[two], bar, Some(one), false).unwrap();
    let new = ed.insert(&mut ui, bar, None, "<box class=\"new\">\n  <text>New</text>\n</box>").unwrap();
    ed.move_to(&mut ui, &[one], empty, None, false).unwrap();
    assert_eq!(ui.context().node(bar).unwrap().children, vec![two, new]);
    assert_eq!(ui.context().node(empty).unwrap().children, vec![one]);
    // the ids of the nodes are the same as before: the app keeps its state
    assert_eq!(id(&ui, "two"), two);
    let (diffs, _) = ed.diff(&ui);
    assert_eq!(diffs.len(), 1);
    ed.save(&mut ui);
    let want = "<!-- The page. -->
<box id=\"page\" class=\"page\">
  <link rel=\"stylesheet\" href=\"page.css\"/>
  <!-- the bar -->
  <box id=\"bar\" class=\"bar\" style=\"gap: 4; padding: 8\">
    <text id='two' class=\"big\">Two</text>
    <box class=\"new\">
      <text>New</text>
    </box>
  </box>
  <include src=\"part.rfml\"/>
  <box id=\"empty\">
    <text id=\"one\">One</text>
  </box>
</box>
";
    assert_eq!(read(&dir, "page.rfml"), want);
    assert_round_trip(&ui, &dir);
    // delete, and a copy
    ed.remove(&mut ui, &[new]).unwrap();
    let copies = ed.move_to(&mut ui, &[two], page, Some(empty), true).unwrap();
    assert_eq!(copies.len(), 1);
    assert_ne!(copies[0], two);
    ed.save(&mut ui);
    assert_eq!(read(&dir, "page.rfml"), want.replace("    <box class=\"new\">\n      <text>New</text>\n    </box>\n", "").replace("  <box id=\"empty\">", "  <text id='two' class=\"big\">Two</text>\n  <box id=\"empty\">"));
    assert_round_trip(&ui, &dir);
    // what cannot be done says why
    assert!(ed.remove(&mut ui, &[page]).unwrap_err().contains("root element"));
    assert!(ed.move_to(&mut ui, &[bar], two, None, false).is_err());
}

#[test]
fn edits_of_included_nodes_land_in_the_included_file() {
    let dir = folder("include");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let (bar, part, p1, p2, one) = (id(&ui, "bar"), id(&ui, "part"), id(&ui, "p1"), id(&ui, "p2"), id(&ui, "one"));
    assert_eq!(ed.file_of(&ui, p1).as_deref(), Some("part.rfml"));
    assert_eq!(ed.file_of(&ui, bar).as_deref(), Some("page.rfml"));
    // inside the included file
    ed.move_to(&mut ui, &[p2], part, Some(p1), false).unwrap();
    ed.set_attribute(&mut ui, p1, "class", Some("first")).unwrap();
    // from the page into the included file, and from the included file into the page
    ed.move_to(&mut ui, &[one], part, None, false).unwrap();
    ed.move_to(&mut ui, &[p1], bar, None, false).unwrap();
    // a node that moved to another file is edited there
    ed.set_attribute(&mut ui, p1, "label", Some("moved")).unwrap();
    let (diffs, _) = ed.diff(&ui);
    assert_eq!(diffs.iter().map(|d| d.file.as_str()).collect::<Vec<_>>(), ["part.rfml", "page.rfml"]);
    let report = ed.save(&mut ui);
    assert_eq!(report.saved.len(), 2, "{report:?}");
    assert_eq!(read(&dir, "part.rfml"), "<box id=\"part\" class=\"part\">\n  <text id=\"p2\">Second</text>\n  <text id=\"one\">One</text>\n</box>\n");
    assert_eq!(read(&dir, "page.rfml"), PAGE.replace("    <text id=\"one\">One</text>\n", "").replace("Two</text>\n", "Two</text>\n    <text id=\"p1\" class=\"first\" label=\"moved\">First</text>\n"));
    assert_round_trip(&ui, &dir);
    // the root of an included file stays where its <include> is
    assert!(ed.remove(&mut ui, &[part]).is_err());
}

#[test]
fn wrap_and_unwrap() {
    let dir = folder("wrap");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let (bar, one, two) = (id(&ui, "bar"), id(&ui, "one"), id(&ui, "two"));
    let row = ed.wrap(&mut ui, &[two, one], "row").unwrap();
    assert_eq!(ui.context().node(bar).unwrap().children, vec![row]);
    assert_eq!(ui.context().node(row).unwrap().children, vec![one, two]);
    ed.save(&mut ui);
    assert_eq!(read(&dir, "page.rfml"), PAGE.replace("    <text id=\"one\">One</text>\n    <text id='two' class=\"big\">Two</text>\n", "    <box style=\"flex-direction: row\">\n      <text id=\"one\">One</text>\n      <text id='two' class=\"big\">Two</text>\n    </box>\n"));
    assert_round_trip(&ui, &dir);
    // elements of two parents are not wrapped together
    let empty = id(&ui, "empty");
    assert!(ed.wrap(&mut ui, &[one, empty], "column").is_err());
    assert_eq!(ed.unwrap(&mut ui, row).unwrap(), vec![one, two]);
    ed.save(&mut ui);
    assert_eq!(read(&dir, "page.rfml"), PAGE);
    assert_round_trip(&ui, &dir);
}

#[test]
fn undo_and_redo_go_through_every_operation() {
    let dir = folder("undo");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let start = tree(&ui);
    let (bar, one, two, empty) = (id(&ui, "bar"), id(&ui, "one"), id(&ui, "two"), id(&ui, "empty"));
    let mut states = vec![(tree(&ui), String::new())];
    let mut note = |ui: &Ui, ed: &Editor| states.push((tree(ui), ed.diff(ui).0.iter().map(|d| d.diff.clone()).collect()));
    ed.set_attribute(&mut ui, two, "class", Some("big bold")).unwrap();
    ed.seal();
    note(&ui, &ed);
    ed.move_to(&mut ui, &[two], empty, None, false).unwrap();
    note(&ui, &ed);
    let new = ed.insert(&mut ui, bar, Some(one), "<text>New</text>").unwrap();
    note(&ui, &ed);
    ed.wrap(&mut ui, &[new, one], "column").unwrap();
    note(&ui, &ed);
    ed.remove(&mut ui, &[one]).unwrap();
    note(&ui, &ed);
    ed.set_style(&mut ui, bar, "gap", Some("20")).unwrap();
    note(&ui, &ed);
    let steps = states.len() - 1;
    // back to the start, state by state
    for k in (0..steps).rev() {
        assert!(ed.undo(&mut ui));
        assert_eq!(tree(&ui), states[k].0, "undo to state {k}");
        assert_eq!(ed.diff(&ui).0.iter().map(|d| d.diff.clone()).collect::<String>(), states[k].1, "undo to state {k}");
    }
    assert!(!ed.undo(&mut ui));
    assert_eq!(tree(&ui), start);
    assert!(!ed.status(&ui).dirty);
    // and forward again
    for (k, state) in states.iter().enumerate().skip(1) {
        assert!(ed.redo(&mut ui));
        assert_eq!(tree(&ui), state.0, "redo to state {k}");
    }
    assert!(!ed.redo(&mut ui));
    // the saved file is the redone state; undo after a save still works
    ed.save(&mut ui);
    assert_round_trip(&ui, &dir);
    assert!(ed.undo(&mut ui));
    assert!(ed.status(&ui).dirty);
    ed.save(&mut ui);
    assert_round_trip(&ui, &dir);
    // revert goes back to what is saved
    ed.set_attribute(&mut ui, bar, "label", Some("x")).unwrap();
    ed.remove(&mut ui, &[empty]).unwrap();
    ed.revert(&mut ui);
    assert!(!ed.status(&ui).dirty);
    assert_round_trip(&ui, &dir);
}

#[test]
fn rule_edits_are_written_into_the_stylesheet_and_a_class_is_extracted() {
    let dir = folder("css");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let bar = id(&ui, "bar");
    // a live edit of a rule, as the Styles tab makes it
    let styles = ui.matched_styles(bar);
    let rule = styles.rules.iter().find(|r| r.selectors == ".bar").expect("the .bar rule");
    assert_eq!(rule.file.as_deref(), Some("page.css"));
    let before = ui.style_edits().to_vec();
    ui.edit_style(&rule.target, "height", EditChange::Set { value: "48".into(), important: false }).unwrap();
    ui.edit_style(&rule.target, "align-items", EditChange::Set { value: "center".into(), important: false }).unwrap();
    ed.record_styles(&ui, before);
    // the bar's own style becomes a class
    ed.extract_class(&mut ui, bar, "spaced").unwrap();
    assert!(ui.has_class(bar, "spaced"));
    ui.update(400.0, 300.0);
    assert_eq!(ui.computed(bar, "gap").map(|v| ui.format_value(&v)).as_deref(), Some("4"));
    let (diffs, notes) = ed.diff(&ui);
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(diffs.iter().map(|d| d.file.as_str()).collect::<Vec<_>>(), ["page.rfml", "page.css"]);
    let report = ed.save(&mut ui);
    assert_eq!(report.skipped, Vec::new());
    assert_eq!(read(&dir, "page.css"), CSS.replace("height: 40;", "height: 48;\n  align-items: center;") + "\n.spaced {\n  gap: 4;\n  padding: 8;\n}\n");
    assert_eq!(read(&dir, "page.rfml"), PAGE.replace("class=\"bar\" style=\"gap: 4; padding: 8\"", "class=\"bar spaced\""));
    // the stylesheet was loaded again: the look is the same without live edits of the file's rules
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(bar).unwrap().rect.height, 48.0);
    assert!(ed.diff(&ui).0.is_empty(), "{:?}", ed.diff(&ui));
    let mut fresh = open(&dir);
    fresh.update(400.0, 300.0);
    let fresh_bar = id(&fresh, "bar");
    assert_eq!(fresh.layout(fresh_bar).unwrap().rect, ui.layout(bar).unwrap().rect);
    assert_eq!(fresh.computed(fresh_bar, "gap").map(|v| fresh.format_value(&v)).as_deref(), Some("4"));
}

#[test]
fn a_subtree_is_saved_as_a_component() {
    let dir = folder("component");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let (page, bar) = (id(&ui, "page"), id(&ui, "bar"));
    let before = ui.layout(bar).unwrap().rect;
    let (card, file) = ed.save_as_component(&mut ui, bar, "tool-bar", &["class".to_string()], None).unwrap();
    assert_eq!(file, "components/tool-bar.rfml");
    assert!(ui.context().node(page).unwrap().children.contains(&card));
    assert_eq!(ui.get(card, "id").unwrap().as_str(), Some("bar"), "the id stays on the instance");
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(card).unwrap().rect, before, "the instance takes the place and the size of the element");
    let (diffs, _) = ed.diff(&ui);
    assert_eq!(diffs.iter().map(|d| (d.file.as_str(), d.new)).collect::<Vec<_>>(), [("page.rfml", false), ("components/tool-bar.rfml", true)]);
    ed.save(&mut ui);
    assert_eq!(read(&dir, "components/tool-bar.rfml"), "<component name=\"tool-bar\" scoped style=\"gap: 4; padding: 8\">\n  <text id=\"one\">One</text>\n  <text id='two' class=\"big\">Two</text>\n</component>\n");
    assert_eq!(
        read(&dir, "page.rfml"),
        PAGE.replace("  <link rel=\"stylesheet\"", "  <link rel=\"component\" href=\"components/tool-bar.rfml\"/>\n  <link rel=\"stylesheet\"").replace("  <box id=\"bar\" class=\"bar\" style=\"gap: 4; padding: 8\">\n    <text id=\"one\">One</text>\n    <text id='two' class=\"big\">Two</text>\n  </box>\n", "  <tool-bar id=\"bar\" class=\"bar\"/>\n")
    );
    let mut fresh = open(&dir);
    fresh.update(400.0, 300.0);
    assert_eq!(fresh.layout(id(&fresh, "bar")).unwrap().rect, before);
    // undo puts the element back
    assert!(ed.undo(&mut ui));
    assert!(ui.context().node(page).unwrap().children.contains(&bar));
    // an element that holds text: its chosen attributes become props
    let two = id(&ui, "two");
    let (label, _) = ed.save_as_component(&mut ui, two, "big-label", &["class".to_string()], Some("parts/label.rfml")).unwrap();
    assert!(ed.markup_of(&ui, label).unwrap().contains("<big-label class=\"big\"/>"));
    let (diffs, _) = ed.diff(&ui);
    let component = diffs.iter().find(|d| d.file == "parts/label.rfml").expect("the new file");
    assert!(component.diff.contains("+<component name=\"big-label\" scoped props=\"class='big'\">") && component.diff.contains("+  <text id='two' class=\"{class}\">Two</text>"), "{}", component.diff);
}

#[test]
fn a_bundle_cannot_be_written() {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Editor);
    let files = vec![("page.rfml".to_string(), PAGE.replace("  <include src=\"part.rfml\"/>\n", "").into_bytes()), ("page.css".to_string(), CSS.as_bytes().to_vec())];
    ui.set_assets(renderfi::BundleAssets::from_rfb(rf_bundle::write_rfb(&files, true)).unwrap());
    let root = ui.load_markup_file("page.rfml").unwrap();
    ui.set_root(root).unwrap();
    let mut ed = Editor::new();
    let two = id(&ui, "two");
    ed.set_attribute(&mut ui, two, "class", Some("small")).unwrap();
    let (diffs, _) = ed.diff(&ui);
    assert!(diffs[0].path.is_none());
    let report = ed.save(&mut ui);
    assert!(report.saved.is_empty());
    assert!(report.skipped[0].1.contains("bundle") && report.skipped[0].1.contains("Editor.export"), "{report:?}");
    assert!(ed.status(&ui).dirty);
}

#[test]
fn handles_are_hit_where_they_are_drawn() {
    let dir = folder("handles");
    let ui = open(&dir);
    let bar = id(&ui, "bar");
    let b = ui.box_model(bar).unwrap();
    let list = handles(&ui, bar);
    let at = |kind: HandleKind| list.iter().find(|h| h.kind == kind).unwrap_or_else(|| panic!("no {kind:?} handle")).rect;
    let middle = |r: renderfi::Rect| (r.x + r.width / 2.0, r.y + r.height / 2.0);
    // the size handles are on the right edge, the bottom edge and the corner
    assert_eq!(middle(at(HandleKind::Width)), (b.border.x + b.border.width, b.border.y + b.border.height / 2.0));
    assert_eq!(middle(at(HandleKind::Height)), (b.border.x + b.border.width / 2.0, b.border.y + b.border.height));
    assert_eq!(middle(at(HandleKind::Size)), (b.border.x + b.border.width, b.border.y + b.border.height));
    // padding handles are on the content box, the gap handle between the two texts
    assert_eq!(middle(at(HandleKind::Padding(3))).0, b.content.x);
    assert_eq!(middle(at(HandleKind::Padding(0))).1, b.content.y);
    let (one, two) = (ui.box_model(id(&ui, "one")).unwrap().border, ui.box_model(id(&ui, "two")).unwrap().border);
    assert_eq!(middle(at(HandleKind::Gap { across: true })).0, (one.x + one.width + two.x) / 2.0);
    // every handle is hit at its middle, and nothing is hit far away
    for h in &list {
        let (x, y) = middle(h.rect);
        let hit = handle_at(&list, x, y).expect("a handle at its own middle");
        assert!(hit.kind == h.kind || list.iter().position(|o| o.kind == hit.kind) < list.iter().position(|o| o.kind == h.kind), "{:?} is covered by {:?}", h.kind, hit.kind);
    }
    assert_eq!(handle_at(&list, b.border.x + 20.0, b.border.y + 20.0), None);
    // the marks draw every handle
    let mut ed = Editor::new();
    ed.select(&ui, &[bar]);
    let marks = Canvas::default().marks(&ed, &ui);
    for h in &list {
        assert!(marks.iter().any(|m| matches!(m, renderfi::Mark::Fill { rect, .. } if *rect == h.rect)), "{:?} is not drawn", h.kind);
    }
}

fn press(x: f32, y: f32, mods: Modifiers) -> Input {
    Input::PointerDown { x, y, button: PointerButton::Primary, mods }
}

fn release(x: f32, y: f32) -> Input {
    Input::PointerUp { x, y, button: PointerButton::Primary }
}

#[test]
fn the_pointer_selects_resizes_and_moves() {
    let dir = folder("pointer");
    let mut ui = open(&dir);
    let (mut ed, mut canvas) = (Editor::new(), Canvas::default());
    let (bar, one, two, empty) = (id(&ui, "bar"), id(&ui, "one"), id(&ui, "two"), id(&ui, "empty"));
    let middle = |ui: &Ui, n: NodeId| {
        let r = ui.box_model(n).unwrap().border;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    let none = Modifiers::default();
    // a click selects, Shift adds
    let (x, y) = middle(&ui, one);
    assert!(canvas.event(&mut ed, &mut ui, &press(x, y, none)));
    canvas.event(&mut ed, &mut ui, &release(x, y));
    assert_eq!(ed.selection(), [one]);
    let (x2, y2) = middle(&ui, two);
    canvas.event(&mut ed, &mut ui, &press(x2, y2, Modifiers { shift: true, ..none }));
    canvas.event(&mut ed, &mut ui, &release(x2, y2));
    assert_eq!(ed.selection(), [one, two]);
    // the width handle of the bar: its parent is a column, so the width is `width`
    ed.select(&ui, &[bar]);
    let b = ui.box_model(bar).unwrap().border;
    let (hx, hy) = (b.x + b.width, b.y + b.height / 2.0);
    canvas.event(&mut ed, &mut ui, &press(hx, hy, none));
    canvas.event(&mut ed, &mut ui, &Input::PointerMove { x: hx - 60.0, y: hy });
    canvas.event(&mut ed, &mut ui, &Input::PointerMove { x: hx - 100.0, y: hy });
    canvas.event(&mut ed, &mut ui, &release(hx - 100.0, hy));
    ui.update(400.0, 300.0);
    assert_eq!(ui.box_model(bar).unwrap().border.width, b.width - 100.0);
    assert!(ed.markup_of(&ui, bar).unwrap().contains(&format!("width: {}", b.width - 100.0)));
    // the width handle of a text in the bar (a row): the size along the row is `flex-basis`
    ed.select(&ui, &[one]);
    let o = ui.box_model(one).unwrap().border;
    canvas.event(&mut ed, &mut ui, &press(o.x + o.width, o.y + o.height / 2.0, none));
    canvas.event(&mut ed, &mut ui, &Input::PointerMove { x: o.x + o.width + 30.0, y: o.y + o.height / 2.0 });
    canvas.event(&mut ed, &mut ui, &release(o.x + o.width + 30.0, o.y + o.height / 2.0));
    assert!(ed.markup_of(&ui, one).unwrap().contains(&format!("flex-basis: {}", (o.width + 30.0).round())), "{}", ed.markup_of(&ui, one).unwrap());
    // a drag of the whole handle is one undo step
    assert!(ed.undo(&mut ui));
    assert!(!ed.markup_of(&ui, one).unwrap().contains("flex-basis"));
    // the left padding handle
    ed.select(&ui, &[bar]);
    ui.update(400.0, 300.0);
    let p = handles(&ui, bar).into_iter().find(|h| h.kind == HandleKind::Padding(3)).unwrap().rect;
    let (px, py) = (p.x + p.width / 2.0, p.y + p.height / 2.0);
    canvas.event(&mut ed, &mut ui, &press(px, py, none));
    canvas.event(&mut ed, &mut ui, &Input::PointerMove { x: px + 12.0, y: py });
    canvas.event(&mut ed, &mut ui, &release(px + 12.0, py));
    assert!(ed.markup_of(&ui, bar).unwrap().contains("padding: 8 8 8 20"), "{}", ed.markup_of(&ui, bar).unwrap());
    // drag "two" into the empty box; with Ctrl a copy goes there
    ui.update(400.0, 300.0);
    let (x, y) = middle(&ui, two);
    let (ex, ey) = middle(&ui, empty);
    canvas.event(&mut ed, &mut ui, &press(x, y, none));
    canvas.event(&mut ed, &mut ui, &Input::PointerMove { x: ex, y: ey });
    assert!(canvas.marks(&ed, &ui).iter().any(|m| matches!(m, renderfi::Mark::Outline { width, .. } if *width == 2.0)), "the drop mark");
    canvas.event(&mut ed, &mut ui, &release(ex, ey));
    assert_eq!(ui.context().node(empty).unwrap().children, vec![two]);
    ui.update(400.0, 300.0);
    let (x, y) = middle(&ui, one);
    let (bx, by) = middle(&ui, two);
    canvas.event(&mut ed, &mut ui, &press(x, y, Modifiers { ctrl: true, ..none }));
    canvas.event(&mut ed, &mut ui, &Input::PointerMove { x: bx, y: by - 4.0 });
    canvas.event(&mut ed, &mut ui, &release(bx, by - 4.0));
    assert_eq!(ui.context().node(empty).unwrap().children.len(), 2);
    assert_eq!(ui.context().node(bar).unwrap().children, vec![one], "the original stays");
    // Delete takes the selected copy away, Ctrl+Z brings it back
    let key = |key, mods| Input::Key { key, pressed: true, mods };
    canvas.event(&mut ed, &mut ui, &key(renderfi::Key::Delete, none));
    assert_eq!(ui.context().node(empty).unwrap().children, vec![two]);
    canvas.event(&mut ed, &mut ui, &key(renderfi::Key::Char('z'), Modifiers { ctrl: true, ..none }));
    assert_eq!(ui.context().node(empty).unwrap().children.len(), 2);
    ed.save(&mut ui);
    assert_round_trip(&ui, &dir);
}
