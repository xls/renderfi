//! The client against a fake server (`fake/server.rs`, a child process
//! that answers from a script), with real code editors in a headless Ui.
//! Each test checks one mapping: what the client sends (the server's log)
//! and what the editors show.

use renderfi::{Action, Key, NodeId, Ui};
use rf_lsp::{Config, Level, Lsp, LspEvent, ServerConfig, State};
use rf_testkit::{Driver, TestApp, css};
use rf_util::Json;
use rf_widgets::code::{self, Severity};
use std::path::{Path, PathBuf};
use std::time::Duration;
use renderfi::time::Instant;

/// The app part of the tests: editor events go to the client, and the
/// client runs after each frame.
struct Host {
    lsp: Lsp,
    events: Vec<LspEvent>,
}

impl Driver for Host {
    fn handle(&mut self, ui: &mut Ui, a: &Action) {
        if a.event == "emit" && a.name.starts_with("ed.") {
            pump(&mut self.lsp, ui, a.node);
        }
    }

    fn frame(&mut self, ui: &mut Ui) -> bool {
        let changed = self.lsp.update(ui);
        self.events.extend(self.lsp.take_events());
        changed
    }
}

fn pump(lsp: &mut Lsp, ui: &mut Ui, node: NodeId) {
    for ev in code::take_events(ui, node) {
        lsp.handle(ui, node, &ev);
    }
}

struct Fake {
    t: TestApp<Host>,
    dir: PathBuf,
    log: PathBuf,
    editors: Vec<NodeId>,
}

const EDITORS: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="ed1" language="rust" on-change="ed.change" on-request="ed.ask" on-save="ed.save" style="flex-grow: 1"/>
  <code-editor id="ed2" language="rust" on-change="ed.change" on-request="ed.ask" on-save="ed.save" style="flex-grow: 1"/>
</box>"#;

