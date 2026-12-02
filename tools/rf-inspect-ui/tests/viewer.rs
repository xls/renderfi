//! The desktop viewer for an app on another device, headless (no window
//! is opened): the "phone" is an app on a thread of its own with the
//! remote listener on 127.0.0.1, as a port forwarded over USB gives it.
//! The viewer pairs with the code the app shows; its inspector panel reads
//! the app through the protocol, and its profiler is fed by the app's
//! `Profiler.data` events.

use renderfi::{Input, Mode, Modifiers, PointerButton};
use rf_inspect::{Agent, Pairing, Remote, Server, ServerOptions};
use rf_inspect_ui::Viewer;
use rf_testkit::TestApp;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 8; padding: 12; width: 100%; height: 100%; background-color: #202428">
  <button id="save" on-click="file.save"><text>Save</text></button>
  <text id="count">0</text>
</box>"##;

const WINDOW: (f32, f32) = (1280.0, 800.0);

/// What the phone tells the test.
#[derive(Default)]
struct Phone {
    stop: AtomicBool,
    /// What its banner would show.
    pairing: Mutex<Option<Pairing>>,
    /// `Server::profile_subscribers` and `rf_trace::enabled`, as the app sees them.
    subscribers: AtomicU64,
    tracing: AtomicBool,
}

