//! Bug hunt: the time axis and the timeline view at the edges. Each
//! `#[ignore]`d test fails because of a real bug; the comment says which.

mod common;

use common::{DARK, Harness};
use renderfi::{Key, Modifiers};
use rf_timeline::{Keyframe, LayerKind, Property, TimeAxis, Timeline, Track, demo};

const W: f32 = 1600.0;
const H: f32 = 560.0;
const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, logo: false };

/// BUG: `TimeAxis::set_view` does `start.clamp(self.first, self.last - span)`.
/// When the view is the whole range, `span == last - first`, and in floats
/// `last - (last - first)` is often a little less than `first`
/// (0.7 - (0.7 - 0.1) = 0.09999999999999998). Then min > max and
/// `f64::clamp` panics. It hits every user of the axis that shows the
/// whole range: the chart's Home key, zooming all the way out.
#[test]
#[ignore = "bug: TimeAxis::set_view panics on the full range (float rounding, clamp min > max)"]
fn axis_set_view_full_range() {
    let mut a = TimeAxis::new(0.1, 0.7, 0.01);
    a.set_view(0.1, 0.7);
    assert_eq!(a.view(), (0.1, 0.7));
}

/// The same through `zoom_by`: zoom out when all is in view already.
#[test]
#[ignore = "bug: TimeAxis::zoom_by panics at the widest zoom (float rounding, clamp min > max)"]
fn axis_zoom_out_at_the_limit() {
    let mut a = TimeAxis::new(0.1, 0.7, 0.01);
    a.zoom_by(0.5, 0.4);
    a.zoom_by(100.0, 0.4);
    a.zoom_by(2.0, 0.4);
    assert_eq!(a.span(), a.total());
}

/// How often it happens: ranges with two decimals.
#[test]
#[ignore = "bug: TimeAxis::set_view panics on the full range (float rounding, clamp min > max)"]
fn axis_full_range_many() {
    let mut panics = 0;
    let mut tried = 0;
    for i in 0..200 {
        for j in 1..50 {
            let (first, last) = (i as f64 * 0.01, i as f64 * 0.01 + j as f64 * 0.37);
            tried += 1;
            let r = std::panic::catch_unwind(|| {
                let mut a = TimeAxis::new(first, last, 0.001);
                a.set_view(first, last);
                a.set_range(first, last);
            });
            panics += usize::from(r.is_err());
        }
    }
    assert_eq!(panics, 0, "{panics} of {tried} ranges panic");
}

fn small(end: f64) -> Timeline {
    let mut t = Timeline::new(24.0, 0.0, end);
    t.tracks.push(
        Track::layer("Layer", LayerKind::Shape, 0xFF40_80C0, 0.0, end)
            .with(Property::new("Opacity", 1).keys_from([Keyframe::new(0.0, &[0.0]), Keyframe::new(end, &[100.0])]))
            .expanded(true),
    );
    t
}

/// BUG (the axis bug in the timeline): the view's axis is the frames plus
/// a margin of 1.2 %. For about half of all lengths (48 frames is one)
/// `last - (last - first) < first`, so zooming out when all frames are in
/// view panics. The `-` key is enough.
#[test]
#[ignore = "bug: timeline of 48 frames panics on zoom out (TimeAxis clamp min > max)"]
fn timeline_zoom_out_48_frames() {
    let mut h = Harness::new(small(48.0), DARK, W, H);
    let view = h.rect(h.node("tl-view"));
    let at = (view.x + view.width / 2.0, view.y + view.height / 2.0);
    h.click(at);
    h.wheel(at, -240.0, CTRL);
    h.wheel(at, 2400.0, CTRL);
    h.wheel(at, 2400.0, CTRL);
    h.key(Key::Char('-'), NONE);
    h.key(Key::Char('-'), NONE);
}

/// The same when the app shows a model again (`sync` sets the range and
/// keeps the view).
#[test]
#[ignore = "bug: TimelineView::sync panics for a timeline of 48 frames (TimeAxis clamp min > max)"]
fn timeline_sync_48_frames() {
    let mut h = Harness::new(small(48.0), DARK, W, H);
    h.view.sync(&mut h.ui, &h.widgets, &h.model).unwrap();
    h.settle();
}

/// BUG: the work area handles clamp with `clamp(model.start, to - 1.0)`
/// and `clamp(from + 1.0, model.end)`. With a work area shorter than one
/// frame (a timeline of one frame: start == end, or a work area the app
/// set to one frame) min > max and `f64::clamp` panics on the first drag.
#[test]
#[ignore = "bug: dragging a work area handle of a one-frame work area panics (clamp min > max)"]
fn work_area_of_one_frame_drag() {
    let mut model = demo::timeline();
    model.work_area = (250.0, 250.0);
    let mut h = Harness::new(model, DARK, W, H);
    for i in [1, 0] {
        let handle = h.ui.find_by_class("tl-work-handle")[i];
        let from = h.center(handle);
        h.drag(from, (from.0 + 40.0, from.1));
        h.drag(from, (from.0 - 40.0, from.1));
    }
}

/// A timeline of one frame (start == end): the wheel zoom hits the axis bug
/// above (min = -0.012, max = -0.01200000000000001).
#[test]
#[ignore = "bug: a one-frame timeline panics on zoom (TimeAxis clamp min > max)"]
fn one_frame_timeline_probe() {
    for (start, end) in [(0.0, 0.0), (10.0, 10.0), (0.0, 1.0), (-5.0, 5.0)] {
        let mut model = Timeline::new(24.0, start, end);
        model.tracks.push(
            Track::layer("Layer", LayerKind::Shape, 0xFF40_80C0, start, end)
                .with(Property::new("Opacity", 1).keys_from([Keyframe::new(start, &[5.0]), Keyframe::new(start, &[5.0]), Keyframe::new(end, &[5.0])]))
                .expanded(true),
        );
        model.tracks[0].selected = true;
        let mut h = Harness::new(model, DARK, W, H);
        let view = h.rect(h.node("tl-view"));
        let at = (view.x + view.width / 2.0, view.y + view.height / 2.0);
        h.click(at);
        for k in [Key::Left, Key::Right, Key::Home, Key::End, Key::Char('j'), Key::Char('k'), Key::Char('f'), Key::Char('='), Key::Delete, Key::Char(' ')] {
            h.key(k, NONE);
        }
        h.wheel(at, -240.0, CTRL);
        h.wheel(at, -240.0, NONE);
        h.click(h.center(h.node("tl-mode-graph")));
        h.settle();
        h.wheel(at, -240.0, CTRL);
        h.key(Key::Char('f'), NONE);
        h.drag(at, (at.0 + 50.0, at.1 + 10.0));
    }
}

/// Probe: odd frame rates.
#[test]
fn odd_fps_probe() {
    for fps in [0.0, -24.0, 0.4, 1e9] {
        let mut model = small(250.0);
        model.fps = fps;
        let mut h = Harness::new(model, DARK, W, H);
        let _ = h.model.timecode(100.0);
        h.settle();
    }
}
