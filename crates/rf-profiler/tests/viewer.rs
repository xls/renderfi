//! The viewer, driven like a user would: input goes to `Profiler::event`,
//! and the tests look at what the viewer then shows. Most tests use a
//! capture made by hand, so every number is known. Over the app the viewer
//! is a UI of its own (`Profiler::ui`); most tests make it modal, so that
//! it covers the whole window.

use renderfi::{Action, Input, Key, Modifiers, PointerButton, Rect, Ui};
use rf_profiler::flame::{HEADER_HEIGHT, ROW_HEIGHT};
use rf_profiler::{Column, Options, Profiler};
use rf_trace::{Capture, LaneKind};
use std::sync::{Mutex, MutexGuard};

const W: f32 = 1200.0;
const H: f32 = 800.0;
const MS: u64 = 1_000_000;
/// Frames in the capture, each 16 ms long.
const FRAMES: u64 = 40;
/// The slow frame.
const SLOW: u64 = 25;

/// Tracing is one switch for the process (an open viewer turns it on): the
/// tests take turns.
static TURN: Mutex<()> = Mutex::new(());

/// A capture with known numbers. Each frame `f` starts at `f * 16 ms` with
/// 2 ms of waiting, then on "main":
///
/// ```text
/// update   2.0 .. 5.0 ms   (in the slow frame: .. 14.0 ms)
///   style    2.2 .. 3.0
///   layout   3.0 .. 4.5
///     text     3.5 .. 4.0
/// render   5.0 .. 6.0   (after update)
/// ```
///
/// On "GPU": pass, 0.5 ms, right after render, tied to its frame; inside it
/// 0.1 ms of the viewer's own GPU work ("draw", on "GPU tools"). On "worker": one
/// job of 3 ms in every second frame. On "profiler" (a tool): 0.4 ms
/// inside render.
fn capture() -> Capture {
    let mut c = Capture::new();
    let main = c.add_thread("main", LaneKind::Thread);
    let worker = c.add_thread("worker", LaneKind::Thread);
    let gpu = c.add_thread("GPU", LaneKind::Gpu);
    let tool = c.add_thread("profiler", LaneKind::Tool);
    let gpu_tool = c.add_thread("GPU tools", LaneKind::GpuTool);
    let [update, style, layout, text, render, pass, job, paint, draw, nodes] = ["update", "style", "layout", "text", "render", "pass", "job", "paint", "draw", "nodes"].map(|n| c.name_id(n));
    for f in 0..FRAMES {
        let t = f * 16 * MS;
        let end = if f == SLOW { 14 * MS } else { 5 * MS };
        c.push_zone(main, update, t + 2 * MS, t + end, 0);
        c.push_zone(main, style, t + 2 * MS + 200_000, t + 3 * MS, 1);
        c.push_zone(main, layout, t + 3 * MS, t + 4 * MS + 500_000, 1);
        c.push_zone(main, text, t + 3 * MS + 500_000, t + 4 * MS, 2);
        c.push_zone(main, render, t + end, t + end + MS, 0);
        c.push_zone(tool, paint, t + end + 100_000, t + end + 500_000, 0);
        c.push_zone(gpu, pass, t + end + MS, t + end + MS + 500_000, 0);
        c.push_work(gpu, f, t + end + MS, t + end + MS + 500_000);
        c.push_zone(gpu_tool, draw, t + end + MS + 300_000, t + end + MS + 400_000, 0);
        c.push_work(gpu_tool, f, t + end + MS + 300_000, t + end + MS + 400_000);
        if f.is_multiple_of(2) {
            c.push_zone(worker, job, t + 4 * MS, t + 7 * MS, 0);
        }
        c.push_counter(nodes, t + 2 * MS, 100.0 + f as f64);
        c.push_frame(0, t + 16 * MS);
    }
    c.frame_thread = Some(main);
    c
}

struct Harness {
    ui: Ui,
    profiler: Profiler,
    _turn: MutexGuard<'static, ()>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        // an open viewer records: leave the switch off for the next test
        rf_trace::set_enabled(false);
    }
}

