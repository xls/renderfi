//! A scroll frame costs what is in view, not the length of the page: a
//! news feed of N cards with pictures (the HTML preset, a phone's window,
//! 3 device pixels per CSS pixel), scrolled by a finger's steps. The work
//! of a scroll frame is counted for 40 cards and for 320, and must be the
//! same: nodes painted, display list commands, `image` nodes the image
//! cache places, nodes styled and laid out. Counts, not times: they hold
//! on any machine. `crates/renderfi/examples/scale_bench.rs` has the times.
//!
//! The cases are the shapes that made the work grow with N before:
//! - a positioned badge with a `z-index` in each card (drawn out of tree
//!   order: every badge was walked to in every frame);
//! - the feed below a transform (nothing was culled below one);
//! - the feed in a layer (`will-change`, or a fade: the layer held all of
//!   the feed);
//! - the document as the scroller, with a sticky top bar;
//! - the feed below `perspective()`, in a `preserve-3d` space and below a
//!   transform that moves (nothing was left out below these), and cards
//!   with `transform: translateZ(0)` each (such a card was always drawn).
//!
//!   cargo test --release -p renderfi --test scroll_scale -- --nocapture

use renderfi::{AssetSource, NodeId, Ui};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

const W: f32 = 390.0;
const H: f32 = 844.0;

#[derive(Clone)]
struct Mem(Arc<HashMap<String, Vec<u8>>>);

impl AssetSource for Mem {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.0.get(path).map(|b| Cow::Borrowed(b.as_slice()))
    }
}

/// How the feed is held.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// A scroll container between a top bar and a tab bar.
    Box,
    /// The feed's list below `transform: scale(0.98)`.
    Turned,
    /// The feed's list in a layer (`will-change: opacity` and a fade).
    Layer,
    /// The document scrolls, under a sticky top bar.
    Document,
    /// The feed's list below `perspective()` and a small turn.
    Perspective,
    /// The feed's list is a 3D space (`preserve-3d`) that is turned.
    Space,
    /// The feed's list below a transform that moves (an animation).
    Moving,
    /// Each card has `transform: translateZ(0)`, a habit of web pages.
    Cards3d,
}