/// A fake server with `script` (where `$dir` is the test's folder as a
/// `file://` URI) and two editors.
fn fake(name: &str, script: &str) -> Fake {
    let dir = std::env::temp_dir().join(format!("rf-lsp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    let dir_uri = rf_util::uri::path_to_file_uri(&dir);
    let script_path = dir.join("script.txt");
    std::fs::write(&script_path, script.replace("$dir", &dir_uri)).unwrap();
    let log = dir.join("log.jsonl");
    let server = ServerConfig::new("fake", env!("CARGO_BIN_EXE_rf-lsp-fake-server"), &[script_path.to_str().unwrap(), log.to_str().unwrap()], &["rust"]);
    let mut lsp = Lsp::new(Config { servers: vec![server], extensions: Vec::new() });
    lsp.restart_delay = Duration::from_millis(30);
    lsp.refresh_delay = Duration::from_millis(1);
    lsp.add_folder(&dir);
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let root = ui.load_markup(EDITORS).unwrap();
    ui.set_root(root).unwrap();
    let t = TestApp::new(ui, Host { lsp, events: Vec::new() }, (800.0, 600.0));
    let editors = vec![t.ui.find("ed1").unwrap(), t.ui.find("ed2").unwrap()];
    Fake { t, dir, log, editors }
}

impl Fake {
    /// Put `text` in editor `i` (and on disk as `file`) and open it.
    fn open(&mut self, i: usize, file: &str, text: &str) -> NodeId {
        let ed = self.editors[i];
        let path = self.dir.join(file);
        std::fs::write(&path, text).unwrap();
        code::set_text(&mut self.t.ui, ed, text);
        code::take_events(&mut self.t.ui, ed);
        assert!(self.t.app.lsp.open(&mut self.t.ui, ed, &path));
        ed
    }

    fn uri(&self, file: &str) -> String {
        rf_util::uri::path_to_file_uri(&self.dir.join(file))
    }

    /// Frames (in real time: the server is a process) until `cond` holds.
    #[track_caller]
    fn wait(&mut self, what: &str, mut cond: impl FnMut(&mut Fake) -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !cond(self) {
            assert!(Instant::now() < until, "timed out waiting for {what}; log:\n{}", std::fs::read_to_string(&self.log).unwrap_or_default());
            self.t.frame();
            for &ed in &self.editors.clone() {
                pump(&mut self.t.app.lsp, &mut self.t.ui, ed);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The messages the server got.
    fn log(&self) -> Vec<Json> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().filter_map(|l| Json::parse(l).ok()).collect()
    }

    fn sent(&self, method: &str) -> Vec<Json> {
        self.log().into_iter().filter(|m| m.get("method").as_str() == Some(method)).collect()
    }

    /// Wait until the server got `n` messages of `method`; the last one.
    #[track_caller]
    fn wait_sent(&mut self, method: &str, n: usize) -> Json {
        self.wait(method, |f| f.sent(method).len() >= n);
        self.sent(method).pop().unwrap()
    }

    fn ready(&mut self) {
        self.wait("the server to be ready", |f| f.t.app.lsp.status().first().is_some_and(|s| s.state == State::Ready));
    }

    fn text(&mut self, ed: NodeId) -> String {
        code::text(&mut self.t.ui, ed).unwrap()
    }

    /// Type at byte offset `at` of editor `ed` (as the user would: the
    /// change events go to the client).
    fn type_at(&mut self, ed: NodeId, at: usize, text: &str) {
        code::with_doc(&mut self.t.ui, ed, |d| {
            d.select(at, at);
            d.type_text(text);
        });
        pump(&mut self.t.app.lsp, &mut self.t.ui, ed);
    }
}

#[test]
fn documents_open_change_save_and_close_with_utf16_columns() {
    let mut f = fake("sync", "initialize => result {\"capabilities\":{\"textDocumentSync\":{\"openClose\":true,\"change\":2,\"save\":{\"includeText\":false}}}}");
    let ed = f.open(0, "main.rs", "let s = \"😀漢\";\nfn x() {}\n");
    f.ready();
    let init = f.sent("initialize").pop().unwrap();
    let caps = init.get("params").get("capabilities");
    assert_eq!(caps.get("general").get("positionEncodings").items()[0].as_str(), Some("utf-8"));
    assert_eq!(init.get("params").get("rootUri").as_str(), Some(f.dir_uri().as_str()));
    let open = f.wait_sent("textDocument/didOpen", 1);
    assert_eq!(open.get("params").get("textDocument").get("languageId").as_str(), Some("rust"));
    assert!(open.get("params").get("textDocument").get("text").as_str().unwrap().contains("😀漢"));
    // two edits before an update go out as one didChange with two changes;
    // the columns count UTF-16 units (the emoji is 2, the CJK 1)
    let after_cjk = "let s = \"😀漢".len();
    f.type_at(ed, after_cjk, "A");
    f.type_at(ed, 0, "B");
    let change = f.wait_sent("textDocument/didChange", 1);
    let changes = change.get("params").get("contentChanges").items().to_vec();
    assert_eq!(changes.len(), 2, "{change}");
    assert_eq!(changes[0].get("range").get("start").get("character").as_i64(), Some(12), "9 + 2 + 1 units");
    assert_eq!(changes[0].get("text").as_str(), Some("A"));
    assert_eq!(changes[1].get("range").get("end").get("character").as_i64(), Some(0));
    assert_eq!(change.get("params").get("textDocument").get("version").as_i64(), Some(2));
    // save, then close
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Save);
    let save = f.wait_sent("textDocument/didSave", 1);
    assert!(save.get("params").get("text").is_null(), "includeText is off");
    f.t.app.lsp.close(ed);
    f.wait_sent("textDocument/didClose", 1);
}

impl Fake {
    fn dir_uri(&self) -> String {
        rf_util::uri::path_to_file_uri(&self.dir)
    }
}

#[test]
fn utf8_columns_when_the_server_offers_them() {
    let mut f = fake("utf8", "initialize => result {\"capabilities\":{\"positionEncoding\":\"utf-8\",\"textDocumentSync\":2}}");
    let ed = f.open(0, "a.rs", "// 😀漢\n");
    f.ready();
    f.type_at(ed, "// 😀漢".len(), "x");
    let change = f.wait_sent("textDocument/didChange", 1);
    let c = &change.get("params").get("contentChanges").items()[0];
    assert_eq!(c.get("range").get("start").get("character").as_i64(), Some(10), "byte columns: 3 + 4 + 3");
}

const COMPLETION: &str = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"completionProvider":{"resolveProvider":true}}}
textDocument/completion => result {"isIncomplete":false,"items":[{"label":"abc","sortText":"1","kind":3,"detail":"fn abc()","textEdit":{"range":{"start":{"line":0,"character":12},"end":{"line":0,"character":14}},"newText":"abc"}},{"label":"abx","sortText":"2","kind":6,"textEdit":{"insert":{"start":{"line":0,"character":12},"end":{"line":0,"character":14}},"replace":{"start":{"line":0,"character":12},"end":{"line":0,"character":17}},"newText":"abx"}},{"label":"abs","sortText":"3","insertTextFormat":2,"insertText":"abs(${1:x})$0","data":7}]}
completionItem/resolve => result {"label":"abc"}
completionItem/resolve => result {"label":"abx"}
completionItem/resolve => result {"label":"abs","additionalTextEdits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"newText":"use m::abs;\n"}]}
"#;

#[test]
fn completion_insert_and_replace_ranges_cache_and_resolve() {
    let mut f = fake("completion", COMPLETION);
    let text = "fn main() { ab_cd }";
    let ed = f.open(0, "main.rs", text);
    f.ready();
    f.t.focus(&css("#ed1"));
    // the caret after "ab" in "ab_cd"
    code::set_selections(&mut f.t.ui, ed, &[(14, 14)]);
    let asked = Instant::now();
    f.t.press("Ctrl+Space");
    f.wait("the list", |f| code::completion_open(&mut f.t.ui, ed));
    let latency = asked.elapsed();
    let req = f.sent("textDocument/completion").pop().unwrap();
    assert_eq!(req.get("params").get("position").get("character").as_i64(), Some(14));
    // the first item: an insert range (the word start to the caret)
    f.t.key(Key::Enter);
    assert_eq!(f.text(ed), "fn main() { abc_cd }");
    code::undo(&mut f.t.ui, ed);
    assert_eq!(f.text(ed), text);
    // asked again at the same word: the list shown last is up at once
    code::set_selections(&mut f.t.ui, ed, &[(14, 14)]);
    f.t.press("Ctrl+Space");
    assert!(code::completion_open(&mut f.t.ui, ed), "the cached list shows before the server answers");
    f.wait_sent("textDocument/completion", 2);
    // the second item with "replace" ranges takes the rest of the word
    f.t.app.lsp.replace_word = true;
    f.t.key(Key::Escape);
    f.t.press("Ctrl+Space");
    f.wait_sent("textDocument/completion", 3);
    f.wait("the answer", |f| f.t.app.lsp.status()[0].state == State::Ready && code::completion_open(&mut f.t.ui, ed));
    // wait for the server's answer (with replace ranges) to replace the cached list
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        f.t.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    f.t.key(Key::Down);
    f.t.key(Key::Enter);
    assert_eq!(f.text(ed), "fn main() { abx }");
    // a snippet item: its text without the placeholders, then the
    // imports the server fills in on resolve
    code::undo(&mut f.t.ui, ed);
    code::set_selections(&mut f.t.ui, ed, &[(14, 14)]);
    f.t.press("Ctrl+Space");
    f.t.key(Key::Down);
    f.t.key(Key::Down);
    f.t.key(Key::Enter);
    // (the two items before were resolved too, with nothing to add)
    let resolve = f.wait_sent("completionItem/resolve", 3);
    assert_eq!(resolve.get("params").get("data").as_i64(), Some(7));
    f.wait("the import", |f| f.text(ed).starts_with("use m::abs;"));
    assert_eq!(f.text(ed), "use m::abs;\nfn main() { abs(x)_cd }");
    eprintln!("completion latency with the fake server: {:.2} ms", latency.as_secs_f64() * 1000.0);
}

#[test]
fn diagnostics_map_to_the_editor_with_utf16_columns() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2}}
textDocument/didOpen => notify textDocument/publishDiagnostics {"uri":"$uri","version":1,"diagnostics":[{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":6}},"severity":2,"code":"E1","source":"fake","message":"after the emoji"},{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":1}},"message":"an error"}]} ;; notify textDocument/publishDiagnostics {"uri":"$dir/other.rs","diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"message":"elsewhere"}]}
"#;
    let mut f = fake("diagnostics", script);
    let ed = f.open(0, "main.rs", "😀 漢字x\nb\n");
    f.ready();
    f.wait("diagnostics", |f| code::with_doc(&mut f.t.ui, ed, |d| d.diagnostics.len()).unwrap() == 2);
    let d = code::with_doc(&mut f.t.ui, ed, |d| d.diagnostics.clone()).unwrap();
    assert_eq!((d[0].start.col, d[0].end.col), (5, 12), "units 3..6 are bytes 5..12 (😀 is 4 bytes and 2 units, 漢 and 字 3 bytes)");
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!((d[0].message.as_str(), d[0].source.as_str()), ("after the emoji [E1]", "fake"));
    assert_eq!(d[1].severity, Severity::Error);
    f.wait("problems elsewhere", |f| f.t.app.lsp.problems_elsewhere() == 1);
}