impl Harness {
    /// A small app with the viewer open over it, showing [`capture`].
    fn new() -> Harness {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut ui = Ui::new();
        ui.set_time(0.0);
        let root = ui.load_markup(r#"<box id="app"><box id="button" on-click="app.click" style="width: 200; height: 100"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(W, H);
        let options = Options { background: false, open_at_start: false, modal: true, ..Options::default() };
        let profiler = Profiler::with_options(&mut ui, options).unwrap();
        let mut h = Harness { ui, profiler, _turn: turn };
        h.key(Key::Char('P'), Modifiers { ctrl: true, shift: true, ..Modifiers::default() });
        assert!(h.profiler.is_open() && h.profiler.is_modal());
        h.profiler.load_capture(capture());
        h.settle();
        h
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.profiler.frame(&mut self.ui);
            self.ui.update(W, H);
        }
    }

    fn input(&mut self, input: Input) -> bool {
        let used = self.profiler.event(&mut self.ui, &input);
        self.settle();
        used
    }

    fn key(&mut self, key: Key, mods: Modifiers) -> bool {
        self.input(Input::Key { key, pressed: true, mods })
    }

    /// The viewer's own UI.
    fn viewer(&self) -> &Ui {
        self.profiler.ui().expect("open over the app")
    }

    fn rect(&self, part: &str) -> Rect {
        self.viewer().layout(self.profiler.node(part).unwrap()).unwrap().rect
    }

    /// Draw the app and the viewer over it, as rf-app does.
    fn render(&mut self) {
        draw(&mut self.ui, &mut self.profiler);
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        self.input(Input::PointerMove { x, y });
    }

    fn press(&mut self, (x, y): (f32, f32)) {
        self.move_to((x, y));
        self.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    }

    fn release(&mut self, (x, y): (f32, f32)) {
        self.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    fn click(&mut self, at: (f32, f32)) {
        self.press(at);
        self.release(at);
    }

    fn wheel(&mut self, at: (f32, f32), dy: f32, mods: Modifiers) {
        self.move_to(at);
        self.ui.set_modifiers(mods);
        self.input(Input::Wheel { dx: 0.0, dy });
        self.ui.set_modifiers(Modifiers::default());
    }

    /// The middle of the bar of frame `index`.
    fn bar(&self, index: u64) -> (f32, f32) {
        let r = self.rect("bars");
        let bars = self.profiler.bars();
        let (first, width) = rf_profiler::bar_layout(bars.len(), r.width);
        let i = bars.iter().position(|f| f.index == index).unwrap();
        (r.x + (i - first) as f32 * width + width / 2.0, r.y + r.height / 2.0)
    }

    /// The point of the flame chart at `time` (ns) in `row` of the lane
    /// that is `lane`-th from the top (all lanes here have rows above).
    fn flame(&self, time: u64, lane_top: f32, row: usize) -> (f32, f32) {
        let r = self.rect("flame");
        let (from, to) = self.profiler.view();
        (r.x + ((time as f64 - from) / (to - from)) as f32 * r.width, r.y + lane_top + HEADER_HEIGHT + row as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0)
    }

    fn row_names(&self) -> Vec<String> {
        self.profiler.rows().iter().map(|r| r.label.clone()).collect()
    }

    /// The middle of a table column's title, counted from the right (0: Self).
    fn column_title(&self, from_right: usize) -> (f32, f32) {
        let r = self.rect("table");
        (r.x + r.width - 8.0 - 84.0 * from_right as f32 - 30.0, r.y + 11.0)
    }

    fn table_row(&self, i: usize) -> (f32, f32) {
        let r = self.rect("table");
        (r.x + 100.0, r.y + 22.0 + 20.0 * i as f32 + 10.0)
    }
}

/// Draw the app and the viewer over it into one picture, as rf-app's CPU
/// renderer does: the viewer's drawing on the profiler's lane.
fn draw(ui: &mut Ui, profiler: &mut Profiler) -> renderfi::Surface {
    let mut surface = renderfi::Surface::new(W as u32, H as u32);
    ui.render_into(&mut surface, 1.0);
    if let Some(rf_profiler::OverlayFrame { ui: viewer, mut lane }) = profiler.overlay() {
        let _lane = lane.enter();
        viewer.render_over(&mut surface, 1.0);
    }
    surface
}

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };

