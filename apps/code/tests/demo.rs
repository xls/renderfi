//! The code demo, headless: the file tree, tabs, background loading,
//! typing, find, completions and the clipboard requests. A picture of it
//! goes to out/code-demo.png.

#[path = "../../../examples/code/demo.rs"]
mod demo;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::{Action, ClipboardRequest, Key, Ui};
use rf_testkit::{Driver, TestApp, css, text};
use rf_widgets::code;

/// The demo's logic as a test driver; clipboard requests are kept.
struct App {
    demo: Option<demo::Demo>,
    clipboard: Vec<ClipboardRequest>,
}

impl Driver for App {
    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        if let Some(d) = &mut self.demo {
            d.handle(ui, action);
        }
        // (a window would serve these: rf-app's ClipboardHost)
        self.clipboard.extend(ui.take_clipboard_requests());
    }

    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.demo.as_mut().is_some_and(|d| d.after_update(ui))
    }
}

fn open() -> TestApp<App> {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(renderfi::BundleAssets::new(ASSETS));
    let d = demo::load(&mut ui);
    let mut t = TestApp::new(ui, App { demo: Some(d), clipboard: Vec::new() }, (1100.0, 700.0));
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
    // Ctrl+C asks the window to set the clipboard (no app code)
    code::set_selections(&mut t.ui, ed, &[(0, 3)]);
    t.press("Ctrl+C");
    assert_eq!(t.app.clipboard.last(), Some(&ClipboardRequest::Set { primary: false, clip: renderfi::Clip { text: "//!".into(), html: None } }));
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
    t.save_screenshot(std::path::Path::new("../../out/code-demo.png"));
}

