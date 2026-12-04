//! The keyboard on the screen, as in a browser on a phone: the layout
//! stays, the focused field scrolls above the keyboard with the keyboard's
//! own slide (the same time and curve), again when the focus moves to
//! another field or the keyboard changes its height, and nothing moves
//! when the field shows already. A short page gets room past its end, and
//! when the keyboard hides that room goes with the keyboard's slide,
//! without a jump. `env(keyboard-inset-*)` follows the slide frame by frame.

use renderfi::{CssEnv, KEYBOARD_MARGIN, KeyboardSlide, NodeId, Ui};
use rf_testkit::TestApp;

/// A phone: 390 x 844, and a keyboard 300 px high.
const SIZE: (f32, f32) = (390.0, 844.0);
const KEYBOARD: [f32; 4] = [0.0, 544.0, 390.0, 300.0];
const SLIDE: KeyboardSlide = KeyboardSlide { seconds: 0.3, curve: KeyboardSlide::IOS_CURVE };
const FRAME: f64 = 1.0 / 60.0;

/// A form in a scroll container under a header: fields low on the page.
const FORM: &str = r#"<box id="root" style="flex-direction: column; width: 100%; height: 100%">
  <box style="height: 60; flex-shrink: 0"/>
  <box id="page" style="overflow: scroll; flex-grow: 1; min-height: 0; flex-direction: column; gap: 10; padding: 10">
    <box style="height: 400; flex-shrink: 0"/>
    <box id="a" focusable style="height: 40; flex-shrink: 0"/>
    <box id="b" focusable style="height: 40; flex-shrink: 0"/>
    <box id="c" focusable style="height: 40; flex-shrink: 0"/>
    <box id="high" focusable style="height: 40; flex-shrink: 0"/>
    <box style="height: 200; flex-shrink: 0"/>
  </box>
  <box id="inset" style="height: env(keyboard-inset-height); flex-shrink: 0"/>
</box>"#;

/// A short page: nothing to scroll, a field near the bottom.
const SHORT: &str = r#"<box id="root" style="flex-direction: column; width: 100%; height: 100%">
  <box id="page" style="overflow: scroll; flex-grow: 1; min-height: 0; flex-direction: column; justify-content: flex-end; padding: 10">
    <box id="low" focusable style="height: 40; flex-shrink: 0"/>
  </box>
</box>"#;

fn app(markup: &str) -> TestApp<()> {
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    let mut t = TestApp::new(ui, (), SIZE);
    t.settle();
    t
}

fn node(t: &TestApp<()>, id: &str) -> NodeId {
    t.ui.find(id).unwrap()
}

fn keyboard(t: &mut TestApp<()>, rect: Option<[f32; 4]>, slide: KeyboardSlide) {
    t.ui.set_css_env(CssEnv { keyboard: rect, keyboard_slide: slide, ..t.ui.css_env() });
}

/// The bottom of a node on the screen.
fn bottom(t: &TestApp<()>, id: &str) -> f32 {
    let r = t.ui.screen_rect(node(t, id)).unwrap();
    r.y + r.height
}

/// Frames until `seconds` passed: the scroll offset of `#page` in each.
fn frames(t: &mut TestApp<()>, seconds: f64) -> Vec<f32> {
    let page = node(t, "page");
    let n = (seconds / FRAME).ceil() as usize;
    (0..n)
        .map(|_| {
            t.advance(FRAME);
            t.ui.scroll_offset(page).1
        })
        .collect()
}

fn monotonic(v: &[f32], up: bool) -> bool {
    v.windows(2).all(|w| if up { w[1] >= w[0] - 0.01 } else { w[1] <= w[0] + 0.01 })
}

#[test]
fn the_focused_field_slides_above_the_keyboard_with_it() {
    let mut t = app(FORM);
    let page = node(&t, "page");
    t.ui.focus(Some(node(&t, "c")));
    frames(&mut t, 0.5);
    assert_eq!(t.ui.scroll_offset(page).1, 0.0, "no keyboard: nothing scrolls");
    assert!(bottom(&t, "c") > KEYBOARD[1], "the field is low: the keyboard would cover it");
    let start = t.now();
    keyboard(&mut t, Some(KEYBOARD), SLIDE);
    let end = start + f64::from(SLIDE.seconds);
    let top = t.ui.keyboard_top().unwrap();
    let mut offsets = Vec::new();
    for _ in 0..30 {
        t.advance(FRAME);
        offsets.push(t.ui.scroll_offset(page).1);
        // the keyboard's own slide: once it has ended, no frame shows the field under it
        if t.now() >= end {
            assert!(bottom(&t, "c") <= top - KEYBOARD_MARGIN + 0.5, "at {:.3} s the keyboard covers the field: {}", t.now() - start, bottom(&t, "c"));
        }
    }
    assert!(monotonic(&offsets, true), "the scroll moves one way: {offsets:?}");
    assert!(offsets[0] > 0.0 && offsets[0] < *offsets.last().unwrap(), "it starts with the keyboard and slides: {offsets:?}");
    // env(keyboard-inset-height) followed the slide
    assert_eq!(t.ui.layout(node(&t, "inset")).unwrap().rect.height, 300.0);
}

