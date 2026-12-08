//! The examples of "Test the app as a phone runs it" in
//! docs/guide/testing.md and of the skills: the guide quotes the regions
//! of this file.

use renderfi::Ui;
use rf_app::WindowUi;
use rf_app::testing::{Animations, AppDriver, Device, Still};
use rf_testkit::id;
use std::time::Duration;

// region: phone
const SIGN_IN: &str = r#"<link rel="preset" href="html">
<form on-submit="signin.send">
  <input id="email" type="email" autocomplete="username" text={bind email}>
  <button id="go">Continue</button>
</form>"#;

/// What the app's `main` builds: the UI (and its waker, assets, state).
fn sign_in(_platform: &mut rf_platform::Platform) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("email", "");
    let root = ui.load_markup(SIGN_IN).unwrap();
    ui.set_root(root).unwrap();
    ui
}

#[test]
fn the_email_step_on_an_iphone() {
    // an iPhone: 393 x 852 at 3x, the safe area, touch, the keyboard on the screen
    let mut phone = AppDriver::open(Device::iphone(), sign_in);
    phone.tap(id("email"));
    assert!(phone.keyboard_shown());
    // iOS sends each key from its own hidden field, as Event::Autofill
    phone.type_text("ada@example.com");
    assert_eq!(phone.ui().data("email").and_then(|v| v.as_str().map(str::to_string)).as_deref(), Some("ada@example.com"));
    phone.tap(id("go"));
    // what AppWindow::event returned: what the app's loop must handle
    phone.expect_action("signin.send");
}
// endregion: phone

// region: clock
/// The app: a value that comes over rf-net after a tap.
struct Scores {
    ui: Ui,
    client: rf_net::Client,
    exec: rf_net::UiExecutor<String>,
}

impl WindowUi for Scores {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

#[test]
fn the_score_comes_after_its_request() {
    let server = rf_net::MockTransport::new();
    server.on("GET", "/score", |_| rf_net::MockResponse::text("42"));
    let mut phone = AppDriver::open(Device::android(), |platform| {
        let waker = platform.waker();
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="flex-direction: column"><box id="load" on-click="load" style="height: 48"/><text>{score}</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        Scores { ui, client: rf_net::Client::with_transport(server.clone()), exec: rf_net::UiExecutor::new(move || waker.wake()) }
    });
    // what the app's loop does with an action, and in every turn
    phone.on_action(|app, a| {
        if &*a.name == "load" {
            let fetch = app.client.get("https://example.com/score");
            app.exec.spawn(async move { fetch.await.map(|r| r.text()).unwrap_or_default() });
        }
    });
    phone.on_turn(|app, _platform| {
        for score in app.exec.run() {
            app.ui.set_data("score", score);
        }
    });
    phone.set_latency(Duration::from_millis(300)); // each request takes 300 ms on the test clock
    phone.tap(id("load"));
    assert_eq!(phone.ui().data("score"), None); // not yet: no race, the request waits for the clock
    phone.wait_until(|p| p.ui().data("score").is_some(), Duration::from_secs(2));
    phone.settle(Duration::from_secs(2)); // nothing moves, loads or waits any more
}
// endregion: clock

#[test]
fn a_pending_state_needs_a_latency() {
    use rf_util::{CancelToken, promise::spawn_blocking};
    let mut phone = AppDriver::open(Device::iphone(), sign_in);
    // region: pending
    // the default latency is 0: held work runs at the next poll of the loop
    let mut fast = spawn_blocking(&CancelToken::new(), |_| 42);
    phone.run_frames(1);
    assert_eq!(fast.try_take(), Some(Ok(42))); // done: its pending state was never seen
    // to see a pending state (a spinner, a grey button), give the work a time first
    phone.set_latency(Duration::from_millis(300));
    let mut slow = spawn_blocking(&CancelToken::new(), |_| 42);
    phone.run(0.2);
    assert!(slow.try_take().is_none()); // still pending at 0.2 s
    phone.run(0.1);
    assert_eq!(slow.try_take(), Some(Ok(42)));
    // endregion: pending
}

#[test]
fn a_still_for_the_browser() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("guide-still");
    // region: still
    let mut phone = AppDriver::open(Device::iphone(), sign_in);
    // the same date, animations and loads in every run; the browser's shot uses the same date
    let still = Still { date: 1_748_857_260, animations: Animations::Finished, loaded: true };
    let picture = phone.save_still(dir.join("sign-in.png"), &still);
    assert_eq!((picture.width, picture.height), (393 * 3, 852 * 3));
    // endregion: still
}
