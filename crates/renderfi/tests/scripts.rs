//! Script sections (`<script type="...">`) and script hosts: the engine
//! keeps each section and gives it to the host of its MIME type. The host
//! here is a test double: its "language" has a function per line
//! (`fn inc`), the line `SYNTAX ERROR` does not build, and it writes down
//! what it is asked to do.

use renderfi::{Action, DirAssets, DocumentPolicy, DocumentSource, Input, Modifiers, NodeId, PayloadKind, PointerButton, ScriptCall, ScriptDiagnostic, ScriptHost, ScriptId, ScriptSection, Ui, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Recorder {
    log: Mutex<Vec<String>>,
}

impl Recorder {
    fn note(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    /// What happened since the last call.
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    fn build(source: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        match source.lines().position(|l| l.trim() == "SYNTAX ERROR") {
            Some(i) => Err(vec![ScriptDiagnostic::error(i as u32 + 1, 3, "this does not build")]),
            None => Ok(()),
        }
    }
}

impl ScriptHost for Recorder {
    fn load(&self, ui: &mut Ui, s: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>> {
        // the section is known to the UI already, and the tree is not built yet
        assert!(ui.script(s.id).is_some() && !ui.script_running(s.id));
        self.note(format!("load {} root={}", s.mime, if s.root.is_null() { "none" } else { "set" }));
        Recorder::build(&s.source)
    }

    fn unload(&self, _ui: &mut Ui, s: &Arc<ScriptSection>) {
        self.note(format!("unload {}", s.mime));
    }

    fn reload(&self, _ui: &mut Ui, s: &Arc<ScriptSection>, old: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        self.note(format!("reload {} old={}", s.mime, old.trim().lines().next().unwrap_or("").trim()));
        Recorder::build(&s.source)
    }

    fn call(&self, ui: &mut Ui, s: &Arc<ScriptSection>, call: &ScriptCall) -> bool {
        if !s.source.lines().any(|l| l.trim() == format!("fn {}", call.name)) {
            return false;
        }
        let who = if call.instance.is_null() { "document".to_string() } else { format!("instance {}", ui.get(call.instance, "id").ok().as_ref().and_then(Value::as_str).unwrap_or_default()) };
        self.note(format!("call {} of {who}", call.name));
        if call.name == "inc" && !call.instance.is_null() {
            // the state of one instance is in its props
            ui.set(call.instance, "count", count(ui, call.instance) + 1).unwrap();
        }
        true
    }
}

/// The `count` prop of a counter instance.
fn count(ui: &Ui, instance: NodeId) -> i64 {
    match ui.get(instance, "count") {
        Ok(Value::Int(n)) => n,
        other => panic!("count is {other:?}"),
    }
}

fn ui_with_host(types: &[&str]) -> (Ui, Arc<Recorder>) {
    let mut ui = Ui::with_threads(1);
    let host = Arc::new(Recorder::default());
    ui.register_script_host(types, host.clone()).unwrap();
    (ui, host)
}

/// Click the middle of a node and give the actions to the scripts. Returns
/// the names of the actions that are left for the app.
fn click(ui: &mut Ui, node: NodeId) -> Vec<String> {
    let r = ui.layout(node).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions: Vec<Action> = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    ui.run_script_actions(&mut actions);
    actions.iter().map(|a| a.name.to_string()).collect()
}

fn show(ui: &mut Ui, root: NodeId) {
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
}

fn first_error(r: Result<NodeId, Vec<renderfi::Diagnostic>>) -> String {
    r.expect_err("the load must fail")[0].to_string()
}

const COUNTER: &str = r#"
<component name="counter" scoped props="count:int=0">
  <script type="text/test">
    fn inc
  </script>
  <text class="value">{count}</text>
  <box class="add" on-click="inc" style="width: 60; height: 20"/>
  <box class="other" on-click="app-action" style="width: 60; height: 20"/>
</component>"#;

#[test]
fn a_section_goes_to_the_host_of_its_type() {
    let mut ui = Ui::with_threads(1);
    let (a, b) = (Arc::new(Recorder::default()), Arc::new(Recorder::default()));
    ui.register_script_host(&["text/a", "text/a2"], a.clone()).unwrap();
    ui.register_script_host(&["text/b"], b.clone()).unwrap();
    assert!(ui.register_script_host(&["text/b"], a.clone()).unwrap_err().contains("'text/b' has a script host already"));
    ui.load_markup("<box><script type=\"text/b\">fn one</script><script type=\"TEXT/A2\">fn two</script><script type=\"text/a\">fn three</script></box>").unwrap();
    assert_eq!(a.take(), ["load text/a2 root=none", "load text/a root=none"]);
    assert_eq!(b.take(), ["load text/b root=none"]);
    let sections = ui.scripts();
    assert_eq!(sections.iter().map(|s| (s.mime.as_str(), s.index)).collect::<Vec<_>>(), [("text/b", 0), ("text/a2", 1), ("text/a", 2)]);
    assert!(sections.iter().all(|s| ui.script_running(s.id) && s.component.is_none() && !s.root.is_null()));
    // taking a host out unloads its sections
    assert!(ui.unregister_script_host("text/a"));
    assert_eq!(a.take(), ["unload text/a"]);
    assert_eq!(ui.scripts().len(), 2);
    assert!(!ui.unregister_script_host("text/a"));
}

#[test]
fn a_type_without_a_host_is_a_clear_error() {
    let mut ui = Ui::with_threads(1);
    let e = first_error(ui.load_markup("<box>\n  <script type=\"text/lua\">x = 1</script>\n</box>"));
    assert!(e.starts_with("2:3: <script type=\"text/lua\">: no script host is registered for 'text/lua'"), "{e}");
    assert!(e.contains("Ui::register_script_host") && e.contains("rfRegisterScriptHost") && e.contains("no script host is registered"), "{e}");
    // nothing was built, nothing is kept
    assert!(ui.scripts().is_empty() && !ui.has_scripts());

    let (mut ui, host) = ui_with_host(&["text/test"]);
    let e = first_error(ui.load_markup("<box><script type=\"text/lua\">x = 1</script></box>"));
    assert!(e.contains("hosts are registered for: text/test"), "{e}");
    let e = first_error(ui.load_markup("<box><script>x = 1</script></box>"));
    assert!(e.contains("<script> needs type=") && e.contains("text/angelscript"), "{e}");
    // in a components file too
    let e = ui.load_components("<component name=\"c\" scoped><script type=\"text/lua\"/><text>x</text></component>").unwrap_err()[0].to_string();
    assert!(e.contains("no script host is registered for 'text/lua'"), "{e}");
    assert!(ui.component_type("c").is_none(), "the component is not defined");
    assert!(host.take().is_empty());
}

#[test]
fn the_html_preset_leaves_javascript_out_and_says_what_to_do() {
    // (the page loads without the script, as in a browser with scripts off)
    for script in ["<script>let a = 1</script>", "<script type=\"text/javascript\" src=\"app.js\"></script>", "<script type=\"module\">import x from 'y'</script>"] {
        // (a new UI for each: a warning is given once)
        let mut ui = Ui::with_threads(1);
        ui.load_markup(&format!("<link rel=\"preset\" href=\"html\"><div>{script}<p>Hi</p></div>")).unwrap();
        let w = ui.take_warnings();
        let e = w.first().cloned().unwrap_or_default();
        assert!(w.len() == 1 && e.contains("holds JavaScript") && e.contains("renderfi runs no JavaScript itself"), "{w:?}");
        assert!(e.contains("on-* attributes") && e.contains("register a JavaScript host") && e.ends_with("the script is left out"), "{e}");
        assert!(ui.scripts().is_empty());
    }
    let mut ui = Ui::with_threads(1);
    // a document that is not an HTML page keeps the error
    let e = first_error(ui.load_markup("<box><script type=\"text/javascript\">let a = 1</script></box>"));
    assert!(e.contains("holds JavaScript"), "{e}");
    // with a host for JavaScript the same page loads and the host gets the text
    let (mut ui, host) = ui_with_host(&["text/javascript"]);
    ui.load_markup("<link rel=\"preset\" href=\"html\"><div><script>let a = 1</script><p>Hi</p></div>").unwrap();
    assert_eq!(host.take(), ["load text/javascript root=none"]);
    assert_eq!(ui.scripts()[0].source, "let a = 1");
}

#[test]
fn a_document_script_loads_before_the_tree_and_hears_when_it_is_ready() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    let root = ui.load_markup("<box id=\"page\">\n<script type=\"text/test\">\n  fn ready\n  fn save\n</script>\n<box id=\"save\" on-click=\"save\" style=\"width: 60; height: 20\"/><box id=\"quit\" on-click=\"quit\" style=\"width: 60; height: 20\"/></box>").unwrap();
    assert_eq!(host.take(), ["load text/test root=none", "call ready of document"]);
    let s = ui.scripts()[0].clone();
    assert_eq!((s.root, s.pos.line, s.pos.col, s.file.as_deref(), s.external), (root, 2, 26, None, false));
    show(&mut ui, root);
    // an action with a script function of its name goes to the script, the others to the app
    let (save, quit) = (ui.find("save").unwrap(), ui.find("quit").unwrap());
    assert_eq!(click(&mut ui, save), Vec::<String>::new());
    assert_eq!(host.take(), ["call save of document"]);
    assert_eq!(click(&mut ui, quit), ["quit"]);
    assert!(host.take().is_empty());
    // the document goes: the section is unloaded at the next update
    ui.destroy(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(host.take(), ["unload text/test"]);
    assert!(!ui.has_scripts());
}

#[test]
fn markup_that_does_not_build_unloads_what_it_loaded() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    let e = first_error(ui.load_markup("<box><script type=\"text/test\">fn a</script><no-such-element/></box>"));
    assert!(e.contains("unknown element <no-such-element>"), "{e}");
    assert_eq!(host.take(), ["load text/test root=none", "unload text/test"]);
    assert!(ui.scripts().is_empty());
}

#[test]
fn a_component_script_gets_the_actions_of_its_instances() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    ui.load_components(COUNTER).unwrap();
    assert_eq!(host.take(), ["load text/test root=none"]);
    let s = ui.scripts()[0].clone();
    assert_eq!(s.component, ui.component_type("counter"));
    assert!(s.root.is_null());
    // one script for all instances
    let root = ui.load_markup("<box><counter id=\"a\"/><counter id=\"b\" count=\"5\"/></box>").unwrap();
    assert!(host.take().is_empty(), "instances load nothing");
    show(&mut ui, root);
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    let button = |ui: &Ui, host: NodeId, class: &str| ui.select_in(Some(host), &format!(".{class}"), 1).unwrap()[0];
    let add_b = button(&ui, b, "add");
    assert_eq!(click(&mut ui, add_b), Vec::<String>::new());
    assert_eq!(click(&mut ui, add_b), Vec::<String>::new());
    let add_a = button(&ui, a, "add");
    assert_eq!(click(&mut ui, add_a), Vec::<String>::new());
    assert_eq!(host.take(), ["call inc of instance b", "call inc of instance b", "call inc of instance a"]);
    assert_eq!((count(&ui, a), count(&ui, b)), (1, 7));
    ui.update(400.0, 300.0);
    assert_eq!(ui.shown_text(button(&ui, b, "value")), "7");
    // the script has no function 'app-action': the app gets the action
    let other = button(&ui, a, "other");
    assert_eq!(click(&mut ui, other), ["app-action"]);
    // retiring the component unloads its script
    ui.unload_component_scripts(s.component.unwrap());
    assert_eq!(host.take(), ["unload text/test"]);
    assert_eq!(click(&mut ui, add_a), ["inc"], "without a script the action is the app's");
}

#[test]
fn a_component_defined_again_keeps_reloads_or_drops_its_script() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    ui.load_components(COUNTER).unwrap();
    let id = ui.scripts()[0].id;
    host.take();
    // the same script, another template: the script keeps running
    ui.load_components(&COUNTER.replace("class=\"other\"", "class=\"another\"")).unwrap();
    assert!(host.take().is_empty());
    assert_eq!(ui.scripts()[0].id, id);
    // another script text: reloaded, the same section
    ui.load_components(&COUNTER.replace("fn inc", "fn inc\n    fn dec")).unwrap();
    assert_eq!(host.take(), ["reload text/test old=fn inc"]);
    assert_eq!((ui.scripts().len(), ui.scripts()[0].id), (1, id));
    // the script is gone from the markup: unloaded
    let start = COUNTER.find("<script").unwrap();
    let end = COUNTER.find("</script>").unwrap() + "</script>".len();
    ui.load_components(&format!("{}{}", &COUNTER[..start], &COUNTER[end..])).unwrap();
    assert_eq!(host.take(), ["unload text/test"]);
    assert!(ui.scripts().is_empty());
}

