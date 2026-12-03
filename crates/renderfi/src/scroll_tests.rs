//! Scroll physics (scroll.rs). Every test sets the clock: events and frames
//! get exact times, nothing sleeps.

use crate::*;

/// A 100 x 100 scroll container with `rows` rows of 30 px. `list_css` and
/// `row_css` are added to their styles.
fn list(ui: &mut Ui, rows: usize, list_css: &str, row_css: &str) -> (NodeId, Vec<NodeId>) {
    let root = ui.add(None, "box", "").unwrap();
    let list = ui.add(Some(root), "box", &format!("flex-direction: column; width: 100; height: 100; overflow: scroll; {list_css}")).unwrap();
    let rows = (0..rows).map(|_| ui.add(Some(list), "box", &format!("height: 30; flex-shrink: 0; {row_css}")).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    (list, rows)
}

/// Update at time `t` and return the scroll offset of `node`.
fn at(ui: &mut Ui, t: f64, node: NodeId) -> (f32, f32) {
    ui.set_time(t);
    ui.update(200.0, 200.0);
    ui.scroll_offset(node)
}

/// A touchpad gesture: fingers down, `moves` moves of `dy` every 10 ms from
/// `t0`, fingers up 10 ms after the last. Returns the time of the lift.
fn swipe(ui: &mut Ui, t0: f64, dy: f32, moves: usize) -> f64 {
    ui.set_time(t0);
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    let mut t = t0;
    for _ in 0..moves {
        t += 0.01;
        ui.set_time(t);
        ui.input(Input::Scroll { dx: 0.0, dy, source: ScrollSource::Touchpad });
    }
    t += 0.01;
    ui.set_time(t);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    t
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn rubber(ui: &mut Ui, on: bool) {
    ui.set_scroll_config(ScrollConfig { rubber_band: on, ..ScrollConfig::default() });
}

#[test]
fn a_wheel_notch_glides_to_its_target() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 10, "", "");
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(at(&mut ui, 0.0, l), (0.0, 0.0), "it starts where it was");
    assert!(ui.is_animating());
    let mid = at(&mut ui, scroll::WHEEL_TIME / 2.0, l).1;
    assert!(mid > 24.0 && mid < 48.0, "ease out: past half way at half time, {mid}");
    assert_eq!(at(&mut ui, scroll::WHEEL_TIME, l), (0.0, 48.0));
    assert!(!ui.is_animating(), "it stops: the event loop may sleep");
    assert_eq!(ui.next_frame_in(), None);
}

#[test]
fn quick_notches_add_up() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 20, "", "");
    for (i, t) in [0.0, 0.05, 0.1].into_iter().enumerate() {
        ui.set_time(t);
        ui.update(200.0, 200.0);
        ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
        // every notch goes one notch further (no speed-up: as browsers)
        assert_eq!(ui.scroll_target(l), (0.0, 48.0 * (i + 1) as f32), "notch {i}");
    }
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 144.0));
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_target(l), (0.0, 192.0));
}

#[test]
fn a_wheel_spin_scrolls_at_an_even_speed() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 400, "", "");
    // 20 notches a second for a second, frames at 60 Hz
    let mut moves = Vec::new();
    let mut last = 0.0;
    for f in 0..90 {
        let t = f as f64 / 60.0;
        if f % 3 == 0 && f < 60 {
            ui.set_time(t);
            ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
        }
        let y = at(&mut ui, t, l).1;
        moves.push(y - last);
        last = y;
    }
    assert_eq!(last, 20.0 * 48.0, "it ends on the target of all notches");
    // after the start, every frame moves about the same: no jolt per notch
    let steady = &moves[15..60];
    let (lo, hi) = steady.iter().fold((f32::MAX, 0.0f32), |(lo, hi), &m| (lo.min(m), hi.max(m)));
    assert!(lo > 0.0 && hi / lo < 1.5, "moves per frame {lo}..{hi}: {steady:?}");
    // the first frame already moves (no wait for the notch)
    assert!(moves[1] > 4.0, "{moves:?}");
    // and the glide ends: the loop may sleep
    assert!(!ui.is_animating());
}

#[test]
fn unknown_sources_guess_by_step_size() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 20, "", "");
    // a small step follows at once (a touchpad)
    ui.input(Input::Scroll { dx: 0.0, dy: 5.0, source: ScrollSource::Unknown });
    assert_eq!(ui.scroll_offset(l), (0.0, 5.0));
    // a big one glides (a notch)
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Unknown });
    assert_eq!(ui.scroll_offset(l), (0.0, 5.0));
    assert_eq!(ui.scroll_target(l), (0.0, 53.0));
}

#[test]
fn a_fling_decays_and_a_touch_stops_it() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 200, "", "");
    let lift = swipe(&mut ui, 0.0, 10.0, 10); // 1000 px/s
    assert_eq!(ui.scroll_offset(l), (0.0, 100.0), "the fingers moved it exactly");
    // speed * tau further, slowing down exponentially
    let rest = 100.0 + 1000.0 * scroll::FLING_TAU as f32;
    assert!((ui.scroll_target(l).1 - rest).abs() < 0.01);
    let mut last = 100.0;
    let mut step = f32::MAX;
    for i in 1..=10 {
        let y = at(&mut ui, lift + i as f64 * 0.05, l).1;
        assert!(y > last && y - last < step, "moving on, slower each frame: {last} -> {y}");
        step = y - last;
        last = y;
    }
    assert!(ui.is_animating());
    assert!(near(at(&mut ui, lift + 5.0, l).1, rest));
    assert!(!ui.is_animating());

    // a second fling, stopped by a new touch
    let lift = swipe(&mut ui, 10.0, 10.0, 10);
    let y = at(&mut ui, lift + 0.1, l).1;
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    assert!(!ui.is_animating(), "the touch holds it");
    assert_eq!(at(&mut ui, lift + 1.0, l).1, y);
    // fingers that rest before they lift: no fling
    ui.set_time(lift + 1.2);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    assert!(!ui.is_animating());
}

#[test]
fn a_fling_stops_at_the_edge_without_a_rubber_band() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, false);
    let (l, _) = list(&mut ui, 10, "", ""); // 200 px to scroll
    let lift = swipe(&mut ui, 0.0, 20.0, 5);
    assert_eq!(at(&mut ui, lift + 0.5, l), (0.0, 200.0));
    assert!(!ui.is_animating());
}

#[test]
fn a_rubber_band_stretches_and_settles() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, true);
    let (l, _) = list(&mut ui, 10, "", "");
    // pull down at the top: the band gives less and less
    ui.set_time(0.0);
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    let mut last = 0.0f32;
    for i in 1..=8 {
        ui.set_time(i as f64 * 0.01);
        ui.input(Input::Scroll { dx: 0.0, dy: -20.0, source: ScrollSource::Touchpad });
        let y = ui.scroll_offset(l).1;
        assert!(y < last && last - y < 20.0, "resisted: {last} -> {y}");
        last = y;
    }
    assert!(last > -40.0, "never more than 40% of the view: {last}");
    // the fingers leave: it springs back to the edge and stays there
    ui.set_time(0.09);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    let y = at(&mut ui, 0.15, l).1;
    assert!(y > last && y < 0.0, "on its way back: {y}");
    assert_eq!(at(&mut ui, 2.0, l), (0.0, 0.0));
    assert!(!ui.is_animating());
    // the scroll bar never leaves its track
    let _ = ui.display_list();

    // a fling into the bottom edge bounces back to it
    let lift = swipe(&mut ui, 3.0, 40.0, 5);
    let mut beyond = false;
    for i in 1..40 {
        beyond |= at(&mut ui, lift + i as f64 * 0.02, l).1 > 200.0;
    }
    assert!(beyond, "it went past the edge");
    assert_eq!(at(&mut ui, lift + 3.0, l), (0.0, 200.0));
}

#[test]
fn without_a_rubber_band_the_edge_holds() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, false);
    let (l, _) = list(&mut ui, 10, "", "");
    swipe(&mut ui, 0.0, -20.0, 5);
    assert_eq!(ui.scroll_offset(l), (0.0, 0.0));
    // overscroll-behavior: none turns the band off for one container
    rubber(&mut ui, true);
    ui.set(l, "overscroll-behavior", "none").unwrap();
    ui.update(200.0, 200.0);
    swipe(&mut ui, 1.0, -20.0, 5);
    assert_eq!(ui.scroll_offset(l), (0.0, 0.0));
}

