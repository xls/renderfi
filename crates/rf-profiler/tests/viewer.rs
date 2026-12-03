//! The viewer, driven like a user would: input goes to `Profiler::event`,
//! and the tests look at what the viewer then shows. Most tests use a
//! capture made by hand, so every number is known. Over the app the viewer
//! is a UI of its own (`Profiler::ui`); most tests make it modal, so that
//! it covers the whole window.

use renderfi::{Action, Input, Key, Modifiers, PointerButton, Rect, Ui};
use rf_profiler::flame::{HEADER_HEIGHT, ROW_HEIGHT};
use rf_profiler::{Column, FileAction, FileRequest, Options, Profiler};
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

/// An app with a button at the top and one at the bottom, and the viewer
/// over it, not modal.
fn app_with_viewer(options: Options) -> (Ui, Profiler) {
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let markup = r#"<box id="app" style="flex-direction: column; justify-content: space-between; background-color: #204060">
        <box id="top" on-click="app.top" style="height: 100; background-color: #ff0000"/>
        <box id="bottom" on-click="app.bottom" style="height: 100; background-color: #00ff00"/></box>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..options }).unwrap();
    profiler.open(&mut ui).unwrap();
    profiler.load_capture(capture());
    for _ in 0..3 {
        profiler.frame(&mut ui);
        ui.update(W, H);
    }
    (ui, profiler)
}

fn names(actions: &[Action]) -> Vec<String> {
    actions.iter().filter(|a| a.event == "click").map(|a| a.name.to_string()).collect()
}

/// Input as an app's loop gives it: first to the profiler, the rest to the app's UI.
fn feed(ui: &mut Ui, profiler: &mut Profiler, input: Input) -> (bool, Vec<Action>) {
    let used = profiler.event(ui, &input);
    let actions = if used { Vec::new() } else { ui.input(input) };
    profiler.frame(ui);
    ui.update(W, H);
    (used, actions)
}

fn click(ui: &mut Ui, profiler: &mut Profiler, (x, y): (f32, f32)) -> (bool, Vec<Action>) {
    feed(ui, profiler, Input::PointerMove { x, y });
    let (used, mut actions) = feed(ui, profiler, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(feed(ui, profiler, Input::PointerUp { x, y, button: PointerButton::Primary }).1);
    (used, actions)
}

#[test]
fn over_the_app_the_viewer_takes_only_the_input_over_it() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (mut ui, mut profiler) = app_with_viewer(Options::default());
    assert!(profiler.is_open() && !profiler.is_modal() && !profiler.is_docked());
    let window = profiler.ui().unwrap().layout(profiler.node("panel").unwrap()).unwrap().rect;
    assert!(window.y > H * 0.3 && (window.y + window.height - H).abs() < 1.0, "the lower part of the window: {window:?}");

    // the app above the viewer works as usual
    let (used, actions) = click(&mut ui, &mut profiler, (50.0, 50.0));
    assert!(!used);
    assert_eq!(names(&actions), ["app.top"]);
    // the app's bottom button lies under the viewer: the viewer gets the click
    let (used, actions) = click(&mut ui, &mut profiler, (50.0, H - 50.0));
    assert!(used && actions.is_empty());
    // the pointer went from the app onto the viewer: the app saw it leave
    assert_eq!(ui.hovered(), None);
    // after a click into the viewer the keys are its own: Escape closes it
    assert!(profiler.takes_keys());
    assert!(feed(&mut ui, &mut profiler, Input::Key { key: Key::Char('q'), pressed: true, mods: Modifiers::default() }).0);
    // a click into the app gives the keys back
    click(&mut ui, &mut profiler, (50.0, 50.0));
    assert!(!profiler.takes_keys());
    assert!(!feed(&mut ui, &mut profiler, Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() }).0);
    assert!(profiler.is_open());
    // a drag that starts in the app stays the app's over the viewer
    feed(&mut ui, &mut profiler, Input::PointerDown { x: 50.0, y: 50.0, button: PointerButton::Primary, mods: Modifiers::default() });
    assert!(!feed(&mut ui, &mut profiler, Input::PointerMove { x: 50.0, y: H - 50.0 }).0);
    assert!(!feed(&mut ui, &mut profiler, Input::PointerUp { x: 50.0, y: H - 50.0, button: PointerButton::Primary }).0);
    // and the wheel goes where the pointer is
    feed(&mut ui, &mut profiler, Input::PointerMove { x: 600.0, y: H - 100.0 });
    assert!(feed(&mut ui, &mut profiler, Input::Wheel { dx: 0.0, dy: 10.0 }).0);
    feed(&mut ui, &mut profiler, Input::PointerMove { x: 600.0, y: 50.0 });
    assert!(!feed(&mut ui, &mut profiler, Input::Wheel { dx: 0.0, dy: 10.0 }).0);
    // modal again: all input is the viewer's, the app's top button too
    profiler.set_modal(true);
    let (used, actions) = click(&mut ui, &mut profiler, (50.0, 50.0));
    assert!(used && actions.is_empty() && profiler.is_modal());
    profiler.set_modal(false);
    // Escape with the keys: closed
    click(&mut ui, &mut profiler, (600.0, H - 100.0));
    assert!(feed(&mut ui, &mut profiler, Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() }).0);
    assert!(!profiler.is_open());
    rf_trace::set_enabled(false);
}

