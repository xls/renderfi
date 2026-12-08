//! The port's side of a comparison with a browser capture
//! (docs/guide/howto-port-by-diff.md): the same still state that
//! tools/rf-port/capture.mjs gives the page. The clock of the app is fixed
//! at the capture's time, the UI clock is held, every animation that ends
//! has ended, and every picture and font is loaded before the picture is
//! taken. Without these two pictures of the same screen differ by noise:
//! a date, an animation caught in the middle, a picture not decoded yet.
//!
//!   cargo run --release -p renderfi --example guide_port_still   # -> out/guide/port-still.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::Ui;
use std::time::Duration;

// region: clock
/// The app's wall clock. The app reads dates from here and never from the
/// system, so a test can hold it at the time the browser's page had
/// (capture.mjs starts the page's clock at `--time`,
/// 2026-01-01T12:00:00Z unless it is given).
#[derive(Clone, Copy, Default)]
pub struct Clock {
    fixed: Option<Duration>,
}

impl Clock {
    /// A clock that stands at `since_1970`.
    pub fn fixed(since_1970: Duration) -> Clock {
        Clock { fixed: Some(since_1970) }
    }

    /// The time since 1970-01-01 00:00 UTC.
    pub fn now(&self) -> Duration {
        self.fixed.unwrap_or_else(renderfi::time::unix_time)
    }
}

/// 2026-01-01T12:00:00Z, the default `--time` of capture.mjs.
pub const CAPTURE_TIME: Duration = Duration::from_secs(1_767_268_800);
// endregion

/// "2d left": a text that follows the clock, as many web pages have.
fn time_left(clock: &Clock, ends: Duration) -> String {
    let left = ends.saturating_sub(clock.now()).as_secs();
    format!("{}d left", left / 86_400)
}

// region: still
/// Brings the UI to the still state of a capture: the UI clock held, every
/// picture and font loaded, every animation that ends at its end. (The
/// capture also runs with `prefers-reduced-motion: reduce`: give the UI the
/// same with `ui.set_reduced_motion(true)` before the first update.)
pub fn still(ui: &mut Ui, (width, height): (f32, f32)) {
    ui.set_time(0.0);
    ui.update(width, height);
    // pictures decode and files load on other threads
    let end = renderfi::time::Instant::now() + Duration::from_secs(10);
    while (ui.images_loading() > 0 || ui.assets_pending() > 0) && renderfi::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(2));
        ui.update(width, height);
    }
    // the clock to the end of the last animation that ends (an endless
    // one cannot be finished: the capture cancels it, so it shows its
    // first frame there; leave it out of the comparison)
    let last = ui.animations().iter().filter_map(|a| a.iterations.map(|n| a.start + a.delay + a.duration * n)).fold(0.0, f64::max);
    ui.set_time(last.max(0.0) + 0.001);
    ui.update(width, height);
}
// endregion

const MARKUP: &str = r#"<link rel="preset" href="html" bindings>
<div class="card">
  <h2 class="title">Season finale</h2>
  <p class="left">{left}</p>
  <span id="badge" class="badge">New</span>
</div>"#;

const CSS: &str = "
.card { padding: 16px; background: #fff; color: #111; font-family: sans-serif }
.badge { display: inline-block; padding: 2px 8px; background: #ffd23f; animation: pop 400ms ease-out 100ms both }
@keyframes pop { from { opacity: 0; transform: scale(0.6) } }
";

pub fn main() {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    ui.set_stylesheet("page", CSS).unwrap();
    ui.set_reduced_motion(true);
    let clock = Clock::fixed(CAPTURE_TIME);
    ui.set_data("left", time_left(&clock, CAPTURE_TIME + Duration::from_secs(2 * 86_400 + 3600)));
    let mut h = Harness::new(ui, MARKUP, (412.0, 160.0));
    still(&mut h.ui, h.size);
    // the same text as the page had in the browser, on any day
    let left = h.ui.select(".left").unwrap()[0];
    assert_eq!(h.ui.text_content(left).trim(), "2d left");
    // the badge's animation is at its end: as the capture finished it
    let badge = h.ui.find("badge").unwrap();
    let opacity = h.ui.computed_style(badge).into_iter().find(|(k, _)| &**k == "opacity").map(|(_, v)| v);
    assert_eq!(opacity.as_deref(), Some("1"));
    h.png("port-still");
}