#[test]
fn semantic_tokens_full_then_delta_and_inlay_hints() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"inlayHintProvider":true,"semanticTokensProvider":{"legend":{"tokenTypes":["function","variable"],"tokenModifiers":[]},"full":{"delta":true}}}}
textDocument/inlayHint => result [{"position":{"line":1,"character":5},"label":[{"value":": "},{"value":"i32"}],"paddingLeft":true}]
textDocument/semanticTokens/full => result {"resultId":"1","data":[0,3,4,0,0,1,4,1,1,0]}
textDocument/semanticTokens/full/delta => result {"resultId":"2","edits":[{"start":8,"deleteCount":1,"data":[0]}]}
"#;
    let mut f = fake("semantic", script);
    let ed = f.open(0, "main.rs", "fn main() {\n    x;\n}\n");
    f.ready();
    let tokens = |f: &mut Fake| code::with_doc(&mut f.t.ui, ed, |d| d.semantic.clone()).unwrap();
    f.wait("tokens", |f| tokens(f).len() == 2);
    let t = tokens(&mut f);
    assert_eq!((t[0].start.col, t[0].end.col, t[0].kind), (3, 7, rf_syntax::Kind::Function));
    assert_eq!((t[1].start.line, t[1].start.col, t[1].kind), (1, 4, rf_syntax::Kind::Variable));
    // a change: the client asks for a delta from result 1
    f.type_at(ed, 0, " ");
    let delta = f.wait_sent("textDocument/semanticTokens/full/delta", 1);
    assert_eq!(delta.get("params").get("previousResultId").as_str(), Some("1"));
    f.wait("the delta", |f| tokens(f).get(1).is_some_and(|t| t.kind == rf_syntax::Kind::Function));
    // inlay hints are kept for the editor (it does not draw them yet)
    f.wait("hints", |f| code::with_doc(&mut f.t.ui, ed, |d| !d.hints.is_empty()).unwrap());
    let hints = code::with_doc(&mut f.t.ui, ed, |d| d.hints.clone()).unwrap();
    assert_eq!((hints[0].at, hints[0].label.as_str()), (rf_widgets::code::Pos::new(1, 5), " : i32"));
}