#[test]
fn a_wheel_burst_snaps_to_the_next_item() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 20, "scroll-snap-type: y mandatory", "scroll-snap-align: start");
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(at(&mut ui, scroll::WHEEL_TIME, l), (0.0, 48.0), "the glide ends first");
    // the burst may go on: wait without frames, then snap
    assert!(!ui.is_animating());
    assert!((ui.next_frame_in().unwrap() - (scroll::BURST_GAP - scroll::WHEEL_TIME)).abs() < 1e-6);
    at(&mut ui, scroll::BURST_GAP, l);
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 60.0), "row 2 lines up (12 px away; row 1 is 18)");
    assert!(!ui.is_animating());
    // a small step snaps on in its direction, not back
    ui.input(Input::Scroll { dx: 0.0, dy: 6.0, source: ScrollSource::Touchpad });
    at(&mut ui, 1.2, l);
    assert_eq!(at(&mut ui, 2.0, l), (0.0, 90.0));
}

#[test]
fn a_fling_ends_on_a_snap_position() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 200, "scroll-snap-type: y mandatory", "scroll-snap-align: start");
    let lift = swipe(&mut ui, 0.0, 13.0, 10);
    let natural = 130.0 + 1300.0 * scroll::FLING_TAU as f32;
    let rest = ui.scroll_target(l).1;
    assert_eq!(rest % 30.0, 0.0, "a row lines up");
    assert!((rest - natural).abs() <= 15.0, "the nearest one: {rest} for {natural}");
    assert_eq!(at(&mut ui, lift + 5.0, l), (0.0, rest));
}

#[test]
fn snapping_centers_and_keeps_the_padding() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 20, "scroll-snap-type: y mandatory; scroll-padding: 10 0 0 0", "scroll-snap-align: center");
    ui.input(Input::Scroll { dx: 0.0, dy: 40.0, source: ScrollSource::Touchpad });
    at(&mut ui, 0.2, l);
    // the snapport is 90 px from y 10: a row centers at offset 30 k - 40
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 50.0));
    // proximity: a far snap position does not count
    let (l, _) = list(&mut ui, 20, "scroll-snap-type: y", "height: 300; scroll-snap-align: start");
    ui.input(Input::Scroll { dx: 0.0, dy: 140.0, source: ScrollSource::Touchpad });
    at(&mut ui, 0.2, l);
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 140.0));
}

/// An outer scroll container of 100 px with an inner one of 50 px at its top.
fn nested(ui: &mut Ui, inner_css: &str) -> (NodeId, NodeId) {
    let root = ui.add(None, "box", "").unwrap();
    let outer = ui.add(Some(root), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll").unwrap();
    let inner = ui.add(Some(outer), "box", &format!("flex-direction: column; height: 50; flex-shrink: 0; overflow: scroll; {inner_css}")).unwrap();
    ui.add(Some(inner), "box", "height: 80; flex-shrink: 0").unwrap();
    ui.add(Some(outer), "box", "height: 300; flex-shrink: 0").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    (outer, inner)
}

#[test]
fn scrolling_chains_to_the_parent_at_the_end() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, false);
    let (outer, inner) = nested(&mut ui, "");
    ui.input(Input::Scroll { dx: 0.0, dy: 50.0, source: ScrollSource::Touchpad });
    assert_eq!((ui.scroll_offset(inner).1, ui.scroll_offset(outer).1), (30.0, 0.0), "the inner one first");
    ui.input(Input::Scroll { dx: 0.0, dy: 20.0, source: ScrollSource::Touchpad });
    assert_eq!((ui.scroll_offset(inner).1, ui.scroll_offset(outer).1), (30.0, 20.0), "then the outer one");
    // wheel notches chain the same way, by where glides will end
    ui.input(Input::Scroll { dx: 0.0, dy: -48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_target(inner).1, 0.0);

    // a finger gesture stays on the container it started on
    let (outer, inner) = nested(&mut ui, "");
    swipe(&mut ui, 0.0, 10.0, 6);
    assert_eq!((ui.scroll_offset(inner).1, ui.scroll_offset(outer).1), (30.0, 0.0));
}

#[test]
fn overscroll_contain_stops_chaining() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, false);
    let (outer, inner) = nested(&mut ui, "overscroll-behavior: contain");
    ui.input(Input::Scroll { dx: 0.0, dy: 100.0, source: ScrollSource::Touchpad });
    ui.input(Input::Scroll { dx: 0.0, dy: 20.0, source: ScrollSource::Touchpad });
    assert_eq!((ui.scroll_offset(inner).1, ui.scroll_offset(outer).1), (30.0, 0.0));
    ui.input(Input::Wheel { dx: 0.0, dy: 20.0 });
    assert_eq!(ui.scroll_offset(outer).1, 0.0);
}

/// `scroll_version` moves with every new scroll offset: code, a swipe and
/// the document's scroller; a layout or a new style that moves no offset
/// leaves it.
#[test]
fn the_scroll_version_follows_every_scroll_and_nothing_else() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 10, "", "");
    let v0 = ui.scroll_version();
    ui.set_scroll_offset(l, 0.0, 40.0);
    let v1 = ui.scroll_version();
    assert!(v1 > v0, "from code");
    ui.set_scroll_offset(l, 0.0, 40.0);
    assert_eq!(ui.scroll_version(), v1, "the same offset");
    ui.set_style(rows[0], "height: 31; flex-shrink: 0").unwrap();
    ui.set_style(rows[1], "height: 30; flex-shrink: 0; background-color: #f00").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.scroll_version(), v1, "a layout and a style");
    let t = swipe(&mut ui, 1.0, 20.0, 3);
    at(&mut ui, t, l);
    assert!(ui.scroll_version() > v1, "a swipe");
    // the document scrolls (the window is its view)
    let mut doc = Ui::with_threads(1);
    let root = doc.add(None, "box", "flex-direction: column; overflow: scroll").unwrap();
    for _ in 0..20 {
        doc.add(Some(root), "box", "height: 50; flex-shrink: 0").unwrap();
    }
    doc.set_root(root).unwrap();
    doc.update(200.0, 200.0);
    let v = doc.scroll_version();
    doc.set_scroll_offset(root, 0.0, 100.0);
    assert!(doc.scroll_version() > v, "the document");
}

#[test]
fn reduced_motion_jumps() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 200, "scroll-behavior: smooth", "");
    ui.set_reduced_motion(true);
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_offset(l), (0.0, 48.0), "a notch jumps");
    swipe(&mut ui, 1.0, 10.0, 10);
    assert_eq!(ui.scroll_offset(l), (0.0, 148.0), "no fling");
    assert!(ui.scroll_to(l, ScrollOptions { y: Some(500.0), behavior: ScrollBehavior::Smooth, ..Default::default() }));
    assert_eq!(ui.scroll_offset(l), (0.0, 500.0));
    ui.scroll_into_view(rows[0], ScrollIntoView::default());
    assert_eq!(ui.scroll_offset(l), (0.0, 0.0));
    assert!(!ui.is_animating());
    // turned on during a glide: the glide ends at once
    ui.set_reduced_motion(false);
    ui.scroll_to(l, ScrollOptions { y: Some(300.0), ..Default::default() });
    assert!(ui.is_animating());
    ui.set_reduced_motion(true);
    assert_eq!(ui.scroll_offset(l), (0.0, 300.0));
    assert!(!ui.is_animating());
}

#[test]
fn scroll_to_and_into_view() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 20, "scroll-padding: 20 0 0 0", "");
    // instant unless asked or the container is smooth
    assert!(ui.scroll_to(l, ScrollOptions { y: Some(90.0), ..Default::default() }));
    assert_eq!(ui.scroll_offset(l), (0.0, 90.0));
    assert!(!ui.scroll_to(rows[0], ScrollOptions::default()), "not a scroll container");
    ui.scroll_to(l, ScrollOptions { y: Some(9999.0), behavior: ScrollBehavior::Smooth, ..Default::default() });
    assert_eq!(ui.scroll_target(l), (0.0, 500.0), "clamped");
    assert_eq!(at(&mut ui, 0.0, l).1, 90.0);
    assert_eq!(at(&mut ui, 1.0, l).1, 500.0);
    // row 5 (y 150..180): start leaves the 20 px padding free
    ui.scroll_into_view(rows[5], ScrollIntoView { block: ScrollAlign::Start, ..Default::default() });
    assert_eq!(ui.scroll_offset(l).1, 130.0);
    ui.scroll_into_view(rows[5], ScrollIntoView { block: ScrollAlign::End, ..Default::default() });
    assert_eq!(ui.scroll_offset(l).1, 80.0);
    ui.scroll_into_view(rows[5], ScrollIntoView { block: ScrollAlign::Center, ..Default::default() });
    assert_eq!(ui.scroll_offset(l).1, 105.0);
    // nearest: it shows, so nothing moves; then from below it comes to the top
    ui.scroll_into_view(rows[5], ScrollIntoView::default());
    assert_eq!(ui.scroll_offset(l).1, 105.0);
    ui.set_scroll_offset(l, 0.0, 300.0);
    ui.scroll_into_view(rows[5], ScrollIntoView::default());
    assert_eq!(ui.scroll_offset(l).1, 130.0);
}