#[test]
fn the_shortcut_opens_the_viewer_over_the_app_and_escape_closes_it() {
    let mut h = Harness::new();
    // open: the app gets no input, also not a click where its button is
    assert!(h.input(Input::PointerMove { x: 50.0, y: 50.0 }));
    assert!(h.input(Input::Key { key: Key::Char('q'), pressed: true, mods: Modifiers::default() }));
    assert!(rf_trace::enabled(), "an open viewer records");
    assert!(h.key(Key::Escape, Modifiers::default()));
    assert!(!h.profiler.is_open());
    assert!(!rf_trace::enabled(), "closed: nothing is recorded");
    // closed: only the shortcut is the profiler's
    assert!(!h.input(Input::PointerMove { x: 50.0, y: 50.0 }));
    assert!(!h.key(Key::Char('p'), Modifiers::default()));
    assert!(!h.key(Key::Char('p'), CTRL));
    let actions = h.ui.input(Input::PointerDown { x: 50.0, y: 50.0, button: PointerButton::Primary, mods: Modifiers::default() });
    assert!(actions.is_empty());
    let actions = h.ui.input(Input::PointerUp { x: 50.0, y: 50.0, button: PointerButton::Primary });
    assert_eq!(actions.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["app.click"], "the app's button works again");
    // the lower case letter opens it too, and the close button closes
    assert!(h.key(Key::Char('p'), Modifiers { ctrl: true, shift: true, ..Modifiers::default() }));
    assert!(h.profiler.is_open());
    h.profiler.handle(&mut h.ui, &Action { name: "rf-profiler:close".into(), event: "click", ..Action::default() });
    assert!(!h.profiler.is_open());
    rf_trace::set_enabled(false);
}

#[test]
fn frame_bars_show_cpu_and_gpu_time_without_the_viewers_own_work() {
    let h = Harness::new();
    let bars = h.profiler.bars();
    assert_eq!(bars.len(), FRAMES as usize);
    let f = bars[3];
    assert_eq!((f.index, f.start, f.end), (3, 48 * MS, 64 * MS));
    // update 3 ms + render 1 ms, less the 0.4 ms the viewer painted inside render
    assert_eq!(f.cpu, 4 * MS - 400_000);
    // the GPU pass, less the viewer's own GPU work in it
    assert_eq!(f.gpu, 400_000);
    assert_eq!(bars[SLOW as usize].cpu, 13 * MS - 400_000);
    // nothing selected: the flame chart shows the newest frame, where it works
    assert_eq!(h.profiler.selection(), None);
    let (from, to) = h.profiler.view();
    let last = (FRAMES - 1) * 16 * MS;
    assert!(from <= (last + 2 * MS) as f64 && from > (last + MS) as f64, "the wait at the start of the frame is cut: {from}");
    assert!(to >= (last + 6 * MS + 500_000) as f64 && to < (last + 8 * MS) as f64, "up to the end of the GPU pass: {to}");
}

#[test]
fn a_click_selects_a_frame_and_a_drag_a_range() {
    let mut h = Harness::new();
    h.click(h.bar(10));
    assert_eq!(h.profiler.selection(), Some((10, 10)));
    let (from, to) = h.profiler.view();
    assert!(from > (160 * MS) as f64 && to < (176 * MS) as f64, "the flame chart shows frame 10: {from}..{to}");
    // the table counts the zones of that frame only
    let update = h.profiler.rows().into_iter().find(|r| r.label == "update").unwrap();
    assert_eq!((update.count, update.total), (1, 3 * MS));

    // a drag from frame 20 to 23 (also backwards)
    h.press(h.bar(20));
    h.move_to(h.bar(22));
    assert_eq!(h.profiler.selection(), Some((20, 22)));
    h.move_to(h.bar(23));
    h.release(h.bar(23));
    assert_eq!(h.profiler.selection(), Some((20, 23)));
    let (from, to) = h.profiler.view();
    assert!(from < (323 * MS) as f64 && to > (374 * MS) as f64, "four frames: {from}..{to}");
    let update = h.profiler.rows().into_iter().find(|r| r.label == "update").unwrap();
    assert_eq!(update.count, 4);
    h.press(h.bar(30));
    h.move_to(h.bar(28));
    h.release(h.bar(28));
    assert_eq!(h.profiler.selection(), Some((28, 30)));

    // a click on the one selected frame: follow the newest again
    h.click(h.bar(5));
    assert_eq!(h.profiler.selection(), Some((5, 5)));
    h.click(h.bar(5));
    assert_eq!(h.profiler.selection(), None);
}