#[test]
fn formatting_is_one_undo_step() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"documentFormattingProvider":true}}
textDocument/formatting => result [{"range":{"start":{"line":0,"character":2},"end":{"line":0,"character":3}},"newText":" "},{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":0}},"newText":"    "}]
"#;
    let mut f = fake("format", script);
    let ed = f.open(0, "main.rs", "fn\tmain() {\nx\n}\n");
    f.ready();
    assert!(f.t.app.lsp.format(&mut f.t.ui, ed));
    let req = f.wait_sent("textDocument/formatting", 1);
    assert_eq!(req.get("params").get("options").get("tabSize").as_i64(), Some(4));
    f.wait("the edits", |f| f.text(ed) == "fn main() {\n    x\n}\n");
    assert!(code::undo(&mut f.t.ui, ed));
    assert_eq!(f.text(ed), "fn\tmain() {\nx\n}\n", "one undo takes back both edits");
}

#[test]
fn rename_across_two_documents() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"renameProvider":{"prepareProvider":true}}}
textDocument/prepareRename => result {"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":7}},"placeholder":"area"}
textDocument/rename => result {"changes":{"$dir/a.rs":[{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":7}},"newText":"size"}]},"documentChanges":[{"textDocument":{"uri":"$dir/b.rs","version":1},"edits":[{"range":{"start":{"line":0,"character":8},"end":{"line":0,"character":12}},"newText":"size"},{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":4}},"newText":"size"}]}]}
"#;
    let mut f = fake("rename", script);
    let a = f.open(0, "a.rs", "fn area() {}\n");
    let b = f.open(1, "b.rs", "let x = area();\narea();\n");
    f.ready();
    assert!(f.t.app.lsp.prepare_rename(&mut f.t.ui, a, 4));
    f.wait("the name", |f| f.t.app.events.iter().any(|e| matches!(e, LspEvent::RenameReady { placeholder, .. } if placeholder == "area")));
    assert!(f.t.app.lsp.rename(&mut f.t.ui, a, 4, "size"));
    let req = f.wait_sent("textDocument/rename", 1);
    assert_eq!(req.get("params").get("newName").as_str(), Some("size"));
    f.wait("both files", |f| f.text(b) == "let x = size();\nsize();\n");
    assert_eq!(f.text(a), "fn size() {}\n");
    assert!(f.t.app.events.iter().any(|e| matches!(e, LspEvent::Edited { files: 2, not_open } if not_open.is_empty())));
    // the edits of b go to the server as a change of b
    f.wait("b's change", |f| f.sent("textDocument/didChange").iter().any(|c| c.get("params").get("textDocument").get("uri").as_str() == Some(f.uri("b.rs").as_str())));
}