#[test]
fn keys_glide_the_scroll_view() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 20, "", "");
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerUp { x: 10.0, y: 10.0, button: PointerButton::Primary });
    assert_eq!(ui.focused(), Some(rows[0]));
    let key = |ui: &mut Ui, key: Key| ui.input(Input::Key { key, pressed: true, mods: Modifiers::default() });
    key(&mut ui, Key::PageDown);
    assert_eq!(ui.scroll_offset(l).1, 0.0);
    assert_eq!(ui.scroll_target(l).1, 87.5, "a page keeps an eighth in sight");
    assert_eq!(at(&mut ui, 1.0, l).1, 87.5);
    key(&mut ui, Key::Down);
    assert_eq!(ui.scroll_target(l).1, 127.5);
    key(&mut ui, Key::End);
    assert_eq!(at(&mut ui, 2.0, l).1, 500.0);
    key(&mut ui, Key::Home);
    assert_eq!(at(&mut ui, 3.0, l).1, 0.0);
    key(&mut ui, Key::Char(' '));
    assert_eq!(at(&mut ui, 4.0, l).1, 87.5, "Space is a page");
    // Space on something clickable presses it; it does not scroll
    ui.set(rows[0], "on-click", "row").unwrap();
    ui.update(200.0, 200.0);
    key(&mut ui, Key::Char(' '));
    assert_eq!(ui.scroll_target(l).1, 87.5);
    // a key handler nearer than the scroll container takes the keys
    ui.set(rows[0], "on-key", "row.key").unwrap();
    ui.update(200.0, 200.0);
    let actions = key(&mut ui, Key::PageDown);
    assert_eq!((actions.len(), ui.scroll_target(l).1), (1, 87.5));
}

#[test]
fn scroll_frames_do_no_style_or_layout_work() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 200, "", "background-color: #333");
    ui.update(200.0, 200.0);
    let lift = swipe(&mut ui, 0.0, 10.0, 10);
    for i in 1..20 {
        ui.set_time(lift + i as f64 * 0.016);
        let s = ui.update(200.0, 200.0);
        assert!(!s.relayout && s.styled == 0, "frame {i}: {s:?}");
        let _ = ui.display_list();
    }
    assert!(ui.scroll_offset(l).1 > 100.0);
}

#[test]
fn a_finger_on_a_touch_screen_drags_and_flings() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 200, "", "");
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    for i in 1..=10 {
        ui.set_time(i as f64 * 0.01);
        ui.input(Input::Scroll { dx: 0.0, dy: 10.0, source: ScrollSource::Touch });
    }
    ui.set_time(0.11);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    assert_eq!(ui.scroll_offset(l).1, 100.0);
    assert!(ui.is_animating());
    assert!(at(&mut ui, 5.0, l).1 > 400.0);
}

#[test]
fn system_momentum_replaces_our_fling() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, false);
    let (l, _) = list(&mut ui, 200, "", "");
    let lift = swipe(&mut ui, 0.0, 10.0, 10);
    ui.input(Input::ScrollPhase(ScrollPhase::MomentumBegan));
    assert!(!ui.is_animating(), "the system scrolls on, not us");
    for i in 1..=5 {
        ui.set_time(lift + i as f64 * 0.016);
        ui.input(Input::Scroll { dx: 0.0, dy: 8.0, source: ScrollSource::Touchpad });
    }
    ui.input(Input::ScrollPhase(ScrollPhase::MomentumEnded));
    assert_eq!(ui.scroll_offset(l).1, 140.0);
}

#[test]
fn system_momentum_bounces_at_the_edge() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, true);
    let (l, _) = list(&mut ui, 10, "", "");
    let lift = swipe(&mut ui, 0.0, 30.0, 6);
    ui.input(Input::ScrollPhase(ScrollPhase::MomentumBegan));
    for i in 1..=20 {
        ui.set_time(lift + i as f64 * 0.016);
        ui.input(Input::Scroll { dx: 0.0, dy: 20.0, source: ScrollSource::Touchpad });
    }
    assert!(ui.scroll_offset(l).1 > 200.0, "past the edge");
    ui.input(Input::ScrollPhase(ScrollPhase::MomentumEnded));
    assert_eq!(at(&mut ui, lift + 3.0, l), (0.0, 200.0), "and back");
    assert!(!ui.is_animating());
}

#[test]
fn scroll_css_is_read() {
    use rf_core::style::{Overscroll, SnapAlign};
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 2, "scroll-snap-type: both mandatory; overscroll-behavior: contain; scroll-behavior: smooth; scroll-padding: 1 2 3 4", "scroll-snap-align: center end");
    let s = ui.layout(l).unwrap().style.scroll;
    assert!(s.snap_x && s.snap_y && s.snap_mandatory && s.smooth);
    assert_eq!((s.overscroll, s.padding), ([Overscroll::Contain; 2], [1.0, 2.0, 3.0, 4.0]));
    assert_eq!(ui.layout(rows[0]).unwrap().style.scroll.snap_align, (SnapAlign::Center, SnapAlign::End));
    assert_eq!(rf_core::style::ScrollStyle::parse_snap_type("y proximity"), Some((false, true, false)));
    assert_eq!(rf_core::style::ScrollStyle::parse_snap_type("sideways"), None);
}


#[test]
fn into_view_knows_sticky_and_fixed_nodes() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 20, "", "");
    let head = ui.add(None, "box", "position: sticky; top: 0; height: 20; flex-shrink: 0").unwrap();
    ui.insert_child(l, 0, head).unwrap();
    let pin = ui.add(Some(rows[19]), "box", "position: fixed; left: 0; top: 0; width: 10; height: 10").unwrap();
    ui.update(200.0, 200.0);
    ui.set_scroll_offset(l, 0.0, 300.0);
    ui.update(200.0, 200.0);
    // the head sticks at the top of the view: it shows, nothing moves
    ui.scroll_into_view(head, ScrollIntoView { block: ScrollAlign::Start, ..Default::default() });
    assert_eq!(ui.scroll_offset(l), (0.0, 300.0));
    // a fixed node does not scroll with the list: nothing moves either
    ui.scroll_into_view(pin, ScrollIntoView { block: ScrollAlign::Start, ..Default::default() });
    assert_eq!(ui.scroll_offset(l), (0.0, 300.0));
}

// ---- scroll-drag: mouse ----------------------------------------------------

fn press(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() })
}

fn drag_to(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerMove { x, y })
}

fn lift(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary })
}

fn clicks(acts: &[Action]) -> usize {
    acts.iter().filter(|a| a.event == "click").count()
}

/// A list of 200 rows that a mouse drags; every row has an `on-click`.
fn drag_list(ui: &mut Ui, css: &str) -> NodeId {
    let (l, rows) = list(ui, 200, &format!("scroll-drag: mouse; {css}"), "scroll-snap-align: start");
    for r in rows {
        ui.set(r, "on-click", "row").unwrap();
    }
    ui.update(200.0, 200.0);
    l
}

#[test]
fn a_mouse_drag_scrolls_flings_and_snaps() {
    let mut ui = Ui::with_threads(1);
    let l = drag_list(&mut ui, "scroll-snap-type: y mandatory");
    assert!(ui.layout(l).unwrap().style.scroll.mouse_drag);
    press(&mut ui, 0.0, 50.0, 80.0);
    // 10 px every 10 ms up: the content follows the pointer exactly
    for i in 1..=6 {
        drag_to(&mut ui, i as f64 * 0.01, 50.0, 80.0 - 10.0 * i as f32);
        assert_eq!(ui.scroll_offset(l), (0.0, 10.0 * i as f32));
    }
    assert!(!ui.is_animating(), "nothing runs while the mouse holds it");
    let acts = lift(&mut ui, 0.07, 50.0, 20.0);
    assert_eq!(clicks(&acts), 0, "a drag is not a click: {acts:?}");
    // 1000 px/s at the release: it flings on and ends on a row
    assert!(ui.is_animating());
    let rest = ui.scroll_target(l).1;
    assert!(rest > 300.0 && rest % 30.0 == 0.0, "{rest}");
    assert_eq!(at(&mut ui, 5.0, l), (0.0, rest));
    assert!(!ui.is_animating());
}

