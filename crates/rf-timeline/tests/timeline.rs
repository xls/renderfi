//! Timeline tests. Everything runs headless: build the view, feed input
//! events, and look at the model, the events and the nodes.

mod common;

use common::{DARK, Harness, LIGHT};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Value};
use rf_timeline::{BlendMode, Event, Interp, Mode, Timeline, demo};

const W: f32 = 1600.0;
const H: f32 = 560.0;
const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, logo: false };

fn demo_view() -> Harness {
    Harness::new(demo::timeline(), DARK, W, H)
}

/// The key nodes of a property row, by the row's number in the list (0 = first row).
fn keys_of(h: &Harness, track: usize, prop: usize) -> Vec<NodeId> {
    let mut all = h.nodes_of_type("tl-key").into_iter();
    let mut out = Vec::new();
    for (t, p, property) in h.model.properties() {
        if !h.model.tracks[t].expanded {
            continue;
        }
        let nodes: Vec<NodeId> = all.by_ref().take(property.keys().len()).collect();
        if (t, p) == (track, prop) {
            out = nodes;
        }
    }
    out
}

fn selected(model: &Timeline) -> Vec<(usize, usize, f64)> {
    model.properties().flat_map(|(t, p, prop)| prop.keys().iter().filter(|k| k.selected).map(move |k| (t, p, k.time))).collect()
}

fn text_node(h: &Harness, text: &str) -> NodeId {
    h.nodes_of_type("text").into_iter().find(|&n| h.ui.get(n, "text").unwrap().as_str() == Some(text)).unwrap_or_else(|| panic!("no text '{text}'"))
}

fn src(h: &Harness, node: NodeId) -> String {
    h.ui.get(node, "src").unwrap().as_str().unwrap().to_string()
}

#[test]
fn builds_rows_keys_and_clips_without_warnings() {
    for theme in [DARK, LIGHT] {
        let mut h = Harness::new(demo::timeline(), theme, W, H);
        let warnings = h.ui.take_warnings();
        assert!(warnings.is_empty(), "{warnings:#?}");
        // the two open layers show their 16 keys; each key sits at its frame
        let keys = h.nodes_of_type("tl-key");
        assert_eq!(keys.len(), 16);
        let opacity = keys_of(&h, 0, 1);
        assert_eq!(opacity.len(), 4);
        let x = h.center(opacity[1]).0;
        assert!((x - h.x_of(20.0)).abs() < 1.0, "{x} vs {}", h.x_of(20.0));
        // the icon shows the interpolation: linear in and out, then eased
        assert_eq!(src(&h, opacity[0]), "tl-key-ll");
        assert_eq!(src(&h, opacity[1]), "tl-key-ee");
        assert_eq!(src(&h, opacity[2]), "tl-key-lh");
        // the list and the lanes are the same rows at the same height
        let (rows, lanes) = (h.ui.find_by_class("tl-row"), h.ui.find_by_class("tl-lane"));
        assert_eq!(rows.len(), 11);
        assert_eq!(rows.len(), lanes.len());
        for (row, lane) in rows.iter().zip(&lanes) {
            assert_eq!((h.rect(*row).y, h.rect(*row).height), (h.rect(*lane).y, h.rect(*lane).height));
        }
        // the time code and the value at the playhead
        let dump = h.ui.dump_tree();
        assert!(dump.contains("text=\"0:00:02:12\"") && dump.contains("text=\"00062 (25.00 fps)\""), "{dump}");
        assert!(dump.contains("text=\"100%\""));
        // idle: nothing to do
        assert!(!h.frame().1, "an idle timeline makes no work");
    }
}

#[test]
fn click_shift_click_and_empty_click_select_keys() {
    let mut h = demo_view();
    let position = keys_of(&h, 0, 0);
    h.click(h.center(position[1]));
    assert_eq!(selected(&h.model), [(0, 0, 30.0)]);
    assert_eq!(h.ui.get(position[1], "checked"), Ok(Value::Bool(true)));
    assert!(h.events.contains(&Event::SelectionChanged));
    // Shift adds, Ctrl takes away
    h.click_with(h.center(position[2]), SHIFT);
    assert_eq!(selected(&h.model).len(), 2);
    h.click_with(h.center(position[1]), CTRL);
    assert_eq!(selected(&h.model), [(0, 0, 110.0)]);
    // a plain click on another key selects only it
    h.click(h.center(position[3]));
    assert_eq!(selected(&h.model), [(0, 0, 170.0)]);
    // a click on the empty lane selects nothing
    let at = (h.x_of(140.0), h.center(position[3]).1);
    h.click(at);
    assert!(selected(&h.model).is_empty());
    assert_eq!(h.ui.get(position[3], "checked"), Ok(Value::Bool(false)));
}