#[test]
fn stale_requests_are_cancelled() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"hoverProvider":true,"completionProvider":{}}}
textDocument/hover => delay 400 ;; result {"contents":"first"}
textDocument/hover => result {"contents":{"kind":"markdown","value":"```rust\nfn second()\n```"}}
textDocument/completion => delay 400 ;; result [{"label":"slow"}]
textDocument/completion => result [{"label":"fast"}]
"#;
    let mut f = fake("cancel", script);
    let ed = f.open(0, "main.rs", "fn first() {}\nfn second() {}\n");
    f.ready();
    // a hover, then typing: its answer is about an old text
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Hover { offset: 4 });
    let hover = f.wait_sent("textDocument/hover", 1);
    f.type_at(ed, 0, " ");
    f.t.frame();
    let cancel = f.wait_sent("$/cancelRequest", 1);
    assert_eq!(cancel.get("params").get("id"), hover.get("id"));
    // a second hover shows its answer, as plain text
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Hover { offset: 19 });
    f.wait_sent("textDocument/hover", 2);
    // a newer completion request cancels the older one
    code::set_selections(&mut f.t.ui, ed, &[(5, 5)]);
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Completion { offset: 5, trigger: None });
    let first = f.wait_sent("textDocument/completion", 1);
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Completion { offset: 5, trigger: None });
    f.wait("the cancel", |f| f.sent("$/cancelRequest").iter().any(|c| c.get("params").get("id") == first.get("id")));
    f.wait("the fast list", |f| code::completion_open(&mut f.t.ui, ed));
    // the slow answer comes back as cancelled and changes nothing
    std::thread::sleep(Duration::from_millis(450));
    f.t.frame();
    assert_eq!(code::popups(&mut f.t.ui, ed).completions, ["fast"]);
    // a new word elsewhere: the last list of names shows at once, before
    // the server answers
    code::set_completions(&mut f.t.ui, ed, None);
    code::set_selections(&mut f.t.ui, ed, &[(19, 19)]);
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Completion { offset: 19, trigger: None });
    assert_eq!(code::popups(&mut f.t.ui, ed).completions, ["fast"]);
}

#[test]
fn a_crashed_server_restarts_and_gets_its_files_again() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"hoverProvider":true}}
textDocument/didOpen => crash-once
textDocument/hover => result {"contents":"alive"}
"#;
    let mut f = fake("crash", script);
    let ed = f.open(0, "main.rs", "fn main() {}\n");
    f.wait("the restart", |f| f.sent("initialize").len() == 2);
    f.ready();
    f.wait("the file again", |f| f.sent("textDocument/didOpen").len() == 2);
    assert!(f.t.app.lsp.log("fake").iter().any(|l| l.contains("ended")), "{:?}", f.t.app.lsp.log("fake"));
    assert!(f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Hover { offset: 3 }));
    f.wait_sent("textDocument/hover", 1);
    // shutdown: shutdown then exit
    f.t.app.lsp.shutdown();
    f.wait("exit", |f| !f.sent("exit").is_empty());
    assert!(!f.sent("shutdown").is_empty());
}

