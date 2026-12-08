//! [`AppDriver`]: test an app through the path a phone or a desktop runs,
//! with no window.
//!
//! `rf-testkit`'s `TestApp` gives input straight to the `Ui`. That is fast
//! and fine for markup and widgets, but it skips what sits between the
//! system and the `Ui` in a real app: [`AppWindow::event`] and its
//! clipboard, autofill and drag paths, the frame clock, the keyboard on
//! the screen, the safe area, the app going to the background. A bug there
//! (an action that only the window path makes, a pan that a scroller does
//! not take, a field that moves twice for the keyboard) passes every
//! `TestApp` test and shows only on a phone.
//!
//! An `AppDriver` runs the real path on the headless platform:
//!
//! - the app's [`WindowUi`] sits in an [`AppWindow`], as in its `main`;
//!   events are injected into the platform and go through
//!   [`AppWindow::event`]; [`AppWindow::draw`] makes the frames when the
//!   [`FrameClock`](crate::FrameClock) lets it;
//! - a [`Device`] gives the size, the scale, the safe area, the display's
//!   rate, touch or a mouse, the keyboard on the screen and the way keys
//!   reach the app: [`Device::iphone`], [`Device::android`],
//!   [`Device::desktop`];
//! - time is a test clock: the display's frames, the UI's clock, the date
//!   ([`rf_util::time::unix_time`]) and the app's background work
//!   ([`rf_util::background`]: rf-net's requests, `spawn_blocking`, loads
//!   over HTTP, rf-store's saves) all move only when the test moves it,
//!   and the loop turns only when the real one would: for an event, the
//!   end of its timeout, or a wake-up. Nothing sleeps and nothing races.
//!
//! ```
//! use rf_app::testing::{AppDriver, Device};
//! use std::time::Duration;
//!
//! let mut phone = AppDriver::open(Device::iphone(), |_platform| {
//!     let mut ui = renderfi::Ui::with_threads(1);
//!     let root = ui.load_markup(r#"<box id="go" on-click="go" style="width: 100; height: 40"/>"#).unwrap();
//!     ui.set_root(root).unwrap();
//!     ui
//! });
//! phone.tap(rf_testkit::id("go"));
//! phone.expect_action("go");
//! phone.wait_until(|p| p.now() >= Duration::from_secs(1), Duration::from_secs(2));
//! ```
//!
//! The crate feature `test-driver` turns this module on (it uses
//! rf-testkit's locators). Put it in `[dev-dependencies]`.

use crate::{AppOptions, AppWindow, WindowUi};
use renderfi::{Action, EditCommand, NodeId, Rect, Ui};
use rf_platform as pf;
use rf_testkit::{Locator, Need, Target, aim, overview, scroll_into_view};
use rf_util::background::Hold;
use std::time::Duration;

/// 2025-06-02 09:41 UTC: the date of the test clock unless a test sets
/// another ([`AppDriver::set_date`]), in seconds since 1970.
pub const DEFAULT_DATE: u64 = 1_748_857_260;

/// How long a wait gives up after, when a test names no budget.
pub const DEFAULT_BUDGET: Duration = Duration::from_secs(5);

/// How the keys of the keyboard reach the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
    /// A key's text comes as `Event::Text` (desktops, a hardware keyboard).
    Keys,
    /// iOS: a field of a form that the system can fill in (a field with
    /// an `autocomplete` name) is edited in the system's own hidden text
    /// field, and each key comes as `Event::Autofill` with the field's
    /// whole text and the caret. Other fields get `Event::Text`.
    SystemField,
    /// Android: the keyboard composes each word (`Event::ImePreedit`)
    /// and commits it (`Event::Text`) at a space and at the end.
    Composing,
}

/// The keyboard on a phone's screen: it comes up while a text field is
/// edited and covers the bottom of the window (`env(keyboard-inset-*)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenKeyboard {
    /// Logical pixels, from the bottom edge.
    pub height: f32,
    /// How it slides: seconds and a cubic Bezier (x1, y1, x2, y2), as the
    /// system says it (`Window::keyboard_slide`).
    pub slide: (f32, [f32; 4]),
}

/// A device to test on: what the window system of a phone or a desktop
/// gives an app.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: &'static str,
    /// The window in logical pixels.
    pub size: (u32, u32),
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// Top, right, bottom, left (`env(safe-area-inset-*)`).
    pub safe_area: [f32; 4],
    /// One frame of the display.
    pub frame: Duration,
    /// A finger, not a mouse: [`AppDriver::tap`] and the gestures touch.
    pub touch: bool,
    /// The keyboard on the screen; `None`: a hardware keyboard.
    pub keyboard: Option<ScreenKeyboard>,
    pub typing: Typing,
    /// The scrolling pulls past the edges and bounces (iOS, macOS).
    pub rubber_band: bool,
}

impl Device {
    /// A desktop window of 1024 x 768 at scale 1, a 60 Hz display, a
    /// mouse and a hardware keyboard.
    pub fn desktop() -> Device {
        Device {
            name: "desktop",
            size: (1024, 768),
            scale: 1.0,
            safe_area: [0.0; 4],
            frame: Duration::from_micros(16_667),
            touch: false,
            keyboard: None,
            typing: Typing::Keys,
            rubber_band: false,
        }
    }

