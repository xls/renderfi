//! An app loop of the app's own, in the documented pattern
//! (`platform.wait_events(win.timeout())`, the events to `AppWindow::event`,
//! the app's own work, then `AppWindow::draw`), on the headless backend
//! with its virtual clock. The loop is woken only by what wakes a real
//! loop: an event (a frame event of the display, input, a waker) or the
//! end of its timeout. The tests count the turns: an animation that a
//! data change starts, with no input, gets a frame at every display frame
//! until it ends, and an idle window sleeps. A display that tells no
//! frames (no frame callbacks) slows the animation down but never stops it.

use renderfi::Ui;
use rf_app::{AppOptions, AppWindow, PresentMode};
use rf_platform as pf;
use std::time::Duration;

/// One display frame of the virtual display: 100 Hz.
const FRAME: Duration = Duration::from_millis(10);

/// The bar of a poll answer: it grows in from its edge when it appears
/// (from the Litty port: `.peek`, `@keyframes peekIn`).
const SHEET: &str = "
.row { position: relative; width: 300; height: 40; background-color: #20262c }
.peek { position: absolute; left: 0; top: 0; bottom: 0; width: 200; transform-origin: left center;
  background-color: #ff8800; opacity: 0.22;
  transition: width 340ms cubic-bezier(.22, .8, .24, 1); animation: peekIn 320ms cubic-bezier(.22, .8, .24, 1) both }
@keyframes peekIn { from { transform: scaleX(0) } }
";

const MARKUP: &str = r#"<box style="width: 100%; height: 100%; padding: 10; background-color: #14181c">
  <box class="row"><show when={shown}><box id="peek" class="peek"/></show></box>
</box>"#;

fn ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("test", SHEET).unwrap();
    ui.set_data("shown", false);
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// What one turn of the loop did.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Turn {
    /// The loop was woken (else it slept through this display frame).
    woken: bool,
    drew: bool,
}

struct Loop {
    platform: pf::Platform,
    win: AppWindow,
    waker: pf::Waker,
    /// What the loop gave `wait_events` when it went to sleep.
    timeout: Option<Duration>,
    /// Virtual time since the loop went to sleep.
    slept: Duration,
    /// A data change for the next turn (a worker's answer).
    show: Option<bool>,
}

impl Loop {
    fn open(present_mode: PresentMode) -> Loop {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width: 400, height: 120, ..Default::default() };
        let options = AppOptions { render_thread: false, present_mode: Some(present_mode), max_animation_fps: None };
        let win = AppWindow::open_with(&mut platform, &desc, ui(), None, &options).unwrap();
        let waker = platform.waker();
        let mut l = Loop { platform, win, waker, timeout: None, slept: Duration::ZERO, show: None };
        // the first frames, until the window is idle
        for _ in 0..10 {
            l.display_frame();
        }
        l
    }

    /// A worker thread has an answer: it wakes the loop, and the loop's
    /// turn shows it (the app's `poll` between the events and the draw).
    fn answer(&mut self, show: bool) {
        self.show = Some(show);
        self.waker.wake();
    }

    /// The display shows its next frame. The loop runs a turn if something
    /// woke it: an event, or the end of the timeout it slept with.
    fn display_frame(&mut self) -> Turn {
        self.platform.advance_clock(FRAME);
        self.slept += FRAME;
        let timed_out = self.timeout.is_some_and(|t| t <= self.slept);
        // (a zero wait: the test never sleeps; an empty answer means the
        // loop would still sleep, unless its timeout ended)
        let events = self.platform.wait_events(Some(Duration::ZERO));
        let woken = !events.is_empty() || timed_out || self.show.is_some();
        if !woken {
            return Turn::default();
        }
        for event in &events {
            self.win.event(event);
        }
        if let Some(show) = self.show.take() {
            self.win.ui.set_data("shown", show);
        }
        let drew = self.win.draw();
        // the loop goes to sleep with this timeout
        self.timeout = self.win.timeout();
        self.slept = Duration::ZERO;
        Turn { woken: true, drew }
    }

    fn scale_x(&self) -> Option<f32> {
        let peek = self.win.ui.find("peek")?;
        let rect = self.win.ui.screen_rect(peek)?;
        let layout = self.win.ui.layout(peek)?;
        Some(rect.width / layout.rect.width)
    }
}

fn plays_to_the_end(present_mode: PresentMode) {
    let mut l = Loop::open(present_mode);
    // idle: no turn at all, however long the display runs
    for k in 0..100 {
        assert_eq!(l.display_frame(), Turn::default(), "idle frame {k}");
    }
    // the answer comes: the bar appears and grows in, frame by frame,
    // with no input
    l.answer(true);
    let mut drawn = 0;
    let mut scales = Vec::new();
    for k in 0..60 {
        let turn = l.display_frame();
        if turn.drew {
            drawn += 1;
            scales.extend(l.scale_x());
        }
        if k < 30 {
            assert!(turn.woken && turn.drew, "frame {k} of the 320 ms animation: {turn:?} (scales so far {scales:?})");
        }
    }
    assert!((32..=36).contains(&drawn), "one frame per display frame for 320 ms: {drawn} ({scales:?})");
    assert!(scales.windows(2).all(|s| s[1] >= s[0]), "the bar grows: {scales:?}");
    assert!((scales.last().copied().unwrap_or(0.0) - 1.0).abs() < 1e-3, "it ends at its full width: {scales:?}");
    // and the window is idle again
    for k in 0..100 {
        assert_eq!(l.display_frame(), Turn::default(), "idle again, frame {k}");
    }
}

/// The display tells no frames at all (a compositor that sends no frame
/// callbacks). The frame clock gives the frame events by itself, late:
/// the animation still plays to its end with no input, and then the
/// window sleeps.
#[test]
fn an_animation_plays_to_its_end_when_the_display_tells_no_frames() {
    let mut l = Loop::open(PresentMode::Vsync);
    l.platform.set_display_silent(true);
    for k in 0..100 {
        assert_eq!(l.display_frame(), Turn::default(), "idle frame {k}");
    }
    l.answer(true);
    let (mut drawn, mut last) = (0, 0);
    let mut scales = Vec::new();
    for k in 0..100 {
        let turn = l.display_frame();
        if turn.drew {
            drawn += 1;
            last = k;
            scales.extend(l.scale_x());
        }
    }
    // the first frame at once, then frames after 3, 6, 12, 24 and 25
    // display frames: soon at first (one lost frame callback costs
    // little), then slowly
    assert!((4..=8).contains(&drawn), "late frames, but frames: {drawn} ({scales:?})");
    assert!(last < 80, "the animation ended at display frame {last}");
    assert!((scales.last().copied().unwrap_or(0.0) - 1.0).abs() < 1e-3, "it ends at its full width: {scales:?}");
    for k in 0..200 {
        assert_eq!(l.display_frame(), Turn::default(), "idle again, frame {k}");
    }
    // the display tells its frames again: every display frame has its frame
    l.platform.set_display_silent(false);
    l.answer(false);
    for _ in 0..10 {
        l.display_frame();
    }
    l.answer(true);
    for k in 0..30 {
        let turn = l.display_frame();
        assert!(k == 0 || (turn.woken && turn.drew), "frame {k}: {turn:?}");
    }
}

#[test]
fn an_animation_that_data_starts_plays_without_input() {
    plays_to_the_end(PresentMode::Vsync);
}

#[test]
fn an_animation_that_data_starts_plays_without_input_low_latency() {
    plays_to_the_end(PresentMode::LowLatency);
}