#[test]
fn a_press_that_hardly_moves_is_a_click() {
    let mut ui = Ui::with_threads(1);
    let l = drag_list(&mut ui, "");
    press(&mut ui, 0.0, 50.0, 50.0);
    drag_to(&mut ui, 0.05, 52.0, 51.0);
    let acts = lift(&mut ui, 0.1, 52.0, 51.0);
    assert_eq!(clicks(&acts), 1, "{acts:?}");
    assert_eq!(ui.scroll_offset(l), (0.0, 0.0));
    // a slow drag that stops before the release does not fling
    press(&mut ui, 1.0, 50.0, 80.0);
    drag_to(&mut ui, 1.05, 50.0, 40.0);
    let acts = lift(&mut ui, 1.5, 50.0, 40.0);
    assert_eq!(clicks(&acts), 0);
    assert_eq!(ui.scroll_offset(l), (0.0, 40.0));
    assert!(!ui.is_animating());
}

#[test]
fn a_press_catches_a_fling() {
    let mut ui = Ui::with_threads(1);
    let l = drag_list(&mut ui, "");
    press(&mut ui, 0.0, 50.0, 90.0);
    for i in 1..=5 {
        drag_to(&mut ui, i as f64 * 0.01, 50.0, 90.0 - 15.0 * i as f32);
    }
    lift(&mut ui, 0.06, 50.0, 15.0);
    let held = at(&mut ui, 0.2, l);
    assert!(ui.is_animating());
    // the press stops it, and its release is no click on the row under it
    press(&mut ui, 0.2, 50.0, 50.0);
    assert!(!ui.is_animating());
    let acts = lift(&mut ui, 0.25, 50.0, 50.0);
    assert_eq!(clicks(&acts), 0);
    assert_eq!(at(&mut ui, 1.0, l), held);
}

#[test]
fn without_scroll_drag_a_mouse_drag_does_nothing() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 200, "scroll-drag: none", "");
    press(&mut ui, 0.0, 50.0, 80.0);
    drag_to(&mut ui, 0.05, 50.0, 10.0);
    lift(&mut ui, 0.06, 50.0, 10.0);
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 0.0));
}

#[test]
fn a_child_with_its_own_drag_keeps_it() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 200, "scroll-drag: mouse", "");
    ui.set(rows[1], "on-drag", "grip").unwrap();
    ui.update(200.0, 200.0);
    press(&mut ui, 0.0, 50.0, 40.0);
    let acts = drag_to(&mut ui, 0.05, 50.0, 10.0);
    assert!(acts.iter().any(|a| a.event == "drag-start"), "{acts:?}");
    lift(&mut ui, 0.06, 50.0, 10.0);
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 0.0));
}

#[test]
fn a_mouse_drag_with_reduced_motion_jumps_to_the_snap() {
    let mut ui = Ui::with_threads(1);
    let l = drag_list(&mut ui, "scroll-snap-type: y mandatory");
    ui.set_reduced_motion(true);
    press(&mut ui, 0.0, 50.0, 80.0);
    for i in 1..=4 {
        drag_to(&mut ui, i as f64 * 0.01, 50.0, 80.0 - 10.0 * i as f32);
    }
    lift(&mut ui, 0.05, 50.0, 40.0);
    // no fling: it snaps from where it was let go
    assert_eq!(at(&mut ui, 0.05, l), (0.0, 30.0));
    assert!(!ui.is_animating());
}

#[test]
fn a_mouse_drag_takes_the_container_that_scrolls_its_way() {
    // a carousel (x) in a page (y): both drag with the mouse
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let page = ui.add(Some(root), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll; scroll-drag: mouse").unwrap();
    let strip = ui.add(Some(page), "box", "height: 50; flex-shrink: 0; overflow: scroll; scroll-drag: mouse").unwrap();
    ui.add(Some(strip), "box", "width: 300; flex-shrink: 0").unwrap();
    ui.add(Some(page), "box", "height: 300; flex-shrink: 0").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    press(&mut ui, 0.0, 50.0, 25.0);
    drag_to(&mut ui, 0.1, 20.0, 25.0);
    lift(&mut ui, 0.5, 20.0, 25.0);
    assert_eq!((ui.scroll_offset(strip), ui.scroll_offset(page)), ((30.0, 0.0), (0.0, 0.0)), "sideways: the strip");
    press(&mut ui, 1.0, 50.0, 35.0);
    drag_to(&mut ui, 1.1, 50.0, 5.0);
    lift(&mut ui, 1.5, 50.0, 5.0);
    assert_eq!((ui.scroll_offset(strip), ui.scroll_offset(page)), ((30.0, 0.0), (0.0, 30.0)), "up: the page");
}

#[test]
fn a_mouse_drag_pulls_the_rubber_band() {
    let mut ui = Ui::with_threads(1);
    let l = drag_list(&mut ui, "");
    rubber(&mut ui, true);
    press(&mut ui, 0.0, 50.0, 20.0);
    drag_to(&mut ui, 0.5, 50.0, 80.0);
    let pulled = ui.scroll_offset(l).1;
    assert!(pulled < 0.0 && pulled > -60.0, "past the start, with resistance: {pulled}");
    lift(&mut ui, 1.0, 50.0, 80.0);
    assert_eq!(at(&mut ui, 3.0, l), (0.0, 0.0), "it springs back");
}

// ---- scrollbar-gutter -------------------------------------------------------

#[test]
fn a_stable_gutter_keeps_room_for_the_bar_also_when_it_is_not_shown() {
    // the bar strip is 14 px; the rows (width: auto) fill what is left
    let row = |css: &str, rows: usize| {
        let mut ui = Ui::with_threads(1);
        let (_, r) = list(&mut ui, rows, css, "");
        let r = ui.screen_rect(r[0]).unwrap();
        (r.x, r.width)
    };
    assert_eq!(row("", 10), (0.0, 100.0), "auto: the bar floats over the rows");
    assert_eq!(row("scrollbar-gutter: stable", 10), (0.0, 86.0), "room at the end");
    assert_eq!(row("scrollbar-gutter: stable", 1), (0.0, 86.0), "also with no bar");
    assert_eq!(row("scrollbar-gutter: stable both-edges", 10), (14.0, 72.0), "room at both sides");
    assert_eq!(row("scrollbar-gutter: stable; direction: rtl", 10), (14.0, 86.0), "the left side in rtl");
    assert_eq!(row("scrollbar-gutter: stable; padding: 0 6 0 0", 10), (0.0, 80.0), "added to the padding");
    assert_eq!(row("scrollbar-gutter: sideways", 10), (0.0, 100.0), "a value that cannot be read is auto");
}

// ---- scroll-margin, scroll-padding longhands, snap-stop, per axis -----------

#[test]
fn scroll_margin_and_padding_longhands_are_read() {
    use rf_core::style::{BarWidth, Overscroll};
    let mut ui = Ui::with_threads(1);
    let style = |ui: &mut Ui, css: &str| {
        let (l, _) = list(ui, 2, css, "");
        ui.layout(l).unwrap().style.scroll
    };
    let s = style(&mut ui, "scroll-padding: 1 2 3 4; scroll-padding-top: 9; scroll-padding-inline-start: 7");
    assert_eq!(s.padding, [9.0, 2.0, 3.0, 7.0], "a side and the start side (left)");
    let s = style(&mut ui, "scroll-padding: 1 2 3 4; scroll-padding-inline-start: 7; direction: rtl");
    assert_eq!(s.padding, [1.0, 7.0, 3.0, 4.0], "the start side is the right one in rtl");
    let s = style(&mut ui, "scroll-padding-block: 5 6; scroll-padding-inline: 8");
    assert_eq!(s.padding, [5.0, 8.0, 6.0, 8.0]);
    let s = style(&mut ui, "scroll-margin: 4; scroll-margin-bottom: 1; scroll-margin-inline-end: 2");
    assert_eq!(s.margin(), [4.0, 2.0, 1.0, 4.0]);
    let s = style(&mut ui, "scroll-margin-block-start: 3");
    assert_eq!(s.margin(), [3.0, 0.0, 0.0, 0.0]);
    assert_eq!(style(&mut ui, "").margin_handle, 0, "none: no table value");
    let s = style(&mut ui, "overscroll-behavior: auto contain");
    assert_eq!(s.overscroll, [Overscroll::Auto, Overscroll::Contain], "x, then y");
    let s = style(&mut ui, "overscroll-behavior-x: none; scroll-snap-stop: always; scrollbar-width: thin");
    assert_eq!((s.overscroll, s.snap_stop, s.bar_width), ([Overscroll::None, Overscroll::Auto], true, BarWidth::Thin));
    let s = style(&mut ui, "overscroll-behavior-block: none; scrollbar-width: none");
    assert_eq!((s.overscroll, s.bar_width), ([Overscroll::Auto, Overscroll::None], BarWidth::None));
}

#[test]
fn the_longhands_follow_the_cascade_of_a_sheet() {
    use rf_core::style::Overscroll;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".l { scroll-padding: 10; overscroll-behavior: contain } .l.a { scroll-padding-left: 2; overscroll-behavior-y: none } .l.b.c { scroll-padding: 6 }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    let a = ui.add(Some(root), "box", "width: 50; height: 50; overflow: scroll").unwrap();
    let b = ui.add(Some(root), "box", "width: 50; height: 50; overflow: scroll").unwrap();
    ui.set(a, atoms::CLASS, "l a").unwrap();
    ui.set(b, atoms::CLASS, "l a b c").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let s = |n| ui.layout(n).unwrap().style.scroll;
    assert_eq!((s(a).padding, s(a).overscroll), ([10.0, 10.0, 10.0, 2.0], [Overscroll::Contain, Overscroll::None]));
    assert_eq!(s(b).padding, [6.0; 4], "a later, more specific shorthand wins over the longhand");
}

#[test]
fn scroll_margin_grows_the_box_that_scrolls_into_view() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 20, "", "");
    let row = ui.add(None, "box", "height: 30; flex-shrink: 0; scroll-margin: 10 0 6 0").unwrap();
    ui.insert_child(l, 5, row).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.layout(rows[5]).unwrap().rect.y, 180.0);
    // the new row is at y 150..180; with its margin 140..186
    ui.scroll_into_view(row, ScrollIntoView { block: ScrollAlign::Start, ..Default::default() });
    assert_eq!(ui.scroll_offset(l).1, 140.0);
    ui.scroll_into_view(row, ScrollIntoView { block: ScrollAlign::End, ..Default::default() });
    assert_eq!(ui.scroll_offset(l).1, 86.0);
}