    /// An iPhone (15 Pro): 393 x 852 points at scale 3, the Dynamic Island
    /// and the home bar as safe area, a 120 Hz display, touch, the system's
    /// hidden text field for fields it can fill in, a keyboard of 336
    /// points that slides in for 0.25 s, the rubber band of iOS.
    pub fn iphone() -> Device {
        Device {
            name: "iPhone",
            size: (393, 852),
            scale: 3.0,
            safe_area: [59.0, 0.0, 34.0, 0.0],
            frame: Duration::from_micros(8_333),
            touch: true,
            keyboard: Some(ScreenKeyboard { height: 336.0, slide: (0.25, [0.17, 0.59, 0.4, 0.77]) }),
            typing: Typing::SystemField,
            rubber_band: true,
        }
    }

    /// An Android phone (Pixel 7): 412 x 915 dp at scale 2.625, the status
    /// bar and the gesture bar as safe area, a 60 Hz display, touch, a
    /// keyboard of 296 dp that slides in for 0.285 s and composes words.
    pub fn android() -> Device {
        Device {
            name: "Android",
            size: (412, 915),
            scale: 2.625,
            safe_area: [24.0, 0.0, 24.0, 0.0],
            frame: Duration::from_micros(16_667),
            touch: true,
            keyboard: Some(ScreenKeyboard { height: 296.0, slide: (0.285, [0.2, 0.0, 0.0, 1.0]) }),
            typing: Typing::Composing,
            rubber_band: false,
        }
    }

    /// The same device at another size (logical pixels).
    pub fn with_size(mut self, width: u32, height: u32) -> Device {
        self.size = (width, height);
        self
    }
}

/// Where the app's background work runs in a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    /// On the test's clock, on the test's thread
    /// ([`rf_util::background::Hold`]): the default.
    Held,
    /// On worker threads, as in the app: for a test of the threads
    /// themselves.
    Threads,
}

/// How the animations look in a still picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Animations {
    /// Run the clock until no animation runs (an endless one stops where
    /// it is after 30 s on the clock).
    Finished,
    /// The clock at this time, in seconds since the app opened (a time
    /// already past is not gone back to).
    At(f64),
}

/// The one option for pictures that must be the same in every run, to
/// compare with the browser or with a golden: a fixed date, the
/// animations at a known point, every picture decoded and every font and
/// file loaded. See [`AppDriver::still`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Still {
    /// The date and time on the screen, in seconds since 1970 (UTC).
    pub date: u64,
    pub animations: Animations,
    /// Wait for every picture decode and every file (fonts, styles,
    /// pictures over HTTP).
    pub loaded: bool,
}

impl Default for Still {
    /// [`DEFAULT_DATE`], the animations finished, everything loaded.
    fn default() -> Still {
        Still { date: DEFAULT_DATE, animations: Animations::Finished, loaded: true }
    }
}

/// A picture of the window: `0xAARRGGBB` pixels, in device pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
}

type TurnHook<U> = Box<dyn FnMut(&mut U, &mut pf::Platform)>;
type ActionHook<U> = Box<dyn FnMut(&mut U, &Action)>;

/// An app in an [`AppWindow`] on the headless platform, driven like a
/// person drives a phone or a desktop. See the module text.
pub struct AppDriver<U: WindowUi = Ui> {
    // (the window before the platform: it is dropped first)
    pub win: AppWindow<U>,
    pub platform: pf::Platform,
    pub device: Device,
    hold: Option<Hold>,
    now: Duration,
    /// When the loop's timeout ends (`AppWindow::timeout`).
    deadline: Option<Duration>,
    /// The real time that stands for the clock's zero (the platform's
    /// virtual clock started then).
    start: rf_util::time::Instant,
    /// `Platform::wakes` at the last look.
    wakes: u64,
    /// The date at the clock's time `.1`.
    date: (Duration, Duration),
    keyboard_up: bool,
    finger: u32,
    /// The last text the test typed into a field of the system: the
    /// field's node, the text and the caret.
    typed: Option<(u64, String, usize)>,
    actions: Vec<Action>,
    on_turn: Option<TurnHook<U>>,
    on_action: Option<ActionHook<U>>,
    turns: u64,
}

impl<U: WindowUi> AppDriver<U> {
    /// Opens the app on `device`, with its background work on the test's
    /// clock ([`Background::Held`]). `make` builds what the window shows,
    /// as `main` does, with the platform at hand (for its waker:
    /// `platform.waker()`, `rf_app::wake_on_assets`). The work it starts
    /// is held already. Panics when this thread has a driver (or another
    /// `Hold`) already.
    pub fn open(device: Device, make: impl FnOnce(&mut pf::Platform) -> U) -> AppDriver<U> {
        AppDriver::open_with(device, Background::Held, make)
    }