#[test]
fn env_keyboard_inset_follows_the_slide_frame_by_frame() {
    let mut t = app(FORM);
    let inset = node(&t, "inset");
    keyboard(&mut t, Some(KEYBOARD), SLIDE);
    let mut heights = Vec::new();
    for _ in 0..30 {
        t.advance(FRAME);
        heights.push(t.ui.layout(inset).unwrap().rect.height);
    }
    assert!(monotonic(&heights, true), "{heights:?}");
    assert!(heights[0] > 0.0 && heights[0] < 300.0, "the first frame shows the keyboard on its way: {heights:?}");
    assert_eq!(*heights.last().unwrap(), 300.0);
    assert!(heights.iter().filter(|&&h| h > 0.0 && h < 300.0).count() >= 5, "frames on the way: {heights:?}");
    assert!(!t.ui.is_animating() || t.ui.is_scrolling());
}

#[test]
fn the_focus_moves_while_the_keyboard_is_up() {
    let mut t = app(FORM);
    t.ui.focus(Some(node(&t, "a")));
    keyboard(&mut t, Some(KEYBOARD), SLIDE);
    frames(&mut t, 1.0);
    let top = KEYBOARD[1];
    assert!(bottom(&t, "a") <= top - KEYBOARD_MARGIN + 0.5);
    // another low field: it comes above the keyboard too
    t.ui.focus(Some(node(&t, "high")));
    frames(&mut t, 1.0);
    assert!(bottom(&t, "high") <= top - KEYBOARD_MARGIN + 0.5, "{}", bottom(&t, "high"));
    // a field that shows already: nothing moves
    let page = node(&t, "page");
    let before = t.ui.scroll_offset(page);
    t.ui.focus(Some(node(&t, "c")));
    frames(&mut t, 1.0);
    assert_eq!(t.ui.scroll_offset(page), before, "a field in view does not scroll");
    // a higher keyboard (a bar of suggestions came): again above it
    t.ui.focus(Some(node(&t, "high")));
    frames(&mut t, 0.5);
    keyboard(&mut t, Some([0.0, 484.0, 390.0, 360.0]), SLIDE);
    frames(&mut t, 1.0);
    assert!(bottom(&t, "high") <= 484.0 - KEYBOARD_MARGIN + 0.5, "{}", bottom(&t, "high"));
}

#[test]
fn a_field_in_view_does_not_move() {
    let mut t = app(FORM);
    let page = node(&t, "page");
    // the first field is above where the keyboard comes
    t.ui.focus(Some(node(&t, "a")));
    frames(&mut t, 0.2);
    assert!(bottom(&t, "a") < KEYBOARD[1] - KEYBOARD_MARGIN);
    keyboard(&mut t, Some(KEYBOARD), SLIDE);
    let offsets = frames(&mut t, 1.0);
    assert!(offsets.iter().all(|&y| y == 0.0), "{offsets:?}");
    assert_eq!(t.ui.scroll_offset(page).1, 0.0);
}

#[test]
fn a_short_page_gets_room_and_gives_it_back_without_a_jump() {
    let mut t = app(SHORT);
    let page = node(&t, "page");
    t.ui.focus(Some(node(&t, "low")));
    frames(&mut t, 0.2);
    assert!(bottom(&t, "low") > KEYBOARD[1]);
    keyboard(&mut t, Some(KEYBOARD), SLIDE);
    let up = frames(&mut t, 0.5);
    assert!(monotonic(&up, true), "{up:?}");
    assert!(bottom(&t, "low") <= KEYBOARD[1] - KEYBOARD_MARGIN + 0.5, "the field of a short page comes above the keyboard: {}", bottom(&t, "low"));
    let high = *up.last().unwrap();
    assert!(high > 0.0);
    // the keyboard hides: the page slides back with it, no frame jumps
    keyboard(&mut t, None, SLIDE);
    let down = frames(&mut t, 0.5);
    assert!(monotonic(&down, false), "{down:?}");
    assert!(down[0] > 0.0, "the first frame does not jump to the end: {down:?}");
    let steps = std::iter::once(high).chain(down.iter().copied()).collect::<Vec<_>>();
    let biggest = steps.windows(2).map(|w| (w[0] - w[1]).abs()).fold(0.0, f32::max);
    assert!(biggest < high * 0.5, "no jump: {steps:?}");
    assert_eq!(*down.last().unwrap(), 0.0, "back at the top");
    // the room has gone: the page cannot scroll down again
    t.ui.scroll_to(page, renderfi::ScrollOptions { y: Some(1000.0), behavior: renderfi::ScrollBehavior::Instant, ..Default::default() });
    t.advance(0.1);
    assert_eq!(t.ui.scroll_offset(page).1, 0.0, "the room has gone");
}

#[test]
fn a_keyboard_without_a_slide_scrolls_at_once_at_the_end() {
    let mut t = app(FORM);
    t.ui.focus(Some(node(&t, "c")));
    frames(&mut t, 0.2);
    keyboard(&mut t, Some(KEYBOARD), KeyboardSlide::default());
    frames(&mut t, 1.0);
    assert!(bottom(&t, "c") <= KEYBOARD[1] - KEYBOARD_MARGIN + 0.5);
}
