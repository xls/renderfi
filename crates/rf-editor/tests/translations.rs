//! Translations in the editor: a text of a language key changes in the
//! language, every node with the key follows, and the language file gets
//! only the bytes of the change (with undo, redo, diff and save).

use renderfi::{DirAssets, Mode, NodeId, Ui};
use rf_editor::Editor;
use std::path::{Path, PathBuf};

const EN: &str = "# English (also the text written in the markup)
menu.file = File
menu.edit = Edit

# tools
tool.select   = Select
tool.move     = Move
status.count = {count} selected
";

const AR: &str = "# Arabic: right to left
menu.file = ملف
menu.edit = تحرير
";

const PAGE: &str = "<box id=\"page\">
  <text id=\"a\" text-key=\"menu.file\">File</text>
  <text id=\"b\" text-key=\"menu.file\">File</text>
  <text id=\"c\" text-key=\"menu.edit\">Edit</text>
</box>
";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-editor-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in [("en.lang", EN), ("ar.lang", AR), ("keys.rfml", PAGE)] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

/// The page in editor mode, English on show and Arabic beside it.
fn open(dir: &Path) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Editor);
    ui.set_assets(DirAssets::new(dir));
    ui.add_language_file("ar", "ar.lang").unwrap();
    ui.load_language_file("en", "en.lang").unwrap();
    let text = String::from_utf8(ui.read_asset("keys.rfml").unwrap()).unwrap();
    let root = ui.load_markup_as(&text, "keys.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no #{name}"))
}

#[test]
fn translations_are_written_to_the_language_file() {
    let dir = folder("lang");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    let (a, b, c) = (id(&ui, "a"), id(&ui, "b"), id(&ui, "c"));
    // typing: every node with the key follows, and it is one undo step
    for typed in ["Fi", "Files", "Files and folders"] {
        assert_eq!(ed.set_translation(&mut ui, None, "menu.file", typed).unwrap(), "en.lang");
    }
    ed.seal();
    ui.update(400.0, 300.0);
    assert_eq!((ui.shown_text(a).as_str(), ui.shown_text(b).as_str(), ui.shown_text(c).as_str()), ("Files and folders", "Files and folders", "Edit"));
    // a key the file does not have: a line beside the keys like it, the = lined up
    ed.set_translation(&mut ui, None, "tool.scale", "Scale").unwrap();
    ed.seal();
    let (diffs, _) = ed.diff(&ui);
    assert_eq!(diffs.len(), 1, "{diffs:?}");
    assert!(diffs[0].diff.contains("-menu.file = File\n+menu.file = Files and folders") && diffs[0].diff.contains("+tool.scale    = Scale"), "{}", diffs[0].diff);
    assert!(diffs[0].path.is_some());
    assert!(ed.status(&ui).dirty);
    // undo and redo go through the table and the text
    assert_eq!(ed.status(&ui).undo.as_deref(), Some("Translate tool.scale"));
    assert!(ed.undo(&mut ui));
    assert_eq!(ui.translate("tool.scale"), None);
    assert!(ed.undo(&mut ui));
    assert_eq!(ui.translate("menu.file"), Some("File"));
    assert!(ed.diff(&ui).0.is_empty());
    assert!(ed.redo(&mut ui) && ed.redo(&mut ui));
    assert_eq!(ui.translate("menu.file"), Some("Files and folders"));
    // the save writes only those bytes
    let report = ed.save(&mut ui);
    assert_eq!(report.saved, ["en.lang"], "{report:?}");
    let want = EN.replace("menu.file = File", "menu.file = Files and folders").replace("tool.move     = Move\n", "tool.move     = Move\ntool.scale    = Scale\n");
    assert_eq!(read(&dir, "en.lang"), want);
    assert!(!ed.status(&ui).dirty);
    // the file reads back as the table that is on show
    assert_eq!(open(&dir).language_table("en"), ui.language_table("en"));
    // a revert after a save takes back only the newer change
    ed.set_translation(&mut ui, None, "menu.edit", "Change").unwrap();
    ed.revert(&mut ui);
    assert_eq!(ui.translate("menu.edit"), Some("Edit"));
    assert_eq!(read(&dir, "en.lang"), want);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn right_to_left_translations_round_trip() {
    let dir = folder("rtl");
    let mut ui = open(&dir);
    let mut ed = Editor::new();
    // a language that is not on show: its table and file change, the page does not
    ed.set_translation(&mut ui, Some("ar"), "menu.file", "ملف جديد").unwrap();
    ed.set_translation(&mut ui, Some("ar"), "menu.view", "عرض").unwrap();
    assert_eq!(ui.shown_text(id(&ui, "a")), "File");
    assert_eq!(ed.save(&mut ui).saved, ["ar.lang"]);
    assert_eq!(read(&dir, "ar.lang"), format!("{}menu.view = عرض\n", AR.replace("= ملف\n", "= ملف جديد\n")));
    ui.use_language("ar").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.shown_text(id(&ui, "b")), "ملف جديد");
    assert_eq!(open(&dir).language_table("ar").unwrap()["menu.view"], "عرض");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_language_from_code_cannot_be_written_back() {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Editor);
    let root = ui.load_markup("<box><text id=\"t\" text-key=\"hi\">Hi</text></box>").unwrap();
    ui.set_root(root).unwrap();
    ui.set_language_text("de", "hi = Hallo\nbye = Tschüss");
    let mut ed = Editor::new();
    assert_eq!(ed.set_translation(&mut ui, None, "hi", "Guten Tag").unwrap(), "lang:de");
    assert_eq!(ed.language_target(&ui, "de"), ("lang:de".to_string(), false));
    assert_eq!(ui.shown_text(id(&ui, "t")), "Guten Tag");
    let (diffs, _) = ed.diff(&ui);
    assert!(diffs[0].path.is_none() && diffs[0].diff.contains("+hi = Guten Tag"), "{diffs:?}");
    let report = ed.save(&mut ui);
    assert!(report.saved.is_empty(), "{report:?}");
    assert!(report.skipped[0].0 == "lang:de" && report.skipped[0].1.contains("given as text in code") && report.skipped[0].1.contains("Editor.export"), "{report:?}");
    // export writes the whole table as a language file
    let out = std::env::temp_dir().join(format!("rf-editor-{}-de.lang", std::process::id()));
    ed.export(&ui, "lang:de", &out).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "bye = Tschüss\nhi = Guten Tag\n");
    let _ = std::fs::remove_file(out);
    assert!(ed.set_translation(&mut ui, Some("fr"), "hi", "Salut").is_err());
    assert!(ed.set_translation(&mut ui, None, "two words", "x").is_err());
}