#[test]
fn selecting_and_hovering_keys_needs_no_layout() {
    let mut h = demo_view();
    let position = keys_of(&h, 0, 0);
    h.move_to(h.center(position[0]));
    assert!(!h.frame().0.relayout, "hover is paint only");
    h.press(h.center(position[1]), PointerButton::Primary, Modifiers::default());
    assert!(!h.frame().0.relayout, "selection is paint only");
    h.release(h.center(position[1]));
}

#[test]
fn a_marquee_selects_the_keys_inside() {
    let mut h = demo_view();
    let (position, opacity) = (keys_of(&h, 0, 0), keys_of(&h, 0, 1));
    // from left of frame 15 in the Position row to frame 120 in the Opacity row
    let from = (h.x_of(15.0), h.rect(position[0]).y - 2.0);
    let to = (h.x_of(120.0), h.rect(opacity[0]).y + 12.0);
    h.drag_to(from, to);
    // the box shows while dragging
    let marquee = h.rect(h.node("tl-marquee"));
    assert!((marquee.width - (to.0 - from.0)).abs() < 1.0 && marquee.height > 20.0, "{marquee:?}");
    h.release(to);
    h.settle();
    assert_eq!(selected(&h.model), [(0, 0, 30.0), (0, 0, 110.0), (0, 1, 20.0)]);
    assert_eq!(h.rect(h.node("tl-marquee")).width, 0.0, "the box is hidden again");
}

#[test]
fn dragging_keys_moves_all_selected_and_snaps() {
    let mut h = demo_view();
    let position = keys_of(&h, 0, 0);
    h.click(h.center(position[1]));
    h.click_with(h.center(position[2]), SHIFT);
    // drag the key at frame 30 to about frame 41.3: whole frames
    let from = h.center(position[1]);
    h.drag(from, (h.x_of(41.3), from.1));
    let times: Vec<f64> = h.model.tracks[0].properties[0].keys().iter().map(|k| k.time).collect();
    assert_eq!(times, [0.0, 41.0, 121.0, 170.0, 200.0]);
    assert!(h.events.contains(&Event::KeysChanged));
    // the nodes follow
    let position = keys_of(&h, 0, 0);
    assert!((h.center(position[1]).0 - h.x_of(41.0)).abs() < 1.0);
    // near the playhead (frame 62) a key snaps onto it
    h.click(h.center(position[1]));
    let from = h.center(position[1]);
    h.drag(from, (h.x_of(62.0) + 4.0, from.1));
    assert_eq!(h.model.tracks[0].properties[0].keys()[1].time, 62.0);
}

#[test]
fn a_key_dragged_onto_another_replaces_it() {
    let mut h = demo_view();
    let opacity = keys_of(&h, 0, 1);
    let from = h.center(opacity[0]);
    h.drag(from, (h.x_of(20.0), from.1));
    let keys = h.model.tracks[0].properties[1].keys();
    assert_eq!(keys.len(), 3);
    assert_eq!((keys[0].time, keys[0].value[0]), (20.0, 0.0));
    assert_eq!(keys_of(&h, 0, 1).len(), 3);
}

#[test]
fn the_key_menu_sets_the_interpolation() {
    let mut h = demo_view();
    let opacity = keys_of(&h, 0, 1);
    // right-click: the key is selected and the menu opens
    let at = h.center(opacity[0]);
    h.press(at, PointerButton::Secondary, Modifiers::default());
    h.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Secondary });
    h.settle();
    assert_eq!(selected(&h.model), [(0, 1, 0.0)]);
    assert!(h.widgets.popup_open());
    let item = h.nodes_of_type("popup-text").into_iter().find(|&n| h.ui.get(n, "text").unwrap().as_str() == Some("Easy Ease")).map(|n| h.ui.layout(n).unwrap().rect);
    // the popup is outside the timeline node: find its row by text
    let item = item.or_else(|| {
        let ctx = h.ui.context();
        ctx.tree().iter().find(|n| n.get_set(renderfi::atoms::TEXT).and_then(Value::as_str) == Some("Easy Ease") && h.ui.layout(n.id).is_some_and(|l| l.rect.width > 0.0)).map(|n| h.ui.layout(n.id).unwrap().rect)
    });
    let r = item.expect("the menu has an Easy Ease entry");
    h.click((r.x + 4.0, r.y + r.height / 2.0));
    let key = &h.model.tracks[0].properties[1].keys()[0];
    assert_eq!((key.interp_in, key.interp_out), (Interp::EasyEase, Interp::EasyEase));
    assert_eq!(src(&h, keys_of(&h, 0, 1)[0]), "tl-key-ee");
    assert!(!h.widgets.popup_open());
}

