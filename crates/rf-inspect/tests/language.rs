//! The `Language` domain and keyed text properties: an edit of a text
//! that comes from a language key changes the key's text in the active
//! language, for every node with the key; in editor mode the language file
//! is written by `Editor.save`.

use renderfi::{DirAssets, Mode, NodeId, Ui};
use rf_inspect::{Agent, Json};
use std::path::{Path, PathBuf};

const EN: &str = "# English (also the text written in the markup)\nmenu.file = File\nmenu.edit = Edit\nstatus.count = {count} of {total} selected\n";
const DE: &str = "# Deutsch\nmenu.file = Datei\nstatus.count = {count} von {total} gewählt\n";
const AR: &str = "# Arabic\nmenu.file = ملف\nmenu.edit = تحرير\n";

const PAGE: &str = r#"<box id="page" style="flex-direction: column">
  <box id="bar">
    <text id="a" text-key="menu.file">File</text>
    <text id="b" text-key="menu.edit">Edit</text>
  </box>
  <text id="c" text-key="menu.file">File</text>
  <text id="n" text-key="status.count" text-args="count=2; total=5">2 of 5 selected</text>
  <input id="i" placeholder="Search" placeholder-key="menu.search"/>
</box>
"#;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-inspect-lang-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lang")).unwrap();
    for (file, text) in [("lang/en.lang", EN), ("lang/de.lang", DE), ("lang/ar.lang", AR), ("page.rfml", PAGE)] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

fn open(dir: &Path, mode: Mode) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(mode);
    ui.load_default_fonts();
    ui.set_assets(DirAssets::new(dir));
    ui.add_language_file("de", "lang/de.lang").unwrap();
    ui.add_language_file("ar", "lang/ar.lang").unwrap();
    ui.load_language_file("en", "lang/en.lang").unwrap();
    let text = String::from_utf8(ui.read_asset("page.rfml").unwrap()).unwrap();
    let root = ui.load_markup_as(&text, "page.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no #{name}"))
}

fn call(agent: &mut Agent, ui: &mut Ui, method: &str, params: &[(&str, Json)]) -> Json {
    agent.call(ui, method, &Json::obj(params.iter().cloned())).unwrap_or_else(|e| panic!("{method}: {e}"))
}