#[test]
fn scroll_margin_moves_the_snap_place() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 20, "scroll-snap-type: y mandatory", "scroll-snap-align: start; scroll-margin-top: 10");
    // the places are 30 k - 10: a burst to 48 rests at 50
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    at(&mut ui, scroll::BURST_GAP, l);
    assert_eq!(at(&mut ui, 1.0, l), (0.0, 50.0));
}

#[test]
fn scroll_snap_stop_always_stops_a_fling() {
    let mut ui = Ui::with_threads(1);
    let (l, rows) = list(&mut ui, 200, "scroll-snap-type: y mandatory", "scroll-snap-align: start");
    let stop = ui.add(None, "box", "height: 30; flex-shrink: 0; scroll-snap-align: start; scroll-snap-stop: always").unwrap();
    ui.insert_child(l, 8, stop).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.layout(rows[8]).unwrap().rect.y, 270.0);
    let lift = swipe(&mut ui, 0.0, 13.0, 10);
    // without the stop it would rest near 130 + 1300 * tau, far past y 240
    assert!(130.0 + 1300.0 * scroll::FLING_TAU as f32 > 300.0);
    assert_eq!(at(&mut ui, lift + 5.0, l), (0.0, 240.0), "it stops at the item with always");
    // from there the next fling goes on
    let lift = swipe(&mut ui, lift + 6.0, 13.0, 10);
    assert!(at(&mut ui, lift + 5.0, l).1 > 370.0);
}

#[test]
fn overscroll_behavior_is_per_axis() {
    let mut ui = Ui::with_threads(1);
    rubber(&mut ui, false);
    // y contains: a vertical scroll stays in the inner list
    let (outer, inner) = nested(&mut ui, "overscroll-behavior-y: contain");
    ui.input(Input::Scroll { dx: 0.0, dy: 100.0, source: ScrollSource::Touchpad });
    ui.input(Input::Scroll { dx: 0.0, dy: 20.0, source: ScrollSource::Touchpad });
    assert_eq!((ui.scroll_offset(inner).1, ui.scroll_offset(outer).1), (30.0, 0.0));
    // x contains: a vertical scroll still goes on to the outer list
    let (outer, inner) = nested(&mut ui, "overscroll-behavior-x: contain");
    ui.input(Input::Scroll { dx: 0.0, dy: 100.0, source: ScrollSource::Touchpad });
    ui.input(Input::Scroll { dx: 0.0, dy: 20.0, source: ScrollSource::Touchpad });
    assert_eq!((ui.scroll_offset(inner).1, ui.scroll_offset(outer).1), (30.0, 20.0));
    // two values: x, then y
    let (outer, _) = nested(&mut ui, "overscroll-behavior: auto none");
    ui.input(Input::Scroll { dx: 0.0, dy: 100.0, source: ScrollSource::Touchpad });
    ui.input(Input::Scroll { dx: 0.0, dy: 20.0, source: ScrollSource::Touchpad });
    assert_eq!(ui.scroll_offset(outer).1, 0.0);
}

// ---- scrollbar-width, scrollbar-color ---------------------------------------

#[test]
fn scrollbar_width_and_color_style_the_bar() {
    use crate::scrollbar::{ScrollbarStyle, THIN_SIZE};
    let bar = |css: &str| {
        let mut ui = Ui::with_threads(1);
        let (l, _) = list(&mut ui, 10, css, "");
        let b = ui.frame.layout(l).unwrap().bar();
        let shown = ui.frame.bars(ui.frame.layout(l).unwrap(), (0.0, 0.0))[0].is_some();
        (b, shown)
    };
    assert_eq!(bar(""), (ScrollbarStyle::DEFAULT, true));
    let (thin, shown) = bar("scrollbar-width: thin");
    assert!(shown);
    assert_eq!((thin.size, thin.hover_size), (THIN_SIZE, THIN_SIZE + 3.0));
    let (none, shown) = bar("scrollbar-width: none");
    assert!(!shown && none.size == 0.0 && none.strip() == 0.0, "no bar, and it takes nothing");
    let (c, _) = bar("scrollbar-color: #ff0000 #00ff0080");
    assert_eq!((c.color, c.track_color), (0xFFFF_0000, 0x8000_FF00));
    assert_ne!(c.hover_color, c.color, "the hover color follows the thumb");
    assert_eq!(bar("scrollbar-color: auto").0, ScrollbarStyle::DEFAULT);
    // none keeps no gutter: the rows get the whole width
    let mut ui = Ui::with_threads(1);
    let (_, rows) = list(&mut ui, 10, "scrollbar-gutter: stable; scrollbar-width: none", "");
    assert_eq!(ui.screen_rect(rows[0]).unwrap().width, 100.0);
    // the skin's thin size
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("skin", ":root { --rf-scrollbar-thin-size: 2 }").unwrap();
    let (l, _) = list(&mut ui, 10, "scrollbar-width: thin", "");
    assert_eq!(ui.frame.layout(l).unwrap().bar().size, 2.0);
}

