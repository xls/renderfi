//! The parts of script hosts beyond load and call: editor help (complete,
//! hover, signature, script files by extension), compile stages with the
//! cache of artifacts, `<script defer>` and `<script async>` with the
//! actions that wait for them, and the build ahead of time.
//!
//! The host here is a test double for a language that compiles: each line
//! `NAME: add PROP N` is a function, `slow` makes the compile take a
//! while, and a line `SYNTAX ERROR` does not build.

use renderfi::{
    Action, DirAssets, Input, Modifiers, NodeId, PointerButton, ScriptArtifact, ScriptCall, ScriptCompiler, ScriptCompletions, ScriptDiagnostic, ScriptHost, ScriptHover, ScriptId, ScriptItem,
    ScriptItemKind, ScriptJob, ScriptQuery, ScriptSection, ScriptSignature, ScriptTarget, ScriptTiming, Ui, Value,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rf_util::time::Instant;

#[derive(Clone, Debug, PartialEq)]
struct Step {
    name: String,
    prop: String,
    by: i64,
}

/// What the compiler makes: the steps of a text.
struct Program(Vec<Step>);

fn parse(source: &str) -> Result<Vec<Step>, Vec<ScriptDiagnostic>> {
    let mut steps = Vec::new();
    for (i, line) in source.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            [] | ["slow"] => {}
            [name, "add", prop, by] if name.ends_with(':') && by.parse::<i64>().is_ok() => {
                steps.push(Step { name: name.trim_end_matches(':').into(), prop: prop.into(), by: by.parse().unwrap() });
            }
            _ => return Err(vec![ScriptDiagnostic::error(i as u32 + 1, 1, "write `name: add prop number`")]),
        }
    }
    Ok(steps)
}

#[derive(Default)]
struct Compiler {
    compiles: AtomicUsize,
    restores: AtomicUsize,
    /// The threads compile ran on.
    threads: Mutex<Vec<std::thread::ThreadId>>,
}

// region: compiler
impl ScriptCompiler for Compiler {
    fn version(&self) -> String {
        "steps 1".into()
    }

    fn compile(&self, job: &ScriptJob) -> Result<ScriptArtifact, Vec<ScriptDiagnostic>> {
        self.compiles.fetch_add(1, Ordering::SeqCst);
        self.threads.lock().unwrap().push(std::thread::current().id());
        if job.source.contains("slow") {
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(Box::new(Program(parse(&job.source)?)))
    }

    fn save(&self, artifact: &ScriptArtifact) -> Option<Vec<u8>> {
        let p = artifact.downcast_ref::<Program>()?;
        Some(p.0.iter().map(|s| format!("{}: add {} {}\n", s.name, s.prop, s.by)).collect::<String>().into_bytes())
    }

    fn restore(&self, _job: &ScriptJob, bytes: &[u8]) -> Option<ScriptArtifact> {
        self.restores.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(Program(parse(std::str::from_utf8(bytes).ok()?).ok()?)))
    }
}
// endregion

#[derive(Default)]
struct Host {
    compiler: Arc<Compiler>,
    /// The program each running section has.
    running: Mutex<HashMap<ScriptId, Vec<Step>>>,
    /// The order in which sections started.
    started: Mutex<Vec<u32>>,
}