#[test]
fn ctrl_wheel_zooms_at_the_pointer_and_a_drag_pans() {
    let mut h = Harness::new();
    h.click(h.bar(10));
    let whole = h.profiler.view();
    let r = h.rect("flame");
    let time_at = |h: &Harness, x: f32| {
        let (from, to) = h.profiler.view();
        from + ((x - r.x) / r.width) as f64 * (to - from)
    };

    // zoom in at a third of the width: the time under the pointer stays
    let at = (r.x + r.width / 3.0, r.y + 100.0);
    let before = time_at(&h, at.0);
    h.wheel(at, -200.0, CTRL);
    let zoomed = h.profiler.view();
    assert!((zoomed.1 - zoomed.0) < (whole.1 - whole.0) * 0.7, "zoomed in: {zoomed:?}");
    assert!((time_at(&h, at.0) - before).abs() < 1.0, "the time under the pointer moved");
    assert_eq!(h.profiler.selection(), Some((10, 10)));
    // the ruler shows the same range, from the start of the frame's work
    let ruler = h.profiler.node("ruler").unwrap();
    let number = |ui: &Ui, name: &str| match ui.get(ruler, name).unwrap() {
        renderfi::Value::Float(v) => v,
        other => panic!("{name} is {other:?}"),
    };
    let origin = (160 * MS + 2 * MS) as f64;
    assert!((number(h.viewer(), "start") - (zoomed.0 - origin)).abs() < 1.0 && (number(h.viewer(), "end") - (zoomed.1 - origin)).abs() < 1.0);

    // the wheel without Ctrl does not zoom
    h.wheel(at, -200.0, Modifiers::default());
    assert_eq!(h.profiler.view(), zoomed);

    // a drag to the left moves the view later by the same share of the width
    let span = zoomed.1 - zoomed.0;
    h.press((r.x + 600.0, r.y + 100.0));
    h.move_to((r.x + 500.0, r.y + 100.0));
    h.move_to((r.x + 400.0, r.y + 120.0));
    h.release((r.x + 400.0, r.y + 120.0));
    let panned = h.profiler.view();
    assert!(((panned.0 - zoomed.0) - span * (200.0 / r.width) as f64).abs() < span * 0.01, "panned {} of {span}", panned.0 - zoomed.0);
    assert!(((panned.1 - panned.0) - span).abs() < 1.0, "a pan keeps the zoom");
    assert_eq!(h.profiler.highlighted(), None, "a drag is not a click");

    // zooming far out stops at the selected frame; far in at the least span
    h.wheel(at, 5000.0, CTRL);
    assert_eq!(h.profiler.view(), whole);
    h.wheel(at, -20000.0, CTRL);
    let deepest = h.profiler.view();
    assert!((deepest.1 - deepest.0 - 200.0).abs() < 1.0, "200 ns is the deepest zoom: {deepest:?}");
    // a pan cannot leave the frame
    h.wheel(at, 5000.0, CTRL);
    h.wheel(at, -200.0, CTRL);
    h.press((r.x + 100.0, r.y + 100.0));
    h.move_to((r.x + 1100.0, r.y + 100.0));
    h.release((r.x + 1100.0, r.y + 100.0));
    assert_eq!(h.profiler.view().0, whole.0);
}

#[test]
fn hover_tells_about_a_zone_and_a_click_makes_its_name_stand_out() {
    let mut h = Harness::new();
    h.click(h.bar(10));
    let t = 160 * MS;
    // "main" is the first lane: text is in its third row
    h.move_to(h.flame(t + 3 * MS + 700_000, 0.0, 2));
    let hit = h.profiler.hovered().expect("a zone under the pointer");
    let capture = h.profiler.capture();
    assert_eq!((capture.name(hit.zone.name), hit.depth, capture.threads[hit.thread as usize].name.as_str()), ("text", 2, "main"));
    assert_eq!(hit.zone.duration(), 500_000);
    // layout, one row up: 1.5 ms, of which 0.5 ms are in text
    h.move_to(h.flame(t + 4 * MS + 200_000, 0.0, 1));
    let hit = h.profiler.hovered().unwrap();
    assert_eq!(capture.name(hit.zone.name), "layout");
    assert_eq!(capture.threads[hit.thread as usize].self_time(hit.depth as usize, &hit.zone), MS);
    // between zones: nothing
    h.move_to(h.flame(t + 4 * MS + 700_000, 0.0, 2));
    assert_eq!(h.profiler.hovered(), None);
    // the worker lane is below main's three rows (and the gap between lanes)
    let worker_top = HEADER_HEIGHT + 3.0 * ROW_HEIGHT + 6.0;
    h.move_to(h.flame(t + 5 * MS, worker_top, 0));
    let hit = h.profiler.hovered().unwrap();
    assert_eq!((capture.name(hit.zone.name), capture.threads[hit.thread as usize].name.as_str()), ("job", "worker"));

    // a click: every zone called "job" stands out; again: none
    let at = h.flame(t + 5 * MS, worker_top, 0);
    h.click(at);
    assert_eq!(h.profiler.highlighted().as_deref(), Some("job"));
    h.click(at);
    assert_eq!(h.profiler.highlighted(), None);
    // leaving the chart forgets the hover
    h.move_to((5.0, 5.0));
    assert_eq!(h.profiler.hovered(), None);
}