#[test]
fn keyboard_f9_delete_and_stepping() {
    let mut h = demo_view();
    let position = keys_of(&h, 0, 0);
    h.click(h.center(position[4]));
    // F9: easy ease; Shift+F9: only into the key
    h.key(Key::F(9), Modifiers::default());
    let key = h.model.tracks[0].properties[0].keys()[4].clone();
    assert_eq!((key.interp_in, key.interp_out), (Interp::EasyEase, Interp::EasyEase));
    h.click(h.center(position[3]));
    h.key(Key::F(9), SHIFT);
    let key = h.model.tracks[0].properties[0].keys()[3].clone();
    assert_eq!((key.interp_in, key.interp_out), (Interp::EasyEase, Interp::Linear));
    // Delete removes the selected key and its node
    h.key(Key::Delete, Modifiers::default());
    assert_eq!(h.model.tracks[0].properties[0].keys().len(), 4);
    assert_eq!(keys_of(&h, 0, 0).len(), 4);
    // arrows step the playhead, K and J jump to the next and previous key
    h.events.clear();
    h.key(Key::Right, Modifiers::default());
    assert_eq!(h.model.playhead, 63.0);
    assert_eq!(h.events, [Event::Playhead(63.0)]);
    h.key(Key::Char('k'), Modifiers::default());
    assert_eq!(h.model.playhead, 70.0, "the Rotation key at frame 70 is the next one");
    h.key(Key::Char('j'), Modifiers::default());
    assert_eq!(h.model.playhead, 40.0);
}

#[test]
fn the_key_navigator_and_the_stopwatch() {
    let mut h = demo_view();
    // the Opacity row is the third row: its navigator
    let row = h.ui.find_by_class("tl-row")[2];
    let part = |h: &Harness, class: &str| rf_widgets::tree::find_class(&h.ui, row, class).unwrap();
    let arrows: Vec<NodeId> = h.ui.find_by_class("tl-nav-arrow").into_iter().filter(|&n| rf_widgets::tree::inside(&h.ui, n, row)).collect();
    h.click(h.center(arrows[1]));
    assert_eq!(h.model.playhead, 180.0, "the next Opacity key");
    assert_eq!(h.ui.get(part(&h, "tl-nav-key"), "checked"), Ok(Value::Bool(true)), "the playhead is on a key");
    h.click(h.center(arrows[0]));
    h.click(h.center(arrows[0]));
    assert_eq!(h.model.playhead, 0.0);
    // the diamond adds a key at the playhead, or removes the one there
    h.view.set_playhead(&mut h.ui, &h.widgets, &mut h.model, 100.0).unwrap();
    h.settle();
    h.click(h.center(part(&h, "tl-nav-key")));
    assert_eq!(h.model.tracks[0].properties[1].keys().len(), 5);
    assert_eq!(h.model.tracks[0].properties[1].keys()[2].value[0], 100.0);
    h.click(h.center(part(&h, "tl-nav-key")));
    assert_eq!(h.model.tracks[0].properties[1].keys().len(), 4);
    // the stopwatch removes all keys and keeps the value; again: a first key
    h.click(h.center(part(&h, "tl-stopwatch")));
    assert!(!h.model.tracks[0].properties[1].animated());
    assert_eq!(h.model.tracks[0].properties[1].value[0], 100.0);
    assert!(keys_of(&h, 0, 1).is_empty());
    h.click(h.center(part(&h, "tl-stopwatch")));
    assert_eq!(h.model.tracks[0].properties[1].keys().len(), 1);
}