/// Frames in real time (threads read files, servers answer) until `cond`.
fn wait_real(t: &mut TestApp<App>, what: &str, mut cond: impl FnMut(&mut TestApp<App>) -> bool) {
    let until = renderfi::time::Instant::now() + std::time::Duration::from_secs(10);
    while !cond(t) {
        assert!(renderfi::time::Instant::now() < until, "timed out waiting for {what}");
        t.frame();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A folder with two Rust files (and a build folder the tree leaves out).
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rf-code-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("src/a.rs"), "fn main() {\n    let n = area();\n}\n").unwrap();
    std::fs::write(dir.join("src/b.rs"), "// the area\npub fn area() -> u32 {\n    4\n}\n").unwrap();
    std::fs::write(dir.join("target/skip.rs"), "").unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn open_folder(dir: &std::path::Path, config: rf_lsp::Config) -> TestApp<App> {
    let mut ui = Ui::with_threads(1);
    let d = demo::load_folder(&mut ui, dir, config);
    let mut t = TestApp::new(ui, App { demo: Some(d), clipboard: Vec::new() }, (1100.0, 700.0));
    wait_real(&mut t, "the file list", |t| t.count(&text("a.rs").within(css(".files"))) == 1);
    assert_eq!(t.count(&text("skip.rs")), 0, "build folders are left out");
    t
}

#[test]
fn a_folder_on_disk_and_a_place_in_another_file() {
    let dir = folder("places");
    let mut t = open_folder(&dir, rf_lsp::Config::empty());
    t.click(text("a.rs").within(css(".files")));
    wait_real(&mut t, "a.rs", |t| t.app.demo.as_ref().unwrap().is_loaded("src/a.rs"));
    // a place in b.rs (as a definition gives it): a new tab, then the place
    let at = rf_lsp::Location { path: dir.join("src/b.rs"), uri: String::new(), start: (1, 7), end: (1, 11), encoding: rf_lsp::Encoding::Utf16 };
    t.app.demo.as_mut().unwrap().show_location(&mut t.ui, &at);
    wait_real(&mut t, "b.rs", |t| t.app.demo.as_ref().unwrap().is_loaded("src/b.rs"));
    let ed = editor(&t);
    let start = "// the area\n".len();
    assert_eq!(code::selections(&mut t.ui, ed)[0], (start + 7, start + 11));
}

/// The app with a language server: the fake server of rf-lsp, when it is
/// built (`cargo test --workspace` builds it; `-p code` alone does not).
#[test]
fn language_server_in_the_app() {
    let fake = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join(format!("rf-lsp-fake-server{}", std::env::consts::EXE_SUFFIX));
    if !fake.is_file() {
        eprintln!("{} is not built; skipped", fake.display());
        return;
    }
    let dir = folder("lsp");
    let uri = |f: &str| rf_util::uri::path_to_file_uri(&dir.join(f));
    let script = format!(
        r#"
initialize => result {{"capabilities":{{"textDocumentSync":2,"definitionProvider":true,"documentFormattingProvider":true,"renameProvider":true}}}}
textDocument/didOpen => notify textDocument/publishDiagnostics {{"uri":"$uri","diagnostics":[{{"range":{{"start":{{"line":1,"character":8}},"end":{{"line":1,"character":9}}}},"severity":2,"message":"from the server"}}]}}
textDocument/definition => result {{"uri":"{b}","range":{{"start":{{"line":1,"character":7}},"end":{{"line":1,"character":11}}}}}}
textDocument/formatting => result [{{"range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":0}}}},"newText":"// formatted\n"}}]
textDocument/rename => result {{"changes":{{"{a}":[{{"range":{{"start":{{"line":1,"character":8}},"end":{{"line":1,"character":9}}}},"newText":"size"}}]}}}}
"#,
        a = uri("src/a.rs"),
        b = uri("src/b.rs")
    );
    let script_path = dir.join("script.txt");
    std::fs::write(&script_path, script).unwrap();
    let log = dir.join("log.jsonl");
    let server = rf_lsp::ServerConfig::new("fake", fake.to_str().unwrap(), &[script_path.to_str().unwrap(), log.to_str().unwrap()], &["rust"]);
    let mut t = open_folder(&dir, rf_lsp::Config { servers: vec![server], extensions: Vec::new() });
    t.click(text("a.rs").within(css(".files")));
    wait_real(&mut t, "a.rs", |t| t.app.demo.as_ref().unwrap().is_loaded("src/a.rs"));
    let a = editor(&t);
    // the server's diagnostics, and its name in the status bar
    wait_real(&mut t, "diagnostics", |t| code::with_doc(&mut t.ui, a, |d| d.diagnostics.iter().any(|d| d.message == "from the server")).unwrap());
    wait_real(&mut t, "the status", |t| t.text(&css("#status-lsp")) == "fake");
    // F12: the definition is in b.rs, which opens in a tab
    code::set_selections(&mut t.ui, a, &[(20, 20)]);
    t.focus(&css("code-editor").visible());
    t.key(Key::F(12));
    wait_real(&mut t, "b.rs", |t| t.app.demo.as_ref().unwrap().is_loaded("src/b.rs"));
    let b = editor(&t);
    let start = "// the area\n".len();
    assert_eq!(code::selections(&mut t.ui, b)[0], (start + 7, start + 11));
    // back to a.rs: format, then rename through the rename bar
    t.click(text("a.rs").within(css(".tab")));
    t.click(text("Format"));
    wait_real(&mut t, "the format", |t| code::text(&mut t.ui, a).unwrap().starts_with("// formatted\n"));
    code::undo(&mut t.ui, a);
    code::set_selections(&mut t.ui, a, &[(20, 20)]);
    t.click(text("Rename").within(css(".bar")));
    wait_real(&mut t, "the rename bar", |t| t.is_visible(&css("#renamebar")));
    let input = t.node(&css("#rename"));
    t.ui.set(input, "text", "size").unwrap();
    t.click(text("Rename").within(css("#renamebar")));
    wait_real(&mut t, "the rename", |t| code::text(&mut t.ui, a).unwrap().contains("let size = area();"));
}
