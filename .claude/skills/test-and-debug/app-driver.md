# Test an app as a phone runs it

`TestApp` skips `AppWindow::event`. So a bug in the path between the system and the `Ui` passes a `TestApp` test and fails on the phone. Examples: autofill, paste, the keyboard on the screen, a pan that a scroller does not take. Test an app with `rf_app::testing::AppDriver` (rf-app's feature `test-driver`). It runs the app's `WindowUi` in an `AppWindow`, as `main` does:

```rust
// from: crates/rf-app/tests/guide_driver.rs#phone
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
```

- `Device::iphone()`, `Device::android()`, `Device::desktop()`: the size and scale, the safe area, the display's rate, touch, the keyboard on the screen and how keys come (iOS: `Event::Autofill` from the system's field; Android: composed words).
- `tap`, `long_press`, `pan`, `flick`, `type_text`, `press`, `autofill`, `paste`, `to_background`, `to_foreground`, `set_online`, `set_safe_area`.
- `on_turn` and `on_action`: what the app's `main` does in each turn and with the actions that the window returns. Give them the same code as `main`.

**Never sleep and never race a thread in a test.** The driver's clock drives the display, the UI, the date and the app's background work. rf-net's requests, `spawn_blocking`, loads over HTTP and rf-store's saves wait on the test clock and run on the test's thread at their time (`set_latency` sets how long they take). The default latency is 0: a held job runs at the next poll, so a test that checks a pending state (a spinner, a grey button) calls `set_latency` first. See the example in "Waiting on the test clock" of [testing.md](../../../docs/guide/testing.md#waiting-on-the-test-clock). Wait with `wait_until(cond, budget)` or `settle(budget)`, never with `std::thread::sleep`. An app with a timer that always waits (a clock that ticks each second) never settles: use `settle_within(horizon, budget)`, which leaves out timers further away than `horizon`:

```rust
// from: crates/rf-app/tests/guide_driver.rs#clock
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
```

An app that starts its own threads (`std::thread::spawn`) races its tests: give that work to `rf_util::promise::spawn_blocking` instead. `RF_DRIVER_LOG=1` prints why the loop turns. See "Test the app as a phone runs it" in [testing.md](../../../docs/guide/testing.md#test-the-app-as-a-phone-runs-it).