    /// [`AppDriver::open`] with the background work where `background` says.
    pub fn open_with(device: Device, background: Background, make: impl FnOnce(&mut pf::Platform) -> U) -> AppDriver<U> {
        let hold = (background == Background::Held).then(Hold::new);
        let date = (Duration::from_secs(DEFAULT_DATE), Duration::ZERO);
        rf_util::time::set_test_unix_time(Some(date.0));
        let mut platform = pf::Platform::headless();
        let start = rf_util::time::Instant::now();
        platform.set_virtual_clock(device.frame);
        let mut ui = make(&mut platform);
        let ui_ref = ui.ui_mut();
        ui_ref.set_scroll_config(renderfi::ScrollConfig { rubber_band: device.rubber_band, ..ui_ref.scroll_config() });
        let desc = pf::WindowDesc { title: device.name.into(), width: device.size.0, height: device.size.1, ..Default::default() };
        let options = AppOptions { render_thread: false, ..AppOptions::default() };
        let win = AppWindow::open_with(&mut platform, &desc, ui, None, &options).expect("a headless window");
        let id = win.id();
        platform.inject(pf::Event::Resized { window: id, width: device.size.0, height: device.size.1, scale: device.scale });
        platform.inject_safe_area(id, device.safe_area);
        let wakes = platform.wakes();
        let mut d = AppDriver { win, platform, device, hold, now: Duration::ZERO, deadline: None, start, wakes, date, keyboard_up: false, finger: 0, typed: None, actions: Vec::new(), on_turn: None, on_action: None, turns: 0 };
        d.poll();
        d.run_frames(2);
        d
    }

    // ---- the app's own loop ------------------------------------------------

    /// What the app's loop does in every turn after the events, before the
    /// draw (src/main.rs's `app.poll(ui)`: the answers of workers, the
    /// app's timers). Give it what `main` does there.
    pub fn on_turn(&mut self, hook: impl FnMut(&mut U, &mut pf::Platform) + 'static) {
        self.on_turn = Some(Box::new(hook));
    }

    /// What the app's loop does with an action that [`AppWindow::event`]
    /// returned. Without it the actions are only kept for the test
    /// ([`AppDriver::actions`]), as a `main` that drops them would: an app
    /// whose [`WindowUi::input`] handles its actions needs none.
    pub fn on_action(&mut self, hook: impl FnMut(&mut U, &Action) + 'static) {
        self.on_action = Some(Box::new(hook));
    }

    // ---- the clock -----------------------------------------------------------

    /// The test clock: the time since the app opened.
    pub fn now(&self) -> Duration {
        self.now
    }

    /// Turns of the app's loop so far.
    pub fn turns(&self) -> u64 {
        self.turns
    }

    /// The date on the test clock ([`rf_util::time::unix_time`] gives it on
    /// this thread) is `seconds` since 1970 now, and goes on with the
    /// clock. At first it is [`DEFAULT_DATE`].
    pub fn set_date(&mut self, seconds: u64) {
        self.date = (Duration::from_secs(seconds), self.now);
        self.set_wall_clock();
    }

    fn set_wall_clock(&self) {
        rf_util::time::set_test_unix_time(Some(self.date.0 + self.now.saturating_sub(self.date.1)));
    }

    /// Each job of background work given from now on takes this long on
    /// the test clock (a request's round trip, a save). 0 at first: done
    /// at the next turn. Nothing with [`Background::Threads`].
    pub fn set_latency(&mut self, latency: Duration) {
        if let Some(h) = &self.hold {
            h.set_latency(latency);
        }
    }

    /// Background jobs that wait for their time.
    pub fn background_pending(&self) -> usize {
        self.hold.as_ref().map_or(0, Hold::pending)
    }

    /// Time goes on by `seconds`, the loop turning as the real one does.
    pub fn run(&mut self, seconds: f64) {
        self.run_for(Duration::from_secs_f64(seconds.max(0.0)));
    }

    /// Time goes on by `by`.
    pub fn run_for(&mut self, by: Duration) {
        let until = self.now + by;
        loop {
            self.poll();
            if self.now >= until {
                break;
            }
            let next = self.next_time(until);
            self.move_clock(next);
        }
    }

    /// `n` frames of the display.
    pub fn run_frames(&mut self, n: u32) {
        self.run_for(self.device.frame * n);
    }