fn page(n: usize, shape: Shape) -> String {
    let (frame, list) = match shape {
        Shape::Document => (".top { position: sticky; top: 0; z-index: 2 } .feed { padding: 12px }", ""),
        _ => (".app { display: flex; flex-direction: column; height: 100vh } .feed { flex: 1; min-height: 0; overflow-y: auto; padding: 12px }", ""),
    };
    let list = match shape {
        Shape::Turned => ".list { transform: scale(0.98) }",
        Shape::Layer => ".list { will-change: opacity; opacity: 0.99 }",
        Shape::Perspective => ".list { transform-origin: 50% 0; transform: perspective(900px) rotateX(0.2deg) }",
        Shape::Space => ".list { transform-style: preserve-3d; transform: rotateY(2deg) }",
        Shape::Moving => ".list { transform-origin: 0 0; animation: wob 2s linear infinite alternate } @keyframes wob { from { transform: rotate(-0.3deg) } to { transform: rotate(0.3deg) } }",
        Shape::Cards3d => ".card { transform: translateZ(0) }",
        _ => list,
    };
    let mut s = format!(
        r#"<!DOCTYPE html><link rel="preset" href="html"><html><head><style>
body {{ margin: 0; font: 15px/1.4 sans-serif; background-color: #0d0f14; color: #eef }}
{frame} {list}
.top {{ height: 56px; background-color: #0d0f14 }}
.list {{ display: flex; flex-direction: column; gap: 14px }}
.card {{ position: relative; display: flex; flex-direction: column; border-radius: 16px; overflow: hidden; background-color: #1b1f2a }}
.card img {{ display: block; width: 100%; aspect-ratio: 3 / 2; object-fit: cover }}
.card .age {{ position: absolute; top: 10px; right: 10px; z-index: 1; padding: 2px 8px; background-color: rgb(0 0 0 / 0.6) }}
.card h3 {{ margin: 12px 14px 4px; font-size: 18px }}
.card p {{ margin: 0 14px 14px; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden }}
</style></head><body><div class="app"><header class="top">News</header><main id="feed" class="feed"><div class="list">"#
    );
    for i in 0..n {
        s.push_str(&format!(
            r#"<article class="card"><img src="p/{}.jpg" alt=""><span class="age">{}h</span><h3>Story {i}: what happened last night</h3><p>The islanders woke up to a text, and by the end of the night two couples were gone. Here is all of it.</p></article>"#,
            i % 8,
            i % 23 + 1
        ));
    }
    s.push_str("</div></main></div></body></html>");
    s
}

/// What a scroll frame did, per frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Work {
    painted: f64,
    commands: f64,
    placed: f64,
    styled: f64,
    laid_out: f64,
}

fn scroller(ui: &Ui, shape: Shape) -> NodeId {
    match shape {
        Shape::Document => ui.context().root().unwrap(),
        _ => ui.find("feed").unwrap(),
    }
}

/// Scroll `n` cards half way down, then measure `frames` steps of a
/// finger (31.3 px a frame: between device pixels).
fn work(files: &Mem, n: usize, shape: Shape, frames: usize) -> Work {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(files.clone());
    ui.set_pixel_scale(3.0);
    ui.set_time(0.0);
    let root = ui.load_markup(&page(n, shape)).unwrap();
    ui.set_root(root).unwrap();
    let mut t = 0.0;
    let mut frame = |ui: &mut Ui| {
        t += 1.0 / 120.0;
        ui.set_time(t);
        let stats = ui.update(W, H);
        let commands = ui.display_list().total_len();
        (stats, ui.stats(), commands)
    };
    // The pictures are decoded on worker threads, and every picture must
    // be decoded before the frames that count: one that comes during them
    // is laid out and placed in the frame it comes in, at a time that
    // depends on the load of the machine. A decode that started while its
    // card was near the view goes on after the card left it (it is held,
    // and `images_loading` does not count it), so all 8 files are warmed
    // and the waits end only when all 8 are decoded and no decode runs.
    // The waits do not move the UI's clock: the frames that count start
    // at the same time on any machine.
    for k in 0..8 {
        ui.warm_image(&format!("p/{k}.jpg"), None).unwrap();
    }
    let settle = |ui: &mut Ui, frame: &mut dyn FnMut(&mut Ui) -> (renderfi::FrameStats, renderfi::FrameStats, usize)| {
        for _ in 0..4 {
            frame(ui);
        }
        let busy = |ui: &Ui| {
            let s = ui.image_stats();
            ui.images_loading() > 0 || ui.assets_pending() > 0 || s.running > 0 || s.decoded < 8
        };
        let end = rf_util::time::Instant::now() + std::time::Duration::from_secs(20);
        while busy(ui) && rf_util::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
            ui.update(W, H);
        }
        assert!(!busy(ui), "{shape:?}: the pictures did not load in 20 s: {:?}", ui.image_stats());
        // (the frames after the last picture came: its node is laid out)
        for _ in 0..4 {
            frame(ui);
        }
    };
    settle(&mut ui, &mut frame);
    let feed = scroller(&ui, shape);
    let mut y = 3000.0;
    ui.set_scroll_offset(feed, 0.0, y);
    settle(&mut ui, &mut frame);
    let placed0 = ui.image_stats().placed;
    let mut w = Work::default();
    for _ in 0..frames {
        y += 31.3;
        ui.set_scroll_offset(feed, 0.0, y);
        let (stats, paint, commands) = frame(&mut ui);
        w.painted += paint.painted as f64;
        w.commands += commands as f64;
        w.styled += stats.styled as f64;
        w.laid_out += stats.laid_out as f64;
    }
    assert!((ui.scroll_offset(feed).1 - y).abs() < 0.5, "{shape:?}: the feed did not scroll to {y}");
    w.placed = (ui.image_stats().placed - placed0) as f64;
    let f = frames as f64;
    Work { painted: w.painted / f, commands: w.commands / f, placed: w.placed / f, styled: w.styled / f, laid_out: w.laid_out / f }
}

#[test]
fn a_scroll_frame_costs_what_is_in_view_not_the_page() {
    let files: HashMap<String, Vec<u8>> = (0..8u32)
        .map(|k| {
            let px = (0..48 * 32).map(|i| 0xFF00_0000 | ((i * 7 + k * 40) & 0xFF) << 8 | (k * 30)).collect();
            (format!("p/{k}.jpg"), rf_image::jpeg::encode(&rf_image::ImageBuf::new(48, 32, px).unwrap(), 80).unwrap())
        })
        .collect();
    let files = Mem(Arc::new(files));
    // (every shape is measured and printed before any of them fails)
    let mut failed: Vec<String> = Vec::new();
    for shape in [Shape::Box, Shape::Turned, Shape::Layer, Shape::Document, Shape::Perspective, Shape::Space, Shape::Moving, Shape::Cards3d] {
        let small = work(&files, 40, shape, 30);
        let large = work(&files, 320, shape, 30);
        println!("{shape:?}: 40 cards {small:?}\n{:>w$}320 cards {large:?}", "", w = format!("{shape:?}: ").len());
        let mut check = |ok: bool, what: String| {
            if !ok {
                failed.push(format!("{shape:?}: {what}"));
            }
        };
        // (a few more for a frame in which a card comes into view at
        // another step of the scroll)
        let mut near = |a: f64, b: f64, what: &str| check(b <= a * 1.15 + 4.0, format!("{what} grows with the page: {a} for 40 cards, {b} for 320"));
        near(small.painted, large.painted, "nodes painted");
        near(small.commands, large.commands, "commands");
        near(small.placed, large.placed, "pictures placed");
        // (the list that moves is styled and placed in each frame: one node)
        let moving = if matches!(shape, Shape::Moving) { 1.0 } else { 0.0 };
        check(large.styled <= moving && large.laid_out <= moving, format!("a scroll frame styles or lays out: {large:?}"));
        // what a scroll frame does is small: a phone's screen of cards
        check(large.painted < 400.0, format!("{large:?}"));
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// What a page puts around its rows.
type Around = fn(&str) -> String;

/// The pass of the image cache after a small change in view places the
/// pictures near the view, not all of them, also when they are in a sticky
/// box, in a `display: none` box in a fixed box, or in positioned rows that
/// a layer on the page lifts. It placed every picture below such a box in
/// each pass (found by the guard against hidden work, src/hidden_work_tests.rs).
#[test]
fn pictures_in_sticky_hidden_and_lifted_boxes_are_not_placed_by_a_change_in_view() {
    let files: HashMap<String, Vec<u8>> = (0..4u32)
        .map(|k| {
            let px = (0..48 * 32).map(|i| 0xFF00_0000 | ((i * 7 + k * 40) & 0xFF) << 8).collect();
            (format!("p/{k}.jpg"), rf_image::jpeg::encode(&rf_image::ImageBuf::new(48, 32, px).unwrap(), 80).unwrap())
        })
        .collect();
    let files = Mem(Arc::new(files));
    let rows = |n: usize| (0..n).map(|i| format!(r#"<div class="row"><img src="p/{}.jpg" alt="">Row {i:04}</div>"#, i % 4)).collect::<String>();
    let shapes: [(&str, Around); 3] = [
        ("sticky", |r| format!(r#"<div class="stick"><div class="clip">{r}</div></div>"#)),
        ("hidden in a fixed box", |r| format!(r#"<div class="fix"><div class="row">shown</div><div class="none">{r}</div></div>"#)),
        ("lifted by a layer", |r| format!(r#"<div class="lay row">a layer</div><div class="list">{r}</div>"#)),
    ];
    let placed = |n: usize, shape: Around| {
        let page = format!(
            r#"<!DOCTYPE html><link rel="preset" href="html"><html><head><style>
body {{ margin: 0 }} .row {{ position: relative; display: flex; height: 40px; gap: 8px }} .row img {{ width: 48px; height: 32px }}
.stick {{ position: sticky; top: 0 }} .clip {{ height: 140px; overflow: hidden }} .fix {{ position: fixed; right: 0; bottom: 0; width: 200px; height: 200px; overflow: hidden }}
.none {{ display: none }} .lay {{ opacity: 0.9 }} .list {{ margin-top: 900px }} #chg.on {{ background-color: #ff0000 }}
</style></head><body><div id="chg" class="row">change</div>{}</body></html>"#,
            shape(&rows(n))
        );
        let mut ui = Ui::with_threads(1);
        ui.set_assets(files.clone());
        ui.set_time(0.0);
        let root = ui.load_markup(&page).unwrap();
        ui.set_root(root).unwrap();
        ui.update(W, H);
        let end = rf_util::time::Instant::now() + std::time::Duration::from_secs(20);
        while (ui.images_loading() > 0 || ui.assets_pending() > 0) && rf_util::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
            ui.update(W, H);
        }
        // (the frames after the last picture came: its node is laid out at its size)
        for _ in 0..3 {
            ui.update(W, H);
            ui.display_list();
        }
        let before = ui.image_stats().placed;
        let chg = ui.find("chg").unwrap();
        ui.set_class(chg, "on", true).unwrap();
        ui.set_time(0.1);
        ui.update(W, H);
        ui.display_list();
        ui.image_stats().placed - before
    };
    for (name, shape) in shapes {
        // (60 rows fill the room around the view in which pictures count as near)
        let (few, many) = (placed(60, shape), placed(300, shape));
        assert!(many <= few, "{name}: a change in view placed {few} pictures with 60 rows, {many} with 300");
    }
}
