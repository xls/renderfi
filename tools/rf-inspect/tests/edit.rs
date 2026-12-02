//! `rf-inspect edit ...` against a headless app over a real socket: the
//! layout editor from the command line, as a script or an AI agent uses it.

use renderfi::{DirAssets, Mode, Ui};
use rf_inspect::{Agent, Server, ServerOptions};
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use renderfi::time::Instant;

const PAGE: &str = "<box id=\"page\" style=\"flex-direction: column; width: 300\">
  <box id=\"bar\" class=\"bar\" style=\"gap: 4\">
    <text id=\"one\">One</text>
    <text id=\"two\">Two</text>
  </box>
</box>
";

/// Run the tool with `args` while this thread is the app, and give back
/// what it printed. It must end with success.
fn run(server: &mut Server, agent: &mut Agent, ui: &mut Ui, dir: &Path, args: &[&str]) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rf-inspect")).env("RF_INSPECT_DIR", dir.join("inspect")).args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().expect("the tool starts");
    let started = Instant::now();
    while child.try_wait().expect("the tool runs").is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "rf-inspect {args:?} hangs");
        server.serve(agent, ui);
        ui.update(300.0, 200.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "rf-inspect {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn the_layout_is_edited_and_saved_from_the_command_line() {
    let dir = std::env::temp_dir().join(format!("rf-inspect-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("page.rfml"), PAGE).unwrap();
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Debug);
    ui.set_assets(DirAssets::new(&dir));
    let root = ui.load_markup_as(PAGE, "page.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let mut agent = Agent::new("cli-test");
    let mut server = Server::start(ServerOptions { app: "cli-test".into(), mode: "debug".into(), dir: Some(dir.join("inspect")), tcp: false, ..Default::default() }).unwrap();
    let mut tool = |args: &[&str]| run(&mut server, &mut agent, &mut ui, &dir, args);

    assert!(tool(&["edit", "on"]).contains("editing: true  mode: editor"));
    assert!(tool(&["edit", "move", "#two", "into", "#bar", "before", "#one"]).starts_with("ok: id="));
    assert!(tool(&["edit", "insert", "<text class=\"new\">New</text>", "into", "#page"]).starts_with("ok: id="));
    assert_eq!(tool(&["edit", "attr", "#one", "class", "first"]).trim(), "ok");
    assert_eq!(tool(&["edit", "style", "#bar", "gap", "8"]).trim(), "ok");
    assert!(tool(&["edit", "wrap", ".new", "row"]).starts_with("ok: id="));
    assert!(tool(&["edit", "markup", "#bar"]).contains("<box id=\"bar\" class=\"bar\" style=\"gap: 8\">\n  <text id=\"two\">Two</text>"));
    assert!(tool(&["edit", "state"]).contains("undo: Wrap"));
    let diff = tool(&["edit", "diff"]);
    assert!(diff.contains("--- page.rfml") && diff.contains("+    <text id=\"one\" class=\"first\">One</text>"), "{diff}");
    assert!(tool(&["edit", "palette"]).contains("<text>Text</text>"));
    assert!(tool(&["edit", "undo"]).contains("redo: Wrap"));
    assert_eq!(tool(&["edit", "save"]).trim(), "saved page.rfml");
    assert_eq!(tool(&["edit", "diff"]).trim(), "no unsaved changes");
    assert!(tool(&["edit", "off"]).contains("editing: false  mode: debug"));
    assert_eq!(
        std::fs::read_to_string(dir.join("page.rfml")).unwrap(),
        "<box id=\"page\" style=\"flex-direction: column; width: 300\">\n  <box id=\"bar\" class=\"bar\" style=\"gap: 8\">\n    <text id=\"two\">Two</text>\n    <text id=\"one\" class=\"first\">One</text>\n  </box>\n  <text class=\"new\">New</text>\n</box>\n"
    );
    // the memory commands
    let usage = tool(&["memory"]);
    assert!(usage.contains(" in all") && usage.contains("nodes/tree") && usage.contains("peak"), "{usage}");
    assert!(tool(&["memory", "snapshot"]).starts_with("snapshot 1: "));
    let diff = tool(&["memory", "diff"]);
    assert!(diff.starts_with("from snapshot 1: "), "{diff}");
    assert!(tool(&["--json", "memory"]).contains("\"entries\""));
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `rf-inspect set` changes a text of an app that sleeps: the request
/// wakes the app's loop, and the app's next frame shows the new text with
/// no other input. A text that a language key wins over says so.
#[test]
fn a_set_from_the_command_line_shows_in_the_app() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    let dir = std::env::temp_dir().join(format!("rf-inspect-cli-set-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Debug);
    ui.load_default_fonts();
    ui.set_language_text("en", "greeting = Hello");
    let root = ui.load_markup("<box id=\"page\" style=\"width: 300; height: 200; color: #ffffff\"><text id=\"plain\">One</text><text id=\"keyed\" text-key=\"greeting\">Hi</text><input id=\"field\" text=\"abc\"/></box>").unwrap();
    ui.set_root(root).unwrap();
    let picture = |ui: &mut Ui| ui.render(300, 200, 1.0).pixels().0.to_vec();
    let before = picture(&mut ui);
    assert!(!ui.needs_render(300.0, 200.0));
    let mut agent = Agent::new("cli-set");
    let mut server = Server::start(ServerOptions { app: "cli-set".into(), mode: "debug".into(), dir: Some(dir.join("inspect")), tcp: false, ..Default::default() }).unwrap();
    let woken = Arc::new(AtomicU32::new(0));
    let count = woken.clone();
    server.set_waker(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });

    // (the app's loop: serve, then draw only when the UI says so)
    let mut tool = |ui: &mut Ui, args: &[&str]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rf-inspect")).env("RF_INSPECT_DIR", dir.join("inspect")).args(args).stdout(std::process::Stdio::piped()).spawn().expect("the tool starts");
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(30), "rf-inspect {args:?} hangs");
            server.serve(&mut agent, ui);
            std::thread::sleep(Duration::from_millis(1));
        }
        String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).trim().to_string()
    };
    assert_eq!(tool(&mut ui, &["set", "#plain", "text", "Changed"]), "ok");
    assert!(woken.load(Ordering::Relaxed) > 0, "a request does not wake the app's loop");
    assert!(ui.needs_render(300.0, 200.0), "the app does not know that it must draw");
    let changed = picture(&mut ui);
    assert_ne!(before, changed, "the new text is not in the picture");
    // a text field's text
    assert_eq!(tool(&mut ui, &["set", "#field", "text", "xyz and more"]), "ok");
    assert!(ui.needs_render(300.0, 200.0));
    let field = picture(&mut ui);
    assert_ne!(changed, field);
    // a style
    assert!(tool(&mut ui, &["set-style", "#plain", "color", "#ff0000"]).starts_with("ok"));
    assert!(ui.needs_render(300.0, 200.0));
    assert_ne!(field, picture(&mut ui));
    // a text with a language key: the key's text in the language changes, and the tool says so
    let said = tool(&mut ui, &["set", "#keyed", "text", "Other"]);
    assert!(said.starts_with("ok: text shows the language key 'greeting'") && said.contains("hint: changed in the running app only"), "{said}");
    assert_eq!(ui.translate("greeting"), Some("Other"));
    let keyed = ui.find("keyed").unwrap();
    assert_eq!(ui.shown_text(keyed), "Other");
    assert!(ui.needs_render(300.0, 200.0));
    // only this node: the key goes
    assert_eq!(tool(&mut ui, &["set", "#keyed", "text", "Mine", "--this-node"]), "ok");
    assert_eq!((ui.shown_text(keyed).as_str(), ui.translate("greeting")), ("Mine", Some("Other")));
    // the lang commands
    ui.set_language_text("de", "greeting = Hallo\nonly.de = Nur");
    assert_eq!(tool(&mut ui, &["lang", "list"]), "en      1 keys  from code (cannot be written)\n* de      2 keys  from code (cannot be written)");
    assert!(tool(&mut ui, &["lang", "set", "greeting", "Servus", "--lang", "de"]).starts_with("ok: greeting=\"Servus\" in 'de'"));
    assert_eq!(tool(&mut ui, &["lang", "get", "greeting"]), "en: Other\nde: Servus");
    assert_eq!(tool(&mut ui, &["lang", "keys"]), "greeting  en=\"Other\" de=\"Servus\"\nonly.de  de=\"Nur\"  (missing in en)");
    assert!(tool(&mut ui, &["lang", "use", "en"]).starts_with("* en"));
    assert_eq!(ui.language(), Some("en"));
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