    /// Moves the clock on until `cond` is true and returns how long that
    /// took on the clock. Each display frame, each background job that
    /// comes due and each timeout of the loop is a step, and `cond` is
    /// asked after each. Fails after `budget` on the clock with what was
    /// still busy and the tree. While pictures decode (on real threads)
    /// the clock waits for them, for at most 30 s of real time.
    #[track_caller]
    pub fn wait_until(&mut self, mut cond: impl FnMut(&Self) -> bool, budget: Duration) -> Duration {
        let start = self.now;
        let real = rf_util::time::Instant::now();
        loop {
            self.poll();
            if cond(self) {
                return self.now - start;
            }
            if self.now - start >= budget || real.elapsed() > Duration::from_secs(30) {
                panic!("wait_until: not true after {:.3} s on the clock ({})\n{}", (self.now - start).as_secs_f64(), self.busy().join(", "), overview(self.ui(), 40));
            }
            if self.decoding() {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            let next = self.next_time(start + budget);
            self.move_clock(next);
        }
    }

    /// Runs until nothing moves: no animation, no picture or file loading,
    /// no background work, no timeout of the loop. Fails after `budget`.
    /// Returns how long it took on the clock.
    ///
    /// This is strict: an app with a timer that always waits (a clock on
    /// the screen that ticks each second, a poll of a server) never gets
    /// there. Use [`AppDriver::settle_within`] for such an app.
    #[track_caller]
    pub fn settle(&mut self, budget: Duration) -> Duration {
        self.wait_until(|d| d.busy().is_empty(), budget)
    }

    /// [`AppDriver::settle`] that leaves out timers of the loop further
    /// away than `horizon`: it runs until nothing is left to do now, while
    /// a timer that repeats (each second, each minute) still waits.
    /// Everything else counts as in `settle`: animations, loads,
    /// background work, and timers within `horizon`. Pick a `horizon`
    /// shorter than the period of the app's timers and longer than its
    /// short waits (a tooltip's delay, a long press): 0.5 s for a timer
    /// of a second.
    #[track_caller]
    pub fn settle_within(&mut self, horizon: Duration, budget: Duration) -> Duration {
        self.wait_until(|d| d.busy_within(horizon).is_empty(), budget)
    }

    /// What keeps the app from being at rest, in words (empty: at rest).
    pub fn busy(&self) -> Vec<String> {
        self.busy_until(None)
    }

    /// [`AppDriver::busy`] without the timers of the loop that are further
    /// away than `horizon`.
    pub fn busy_within(&self, horizon: Duration) -> Vec<String> {
        self.busy_until(Some(horizon))
    }

    fn busy_until(&self, horizon: Option<Duration>) -> Vec<String> {
        let ui = self.ui();
        let mut out = Vec::new();
        if ui.is_animating() {
            out.push("an animation runs".into());
        }
        if ui.images_loading() > 0 {
            out.push(format!("{} pictures decode", ui.images_loading()));
        }
        if ui.assets_pending() > 0 {
            out.push(format!("{} files load", ui.assets_pending()));
        }
        if self.background_pending() > 0 {
            out.push(format!("{} background jobs wait", self.background_pending()));
        }
        if let Some(t) = self.win.timeout().filter(|t| horizon.is_none_or(|h| *t <= h)) {
            out.push(format!("the loop waits {:.3} s for a timer", t.as_secs_f64()));
        }
        out
    }

    /// Pictures decode on real threads and no held work is due before.
    fn decoding(&self) -> bool {
        self.ui().images_loading() > 0 && self.hold.as_ref().and_then(Hold::next_due).is_none_or(|d| d <= self.now)
    }

    /// The next time something can happen, at most `until`: a display
    /// frame, the end of the loop's timeout, a background job.
    fn next_time(&self, until: Duration) -> Duration {
        let frame = self.device.frame.as_nanos().max(1);
        let next_frame = Duration::from_nanos(((self.now.as_nanos() / frame + 1) * frame) as u64);
        let mut next = until.min(next_frame);
        for t in [self.deadline, self.hold.as_ref().and_then(Hold::next_due)].into_iter().flatten() {
            if t > self.now {
                next = next.min(t);
            }
        }
        next.max(self.now)
    }

    fn move_clock(&mut self, to: Duration) {
        if to > self.now {
            self.platform.advance_clock(to - self.now);
            self.now = to;
        }
    }

    /// The loop at the time now: the background work that is due, then a
    /// turn for each reason the real loop has (events, a wake, the end of
    /// its timeout), until there is none.
    fn poll(&mut self) {
        self.set_wall_clock();
        // The UI's clock and the frame clock read the test clock, as a
        // real app's read the real one: input between frames comes at its
        // own time (a finger that rests before it lifts does not fling).
        let t = self.now.as_secs_f64();
        if self.ui().now() < t {
            self.ui_mut().set_time(t);
        }
        self.win.clock.set_time(Some(self.start + self.now));
        for _ in 0..64 {
            if let Some(h) = &self.hold {
                h.set_now(self.now);
                h.run_due();
            }
            let events = self.platform.wait_events(Some(Duration::ZERO));
            let wakes = self.platform.wakes();
            let woken = wakes != self.wakes;
            self.wakes = wakes;
            let due = self.deadline.is_some_and(|d| self.now >= d);
            if events.is_empty() && !woken && !due {
                return;
            }
            // `RF_DRIVER_LOG=1`: why the loop turns
            if rf_util::env::on("RF_DRIVER_LOG") {
                eprintln!(
                    "turn at {:.6} s: {} events, woken {woken}, timeout due {due} (UI clock {:.6} s, UI timer in {:?} s, frame clock timer {:?})",
                    self.now.as_secs_f64(),
                    events.len(),
                    self.ui().now(),
                    self.ui().next_frame_in(),
                    self.win.clock.timeout()
                );
            }
            self.turn(events);
        }
    }

    /// One turn of an app's loop: the events through the window, the
    /// app's own work, the draw.
    fn turn(&mut self, events: Vec<pf::Event>) {
        self.turns += 1;
        for e in &events {
            let out = self.win.event(e);
            self.take(out);
        }
        if let Some(hook) = &mut self.on_turn {
            hook(&mut self.win.ui, &mut self.platform);
        }
        self.win.draw();
        self.follow_keyboard();
        self.deadline = self.win.timeout().map(|t| self.now + t);
    }

    fn take(&mut self, actions: Vec<Action>) {
        for a in actions {
            if let Some(hook) = &mut self.on_action {
                hook(&mut self.win.ui, &a);
            }
            self.actions.push(a);
        }
    }

    /// Queues an event as the system would and lets the loop take it.
    pub fn send(&mut self, event: pf::Event) {
        self.platform.inject(event);
        self.poll();
    }

    // ---- what the app shows ------------------------------------------------

    pub fn ui(&self) -> &Ui {
        self.win.ui.ui()
    }

    pub fn ui_mut(&mut self) -> &mut Ui {
        self.win.ui.ui_mut()
    }

    /// What the window shows (the app's `WindowUi`).
    pub fn app(&self) -> &U {
        &self.win.ui
    }

    pub fn app_mut(&mut self) -> &mut U {
        &mut self.win.ui
    }

    pub fn id(&self) -> pf::WindowId {
        self.win.id()
    }

    /// The actions that [`AppWindow::event`] returned (and the edit menu's)
    /// since the last [`AppDriver::take_actions`].
    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// The first action called `name` that the window returned; fails with
    /// the list when there is none.
    #[track_caller]
    pub fn expect_action(&self, name: &str) -> Action {
        self.actions.iter().find(|a| &*a.name == name).cloned().unwrap_or_else(|| panic!("expected the action {name:?}, got {:?}", self.actions.iter().map(|a| format!("{}/{}", a.name, a.event)).collect::<Vec<_>>()))
    }

    /// The nodes `loc` finds now.
    pub fn count(&self, loc: &Locator) -> usize {
        loc.resolve(self.ui()).len()
    }

    /// The one node `loc` finds; fails when it finds none or several.
    #[track_caller]
    pub fn node(&self, loc: &Locator) -> NodeId {
        let all = loc.resolve(self.ui());
        match all.len() {
            1 => all[0].node,
            n => panic!("{loc}: found {n} elements, want one\n{}", overview(self.ui(), 60)),
        }
    }

    pub fn is_visible(&self, loc: &Locator) -> bool {
        loc.resolve(self.ui()).iter().any(|f| rf_testkit::is_visible(self.ui(), f))
    }

    /// Where the node is on the screen (after scrolling and transforms).
    #[track_caller]
    pub fn rect(&self, loc: &Locator) -> Rect {
        let n = self.node(loc);
        self.ui().screen_rect(n).unwrap_or_else(|| panic!("{loc} has no box"))
    }

    /// The text of a field (its `text` property), else `None`.
    #[track_caller]
    pub fn field_text(&self, loc: &Locator) -> Option<String> {
        let n = self.node(loc);
        self.ui().get(n, "text").ok().and_then(|v| v.as_str().map(str::to_string))
    }

    // ---- pointer and touch -----------------------------------------------

    /// The point an action aims at, in window units: an element's centre
    /// (or its offset), after the checks of a person (shown, enabled, not
    /// covered), times the window's zoom ([`AppWindow::set_zoom`]). A
    /// `Target::Point` is in window units already.
    #[track_caller]
    fn point(&mut self, target: Target, need: Need, what: &str) -> (f32, f32) {
        let loc = match target {
            Target::Point(x, y) => return (x, y),
            Target::Locator(l) => l,
        };
        let found = loc.resolve(self.ui());
        let Some(mut f) = found.first().copied().filter(|_| found.len() == 1) else {
            panic!("{what} {loc}: found {} elements, want one\n{}", found.len(), overview(self.ui(), 60));
        };
        if !rf_testkit::is_visible(self.ui(), &f) && scroll_into_view(self.ui_mut(), &f) {
            self.win.force = true;
            self.run_frames(1);
            f = loc.resolve(self.ui())[0];
        }
        let (x, y) = aim(self.ui(), &f, loc.point_offset(), need).unwrap_or_else(|why| panic!("{what} {loc}: {why}\n{}", rf_testkit::excerpt(self.ui(), f.node)));
        self.win.to_window(x, y)
    }

    fn mods() -> pf::Modifiers {
        pf::Modifiers::default()
    }

    fn touch(&mut self, phase: pf::PointerPhase, (x, y): (f32, f32)) {
        let window = self.id();
        let id = self.finger;
        self.send(pf::Event::Pointer { window, x, y, phase, kind: pf::PointerKind::Touch, id, button: pf::MouseButton::Left, mods: Self::mods() });
    }

    fn finger_down(&mut self, at: (f32, f32)) {
        self.finger += 1;
        self.touch(pf::PointerPhase::Down, at);
    }

    fn mouse(&mut self, (x, y): (f32, f32), pressed: Option<bool>) {
        let window = self.id();
        match pressed {
            None => self.send(pf::Event::PointerMoved { window, x, y }),
            Some(pressed) => self.send(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: Self::mods() }),
        }
    }

