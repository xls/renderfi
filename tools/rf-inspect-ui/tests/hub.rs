//! `rf-inspect-ui --listen`, headless (no window is opened): apps on
//! threads of this process dial the tool (`RF_INSPECT=connect`) and prove
//! its key; the hub opens a viewer for each, shows one, lists them, and
//! refuses an app with another key.

use rf_inspect::{Agent, Connect, Server, ServerOptions};
use rf_inspect_ui::Hub;
use rf_testkit::TestApp;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="padding: 12"><text id="label">Hello</text></box>"##;

/// An app that dials `host` with `key` until `stop`.
fn phone(name: &str, host: String, key: String, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    let name = name.to_string();
    std::thread::spawn(move || {
        let mut app = TestApp::with_widgets(TestApp::widgets_ui(), MARKUP, (240.0, 160.0));
        let options = ServerOptions { app: name.clone(), mode: "debug".into(), connect: Some(Connect { host, key }), no_local: true, ..Default::default() };
        let mut agent = Agent::new(&name);
        let mut server = Server::start(options).expect("the app dials");
        while !stop.load(Ordering::Acquire) {
            server.serve(&mut agent, &mut app.ui);
            app.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
    })
}

#[test]
fn apps_that_dial_in_get_a_viewer_each_and_a_wrong_key_is_refused() {
    let mut hub = Hub::listen("127.0.0.1:0".parse().unwrap(), None).expect("the hub listens");
    let key = hub.listener().key().to_string();
    assert_eq!(key.len(), 32, "a new key: 16 random bytes as hex");
    let banner = hub.listener().banner("rf-inspect-ui");
    let line = banner.iter().find(|l| l.starts_with("RF_INSPECT=connect ")).expect("the line for the app");
    assert!(line.contains(&format!("RF_INSPECT_KEY={key}")) && line.contains("RF_INSPECT_HOST="), "{line}");
    assert!(hub.title().contains("waiting for apps"));

    let host = hub.listener().address().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let threads = [
        phone("first-app", host.clone(), key.clone(), stop.clone()),
        phone("second-app", host.clone(), key.clone(), stop.clone()),
        phone("stranger", host.clone(), "0000000000000000ffffffffffffffff".into(), stop.clone()),
    ];

    let mut said = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while hub.apps().len() < 2 || !said.iter().any(|l: &String| l.contains("refused")) {
        said.extend(hub.poll());
        assert!(Instant::now() < deadline, "the apps never all came: {said:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    let refused = said.iter().find(|l| l.contains("refused")).unwrap();
    assert!(refused.starts_with("stranger from 127.0.0.1 was refused: wrong key"), "{refused}");
    let mut names: Vec<&str> = hub.apps().iter().map(|a| a.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["first-app", "second-app"]);
    assert!(hub.listing().contains("first-app") && hub.listing().contains("on show"));

    // the app on show: its viewer reads the app through the dialed connection
    let first = hub.apps()[0].name.clone();
    assert!(hub.title().contains(&first) && hub.title().contains("app 1 of 2"), "{}", hub.title());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let viewer = hub.current().expect("an app on show");
        viewer.frame(1280.0, 800.0);
        if viewer.inspector().selected().is_some() {
            break;
        }
        assert!(viewer.broken().is_none(), "{:?}", viewer.broken());
        assert!(Instant::now() < deadline, "the viewer never shows the app's tree");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Ctrl+Tab: the next app
    hub.next_app();
    assert_eq!(hub.current_index(), 1);
    assert!(hub.title().contains("app 2 of 2"));
    let tree = hub.current().unwrap().inspector().link().client().call("Renderfi.dumpTree", rf_inspect::Json::Null).unwrap();
    assert!(tree.get("text").as_str().unwrap().contains("label"), "{tree}");
    hub.next_app();
    assert_eq!(hub.current_index(), 0);

    stop.store(true, Ordering::Release);
    for t in threads {
        t.join().unwrap();
    }
}
