//! rf-inspect-ui: the inspector as a program of its own. It connects to a
//! renderfi app in another process over the app's local inspection socket
//! and shows the app's picture beside the inspector's panel.
//!
//! ```sh
//! RF_MODE=debug cargo run -p modeler &          # an app that serves the protocol
//! cargo run -p rf-inspect-ui                     # the only app that runs
//! cargo run -p rf-inspect-ui -- --connect 48213  # by pid (or TCP port, or name)
//! ```

use rf_inspect::{Address, Endpoint};
use rf_inspector::RemoteInspector;
use rf_platform as pf;
use std::process::ExitCode;
use std::time::Duration;
use rf_util::time::Instant;

const HELP: &str = "usage: rf-inspect-ui [--connect PID | PORT | NAME] [--list]

The renderfi inspector in a window of its own, for an app in another process.
The app must serve the inspection protocol: a debug build does (RF_MODE=debug,
or RF_INSPECT=1); a release build only when its code allows it.

  --connect X   the app with this pid, TCP port or name (default: the only one)
  --list        the apps that can be inspected";

/// The app to connect to: by pid, TCP port or name, or the only one.
fn pick(apps: Vec<Endpoint>, target: Option<&str>) -> Result<Endpoint, String> {
    let listing = |apps: &[Endpoint]| apps.iter().map(|e| format!("  {} {} ({})", e.pid, e.app, e.mode)).collect::<Vec<_>>().join("\n");
    let number = target.and_then(|t| t.parse::<u32>().ok());
    let matches = |e: &Endpoint| match (target, number) {
        (None, _) => true,
        (_, Some(n)) => e.pid == n || matches!(e.address, Address::Tcp(a) if u32::from(a.port()) == n),
        (Some(name), None) => e.app == name || e.app.contains(name),
    };
    let found: Vec<Endpoint> = apps.iter().filter(|e| matches(e)).cloned().collect();
    match found.len() {
        1 => Ok(found.into_iter().next().expect("one")),
        0 if apps.is_empty() => Err("no app can be inspected. Start one in debug mode (RF_MODE=debug) or with RF_INSPECT=1".into()),
        0 => Err(format!("no app matches '{}'; these run:\n{}", target.unwrap_or(""), listing(&apps))),
        _ => Err(format!("several apps run; pick one with --connect:\n{}", listing(&found))),
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut target = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--list" => {
                let apps = rf_inspect::list(&rf_inspect::dir());
                if apps.is_empty() {
                    println!("no app can be inspected (start one with RF_MODE=debug or RF_INSPECT=1)");
                }
                for e in apps {
                    println!("{}  {}  {}  {:?}", e.pid, e.app, e.mode, e.address);
                }
                return ExitCode::SUCCESS;
            }
            "--connect" => target = args.next(),
            other => {
                eprintln!("rf-inspect-ui: no option '{other}' (see --help)");
                return ExitCode::from(2);
            }
        }
    }
    match run(target.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rf-inspect-ui: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Connect, open the window, and run until it is closed.
fn run(target: Option<&str>) -> Result<(), String> {
    let endpoint = pick(rf_inspect::list(&rf_inspect::dir()), target)?;
    let mut ins = RemoteInspector::connect(&endpoint)?;
    let mut platform = pf::Platform::new().map_err(|e| format!("no window system: {e}"))?;
    let desc = pf::WindowDesc { title: format!("Inspector: {} (pid {})", endpoint.app, endpoint.pid), width: 1280, height: 800, ..Default::default() };
    let mut window = platform.create_window(&desc).map_err(|e| format!("no window: {e}"))?;
    let mut renderer = rf_app::Renderer::new(&window);
    let close_at = rf_app::auto_close().map(|d| Instant::now() + d);
    let mut force = true;
    let mut told = false;
    loop {
        let timeout = [Some(ins.timeout()), close_at.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            match &event {
                pf::Event::CloseRequested { .. } => return Ok(()),
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                _ => {}
            }
            if let Some(input) = rf_app::map_event(&event) {
                ins.event(&input);
            }
        }
        if close_at.is_some_and(|t| Instant::now() >= t) || ins.closed() {
            return Ok(());
        }
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = ins.frame(pw as f32 / scale, ph as f32 / scale);
        if changed || force {
            force = false;
            renderer.draw(ins.ui_mut(), &mut window, pw, ph, scale).map_err(|e| format!("render failed: {e}"))?;
        }
        if let (Some(why), false) = (ins.broken(), told) {
            // (the window stays and says so; closing it ends the program)
            eprintln!("rf-inspect-ui: the connection to {} broke: {why}", endpoint.app);
            told = true;
        }
    }
}