#[test]
fn dragging_a_value_field_sets_a_key_at_the_playhead() {
    let mut h = demo_view();
    // Opacity is 100% at frame 62, between the keys at 20 and 180
    let field = h.ui.find_by_class("tl-value")[2];
    let from = h.center(field);
    h.events.clear();
    h.drag(from, (from.0 - 40.0, from.1));
    let prop = &h.model.tracks[0].properties[1];
    assert_eq!(prop.keys().len(), 5);
    let key = &prop.keys()[2];
    assert_eq!(key.time, 62.0);
    assert!(key.value[0] < 100.0, "{}", key.value[0]);
    assert!(h.events.contains(&Event::ValueChanged { track: 0, property: 1 }));
    assert_eq!(keys_of(&h, 0, 1).len(), 5);
}

#[test]
fn scrubbing_the_ruler_moves_the_playhead_and_the_values() {
    let mut h = demo_view();
    let ruler = h.rect(h.node("tl-ruler"));
    h.events.clear();
    h.press((h.x_of(10.0), ruler.y + 8.0), PointerButton::Primary, Modifiers::default());
    h.settle();
    assert_eq!(h.model.playhead, 10.0);
    assert_eq!(h.events, [Event::Playhead(10.0)]);
    // the playhead line is on the frame, the time code and the values follow
    let line = h.center(h.node("tl-playhead-line")).0;
    assert!((line - h.x_of(10.0)).abs() < 1.0, "{line}");
    let dump = h.ui.dump_tree();
    let opacity = format!("text=\"{}%\"", h.model.tracks[0].properties[1].evaluate(10.0)[0].round());
    assert!(dump.contains("text=\"0:00:00:10\"") && dump.contains(&opacity), "{opacity}");
    h.move_to((h.x_of(20.0), ruler.y + 8.0));
    assert_eq!(h.model.playhead, 20.0);
    h.release((h.x_of(20.0), ruler.y + 8.0));
    // one layout per scrub step, not two
    h.press((h.x_of(30.0), ruler.y + 8.0), PointerButton::Primary, Modifiers::default());
    assert!(h.frame().0.relayout);
    assert!(!h.frame().0.relayout, "a scrub step needs one layout only");
}

#[test]
fn the_wheel_zooms_at_the_pointer_and_pans() {
    let mut h = demo_view();
    let view = h.rect(h.node("tl-view"));
    let at = (h.x_of(100.0), view.y + 30.0);
    let (start, end) = h.view.view_range();
    // Ctrl+wheel up zooms in; the frame under the pointer stays there
    h.wheel(at, -120.0, CTRL);
    let (s, e) = h.view.view_range();
    assert!(e - s < (end - start) * 0.7, "{s}..{e}");
    assert!((h.x_of(100.0) - at.0).abs() < 0.5);
    assert!(h.events.contains(&Event::ViewChanged));
    // the keys moved with the zoom, without being touched
    let position = keys_of(&h, 0, 0);
    assert!((h.center(position[2]).0 - h.x_of(110.0)).abs() < 1.0);
    // the ruler shows the same range
    assert_eq!(h.ui.get(h.node("tl-ruler"), "start").unwrap().as_f32().map(|v| (v * 100.0).round()), Some((s as f32 * 100.0).round()));
    // the wheel pans
    h.wheel(at, 50.0, Modifiers::default());
    let (s2, e2) = h.view.view_range();
    assert!(s2 > s && ((e2 - s2) - (e - s)).abs() < 1e-9);
    // zooming out stops at the whole timeline
    h.wheel(at, 5000.0, CTRL);
    assert_eq!(h.view.view_range(), (start, end));
    // outside the timeline the wheel is not taken
    assert!(!h.view.input(&mut h.ui, &mut h.widgets, &mut h.model, Input::PointerMove { x: 5000.0, y: 5000.0 }).iter().any(|_| true));
}