    /// A tap with a finger on a touch device (down, 60 ms, up), else a
    /// click with the mouse. Then the frames of 0.1 s run.
    #[track_caller]
    pub fn tap(&mut self, target: impl Into<Target>) {
        let at = self.point(target.into(), Need::Act, "tap");
        if self.device.touch {
            self.finger_down(at);
            self.run(0.06);
            self.touch(pf::PointerPhase::Up, at);
        } else {
            self.mouse(at, None);
            self.mouse(at, Some(true));
            self.run(0.06);
            self.mouse(at, Some(false));
        }
        self.run(0.1);
    }

    /// A click with the mouse, on any device.
    #[track_caller]
    pub fn click(&mut self, target: impl Into<Target>) {
        let at = self.point(target.into(), Need::Act, "click");
        self.mouse(at, None);
        self.mouse(at, Some(true));
        self.mouse(at, Some(false));
        self.run(0.1);
    }

    /// A finger held still on the target for `seconds`, then lifted.
    #[track_caller]
    pub fn long_press(&mut self, target: impl Into<Target>, seconds: f64) {
        let at = self.point(target.into(), Need::Act, "long_press");
        self.finger_down(at);
        self.run(seconds);
        self.touch(pf::PointerPhase::Up, at);
        self.run(0.1);
    }