#[test]
fn the_table_sorts_by_the_clicked_column() {
    let mut h = Harness::new();
    // no selection: the zones of all frames, the largest total first
    assert_eq!(h.profiler.sort(), (Column::Total, true));
    // (the same total: by name)
    assert_eq!(h.row_names(), ["update", "job", "layout", "render", "style", "pass", "text", "paint", "draw"]);
    let rows = h.profiler.rows();
    let update = &rows[0];
    // 39 frames of 3 ms and the slow one of 12 ms
    assert_eq!((update.count, update.total, update.max, update.average()), (FRAMES, 129 * MS, 12 * MS, 129 * MS / FRAMES));
    // self: without style (0.8 ms) and layout (1.5 ms) in every frame
    assert_eq!(update.self_time, 129 * MS - FRAMES * 2_300_000);
    assert_eq!(rows[2].self_time, FRAMES * MS, "layout without text");

    // Self: job has no children (60 ms); layout and render have 40 ms each
    h.click(h.column_title(0));
    assert_eq!(h.profiler.sort(), (Column::SelfTime, true));
    assert_eq!(h.row_names()[..3], ["job", "layout", "render"].map(String::from), "{:?}", h.profiler.rows().iter().map(|r| (&r.label, r.self_time)).collect::<Vec<_>>());
    // the same title again: the smallest first
    h.click(h.column_title(0));
    assert_eq!(h.profiler.sort(), (Column::SelfTime, false));
    assert_eq!(h.row_names()[0], "draw");
    // Max
    h.click(h.column_title(1));
    assert_eq!(h.profiler.sort(), (Column::Max, true));
    assert_eq!(h.row_names()[..2], ["update", "job"].map(String::from));
    // Count: text and the others that run in every frame come before job (20)
    h.click(h.column_title(4));
    assert_eq!(h.profiler.sort().0, Column::Count);
    assert_eq!(h.row_names().last().unwrap(), "job");
    // the name column: A first, then turned
    let t = h.rect("table");
    h.click((t.x + 40.0, t.y + 11.0));
    assert_eq!(h.profiler.sort(), (Column::Name, false));
    assert_eq!(h.row_names(), ["draw", "job", "layout", "paint", "pass", "render", "style", "text", "update"]);
    h.click((t.x + 40.0, t.y + 11.0));
    assert_eq!(h.row_names()[0], "update");
}

#[test]
fn the_filter_narrows_the_table_and_a_row_click_marks_the_zones() {
    let mut h = Harness::new();
    let window = h.profiler.node("window").unwrap();
    let filter = rf_widgets::tree::find_class(h.viewer(), window, "pf-filter").unwrap();
    let r = h.viewer().layout(filter).unwrap().rect;
    h.click((r.x + r.width / 2.0, r.y + r.height / 2.0));
    assert_eq!(h.viewer().editing(), Some(filter), "a click starts typing in the filter box");
    h.input(Input::Text("AT".into()));
    // "update" has the letters, in any case
    assert_eq!(h.row_names(), ["update"]);
    h.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    h.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    h.input(Input::Text("e".into()));
    assert_eq!(h.row_names(), ["update", "render", "style", "text"]);
    // Escape while typing ends the typing, it does not close the viewer
    h.key(Key::Escape, Modifiers::default());
    assert!(h.profiler.is_open());

    // a click on the second row: "render" stands out in the flame chart
    h.click(h.table_row(1));
    assert_eq!(h.profiler.highlighted().as_deref(), Some("render"));
    h.click(h.table_row(0));
    assert_eq!(h.profiler.highlighted().as_deref(), Some("update"));
    h.click(h.table_row(0));
    assert_eq!(h.profiler.highlighted(), None);
    // no text again: all rows
    h.click((r.x + r.width / 2.0, r.y + r.height / 2.0));
    h.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    assert_eq!(h.row_names().len(), 9);
}