/// The app on the phone: it draws a frame per turn (its counter changes),
/// with zones as an app's loop has them, and serves the protocol on the
/// remote listener only.
fn run_phone(phone: Arc<Phone>) {
    rf_trace::set_thread_name("phone-ui");
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(Mode::Debug);
    let mut app = TestApp::with_widgets(ui, MARKUP, (320.0, 240.0));
    let options = ServerOptions { app: "phone-app".into(), mode: "debug".into(), remote: Some(Remote::usb(0)), no_local: true, ..Default::default() };
    let mut agent = Agent::new(&options.app);
    let mut server = Server::start(options).expect("the remote listener starts");
    let count = app.ui.find("count").unwrap();
    let mut n = 0u64;
    while !phone.stop.load(Ordering::Acquire) {
        server.serve(&mut agent, &mut app.ui);
        for input in agent.take_inputs() {
            if !agent.pick_event(&mut app.ui, &input) {
                app.send(input);
            }
        }
        {
            rf_trace::zone!("phone.frame");
            n += 1;
            app.ui.set(count, "text", n.to_string().as_str()).unwrap();
            {
                rf_trace::zone!("phone.build");
                app.frame();
            }
            rf_trace::counter!("phone.count", n % 7);
        }
        rf_trace::frame_mark();
        *phone.pairing.lock().unwrap() = server.pairing();
        phone.subscribers.store(server.profile_subscribers() as u64, Ordering::Release);
        phone.tracing.store(rf_trace::enabled(), Ordering::Release);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Turns of the viewer's loop until `done` holds.
fn until(viewer: &mut Viewer, what: &str, mut done: impl FnMut(&mut Viewer) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        viewer.frame(WINDOW.0, WINDOW.1);
        if done(viewer) {
            return;
        }
        assert!(viewer.broken().is_none(), "{what}: the connection broke: {:?}", viewer.broken());
        assert!(Instant::now() < deadline, "{what}: never (stream error: {:?}, counts {:?})", viewer.stream_error(), viewer.stream_counts());
        std::thread::sleep(viewer.timeout().min(Duration::from_millis(20)));
    }
}

fn click(viewer: &mut Viewer, node: renderfi::NodeId) {
    let r = viewer.ui_mut().screen_rect(node).expect("the node is laid out");
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    for input in [Input::PointerMove { x, y }, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, Input::PointerUp { x, y, button: PointerButton::Primary }] {
        viewer.event(&input);
        viewer.frame(WINDOW.0, WINDOW.1);
    }
}

#[test]
fn the_viewer_pairs_with_a_phone_and_shows_its_tree_and_its_profile() {
    // (sessions go into a folder of this test)
    let dir = std::env::temp_dir().join(format!("rf-inspect-ui-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    rf_util::env::set("RF_INSPECT_DIR", dir.to_str());
    let phone = Arc::new(Phone::default());
    let thread = std::thread::spawn({
        let phone = phone.clone();
        move || run_phone(phone)
    });
    let pairing = {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(p) = phone.pairing.lock().unwrap().clone() {
                break p;
            }
            assert!(Instant::now() < deadline && !thread.is_finished(), "the phone never listens");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let address = pairing.address.to_string();

    // ---- a wrong code opens no viewer ----
    let wrong = if pairing.code == "000000" { "111111" } else { "000000" };
    assert_eq!(Viewer::remote(&address, Some(wrong), &mut || None).err().unwrap(), "wrong pairing code");
    // ---- no code given: the viewer asks, as rf-inspect-ui does on the terminal ----
    let mut asked = 0;
    let mut viewer = Viewer::remote(&address, None, &mut || {
        asked += 1;
        Some(pairing.code.clone())
    })
    .expect("the viewer pairs");
    assert_eq!(asked, 1);

    // ---- the inspector's panel shows the phone's tree ----
    until(&mut viewer, "the root is selected", |v| v.inspector().selected().is_some());
    assert_eq!(viewer.inspector().info().get("app").as_str(), Some("phone-app"));
    let tree = viewer.inspector().link().client().call("Renderfi.dumpTree", rf_inspect::Json::Null).unwrap();
    assert!(tree.get("text").as_str().unwrap().contains("save"), "{tree}");

    // ---- inspected only: the phone records nothing ----
    assert!(!viewer.profiler_shown());
    for _ in 0..10 {
        viewer.frame(WINDOW.0, WINDOW.1);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(phone.subscribers.load(Ordering::Acquire), 0);
    assert!(!phone.tracing.load(Ordering::Acquire), "no profiler on show: tracing is off on the phone");
    assert_eq!(viewer.stream_counts(), (0, 0));
    assert!(viewer.profiler().bars().is_empty());

    // ---- the Profiler button: the stream starts, and the viewer shows frames ----
    let button = viewer.inspector().node("extra-button").unwrap();
    click(&mut viewer, button);
    assert!(viewer.profiler_shown(), "the button in the bar shows the profiler");
    until(&mut viewer, "frames of the phone", |v| v.profiler().bars().len() >= 30);
    assert!(viewer.stream_error().is_none(), "{:?}", viewer.stream_error());
    assert!(phone.tracing.load(Ordering::Acquire));
    assert_eq!(phone.subscribers.load(Ordering::Acquire), 1);
    let (records, events) = viewer.stream_counts();
    assert!(events >= 2 && records >= 30 * 4, "{records} records in {events} events");
    assert!(viewer.profiler().is_remote());
    // the same viewer as in an app: frame bars with the work of the phone's zones
    let bars = viewer.profiler().bars();
    assert!(bars.iter().all(|b| b.end > b.start), "{bars:?}");
    assert!(bars.iter().any(|b| b.cpu > 0), "{bars:?}");
    // the zone table, the lanes and the counters
    until(&mut viewer, "the zone table", |v| v.profiler().rows().iter().any(|r| r.label == "phone.frame"));
    let rows = viewer.profiler().rows();
    let frame = rows.iter().find(|r| r.label == "phone.frame").unwrap();
    let build = rows.iter().find(|r| r.label == "phone.build").expect("the nested zone");
    assert!(frame.count >= 2 && frame.total >= build.total, "{frame:?} {build:?}");
    let capture = viewer.profiler().capture();
    assert!(capture.threads.iter().any(|t| t.name == "phone-ui"), "{:?}", capture.threads.iter().map(|t| &t.name).collect::<Vec<_>>());
    assert!(capture.counters.iter().any(|t| capture.name(t.name) == "phone.count"));
    assert_eq!(capture.lost, 0);
    // the profiler's panel is laid out under the app's picture, in the same window
    let pane = viewer.inspector().node("extra").unwrap();
    let window = viewer.profiler().node("window").expect("the profiler's nodes");
    let (p, w) = (viewer.ui_mut().screen_rect(pane).unwrap(), viewer.ui_mut().screen_rect(window).unwrap());
    assert!(p.height > 200.0 && w.width > 400.0 && (w.y - p.y).abs() < 2.0, "{p:?} {w:?}");

    // ---- pause keeps the picture while packets go on ----
    viewer.profiler().set_paused(true);
    assert!(viewer.profiler().is_paused());
    let frozen = viewer.profiler().capture();
    for _ in 0..10 {
        viewer.frame(WINDOW.0, WINDOW.1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(viewer.profiler().capture(), frozen);
    viewer.profiler().set_paused(false);

    // ---- the button again: the stream stops, the phone records nothing ----
    click(&mut viewer, button);
    assert!(!viewer.profiler_shown());
    until(&mut viewer, "the phone stops recording", |_| phone.subscribers.load(Ordering::Acquire) == 0 && !phone.tracing.load(Ordering::Acquire));

    // ---- a second viewer needs no code: the session of the first pairing ----
    drop(viewer);
    let mut again = Viewer::remote(&address, None, &mut || panic!("the code is not asked for again")).expect("the kept session attaches");
    again.show_profiler(true);
    until(&mut again, "frames in the second viewer", |v| v.profiler().bars().len() >= 5);

    phone.stop.store(true, Ordering::Release);
    thread.join().expect("the phone");
    // the phone is gone: the viewer says so and does not hang
    let deadline = Instant::now() + Duration::from_secs(20);
    while again.broken().is_none() {
        assert!(Instant::now() < deadline, "the viewer never notices that the phone is gone");
        again.frame(WINDOW.0, WINDOW.1);
        std::thread::sleep(Duration::from_millis(10));
    }
    rf_util::env::set("RF_INSPECT_DIR", None);
    let _ = std::fs::remove_dir_all(&dir);
}
