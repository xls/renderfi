//! The remote listener of the inspection protocol in an app with the
//! tools (`RF_INSPECT=remote`): when it is there at all, the pairing code
//! in the banner, and a client that pairs. On the headless backend.
//!
//! Run by itself in a release build (`cargo test --release -p rf-app
//! --test remote_inspect`), rf-app has no feature `remote-inspect`: then
//! this test checks that nothing listens. In a debug build, and when the
//! whole workspace is tested (rf-inspect's own tests turn its feature
//! on), the listener is there and the test pairs with it.
//!
//! The environment is one for the process, so everything is one test.

use renderfi::{Mode, Ui};
use rf_app::rf_inspect::{self, Auth, Client, Json};
use rf_app::tools::{PairingBanner, Protocol, Tools};
use rf_app::{FrameClock, Renderer};
use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

const W: u32 = 480;
const H: u32 = 320;

struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    clock: FrameClock,
}

impl App {
    fn new(tools: Tools) -> App {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc { width: W, height: H, ..Default::default() }).unwrap();
        let renderer = Renderer::new(&window);
        let mut ui = Ui::with_threads(1);
        ui.set_mode(Mode::Debug);
        let root = ui.load_markup(r##"<box id="app" style="padding: 10; background-color: #204060"><text id="label">Hello phone</text></box>"##).unwrap();
        ui.set_root(root).unwrap();
        ui.update(W as f32, H as f32);
        rf_app::tools::install_with(&mut ui, tools);
        rf_app::tools::set_app_name(&mut ui, "phone-app");
        App { platform, renderer, window, ui, clock: FrameClock::unpaced() }
    }

    /// One turn of an app's loop: no line for the tools.
    fn turn(&mut self) {
        let timeout = self.clock.timeout().unwrap_or(Duration::from_millis(2)).min(Duration::from_millis(2));
        // (a new size or new safe area insets: draw, as `AppWindow` does)
        let mut force = false;
        for event in self.platform.wait_events(Some(timeout)) {
            force |= matches!(event, pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. });
            if self.clock.event(self.window.id(), &event) {
                continue;
            }
            if let Some(input) = rf_app::map_event(&event) {
                drop(self.ui.input(input));
            }
        }
        if self.clock.begin(&mut self.window, &mut self.renderer, &mut self.ui) {
            let drew = self.ui.needs_render(W as f32, H as f32) || force;
            if drew {
                self.renderer.draw(&mut self.ui, &mut self.window, W, H, 1.0).unwrap();
            }
            self.clock.end(&mut self.window, &mut self.renderer, &self.ui, drew);
        }
    }

    fn banner(&mut self) -> Option<String> {
        rf_app::with_add_in::<PairingBanner, _>(&mut self.ui, |b, _| b.text().to_string())
    }

    /// Where the banner's box was drawn.
    fn banner_rect(&mut self) -> Option<renderfi::Rect> {
        rf_app::with_add_in::<PairingBanner, _>(&mut self.ui, |b, _| b.rect()).flatten()
    }

    /// Run the loop while `script` is the tool on the desktop.
    fn run_while<T: Send>(&mut self, script: impl FnOnce() -> T + Send) -> T {
        std::thread::scope(|s| {
            let client = s.spawn(script);
            let started = Instant::now();
            while !client.is_finished() {
                if started.elapsed() > Duration::from_secs(60) {
                    // (taking the tools out closes the server, which ends the client's reads)
                    rf_app::tools::install_with(&mut self.ui, Tools { profiler: false, inspector: false, editor: false, protocol: Protocol::Off });
                    panic!("the client script hangs");
                }
                self.turn();
            }
            client.join().expect("the client script")
        })
    }
}