    /// A finger moves the target by `(dx, dy)` in `seconds`, a move every
    /// display frame at an even speed, then rests for 0.1 s and lifts: a
    /// pan with no fling.
    #[track_caller]
    pub fn pan(&mut self, target: impl Into<Target>, (dx, dy): (f32, f32), seconds: f64) {
        let from = self.point(target.into(), Need::Reach, "pan");
        let frames = (seconds / self.device.frame.as_secs_f64()).round().max(1.0) as u32;
        self.finger_down(from);
        self.moves(from, (dx, dy), frames);
        let end = (from.0 + dx, from.1 + dy);
        self.run(0.1);
        self.touch(pf::PointerPhase::Up, end);
        self.run(0.1);
    }

    /// A finger flicks from the target by `(dx, dy)` at `speed` logical
    /// pixels per second and lifts while it moves: a fling.
    #[track_caller]
    pub fn flick(&mut self, target: impl Into<Target>, (dx, dy): (f32, f32), speed: f32) {
        let from = self.point(target.into(), Need::Reach, "flick");
        let seconds = (dx.hypot(dy) / speed.max(1.0)) as f64;
        let frames = (seconds / self.device.frame.as_secs_f64()).round().max(2.0) as u32;
        self.finger_down(from);
        self.moves(from, (dx, dy), frames);
        self.touch(pf::PointerPhase::Up, (from.0 + dx, from.1 + dy));
        self.run_frames(1);
    }

    /// The moves of a finger that is down at `from`: one each frame.
    fn moves(&mut self, from: (f32, f32), (dx, dy): (f32, f32), frames: u32) {
        for i in 1..=frames {
            self.run_frames(1);
            let t = i as f32 / frames as f32;
            self.touch(pf::PointerPhase::Moved, (from.0 + dx * t, from.1 + dy * t));
        }
    }

    /// The mouse wheel over the target (positive `dy` scrolls the content up).
    #[track_caller]
    pub fn wheel(&mut self, target: impl Into<Target>, dx: f32, dy: f32) {
        let at = self.point(target.into(), Need::Reach, "wheel");
        self.mouse(at, None);
        let window = self.id();
        self.send(pf::Event::Wheel { window, dx, dy, mods: Self::mods(), source: pf::WheelSource::Wheel });
        self.run(0.1);
    }

    // ---- keys and text -----------------------------------------------------

    /// Press and release a key by name (`"Enter"`, `"Ctrl+A"`,
    /// `"Shift+Tab"`; rf-testkit's `keys::parse`).
    #[track_caller]
    pub fn press(&mut self, combo: &str) {
        let (key, mods) = rf_testkit::keys::parse(combo).unwrap_or_else(|e| panic!("press: {e}"));
        let key = platform_key(&key).unwrap_or_else(|| panic!("press: {combo} has no key of the platform"));
        let mods = pf::Modifiers { shift: mods.shift, ctrl: mods.ctrl, alt: mods.alt, logo: mods.logo };
        let window = self.id();
        for pressed in [true, false] {
            self.send(pf::Event::Key { window, key: key.clone(), pressed, repeat: false, mods });
        }
        self.run_frames(1);
    }