#[test]
fn the_app_and_the_viewer_are_drawn_into_one_picture() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (mut ui, mut profiler) = app_with_viewer(Options::default());
    let picture = draw(&mut ui, &mut profiler);
    // the app's top button shows above the viewer, its bottom one is under it
    assert_eq!(picture.pixel(50, 50) & 0xFF_FFFF, 0xFF_0000);
    let under = picture.pixel(50, H as u32 - 50) & 0xFF_FFFF;
    assert_ne!(under, 0x00_FF00, "the viewer covers the bottom button");
    // the viewer follows the app's theme values
    ui.set_stylesheet("theme", ":root { --rf-panel: #102030; --rf-field: #102030; --rf-header: #102030 }").unwrap();
    ui.update(W, H);
    assert!(profiler.frame(&mut ui), "a new theme draws the viewer again");
    let picture = draw(&mut ui, &mut profiler);
    let window = profiler.ui().unwrap().layout(profiler.node("panel").unwrap()).unwrap().rect;
    assert_eq!(picture.pixel(window.x as u32 + 5, window.y as u32 + 5) & 0xFF_FFFF, 0x10_2030);
    // closed: nothing over the app
    profiler.close(&mut ui);
    assert!(profiler.overlay().is_none());
    let picture = draw(&mut ui, &mut profiler);
    assert_eq!(picture.pixel(50, H as u32 - 50) & 0xFF_FFFF, 0x00_FF00);
}

#[test]
fn the_live_view_asks_to_be_woken_ten_times_a_second() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    ui.set_time(1.0);
    let root = ui.load_markup(r#"<box/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    assert_eq!(profiler.timeout(&ui), None, "closed: no timer");
    profiler.open(&mut ui).unwrap();
    profiler.frame(&mut ui);
    assert_eq!(profiler.timeout(&ui), Some(std::time::Duration::from_millis(100)));
    ui.set_time(1.04);
    let left = profiler.timeout(&ui).unwrap().as_secs_f64();
    assert!((left - 0.06).abs() < 1e-6, "{left}");
    ui.set_time(1.5);
    assert_eq!(profiler.timeout(&ui), Some(std::time::Duration::ZERO), "overdue: look now");
    // a turn of the loop looks, and the next look is 100 ms later
    profiler.frame(&mut ui);
    assert_eq!(profiler.timeout(&ui), Some(std::time::Duration::from_millis(100)));
    profiler.set_paused(true);
    assert_eq!(profiler.timeout(&ui), None, "paused: nothing to look for");
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
}

#[test]
fn records_lost_before_they_were_gathered_are_counted_in_the_toolbar() {
    let mut h = Harness::new();
    assert_eq!(h.profiler.state_text(&h.ui).1, "");
    let mut c = capture();
    c.lost = 1234;
    h.profiler.load_capture(c);
    h.settle();
    let (state, lost) = h.profiler.state_text(&h.ui);
    assert!(state.starts_with("paused"));
    assert_eq!(lost, "1234 records lost");
}

#[test]
fn a_counter_graph_tells_the_value_and_the_time_under_the_pointer() {
    let mut h = Harness::new();
    let r = h.rect("counters");
    // "nodes" is the only counter: its graph is in the first cell
    let bars = h.profiler.bars();
    let (from, to) = (bars[0].start, bars.last().unwrap().end);
    let cell = r.width / ((r.width / 176.0) as usize).max(1) as f32;
    let (gx, gw) = (r.x + 8.0, cell - 18.0);
    // the middle of the graph: frame 20 (the value is set at 2 ms into each frame)
    let t = |x: f32| from + (((x - gx).floor() + 1.0) as f64 / gw as f64 * (to - from) as f64) as u64;
    let x = gx + gw * 0.5 + 0.5;
    h.move_to((x, r.y + 21.0 + 10.0));
    let (name, time, value) = h.profiler.counter_hovered().expect("a value under the pointer");
    assert_eq!(name, "nodes");
    assert_eq!(time, t(x));
    let frame = (time - 2 * MS) / (16 * MS);
    assert_eq!(value, 100.0 + frame as f64, "the last value before {time}");
    // off the graphs: nothing
    h.move_to((r.x + r.width - 2.0, r.y + r.height - 2.0));
    assert_eq!(h.profiler.counter_hovered(), None);
}