#[test]
fn no_remote_listener_without_the_feature() {
    let dir = std::env::temp_dir().join(format!("rf-app-remote-inspect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    rf_util::env::set("RF_INSPECT_DIR", dir.to_str());
    rf_util::env::set("RF_INSPECT_PORT", Some("0")); // (a free port)

    // ---- nobody asked: no network port, in any build ----
    rf_util::env::set("RF_INSPECT", Some("1"));
    let mut app = App::new(Tools::default());
    app.turn();
    assert!(rf_app::tools::pairing(&mut app.ui).is_none(), "RF_INSPECT=1 opens the local socket only");
    assert!(app.banner().is_none());
    drop(app);

    // ---- RF_INSPECT=remote ----
    rf_util::env::set("RF_INSPECT", Some("remote"));
    let mut app = App::new(Tools::default());
    app.turn();
    app.turn();
    let pairing = rf_app::tools::pairing(&mut app.ui);
    if !rf_inspect::REMOTE_BUILT {
        // a release build without the feature: the variable opens nothing
        assert!(pairing.is_none(), "a release build without the feature remote-inspect has no remote listener");
        assert!(app.banner().is_none());
        assert!(rf_app::tools::endpoint(&mut app.ui).is_none(), "and RF_INSPECT alone opens no local socket in a release build");
        // also when the app allows the local socket in a release build
        let mut app = App::new(Tools { protocol: Protocol::LocalOnlyInRelease, ..Tools::default() });
        app.turn();
        assert!(rf_app::tools::endpoint(&mut app.ui).is_some());
        assert!(rf_app::tools::pairing(&mut app.ui).is_none());
        // and with `lan`
        rf_util::env::set("RF_INSPECT", Some("lan"));
        let mut app = App::new(Tools::default());
        app.turn();
        assert!(rf_app::tools::pairing(&mut app.ui).is_none() && rf_app::tools::endpoint(&mut app.ui).is_none());
        // and with `connect`: nothing dials
        let listener = rf_inspect::AppListener::bind("127.0.0.1:0".parse().unwrap(), None).unwrap();
        rf_util::env::set("RF_INSPECT", Some("connect"));
        rf_util::env::set("RF_INSPECT_HOST", Some(listener.address().to_string().as_str()));
        rf_util::env::set("RF_INSPECT_KEY", Some(listener.key()));
        let mut app = App::new(Tools::default());
        for _ in 0..50 {
            app.turn();
        }
        assert!(rf_app::tools::dialing(&mut app.ui).is_none() && app.banner().is_none());
        assert!(listener.next(Duration::from_millis(500)).is_none(), "a release build without the feature dials nothing");
        rf_util::env::set("RF_INSPECT", None);
        rf_util::env::set("RF_INSPECT_HOST", None);
        rf_util::env::set("RF_INSPECT_KEY", None);
        return;
    }

    // ---- the build has the listener: it is on, bound to this device only ----
    let pairing = pairing.expect("RF_INSPECT=remote starts the remote listener");
    assert!(pairing.address.ip().is_loopback(), "remote is for a forwarded USB port: {}", pairing.address);
    assert_eq!((pairing.code.len(), pairing.clients), (6, 0));
    // the banner shows the address and the code, as a person reads it
    let banner = app.banner().expect("the banner is installed");
    let code_text = rf_inspect::pair::code_text(&pairing.code);
    assert!(banner.contains(&pairing.address.to_string()) && banner.contains(&code_text), "{banner}");
    // 127.0.0.1 is the phone's own address: the banner says that it is
    // reached over USB, through the script that forwards the port
    assert!(banner.starts_with("Remote inspection over USB") && banner.contains("scripts/remote_"), "{banner}");
    // it is drawn at the top, inside the safe area: on a desktop (no
    // insets) near the edge; on a phone below the status bar or the
    // Dynamic Island (an iPhone 15 Pro's top inset is 59 pt)
    let first = app.banner_rect().expect("the banner is drawn");
    let top = first.y;
    assert!(first.x >= 0.0 && first.x + first.width <= W as f32, "the banner fits the width (its lines wrap): {first:?}");
    assert!((0.0..20.0).contains(&top), "the banner's top without insets: {top}");
    app.platform.inject_safe_area(app.window.id(), [59.0, 0.0, 34.0, 0.0]);
    for _ in 0..3 {
        app.turn();
    }
    let rect = app.banner_rect().expect("the banner is drawn");
    assert!(rect.y >= 59.0 && rect.y < 80.0, "the banner's top with a top inset of 59: {rect:?}");
    app.platform.inject_safe_area(app.window.id(), [0.0; 4]);
    for _ in 0..3 {
        app.turn();
    }
    assert_eq!(app.banner_rect().map(|r| r.y), Some(top), "the insets went: the banner is back at the top");
    assert!(!cfg!(debug_assertions) || rf_app::tools::endpoint(&mut app.ui).is_some());
    if !cfg!(debug_assertions) {
        // a release build with the feature: the remote listener alone,
        // because the app did not allow the local socket
        assert!(rf_app::tools::endpoint(&mut app.ui).is_none(), "no local socket and no endpoint file");
        assert!(rf_inspect::list(&dir).is_empty());
    }

    // ---- a tool pairs with what the banner shows ----
    let address = pairing.address.to_string();
    let code = pairing.code.clone();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    app.run_while(|| {
        assert_eq!(Client::connect_remote(&address, &Auth::Code(wrong)).err().unwrap(), "wrong pairing code");
    });
    assert_eq!(rf_app::tools::pairing(&mut app.ui).unwrap().clients, 0);
    let mut client = app.run_while(|| {
        // (typed as the banner shows it, with the space)
        let (mut c, info, session) = Client::connect_remote(&address, &Auth::Code(&code_text)).expect("the code of the banner pairs");
        assert_eq!(info.get("app").as_str(), Some("phone-app"));
        assert!(session.is_some());
        let snapshot = c.call("Renderfi.snapshot", Json::Null).unwrap();
        assert!(snapshot.get("snapshot").as_str().unwrap().contains("Hello phone"), "{snapshot}");
        // the profiler stream: the app's frames come
        c.call("Profiler.enable", Json::obj([("interval", Json::Int(16))])).unwrap();
        c
    });
    app.turn();
    let now = rf_app::tools::pairing(&mut app.ui).unwrap();
    assert_eq!(now.clients, 1);
    assert_ne!(now.code, code, "a code works once");
    assert_eq!(app.banner().as_deref(), Some(""), "the banner goes while a remote client is attached");
    // frames of the app reach the client
    let label = app.ui.find("label").unwrap();
    for i in 0..30 {
        app.ui.set(label, "text", format!("frame {i}").as_str()).unwrap();
        app.turn();
    }
    let records: u64 = app.run_while(|| {
        let mut records = 0;
        let deadline = Instant::now() + Duration::from_secs(20);
        while records == 0 {
            assert!(Instant::now() < deadline, "no Profiler.data event");
            if let Some(e) = client.next_event(Duration::from_millis(50)).unwrap()
                && e.get("method").as_str() == Some("Profiler.data")
            {
                records += e.get("params").get("records").as_u64().unwrap();
            }
        }
        drop(client);
        records
    });
    assert!(records > 0);
    // the client left: the banner is back, with the new code
    let deadline = Instant::now() + Duration::from_secs(20);
    while rf_app::tools::pairing(&mut app.ui).unwrap().clients != 0 {
        assert!(Instant::now() < deadline);
        app.turn();
    }
    app.turn();
    let banner = app.banner().unwrap();
    assert!(banner.contains(&rf_inspect::pair::code_text(&now.code)), "{banner}");
    assert!(!rf_trace::enabled(), "the subscriber left: tracing is off");
    drop(app);

    // ---- RF_INSPECT=connect: the app dials the desktop tool ----
    // first nothing listens: the banner says what it dials and why it fails
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let key = rf_inspect::pair::new_key();
    rf_util::env::set("RF_INSPECT", Some("connect"));
    rf_util::env::set("RF_INSPECT_HOST", Some(free.to_string().as_str()));
    rf_util::env::set("RF_INSPECT_KEY", Some(key.as_str()));
    let mut app = App::new(Tools::default());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !app.banner().unwrap_or_default().contains("nothing listens") {
        assert!(Instant::now() < deadline, "the banner never says why: {:?}", app.banner());
        app.turn();
    }
    let banner = app.banner().unwrap();
    assert!(banner.contains(&format!("dialing {free}")), "{banner}");
    assert!(rf_app::tools::pairing(&mut app.ui).is_none(), "no listening port");
    // now the desktop tool listens there, with the key: the app dials it again
    let listener = rf_inspect::AppListener::bind(free, Some(key.clone())).expect("the port is free again");
    let mut client = app.run_while(|| match listener.next(Duration::from_secs(30)).expect("the app dials in") {
        rf_inspect::Arrival::App { client, info, .. } => {
            assert_eq!(info.get("app").as_str(), Some("phone-app"));
            client
        }
        rf_inspect::Arrival::Refused { why, .. } => panic!("refused: {why}"),
    });
    let snapshot = app.run_while(|| client.call("Renderfi.snapshot", Json::Null).unwrap());
    assert!(snapshot.get("snapshot").as_str().unwrap().contains("Hello phone"), "{snapshot}");
    app.turn();
    let dialing = rf_app::tools::dialing(&mut app.ui).expect("it dials");
    assert!(dialing.connected && dialing.error.is_none(), "{dialing:?}");
    assert_eq!(app.banner().as_deref(), Some(""), "the banner goes while a desktop tool is attached");
    drop(client);
    drop(listener);
    drop(app);
    rf_util::env::set("RF_INSPECT_HOST", None);
    rf_util::env::set("RF_INSPECT_KEY", None);

    // ---- RF_INSPECT=0 and Protocol::Off keep it shut ----
    rf_util::env::set("RF_INSPECT", Some("0,remote"));
    let mut app = App::new(Tools::default());
    app.turn();
    assert!(rf_app::tools::pairing(&mut app.ui).is_none() && app.banner().is_none());
    rf_util::env::set("RF_INSPECT", Some("remote"));
    let mut app = App::new(Tools { protocol: Protocol::Off, ..Tools::default() });
    app.turn();
    assert!(rf_app::tools::pairing(&mut app.ui).is_none() && app.banner().is_none());
    rf_util::env::set("RF_INSPECT", None);
    let _ = std::fs::remove_dir_all(&dir);
}
