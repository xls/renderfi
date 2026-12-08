//! The test driver (`rf_app::testing::AppDriver`): an app in its real
//! window path on the headless platform, as a phone runs it, on a test
//! clock. These tests check the driver itself: the paths that only a
//! window has (autofill, paste, the keyboard on the screen, the safe
//! area, the app's life), the gestures, the clock and the background
//! work, and pictures that are the same in every run.

use renderfi::{Action, Input, Ui};
use rf_app::WindowUi;
use rf_app::testing::{AppDriver, Device, Still};
use rf_testkit::{css, id};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

fn ui_of(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui
}

const SIGN_IN: &str = r#"<link rel="preset" href="html">
<div>
  <form id="login">
    <input id="email" autocomplete="email" on-change="email.typed">
    <input id="name" on-change="name.typed">
  </form>
  <div id="away" style="height: 200px"></div>
</div>"#;

// region: stage
/// An app whose input code handles its own actions, as many apps do: what
/// `AppWindow::event` returns is only what it did not take, and the
/// app's loop drops that.
struct Stage {
    ui: Ui,
    seen: Vec<String>,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        for a in self.ui.input(input) {
            self.seen.push(a.name.to_string());
        }
        Vec::new()
    }
}

/// The class of a bug that only a phone showed: on iOS the keys of a
/// field that the system can fill in come as `Event::Autofill` from the
/// system's hidden text field. Here they go through the window path as on
/// the phone, and the app's own input code sees the field's action.
#[test]
fn keys_from_the_systems_field_reach_the_apps_input_code() {
    let mut phone = AppDriver::open(Device::iphone(), |_| Stage { ui: ui_of(SIGN_IN), seen: Vec::new() });
    phone.tap(id("email"));
    assert!(phone.keyboard_shown(), "the keyboard comes up for the field");
    phone.type_text("ada@example.com");
    assert_eq!(phone.field_text(&id("email")).as_deref(), Some("ada@example.com"));
    assert!(phone.app().seen.iter().any(|a| a == "email.typed"), "the app's input code saw no key: {:?}", phone.app().seen);
    // (the app took its actions: the window returned none to the loop)
    assert!(phone.actions().is_empty());
}
// endregion: stage

/// The same keys with an app whose loop handles what `AppWindow::event`
/// returns (`on_action`): a loop that forgot to (the driver's default)
/// still shows the action in `actions()`, so a test sees what it lost.
#[test]
fn what_the_window_returns_goes_to_the_loop() {
    let mut phone = AppDriver::open(Device::iphone(), |_| ui_of(SIGN_IN));
    let handled = Rc::new(RefCell::new(Vec::new()));
    let h = handled.clone();
    phone.on_action(move |_ui, a| h.borrow_mut().push(a.name.to_string()));
    phone.tap(id("email"));
    phone.type_text("ab");
    assert!(handled.borrow().iter().any(|a| a == "email.typed"), "{:?}", handled.borrow());
    phone.expect_action("email.typed");
    // a saved address that the system fills in comes the same way
    phone.take_actions();
    phone.autofill(&id("email"), "grace@example.com");
    assert_eq!(phone.field_text(&id("email")).as_deref(), Some("grace@example.com"));
    phone.expect_action("email.typed");
}

#[test]
fn a_paste_goes_through_the_windows_clipboard() {
    let mut app = AppDriver::open(Device::desktop().with_size(400, 300), |_| ui_of(SIGN_IN));
    app.tap(id("name"));
    app.paste("Grace Hopper");
    assert_eq!(app.field_text(&id("name")).as_deref(), Some("Grace Hopper"), "pasted once");
    app.expect_action("name.typed");
}

#[test]
fn android_composes_words() {
    let mut phone = AppDriver::open(Device::android(), |_| ui_of(SIGN_IN));
    phone.tap(id("name"));
    phone.type_text("hi there");
    assert_eq!(phone.field_text(&id("name")).as_deref(), Some("hi there"));
}