#[test]
fn save_load_and_export_can_ask_the_app_for_a_file() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let options = Options { background: false, open_at_start: false, ask_for_files: true, path: "trace.rftrace".into(), ..Options::default() };
    let mut profiler = Profiler::with_options(&mut ui, options).unwrap();
    profiler.open(&mut ui).unwrap();
    profiler.load_capture(capture());
    profiler.frame(&mut ui);
    // no path field: the app's file dialog names the file
    let path_field = profiler.node("path").unwrap();
    assert_eq!(profiler.ui().unwrap().get(path_field, renderfi::atoms::DISPLAY).unwrap(), renderfi::Value::Atom(renderfi::atoms::NONE));
    let click = |name: &str| Action { name: format!("rf-profiler:{name}").into(), event: "click", ..Action::default() };
    assert!(profiler.handle(&mut ui, &click("export")));
    assert_eq!(profiler.take_file_request(), Some(FileRequest { action: FileAction::Export, suggested: "trace.json".into() }));
    assert_eq!(profiler.take_file_request(), None, "taken once");
    profiler.handle(&mut ui, &click("save"));
    let request = profiler.take_file_request().unwrap();
    assert_eq!((request.action, request.suggested.as_str()), (FileAction::Save, "trace.rftrace"));
    let file = std::env::temp_dir().join(format!("rf-profiler-ask-{}.rftrace", std::process::id()));
    profiler.file_chosen(&mut ui, FileAction::Save, Some(&file));
    assert_eq!(Capture::load(&file).unwrap(), capture());
    // canceled: nothing happens
    profiler.handle(&mut ui, &click("load"));
    profiler.file_chosen(&mut ui, FileAction::Load, None);
    profiler.file_chosen(&mut ui, FileAction::Load, Some(&file));
    assert_eq!(profiler.capture(), capture());
    let _ = std::fs::remove_file(&file);
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
}

/// With vsync the GPU draws a frame while the CPU builds the next one. The
/// GPU time belongs to the frame that submitted the work.
#[test]
fn gpu_work_counts_for_the_frame_that_submitted_it() {
    let mut c = Capture::new();
    let main = c.add_thread("main", LaneKind::Thread);
    let gpu = c.add_thread("GPU", LaneKind::Gpu);
    let [work, pass] = ["work", "pass"].map(|n| c.name_id(n));
    for f in 0..10u64 {
        let t = f * 16 * MS;
        c.push_zone(main, work, t + MS, t + 3 * MS, 0);
        // frame f's GPU pass runs 1 ms into frame f + 1, for 2 + f/10 ms
        let (start, end) = (t + 17 * MS, t + 19 * MS + f * 100_000);
        c.push_zone(gpu, pass, start, end, 0);
        c.push_work(gpu, f, start, end);
        c.push_frame(0, t + 16 * MS);
    }
    c.frame_thread = Some(main);
    let mut h = Harness::new();
    h.profiler.load_capture(c);
    h.settle();
    let bars = h.profiler.bars();
    for (f, bar) in bars.iter().enumerate() {
        assert_eq!(bar.gpu, 2 * MS + f as u64 * 100_000, "frame {f}");
    }
    // a selected frame shows its GPU work too, though it ran in the next frame
    h.profiler.select(Some((4, 4)));
    let (_, to) = h.profiler.view();
    assert!(to >= (4 * 16 * MS + 19 * MS + 400_000) as f64, "{to}");
}

/// Flame chart labels are cut where the real text stops fitting, not at a
/// guessed letter width.
#[test]
fn labels_are_cut_where_the_measured_text_stops_fitting() {
    use renderfi::native::{NativeWidget, Painter, WidgetCx};
    use std::sync::Arc;
    type Found = Arc<Mutex<Vec<(f32, String)>>>;
    struct Probe(Found);
    impl NativeWidget for Probe {
        fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
            let style = cx.text_style();
            let mut found = self.0.lock().unwrap();
            for width in [400.0, 61.0, 2.0] {
                // a proportional font: "W" is much wider than "i"
                for text in ["WWWW wide letters", "iiii narrow letters"] {
                    let whole = p.text_layout(text, &style, None).width();
                    let Some(fit) = rf_profiler::flame::fit_text(p, text, &style, width) else {
                        found.push((width, String::new()));
                        continue;
                    };
                    assert!(fit.width() <= width + 0.01, "{text} in {width}: {}", fit.width());
                    if fit.width() == whole {
                        found.push((width, text.to_string()));
                        continue;
                    }
                    // cut: one more letter would not fit
                    let cut = fit.text_len() - "…".len();
                    let next = text[cut..].chars().next().unwrap();
                    let longer = p.text_layout(&format!("{}{next}…", &text[..cut]), &style, None).width();
                    assert!(longer > width, "{text} in {width}: one more letter fits ({longer})");
                    found.push((width, text[..cut].to_string()));
                }
            }
        }
    }
    let found: Found = Arc::default();
    let mut ui = Ui::new();
    let f = found.clone();
    ui.register_native("label-probe", "box", vec![], &[], move |_| Box::new(Probe(f.clone()))).unwrap();
    let root = ui.load_markup(r#"<label-probe style="width: 100; height: 20; font-size: 13"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.render(100, 20, 1.0);
    let found = found.lock().unwrap();
    let shown: Vec<&str> = found.iter().map(|f| f.1.as_str()).collect();
    assert_eq!(shown.len(), 6);
    assert_eq!(shown[..2], ["WWWW wide letters", "iiii narrow letters"], "room for all of it");
    // in the same width, wide letters are cut earlier than narrow ones
    assert!(!shown[2].is_empty() && shown[2].len() < shown[3].len(), "{shown:?}");
    assert_eq!(shown[4..], ["", ""], "not even one letter");
}

