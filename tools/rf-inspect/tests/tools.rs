//! `rf-inspect anim`, `log` and `eval` against a headless app over a real
//! socket.

use renderfi::{Mode, Ui};
use rf_inspect::{Agent, Server, ServerOptions};
use std::process::Command;
use std::time::Duration;
use renderfi::time::Instant;

#[test]
fn animations_log_and_console_lines_from_the_command_line() {
    let dir = std::env::temp_dir().join(format!("rf-inspect-cli-tools-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Debug);
    ui.set_stylesheet("t", "@keyframes pulse { from { opacity: 1 } to { opacity: 0.5 } } #dot { width: 20; height: 20; animation: pulse 3s linear infinite }").unwrap();
    let root = ui.load_markup("<box id=\"page\" style=\"width: 300; height: 200\"><box id=\"dot\"/></box>").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(5.0);
    ui.update(300.0, 200.0);
    let mut agent = Agent::new("cli-tools");
    let mut server = Server::start(ServerOptions { app: "cli-tools".into(), mode: "debug".into(), dir: Some(dir.join("inspect")), tcp: false, ..Default::default() }).unwrap();
    let mut tool = |ui: &mut Ui, args: &[&str]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rf-inspect")).env("RF_INSPECT_DIR", dir.join("inspect")).args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().expect("the tool starts");
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(30), "rf-inspect {args:?} hangs");
            server.serve(&mut agent, ui);
            ui.update(300.0, 200.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "rf-inspect {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let list = tool(&mut ui, &["anim"]);
    assert!(list.contains("animation pulse") && list.contains("3s linear") && list.contains("xinfinite") && list.contains("clock: 5.000s, rate 1"), "{list}");
    assert!(tool(&mut ui, &["anim", "rate", "0.25"]).contains("rate 0.25"));
    assert!(tool(&mut ui, &["anim", "pause"]).contains("paused"));
    assert!(tool(&mut ui, &["anim", "seek", "6.5"]).contains("clock: 6.500s"));
    assert!(tool(&mut ui, &["anim", "list", "#dot"]).contains("50%"), "half of the first iteration");
    assert!(tool(&mut ui, &["anim", "replay", "#dot"]).contains("clock: 6.500s"));
    assert!(ui.animation_clock().paused);

    renderfi::log_warn!("cli-tools", "theme.css:4:2: something odd");
    renderfi::log_info!("cli-tools", "plain news");
    let log = tool(&mut ui, &["log", "cli-tools"]);
    assert!(log.contains("warn  cli-tools: theme.css:4:2: something odd  (theme.css:4)") && log.contains("info  cli-tools: plain news"), "{log}");
    let warnings = tool(&mut ui, &["log", "--level", "warn", "cli-tools"]);
    assert!(!warnings.contains("plain news"), "{warnings}");

    let found = tool(&mut ui, &["eval", "$('#dot')"]);
    assert!(found.contains("\"nodeId\""), "{found}");
    assert!(tool(&mut ui, &["eval", "Animation.getPlaybackState"]).contains("\"playbackRate\": 0.25"));
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