impl ScriptHost for Host {
    fn load(&self, _: &mut Ui, _: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>> {
        panic!("a host with a compiler is started with start(), not load()")
    }
    fn unload(&self, _: &mut Ui, s: &Arc<ScriptSection>) {
        self.running.lock().unwrap().remove(&s.id);
    }
    fn reload(&self, _: &mut Ui, _: &Arc<ScriptSection>, _: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        panic!("a host with a compiler is started with start(), not reload()")
    }
    fn call(&self, ui: &mut Ui, s: &Arc<ScriptSection>, call: &ScriptCall) -> bool {
        let found = self.running.lock().unwrap().get(&s.id).and_then(|steps| steps.iter().find(|x| x.name == call.name).cloned());
        let Some(step) = found else { return false };
        let target = if call.instance.is_null() { ui.find("total").unwrap() } else { call.instance };
        if let Ok(Value::Int(n)) = ui.get(target, step.prop.as_str()) {
            ui.set(target, step.prop.as_str(), n + step.by).unwrap();
        }
        true
    }
    // region: start
    fn compiler(&self) -> Option<Arc<dyn ScriptCompiler>> {
        Some(self.compiler.clone())
    }
    fn start(&self, _: &mut Ui, s: &Arc<ScriptSection>, artifact: ScriptArtifact, _old: Option<&str>) -> Result<(), Vec<ScriptDiagnostic>> {
        let program = artifact.downcast::<Program>().expect("the artifact of this host");
        self.running.lock().unwrap().insert(s.id, program.0);
        self.started.lock().unwrap().push(s.index);
        Ok(())
    }
    // endregion

    // editor help: the functions of the text, `self.` gives the props
    fn extensions(&self) -> Vec<String> {
        vec!["steps".into()]
    }
    fn complete(&self, _: &mut Ui, q: &ScriptQuery) -> Option<ScriptCompletions> {
        let before = &q.text[..q.offset];
        let start = before.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |i| i + 1);
        let word = &before[start..];
        // (the line being typed does not parse: each line on its own)
        let mut items: Vec<ScriptItem> = q.text.lines().filter_map(|l| parse(l).ok()).flatten().map(|s| ScriptItem { detail: format!("adds {} to {}", s.by, s.prop), ..ScriptItem::new(s.name, ScriptItemKind::Function) }).collect();
        items.push(ScriptItem { insert: "name: add prop 1".into(), caret_back: 0, doc: "# a step\nadds a number".into(), ..ScriptItem::new("step", ScriptItemKind::Snippet) });
        items.retain(|i| i.label.starts_with(word));
        // the file the question is about, so the test sees it
        if let Some(f) = q.file {
            items.push(ScriptItem::new(format!("file:{f}"), ScriptItemKind::Text));
        }
        Some(ScriptCompletions { start, items })
    }
    fn hover(&self, _: &mut Ui, q: &ScriptQuery) -> Option<ScriptHover> {
        let line_start = q.text[..q.offset].rfind('\n').map_or(0, |i| i + 1);
        let end = q.text[line_start..].find(':').map(|i| line_start + i)?;
        Some(ScriptHover { start: line_start, end, text: format!("the step **{}**", q.text[line_start..end].trim()) })
    }
    fn signature(&self, _: &mut Ui, q: &ScriptQuery) -> Option<ScriptSignature> {
        let open = q.text[..q.offset].rfind('(')?;
        let active = q.text[open..q.offset].matches(',').count();
        Some(ScriptSignature { label: "add(prop, number)".into(), params: vec![(4, 8), (10, 16)], active, doc: String::new() })
    }
}

fn setup() -> (Ui, Arc<Host>) {
    let mut ui = Ui::with_threads(1);
    let host = Arc::new(Host::default());
    ui.register_script_host(&["text/x-steps"], host.clone()).unwrap();
    (ui, host)
}

fn click(ui: &mut Ui, node: NodeId) -> Vec<Action> {
    let r = ui.layout(node).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    ui.run_script_actions(&mut actions);
    actions
}

fn int(ui: &Ui, node: NodeId, prop: &str) -> i64 {
    match ui.get(node, prop) {
        Ok(Value::Int(n)) => n,
        other => panic!("{prop} is {other:?}"),
    }
}

