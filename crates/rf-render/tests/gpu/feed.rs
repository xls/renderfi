//! A long feed of large pictures that scrolls, drawn on the GPU frame by
//! frame: the News page of a port on a phone. Cards with a picture that
//! covers them (60 `<image>` nodes), a display with two pixels per logical
//! pixel, a scroll that stops between pixels, and a small picture budget.
//!
//! In every frame each picture on screen that the frame before showed is
//! drawn (never the card's background in its place). A picture is made
//! once while it stays on screen. A frame makes one new picture (the
//! upload budget is zero here; a window has 2 ms, `rf_app::IMAGE_UPLOAD_BUDGET`).
//!
//! `feed_scroll_costs` (ignored) measures the same page at the sizes of a
//! phone and prints the frame times and the work of the atlas.
//!
//! Shared by the GPU backends: each backend's `tests/feed.rs` includes
//! this file. `crate::backend` names the renderer under test.

use crate::backend::{Gpu, Options};
use renderfi::Ui;
use rf_render::gpu::BuilderOptions;

const CLEAR: u32 = 0xFF00_0000;
/// The background of a card (`#334455`).
const CARD: u32 = 0xFF33_4455;
/// Pictures in the feed.
const COUNT: usize = 60;

/// The page: its size and the cards, in logical pixels.
#[derive(Clone, Copy)]
struct Page {
    width: f32,
    height: f32,
    /// The height of a card, the gap between cards and the padding around all.
    card: f32,
    gap: f32,
    padding: f32,
    /// Device pixels per logical pixel.
    scale: f32,
    /// Width and height of the picture files.
    source: (u32, u32),
    /// A real page: each card has a line of text, and a small picture in
    /// the corner of the page changes in every frame (an animated badge).
    /// So the atlas also has pages of glyphs and of pictures for one frame.
    rich: bool,
    /// The style of the box between the scroll container and the cards.
    /// With a `z-index` or `will-change` there (and cards that are no
    /// layers, `plain`), the UI records every card of the page in every
    /// frame, also the ones out of sight: the GPU builder must leave them out.
    strip: &'static str,
    /// The cards are plain boxes with a picture in them: no layer
    /// (`isolation`), no `z-index` on the picture.
    plain: bool,
    /// The page is drawn this much smaller (`transform: scale`): below a
    /// transform the UI leaves out nothing either, and each card is a layer.
    zoom: f32,
}

/// The page of the checks: small, so the frames are quick. A card is not
/// whole pixels high.
const SMALL: Page = Page { width: 160.0, height: 240.0, card: 50.25, gap: 6.0, padding: 4.0, scale: 2.0, source: (48, 16), rich: false, strip: "", plain: false, zoom: 1.0 };
/// A phone: 390 x 844 at two pixels per pixel, pictures 480 pixels wide.
const PHONE: Page = Page { width: 390.0, height: 844.0, card: 211.0, gap: 12.0, padding: 8.0, scale: 2.0, source: (480, 270), rich: true, strip: "", plain: false, zoom: 1.0 };

fn color(i: usize) -> u32 {
    let n = i as u32 + 1;
    0xFF00_0000 | (n * 37 % 256) << 16 | (n * 91 % 256) << 8 | (200 - n)
}

impl Page {
    fn device(&self) -> (u32, u32) {
        ((self.width * self.scale) as u32, (self.height * self.scale) as u32)
    }