    /// Types `text` into the edited field as the device's keyboard sends
    /// it ([`Typing`]): a key a display frame.
    pub fn type_text(&mut self, text: &str) {
        let window = self.id();
        match self.device.typing {
            Typing::Keys => {
                for c in text.chars() {
                    self.send(pf::Event::Text { window, text: c.to_string() });
                    self.run_frames(1);
                }
            }
            Typing::SystemField => {
                for c in text.chars() {
                    match self.system_field() {
                        Some(field) => {
                            let node = NodeId(field);
                            let now = self.ui().get(node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                            let caret = self.caret(node, &now);
                            let mut new = now.clone();
                            new.insert(caret, c);
                            let at = caret + c.len_utf8();
                            self.typed = Some((field, new.clone(), at));
                            self.send(pf::Event::Autofill { window, field, text: new, selection: Some((at, at)) });
                        }
                        None => self.send(pf::Event::Text { window, text: c.to_string() }),
                    }
                    self.run_frames(1);
                }
            }
            Typing::Composing => {
                let mut word = String::new();
                for c in text.chars() {
                    if c == ' ' {
                        if !word.is_empty() {
                            self.send(pf::Event::Text { window, text: std::mem::take(&mut word) });
                        }
                        self.send(pf::Event::Text { window, text: " ".into() });
                    } else {
                        word.push(c);
                        self.send(pf::Event::ImePreedit { window, text: word.clone(), cursor: Some((word.len(), word.len())) });
                    }
                    self.run_frames(1);
                }
                if !word.is_empty() {
                    self.send(pf::Event::Text { window, text: word });
                    self.run_frames(1);
                }
            }
        }
    }

    /// The field of the system that takes the keys now (iOS: the hidden
    /// text field of a field of a form it can fill in): its node, from the
    /// steps the window gave the pretend system.
    fn system_field(&self) -> Option<u64> {
        self.system_state().map(|s| s.0)
    }

    /// The focused field of the pretend system and the caret the window
    /// gave it last (`Op::Select`).
    fn system_state(&self) -> Option<(u64, Option<usize>)> {
        let log = self.win.window.autofill_log()?;
        // (slot, node, caret)
        let mut slots: Vec<(i32, u64, Option<usize>)> = Vec::new();
        let mut focused = None;
        for op in log {
            use pf::autofill::Op;
            match op {
                Op::Add { slot, id, readonly: false, .. } => slots.push((slot, id, None)),
                Op::Remove { slot } => slots.retain(|s| s.0 != slot),
                Op::End { .. } => {
                    slots.clear();
                    focused = None;
                }
                Op::Focus { to, .. } => focused = to,
                Op::Select { slot, end, .. } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.0 == slot) {
                        s.2 = Some(end);
                    }
                }
                Op::Text { slot, .. } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.0 == slot) {
                        s.2 = None;
                    }
                }
                _ => {}
            }
        }
        let slot = focused?;
        slots.iter().find(|s| s.0 == slot).map(|s| (s.1, s.2))
    }

    /// The caret in the field's text (a byte offset): where the last key
    /// of the test left it while the text is still what it typed, else
    /// what the window told the system, else the end.
    fn caret(&self, node: NodeId, text: &str) -> usize {
        let typed = self.typed.as_ref().filter(|t| t.0 == node.0 && t.1 == text).map(|t| t.2);
        let told = self.system_state().filter(|s| s.0 == node.0).and_then(|s| s.1);
        typed.or(told).filter(|&c| c <= text.len() && text.is_char_boundary(c)).unwrap_or(text.len())
    }

    /// The system fills a field in (a saved login, a code from a message):
    /// `Event::Autofill` with the whole text, as iOS, Android and the web
    /// send it.
    #[track_caller]
    pub fn autofill(&mut self, field: &Locator, text: &str) {
        let node = self.node(field);
        let window = self.id();
        self.send(pf::Event::Autofill { window, field: node.0, text: text.into(), selection: None });
        self.run_frames(2);
    }

    /// The user pastes `text` with the edit menu: the text goes on the
    /// pretend clipboard of the headless platform (never the real one),
    /// the UI asks the window for it, and the answer comes back as the
    /// system's event.
    pub fn paste(&mut self, text: &str) {
        self.win.window.set_clipboard_data(pf::Selection::Clipboard, pf::MimeData::new().with(pf::mime::TEXT, text.as_bytes().to_vec()));
        let out = self.ui_mut().edit_command(EditCommand::Paste);
        self.take(out);
        self.win.clipboard.serve(&mut self.win.window, self.win.ui.ui_mut());
        self.poll();
        self.run_frames(2);
    }

    // ---- the keyboard on the screen, the safe area, the window -------------

    /// The keyboard on the screen follows the UI as on a phone: it comes
    /// up while a field takes text and goes when none does.
    fn follow_keyboard(&mut self) {
        let Some(kb) = self.device.keyboard else { return };
        let wants = self.win.window.ime_state().is_some_and(|s| s.allowed);
        if wants != self.keyboard_up {
            self.keyboard_up = wants;
            let id = self.id();
            let (w, h) = (self.device.size.0 as f32, self.device.size.1 as f32);
            let rect = wants.then_some([0.0, h - kb.height, w, kb.height]);
            self.platform.inject_keyboard(id, rect, kb.slide);
        }
    }

    /// The keyboard on the screen is up.
    pub fn keyboard_shown(&self) -> bool {
        self.win.window.keyboard_rect().is_some()
    }

    /// New safe area insets (top, right, bottom, left), as after a turn of
    /// the phone.
    pub fn set_safe_area(&mut self, insets: [f32; 4]) {
        self.device.safe_area = insets;
        let id = self.id();
        self.platform.inject_safe_area(id, insets);
        self.run_frames(2);
    }

    /// The window gets a new size (logical pixels).
    pub fn resize(&mut self, width: u32, height: u32) {
        self.device.size = (width, height);
        let id = self.id();
        self.send(pf::Event::Resized { window: id, width, height, scale: self.device.scale });
        self.run_frames(2);
    }

    // ---- the app's life ------------------------------------------------------

    /// The app goes to the background (the home gesture; on a desktop the
    /// window is minimized): hidden, and frozen on a phone.
    pub fn to_background(&mut self) {
        let id = self.id();
        self.platform.inject(pf::Event::Lifecycle { window: id, change: pf::Lifecycle::Hidden });
        if self.device.touch {
            self.platform.inject(pf::Event::Lifecycle { window: pf::WindowId::APP, change: pf::Lifecycle::Freeze });
        }
        self.poll();
    }

    /// The app comes back to the foreground.
    pub fn to_foreground(&mut self) {
        let id = self.id();
        if self.device.touch {
            self.platform.inject(pf::Event::Lifecycle { window: pf::WindowId::APP, change: pf::Lifecycle::Resume });
        }
        self.platform.inject(pf::Event::Lifecycle { window: id, change: pf::Lifecycle::Shown });
        self.poll();
        self.run_frames(1);
    }

    /// The network goes away (`false`) or comes back: `env.online`.
    pub fn set_online(&mut self, online: bool) {
        let change = if online { pf::Lifecycle::Online } else { pf::Lifecycle::Offline };
        self.send(pf::Event::Lifecycle { window: pf::WindowId::APP, change });
        self.run_frames(1);
    }

    /// The window gets (`true`) or loses the keyboard focus: `env.focused`.
    pub fn set_window_focus(&mut self, focused: bool) {
        let id = self.id();
        self.send(pf::Event::Focused { window: id, focused });
        self.run_frames(1);
    }

    // ---- pictures ---------------------------------------------------------------

    /// A picture that is the same in every run (see [`Still`]): the date
    /// set, the animations finished or at their time, every picture
    /// decoded and every file loaded, then a frame drawn. Needs the CPU
    /// renderer (the crate feature `cpu-renderer`).
    #[track_caller]
    pub fn still(&mut self, still: &Still) -> Picture {
        self.set_date(still.date);
        if still.loaded {
            self.wait_until(|d| d.ui().images_loading() == 0 && d.ui().assets_pending() == 0 && d.background_pending() == 0, Duration::from_secs(30));
        }
        match still.animations {
            Animations::Finished => {
                let start = self.now;
                let limit = Duration::from_secs(30);
                while self.ui().is_animating() && self.now - start < limit {
                    self.run_frames(1);
                }
            }
            Animations::At(t) => {
                let at = Duration::from_secs_f64(t.max(0.0));
                if at > self.now {
                    self.run_for(at - self.now);
                }
            }
        }
        // a frame of the state now
        self.win.force = true;
        self.run_frames(1);
        let (pixels, width, height) = self.win.window.last_frame().expect("no picture: the headless window draws with the CPU renderer (rf-app's feature cpu-renderer)");
        Picture { pixels, width, height }
    }

    /// [`AppDriver::still`] written to a file (PNG; the folder is made).
    #[track_caller]
    pub fn save_still(&mut self, path: impl AsRef<std::path::Path>, still: &Still) -> Picture {
        let p = self.still(still);
        let path = path.as_ref();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let bytes = crate::encode_image(&p.pixels, p.width, p.height, renderfi::rf_image::ImageFormat::Png).expect("a PNG");
        std::fs::write(path, bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        p
    }
}

impl<U: WindowUi> Drop for AppDriver<U> {
    fn drop(&mut self) {
        rf_util::time::set_test_unix_time(None);
    }
}

/// The platform's key for a key of the UI (the opposite of
/// [`crate::map_key`]).
fn platform_key(key: &renderfi::Key) -> Option<pf::Key> {
    use renderfi::Key as K;
    Some(match key {
        K::Char(' ') => pf::Key::Space,
        K::Char(c) => pf::Key::Char(*c),
        K::Enter => pf::Key::Enter,
        K::Tab => pf::Key::Tab,
        K::Backspace => pf::Key::Backspace,
        K::Delete => pf::Key::Delete,
        K::Escape => pf::Key::Escape,
        K::Left => pf::Key::Left,
        K::Right => pf::Key::Right,
        K::Up => pf::Key::Up,
        K::Down => pf::Key::Down,
        K::Home => pf::Key::Home,
        K::End => pf::Key::End,
        K::PageUp => pf::Key::PageUp,
        K::PageDown => pf::Key::PageDown,
        K::Insert => pf::Key::Insert,
        K::F(n) => pf::Key::F(*n),
        K::Other(_) => return None,
    })
}