const HOTKEY_MODS: Modifiers = Modifiers { ctrl: true, shift: true, alt: false, logo: false };

#[test]
fn the_viewer_moves_between_its_three_places_and_keeps_what_it_shows() {
    use rf_profiler::Mode;
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let root = ui.load_markup(r#"<box id="app" style="flex-direction: column"><box style="height: 100"/><box id="panel" style="flex-grow: 1; flex-direction: column"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    assert_eq!(profiler.mode(), Mode::Overlay);
    profiler.open(&mut ui).unwrap();
    let mut clock = 0.0;
    let mut turn_once = |ui: &mut Ui, profiler: &mut Profiler| {
        {
            rf_trace::zone!("app.work");
        }
        clock += 0.2;
        ui.set_time(clock);
        let redraw = profiler.frame(ui);
        ui.update(W, H);
        rf_trace::frame_mark();
        redraw
    };
    for _ in 0..5 {
        turn_once(&mut ui, &mut profiler);
    }
    profiler.select(Some((1, 2)));
    let first = profiler.capture().frames.front().copied().expect("frames were gathered");
    let kept = |profiler: &Profiler| {
        assert!(profiler.is_open());
        assert_eq!(profiler.capture().frames.front().copied(), Some(first), "the capture is kept");
        assert_eq!(profiler.selection(), Some((1, 2)), "the selection is kept");
    };
    let click = |name: &str| Action { name: format!("rf-profiler:{name}").into(), event: "click", ..Action::default() };
    let detach_text = |profiler: &Profiler, ui: &Ui| {
        let viewer = profiler.ui().unwrap_or(ui);
        let button = rf_widgets::tree::find_class(viewer, profiler.node("window").unwrap(), "pf-detach-text").unwrap();
        viewer.get(button, renderfi::atoms::TEXT).unwrap().as_str().unwrap().to_string()
    };

    // over the app -> its own window: the app draws once more (the overlay
    // went), then the viewer's changes are the window's, not the app's
    profiler.set_mode(&mut ui, Mode::Window).unwrap();
    assert_eq!(profiler.mode(), Mode::Window);
    kept(&profiler);
    assert!(profiler.overlay().is_none());
    assert!(turn_once(&mut ui, &mut profiler), "the overlay went away");
    assert!(profiler.window_frame(800.0, 600.0, false).is_some(), "the window has a first picture");
    if let Some(f) = profiler.window_frame(800.0, 600.0, false) {
        f.ui.prepare_frame(800.0, 600.0);
    }
    assert!(profiler.window_frame(800.0, 600.0, false).is_none(), "nothing changed since");
    for _ in 0..3 {
        assert!(!turn_once(&mut ui, &mut profiler), "the app does not draw for the viewer");
    }
    assert!(profiler.window_frame(800.0, 600.0, false).is_some(), "the live view refreshed");
    assert_eq!(detach_text(&profiler, &ui), "Attach");
    // all input of its window is the viewer's; the app's is not (but the shortcut)
    let move_to = Input::PointerMove { x: 10.0, y: 10.0 };
    assert!(!profiler.event(&mut ui, &move_to));
    assert!(profiler.window_event(&move_to, Modifiers::default()));
    // the viewer fills its window
    if let Some(f) = profiler.window_frame(800.0, 600.0, true) {
        f.ui.prepare_frame(800.0, 600.0);
    }
    let viewer = profiler.ui().unwrap();
    assert_eq!(viewer.layout(profiler.node("panel").unwrap()).unwrap().rect.height, 600.0);
    kept(&profiler);

    // its own window -> a panel -> its own window again
    let panel = ui.find("panel").unwrap();
    profiler.mount(&mut ui, panel).unwrap();
    assert!(profiler.mode() == Mode::Panel && profiler.is_docked() && profiler.ui().is_none());
    turn_once(&mut ui, &mut profiler);
    kept(&profiler);
    assert_eq!(detach_text(&profiler, &ui), "Detach");
    assert!(profiler.handle(&mut ui, &click("detach")));
    turn_once(&mut ui, &mut profiler);
    assert_eq!(profiler.mode(), Mode::Window);
    assert!(ui.find_by_class("pf-window").is_empty(), "the panel's nodes are gone");
    kept(&profiler);
    // Attach goes back to the panel it came from: the app makes the panel
    assert!(profiler.handle(&mut ui, &click("detach")));
    turn_once(&mut ui, &mut profiler);
    assert_eq!(profiler.mode(), Mode::Overlay, "over the app until the app docks it");
    assert_eq!(profiler.take_request(), Some(Mode::Panel));
    assert_eq!(profiler.take_request(), None);
    profiler.mount(&mut ui, panel).unwrap();
    kept(&profiler);
    // a panel back to over the app, also without closing
    profiler.set_mode(&mut ui, Mode::Overlay).unwrap();
    assert!(profiler.mode() == Mode::Overlay && profiler.ui().is_some());
    assert!(profiler.set_mode(&mut ui, Mode::Panel).is_err());
    kept(&profiler);

    // the shortcut shows and hides the viewer where it is, and never moves it
    profiler.set_mode(&mut ui, Mode::Window).unwrap();
    let hotkey = Input::Key { key: Key::Char('P'), pressed: true, mods: HOTKEY_MODS };
    assert!(profiler.window_event(&hotkey, HOTKEY_MODS));
    assert!(!profiler.is_open() && profiler.mode() == Mode::Window);
    assert!(profiler.event(&mut ui, &hotkey));
    assert!(profiler.is_open() && profiler.mode() == Mode::Window);
    assert!(profiler.event(&mut ui, &hotkey));
    assert!(!profiler.is_open());
    // while closed, a move is kept for the next time
    profiler.set_mode(&mut ui, Mode::Overlay).unwrap();
    assert!(!profiler.is_open() && profiler.mode() == Mode::Overlay);
    rf_trace::set_enabled(false);
    drop(turn);
}

/// The memory pane: the app's memory sampled twice a second, a snapshot
/// and a diff from the buttons, and a leak hint for memory that grows
/// while the app is idle.
#[test]
fn the_memory_pane_samples_the_app_and_diffs_snapshots() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    ui.set_time(1.0);
    let root = ui.load_markup(r#"<box id="list" style="flex-direction: column"><text>first</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, modal: true, ..Options::default() }).unwrap();
    profiler.open(&mut ui).unwrap();
    profiler.frame(&mut ui);
    let samples = |p: &Profiler| p.memory().memory.monitor.history().len();
    assert_eq!(samples(&profiler), 1, "a sample when it opens");
    assert!(profiler.memory().memory.rows().iter().any(|r| r.category == "nodes/tree" && r.count == 2));
    // twice a second
    ui.set_time(1.2);
    profiler.frame(&mut ui);
    assert_eq!(samples(&profiler), 1);
    ui.set_time(1.6);
    profiler.frame(&mut ui);
    assert_eq!(samples(&profiler), 2);

    // the Memory tab shows the pane and its buttons
    profiler.show_memory(true);
    profiler.frame(&mut ui);
    // the buttons: Snapshot, new nodes in the app, Diff
    let button = |p: &Profiler, class: &str| {
        let own = p.ui().unwrap();
        let node = rf_widgets::tree::find_class(own, p.node("window").unwrap(), class).unwrap();
        let r = own.layout(node).unwrap().rect;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    let at = button(&profiler, "pf-mem-snapshot");
    click(&mut ui, &mut profiler, at);
    assert!(profiler.memory().memory.snapshot.is_some());
    for i in 0..30 {
        let row = ui.add(Some(root), "box", "height: 10").unwrap();
        ui.set(row, "id", format!("row-{i}")).unwrap();
    }
    ui.update(W, H);
    let at = button(&profiler, "pf-mem-diff");
    click(&mut ui, &mut profiler, at);
    {
        let m = profiler.memory();
        assert_eq!(m.memory.view, rf_profiler::memory::MemoryView::Diff);
        let changes = &m.memory.diff.as_ref().unwrap().2;
        assert!(changes.iter().any(|c| c.category == "nodes/tree" && c.key == "box" && c.count() == 30), "{changes:?}");
    }
    // the Diff tab stands out, and the pane paints
    let own = profiler.ui().unwrap();
    let diff_tab = rf_widgets::tree::find_class(own, profiler.node("window").unwrap(), "pf-mem-diff").unwrap();
    assert!(own.has_class(diff_tab, "primary"));
    let pane = own.layout(profiler.node("memory").unwrap()).unwrap().rect;
    assert!(pane.width > 200.0 && pane.height > 80.0, "{pane:?}");
    draw(&mut ui, &mut profiler);

    // memory that grows while the app does nothing: a leak hint
    profiler.set_memory_view(rf_profiler::memory::MemoryView::Table);
    for i in 0..8 {
        ui.set_image(&format!("cache-{i}"), 8, 8, vec![0; 64]);
        ui.set_time(2.0 + i as f64 * 0.5);
        profiler.frame(&mut ui);
    }
    assert!(profiler.memory().memory.hints.iter().any(|h| h.category == "images/decoded"), "{:?}", profiler.memory().memory.hints);
    assert!(profiler.memory().memory.hinted("images/decoded"));
    draw(&mut ui, &mut profiler);
    // paused: no more samples
    profiler.set_paused(true);
    let before = samples(&profiler);
    ui.set_time(10.0);
    profiler.frame(&mut ui);
    assert_eq!(samples(&profiler), before);
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
}

// ---- the frame history ----------------------------------------------------------

/// A capture of `frames` frames whose zones are fast, with one frame that
/// comes late. Every frame ends with 10 ms of zones (6 ms `ui.update`, 4 ms
/// `render.frame`). A frame takes 20 ms and waits 10 ms of it
/// (`loop.wait`). Frame `late` takes 200 ms: it waits 150 ms, and 40 ms
/// are in no zone.
fn late_capture(frames: u64, late: u64) -> Capture {
    let mut c = Capture::new();
    let main = c.add_thread("main", LaneKind::Thread);
    let [wait, update, render] = ["loop.wait", "ui.update", "render.frame"].map(|n| c.name_id(n));
    let mut t = 0;
    for f in 0..frames {
        let (gap, waited) = if f == late { (200 * MS, 150 * MS) } else { (20 * MS, 10 * MS) };
        c.push_zone(main, wait, t, t + waited, 0);
        let work = t + gap - 10 * MS;
        c.push_zone(main, update, work, work + 6 * MS, 0);
        c.push_zone(main, render, work + 6 * MS, work + 10 * MS, 0);
        t += gap;
        c.push_frame(0, t);
    }
    c.frame_thread = Some(main);
    c
}

/// One of the viewer's own click actions.
fn viewer_action(name: &str) -> Action {
    Action { name: format!("rf-profiler:{name}").into(), event: "click", ..Action::default() }
}

impl Harness {
    /// A node of the viewer by its class.
    fn part(&self, class: &str) -> renderfi::NodeId {
        rf_widgets::tree::find_class(self.viewer(), self.profiler.node("window").unwrap(), class).unwrap_or_else(|| panic!("no {class}"))
    }

    fn text_of(&self, node: renderfi::NodeId) -> String {
        self.viewer().get(node, renderfi::atoms::TEXT).unwrap().as_str().unwrap_or_default().to_string()
    }

    fn act(&mut self, name: &str) {
        assert!(self.profiler.handle(&mut self.ui, &viewer_action(name)));
        self.settle();
    }
}

#[test]
fn a_late_frame_shows_its_wait_and_its_untraced_time_in_the_history() {
    let mut h = Harness::new();
    h.profiler.load_capture(late_capture(30, 12));
    h.settle();
    // the frame bars see 10 ms of zones in every frame, also in the late one
    let bars = h.profiler.bars();
    assert_eq!((bars[11].cpu, bars[12].cpu), (10 * MS, 10 * MS));
    assert_eq!(bars[12].end - bars[12].start, 200 * MS);
    // the history has the whole gap, and where it went
    let history = h.profiler.frame_history();
    assert_eq!(history.len(), 30);
    let ms = |ns: u32| ns as u64 / MS;
    let r = history[12];
    assert_eq!((r.index, ms(r.interval), ms(r.wait), ms(r.update), ms(r.build)), (12, 200, 150, 6, 4));
    assert_eq!((ms(r.untraced()), ms(r.work()), r.input, r.present, r.other, r.tools), (40, 50, 0, 0, 0, 0));
    assert_eq!(r.text(), "gap 200.0 ms = wait 150.0 + input 0.00 + update 6.00 + build 4.00 + present 0.00 + other 0.00 + untraced 40.0");
    let fast = history[11];
    assert_eq!((ms(fast.interval), ms(fast.wait), fast.untraced()), (20, 10, 0));
    let s = h.profiler.history_stats();
    assert_eq!((s.frames, ms(s.min_gap), ms(s.max_gap), ms(s.max_work), ms(s.max_untraced)), (30, 20, 200, 50, 40));
    assert_eq!(s.mean_gap(), (29 * 20 + 200) * MS / 30);
    let slowest = h.profiler.slowest();
    assert_eq!((slowest.len(), slowest[0]), (10, r));

    // the gap graph is there, above the frame bars, and paints
    h.render();
    let (graph, bars) = (h.rect("history"), h.rect("bars"));
    assert!(graph.height >= 56.0 && graph.height <= 64.0 && graph.width > 600.0, "{graph:?}");
    assert!(graph.y + graph.height <= bars.y, "{graph:?} above {bars:?}");
    assert!(h.viewer().native_stats(h.profiler.node("history").unwrap()).unwrap().paints >= 1);
    assert_eq!(h.text_of(h.part("pf-history-stats")), "30 frames   gap min 20.0 ms  mean 26.0 ms  max 200.0 ms   max work 50.0 ms   max untraced 40.0 ms");
    // a click on a column selects its frame (2 pixels per frame here)
    assert_eq!(h.profiler.selection(), None);
    h.click((graph.x + 12.0 * 2.0 + 1.0, graph.y + 40.0));
    assert_eq!(h.profiler.selection(), Some((12, 12)));
    let (from, to) = h.profiler.view();
    assert!(from > (12 * 20 * MS + 180 * MS) as f64 && to < (12 * 20 * MS + 205 * MS) as f64, "the flame chart shows the work of frame 12: {from}..{to}");
    // a click right of the last frame does nothing
    h.click((graph.x + graph.width - 3.0, graph.y + 40.0));
    assert_eq!(h.profiler.selection(), Some((12, 12)));
    assert!(h.ui.take_warnings().is_empty());
    assert!(h.profiler.overlay().unwrap().ui.take_warnings().is_empty());
}

#[test]
fn clear_forgets_the_history_and_keeps_the_capture() {
    let mut h = Harness::new();
    h.profiler.load_capture(late_capture(30, 12));
    h.settle();
    assert_eq!(h.profiler.history_stats().frames, 30);
    // the button is in the toolbar
    let button = h.viewer().layout(h.part("pf-clear")).unwrap().rect;
    h.click((button.x + button.width / 2.0, button.y + button.height / 2.0));
    assert_eq!(h.profiler.history_stats(), rf_profiler::HistoryStats::default());
    assert!(h.profiler.frame_history().is_empty() && h.profiler.slowest().is_empty());
    assert_eq!(h.profiler.status(), "frame history cleared");
    assert_eq!(h.text_of(h.part("pf-history-stats")), "no frames yet");
    assert_eq!(h.profiler.bars().len(), 30, "the capture stays");
    // from code too
    h.profiler.load_capture(late_capture(30, 12));
    assert_eq!(h.profiler.slowest().len(), 10);
    h.profiler.clear_history();
    assert!(h.profiler.slowest().is_empty());
}

#[test]
fn the_slowest_tab_lists_the_slowest_frames_and_a_click_selects_one() {
    let mut h = Harness::new();
    h.profiler.load_capture(late_capture(30, 12));
    h.settle();
    h.render();
    let paints = |h: &Harness| h.viewer().native_stats(h.profiler.node("slowest").unwrap()).unwrap().paints;
    assert_eq!(paints(&h), 0, "the counters are on show first");
    h.act("show-slowest");
    h.render();
    assert!(paints(&h) >= 1);
    assert!(h.viewer().has_class(h.part("pf-show-slowest"), "primary"));
    assert!(!h.viewer().has_class(h.part("pf-show-counters"), "primary") && !h.viewer().has_class(h.part("pf-show-memory"), "primary"));
    let list = h.rect("slowest");
    assert!(list.width > 200.0 && list.height > 80.0, "{list:?}");
    // the first line is the late frame
    assert_eq!(h.profiler.slowest()[0].index, 12);
    h.click((list.x + 60.0, list.y + 10.0));
    assert_eq!(h.profiler.selection(), Some((12, 12)));
    // the other tabs come back
    h.act("show-memory");
    assert!(h.viewer().has_class(h.part("pf-show-memory"), "primary") && !h.viewer().has_class(h.part("pf-show-slowest"), "primary"));
    h.profiler.show_slowest(true);
    h.settle();
    assert!(h.viewer().has_class(h.part("pf-show-slowest"), "primary"));

    // a frame whose zones the viewer shows no more: its numbers stay, a
    // click says why nothing is selected
    h.profiler.load_capture(late_capture(450, 5));
    h.settle();
    assert!(h.profiler.bars().iter().all(|f| f.index != 5), "the bars keep the last 400 frames");
    let slow = h.profiler.slowest()[0];
    assert_eq!((slow.index, slow.interval as u64, slow.untraced() as u64), (5, 200 * MS, 40 * MS));
    h.click((list.x + 60.0, list.y + 10.0));
    assert_eq!(h.profiler.selection(), None);
    assert_eq!(h.profiler.status(), "frame 5 is not in the capture any more: only its numbers are kept");
}

#[test]
fn the_pause_over_field_sets_the_limit() {
    let mut h = Harness::new();
    assert_eq!(h.profiler.pause_over(), None);
    let field = h.profiler.node("spike").unwrap();
    assert_eq!(h.text_of(field), "");
    // set in code: the field shows it, and the field's own action reads it back
    h.profiler.set_pause_over(Some(std::time::Duration::from_micros(12_500)));
    h.settle();
    assert_eq!(h.text_of(field), "12.5");
    h.act("spike");
    assert_eq!(h.profiler.pause_over(), Some(std::time::Duration::from_micros(12_500)));
    assert_eq!(h.profiler.status(), "pauses at the first frame that takes over 12.5 ms");
    // an empty field: no limit
    h.profiler.set_pause_over(None);
    h.settle();
    assert_eq!(h.text_of(field), "");
    h.act("spike");
    assert_eq!(h.profiler.pause_over(), None);
    // a loaded capture never pauses anything, whatever the limit
    h.profiler.set_pause_over(Some(std::time::Duration::from_millis(50)));
    h.profiler.load_capture(late_capture(30, 12));
    h.settle();
    assert_eq!(h.profiler.selection(), None);
}

/// The real thing: a frame comes late while the viewer watches.
#[test]
fn a_gap_over_the_limit_pauses_the_viewer_and_selects_the_frame() {
    use std::time::Duration;
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box id="app"><text id="t">frame</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let options = Options { background: false, open_at_start: false, modal: true, ..Options::default() };
    let mut profiler = Profiler::with_options(&mut ui, options).unwrap();
    rf_trace::set_thread_name("late-main");
    profiler.open(&mut ui).unwrap();
    // (far over what a frame of this test takes on a busy machine)
    let limit = Duration::from_millis(250);
    profiler.set_pause_over(Some(limit));
    let mut clock = 0.0;
    let mut app_frame = |ui: &mut Ui, profiler: &mut Profiler, late: bool| {
        {
            rf_trace::zone!("loop.wait");
            std::thread::sleep(Duration::from_millis(2));
        }
        {
            rf_trace::zone!("app.work");
            std::thread::sleep(Duration::from_micros(300));
        }
        if late {
            // work that no zone covers
            std::thread::sleep(Duration::from_millis(400));
        }
        clock += 0.2;
        ui.set_time(clock);
        profiler.frame(ui);
        draw(ui, profiler);
        rf_trace::frame_mark();
    };
    for _ in 0..8 {
        app_frame(&mut ui, &mut profiler, false);
    }
    assert!(!profiler.is_paused());
    let before = profiler.frame_history();
    assert!(before.len() >= 5 && before.iter().all(|r| r.wait >= 2 * MS as u32 && (r.interval as u64) < 250 * MS), "{before:?}");
    assert!(before.iter().all(|r| r.other >= 300_000), "app.work is the app's own zone: {before:?}");
    // the late frame ends with its mark; the next turn of the loop sees it
    app_frame(&mut ui, &mut profiler, true);
    assert!(!profiler.is_paused());
    app_frame(&mut ui, &mut profiler, false);
    assert!(profiler.is_paused(), "paused at the late frame");
    let (first, last) = profiler.selection().expect("the late frame is selected");
    assert_eq!(first, last);
    let history = profiler.frame_history();
    let late = *history.iter().find(|r| r.index == first).expect("in the history");
    assert!(late.interval as u64 >= 400 * MS && late.untraced() as u64 >= 390 * MS, "{late:?}");
    assert!(late.wait >= 2 * MS as u32 && (late.wait as u64) < 100 * MS, "{late:?}");
    assert_eq!(profiler.slowest()[0], late);
    assert!(profiler.bars().iter().any(|f| f.index == first), "its zones are in the frozen capture");
    let status = profiler.status();
    assert!(status.starts_with(&format!("paused: frame {first} took ")) && status.ends_with("(the limit is 250.0 ms)"), "{status}");
    assert!(profiler.state_text(&ui).0.starts_with("paused"));
    // paused: the history stays as it is
    for _ in 0..3 {
        app_frame(&mut ui, &mut profiler, false);
    }
    assert_eq!(profiler.frame_history(), history);
    // resume: the time of the pause is not a late frame
    std::thread::sleep(Duration::from_millis(300));
    profiler.set_paused(false);
    for _ in 0..6 {
        app_frame(&mut ui, &mut profiler, false);
    }
    assert!(!profiler.is_paused(), "{}", profiler.status());
    let after = profiler.frame_history();
    assert!(after.len() > history.len());
    assert!(after[history.len()..].iter().all(|r| (r.interval as u64) < 250 * MS), "{after:?}");
    // a closed viewer does not pause
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
}