#[test]
fn reload_from_text_keeps_the_old_code_when_the_new_one_does_not_build() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    let root = ui.load_markup("<box>\n  <script type=\"text/test\">\n    fn save\n  </script>\n  <box id=\"b\" on-click=\"save\" style=\"width: 60; height: 20\"/>\n</box>").unwrap();
    show(&mut ui, root);
    let id = ui.scripts()[0].id;
    host.take();
    ui.take_warnings();
    // the same text: nothing happens
    let text = ui.scripts()[0].source.clone();
    ui.reload_script(id, &text).unwrap();
    assert!(host.take().is_empty());
    // a new text from an editor
    ui.reload_script(id, "\n    fn save\n    fn load\n").unwrap();
    assert_eq!(host.take(), ["reload text/test old=fn save"]);
    assert_eq!(ui.scripts()[0].source, "\n    fn save\n    fn load\n");
    assert!(ui.script_diagnostics(id).is_empty());
    // a text that does not build: the diagnostics, and the old code still runs
    let errors = ui.reload_script(id, "\n    fn save\n    SYNTAX ERROR\n").unwrap_err();
    assert_eq!(errors, [ScriptDiagnostic::error(3, 3, "this does not build")]);
    assert_eq!(ui.script_diagnostics(id), errors);
    assert!(ui.script_running(id));
    host.take();
    let b = ui.find("b").unwrap();
    assert_eq!(click(&mut ui, b), Vec::<String>::new());
    assert_eq!(host.take(), ["call save of document"]);
    // line 3 of the script is line 4 of the markup (the text starts on line 2)
    let s = ui.scripts()[0].clone();
    assert_eq!((s.locate(3, 3).line, s.locate(3, 3).col, s.locate(1, 2).col), (4, 3, s.pos.col + 1));
    let warnings = ui.take_warnings();
    assert!(warnings.iter().any(|w| w == "script 1:4:3: this does not build"), "{warnings:?}");
    // fixed: the diagnostics are gone
    ui.reload_script(id, "fn save").unwrap();
    assert!(ui.script_diagnostics(id).is_empty());
    assert!(ui.reload_script(ScriptId(999), "x").is_err());
}