#[test]
fn desktop_keys() {
    let mut app = AppDriver::open(Device::desktop(), |_| ui_of(SIGN_IN));
    app.tap(id("name"));
    app.type_text("abc");
    app.press("Backspace");
    assert_eq!(app.field_text(&id("name")).as_deref(), Some("ab"));
    assert!(!app.keyboard_shown(), "a desktop has no keyboard on the screen");
}

const PHONE_PAGE: &str = r#"<link rel="preset" href="html">
<div style="display: flex; flex-direction: column">
  <div id="top" style="height: env(safe-area-inset-top)"></div>
  <input id="field">
  <div id="state" class={(env.visible ? "shown" : "hidden") + " " + (env.online ? "online" : "offline")}>state</div>
  <div id="kb" style="height: env(keyboard-inset-height, 0px)"></div>
</div>"#;

#[test]
fn the_safe_area_and_the_keyboard_reach_css() {
    let mut phone = AppDriver::open(Device::iphone(), |_| ui_of(PHONE_PAGE));
    assert_eq!(phone.rect(&id("top")).height, 59.0);
    assert_eq!(phone.rect(&id("kb")).height, 0.0);
    phone.tap(id("field"));
    // the keyboard slides in for 0.25 s
    phone.run(0.5);
    assert!(phone.keyboard_shown());
    assert_eq!(phone.rect(&id("kb")).height, 336.0);
    // a tap outside the field ends the editing
    phone.tap(id("state"));
    phone.run(0.5);
    assert!(!phone.keyboard_shown(), "the keyboard goes with the focus");
    assert_eq!(phone.rect(&id("kb")).height, 0.0);
    phone.set_safe_area([0.0, 47.0, 21.0, 47.0]);
    assert_eq!(phone.rect(&id("top")).height, 0.0);
}

