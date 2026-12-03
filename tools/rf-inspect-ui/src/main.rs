//! rf-inspect-ui: the inspector and the profiler as a program of its own.
//! It connects to a renderfi app in another process over the app's local
//! inspection socket, or to an app on another device (a phone) over a
//! forwarded USB port or the local network, and shows the app's picture
//! beside the inspector's panel, with the profiler under the picture.
//! With `--listen` it waits, and apps on phones dial it.
//!
//! ```sh
//! RF_MODE=debug cargo run -p modeler &          # an app that serves the protocol
//! cargo run -p rf-inspect-ui                     # the only app that runs
//! cargo run -p rf-inspect-ui -- --connect 48213  # by pid (or TCP port, or name)
//! # an app on a phone, started with RF_INSPECT=remote, its port forwarded
//! # (scripts/remote_android.sh, scripts/remote_ios.sh):
//! cargo run -p rf-inspect-ui -- --connect 127.0.0.1:47815
//! # over Wi-Fi the app dials the tool (RF_INSPECT=connect; scripts/remote_ios.sh --wifi):
//! cargo run -p rf-inspect-ui -- --listen
//! ```

use rf_inspect::{Address, Endpoint};
use rf_inspect_ui::{Hub, Viewer};
use rf_platform as pf;
use rf_util::time::Instant;
use std::process::ExitCode;
use std::time::Duration;

const HELP: &str = "usage: rf-inspect-ui [--connect PID | PORT | NAME] [--list]
       rf-inspect-ui --connect HOST:PORT [--code CODE] [--profiler]
       rf-inspect-ui --listen [PORT] [--key KEY] [--profiler]

The renderfi inspector and profiler in a window of their own, for an app in
another process or on another device.

An app of this computer must serve the inspection protocol: a debug build
does (RF_MODE=debug, or RF_INSPECT=1); a release build only when its code
allows it.

An app on another device (a phone), over Wi-Fi: start this tool with
--listen. It prints this computer's address and a new key, and waits. Start
the app with the line it prints:
  RF_INSPECT=connect RF_INSPECT_HOST=<address>:<port> RF_INSPECT_KEY=<key>
The app dials the tool and proves the key (the key is never sent); it
dials again when the tool restarts or the network drops. Several apps may
dial in: the terminal lists them, Ctrl+Tab in the window shows the next.
scripts/remote_ios.sh --wifi and scripts/remote_android.sh --wifi start the
tool and the app with these variables: nothing to type. macOS asks once
whether rf-inspect-ui may take incoming connections: allow it. The traffic
is not encrypted.

An app on another device that listens itself: RF_INSPECT=remote (reached
through a port forwarded over USB: scripts/remote_android.sh,
scripts/remote_ios.sh) or RF_INSPECT=lan (reached over the local network).
It shows a pairing code in a banner at the top of its screen and writes it
to its log: scripts/remote_ios.sh --code and scripts/remote_android.sh
--code print it. Over USB the code is needed too: other apps on the phone
can reach its 127.0.0.1.

  --connect X          the app with this pid, TCP port or name (default: the only one)
  --connect HOST:PORT  an app on another device, or a forwarded port (127.0.0.1:47815)
  --code CODE          the pairing code the app shows (else the tool asks on the terminal;
                       after one pairing it is not needed again while the app runs)
  --listen [PORT]      wait for apps that dial this computer (default port 47816)
  --key KEY            with --listen: this key, not a new one (at least 16 characters)
  --profiler           open the profiler at the start (the Profiler button does the same)
  --list               the apps of this computer that can be inspected";

/// `HOST:PORT`, an IP address or `localhost`: an app on another device (or
/// a forwarded port). A number or a plain name is an app of this computer.
fn is_address(target: &str) -> bool {
    target.contains(':') || target == "localhost" || target.parse::<std::net::IpAddr>().is_ok()
}

