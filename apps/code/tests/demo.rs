//! The code demo, headless: the file tree, tabs, background loading,
//! typing, find, completions and the clipboard requests. A picture of it
//! goes to out/code-demo.png.

#[path = "../../../examples/code/demo.rs"]
mod demo;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::{Action, Key, Ui};
use rf_testkit::{Driver, TestApp, css, text};
use rf_widgets::code;

/// The demo's logic as a test driver; clipboard requests are kept.
struct App {
    demo: Option<demo::Demo>,
    effects: Vec<demo::Effect>,
}

impl Driver for App {
    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        if let Some(d) = &mut self.demo {
            self.effects.extend(d.handle(ui, action));
        }
    }

    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.demo.as_mut().is_some_and(|d| d.after_update(ui))
    }
}

fn open() -> TestApp<App> {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(renderfi::BundleAssets::new(ASSETS));
    let d = demo::load(&mut ui);
    let mut t = TestApp::new(ui, App { demo: Some(d), effects: Vec::new() }, (1100.0, 700.0));
    t.frame();
    t
}

fn editor(t: &TestApp<App>) -> renderfi::NodeId {
    t.app.demo.as_ref().unwrap().editor().expect("an open tab")
}

#[test]
fn open_files_type_find_and_complete() {
    let mut t = open();
    t.click(text("main.rs").within(css(".files")));
    // the file arrives from a loader thread at a later update
    t.wait_for(|t| t.app.demo.as_ref().unwrap().is_loaded("project/src/main.rs"));
    let ed = editor(&t);
    t.click(text("glow.frag").within(css(".files")));
    t.wait_for(|t| t.app.demo.as_ref().unwrap().is_loaded("project/shaders/glow.frag"));
    let e2 = editor(&t);
    assert!(code::text(&mut t.ui, e2).unwrap().contains("#version"));
    assert_eq!(t.app.demo.as_ref().unwrap().open_paths(), ["project/src/main.rs", "project/shaders/glow.frag"]);
    // back to main.rs: its tab kept its text
    t.click(text("main.rs").within(css(".tab")));
    assert_eq!(editor(&t), ed);
    // the linter found the TODO
    let problems = code::with_doc(&mut t.ui, ed, |d| d.diagnostics.len()).unwrap();
    assert!(problems >= 1);
    // Ctrl+C asks the window to set the clipboard
    code::set_selections(&mut t.ui, ed, &[(0, 3)]);
    t.press("Ctrl+C");
    assert_eq!(t.app.effects.last(), Some(&demo::Effect::Copy("//!".into())));
    // find: Ctrl+F opens the bar with the selected text
    let at = code::with_doc(&mut t.ui, ed, |d| d.search_text("spawn", 0)).unwrap().unwrap();
    code::set_selections(&mut t.ui, ed, &[(at, at + 5)]);
    t.press("Ctrl+F");
    t.expect(css("#find-count")).text("1 of 3");
    // typing a word start asks for completions; the demo answers
    code::set_selections(&mut t.ui, ed, &[(at, at)]);
    t.focus(&css("code-editor").visible());
    t.key(Key::End);
    t.press("Enter");
    t.type_text("wo");
    t.key(Key::Enter);
    let line = code::with_doc(&mut t.ui, ed, |d| d.line(d.pos(d.primary_sel().head).line).trim().to_string()).unwrap();
    assert!(line.starts_with("wo") && line.len() > 2, "a completion went in: {line}");
    std::fs::create_dir_all("../../out").ok();
    t.save_png(std::path::Path::new("../../out/code-demo.png"));
}
