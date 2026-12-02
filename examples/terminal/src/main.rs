//! Two terminals in a window: your shell on the left, a fake remote shell
//! on the right that the app feeds, like an SSH client does.
//!
//!   cargo run --release -p terminal-demo
//!
//! The right terminal has no `command`: the app reads its `term.input`
//! and `term.resize` actions and gives it the remote's output with
//! `rf_terminal::write` (`src/lib.rs`, the region `transport`). Native
//! only: the web has no pty for the local shell.

use renderfi::{NodeId, Ui};
use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use rf_terminal::actions;
use terminal_demo::{FakeRemote, Link};

struct App {
    win: Option<AppWindow<Ui>>,
    local: Option<NodeId>,
    link: Option<Link>,
}

impl App {
    fn actions(&mut self, actions: Vec<renderfi::Action>) -> Flow {
        let (Some(win), Some(link)) = (&mut self.win, &mut self.link) else { return Flow::Exit };
        link.actions(&actions);
        for a in &actions {
            let local = Some(a.node) == self.local;
            match &*a.name {
                // the title the program sets goes to the window
                actions::TITLE if local => win.window.set_title(a.payload.as_str().unwrap_or("Terminals")),
                actions::LINK => {
                    let _ = rf_terminal::links::open(a.payload.as_str().unwrap_or_default());
                }
                actions::CLIPBOARD_WRITE => win.window.set_clipboard(a.payload.as_str().unwrap_or_default()),
                // the local shell ended
                actions::EXIT if local => return Flow::Exit,
                actions::ERROR => eprintln!("terminal: {}", a.payload.as_str().unwrap_or_default()),
                _ => {}
            }
        }
        // the remote answers at once here; a real one answers on its reader thread
        link.receive(&mut win.ui);
        if link.remote.closed {
            let _ = win.ui.set(link.node, "opacity", 0.5f32);
            if let Some(status) = win.ui.find("status") {
                let _ = win.ui.set(status, "text", "the remote closed the connection");
            }
        }
        Flow::Continue
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let mut ui = Ui::new();
        rf_app::wake_on_assets(&mut ui, platform); // the pty's output wakes the loop
        ui.enable_system_fonts();
        let (local, remote) = terminal_demo::build(&mut ui, true);
        if let Some(status) = ui.find("status") {
            let _ = ui.set(status, "text", "left: your shell, right: a fake remote fed by the app");
        }
        ui.focus(Some(remote));
        let desc = pf::WindowDesc { title: "Terminals".into(), width: 1100, height: 600, app_id: "renderfi.terminal-demo".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut win = AppWindow::open(platform, &desc, ui, None)?;
        win.window.set_ime_allowed(true);
        self.local = local;
        let mut link = Link { node: remote, remote: FakeRemote::connect() };
        link.receive(&mut win.ui);
        self.link = Some(link);
        self.win = Some(win);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.win else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        let actions = win.event(&event);
        self.actions(actions)
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(win) = &mut self.win else { return Flow::Exit };
        win.draw();
        // what the terminals sent during the update: answers, sizes, titles
        let actions = win.ui.take_actions();
        self.actions(actions)
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.win.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App { win: None, local: None, link: None }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