#[test]
fn the_navigator_the_slider_and_the_scrollbar_change_the_view() {
    let mut h = demo_view();
    let (start, end) = h.view.view_range();
    // drag the right end of the navigator to the middle: zoom in to the first half
    let handle = h.ui.find_by_class("tl-nav-handle")[1];
    let nav = h.rect(h.node("tl-nav"));
    let from = h.center(handle);
    h.drag(from, (nav.x + nav.width / 2.0, from.1));
    let (s, e) = h.view.view_range();
    assert_eq!(s, start);
    assert!((e - (start + end) / 2.0).abs() < 3.0, "{e}");
    // the scrollbar's thumb is half the bar; dragging it pans
    let thumb = h.node("tl-hscroll-thumb");
    let bar = h.rect(h.node("tl-hscroll"));
    assert!((h.rect(thumb).width - bar.width / 2.0).abs() < 4.0);
    let from = h.center(thumb);
    h.drag(from, (from.0 + bar.width / 4.0, from.1));
    let (s2, e2) = h.view.view_range();
    assert!((s2 - (start + (end - start) / 4.0)).abs() < 3.0 && ((e2 - s2) - (e - s)).abs() < 1e-6, "{s2}..{e2}");
    // the zoom slider: all the way right is the deepest zoom
    let slider = h.rect(h.node("tl-zoom"));
    h.click((slider.x + slider.width - 2.0, slider.y + slider.height / 2.0));
    let (s3, e3) = h.view.view_range();
    assert!((e3 - s3 - 10.0).abs() < 0.5, "{s3}..{e3}");
    // the playhead (frame 62) was in view: it stays in view
    assert!(s3 <= 62.0 && e3 >= 62.0);
}

#[test]
fn twirl_switches_and_lists_change_the_tracks() {
    let mut h = demo_view();
    // close the first layer: its two property rows go away
    let twirl = h.ui.find_by_class("tl-twirl")[0];
    h.click(h.center(twirl));
    assert!(!h.model.tracks[0].expanded);
    assert_eq!(h.ui.find_by_class("tl-row").len(), 9);
    assert_eq!(h.nodes_of_type("tl-key").len(), 7);
    assert!(h.events.contains(&Event::TrackChanged(0)));
    // the eye of the second layer
    let eye = h.ui.find_by_class("tl-visible")[1];
    h.click(h.center(eye));
    assert!(!h.model.tracks[1].visible);
    assert_eq!(h.ui.get(eye, "checked"), Ok(Value::Bool(false)));
    // the Mode list of the first layer (rf-widgets select)
    let mode = h.ui.find_by_class("tl-mode").into_iter().find(|&n| h.ui.get(n, "value").is_ok()).unwrap();
    h.click(h.center(mode));
    assert!(h.widgets.popup_open());
    let multiply = h.ui.context().tree().iter().find(|n| n.get_set(renderfi::atoms::TEXT).and_then(Value::as_str) == Some("Multiply") && h.ui.layout(n.id).is_some_and(|l| l.rect.width > 0.0)).map(|n| n.id).unwrap();
    h.click(h.center(multiply));
    assert_eq!(h.model.tracks[0].mode, BlendMode::Multiply);
    // a click on a row selects its track
    h.click(h.center(text_node(&h, "Background")));
    let picked: Vec<bool> = h.model.tracks.iter().map(|t| t.selected).collect();
    assert_eq!(picked, [false, false, false, true, false, false, false]);
}

#[test]
fn the_work_area_and_bars_drag() {
    let mut h = demo_view();
    // the end of the work area (frame 200) to frame 150
    let handle = h.ui.find_by_class("tl-work-handle")[1];
    let from = h.center(handle);
    h.drag(from, (from.0 + h.x_of(150.0) - h.x_of(200.0), from.1));
    assert_eq!(h.model.work_area, (0.0, 150.0));
    assert!(h.events.contains(&Event::WorkAreaChanged));
    // the bar of the second layer (frames 10 to 215) by 20 frames: its keys move too
    let bar = h.ui.find_by_class("tl-bar")[1];
    let from = h.center(bar);
    h.drag(from, (from.0 + h.x_of(20.0) - h.x_of(0.0), from.1));
    let track = &h.model.tracks[1];
    assert_eq!((track.start, track.end), (30.0, 235.0));
    assert_eq!(track.properties[0].keys()[0].time, 30.0);
    assert!((h.rect(bar).x - h.x_of(30.0)).abs() < 1.0);
    // a locked layer stays
    let bar = h.ui.find_by_class("tl-bar")[3];
    let from = h.center(bar);
    h.drag(from, (from.0 - 60.0, from.1));
    assert_eq!(h.model.tracks[3].start, 0.0);
}