/// Ask the person at the terminal for the pairing code the app shows.
fn ask_code() -> Option<String> {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return None;
    }
    eprintln!("{}", rf_inspect::pair::WHERE_THE_CODE_IS);
    eprint!("pairing code (418 207 or 418207): ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok()?;
    Some(line.trim().to_string()).filter(|code| !code.is_empty())
}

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
    let mut args = std::env::args().skip(1).peekable();
    let mut target = None;
    let (mut code, mut profiler) = (None, false);
    let (mut listen, mut key) = (None, None);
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
            "--code" => code = args.next(),
            "--profiler" => profiler = true,
            "--listen" => {
                // (the port is optional: a number right after it)
                let port = args.peek().and_then(|p| p.parse::<u16>().ok());
                if port.is_some() {
                    args.next();
                }
                listen = Some(port.unwrap_or(rf_inspect::pair::LISTEN_PORT));
            }
            "--key" => key = args.next(),
            other => {
                eprintln!("rf-inspect-ui: no option '{other}' (see --help)");
                return ExitCode::from(2);
            }
        }
    }
    let result = match listen {
        Some(port) => run_hub(port, key, profiler),
        None => run(target.as_deref(), code.as_deref(), profiler),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rf-inspect-ui: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What the window shows: one app, or the apps that dialed in.
enum Source {
    One(Box<Viewer>),
    Hub(Hub),
}

impl Source {
    fn viewer(&mut self) -> Option<&mut Viewer> {
        match self {
            Source::One(v) => Some(v),
            Source::Hub(hub) => hub.current(),
        }
    }
}

/// Connect, open the window, and run until it is closed.
fn run(target: Option<&str>, code: Option<&str>, profiler: bool) -> Result<(), String> {
    let (mut viewer, title) = match target {
        Some(address) if is_address(address) => (Viewer::remote(address, code, &mut ask_code)?, format!("Inspector: {address}")),
        _ => {
            let endpoint = pick(rf_inspect::list(&rf_inspect::dir()), target)?;
            (Viewer::local(&endpoint)?, format!("Inspector: {} (pid {})", endpoint.app, endpoint.pid))
        }
    };
    viewer.show_profiler(profiler);
    window_loop(Source::One(Box::new(viewer)), title)
}

/// `--listen`: listen on every IPv4 address of this computer, print how to
/// start the app, wait for the first app, then open the window. More apps
/// may come while it is open.
fn run_hub(port: u16, key: Option<String>, profiler: bool) -> Result<(), String> {
    let mut hub = Hub::listen(std::net::SocketAddr::from(([0, 0, 0, 0], port)), key)?;
    hub.profiler_at_start = profiler;
    for line in hub.listener().banner("rf-inspect-ui") {
        println!("{line}");
    }
    println!("rf-inspect-ui: waiting for the first app (Ctrl+C ends it)");
    while hub.apps().is_empty() {
        for line in hub.poll() {
            println!("rf-inspect-ui: {line}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let title = hub.title();
    window_loop(Source::Hub(hub), title)
}

/// The window: draw the app on show until the window is closed.
fn window_loop(mut source: Source, mut title: String) -> Result<(), String> {
    let mut platform = pf::Platform::new().map_err(|e| format!("no window system: {e}"))?;
    let desc = pf::WindowDesc { title: title.clone(), width: 1280, height: 800, ..Default::default() };
    let mut window = platform.create_window(&desc).map_err(|e| format!("no window: {e}"))?;
    let mut renderer = rf_app::Renderer::new(&window);
    let close_at = rf_app::auto_close().map(|d| Instant::now() + d);
    let mut force = true;
    let mut told = false;
    loop {
        let waiting = matches!(source, Source::Hub(_)).then_some(Duration::from_millis(250));
        let timeout = [source.viewer().map(|v| v.timeout()), close_at.map(|_| Duration::from_millis(50)), waiting].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            match &event {
                pf::Event::CloseRequested { .. } => return Ok(()),
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                // Ctrl+Tab: the next app that dialed in
                pf::Event::Key { key: pf::Key::Tab, pressed: true, mods, .. } if mods.ctrl && matches!(source, Source::Hub(_)) => {
                    if let Source::Hub(hub) = &mut source {
                        hub.next_app();
                        println!("rf-inspect-ui: {}", hub.listing());
                    }
                    force = true;
                    told = false;
                    continue;
                }
                _ => {}
            }
            if let (Some(input), Some(viewer)) = (rf_app::map_event(&event), source.viewer()) {
                viewer.event(&input);
            }
        }
        if let Source::Hub(hub) = &mut source {
            for line in hub.poll() {
                println!("rf-inspect-ui: {line}");
            }
            let now = hub.title();
            if now != title {
                window.set_title(&now);
                title = now;
                force = true;
                told = false;
            }
        }
        if close_at.is_some_and(|t| Instant::now() >= t) || source.viewer().is_some_and(|v| v.closed()) {
            return Ok(());
        }
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let Some(viewer) = source.viewer() else { continue };
        let changed = viewer.frame(pw as f32 / scale, ph as f32 / scale);
        if changed || force {
            force = false;
            renderer.draw(viewer.ui_mut(), &mut window, pw, ph, scale).map_err(|e| format!("render failed: {e}"))?;
        }
        if let (Some(why), false) = (viewer.broken(), told) {
            // (the window stays and says so; closing it ends the program. An
            // app that dials again comes back in its place.)
            eprintln!("rf-inspect-ui: the connection to {title} broke: {why}");
            told = true;
        }
    }
}