#[test]
fn webkit_scrollbar_rules_style_the_bar() {
    use crate::scrollbar::ScrollbarStyle;
    let bar = |sheet: &str| {
        let mut ui = Ui::with_threads(1);
        // (a warning of the sheet comes back as an error; the rest of the sheet loads)
        let mut w: Vec<String> = ui.set_stylesheet("t", sheet).err().into_iter().flatten().map(|d| d.message).collect();
        let (l, _) = list(&mut ui, 10, "", "");
        ui.set(l, atoms::CLASS, "list").unwrap();
        ui.update(200.0, 200.0);
        w.extend(ui.take_warnings());
        let b = ui.frame.layout(l).unwrap().bar();
        let shown = ui.frame.bars(ui.frame.layout(l).unwrap(), (0.0, 0.0))[0].is_some();
        (b, shown, w)
    };
    // display: none hides the bar; the list still scrolls
    let (b, shown, w) = bar(".list::-webkit-scrollbar { display: none }");
    assert!(!shown && b.size == 0.0 && w.is_empty(), "{w:?}");
    // the size, the thumb, the track and the states of the thumb
    let (b, shown, w) = bar(
        ".list::-webkit-scrollbar { width: 8px; height: 4px; background: #00000010 }
         .list::-webkit-scrollbar-thumb { background: #ff0000; border-radius: 3px; border: 2px solid transparent; background-clip: padding-box }
         .list::-webkit-scrollbar-thumb:hover { background-color: #00ff00 }
         .list::-webkit-scrollbar-thumb:active { background-color: #0000ff }
         .list::-webkit-scrollbar-corner { background: transparent }",
    );
    assert!(shown && w.is_empty(), "{w:?}");
    assert_eq!((b.size, b.hover_size, b.radius), (8.0, 8.0, Some(3.0)));
    assert_eq!((b.color, b.hover_color, b.active_color, b.track_color), (0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0x1000_0000));
    // the track rule
    let (b, _, _) = bar(".list::-webkit-scrollbar-track { background-color: #00ff0040 }");
    assert_eq!(b.track_color, 0x4000_FF00);
    // a property the parts do not take is a warning
    let (b, _, w) = bar(".list::-webkit-scrollbar-thumb { color: red }");
    assert_eq!(b, ScrollbarStyle::DEFAULT);
    assert!(w.iter().any(|m| m.contains("does nothing")), "{w:?}");
    // a rule without an element is for every scroll container
    let (b, shown, _) = bar("::-webkit-scrollbar { display: none }");
    assert!(!shown && b.size == 0.0);
}

#[test]
fn a_webkit_scrollbar_rule_that_comes_later_restyles_the_bar() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = list(&mut ui, 10, "", "");
    ui.set(l, atoms::CLASS, "list").unwrap();
    ui.update(200.0, 200.0);
    assert!(ui.frame.bars(ui.frame.layout(l).unwrap(), (0.0, 0.0))[0].is_some());
    ui.set_stylesheet("t", ".list::-webkit-scrollbar { display: none }").unwrap();
    ui.update(200.0, 200.0);
    assert!(ui.frame.bars(ui.frame.layout(l).unwrap(), (0.0, 0.0))[0].is_none());
    ui.set_stylesheet("t", "").unwrap();
    ui.update(200.0, 200.0);
    assert!(ui.frame.bars(ui.frame.layout(l).unwrap(), (0.0, 0.0))[0].is_some());
}

#[test]
fn scrollbar_color_is_inherited_and_restyles_the_bars_inside() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".blue { scrollbar-color: #0000ff #000000 } .green { scrollbar-color: #00ff00 #000000 }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    ui.set(root, atoms::CLASS, "blue").unwrap();
    let outer = ui.add(Some(root), "box", "width: 100; height: 100").unwrap();
    let l = ui.add(Some(outer), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll").unwrap();
    for _ in 0..10 {
        ui.add(Some(l), "box", "height: 30; flex-shrink: 0").unwrap();
    }
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.frame.layout(l).unwrap().bar().color, 0xFF00_00FF, "from the root");
    ui.set(root, atoms::CLASS, "green").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.frame.layout(l).unwrap().bar().color, 0xFF00_FF00, "a change reaches the bar below");
    ui.set(root, atoms::CLASS, "").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.frame.layout(l).unwrap().bar(), crate::scrollbar::ScrollbarStyle::DEFAULT);
}

// ---- the viewport: the root scrolls like a page ------------------------------

/// A page of the HTML preset: html and body as high as the window, a
/// sticky bar, 2000 px of page, a card at the end and a fixed node.
const PAGE: &str = r#"<html><head><style>
html, body { margin: 0; height: 100%; }
.bar { position: sticky; top: 0; height: 52px; }
.tall { height: 2000px; }
.card { height: 40px; }
.pin { position: fixed; bottom: 0; left: 0; width: 100px; height: 30px; }
</style></head>
<body>
  <div class="bar">a sticky bar</div>
  <div class="tall">2000 px of page</div>
  <div id="card" class="card">a card</div>
  <div class="pin">fixed</div>
</body></html>"#;

const PAGE_SIZE: (f32, f32) = (412.0, 839.0);

fn page(markup: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(PAGE_SIZE.0, PAGE_SIZE.1);
    (ui, root)
}

fn page_at(ui: &mut Ui, t: f64, node: NodeId) -> (f32, f32) {
    ui.set_time(t);
    ui.update(PAGE_SIZE.0, PAGE_SIZE.1);
    ui.scroll_offset(node)
}

fn one(ui: &Ui, sel: &str) -> NodeId {
    ui.select(sel).unwrap()[0]
}