#[test]
fn the_graph_editor_shows_curves_and_edits_keys_and_handles() {
    let mut h = demo_view();
    h.click(h.center(h.node("tl-mode-graph")));
    assert_eq!(h.view.mode(), Mode::Graph);
    assert!(h.events.contains(&Event::ModeChanged(Mode::Graph)));
    // the selected layer's animated properties: Position x and y, Opacity
    assert_eq!(h.nodes_of_type("tl-graph-key").len(), 5 + 5 + 4);
    assert_eq!(h.rect(h.node("tl-lanes")).width, 0.0, "the lanes are hidden");
    // only Rotation: click its row
    h.click(h.center(text_node(&h, "Rotation")));
    let keys = h.nodes_of_type("tl-graph-key");
    assert_eq!(keys.len(), 4);
    // the keys are at their time; higher values are higher up
    assert!((h.center(keys[1]).0 - h.x_of(70.0)).abs() < 1.0);
    assert!(h.center(keys[3]).1 < h.center(keys[1]).1 && h.center(keys[1]).1 < h.center(keys[0]).1);
    // fitted: all keys inside the view
    let view = h.rect(h.node("tl-view"));
    for &k in &keys {
        let y = h.center(k).1;
        assert!(y > view.y && y < view.y + view.height);
    }
    // drag a key up and to the right: time and value change
    let from = h.center(keys[1]);
    h.drag(from, (h.x_of(80.0), from.1 - 40.0));
    let key = h.model.tracks[1].properties[0].keys()[1].clone();
    assert_eq!(key.time, 80.0);
    assert!(key.value[0] > 100.0, "{}", key.value[0]);
    // the selected key shows its handles; dragging one makes that side a bezier
    let handles = h.nodes_of_type("tl-graph-handle");
    assert_eq!(handles.len(), 2);
    let from = h.center(handles[1]);
    h.drag(from, (from.0 + 30.0, from.1 - 50.0));
    let key = h.model.tracks[1].properties[0].keys()[1].clone();
    assert_eq!((key.interp_in, key.interp_out), (Interp::AutoBezier, Interp::Bezier));
    assert!(key.handle_out.dt > 0.0 && key.handle_out.dv[0] > 0.0, "{:?}", key.handle_out);
    // the handle node is where the handle is
    let handles = h.nodes_of_type("tl-graph-handle");
    assert!((h.center(handles[1]).0 - h.x_of(key.time + key.handle_out.dt)).abs() < 1.5);
    // the curve was drawn again (a repaint, no layout)
    assert!(!h.frame().1);
    // back to the layers
    h.click(h.center(h.node("tl-mode-layers")));
    assert_eq!(h.view.mode(), Mode::Layers);
    assert!(h.nodes_of_type("tl-graph-key").iter().all(|&k| h.ui.layout(k).is_none_or(|l| l.rect.width == 0.0)));
}

#[test]
fn waveforms_follow_the_zoom_and_film_strips_show_what_is_in_view() {
    let mut h = demo_view();
    // settled: the drawings are made
    assert!(!h.frame().1);
    let thumbs = h.ui.find_by_class("tl-thumb").len();
    assert!(thumbs >= 8, "{thumbs}");
    // a zoom step draws again, once
    let view = h.rect(h.node("tl-view"));
    h.move_to((view.x + 400.0, view.y + 100.0));
    h.ui.set_modifiers(CTRL);
    h.input(Input::Wheel { dx: 0.0, dy: -200.0 });
    h.ui.set_modifiers(Modifiers::default());
    assert!(h.frame().1, "the waveforms were drawn for the new zoom");
    h.settle();
    assert!(!h.frame().1);
    // a small pan inside the drawn part draws nothing new
    h.input(Input::Wheel { dx: 0.0, dy: 8.0 });
    h.frame();
    assert!(!h.frame().1);
}

#[test]
fn the_app_can_change_the_model_and_sync() {
    let mut h = demo_view();
    h.model.tracks.remove(1);
    h.model.tracks[0].matte = None;
    h.model.tracks[0].properties[1].add_key(rf_timeline::Keyframe::new(100.0, &[30.0]));
    h.view.sync(&mut h.ui, &h.widgets, &h.model).unwrap();
    h.settle();
    assert_eq!(h.ui.find_by_class("tl-row").len(), 8);
    assert_eq!(keys_of(&h, 0, 1).len(), 5);
    // playback: only the playhead moves
    h.view.set_playhead(&mut h.ui, &h.widgets, &mut h.model, 100.0).unwrap();
    h.settle();
    assert!(h.ui.dump_tree().contains("text=\"30%\""));
    assert!(h.view.take_events().is_empty(), "changes by the app send no events");
}