#[test]
fn the_widgets_paint_only_when_something_changed() {
    let mut h = Harness::new();
    h.render();
    let paints = |h: &Harness| ["bars", "flame", "table", "counters"].map(|p| h.viewer().native_stats(h.profiler.node(p).unwrap()).unwrap().paints);
    let before = paints(&h);
    assert!(before.iter().all(|&n| n >= 1));
    // idle frames: nothing is painted again
    for _ in 0..3 {
        assert!(!h.profiler.frame(&mut h.ui));
        h.render();
    }
    assert_eq!(paints(&h), before);
    // a pointer move over the flame chart's empty part: still nothing
    let r = h.rect("flame");
    h.move_to((r.x + 50.0, r.y + r.height - 10.0));
    h.render();
    h.move_to((r.x + 60.0, r.y + r.height - 10.0));
    h.render();
    let moved = paints(&h);
    assert_eq!([moved[0], moved[2], moved[3]], [before[0], before[2], before[3]]);
    // a selection: every part shows it
    h.click(h.bar(10));
    h.render();
    let after = paints(&h);
    assert!(after.iter().zip(&moved).all(|(a, b)| a > b), "{moved:?} -> {after:?}");
    assert!(h.ui.take_warnings().is_empty());
    assert!(h.profiler.overlay().unwrap().ui.take_warnings().is_empty());
}