/// Frames until `done`, at most two seconds.
fn wait(ui: &mut Ui, mut done: impl FnMut(&mut Ui) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        ui.update(400.0, 300.0);
        if done(ui) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

const PAGE: &str = r#"
<box style="flex-direction: column">
  <script type="text/x-steps">
    bump: add count 1
  </script>
  <component name="total-box" scoped props="count:int=0">
    <text>{count}</text>
  </component>
  <total-box id="total"/>
  <box id="bump" on-click="bump" style="width: 50; height: 20"/>
</box>"#;

#[test]
fn a_host_with_a_compiler_builds_then_starts() {
    let (mut ui, host) = setup();
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 1);
    let (bump, total) = (ui.find("bump").unwrap(), ui.find("total").unwrap());
    assert!(click(&mut ui, bump).is_empty(), "the script took the action");
    assert_eq!(int(&ui, total, "count"), 1);

    // a reload compiles the new text and starts it again
    let id = ui.scripts()[0].id;
    ui.reload_script(id, "bump: add count 10").unwrap();
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 2);
    click(&mut ui, bump);
    assert_eq!(int(&ui, total, "count"), 11);

    // a text that does not compile: its problems, and the old code goes on
    let problems = ui.reload_script(id, "bump: add count 10\nSYNTAX ERROR").unwrap_err();
    assert_eq!(problems[0].line, 2);
    click(&mut ui, bump);
    assert_eq!(int(&ui, total, "count"), 21);

    // the same text again: from the cache in memory, no compile
    ui.reload_script(id, "bump: add count 1").unwrap();
    ui.reload_script(id, "bump: add count 10").unwrap();
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 4, "two new texts");
    ui.reload_script(id, "bump: add count 1").unwrap();
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 4, "a text built before comes from the cache");
    assert!(host.compiler.restores.load(Ordering::SeqCst) >= 1);
    assert_eq!(ui.script_cache_stats().compiled, 4);
}

#[test]
fn a_second_start_takes_the_artifact_from_the_cache_folder() {
    let dir = std::env::temp_dir().join(format!("rf-script-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let start = |dir: &std::path::Path| {
        let (mut ui, host) = setup();
        ui.set_script_cache_dir(Some(dir.to_path_buf()));
        let root = ui.load_markup(PAGE).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        let bump = ui.find("bump").unwrap();
        click(&mut ui, bump);
        let total = ui.find("total").unwrap();
        assert_eq!(int(&ui, total, "count"), 1, "the script runs");
        (host.compiler.compiles.load(Ordering::SeqCst), host.compiler.restores.load(Ordering::SeqCst))
    };
    assert_eq!(start(&dir), (1, 0), "the first start compiles");
    assert!(std::fs::read_dir(&dir).unwrap().any(|e| e.unwrap().path().extension().is_some_and(|x| x == "rfsc")), "the artifact is in the folder");
    assert_eq!(start(&dir), (0, 1), "the second start takes it from the folder");
    // a changed text compiles again
    let (mut ui, host) = setup();
    ui.set_script_cache_dir(Some(dir.clone()));
    ui.load_markup(&PAGE.replace("add count 1", "add count 2")).unwrap();
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 1, "a changed text is compiled");
    let _ = std::fs::remove_dir_all(&dir);
}

const DEFERRED: &str = r#"
<box style="flex-direction: column">
  <script type="text/x-steps" defer>
    slow
    bump: add count 1
  </script>
  <script type="text/x-steps" defer>
    big: add count 100
  </script>
  <script type="text/x-steps" async>
    tiny: add count 1000
  </script>
  <component name="total-box" scoped props="count:int=0">
    <text>{count}</text>
  </component>
  <total-box id="total"/>
  <box id="bump" on-click="bump" style="width: 50; height: 20"/>
  <box id="big" on-click="big" style="width: 50; height: 20"/>
  <box id="other" on-click="app-action" style="width: 50; height: 20"/>
</box>"#;