#[test]
fn a_script_that_never_built_is_loaded_by_a_later_reload() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    // the markup loads all the same; the script does not run
    let root = ui.load_markup("<box><script type=\"text/test\">SYNTAX ERROR</script><box id=\"b\" on-click=\"go\" style=\"width: 60; height: 20\"/></box>").unwrap();
    let id = ui.scripts()[0].id;
    assert!(!ui.script_running(id));
    assert_eq!(ui.script_diagnostics(id).len(), 1);
    assert_eq!(host.take(), ["load text/test root=none"], "no 'ready' for a script that does not run");
    show(&mut ui, root);
    let b = ui.find("b").unwrap();
    assert_eq!(click(&mut ui, b), ["go"]);
    ui.reload_script(id, "fn go").unwrap();
    assert_eq!(host.take(), ["load text/test root=set"]);
    assert!(ui.script_running(id));
    assert_eq!(click(&mut ui, b), Vec::<String>::new());
}

#[test]
fn reloading_markup_keeps_unchanged_scripts_running() {
    let (mut ui, host) = ui_with_host(&["text/test", "text/other"]);
    let page = |first: &str, extra: &str| format!("<box id=\"page\"><script type=\"text/test\">{first}</script><script type=\"text/other\">fn b</script>{extra}<text>Hi</text></box>");
    let root = ui.load_markup(&page("fn ready", "")).unwrap();
    show(&mut ui, root);
    let ids: Vec<ScriptId> = ui.scripts().iter().map(|s| s.id).collect();
    host.take();
    // the first script changed, the second did not: one reload, and both
    // hear that the new tree is ready
    let new = ui.reload_markup(root, &page("fn ready\nfn more", "<text>New</text>")).unwrap();
    assert_eq!(host.take(), ["reload text/test old=fn ready", "call ready of document"]);
    assert_eq!(ui.scripts().iter().map(|s| (s.id, s.root)).collect::<Vec<_>>(), [(ids[0], new), (ids[1], new)]);
    ui.update(400.0, 300.0);
    assert!(host.take().is_empty(), "the old tree is gone, but its scripts went on in the new one");
    // new markup that does not build: everything stays as it was
    assert!(ui.reload_markup(new, "<box><script type=\"text/test\">fn x</script><nope/></box>").is_err());
    assert_eq!(ui.scripts().iter().map(|s| (s.id, s.root)).collect::<Vec<_>>(), [(ids[0], new), (ids[1], new)]);
    // (the script that was reloaded for the new markup has its old text again)
    assert_eq!(host.take(), ["reload text/test old=fn ready", "reload text/test old=fn x"]);
    assert_eq!(ui.scripts()[0].source, "fn ready\nfn more");
    // a script taken out of the markup is unloaded; a new one is loaded
    host.take();
    let third = ui.reload_markup(new, "<box><script type=\"text/test\">fn ready\nfn more</script><script type=\"text/test\">fn z</script></box>").unwrap();
    assert_eq!(host.take(), ["load text/test root=none", "unload text/other", "call ready of document"]);
    assert_eq!(ui.scripts().iter().map(|s| s.root).collect::<Vec<_>>(), [third, third]);
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("renderfi-scripts-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(d.join("ui")).unwrap();
    d
}

/// Write a file so that its modification time surely changes.
fn rewrite(path: &Path, text: &str) {
    let before = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    loop {
        std::fs::write(path, text).unwrap();
        if std::fs::metadata(path).and_then(|m| m.modified()).ok() != before {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn script_files_and_markup_files_reload_when_they_change() {
    let dir = temp_dir("files");
    std::fs::write(dir.join("ui/logic.t"), "fn ready\nfn save\n").unwrap();
    let page = "<box id=\"page\">\n  <script type=\"text/test\" src=\"ui/logic.t\"/>\n  <script type=\"text/test\">\n    fn inline\n  </script>\n  <text>Hi</text>\n</box>";
    std::fs::write(dir.join("ui/page.rfml"), page).unwrap();
    let (mut ui, host) = ui_with_host(&["text/test"]);
    ui.set_assets(DirAssets::new(&dir));
    let root = ui.load_markup_file("ui/page.rfml").unwrap();
    show(&mut ui, root);
    assert_eq!(host.take(), ["load text/test root=none", "load text/test root=none", "call ready of document"]);
    let s = ui.scripts();
    // src is a path from the asset root; its text is the file, from line 1
    assert_eq!((s[0].file.as_deref(), s[0].external, s[0].pos.line, s[0].source.as_str()), (Some("ui/logic.t"), true, 1, "fn ready\nfn save\n"));
    assert_eq!((s[1].file.as_deref(), s[1].external, s[1].pos.line), (Some("ui/page.rfml"), false, 3));
    assert_eq!(s[1].name(), "ui/page.rfml:3");
    let ids = [s[0].id, s[1].id];

    // the script file changes: only that section is reloaded, the tree stays
    rewrite(&dir.join("ui/logic.t"), "fn ready\nfn save\nfn open\n");
    ui.check_assets();
    assert_eq!(host.take(), ["reload text/test old=fn ready"]);
    assert_eq!(ui.context().root(), Some(root));

    // a broken script file: the old code keeps running, with a warning that names file and line
    ui.take_warnings();
    rewrite(&dir.join("ui/logic.t"), "fn ready\nSYNTAX ERROR\n");
    ui.check_assets();
    let warnings = ui.take_warnings();
    assert!(warnings.iter().any(|w| w == "ui/logic.t:2:3: this does not build"), "{warnings:?}");
    assert!(ui.script_running(ids[0]));
    rewrite(&dir.join("ui/logic.t"), "fn ready\nfn save\nfn open\n");
    ui.check_assets();
    host.take();

    // the markup file changes: the inline script changed, the file script did not
    rewrite(&dir.join("ui/page.rfml"), &page.replace("fn inline", "fn inline\n    fn two").replace("Hi", "Hello"));
    ui.check_assets();
    ui.update(400.0, 300.0);
    assert_eq!(host.take(), ["reload text/test old=fn inline", "call ready of document"]);
    let new_root = ui.context().root().unwrap();
    assert_ne!(new_root, root);
    assert_eq!(ui.scripts().iter().map(|s| (s.id, s.root)).collect::<Vec<_>>(), [(ids[0], new_root), (ids[1], new_root)]);
    // an error in the inline script names the line of the .rfml file
    ui.take_warnings();
    assert!(ui.reload_script(ids[1], "\n    fn inline\n    SYNTAX ERROR\n").is_err());
    assert!(ui.take_warnings().iter().any(|w| w == "ui/page.rfml:5:3: this does not build"));

    let e = first_error(ui.load_markup("<box><script type=\"text/test\" src=\"missing.t\"/></box>"));
    assert!(e.contains("<script src>: missing.t: not found in the assets"), "{e}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn scripts_outside_components_and_in_included_files() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    let e = ui.load_components("<script type=\"text/test\">fn a</script><component name=\"c\" scoped><text>x</text></component>").unwrap_err()[0].to_string();
    assert!(e.contains("a <script> in a components file must be inside a <component>"), "{e}");
    assert!(host.take().is_empty());
}

#[test]
fn a_sandboxed_document_runs_no_script_unless_its_policy_allows_the_type() {
    let (mut ui, host) = ui_with_host(&["text/test"]);
    let root = ui.load_markup("<box><box id=\"frame\" style=\"width: 200; height: 100\"/></box>").unwrap();
    show(&mut ui, root);
    let frame = ui.find("frame").unwrap();
    let doc = "<box><script type=\"text/test\">\nfn ready\nfn inc\n</script><box id=\"inc\" on-click=\"inc\" style=\"width: 50; height: 20\"/><box id=\"buy\" on-click=\"buy\" style=\"width: 50; height: 20\"/><box id=\"spy\" on-click=\"spy\" style=\"width: 50; height: 20\"/></box>";
    let source = || DocumentSource::Markup { text: doc, base: None };

    // the strict policy, and a policy that allows another type: refused, nothing runs
    for policy in [DocumentPolicy::untrusted(), DocumentPolicy::untrusted().allow_script("text/other")] {
        let e = ui.load_document(frame, source(), &policy).unwrap_err();
        assert!(e.contains("script sections do not run in a document that is not trusted") && e.contains("does not allow 'text/test'") && e.contains("DocumentPolicy::allow_script"), "{e}");
        assert!(host.take().is_empty(), "the host never sees the script");
        assert!(ui.scripts().is_empty());
        assert!(ui.context().node(frame).unwrap().children.is_empty(), "the container is left empty");
    }
    // a script file is never loaded for a document
    let e = ui.load_document(frame, DocumentSource::Markup { text: "<box><script type=\"text/test\" src=\"x.t\"/></box>", base: None }, &DocumentPolicy::untrusted().allow_script("text/test")).unwrap_err();
    assert!(e.contains("is written inside the <script> element"), "{e}");
    // an allowed type without a host is still an error
    let e = ui.load_document(frame, DocumentSource::Markup { text: "<box><script type=\"text/lua\">x</script></box>", base: None }, &DocumentPolicy::untrusted().allow_script("text/lua")).unwrap_err();
    assert!(e.contains("no script host is registered for 'text/lua'"), "{e}");

    // allowed: it loads, with the container as its root and its document
    let policy = DocumentPolicy::untrusted().allow_script("TEXT/TEST").allow_action("buy", PayloadKind::None).capability("storage");
    ui.load_document(frame, source(), &policy).unwrap();
    assert_eq!(host.take(), ["load text/test root=set", "call ready of document"]);
    let s = ui.scripts()[0].clone();
    assert_eq!((s.root, s.document), (frame, Some(frame)));
    assert_eq!(ui.document_policy(frame).unwrap().capabilities, ["storage"]);
    ui.update(400.0, 300.0);
    // the script takes its own action; an action it does not take must be in the policy's list
    let node = |ui: &Ui, id: &str| ui.find_in_document(frame, id).unwrap();
    let (inc, buy, spy) = (node(&ui, "inc"), node(&ui, "buy"), node(&ui, "spy"));
    assert_eq!(click(&mut ui, inc), Vec::<String>::new());
    assert_eq!(host.take(), ["call inc of document"]);
    assert_eq!(click(&mut ui, buy), ["buy"]);
    assert_eq!(click(&mut ui, spy), Vec::<String>::new());
    assert_eq!(ui.take_blocked_actions().iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["spy"]);
    assert!(host.take().is_empty());
    // unloading the document unloads its script
    ui.unload_document(frame);
    assert_eq!(host.take(), ["unload text/test"]);
    assert!(ui.scripts().is_empty());
}

#[test]
fn without_script_sections_nothing_is_kept() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup("<box><box id=\"b\" on-click=\"go\" style=\"width: 60; height: 20\"/></box>").unwrap();
    show(&mut ui, root);
    assert!(!ui.has_scripts());
    let b = ui.find("b").unwrap();
    assert_eq!(click(&mut ui, b), ["go"]);
}