/// The real thing: an app that records, with the viewer open and live.
#[test]
fn a_live_viewer_gathers_frames_and_keeps_its_own_work_on_its_own_lane() {
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("rf-profiler-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("live.rftrace");
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box id="app"><text id="t">frame</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let options = Options { background: false, open_at_start: false, path: path.to_string_lossy().into_owned(), modal: true, ..Options::default() };
    let mut profiler = Profiler::with_options(&mut ui, options).unwrap();
    rf_trace::set_thread_name("live-main");
    // closed: nothing is recorded, frame() does nothing
    assert!(!profiler.frame(&mut ui) && !rf_trace::enabled());

    profiler.open(&mut ui).unwrap();
    assert!(rf_trace::enabled());
    let text = ui.find("t").unwrap();
    let mut clock = 0.0;
    let mut app_frame = |ui: &mut Ui, profiler: &mut Profiler, i: u32| {
        {
            rf_trace::zone!("app.work");
            rf_trace::counter!("app.items", i);
            std::thread::sleep(std::time::Duration::from_micros(300));
        }
        ui.set(text, "text", format!("frame {i}")).unwrap();
        clock += 0.2; // the viewer refreshes ten times a second
        ui.set_time(clock);
        profiler.frame(ui);
        draw(ui, profiler);
        rf_trace::frame_mark();
    };
    for i in 0..12 {
        app_frame(&mut ui, &mut profiler, i);
    }
    let bars = profiler.bars();
    assert!(bars.len() >= 9 && bars.len() <= 11, "{} bars after 12 frames (the first mark starts frame 0, the last frame is not gathered yet)", bars.len());
    assert!(bars.iter().all(|f| f.cpu >= 300_000 && f.cpu < 500 * MS), "{bars:?}");
    let c = profiler.capture();
    let main = c.threads.iter().position(|t| t.name == "live-main").unwrap();
    assert_eq!(c.frame_thread, Some(main as u32));
    for name in ["app.work", "ui.update", "ui.style", "ui.display_list", "cpu.render"] {
        assert!(c.threads[main].rows.iter().flatten().any(|z| c.name(z.name) == name), "no zone {name} on the app's lane");
    }
    // the viewer's work is on its own lane, and none of it on the app's
    let tool = c.threads.iter().find(|t| t.kind == LaneKind::Tool).expect("the profiler's lane");
    assert_eq!(tool.name, "profiler");
    let own = |t: &rf_trace::Thread| t.rows.iter().flatten().filter(|z| c.name(z.name).starts_with("profiler.")).count();
    assert!(own(tool) >= 12, "profiler.frame and the widgets' paints: {}", own(tool));
    assert_eq!(own(&c.threads[main]), 0);
    assert!(tool.rows.iter().flatten().any(|z| c.name(z.name) == "profiler.paint.flame"));
    // the viewer's UI (style, layout, display list, drawing) runs on its
    // lane too: the app's lane has one display list and one render per frame
    let count = |t: &rf_trace::Thread, name: &str| t.rows.iter().flatten().filter(|z| c.name(z.name) == name).count();
    for name in ["ui.update", "ui.layout", "ui.display_list", "cpu.render"] {
        assert!(count(tool, name) > 0, "the viewer's {name} is on its lane");
    }
    let frames = c.frames.len();
    assert!(count(&c.threads[main], "cpu.render") <= frames + 1 && count(&c.threads[main], "ui.display_list") <= frames + 1, "only the app's own UI work is on its lane");
    // the bars leave the viewer's painting out of the app's time
    let f = c.frames.iter().find(|f| f.index == bars[bars.len() - 2].index).unwrap();
    let all: u64 = c.threads[main].zones_in(0, f.start, f.end).map(|z| z.duration()).sum();
    assert!(bars[bars.len() - 2].cpu <= all);
    assert!(c.counters.iter().any(|t| c.name(t.name) == "app.items" && t.samples.len() >= 10));
    assert!(c.counters.iter().any(|t| c.name(t.name) == "nodes"));

    // pause: what the app does now is not shown
    let click = |name: &str| Action { name: format!("rf-profiler:{name}").into(), event: "click", ..Action::default() };
    assert!(profiler.handle(&mut ui, &click("pause")));
    assert!(profiler.is_paused());
    let frozen = profiler.capture();
    for i in 12..16 {
        app_frame(&mut ui, &mut profiler, i);
    }
    assert_eq!(profiler.capture(), frozen);
    // Save, Export JSON, and Load gets the same capture back
    assert!(profiler.handle(&mut ui, &click("save")));
    assert!(profiler.handle(&mut ui, &click("export")));
    assert_eq!(Capture::load(&path).unwrap(), frozen);
    let json = std::fs::read_to_string(path.with_extension("json")).unwrap();
    assert!(json.starts_with("{\"displayTimeUnit\"") && json.contains("\"app.work\"") && json.contains("profiler (tool)"));
    assert!(profiler.handle(&mut ui, &click("pause")), "resume");
    assert!(!profiler.is_paused());
    for i in 16..20 {
        app_frame(&mut ui, &mut profiler, i);
    }
    assert_ne!(profiler.capture(), frozen);
    assert!(profiler.handle(&mut ui, &click("load")));
    assert!(profiler.is_paused());
    assert_eq!(profiler.capture(), frozen);
    assert!(!profiler.handle(&mut ui, &Action { name: "app.click".into(), event: "click", ..Action::default() }), "not the profiler's action");

    profiler.close(&mut ui);
    assert!(!rf_trace::enabled());
    let _ = std::fs::remove_dir_all(&dir);
    drop(turn);
}

#[test]
fn mounted_in_a_node_it_is_a_panel_and_the_app_keeps_its_input() {
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let root = ui
        .load_markup(r#"<box id="app" style="flex-direction: column"><box id="button" on-click="app.click" style="height: 100"/><box id="panel" style="flex-grow: 1; flex-direction: column"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    let panel = ui.find("panel").unwrap();
    profiler.mount(&mut ui, panel).unwrap();
    profiler.load_capture(capture());
    for _ in 0..3 {
        profiler.frame(&mut ui);
        ui.update(W, H);
    }
    assert!(profiler.is_open() && !profiler.is_modal());
    // it fills the panel
    let (p, w) = (ui.layout(panel).unwrap().rect, ui.layout(profiler.node("window").unwrap()).unwrap().rect);
    assert_eq!((w.x, w.y, w.width, w.height), (p.x, p.y, p.width, p.height));
    // input is the app's: it goes through the Ui, and the widgets get theirs
    let input = Input::PointerMove { x: 50.0, y: 50.0 };
    assert!(!profiler.event(&mut ui, &input));
    let bars = ui.layout(profiler.node("bars").unwrap()).unwrap().rect;
    let (_, width) = rf_profiler::bar_layout(FRAMES as usize, bars.width);
    let (x, y) = (bars.x + 7.5 * width, bars.y + 40.0);
    for input in [Input::PointerMove { x, y }, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, Input::PointerUp { x, y, button: PointerButton::Primary }] {
        assert!(!profiler.event(&mut ui, &input));
        for action in ui.input(input) {
            profiler.handle(&mut ui, &action);
        }
    }
    assert_eq!(profiler.selection(), Some((7, 7)));
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
    drop(turn);
}