#[test]
fn the_language_methods() {
    let dir = folder("methods");
    let mut ui = open(&dir, Mode::Debug);
    let mut agent = Agent::new("lang");
    // the languages, with their files
    let langs = call(&mut agent, &mut ui, "Language.getLanguages", &[]);
    assert_eq!(langs.get("active").as_str(), Some("en"));
    let codes: Vec<&str> = langs.get("languages").items().iter().filter_map(|l| l.get("code").as_str()).collect();
    assert_eq!(codes, ["de", "ar", "en"]);
    assert_eq!(langs.get("languages").items()[0].get("file").as_str(), Some("lang/de.lang"));
    assert_eq!(langs.get("languages").items()[0].get("writable").as_bool(), Some(true));
    // the table side by side: missing keys are marked
    let table = call(&mut agent, &mut ui, "Language.getTable", &[]);
    let row = |t: &Json, key: &str| t.get("keys").items().iter().find(|k| k.get("key").as_str() == Some(key)).cloned().unwrap_or_else(|| panic!("no {key} in {t}"));
    let edit = row(&table, "menu.edit");
    assert_eq!((edit.get("values").get("en").as_str(), edit.get("values").get("ar").as_str(), edit.get("values").get("de").as_str()), (Some("Edit"), Some("تحرير"), None));
    assert_eq!(edit.get("missing").items(), [Json::from("de")]);
    assert_eq!(row(&table, "menu.file").get("used").as_u64(), Some(2));
    assert_eq!(row(&table, "status.count").get("placeholders").items(), [Json::from("count"), Json::from("total")]);
    // search, and the keys of a subtree only (also a key no language has)
    let found = call(&mut agent, &mut ui, "Language.getTable", &[("search", "datei".into())]);
    assert_eq!(found.get("keys").items().len(), 1);
    let (bar, page) = (id(&ui, "bar"), id(&ui, "page"));
    let bar = call(&mut agent, &mut ui, "Language.getTable", &[("nodeId", bar.0.into())]);
    let keys: Vec<&str> = bar.get("keys").items().iter().filter_map(|k| k.get("key").as_str()).collect();
    assert_eq!(keys, ["menu.edit", "menu.file"]);
    let page = call(&mut agent, &mut ui, "Language.getTable", &[("nodeId", page.0.into())]);
    assert_eq!(row(&page, "menu.search").get("missing").items().len(), 3);
    // which nodes use a key
    let usage = call(&mut agent, &mut ui, "Language.getKeyUsage", &[("key", "menu.file".into())]);
    let nodes: Vec<u64> = usage.get("nodes").items().iter().filter_map(|n| n.get("nodeId").as_u64()).collect();
    assert_eq!(nodes, [id(&ui, "a").0, id(&ui, "c").0]);
    // a text in a language that is not on show, then show it
    let set = call(&mut agent, &mut ui, "Language.setTranslation", &[("key", "menu.edit".into()), ("text", "Bearbeiten".into()), ("code", "de".into())]);
    assert_eq!((set.get("file").as_str(), set.get("writeBack").as_bool()), (Some("lang/de.lang"), Some(false)));
    assert!(set.get("hint").as_str().unwrap().contains("Editor.enable"));
    call(&mut agent, &mut ui, "Language.setLanguage", &[("code", "de".into())]);
    assert_eq!(ui.shown_text(id(&ui, "b")), "Bearbeiten");
    // right to left
    call(&mut agent, &mut ui, "Language.setLanguage", &[("code", "ar".into())]);
    call(&mut agent, &mut ui, "Language.setTranslation", &[("key", "menu.file".into()), ("text", "ملف جديد".into())]);
    assert_eq!((ui.shown_text(id(&ui, "a")), ui.shown_text(id(&ui, "c"))), ("ملف جديد".to_string(), "ملف جديد".to_string()));
    assert!(agent.call(&mut ui, "Language.setLanguage", &Json::obj([("code", "fr".into())])).is_err());
    call(&mut agent, &mut ui, "Language.setLanguage", &[("code", Json::Null)]);
    assert_eq!(ui.language(), None);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_keyed_text_edit_changes_the_language() {
    let dir = folder("keyed");
    let mut ui = open(&dir, Mode::Debug);
    let mut agent = Agent::new("lang");
    let (a, c) = (id(&ui, "a"), id(&ui, "c"));
    // Props says where the text comes from
    let props = call(&mut agent, &mut ui, "Renderfi.getProperties", &[("nodeId", a.0.into())]);
    let text = props.get("properties").items().iter().find(|p| p.get("name").as_str() == Some("text")).unwrap().clone();
    let keyed = text.get("keyed");
    assert_eq!((keyed.get("key").as_str(), keyed.get("language").as_str(), keyed.get("template").as_str(), keyed.get("file").as_str()), (Some("menu.file"), Some("en"), Some("File"), Some("lang/en.lang")));
    // both ways of setting a property change the key's text: every node with it
    for (k, method) in ["DOM.setAttributeValue", "Renderfi.setProperty"].into_iter().enumerate() {
        let want = format!("Files {k}");
        let set = call(&mut agent, &mut ui, method, &[("nodeId", a.0.into()), ("name", "text".into()), ("value", want.as_str().into())]);
        assert_eq!(set.get("key").as_str(), Some("menu.file"));
        ui.update(400.0, 300.0);
        assert_eq!((ui.shown_text(a), ui.shown_text(c)), (want.clone(), want.clone()));
        assert_eq!(ui.get(a, "text").unwrap().as_str(), Some("File"), "the node's own text stays");
    }
    // a key the language does not have yet: it gets it
    let i = id(&ui, "i");
    call(&mut agent, &mut ui, "DOM.setAttributeValue", &[("nodeId", i.0.into()), ("name", "placeholder".into()), ("value", "Find".into())]);
    assert_eq!(ui.translate("menu.search"), Some("Find"));
    // a template: dropping a placeholder that the markup passes is said
    let n = id(&ui, "n");
    let props = call(&mut agent, &mut ui, "Renderfi.getProperties", &[("nodeId", n.0.into())]);
    let keyed = props.get("properties").items().iter().find(|p| p.get("name").as_str() == Some("text")).unwrap().get("keyed").clone();
    assert_eq!(keyed.get("template").as_str(), Some("{count} of {total} selected"));
    assert_eq!(keyed.get("args").items(), [Json::from("count"), Json::from("total")]);
    let kept = call(&mut agent, &mut ui, "Renderfi.setProperty", &[("nodeId", n.0.into()), ("name", "text".into()), ("value", "{count}/{total} chosen".into())]);
    assert!(kept.get("warning").is_null());
    assert_eq!(ui.shown_text(n), "2/5 chosen");
    let lost = call(&mut agent, &mut ui, "Renderfi.setProperty", &[("nodeId", n.0.into()), ("name", "text".into()), ("value", "{count} chosen".into())]);
    assert!(lost.get("warning").as_str().unwrap().contains("{total}"), "{lost}");
    // edit only this node: the key goes, the text is the node's own
    let own = call(&mut agent, &mut ui, "DOM.setAttributeValue", &[("nodeId", c.0.into()), ("name", "text".into()), ("value", "Mine".into()), ("thisNode", true.into())]);
    assert_eq!(own.get("removed").as_str(), Some("text-key"));
    assert_eq!((ui.shown_text(c), ui.shown_text(a)), ("Mine".to_string(), "Files 1".to_string()));
    // without a language every node shows its own text: a plain set
    ui.clear_language();
    call(&mut agent, &mut ui, "DOM.setAttributeValue", &[("nodeId", a.0.into()), ("name", "text".into()), ("value", "Plain".into())]);
    assert_eq!(ui.get(a, "text").unwrap().as_str(), Some("Plain"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn editor_mode_writes_the_language_file() {
    let dir = folder("editor");
    let mut ui = open(&dir, Mode::Editor);
    let mut agent = Agent::new("lang");
    call(&mut agent, &mut ui, "Editor.enable", &[]);
    let (a, c) = (id(&ui, "a"), id(&ui, "c"));
    let set = call(&mut agent, &mut ui, "DOM.setAttributeValue", &[("nodeId", a.0.into()), ("name", "text".into()), ("value", "Files".into())]);
    assert_eq!(set.get("writeBack").as_bool(), Some(true));
    call(&mut agent, &mut ui, "Language.setTranslation", &[("key", "menu.view".into()), ("text", "View".into())]);
    let state = call(&mut agent, &mut ui, "Editor.getState", &[]);
    assert_eq!((state.get("dirty").as_bool(), state.get("undo").as_str()), (Some(true), Some("Translate menu.view")));
    let diff = call(&mut agent, &mut ui, "Editor.diff", &[]);
    let text = diff.get("text").as_str().unwrap();
    assert!(text.contains("+menu.file = Files") && text.contains("+menu.view = View"), "{text}");
    assert_eq!(diff.get("files").items()[0].get("file").as_str(), Some("lang/en.lang"));
    // undo and redo
    call(&mut agent, &mut ui, "Editor.undo", &[]);
    assert_eq!(ui.translate("menu.view"), None);
    call(&mut agent, &mut ui, "Editor.redo", &[]);
    // the save writes the line and adds the new one beside its kind
    let saved = call(&mut agent, &mut ui, "Editor.save", &[]);
    assert_eq!(saved.get("saved").items(), [Json::from("lang/en.lang")]);
    let file = std::fs::read_to_string(dir.join("lang/en.lang")).unwrap();
    assert_eq!(file, EN.replace("menu.file = File\nmenu.edit = Edit\n", "menu.file = Files\nmenu.edit = Edit\nmenu.view = View\n"));
    // edit only this node: the markup loses the key and gets the text
    call(&mut agent, &mut ui, "Renderfi.setProperty", &[("nodeId", c.0.into()), ("name", "text".into()), ("value", "Mine".into()), ("thisNode", true.into())]);
    let markup = call(&mut agent, &mut ui, "Editor.getSource", &[("nodeId", c.0.into())]);
    assert_eq!(markup.get("markup").as_str(), Some("<text id=\"c\">Mine</text>"));
    call(&mut agent, &mut ui, "Editor.save", &[]);
    assert!(std::fs::read_to_string(dir.join("page.rfml")).unwrap().contains("<text id=\"c\">Mine</text>"));
    std::fs::remove_dir_all(dir).ok();
}
