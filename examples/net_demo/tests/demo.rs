//! The REST client on the headless platform against its local server on
//! 127.0.0.1: the list loads, an item opens, the form posts, the feed
//! comes. No window on the desktop. Skipped when the OS network stack is
//! missing (Linux without libcurl).

use net_demo::{App, server::Server};
use renderfi::Action;
use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

/// Runs the loop until `done` holds (or fails after 10 s).
fn pump(p: &mut pf::Platform, app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done(app) {
        assert!(Instant::now() < end, "timed out waiting for {what}; status: {}", app.demo.status);
        for e in p.wait_events(Some(Duration::from_millis(10))) {
            assert!(app.event(e));
        }
        app.frame();
    }
}

fn text(app: &App, id: &str) -> String {
    let ui = &app.win.ui;
    ui.find(id).and_then(|n| ui.get(n, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn act(app: &mut App, name: &str) {
    let a = Action { name: name.into(), event: "click", ..Default::default() };
    app.demo.action(&mut app.win.ui, &a);
}

#[test]
fn list_detail_post_and_feed() {
    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped: no system network stack ({e})");
        return;
    }
    let server = Server::start();
    let mut p = pf::Platform::headless();
    let mut app = App::open(&mut p, &server.url("/"), &server.ws_url("/ws/feed")).unwrap();

    pump(&mut p, &mut app, "the list", |a| a.demo.items.len() >= 3);
    assert_eq!(app.demo.items[0].1, "Apples");
    assert_eq!(text(&app, "status"), format!("{} items", app.demo.items.len()));

    act(&mut app, "open:2");
    pump(&mut p, &mut app, "the detail", |a| text(a, "detail-name") == "Bread");
    assert_eq!(text(&app, "detail-text"), "Fresh from the oven.");

    // the form: the name is needed
    act(&mut app, "post");
    assert_eq!(app.demo.status, "The name is missing.");
    let before = app.demo.items.len();
    for (id, value) in [("name", "Tea & honey"), ("text", "Hot.")] {
        let n = app.win.ui.find(id).unwrap();
        app.win.ui.set(n, "text", value).unwrap();
    }
    act(&mut app, "post");
    pump(&mut p, &mut app, "the post and the new list", |a| a.demo.items.len() == before + 1);
    assert!(app.demo.items.iter().any(|(_, n)| n == "Tea & honey"));
    assert_eq!(text(&app, "name"), "", "the form is empty again");

    pump(&mut p, &mut app, "the live feed", |a| a.demo.lines.iter().any(|l| l.contains("\"tick\"")));
    assert!(app.demo.lines.iter().any(|l| l == "connected" || l == "welcome"));
}