#[test]
fn defer_builds_in_the_background_and_actions_wait_for_it() {
    let (mut ui, host) = setup();
    let t0 = Instant::now();
    let root = ui.load_markup(DEFERRED).unwrap();
    assert!(t0.elapsed() < Duration::from_millis(120), "the markup is built without waiting for the slow compile ({:?})", t0.elapsed());
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let sections = ui.scripts();
    assert_eq!(sections.iter().map(|s| s.timing).collect::<Vec<_>>(), [ScriptTiming::Defer, ScriptTiming::Defer, ScriptTiming::Async]);
    assert!(ui.script_building(sections[0].id), "the slow defer section builds in the background");
    assert!(ui.next_frame_in().is_some(), "the loop looks again while a build runs");

    // the markup shows meanwhile; a click for the script waits
    let (bump, big, total) = (ui.find("bump").unwrap(), ui.find("big").unwrap(), ui.find("total").unwrap());
    assert!(click(&mut ui, bump).is_empty(), "the action waits for its script");
    assert!(click(&mut ui, big).is_empty(), "this one too");
    assert_eq!(int(&ui, total, "count"), 0);
    // an action of the document waits too: its scripts may have a function
    // of that name, which is known when they are built
    let other = ui.find("other").unwrap();
    assert!(click(&mut ui, other).is_empty());

    // the async one starts as soon as it is built, before the slow defer
    assert!(wait(&mut ui, |ui| !ui.script_building(sections[2].id)), "the async section starts");
    assert!(ui.script_running(sections[2].id));
    assert!(wait(&mut ui, |ui| ui.script_running(sections[0].id) && ui.script_running(sections[1].id)), "the defer sections start");
    // the deferred ones keep the order of the document
    let order = host.started.lock().unwrap().clone();
    assert_eq!(order, [2, 0, 1], "async first, then defer in document order");
    // the waiting actions run now, in order
    let mut left = Vec::new();
    ui.run_script_actions(&mut left);
    assert_eq!(left.iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), ["app-action"], "the action no script has goes to the app, in its place");
    assert_eq!(int(&ui, total, "count"), 101, "both waiting clicks ran");
    // compile ran on worker threads
    let me = std::thread::current().id();
    assert!(host.compiler.threads.lock().unwrap().iter().all(|t| *t != me), "background builds are not on the owner thread");
}

