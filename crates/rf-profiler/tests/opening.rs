//! Opening the viewer: what the first view costs after a recording in the
//! background, and how its toolbar fits a common window width.

use renderfi::Ui;
use rf_profiler::{Options, Profiler};
use std::collections::HashMap;
use std::sync::Mutex;
use renderfi::time::Instant;
use std::time::Duration;

const H: f32 = 800.0;

/// Tracing is one switch for the process: the tests take turns.
static TURN: Mutex<()> = Mutex::new(());

/// Recording in the background keeps the zone table's numbers frame by
/// frame (`model::FrameSums`): opening the viewer adds them up and reads
/// the zones of the newest frames only, not every zone of the recording
/// (which took one frame of about 70 ms after 10 s of 3000 zones a frame,
/// see `examples/open_bench.rs`). The sums are the same as from the zones.
#[test]
fn opening_after_a_recording_in_the_background_reads_only_the_newest_zones() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box id="app"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(1200.0, H);
    let options = Options { background: true, open_at_start: false, ..Options::default() };
    let mut profiler = Profiler::with_options(&mut ui, options).unwrap();
    rf_trace::set_thread_name("background-main");
    // about 0.6 s of frames with a known zone in each, the viewer closed
    let start = Instant::now();
    let mut frames = 0;
    while start.elapsed() < Duration::from_millis(600) {
        {
            rf_trace::zone!("bg.work");
            std::thread::sleep(Duration::from_millis(10));
        }
        rf_trace::frame_mark();
        profiler.frame(&mut ui);
        frames += 1;
    }
    {
        let m = profiler.memory();
        // the frames that ended 250 ms before the newest are done and kept
        assert!(m.frame_sums.len() >= frames / 4, "{} of {frames}", m.frame_sums.len());
        assert!(m.frame_sums.len() < frames, "the newest frames are not done");
        assert!(m.bars.is_empty(), "closed: no view is made");
    }
    profiler.open(&mut ui).unwrap();
    profiler.frame(&mut ui);
    let m = profiler.memory();
    let c = m.capture();
    let mut expect: HashMap<u32, (u64, u64, u64)> = HashMap::new();
    for f in &m.bars {
        for s in rf_profiler::model::frame_sums(c, f.start, f.end) {
            let e = expect.entry(s.name).or_default();
            *e = (e.0 + s.count, e.1 + s.total, e.2 + s.self_time);
        }
    }
    let got: HashMap<u32, (u64, u64, u64)> = m.rows.iter().map(|r| (r.name, (r.count, r.total, r.self_time))).collect();
    assert_eq!(got, expect);
    let work = m.rows.iter().find(|r| r.label == "bg.work").expect("the zone is in the table");
    let bars = m.bars.len() as u64;
    assert!(work.count + 2 >= bars && work.count <= bars, "{} zones in {bars} frames", work.count);
    drop(m);
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
}

/// The toolbar's hint in a window `width` wide, and in one wide enough for
/// all of it: its box, its text, and the box of the close button. The
/// status text after Clear ("frame history cleared") is on show too.
fn hint(width: f32) -> (renderfi::Rect, std::sync::Arc<renderfi::rf_text::TextLayout>, renderfi::Rect) {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(width, H);
    let mut profiler = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    profiler.open(&mut ui).unwrap();
    profiler.frame(&mut ui);
    let clear = renderfi::Action { name: "rf-profiler:clear".into(), event: "click", ..renderfi::Action::default() };
    assert!(profiler.handle(&mut ui, &clear));
    profiler.frame(&mut ui);
    profiler.overlay().unwrap().ui.update(width, H);
    let window = profiler.node("window").unwrap();
    let viewer = profiler.ui().unwrap();
    let part = |class: &str| rf_widgets::tree::find_class(viewer, window, class).unwrap();
    let l = viewer.layout(part("pf-hint")).unwrap();
    let result = (l.rect, l.text.clone().unwrap(), viewer.layout(part("pf-close")).unwrap().rect);
    profiler.close(&mut ui);
    rf_trace::set_enabled(false);
    result
}

/// At 1280 px the toolbar's hint is cut with an ellipsis: it gives up its
/// room first, and the buttons after it stay in the window.
#[test]
fn the_toolbar_hint_shrinks_first_and_ends_with_an_ellipsis() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (_, whole, _) = hint(2400.0);
    let (rect, cut, close) = hint(1280.0);
    assert!(rect.width < whole.width, "the hint is cut at 1280 px");
    assert!(cut.width <= rect.width + 0.5, "{} in {}", cut.width, rect.width);
    assert!(cut.glyphs.len() < whole.glyphs.len());
    // the kept glyphs are the first ones, then the dots in place of the rest
    let n = cut.glyphs.len();
    assert_eq!(&cut.glyphs[..n - 2], &whole.glyphs[..n - 2]);
    assert_ne!(cut.glyphs[n - 2].glyph, whole.glyphs[n - 2].glyph, "an ellipsis ends the cut text");
    assert!(close.x + close.width <= 1280.0, "the close button stays in the window");
}
