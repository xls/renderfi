//! The showcase's real window loop (`showcase::app::App`, `rf_app::turn`)
//! on the headless platform, with a pointer that moves down the demo list:
//! a frame with pointer moves must cost about what a frame without costs.
//! The moves are made inside the test (`Platform::inject`), four per
//! display frame, like a fast mouse.
//!
//! What a hover may do: give `:hover` to one row and take it from another
//! (a few nodes get a new style), and repaint the rows whose background
//! fades. It must not style or lay out the list, the window or the editors
//! again.

use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

const DISPLAY: Duration = Duration::from_micros(4167);

/// What the frames of one run cost.
#[derive(Debug, Default)]
struct Cost {
    frames: u64,
    /// The time of each turn of the loop, sorted.
    turns: Vec<Duration>,
    /// The most nodes that got a new style in one frame.
    styled: usize,
    /// Frames that laid the tree out again.
    relayouts: u32,
    /// How often another node got the pointer.
    hovers: u32,
    /// How often the window would ask for another mouse cursor (it looks after each frame).
    cursors: u32,
}

impl Cost {
    fn half(&self) -> Duration {
        self.turns[self.turns.len() / 2]
    }
}

/// Runs `frames` display frames. `moving`: the pointer goes down the list,
/// three pixels per frame (a new row about every ninth frame).
fn run(app: &mut showcase::app::App, platform: &mut pf::Platform, frames: u32, moving: bool) -> Cost {
    let window = app.window().id();
    let list = app.window().ui.ui.find("list").expect("the demo list");
    // (no layout before the first frame: the run that warms up does not move)
    let r = app.window().ui.ui.screen_rect(list).unwrap_or_default();
    let before = app.window().clock.stats().frames;
    let mut cost = Cost::default();
    let mut hovered = app.window().ui.ui.hovered();
    let mut cursor = rf_app::cursor_icon(&app.window().ui.ui);
    for f in 0..frames {
        if moving {
            for step in 0..4 {
                let y = r.y + 4.0 + ((f * 4 + step) as f32 * 0.75) % (r.height - 8.0);
                platform.inject(pf::Event::PointerMoved { window, x: r.x + r.width / 2.0, y });
            }
        }
        platform.advance_clock(DISPLAY);
        let drawn = app.window().clock.stats().frames;
        let t = Instant::now();
        assert_eq!(rf_app::turn(app, platform, Some(Duration::ZERO)), Flow::Continue);
        cost.turns.push(t.elapsed());
        if app.window().clock.stats().frames != drawn {
            let ui = &app.window().ui.ui;
            let stats = ui.stats();
            cost.styled = cost.styled.max(stats.styled);
            cost.relayouts += stats.relayout as u32;
            let icon = rf_app::cursor_icon(ui);
            if icon != cursor {
                (cursor, cost.cursors) = (icon, cost.cursors + 1);
            }
        }
        let over = app.window().ui.ui.hovered();
        if over != hovered {
            (hovered, cost.hovers) = (over, cost.hovers + 1);
        }
    }
    cost.frames = app.window().clock.stats().frames - before;
    cost.turns.sort();
    cost
}