#[test]
fn defer_of_a_host_without_a_compiler_starts_after_the_markup() {
    struct Plain(Mutex<Vec<String>>);
    impl ScriptHost for Plain {
        fn load(&self, ui: &mut Ui, s: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>> {
            self.0.lock().unwrap().push(format!("load {:?} tree={}", s.timing, ui.find("late").is_some()));
            Ok(())
        }
        fn unload(&self, _: &mut Ui, _: &Arc<ScriptSection>) {}
        fn reload(&self, ui: &mut Ui, s: &Arc<ScriptSection>, _: &str) -> Result<(), Vec<ScriptDiagnostic>> {
            self.load(ui, s)
        }
        fn call(&self, _: &mut Ui, _: &Arc<ScriptSection>, _: &ScriptCall) -> bool {
            false
        }
    }
    let mut ui = Ui::with_threads(1);
    let host = Arc::new(Plain(Mutex::new(Vec::new())));
    ui.register_script_host(&["text/plain-script"], host.clone()).unwrap();
    let root = ui.load_markup(r#"<box><script type="text/plain-script" defer>x</script><script type="text/plain-script">y</script><box id="late"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    // the plain one before the tree, the deferred one after it
    assert_eq!(*host.0.lock().unwrap(), ["load Now tree=false", "load Defer tree=true"]);
}

#[test]
fn a_failed_background_build_gives_its_problems_and_lets_the_actions_go() {
    let (mut ui, _host) = setup();
    let root = ui.load_markup(r#"<box><script type="text/x-steps" async>slow
SYNTAX ERROR</script><box id="b" on-click="nope" style="width: 50; height: 20"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let id = ui.scripts()[0].id;
    let b = ui.find("b").unwrap();
    assert!(click(&mut ui, b).is_empty(), "the action waits");
    assert!(wait(&mut ui, |ui| !ui.script_building(id)));
    assert!(!ui.script_running(id));
    assert_eq!(ui.script_diagnostics(id)[0].line, 2, "the compile error is the section's diagnostic");
    let mut actions = Vec::new();
    ui.run_script_actions(&mut actions);
    assert_eq!(actions.iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), ["nope"], "no script took it: the app gets it");
}

#[test]
fn editor_help_comes_from_the_host_of_the_code() {
    let (mut ui, _host) = setup();
    ui.load_markup(PAGE).unwrap();
    let id = ui.scripts()[0].id;
    let text = "bump: add count 1\nbig: add count 100\nb";
    let list = ui.script_complete(&ScriptTarget::Section(id), text, text.len(), None).unwrap();
    assert_eq!(list.start, text.len() - 1, "the word being typed is replaced");
    let labels: Vec<&str> = list.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(&labels[..2], ["bump", "big"]);
    assert!(labels.iter().any(|l| l.starts_with("file:")) || ui.scripts()[0].file.is_none());

    let hover = ui.script_hover(&ScriptTarget::Section(id), text, 2).unwrap();
    assert_eq!((hover.start, hover.end), (0, 4));
    assert!(hover.text.contains("**bump**"));

    let call = "x(count, ";
    let sig = ui.script_signature(&ScriptTarget::Section(id), call, call.len(), Some(',')).unwrap();
    assert_eq!(sig.active, 1);

    // a script file: its extension picks the host
    assert_eq!(ui.script_type_of_file("ui/main.STEPS"), Some("text/x-steps"));
    assert_eq!(ui.script_type_of_file("ui/main.rs"), None);
    let file = ScriptTarget::File("ui/main.steps".into());
    let list = ui.script_complete(&file, "s", 1, None).unwrap();
    assert!(list.items.iter().any(|i| i.label == "step" && i.kind == ScriptItemKind::Snippet));
    assert!(list.items.iter().any(|i| i.label == "file:ui/main.steps"), "the host is told the file");
    assert!(ui.script_complete(&ScriptTarget::File("a.unknown".into()), "s", 1, None).is_none());
    // an offset inside a character is moved to its start
    assert!(ui.script_complete(&ScriptTarget::Section(id), "é", 1, None).is_some());
}

#[test]
fn sections_are_compiled_ahead_of_time_and_the_bundle_starts_them() {
    let dir = std::env::temp_dir().join(format!("rf-script-aot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("ui")).unwrap();
    std::fs::write(dir.join("ui/page.rfml"), PAGE).unwrap();
    std::fs::write(dir.join("ui/extra.rfml"), r#"<box><script type="text/x-steps" src="ui/extra.steps"/></box>"#).unwrap();
    std::fs::write(dir.join("ui/extra.steps"), "more: add count 5\n").unwrap();
    // the build tool: every section of the markup files
    let (mut ui, host) = setup();
    ui.set_assets(DirAssets::new(&dir));
    let (files, problems) = ui.compile_scripts_ahead();
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(files.len(), 2, "one artifact per section");
    assert!(files.iter().all(|(p, _)| p.starts_with(&format!("{}/", renderfi::SCRIPT_CACHE_FOLDER)) && p.ends_with(".rfsc")));
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 2);
    for (p, bytes) in &files {
        let to = dir.join(p);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, bytes).unwrap();
    }
    // the app: the sections start from the artifacts, nothing compiles
    let (mut ui, host) = setup();
    ui.set_assets(DirAssets::new(&dir));
    let root = ui.load_markup_file("ui/page.rfml").unwrap();
    ui.load_markup_file("ui/extra.rfml").unwrap();
    assert_eq!(host.compiler.compiles.load(Ordering::SeqCst), 0, "no compile at run time");
    assert_eq!(host.compiler.restores.load(Ordering::SeqCst), 2);
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let (bump, total) = (ui.find("bump").unwrap(), ui.find("total").unwrap());
    click(&mut ui, bump);
    assert_eq!(int(&ui, total, "count"), 1);

    // a problem names the file and the line of the markup
    std::fs::write(dir.join("ui/bad.rfml"), "<box>\n<script type=\"text/x-steps\">\nok: add count 1\nSYNTAX ERROR\n</script></box>").unwrap();
    let (mut ui, _) = setup();
    ui.set_assets(DirAssets::new(&dir));
    let (_, problems) = ui.compile_scripts_ahead();
    assert!(problems.iter().any(|p| p.starts_with("ui/bad.rfml:4:")), "{problems:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