#[test]
fn the_root_scrolls_like_a_page() {
    let (mut ui, root) = page(PAGE);
    let (bar, card, pin) = (one(&ui, ".bar"), one(&ui, "#card"), one(&ui, ".pin"));
    assert_eq!(ui.frame.max_scroll(root), (0.0, 2092.0 - 839.0), "the page is taller than the window");
    // the wheel scrolls the page (there is no scroll container of its own)
    ui.input(Input::PointerMove { x: 200.0, y: 400.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 500.0 });
    assert_eq!(page_at(&mut ui, 1.0, root), (0.0, 500.0));
    assert_eq!(ui.screen_rect(bar).unwrap().y, 0.0, "the sticky bar stays at the top");
    assert_eq!(ui.screen_rect(pin).unwrap().y, 809.0, "the fixed node stays at the bottom");
    assert_eq!(ui.screen_rect(card).unwrap().y, 2052.0 - 500.0);
    // wheel notches glide to the end, where the card shows and is hit
    for _ in 0..30 {
        ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    }
    assert_eq!(page_at(&mut ui, 3.0, root).1, 1253.0);
    let r = ui.screen_rect(card).unwrap();
    assert_eq!(r.y, 2052.0 - 1253.0);
    assert!(r.y + r.height <= 839.0);
    let hit = ui.hit_test(10.0, r.y + 5.0).unwrap();
    assert!(hit == card || ui.context().tree().is_ancestor(card, hit), "the card takes the pointer");
    assert_eq!(ui.screen_rect(pin).unwrap().y, 809.0);
    // the scroll APIs work on the root
    ui.scroll_to(root, ScrollOptions { y: Some(0.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    assert_eq!(ui.scroll_offset(root), (0.0, 0.0));
    ui.scroll_into_view(card, ScrollIntoView { block: ScrollAlign::Start, behavior: ScrollBehavior::Instant, ..Default::default() });
    assert_eq!(ui.scroll_offset(root), (0.0, 1253.0), "as far as the page goes");
    // the page has a scroll bar, at the right edge of the window
    let bars = ui.frame.bars(ui.frame.layout(root).unwrap(), ui.scroll_offset(root));
    assert!(bars[0].is_some() && bars[1].is_none(), "{bars:?}");
    // (the thumb is a thin rectangle at the right edge)
    let list = ui.display_list().flatten();
    let drawn = list.cmds.iter().any(|c| matches!(c, rf_render::Cmd::Rect { rect, .. } if rect.x > 400.0 && rect.width < 12.0));
    assert!(drawn, "the bar is drawn");
}

#[test]
fn the_root_scrolls_with_keys_and_fingers() {
    let (mut ui, root) = page(PAGE);
    let key = |ui: &mut Ui, key: Key| ui.input(Input::Key { key, pressed: true, mods: Modifiers::default() });
    // nothing is focused and the pointer is not in the window: keys page the page
    key(&mut ui, Key::PageDown);
    assert_eq!(ui.scroll_target(root).1, 839.0 * 0.875);
    key(&mut ui, Key::End);
    assert_eq!(page_at(&mut ui, 1.0, root).1, 1253.0);
    key(&mut ui, Key::Home);
    assert_eq!(page_at(&mut ui, 2.0, root).1, 0.0);
    key(&mut ui, Key::Char(' '));
    assert_eq!(page_at(&mut ui, 3.0, root).1, 839.0 * 0.875, "Space is a page");
    key(&mut ui, Key::Up);
    assert_eq!(page_at(&mut ui, 4.0, root).1, 839.0 * 0.875 - 40.0);
    // a finger on a touch screen drags the page and flings it on
    ui.scroll_to(root, ScrollOptions { y: Some(0.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.input(Input::PointerMove { x: 200.0, y: 400.0 });
    ui.set_time(10.0);
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    for i in 1..=10 {
        ui.set_time(10.0 + i as f64 * 0.01);
        ui.input(Input::Scroll { dx: 0.0, dy: 10.0, source: ScrollSource::Touch });
    }
    ui.set_time(10.11);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    assert_eq!(ui.scroll_offset(root).1, 100.0);
    assert!(ui.is_animating(), "it flings on");
    let rest = page_at(&mut ui, 15.0, root).1;
    assert!(rest > 400.0 && rest <= 1253.0, "{rest}");
    assert!(!ui.is_animating());
    // and a finger's pointer drag (Input::Pointer) scrolls the page too
    ui.scroll_to(root, ScrollOptions { y: Some(0.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    let finger = |ui: &mut Ui, t: f64, phase: PointerPhase, y: f32| {
        ui.set_time(t);
        ui.input(Input::Pointer(PointerEvent { phase, x: 200.0, y, kind: PointerKind::Touch, id: 1, ..Default::default() }))
    };
    finger(&mut ui, 20.0, PointerPhase::Down, 600.0);
    for i in 1..=10 {
        finger(&mut ui, 20.0 + i as f64 * 0.05, PointerPhase::Move, 600.0 - i as f32 * 30.0);
    }
    finger(&mut ui, 21.0, PointerPhase::Move, 300.0);
    finger(&mut ui, 21.5, PointerPhase::Up, 300.0);
    assert_eq!(page_at(&mut ui, 25.0, root).1, 300.0 - TOUCH_SLOP, "it follows the finger (the slop is not scrolled)");
}

/// A page with a list of its own: the list takes the wheel first, and the
/// page goes on when the list is at its end (scroll chaining), unless the
/// list says `overscroll-behavior: contain`.
#[test]
fn a_list_in_the_page_chains_to_the_page() {
    let markup = |list_css: &str| {
        format!(
            r#"<html><head><style>
html, body {{ margin: 0 }}
.list {{ height: 200px; overflow-y: auto; {list_css} }}
.row {{ height: 50px }}
.tall {{ height: 1500px }}
</style></head><body>
  <div class="list"><div class="row">1</div><div class="row">2</div><div class="row">3</div><div class="row">4</div><div class="row">5</div><div class="row">6</div></div>
  <div class="tall">more page</div>
</body></html>"#
        )
    };
    let (mut ui, root) = page(&markup(""));
    rubber(&mut ui, false);
    let list = one(&ui, ".list");
    ui.input(Input::PointerMove { x: 100.0, y: 100.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 80.0 });
    assert_eq!((ui.scroll_offset(list).1, ui.scroll_offset(root).1), (80.0, 0.0), "the list first");
    ui.input(Input::Wheel { dx: 0.0, dy: 80.0 });
    assert_eq!((ui.scroll_offset(list).1, ui.scroll_offset(root).1), (100.0, 0.0), "the list is at its end");
    ui.input(Input::Wheel { dx: 0.0, dy: 80.0 });
    assert_eq!((ui.scroll_offset(list).1, ui.scroll_offset(root).1), (100.0, 80.0), "then the page");

    let (mut ui, root) = page(&markup("overscroll-behavior: contain"));
    rubber(&mut ui, false);
    let list = one(&ui, ".list");
    ui.input(Input::PointerMove { x: 100.0, y: 100.0 });
    for _ in 0..4 {
        ui.input(Input::Wheel { dx: 0.0, dy: 80.0 });
    }
    assert_eq!((ui.scroll_offset(list).1, ui.scroll_offset(root).1), (100.0, 0.0), "contain keeps the scroll in the list");
    // outside the list the wheel scrolls the page
    ui.input(Input::PointerMove { x: 100.0, y: 400.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 80.0 });
    assert_eq!(ui.scroll_offset(root).1, 80.0);
}

/// CSS Overflow: the `overflow` of the root, or of `body` when the root's
/// is `visible`, is the viewport's. `hidden` there stops the page from
/// scrolling by the user; `body` itself then does not clip.
#[test]
fn the_overflow_of_html_or_body_is_the_viewports() {
    for (css, scrolls) in [("", true), ("body { overflow: hidden }", false), ("html { overflow: hidden }", false), ("body { overflow-x: hidden }", true), ("html { overflow: clip }", false)] {
        let (mut ui, root) = page(&PAGE.replace("</style>", &format!("{css}</style>")));
        let body = one(&ui, "body");
        ui.input(Input::PointerMove { x: 200.0, y: 400.0 });
        ui.input(Input::Wheel { dx: 0.0, dy: 300.0 });
        assert_eq!(ui.scroll_offset(root).1 > 0.0, scrolls, "{css:?}");
        if css.starts_with("body") {
            let l = ui.layout(body).unwrap();
            assert!(!l.style.paint.clip && l.style.layout.overflow == rf_layout::Overflow::Visible, "{css:?}: body gave its overflow away");
        }
    }
    // a change of body's overflow reaches the root, and back
    let (mut ui, root) = page(PAGE);
    let body = one(&ui, "body");
    let mode = |ui: &Ui| ui.layout(root).unwrap().style.layout.overflow;
    assert_eq!(mode(&ui), rf_layout::Overflow::Scroll);
    ui.set_style(body, "overflow: hidden").unwrap();
    ui.update(PAGE_SIZE.0, PAGE_SIZE.1);
    assert_eq!(mode(&ui), rf_layout::Overflow::Hidden);
    assert!(!ui.layout(body).unwrap().style.paint.clip);
    ui.frame.invalidate();
    ui.update(PAGE_SIZE.0, PAGE_SIZE.1);
    assert_eq!(mode(&ui), rf_layout::Overflow::Hidden, "the same after a full update");
    ui.set_style(body, "overflow: visible").unwrap();
    ui.update(PAGE_SIZE.0, PAGE_SIZE.1);
    assert_eq!(mode(&ui), rf_layout::Overflow::Scroll);
    // the root's own overflow wins: body keeps its own
    ui.set_style(root, "overflow: hidden").unwrap();
    ui.set_style(body, "overflow: auto").unwrap();
    ui.update(PAGE_SIZE.0, PAGE_SIZE.1);
    assert_eq!((mode(&ui), ui.layout(body).unwrap().style.layout.overflow), (rf_layout::Overflow::Hidden, rf_layout::Overflow::Scroll));
}

/// An app's root (no preset) is the viewport too when it fills the window:
/// it scrolls when its content does not fit. It draws no clip of its own
/// (the window is the clip), so an app whose content fits draws what it
/// drew before. A root with a size of its own that is not the window's is
/// a plain box.
#[test]
fn an_app_root_that_fills_the_window_is_the_viewport() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    let mut rows: Vec<NodeId> = (0..5).map(|_| ui.add(Some(root), "box", "height: 30; flex-shrink: 0; background-color: #334455").unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let clips = |ui: &mut Ui| ui.display_list().flatten().cmds.iter().filter(|c| matches!(c, rf_render::Cmd::PushClip { .. })).count();
    assert_eq!((ui.frame.max_scroll(root), clips(&mut ui)), ((0.0, 0.0), 0), "it fits: the window is the clip");
    rows.extend((0..5).map(|_| ui.add(Some(root), "box", "height: 30; flex-shrink: 0; background-color: #334455").unwrap()));
    ui.update(200.0, 200.0);
    assert_eq!((ui.frame.max_scroll(root), clips(&mut ui)), ((0.0, 100.0), 1), "it scrolls: a clip, and the bar on top");
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 60.0 });
    assert_eq!(ui.scroll_offset(root), (0.0, 60.0));
    ui.update(200.0, 200.0);
    assert_eq!(ui.screen_rect(rows[2]).unwrap().y, 0.0);
    // a root of another size is a plain box
    ui.set_style(root, "flex-direction: column; height: 400").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.layout(root).unwrap().style.layout.overflow, rf_layout::Overflow::Visible);
    ui.set_style(root, "flex-direction: column; overflow: hidden").unwrap();
    ui.update(200.0, 200.0);
    ui.set_scroll_offset(root, 0.0, 0.0);
    ui.input(Input::Wheel { dx: 0.0, dy: 60.0 });
    assert_eq!(ui.scroll_offset(root), (0.0, 0.0), "overflow: hidden on the root: no scrolling");
}

/// A sticky node inside a box with no box of its own (`display:
/// contents`, `<show>`): it finds the scroll container (the page) and its
/// containing block through it, sticks, is drawn and takes the pointer.
#[test]
fn a_sticky_node_in_a_contents_box_sticks() {
    let markup = r#"<html><head><style>
html, body { margin: 0; }
.shell { display: flex; flex-direction: column; min-height: 100vh; }
.bar { position: sticky; top: 0; height: 40px; background: #036; z-index: 2; }
.bar2 { top: 40px; background: #c1c403; }
.slide { transition: top 300ms ease; background: #a10; }
.tall { height: 2000px; }
</style></head>
<body>
  <div class="shell">
    <show when={true}><div class="bar" id="in-contents" on-click="bar">in a contents box</div></show>
    <div style="display: contents"><div class="bar bar2" id="in-div" style="top: 120px">in a div with display: contents</div></div>
    <div class="bar bar2" id="plain">a plain child</div>
    <div class="bar slide" id="transition" style="top: 80px">with transition: top</div>
    <div class="tall"></div>
  </div>
</body></html>"#;
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(300.0, 300.0);
    ui.set_scroll_offset(root, 0.0, 300.0);
    ui.update(300.0, 300.0);
    let at = |ui: &Ui, id: &str| ui.screen_rect(ui.find(id).unwrap()).unwrap().y;
    assert_eq!([at(&ui, "in-contents"), at(&ui, "in-div"), at(&ui, "plain"), at(&ui, "transition")], [0.0, 120.0, 40.0, 80.0]);
    // it is drawn there: a rectangle of its color at the top of the window
    let list = ui.display_list().flatten();
    let drawn = list.cmds.iter().any(|c| matches!(c, rf_render::Cmd::Rect { rect, fill: rf_render::Fill::Solid(0xFF00_3366), .. } if rect.y == 0.0 && rect.height == 40.0));
    assert!(drawn, "the bar in the contents box is drawn at the top");
    // and it takes the pointer
    let hit = ui.hit_test(10.0, 10.0).unwrap();
    let bar = ui.find("in-contents").unwrap();
    assert!(hit == bar || ui.context().tree().is_ancestor(bar, hit), "the bar is hit");
}

/// `position: sticky` with `bottom: 0` (and `right: 0`) sticks to the end
/// edge of its scroll container while its place in the flow is below (or
/// right of) the view, and settles back in the flow when the container
/// scrolls there: in the page (the viewport) and in an `overflow: auto` box.
#[test]
fn sticky_bottom_and_right_stick_to_the_end_edge() {
    // the port's probe: a 1000 px block, then a dock 62 high at the end of the page
    let page = r#"<html><body style="margin: 0">
<div class="col" style="display: flex; flex-direction: column; min-height: 100%">
  <div class="tall" style="height: 1000px"></div>
  <div id="dock" style="position: sticky; bottom: 0; height: 62px; margin-top: auto; flex: none; background: red"></div>
</div>
</body></html>"#;
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 752.0);
    let dock = ui.find("dock").unwrap();
    let y = |ui: &Ui| ui.screen_rect(dock).unwrap().y;
    assert_eq!(y(&ui), 690.0, "at the bottom edge of the window");
    ui.set_scroll_offset(root, 0.0, 200.0);
    ui.update(400.0, 752.0);
    assert_eq!(y(&ui), 690.0, "still there while the page scrolls");
    ui.set_scroll_offset(root, 0.0, 310.0);
    ui.update(400.0, 752.0);
    assert_eq!((ui.scroll_offset(root).1, y(&ui)), (310.0, 690.0), "at the end it is in its place in the flow");
    // the same after a full update
    ui.frame.invalidate();
    ui.update(400.0, 752.0);
    assert_eq!(y(&ui), 690.0);
    ui.set_scroll_offset(root, 0.0, 0.0);
    ui.update(400.0, 752.0);
    assert_eq!(y(&ui), 690.0);

    // a scroll container: a row that sticks to the bottom, a cell that sticks to the right
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let list = ui.add(Some(root), "box", "flex-direction: column; width: 100; height: 100; overflow: auto").unwrap();
    let wide = ui.add(Some(list), "box", "flex-direction: row; height: 300; width: 300; flex-shrink: 0").unwrap();
    ui.add(Some(wide), "box", "width: 250; flex-shrink: 0").unwrap();
    let side = ui.add(Some(wide), "box", "position: sticky; right: 0; width: 20; flex-shrink: 0").unwrap();
    let foot = ui.add(Some(list), "box", "position: sticky; bottom: 0; height: 20; flex-shrink: 0").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let at = |ui: &Ui, n: NodeId| { let r = ui.screen_rect(n).unwrap(); (r.x, r.y) };
    assert_eq!(at(&ui, foot), (0.0, 80.0), "the foot at the bottom of the view");
    assert_eq!(at(&ui, side).0, 80.0, "the side at the right of the view");
    ui.set_scroll_offset(list, 200.0, 220.0);
    ui.update(200.0, 200.0);
    assert_eq!(ui.scroll_offset(list), (200.0, 220.0));
    assert_eq!(at(&ui, foot), (-200.0 + 0.0, 300.0 - 220.0), "at the end: in its place");
    assert_eq!(at(&ui, side).0, 250.0 - 200.0, "at the end: in its place");
    ui.set_scroll_offset(list, 50.0, 100.0);
    ui.update(200.0, 200.0);
    assert_eq!((at(&ui, foot).1, at(&ui, side).0), (80.0, 80.0));

    // a box that only clips (`overflow: clip`, `contain: paint`) is no
    // scroll container: the dock in it sticks to the window, as in Chromium
    for clip in ["overflow: clip", "contain: paint", "overflow-x: clip"] {
        let page = format!(
            r#"<html><body style="margin: 0"><div style="{clip}"><div style="display: flex; flex-direction: column">
  <div style="height: 1000px"></div>
  <div id="dock" style="position: sticky; bottom: 0; height: 62px; flex: none"></div>
</div></div></body></html>"#
        );
        let mut ui = Ui::with_threads(1);
        ui.use_html_preset();
        let root = ui.load_markup(&page).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(400.0, 752.0);
        let dock = ui.find("dock").unwrap();
        assert_eq!(ui.screen_rect(dock).unwrap().y, 690.0, "{clip}");
    }
}

/// With the HTML preset the tree dump prints a sticky node, and what is in
/// it, where it sticks now, as getBoundingClientRect gives, with the scroll
/// offsets left out as everywhere in the dump. Other nodes print as before;
/// without the preset nothing changes.
#[test]
fn the_dump_of_a_page_has_sticky_nodes_where_they_stick() {
    let page = r#"<html><body style="margin: 0">
<div class="col" style="display: flex; flex-direction: column; min-height: 100%">
  <div class="tall" style="height: 1000px"></div>
  <div class="dock" style="position: sticky; bottom: 0; height: 62px; margin-top: auto; flex: none">buy</div>
  <div class="list" style="height: 100px; overflow: auto">
    <div class="head" style="position: sticky; top: 0; height: 20px"><span class="in">head</span></div>
    <div class="rows" style="height: 500px"></div>
  </div>
</div>
</body></html>"#;
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 752.0);
    let line = |ui: &Ui, class: &str| ui.dump_tree().lines().find(|l| l.trim_start().starts_with(&format!("div .{class} "))).unwrap_or_else(|| panic!("no .{class}")).trim().to_string();
    let rect = |line: &str| line[line.find('[').unwrap()..=line.find(']').unwrap()].to_string();
    assert_eq!(rect(&line(&ui, "dock")), "[0 690 400x62]", "at the window's bottom edge, as in Chromium");
    assert_eq!(rect(&line(&ui, "tall")), "[0 0 400x1000]", "the others as before");
    let (head, rows) = (rect(&line(&ui, "head")), rect(&line(&ui, "rows")));
    assert_eq!(head, "[0 1062 400x20]");
    // the list scrolls 100: the head sticks at the top of its view
    let list = ui.select(".list").unwrap()[0];
    ui.set_scroll_offset(list, 0.0, 100.0);
    ui.update(400.0, 752.0);
    assert_eq!(rect(&line(&ui, "head")), "[0 1162 400x20]");
    let inner = ui.dump_tree().lines().find(|l| l.contains("span .in")).unwrap().to_string();
    assert!(inner.contains("[0 1162 "), "what is in it moves with it: {inner}");
    assert_eq!(rect(&line(&ui, "rows")), rows, "the rows keep their place (no scroll offsets)");
    // the page scrolls to its end: the dock is in its place in the flow
    ui.set_scroll_offset(root, 0.0, 10_000.0);
    ui.update(400.0, 752.0);
    assert_eq!(rect(&line(&ui, "dock")), "[0 1000 400x62]");

    // without the preset the dump keeps the place in the flow
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.add(Some(root), "box", "height: 1000; flex-shrink: 0").unwrap();
    let dock = ui.add(Some(root), "box", "position: sticky; bottom: 0; height: 62; flex-shrink: 0").unwrap();
    ui.set(dock, "class", "dock").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 752.0);
    assert_eq!(ui.screen_rect(dock).unwrap().y, 690.0);
    assert!(ui.dump_tree().contains("box .dock [0 1000 400x62]"));
}