#[test]
fn a_pointer_that_moves_over_the_list_costs_no_more_than_a_few_rows() {
    let mut platform = pf::Platform::headless();
    platform.set_virtual_clock(DISPLAY);
    let mut app = showcase::app::App::new();
    app.init(&mut platform).expect("a headless window");
    // the first frames: fonts, pictures, the widgets' parts
    run(&mut app, &mut platform, 60, false);
    // the first demo is at rest until a button is pressed: the window
    // draws no frames (the indicators of the switches report no change)
    let idle = run(&mut app, &mut platform, 240, false);
    assert!(idle.frames <= 10, "a demo at rest draws nearly nothing: {} frames", idle.frames);
    // a demo that animates by itself: the spinners
    let spinner = showcase::demos::find("keyframes/spinner").expect("the spinner demo");
    let stage = &mut app.window().ui;
    stage.show.open(&mut stage.ui, spinner);
    run(&mut app, &mut platform, 60, false);
    let still = run(&mut app, &mut platform, 240, false);
    let moving = run(&mut app, &mut platform, 240, true);
    println!("still:  {} frames, half {:?}, worst {:?}, styled {}, relayouts {}", still.frames, still.half(), still.turns.last().unwrap(), still.styled, still.relayouts);
    println!("moving: {} frames, half {:?}, worst {:?}, styled {}, relayouts {}, hovers {}, cursors {}", moving.frames, moving.half(), moving.turns.last().unwrap(), moving.styled, moving.relayouts, moving.hovers, moving.cursors);
    // the spinners animate: a frame per display frame (the demo at rest is
    // checked above: it draws nearly nothing)
    assert!(still.frames >= 230, "the demo draws every display frame: {} frames", still.frames);
    assert!(moving.frames >= 230, "the pointer takes no frames away: {} frames", moving.frames);
    assert!(moving.hovers >= 20, "the pointer went over rows: {} hovers", moving.hovers);
    // the hand stays the hand between two rows (only a group heading has the arrow)
    assert!(moving.cursors <= 30, "the cursor flickers on the way down the list: {} changes over {} rows", moving.cursors, moving.hovers);
    // a hover styles the row it enters, the row it leaves and what is above them
    assert!(moving.styled <= still.styled + 24, "a hover styles a few nodes, not the list: {} nodes in one frame (still: {})", moving.styled, still.styled);
    // the time of a turn (the half of them: other programs on the machine do not count)
    let bound = still.half() * 4 + Duration::from_millis(1);
    assert!(moving.half() <= bound, "a turn with pointer moves takes {:?}, without {:?}", moving.half(), still.half());
}

/// The dialog demo in the real loop: the mouse presses the title bar of
/// the dialog that is not modal, moves with display frames between the
/// moves, and lets go. The dialog moves by the distance, in every skin.
#[test]
fn the_mouse_drags_the_dialog_by_its_title_bar_in_the_real_loop() {
    let mut failures = Vec::new();
    for skin in ["default", "harbor", "mono", "slate", "tokyo", "liquid-glass", "platform"] {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let window = app.window().id();
        let stage = &mut app.window().ui;
        assert!(stage.show.set_skin(&mut stage.ui, skin, rf_widgets::skin::Scheme::Dark));
        let dialog_demo = showcase::demos::find("widgets/dialog").expect("the dialog demo");
        stage.show.open(&mut stage.ui, dialog_demo);
        run(&mut app, &mut platform, 30, false);
        let ui = &app.window().ui.ui;
        for n in ui.select("dialog").unwrap() {
            assert!(ui.screen_rect(n).is_none_or(|r| r.width == 0.0), "{skin}: a closed dialog shows");
        }
        let open = ui.select("#stage .try").unwrap()[0];
        let r = ui.screen_rect(open).unwrap();
        let (bx, by) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let button = |x: f32, y: f32, pressed: bool| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() };
        platform.inject(pf::Event::PointerMoved { window, x: bx, y: by });
        platform.inject(button(bx, by, true));
        platform.inject(button(bx, by, false));
        run(&mut app, &mut platform, 60, false);
        let ui = &app.window().ui.ui;
        let dialog = ui.select("dialog.settings.open").unwrap()[0];
        let header = ui.context().node(dialog).unwrap().children[0];
        let (d, h) = (ui.screen_rect(dialog).unwrap(), ui.screen_rect(header).unwrap());
        let (x, y) = (h.x + h.width * 0.3, h.y + h.height * 0.5);
        platform.inject(pf::Event::PointerMoved { window, x, y });
        run(&mut app, &mut platform, 2, false);
        platform.inject(button(x, y, true));
        run(&mut app, &mut platform, 2, false);
        for i in 1..=10 {
            let k = i as f32 / 10.0;
            platform.inject(pf::Event::PointerMoved { window, x: x - 60.0 * k, y: y + 40.0 * k });
            run(&mut app, &mut platform, 1, false);
        }
        platform.inject(button(x - 60.0, y + 40.0, false));
        run(&mut app, &mut platform, 30, false);
        let d2 = app.window().ui.ui.screen_rect(dialog).unwrap();
        let moved = (d2.x - d.x, d2.y - d.y);
        if (moved.0 + 60.0).abs() > 0.5 || (moved.1 - 40.0).abs() > 0.5 {
            failures.push(format!("{skin}: a drag of the title bar by (-60, 40) moved the dialog by {moved:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