#[test]
fn definitions_signatures_progress_messages_and_code_actions() {
    let script = r#"
initialize => result {"capabilities":{"textDocumentSync":2,"definitionProvider":true,"referencesProvider":true,"signatureHelpProvider":{},"codeActionProvider":{"resolveProvider":true}}}
textDocument/didOpen => notify $/progress {"token":"t","value":{"kind":"begin","title":"indexing","percentage":10}} ;; notify window/showMessage {"type":2,"message":"hello"}
textDocument/definition => result {"uri":"$uri","range":{"start":{"line":1,"character":4},"end":{"line":1,"character":6}}}
textDocument/definition => result [{"targetUri":"$dir/other.rs","targetRange":{"start":{"line":0,"character":0},"end":{"line":5,"character":0}},"targetSelectionRange":{"start":{"line":2,"character":3},"end":{"line":2,"character":5}}}]
textDocument/references => result [{"uri":"$uri","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}},{"uri":"$dir/other.rs","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}}]
textDocument/signatureHelp => result {"signatures":[{"label":"f(a: 😀, b: u8)","parameters":[{"label":[2,7]},{"label":"b: u8"}],"documentation":"Does f."}],"activeParameter":1}
textDocument/codeAction => result [{"title":"Add a semicolon","kind":"quickfix"},{"title":"Disabled","disabled":{"reason":"no"}}]
codeAction/resolve => result {"title":"Add a semicolon","edit":{"changes":{"$dir/main.rs":[{"range":{"start":{"line":0,"character":2},"end":{"line":0,"character":2}},"newText":";"}]}}}
"#;
    let mut f = fake("misc", script);
    let ed = f.open(0, "main.rs", "ab\n😀漢 xy\n");
    f.ready();
    f.wait("progress", |f| f.t.app.lsp.status_text(ed) == "fake: indexing 10%");
    f.wait("the message", |f| f.t.app.events.iter().any(|e| matches!(e, LspEvent::Message { level: Level::Warning, text } if text == "fake: hello")));
    // a definition in this file: the selection goes there (UTF-16 4..6 is
    // after "😀漢 ", bytes 8..10)
    assert!(f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Definition { offset: 0 }));
    let start = "ab\n".len();
    f.wait("the selection", |f| code::selections(&mut f.t.ui, ed)[0] == (start + 8, start + 10));
    // a definition in another file comes to the app
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Definition { offset: 0 });
    f.wait("show", |f| f.t.app.events.iter().any(|e| matches!(e, LspEvent::Show(l) if l.path.ends_with("other.rs") && l.start == (2, 3))));
    // references come as a list
    assert!(f.t.app.lsp.goto(&mut f.t.ui, ed, 0, rf_lsp::Goto::References));
    f.wait("references", |f| f.t.app.events.iter().any(|e| matches!(e, LspEvent::Locations { list, .. } if list.len() == 2)));
    // signature help: label offsets in UTF-16 become byte ranges
    f.t.app.lsp.handle(&mut f.t.ui, ed, &code::CodeEvent::Signature { offset: 1, trigger: Some('(') });
    f.wait("the signature", |f| code::popups(&mut f.t.ui, ed).signature.is_some());
    let sig = code::popups(&mut f.t.ui, ed).signature.unwrap();
    assert_eq!((sig.params[0], sig.params[1], sig.active, sig.doc.as_str()), ((2, 9), (11, 16), 1, "Does f."));
    // code actions: disabled ones are left out; applying resolves the edit
    assert!(f.t.app.lsp.code_actions(&mut f.t.ui, ed));
    f.wait("actions", |f| f.t.app.events.iter().any(|e| matches!(e, LspEvent::CodeActions { titles, .. } if titles == &["Add a semicolon"])));
    assert!(f.t.app.lsp.apply_code_action(&mut f.t.ui, 0));
    f.wait("the edit", |f| f.text(ed).starts_with("ab;"));
}