    fn ui(&self) -> (Ui, renderfi::NodeId) {
        let mut ui = Ui::with_threads(1);
        ui.set_pixel_scale(self.scale);
        ui.set_stylesheet(
            "feed",
            &format!(
                ".page {{ position: relative; width: {}; height: {}; transform-origin: 0 0; {} }}
                 .feed {{ width: {}; height: {}; overflow-y: scroll; flex-direction: column; background-color: #000000 }}
                 .strip {{ flex-direction: column; flex-shrink: 0; gap: {}; padding: {}; {} }}
                 .card {{ position: relative; flex-shrink: 0; height: {}; border-radius: 6; overflow: hidden; background-color: #334455; {} }}
                 .card image {{ position: absolute; left: 0; top: 0; width: 100%; height: 100%; object-fit: cover; border-radius: inherit; {} }}
                 .title {{ position: absolute; left: 8; bottom: 6; font-size: 15; color: #ffffff }}
                 .badge {{ position: absolute; right: 0; top: 0; width: 6; height: 6 }}",
                self.width,
                self.height,
                if self.zoom == 1.0 { String::new() } else { format!("transform: scale({})", self.zoom) },
                self.width,
                self.height,
                self.gap,
                self.padding,
                self.strip,
                self.card,
                if self.plain { "" } else { "isolation: isolate" },
                if self.plain { "" } else { "z-index: -1" }
            ),
        )
        .unwrap();
        if self.rich {
            ui.load_default_fonts();
            ui.set_image("badge", 12, 12, vec![0xFF00_0000; 144]);
        }
        let mut markup = String::from(r#"<box class="page"><box id="feed" class="feed"><box class="strip">"#);
        for i in 0..COUNT {
            ui.set_image(&format!("p{i}"), self.source.0, self.source.1, vec![color(i); (self.source.0 * self.source.1) as usize]);
            let title = if self.rich { format!(r#"<text class="title">Story {i}: what happened today, and why</text>"#) } else { String::new() };
            markup += &format!(r#"<box class="card"><image src="p{i}"/>{title}</box>"#);
        }
        markup += "</box></box>";
        if self.rich {
            markup += r#"<image class="badge" src="badge"/>"#;
        }
        markup += "</box>";
        let root = ui.load_markup(&markup).unwrap();
        ui.set_root(root).unwrap();
        let feed = ui.find("feed").unwrap();
        (ui, feed)
    }

    /// The top and bottom of card `i` in device pixels at this scroll
    /// offset (not rounded: the frame may put them a pixel off).
    fn card_rows(&self, i: usize, scroll: f32) -> (f32, f32) {
        let top = self.padding + i as f32 * (self.card + self.gap) - scroll;
        (top * self.scale, (top + self.card) * self.scale)
    }

    /// The cards with their middle row in the picture, and that row.
    fn middles(&self, scroll: f32) -> Vec<(usize, u32)> {
        let rows = self.device().1 as f32;
        (0..COUNT)
            .filter_map(|i| {
                let (top, bottom) = self.card_rows(i, scroll);
                let middle = (top + bottom) / 2.0;
                (middle >= 0.0 && middle < rows).then_some((i, middle as u32))
            })
            .collect()
    }

    /// The cards with a pixel near the picture (two pixels of room: the
    /// most that may be on screen).
    fn near(&self, scroll: f32) -> Vec<usize> {
        let rows = self.device().1 as f32;
        (0..COUNT)
            .filter(|&i| {
                let (top, bottom) = self.card_rows(i, scroll);
                bottom > -2.0 && top < rows + 2.0
            })
            .collect()
    }

    fn end(&self) -> f32 {
        2.0 * self.padding + COUNT as f32 * (self.card + self.gap) - self.gap - self.height
    }
}

/// The same color: to the bit on the pixel grid, nearly so through a
/// transform (the picture is filtered there).
fn near_color(a: u32, b: u32, zoom: f32) -> bool {
    let room = if zoom == 1.0 { 0 } else { 3 };
    (0..4).all(|i| ((a >> (8 * i)) & 0xFF).abs_diff((b >> (8 * i)) & 0xFF) <= room)
}

fn renderer(builder: BuilderOptions) -> Option<Gpu> {
    match Gpu::new(&Options { builder, ..Default::default() }) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED: no {} device ({e})", crate::backend::NAME);
            None
        }
    }
}

/// What a run of frames did.
#[derive(Debug, Default)]
struct Run {
    frames: usize,
    /// Pictures made (scaled and copied into the atlas).
    made: usize,
    /// The most pictures one frame made, and the most atlas bytes one frame uploaded.
    most: usize,
    most_bytes: usize,
    bytes: usize,
    /// Cards that came near the picture.
    entered: usize,
    /// Times a card showed its background though the frame before showed its picture.
    lost: usize,
    /// Frames with a card that showed its background.
    empty_frames: usize,
    /// Frame times in microseconds: the display list, the build, all of the GPU frame.
    list: Vec<u128>,
    build: Vec<u128>,
    frame: Vec<u128>,
}

/// One frame at `scroll`; `shown`: the cards whose picture the frame
/// before showed, set for this frame.
#[allow(clippy::too_many_arguments)]
fn frame(page: &Page, ui: &mut Ui, feed: renderfi::NodeId, gpu: &mut Gpu, scroll: f32, shown: &mut Vec<usize>, near: &mut Vec<usize>, run: &mut Run) {
    let (width, height) = page.device();
    ui.set_scroll_offset(feed, 0.0, scroll);
    if page.rich {
        ui.set_image("badge", 12, 12, vec![0xFF00_0000 | run.frames as u32; 144]);
    }
    let t0 = rf_util::time::Instant::now();
    ui.update(page.width, page.height);
    let (list, fonts) = ui.prepare_frame(page.width, page.height);
    let t1 = rf_util::time::Instant::now();
    let surface = gpu.render_to_surface(list, fonts, width, height, page.scale, CLEAR).unwrap();
    let t2 = rf_util::time::Instant::now();
    let stats = gpu.stats();
    let mut now = Vec::new();
    let mut empty = false;
    for (i, row) in page.middles(scroll) {
        let pixel = surface.pixel((width as f32 / 2.0 * page.zoom) as u32, (row as f32 * page.zoom) as u32);
        if near_color(pixel, color(i), page.zoom) {
            now.push(i);
        } else {
            assert!(near_color(pixel, CARD, page.zoom), "frame {}: card {i} shows {pixel:#x}: not its picture {:#x}, not its background", run.frames, color(i));
            empty = true;
            run.lost += shown.contains(&i) as usize;
        }
    }
    let near_now = page.near(scroll);
    run.entered += near_now.iter().filter(|i| !near.contains(i)).count();
    run.frames += 1;
    run.empty_frames += empty as usize;
    run.made += stats.build.sprites_drawn;
    run.most = run.most.max(stats.build.sprites_drawn);
    run.most_bytes = run.most_bytes.max(stats.atlas_bytes);
    run.bytes += stats.atlas_bytes;
    run.list.push((t1 - t0).as_micros());
    run.build.push(stats.build.micros);
    run.frame.push((t2 - t1).as_micros());
    (*shown, *near) = (now, near_now);
}

/// Scroll from `from` to `to` by `step` logical pixels a frame.
#[allow(clippy::too_many_arguments)]
fn scroll(page: &Page, ui: &mut Ui, feed: renderfi::NodeId, gpu: &mut Gpu, from: f32, to: f32, step: f32, state: &mut (Vec<usize>, Vec<usize>)) -> Run {
    let mut run = Run::default();
    let frames = ((to - from).abs() / step) as usize;
    for n in 0..=frames {
        let at = from + (to - from).signum() * n as f32 * step;
        frame(page, ui, feed, gpu, at, &mut state.0, &mut state.1, &mut run);
    }
    run
}

fn low_budget(page_size: u32, pages: usize) -> BuilderOptions {
    BuilderOptions { page_size, picture_budget: Some(pages * (page_size * page_size * 4) as usize), upload_budget: Some(std::time::Duration::ZERO), ..Default::default() }
}

/// Six cards on screen need two pages; the budget is one.
#[test]
fn a_feed_of_pictures_scrolls_without_an_empty_card() {
    feed_scrolls(SMALL);
}

/// The same when the UI records all 60 cards in every frame: the content
/// of the scroll container has a `z-index`, or is a layer.
#[test]
fn a_feed_scrolls_when_the_list_holds_every_card_of_the_page() {
    feed_scrolls(Page { strip: "position: relative; z-index: 1", plain: true, ..SMALL });
    feed_scrolls(Page { strip: "will-change: transform", plain: true, ..SMALL });
}

/// The same below a transform: the page is drawn at half its size. Only
/// the layers of the cards in sight are drawn.
#[test]
fn a_feed_scrolls_in_a_page_that_is_scaled() {
    feed_scrolls(Page { zoom: 0.5, ..SMALL });
}

fn feed_scrolls(page: Page) {
    let Some(mut gpu) = renderer(low_budget(512, 1)) else { return };
    let (mut ui, feed) = page.ui();
    let mut state = (Vec::new(), Vec::new());
    // the page opens: the pictures come one per frame
    let open = scroll(&page, &mut ui, feed, &mut gpu, 0.0, 0.0, 1.0, &mut state);
    assert_eq!(open.made, 1);
    for _ in 0..8 {
        scroll(&page, &mut ui, feed, &mut gpu, 0.0, 0.0, 1.0, &mut state);
    }
    assert_eq!(state.0, [0, 1, 2, 3], "the first cards show their pictures");
    assert_eq!(gpu.stats().build.pictures.made, 5, "the pictures in sight, not the 60 of the page");
    assert!(gpu.stats().build.layers_drawn + gpu.stats().build.layers_reused <= 6, "the layers in sight: {:?}", gpu.stats().build);
    let before = gpu.stats().build.pictures;

    // down, by a part of a pixel in each frame
    let down = scroll(&page, &mut ui, feed, &mut gpu, 0.0, page.end(), 5.3, &mut state);
    let counts = gpu.stats().build.pictures;
    assert_eq!(down.lost, 0, "a picture that was shown is shown in the next frame: {down:?}");
    assert_eq!(counts.made_again, 0, "no picture is made a second time: {counts:?}");
    assert_eq!(counts.made, COUNT as u64, "each picture is made once: {counts:?}");
    assert!(down.most <= 1, "one new picture a frame: {}", down.most);
    assert!(down.most_bytes <= 512 * 512 * 4, "a frame uploads a picture, not the atlas: {} bytes", down.most_bytes);
    // (at half the size all pictures fit the budget)
    assert!(page.zoom < 1.0 || counts.pages_cleared > before.pages_cleared + 5, "the pages of pictures that left are used again: {counts:?}");
    let s = gpu.stats().build;
    assert!(s.picture_bytes <= 3 * 512 * 512 * 4, "{} bytes of pages", s.picture_bytes);
    assert_eq!(s.atlas_resets, 0);

    // back up, faster: the pictures that left the atlas are made again as
    // they come in, each once
    let made = counts.made;
    let up = scroll(&page, &mut ui, feed, &mut gpu, page.end(), 0.0, 17.9, &mut state);
    let counts = gpu.stats().build.pictures;
    assert_eq!(up.lost, 0, "{up:?}");
    assert!(up.most <= 1, "{}", up.most);
    assert!(counts.made - made <= up.entered as u64, "{} made for {} cards that came in", counts.made - made, up.entered);

    // at rest: nothing is made, nothing is uploaded
    for _ in 0..10 {
        scroll(&page, &mut ui, feed, &mut gpu, 0.0, 0.0, 1.0, &mut state);
    }
    let rest = scroll(&page, &mut ui, feed, &mut gpu, 0.0, 0.0, 1.0, &mut state);
    assert_eq!((rest.made, rest.bytes, rest.empty_frames), (0, 0, 0));
    // the numbers an app reads after each frame
    let r = gpu.render_stats();
    assert_eq!((r.uploads, r.upload_bytes, r.pictures_made, r.pictures_made_again, r.pictures_waiting, r.pictures_stood_in, r.pages_cleared, r.bytes_cleared), (0, 0, 0, 0, 0, 0, 0, 0), "{r:?}");
    assert!(r.atlas_pages >= 2 && r.atlas_bytes >= r.picture_bytes && r.picture_bytes > 0 && r.drawn_pixels > 0, "{r:?}");
}

/// With room for all pictures: down and back up makes each picture once.
#[test]
fn a_feed_that_fits_the_budget_keeps_its_pictures() {
    let page = SMALL;
    let Some(mut gpu) = renderer(low_budget(512, 16)) else { return };
    let (mut ui, feed) = page.ui();
    let mut state = (Vec::new(), Vec::new());
    let down = scroll(&page, &mut ui, feed, &mut gpu, 0.0, page.end(), 7.1, &mut state);
    let up = scroll(&page, &mut ui, feed, &mut gpu, page.end(), 0.0, 23.3, &mut state);
    let counts = gpu.stats().build.pictures;
    assert_eq!((down.lost, up.lost, up.made, up.empty_frames), (0, 0, 0, 0));
    assert_eq!((counts.made, counts.made_again, counts.pages_cleared), (COUNT as u64, 0, 0), "{counts:?}");
}

fn part(times: &[u128], share: f64) -> f64 {
    let mut sorted = times.to_vec();
    sorted.sort_unstable();
    sorted[((sorted.len() - 1) as f64 * share) as usize] as f64 / 1000.0
}

/// The costs of the feed at the sizes of a phone, with the options of a
/// window (the default budgets, 2 ms a frame for new pictures):
/// `cargo test --release -p rf-vulkan --test feed feed_scroll_costs -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn feed_scroll_costs() {
    feed_costs("the UI leaves out the cards out of sight", PHONE);
    feed_costs("the list holds every card of the page (the page is scaled to 90%)", Page { zoom: 0.9, ..PHONE });
}

fn feed_costs(name: &str, page: Page) {
    let options = BuilderOptions { upload_budget: Some(std::time::Duration::from_millis(2)), ..Default::default() };
    let Some(mut gpu) = renderer(options) else { return };
    let (mut ui, feed) = page.ui();
    let mut state = (Vec::new(), Vec::new());
    for _ in 0..10 {
        scroll(&page, &mut ui, feed, &mut gpu, 0.0, 0.0, 1.0, &mut state);
    }
    println!("\n{name}");
    println!("{}: {COUNT} pictures of {} x {} px in cards of {} x {} px, a view of {} x {} px", crate::backend::NAME, page.source.0, page.source.1, (page.width - 2.0 * page.padding) * page.scale, page.card * page.scale, page.device().0, page.device().1);
    // a drag (11.3 px a frame), then a fling back (41.7 px a frame), twice
    for (name, from, to, step) in [("down", 0.0, page.end(), 11.3), ("up", page.end(), 0.0, 41.7), ("down again", 0.0, page.end(), 11.3), ("up again", page.end(), 0.0, 41.7)] {
        let run = scroll(&page, &mut ui, feed, &mut gpu, from, to, step, &mut state);
        println!(
            "{name:>10}: {} frames, {} with an empty card ({} cards lost their picture); sprites made {} (pictures, glyphs, the badge; most in a frame {}); uploaded {:.1} MB (most in a frame {:.2} MB)",
            run.frames,
            run.empty_frames,
            run.lost,
            run.made,
            run.most,
            run.bytes as f64 / 1048576.0,
            run.most_bytes as f64 / 1048576.0
        );
        println!(
            "{:>10}  ms per frame, median / 95% / worst: display list {:.2} / {:.2} / {:.2}, build {:.2} / {:.2} / {:.2}, GPU frame with read back {:.2} / {:.2} / {:.2}",
            "",
            part(&run.list, 0.5),
            part(&run.list, 0.95),
            part(&run.list, 1.0),
            part(&run.build, 0.5),
            part(&run.build, 0.95),
            part(&run.build, 1.0),
            part(&run.frame, 0.5),
            part(&run.frame, 0.95),
            part(&run.frame, 1.0)
        );
    }
    let s = gpu.stats().build;
    println!("atlas: {:.0} MB of picture pages (budget {:.0} MB), resets {}; {:?}", s.picture_bytes as f64 / 1048576.0, s.picture_budget as f64 / 1048576.0, s.atlas_resets, s.pictures);
    println!("layers: {} kept, {:.0} MB", s.layers_kept, s.layer_bytes as f64 / 1048576.0);
}