#[test]
fn background_foreground_offline_online() {
    let mut phone = AppDriver::open(Device::iphone(), |_| ui_of(PHONE_PAGE));
    let state = |p: &AppDriver| {
        let n = p.node(&id("state"));
        ["shown", "hidden", "online", "offline"].into_iter().filter(|c| p.ui().has_class(n, c)).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(state(&phone), "shown online");
    phone.to_background();
    assert!(!phone.win.is_shown());
    assert_eq!(state(&phone), "hidden online");
    phone.set_online(false);
    assert_eq!(state(&phone), "hidden offline");
    phone.to_foreground();
    phone.set_online(true);
    assert_eq!(state(&phone), "shown online");
}

/// A list of 60 rows of 60 px in a scroller of 400 px, and a box that
/// takes a long press.
fn list_ui() -> Ui {
    let rows = r#"<box style="height: 60; flex-shrink: 0">row</box>"#.repeat(60);
    ui_of(&format!(
        r#"<box style="flex-direction: column; width: 300; height: 600">
  <box id="list" style="overflow: scroll; height: 400; width: 300; flex-direction: column">{rows}</box>
  <box id="lp" on-long-press="held" on-click="tapped" style="height: 60; width: 300"/>
</box>"#
    ))
}

#[test]
fn a_flick_flings_and_a_pan_does_not() {
    let mut phone = AppDriver::open(Device::iphone(), |_| list_ui());
    let list = phone.node(&id("list"));
    phone.pan(id("list"), (0.0, -150.0), 0.5);
    let after_pan = phone.ui().scroll_offset(list).1;
    phone.run(1.0);
    let rest = phone.ui().scroll_offset(list).1;
    assert!((after_pan - rest).abs() < 2.0, "a pan that stops before the lift does not fling: {after_pan} then {rest}");
    assert!(rest > 100.0, "the pan scrolled {rest}");
    phone.flick(id("list"), (0.0, -150.0), 2500.0);
    let at_lift = phone.ui().scroll_offset(list).1;
    phone.run(1.5);
    let flung = phone.ui().scroll_offset(list).1;
    assert!(flung > at_lift + 100.0, "a flick goes on after the lift: {at_lift} then {flung}");
}

#[test]
fn a_long_press_fires_on_the_test_clock() {
    let mut phone = AppDriver::open(Device::iphone(), |_| list_ui());
    // held for 0.3 s: a tap
    phone.long_press(id("lp"), 0.3);
    phone.expect_action("tapped");
    assert!(phone.actions().iter().all(|a| &*a.name != "held"));
    phone.take_actions();
    // held for 0.8 s: a long press, and no tap
    phone.long_press(id("lp"), 0.8);
    phone.expect_action("held");
    assert!(phone.actions().iter().all(|a| &*a.name != "tapped"));
}

/// A finger held still while the long press's timer waits: the loop
/// sleeps until the timer, as on a phone, where a loop that turned every
/// few microseconds burned the battery. (It did: a timer due just after
/// the next frame's time made the loop's timeout ~20 us, again and again,
/// with an update each turn, until the time got there.)
#[test]
fn a_pending_timer_does_not_spin_the_loop() {
    let mut phone = AppDriver::open(Device::iphone(), |_| list_ui());
    phone.run(0.5);
    let at = phone.rect(&id("lp"));
    let (x, y) = (at.x + 10.0, at.y + 10.0);
    let window = phone.id();
    let finger = |phase| rf_platform::Event::Pointer { window, x, y, phase, kind: rf_platform::PointerKind::Touch, id: 9, button: rf_platform::MouseButton::Left, mods: Default::default() };
    let before = phone.turns();
    phone.send(finger(rf_platform::PointerPhase::Down));
    phone.run(0.8);
    let held = phone.turns() - before;
    phone.send(finger(rf_platform::PointerPhase::Up));
    phone.expect_action("held");
    // the press, a few frames of its look, the timer: a small number, not one per microsecond
    assert!(held <= 12, "{held} turns of the loop while the finger was held");
}

// region: fetch
/// An app that loads a value over rf-net when a button is tapped.
struct Loader {
    ui: Ui,
    client: rf_net::Client,
    exec: rf_net::UiExecutor<String>,
}

impl WindowUi for Loader {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

#[test]
fn a_fetch_comes_on_the_test_clock() {
    let server = rf_net::MockTransport::new();
    let test_thread = std::thread::current().id();
    server.on("GET", "/score", move |_| {
        // held work runs on the test's own thread: no race
        assert_eq!(std::thread::current().id(), test_thread);
        rf_net::MockResponse::text("42")
    });
    let mut phone = AppDriver::open(Device::iphone(), |platform| {
        let waker = platform.waker();
        Loader {
            ui: ui_of(r#"<box style="flex-direction: column"><box id="load" on-click="load" style="height: 60"/><text id="score">{score}</text></box>"#),
            client: rf_net::Client::with_transport(server.clone()),
            exec: rf_net::UiExecutor::new(move || waker.wake()),
        }
    });
    // what main does: an action starts the request, each turn takes the answers
    phone.on_action(|app, a| {
        if &*a.name == "load" {
            let fetch = app.client.get("https://example.com/score");
            app.exec.spawn(async move { fetch.await.map(|r| r.text()).unwrap_or_default() });
        }
    });
    phone.on_turn(|app, _| {
        for score in app.exec.run() {
            app.ui.set_data("score", score);
        }
    });
    phone.set_latency(Duration::from_millis(300)); // the request takes 300 ms
    let score = |p: &AppDriver<Loader>| p.ui().data("score").and_then(|v| v.as_str().map(str::to_string));
    phone.tap(id("load"));
    assert_eq!(score(&phone), None, "not before its time");
    assert_eq!(phone.background_pending(), 1);
    let took = phone.wait_until(|p| score(p).is_some(), Duration::from_secs(2));
    assert_eq!(score(&phone).as_deref(), Some("42"));
    // tapped at a known time, so the answer comes at a known time
    assert!(took < Duration::from_millis(300), "{took:?}");
    assert_eq!(phone.background_pending(), 0);
}
// endregion: fetch

const MOVING: &str = r#"<box style="flex-direction: column; padding: 10; gap: 10; background-color: #202428; width: 200; height: 120">
  <style>
    @keyframes pulse { from { opacity: 0.1 } to { opacity: 1 } }
    .spin { width: 60; height: 20; background-color: #ff8800; animation: pulse 1s infinite alternate }
  </style>
  <box class="spin"/>
  <text id="date" style="color: #ffffff">{date}</text>
</box>"#;

fn moving(platform: &mut rf_platform::Platform) -> Ui {
    let _ = platform;
    ui_of(MOVING)
}

/// The date the app shows, from `rf_util::time::unix_time` (the test clock's).
fn show_date(ui: &mut Ui, _: &mut rf_platform::Platform) {
    ui.set_data("date", rf_util::time::unix_time().as_secs().to_string());
}

#[test]
fn a_still_is_the_same_in_every_run() {
    let still = Still { animations: rf_app::testing::Animations::At(1.25), ..Still::default() };
    let shot = || {
        let mut app = AppDriver::open(Device::desktop().with_size(220, 140), moving);
        app.on_turn(show_date);
        let pic = app.still(&still);
        let date = app.ui().data("date").and_then(|v| v.as_str().map(str::to_string));
        (pic, date, app.now())
    };
    let (a, date, now) = shot();
    let (b, _, _) = shot();
    assert_eq!(a, b, "two runs give the same picture");
    assert!(now >= Duration::from_millis(1250) && now < Duration::from_millis(1300), "{now:?}");
    // the date on the screen is the still's, plus the time on the clock
    let shown: u64 = date.unwrap().parse().unwrap();
    assert!((rf_app::testing::DEFAULT_DATE..=rf_app::testing::DEFAULT_DATE + 2).contains(&shown), "{shown}");
    // another time of the animation is another picture
    let mut app = AppDriver::open(Device::desktop().with_size(220, 140), moving);
    let c = app.still(&Still { animations: rf_app::testing::Animations::At(1.75), ..Still::default() });
    assert_ne!(a, c);
    assert_eq!(css(".spin").resolve(app.ui()).len(), 1);
}

/// An app with a timer that repeats each second (a clock on the screen).
struct Ticker {
    ui: Ui,
    /// When the next tick is due, on the UI clock.
    next: f64,
    ticks: u32,
}

impl WindowUi for Ticker {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn timeout(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64((self.next - self.ui.now()).max(0.0)))
    }
}

fn ticker() -> AppDriver<Ticker> {
    let mut app = AppDriver::open(Device::desktop().with_size(200, 100), |_| Ticker {
        ui: ui_of(r#"<box id="fade" style="width: 100; height: 40; background-color: #ff8800; transition: opacity 300ms linear"/>"#),
        next: 1.0,
        ticks: 0,
    });
    app.on_turn(|t, _| {
        while t.ui.now() >= t.next {
            t.ticks += 1;
            t.next += 1.0;
        }
    });
    app
}

#[test]
#[should_panic(expected = "for a timer")]
fn settle_waits_for_every_timer() {
    ticker().settle(Duration::from_secs(3));
}

#[test]
fn settle_within_leaves_a_repeating_timer_out() {
    let mut app = ticker();
    let fade = app.node(&id("fade"));
    app.run(1.2);
    let ticks = app.app().ticks;
    assert_eq!(ticks, 1, "the timer ticks on the test clock");
    // a fade of 0.3 s: settle_within still waits for it, not for the next tick
    app.ui_mut().set(fade, "opacity", 0.0).unwrap();
    // (a change from outside the loop: the app asks the window for a frame)
    let window = app.id();
    app.send(rf_platform::Event::RedrawRequested { window });
    let took = app.settle_within(Duration::from_millis(500), Duration::from_secs(3));
    assert!(took >= Duration::from_millis(250), "the fade ran to its end: {took:?}");
    assert!(app.busy_within(Duration::from_millis(500)).is_empty());
    assert!(!app.busy().is_empty(), "the timer still waits");
    assert!(app.app().ticks <= ticks + 1);
    assert_eq!(app.ui().computed(fade, "opacity"), Some(0.0.into()));
}
