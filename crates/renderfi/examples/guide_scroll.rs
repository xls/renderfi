//! Scrolling: snapping, programmatic scrolls, and the scroll physics (wheel
//! notches, touchpad flings, the rubber band), as used in
//! docs/guide/scrolling.md. Input is simulated with set times: nothing waits.
//!
//!   cargo run --release -p renderfi --example guide_scroll

use renderfi::{Input, NodeId, ScrollAlign, ScrollBehavior, ScrollConfig, ScrollIntoView, ScrollOptions, ScrollPhase, ScrollSource, Ui};

pub fn main() {
    let (mut ui, strip) = gallery();
    show_photo(&mut ui, strip);
    fling(&mut ui, strip);
    notches(&mut ui, strip);
    settings(&mut ui);
}

// region: gallery
/// A strip of photos that always comes to rest with one photo lined up at
/// the left, and a 40 px header over the top of a list that snapping and
/// `scroll_into_view` leave free.
const GALLERY: &str = r##"
<box style="flex-direction: column; width: 320; height: 400">
  <style>
    .strip { overflow: scroll; height: 120; gap: 0;
             scroll-snap-type: x mandatory; scroll-behavior: smooth; overscroll-behavior: contain }
    .photo { width: 200; height: 120; flex-shrink: 0; scroll-snap-align: start; background-color: #445 }
    .list { overflow: scroll; flex-direction: column; flex-grow: 1; scroll-padding: 40 0 0 0 }
    .row { height: 30; flex-shrink: 0 }
  </style>
  <box id="strip" class="strip">
    <box id="p0" class="photo"/><box id="p1" class="photo"/><box id="p2" class="photo"/>
    <box id="p3" class="photo"/><box id="p4" class="photo"/><box id="p5" class="photo"/>
  </box>
  <box id="list" class="list">
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
  </box>
</box>"##;
// endregion

fn gallery() -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(GALLERY).expect("markup");
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(320.0, 400.0);
    assert!(ui.take_warnings().is_empty());
    let strip = ui.find("strip").unwrap();
    (ui, strip)
}

// region: scroll-to
/// Show photo 3: the strip glides there (its `scroll-behavior` is smooth).
/// Scrolls need a layout, so call them after an update.
pub fn show_photo(ui: &mut Ui, strip: NodeId) {
    let photo = ui.find("p3").unwrap();
    ui.scroll_into_view(photo, ScrollIntoView { inline: ScrollAlign::Start, ..Default::default() });
    // where it will rest; it gets there over the next frames
    assert_eq!(ui.scroll_target(strip), (600.0, 0.0));
    // back to the start at once
    ui.scroll_to(strip, ScrollOptions { x: Some(0.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    assert_eq!(ui.scroll_offset(strip), (0.0, 0.0));
}
// endregion

// region: fling
/// A touchpad swipe as the platform sends it: the fingers touch, move, and
/// leave. The strip flings on and comes to rest on a photo. A test sets the
/// clock (`set_time`) instead of sleeping.
pub fn fling(ui: &mut Ui, strip: NodeId) {
    ui.input(Input::PointerMove { x: 100.0, y: 60.0 });
    ui.set_time(1.0);
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    for i in 1..=8 {
        ui.set_time(1.0 + i as f64 * 0.01);
        ui.input(Input::Scroll { dx: 12.0, dy: 0.0, source: ScrollSource::Touchpad });
    }
    ui.set_time(1.09);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    assert!(ui.is_animating(), "it flings on: draw frames");
    ui.set_time(5.0);
    ui.update(320.0, 400.0);
    assert!(!ui.is_animating(), "at rest: the app loop sleeps");
    assert_eq!(ui.scroll_offset(strip).0 % 200.0, 0.0, "a photo lines up");
}
// endregion

// region: notches
/// Wheel notches glide; quick notches in a row go further each time.
pub fn notches(ui: &mut Ui, strip: NodeId) {
    let list = ui.find("list").unwrap();
    ui.input(Input::PointerMove { x: 100.0, y: 200.0 });
    ui.set_time(10.0);
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_offset(list), (0.0, 0.0), "it glides from here...");
    assert_eq!(ui.scroll_target(list), (0.0, 48.0), "...to here");
    ui.set_time(10.5);
    ui.update(320.0, 400.0);
    assert_eq!(ui.scroll_offset(list), (0.0, 48.0));
    let _ = strip;
}
// endregion

// region: settings
/// How scrolling feels. rf-app's `AppWindow` sets reduced motion from the
/// system (`Platform::appearance().reduced_motion`); then nothing glides.
pub fn settings(ui: &mut Ui) {
    ui.set_scroll_config(ScrollConfig { rubber_band: true, ..ScrollConfig::default() });
    ui.set_reduced_motion(true);
    let list = ui.find("list").unwrap();
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_offset(list), (0.0, 96.0), "a jump");
}
// endregion
