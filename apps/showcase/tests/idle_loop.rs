//! The showcase's real window loop (`showcase::app::App`, `rf_app::turn`)
//! on the headless platform: an idle showcase draws no frames, a demo that
//! animates draws one frame per display frame and never more, and a hover
//! shows in the frame that follows the pointer move.

use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(8333);

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn new() -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        T { platform, app }
    }

    fn frames(&mut self) -> u64 {
        self.app.window().clock.stats().frames
    }

    /// One turn of the loop, after `advance` of the display's time.
    /// Returns the frames it drew.
    fn turn(&mut self, advance: Duration) -> u64 {
        self.platform.advance_clock(advance);
        let before = self.frames();
        assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        self.frames() - before
    }

    /// `n` display frames; the frames drawn in them.
    fn run(&mut self, n: usize) -> u64 {
        (0..n).map(|_| self.turn(DISPLAY)).sum()
    }

    fn open(&mut self, demo: &str) {
        let i = showcase::demos::find(demo).unwrap_or_else(|| panic!("no demo {demo}"));
        let stage = &mut self.app.window().ui;
        stage.show.open(&mut stage.ui, i);
    }

    fn center(&mut self, selector: &str) -> (f32, f32) {
        let ui = &self.app.window().ui.ui;
        let node = *ui.select(selector).unwrap().first().unwrap_or_else(|| panic!("no {selector}"));
        let r = ui.screen_rect(node).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        let window = self.app.window().id();
        self.platform.inject(pf::Event::PointerMoved { window, x, y });
    }

    fn click(&mut self, at: (f32, f32)) {
        let window = self.app.window().id();
        let mods = pf::Modifiers::default();
        self.move_to(at);
        let press = |pressed| pf::Event::PointerButton { window, x: at.0, y: at.1, button: pf::MouseButton::Left, pressed, mods };
        self.platform.inject(press(true));
        self.platform.inject(press(false));
    }
}

/// After its animations end, the showcase draws nothing: on the first
/// demo, after a hover over the demo list, after the card flip demo's
/// hover flip and its way back, after the toolbar's Copy CSS button. A
/// demo that animates forever (the parallax) draws one frame per display
/// frame and no more, also while the loop turns many times in a display
/// frame (pointer moves of a fast mouse).
#[test]
fn an_idle_showcase_draws_no_frames() {
    let mut t = T::new();
    t.run(120);
    assert_eq!(t.run(240), 0, "the first demo at rest");

    // a hover over the demo list: a few frames for the row's fade, then none
    let list = t.center("#list");
    for k in 0..10 {
        t.move_to((list.0, list.1 + k as f32 * 9.0));
        t.turn(DISPLAY);
    }
    t.run(120);
    assert_eq!(t.run(240), 0, "after a hover over the list");

    // the card flip: in, out, done
    t.open("effects/flip");
    t.run(120);
    assert_eq!(t.run(120), 0, "the card flip demo at rest");
    let card = t.center("#stage .scene");
    t.move_to(card);
    let flip_in = t.run(120);
    t.move_to((card.0, card.1 + 400.0));
    let flip_out = t.run(120);
    assert!(flip_in >= 60 && flip_out >= 60, "the flip animates both ways: {flip_in} and {flip_out} frames");
    assert_eq!(t.run(240), 0, "after the flip");

    // the toolbar: Copy CSS
    let copy = t.center("#copycss");
    t.click(copy);
    t.run(240);
    t.move_to((copy.0, copy.1 + 300.0));
    t.run(240);
    assert_eq!(t.run(240), 0, "after Copy CSS");

    // a demo that animates forever: one frame per display frame
    t.open("scrolling/parallax");
    t.run(60);
    assert!(t.run(120) >= 115, "the parallax draws every display frame");
    // a fast mouse: many turns in one display frame draw one frame
    let view = t.center("#stage .s-parallax .view");
    let mut drawn = 0;
    for f in 0..60 {
        for k in 0..8 {
            t.move_to((view.0 + (f * 8 + k) as f32 * 0.5, view.1));
            drawn += t.turn(Duration::ZERO);
        }
        drawn += t.turn(DISPLAY);
    }
    assert!(drawn <= 61, "never more frames than the display shows: {drawn} frames in 60 display frames");
}

/// A pointer move shows in the next frame: the hover is in the frame
/// drawn in the same turn when the display is free, and in the frame of
/// the next display frame when a frame is on its way.
#[test]
fn a_pointer_move_shows_in_the_next_frame() {
    let mut t = T::new();
    t.run(120);
    let ui = &t.app.window().ui.ui;
    let rows: Vec<_> = ui.select("#list demo-link").unwrap();
    assert!(rows.len() >= 4, "the demo list has rows");
    for (i, &row) in rows.iter().take(6).enumerate() {
        let r = t.app.window().ui.ui.screen_rect(row).unwrap();
        t.move_to((r.x + r.width / 2.0, r.y + r.height / 2.0));
        // the display is free after a pause: the frame of this turn shows it
        let drawn = t.turn(DISPLAY * 30);
        assert_eq!(drawn, 1, "row {i}: a frame at once");
        assert!(t.app.window().ui.ui.matches(row, ":hover").unwrap(), "row {i}: the frame shows the hover");
    }
    // a frame on its way: the move waits for the display's next frame,
    // which then shows it (one display frame at most)
    let a = t.app.window().ui.ui.screen_rect(rows[1]).unwrap();
    let b = t.app.window().ui.ui.screen_rect(rows[3]).unwrap();
    t.move_to((a.x + 4.0, a.y + a.height / 2.0));
    assert_eq!(t.turn(DISPLAY * 30), 1);
    t.move_to((b.x + 4.0, b.y + b.height / 2.0));
    assert_eq!(t.turn(Duration::ZERO), 0, "the frame before is on its way");
    assert_eq!(t.turn(DISPLAY), 1, "the next display frame draws");
    assert!(t.app.window().ui.ui.matches(rows[3], ":hover").unwrap(), "and shows the new hover");
}

/// Every demo at rest: the frames the loop draws in one second (120
/// display frames) after the demo was open for three seconds, with the
/// pointer away. A demo that shows no motion must draw none. Prints a
/// line per demo that draws, with the nodes its updates styled and laid
/// out in that second. Run with:
/// `cargo test --release -p showcase --test idle_loop idle_audit -- --ignored --nocapture`
#[test]
#[ignore]
fn idle_audit() {
    let mut t = T::new();
    t.run(120);
    let (mut at_rest, mut drawing) = (0, Vec::new());
    for (i, demo) in showcase::demos::DEMOS.iter().enumerate() {
        {
            let stage = &mut t.app.window().ui;
            stage.show.open(&mut stage.ui, i);
        }
        t.run(360);
        let (mut frames, mut styled, mut laid) = (0, 0, 0);
        for _ in 0..120 {
            let drawn = t.turn(DISPLAY);
            frames += drawn;
            if drawn > 0 {
                let stats = t.app.window().ui.ui.stats();
                styled += stats.styled;
                laid += stats.laid_out;
            }
        }
        if frames == 0 {
            at_rest += 1;
        } else {
            drawing.push(format!("  {:<28} {frames:>4} frames, {styled:>6} nodes styled, {laid:>6} laid out{}", demo.id, if demo.still { "  (a still demo)" } else { "" }));
        }
    }
    println!("{at_rest} demos draw no frame at rest; {} draw:", drawing.len());
    for line in drawing {
        println!("{line}");
    }
}
