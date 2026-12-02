//! A sample SSH client: a connect form, then the remote shell in renderfi's
//! terminal widget (app mode). README.md says what it shows.
//!
//!   cargo run --manifest-path examples/ssh-client/Cargo.toml -- user@host

use renderfi::Ui;
use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use ssh_client::bridge::{Auth, Bridge, Event, Target};
use ssh_client::{net, ui::Page};
use std::sync::{Arc, mpsc};

struct App {
    target: Option<String>,
    win: Option<AppWindow<Ui>>,
    page: Option<Page>,
    bridge: Option<Bridge>,
    /// The session's events, from the network thread.
    events: Option<mpsc::Receiver<Event>>,
    /// The last target and login, for Reconnect.
    last: Option<(Target, Auth)>,
}

impl App {
    fn turn(&mut self, actions: Vec<renderfi::Action>) {
        let (Some(win), Some(page), Some(bridge), Some(events)) = (&mut self.win, &self.page, &mut self.bridge, &self.events) else { return };
        page.actions(&mut win.ui, bridge, &mut self.last, &actions);
        // what the session sent since the last turn
        while let Ok(e) = events.try_recv() {
            bridge.event(&mut win.ui, e);
        }
        page.show(&mut win.ui, bridge);
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let mut ui = Ui::new();
        rf_app::wake_on_assets(&mut ui, platform);
        ui.enable_system_fonts();
        let page = Page::build(&mut ui, self.target.as_deref());
        // the network thread queues its events and wakes the loop
        let (tx, rx) = mpsc::channel();
        let waker = platform.waker();
        let notify: net::Notify = Arc::new(move |e| {
            let _ = tx.send(e);
            waker.wake();
        });
        let commands = net::start(notify);
        let bridge = Bridge::new(page.term, move |c| {
            let _ = commands.send(c);
        });
        let desc = pf::WindowDesc { title: "SSH".into(), width: 980, height: 620, app_id: "renderfi.ssh-client".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut win = AppWindow::open(platform, &desc, ui, None)?;
        win.window.set_ime_allowed(true);
        self.win = Some(win);
        self.page = Some(page);
        self.bridge = Some(bridge);
        self.events = Some(rx);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.win else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        let actions = win.event(&event);
        self.turn(actions);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(win) = &mut self.win else { return Flow::Exit };
        win.draw();
        // what the terminal sent during the update (answers, its size)
        let actions = win.ui.take_actions();
        self.turn(actions);
        Flow::Continue
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.win.as_ref()?.timeout()
    }

    fn exit(&mut self, _platform: &mut pf::Platform) {
        if let Some(b) = &mut self.bridge {
            b.disconnect();
        }
    }
}

fn main() {
    let target = std::env::args().nth(1);
    let app = App { target, win: None, page: None, bridge: None, events: None, last: None };
    if let Err(e) = rf_app::run(app) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
