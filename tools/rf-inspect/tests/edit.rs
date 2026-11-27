//! `rf-inspect edit ...` against a headless app over a real socket: the
//! layout editor from the command line, as a script or an AI agent uses it.

use renderfi::{DirAssets, Mode, Ui};
use rf_inspect::{Agent, Server, ServerOptions};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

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
    let mut server = Server::start(ServerOptions { app: "cli-test".into(), mode: "debug".into(), dir: Some(dir.join("inspect")), tcp: false }).unwrap();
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
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