/// A real server on a real file: waits for an error diagnostic, then a
/// hover at `hover_at`, then types. Prints the times.
fn real_server(program: &str, root: &Path, file: &Path, text: &str, hover_at: usize) {
    let Some(_) = rf_util::paths::find_program(program) else {
        eprintln!("{program} is not installed; skipped");
        return;
    };
    let mut lsp = Lsp::new(Config::defaults());
    lsp.add_folder(root);
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let r = ui.load_markup(EDITORS).unwrap();
    ui.set_root(r).unwrap();
    let mut t = TestApp::new(ui, Host { lsp, events: Vec::new() }, (800.0, 600.0));
    let ed = t.ui.find("ed1").unwrap();
    code::set_text(&mut t.ui, ed, text);
    let started = Instant::now();
    assert!(t.app.lsp.open(&mut t.ui, ed, file));
    let until = Instant::now() + Duration::from_secs(300);
    let errors = |t: &mut TestApp<Host>| code::with_doc(&mut t.ui, ed, |d| d.diagnostics.iter().any(|d| d.severity == Severity::Error)).unwrap();
    while !errors(&mut t) {
        t.frame();
        pump(&mut t.app.lsp, &mut t.ui, ed);
        assert!(Instant::now() < until, "no diagnostics; status {:?}", t.app.lsp.status());
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!("{program}: first error after {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    let hovered = Instant::now();
    assert!(t.app.lsp.handle(&mut t.ui, ed, &code::CodeEvent::Hover { offset: hover_at }));
    while code::popups(&mut t.ui, ed).hover.is_none() {
        t.frame();
        assert!(Instant::now() < until, "no hover");
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("{program}: hover in {:.1} ms: {:?}", hovered.elapsed().as_secs_f64() * 1000.0, code::popups(&mut t.ui, ed).hover.unwrap());
    // what a change costs on the UI thread: the event and its didChange
    let typed = Instant::now();
    for _ in 0..100 {
        code::with_doc(&mut t.ui, ed, |d| {
            d.select(0, 0);
            d.type_text("x");
        });
        pump(&mut t.app.lsp, &mut t.ui, ed);
        t.app.lsp.update(&mut t.ui);
    }
    eprintln!("{program}: a typed character and its didChange: {:.1} us", typed.elapsed().as_secs_f64() * 1e6 / 100.0);
}

/// Opt-in: `cargo test -p rf-lsp --release -- --ignored rust_analyzer`.
/// Opens this repo's rf-syntax crate in rust-analyzer and waits for
/// diagnostics and a hover.
#[test]
#[ignore]
fn rust_analyzer_on_rf_syntax() {
    let root = std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../rf-syntax")).unwrap();
    let path = root.join("src/lib.rs");
    // a problem of our own at the end, so there is a diagnostic
    let text = std::fs::read_to_string(&path).unwrap() + "\nfn broken() -> u32 { \"no\" }\n";
    let at = text.find("pub mod").expect("a module") + 4;
    real_server("rust-analyzer", &root, &path, &text, at);
}

/// Opt-in: `cargo test -p rf-lsp --release -- --ignored clangd`.
#[test]
#[ignore]
fn clangd_on_a_c_file() {
    let dir = std::env::temp_dir().join(format!("rf-lsp-clangd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(dir).unwrap();
    let text = "// 😀 漢字\nint area(int w, int h) { return w * h; }\nint main(void) { return area(2, 3) + missing; }\n";
    let path = dir.join("main.c");
    std::fs::write(&path, text).unwrap();
    real_server("clangd", &dir, &path, text, text.find("area(2").unwrap() + 1);
}

#[test]
fn a_change_costs_the_same_in_a_big_file() {
    let mut f = fake("big", "initialize => result {\"capabilities\":{\"textDocumentSync\":2}}");
    let text: String = (0..100_000).map(|i| format!("let v{i} = \"😀 {i}\";\n")).collect();
    let ed = f.open(0, "big.rs", &text);
    f.ready();
    f.wait_sent("textDocument/didOpen", 1);
    let at = text.len() / 2;
    let started = Instant::now();
    for k in 0..200 {
        f.type_at(ed, at + k, "x");
        f.t.app.lsp.update(&mut f.t.ui);
    }
    let each = started.elapsed().as_secs_f64() / 200.0;
    f.wait("the last change", |f| f.sent("textDocument/didChange").len() >= 200);
    eprintln!("a typed character and its didChange in 100,000 lines: {:.1} us", each * 1e6);
    assert!(each < 0.002, "{each} s per change");
}
