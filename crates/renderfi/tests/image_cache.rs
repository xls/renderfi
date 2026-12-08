//! The image cache: decode order, cancelling, the memory budget, decodes
//! off the UI thread and decoding at the shown size (image_cache.rs).
//!
//! The pictures here are "FAKE" files: a tiny header with a size and a
//! colour, decoded by a test decoder that notes the order and the thread
//! of each decode. One test uses real JPEG files made by rf-image's encoder.

use renderfi::{AssetSource, NodeId, Ui};
use rf_image::{DecodeOptions, DecoderProvider, ImageBuf, Source};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Files in memory.
struct Mem(HashMap<String, Vec<u8>>);

impl AssetSource for Mem {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.0.get(path).map(|b| Cow::Borrowed(b.as_slice()))
    }
}

/// What the fake decoder saw: (file number, thread).
type Log = Arc<Mutex<Vec<(u32, std::thread::ThreadId)>>>;

/// "FAKE", width, height, number (u32 each, little endian).
struct Fake(Log);

fn fake_file(n: u32, w: u32, h: u32) -> Vec<u8> {
    let mut f = b"FAKE".to_vec();
    for v in [w, h, n] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f
}

impl DecoderProvider for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn name(&self) -> &'static str {
        "Fake image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["fake"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"FAKE")
    }
    fn probe(&self, source: &Source<'_>) -> rf_image::Result<rf_image::ImageMeta> {
        let b = source.bytes();
        let v = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        Ok(rf_image::ImageMeta { width: v(4), height: v(8), format: "fake", has_alpha: false, orientation: rf_image::Orientation::Normal })
    }
    fn decode(&self, source: &Source<'_>, _: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        let b = source.bytes();
        let v = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let (w, h, n) = (v(4), v(8), v(12));
        self.0.lock().unwrap().push((n, std::thread::current().id()));
        ImageBuf::new(w, h, vec![0xFF00_0000 | ((n * 0x0010_2030) & 0xFF_FFFF); (w * h) as usize])
    }
}

/// A UI with `count` fake pictures of `w x h` pixels in a scroll column
/// of `boxes` (CSS sizes of each node), in a window `win` high.
fn column(count: u32, w: u32, h: u32, threads: usize) -> (Ui, Log, NodeId) {
    let log: Log = Arc::default();
    let mut ui = Ui::with_threads(1);
    ui.image_codecs_mut().add_decoder_first(Arc::new(Fake(log.clone())));
    ui.set_image_threads(threads);
    let files = (0..count).map(|n| (format!("p/{n}.fake"), fake_file(n, w, h))).collect();
    ui.set_assets(Mem(files));
    let items: String = (0..count).map(|n| format!(r#"<image id="i{n}" src="p/{n}.fake"/>"#)).collect();
    let root = ui.load_markup(&format!(r#"<box id="list" style="width: 100; height: 100; overflow: scroll; flex-direction: column">{items}</box>"#)).unwrap();
    ui.set_stylesheet("t", "image { width: 40; height: 50; flex-shrink: 0 } image:loading { background-color: #888 }").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.find("list").unwrap();
    (ui, log, list)
}

/// Update until `done` or 10 seconds pass.
fn until(ui: &mut Ui, done: impl Fn(&Ui) -> bool) {
    let t = rf_util::time::Instant::now();
    loop {
        ui.update(200.0, 100.0);
        if done(ui) {
            return;
        }
        assert!(t.elapsed().as_secs() < 10, "timed out: {:?}", ui.image_stats());
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn order(log: &Log) -> Vec<u32> {
    log.lock().unwrap().iter().map(|e| e.0).collect()
}

#[test]
fn visible_pictures_decode_first_then_near_then_the_rest() {
    // decodes run in `update` (no threads), so the order is exact
    let (mut ui, log, _) = column(12, 20, 20, 0);
    ui.set_image_time_slice(std::time::Duration::from_secs(5));
    ui.update(200.0, 100.0); // layout; the cache queues the decodes
    assert!(order(&log).is_empty(), "nothing decodes in the update that lays out");
    until(&mut ui, |ui| ui.image_stats().decoded == 12);
    // 0 and 1 show (100 high, 50 each), 2 and 3 are within a view height,
    // the rest follow by distance
    assert_eq!(order(&log), (0..12).collect::<Vec<_>>());
    let s = ui.image_stats();
    assert_eq!((s.images, s.decodes, s.queued, s.held), (12, 12, 0, 0));
}

/// A wait for `images_loading() == 0` ends when every decode that will
/// run has run: also those of pictures far from the view while the cache
/// has room (they decode, and change their nodes, after the near ones).
#[test]
fn far_pictures_that_will_decode_count_as_loading() {
    let (mut ui, _, _) = column(12, 20, 20, 0);
    // (one decode per update: the slice is spent after the first)
    ui.set_image_time_slice(std::time::Duration::ZERO);
    ui.update(200.0, 100.0);
    let mut updates = 0;
    while ui.images_loading() > 0 && updates < 100 {
        ui.update(200.0, 100.0);
        updates += 1;
    }
    let s = ui.image_stats();
    assert_eq!((s.decoded, s.queued, s.held), (12, 0, 0), "after {updates} updates: {s:?}");
}

#[test]
fn the_rest_waits_while_the_cache_is_half_full() {
    let (mut ui, log, _) = column(12, 20, 20, 0);
    ui.set_image_time_slice(std::time::Duration::from_secs(5));
    // 20 x 20 pictures in 40 x 50 boxes: 1600 bytes each. 0 and 1 show,
    // 2 to 4 are within a view height (100): those five fill half
    ui.set_image_budget(5 * 1600 * 2);
    until(&mut ui, |ui| ui.image_stats().decoded >= 5 && ui.images_loading() == 0);
    assert_eq!(order(&log), [0, 1, 2, 3, 4]);
    let s = ui.image_stats();
    assert_eq!((s.decoded, s.held), (5, 7), "{s:?}");
    assert_eq!(ui.assets_pending(), 0, "held pictures do not count as loading");
    assert_eq!(ui.select("image:loading").unwrap().len(), 7, "they show :loading");
}

#[test]
fn decodes_that_scroll_away_move_back_and_gone_ones_are_cancelled() {
    let (mut ui, log, list) = column(40, 20, 20, 0);
    ui.set_image_time_slice(std::time::Duration::from_millis(0)); // one decode per update
    ui.set_image_budget(10 * 1600); // the far ones are held after a few
    ui.update(200.0, 100.0);
    ui.update(200.0, 100.0); // decodes 0
    assert_eq!(order(&log), [0]);
    // jump to the end: 36..39 are on screen now and go first
    ui.set_scroll_offset(list, 0.0, 40.0 * 50.0 - 100.0);
    ui.update(200.0, 100.0);
    until(&mut ui, |ui| ui.image_size("p/39.fake").is_some() && ui.image_size("p/38.fake").is_some());
    // (the update that scrolls runs one decode with the old priorities
    // before it looks at the new screen)
    let seen = order(&log);
    assert!(seen[2..4].iter().all(|n| *n >= 38), "the new screen first: {seen:?}");
    assert!(!seen.contains(&2) && !seen.contains(&3), "the old near ones went back: {seen:?}");
    // remove the nodes of pictures still waiting: their decodes are dropped
    let before = order(&log).len();
    let waiting: Vec<u32> = (0..40).filter(|n| ui.image_size(&format!("p/{n}.fake")).is_none()).collect();
    assert!(!waiting.is_empty());
    for n in &waiting {
        let node = ui.find(&format!("i{n}")).unwrap();
        ui.destroy(node).unwrap();
    }
    for _ in 0..20 {
        ui.update(200.0, 100.0);
    }
    let after = order(&log);
    assert!(after[before..].iter().all(|n| !waiting.contains(n)), "decoded after removal: {:?}", &after[before..]);
    let s = ui.image_stats();
    assert!(s.cancelled > 0 && s.queued + s.held == 0, "{s:?}");
}

#[test]
fn the_budget_drops_pictures_off_screen_and_they_come_back() {
    let (mut ui, log, list) = column(30, 40, 50, 2);
    ui.set_image_prefetch(0.0);
    // 40 x 50 pictures: 8000 bytes each; room for 5
    ui.set_image_budget(5 * 8000);
    until(&mut ui, |ui| ui.image_stats().decoded >= 2 && ui.images_loading() == 0);
    for step in 1..=14 {
        ui.set_scroll_offset(list, 0.0, step as f32 * 100.0);
        until(&mut ui, |ui| ui.images_loading() == 0);
        let s = ui.image_stats();
        assert!(s.bytes <= s.budget, "step {step}: {s:?}");
    }
    let s = ui.image_stats();
    assert!(s.evictions >= 20 && s.peak_bytes <= s.budget, "{s:?}");
    // an early picture is a preview now, with its size for layout kept
    assert_eq!(ui.image_size("p/0.fake"), Some((40, 50)));
    assert_eq!(ui.image_pixel_size("p/0.fake"), Some((6, 8)));
    let before = ui.image_stats().decodes;
    // back to the top: it decodes again, and shows :loading meanwhile
    ui.set_scroll_offset(list, 0.0, 0.0);
    ui.update(200.0, 100.0);
    let first = ui.find("i0").unwrap();
    assert!(ui.matches(first, ":loading").unwrap() || ui.image_pixel_size("p/0.fake") == Some((40, 50)));
    until(&mut ui, |ui| ui.image_pixel_size("p/0.fake") == Some((40, 50)));
    assert!(!ui.matches(first, ":loading").unwrap());
    assert!(ui.image_stats().decodes > before);
    assert!(order(&log).iter().filter(|&&n| n == 0).count() >= 2);
}

#[test]
fn decodes_never_run_on_the_ui_thread() {
    let (mut ui, log, list) = column(20, 30, 30, 2);
    until(&mut ui, |ui| ui.images_loading() == 0 && ui.image_stats().decoded >= 4);
    ui.set_scroll_offset(list, 0.0, 600.0);
    until(&mut ui, |ui| ui.images_loading() == 0 && ui.image_size("p/13.fake").is_some());
    let me = std::thread::current().id();
    let log = log.lock().unwrap();
    assert!(log.len() >= 6);
    assert!(log.iter().all(|(_, t)| *t != me), "a decode ran on the UI thread");
}

/// A photo-like test picture (no sin or cos: the same bits everywhere).
fn picture(w: u32, h: u32) -> ImageBuf {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let ring = ((x as i64 - 300).pow(2) + (y as i64 - 250).pow(2)) as u32 / 900 % 64;
            let r = (x * 200 / w + ring).min(255);
            let g = (y * 180 / h + 40).min(255);
            let b = if (x / 50 + y / 50) % 2 == 0 { 200 } else { 90 };
            0xFF00_0000 | (r << 16) | (g << 8) | b
        })
        .collect();
    ImageBuf::new(w, h, px).unwrap()
}

#[test]
fn pictures_decode_at_their_size_on_screen() {
    let mut ui = Ui::with_threads(1);
    let mut files = HashMap::new();
    files.insert("big.jpg".to_string(), rf_image::jpeg::encode(&picture(800, 600), 85).unwrap());
    files.insert("big.bmp".to_string(), {
        let mut out = Vec::new();
        let reg = rf_image::Registry::standard();
        reg.encoder_by_id("bmp").unwrap().encode(&picture(400, 300), &Default::default(), &mut out).unwrap();
        out
    });
    ui.set_assets(Mem(files));
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: row; align-items: flex-start; gap: 4; padding: 4; background-color: #202020">
                 <image id="j" src="big.jpg" style="width: 100; height: 75"/>
                 <image id="b" src="big.bmp" fit="cover" style="width: 40; height: 40"/>
                 <image id="n" src="big.bmp" style="width: 60"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_pixel_scale(2.0);
    until(&mut ui, |ui| ui.assets_pending() == 0 && ui.images_loading() == 0);
    // 100 x 75 at scale 2: 200 x 150 device pixels, decoded at the next
    // step up (224 x 160), covering it: 224 x 168. JPEG decodes at 1/2 (400
    // x 300) in the inverse DCT, then scales down.
    assert_eq!(ui.image_size("big.jpg"), Some((800, 600)));
    assert_eq!(ui.image_pixel_size("big.jpg"), Some((224, 168)));
    // two nodes show the BMP: the larger one sets the size (60 wide, its
    // height from the picture: 45; at scale 2: 128 x 96 after the step up)
    assert_eq!(ui.image_size("big.bmp"), Some((400, 300)));
    assert_eq!(ui.image_pixel_size("big.bmp"), Some((128, 96)));
    let n = ui.find("n").unwrap();
    let r = ui.layout(n).unwrap().rect;
    assert_eq!((r.width, r.height), (60.0, 45.0), "the layout uses the natural size");
    let s = ui.image_stats();
    assert_eq!((s.decoded, s.bytes), (2, (224 * 168 + 128 * 96) * 4));
    let surface = ui.render(220, 90, 2.0);
    let text = format!(
        "big.jpg: natural {:?}, pixels {:?}\nbig.bmp: natural {:?}, pixels {:?}\nnode n: {} x {}\ncache: {} pictures, {} bytes\n",
        ui.image_size("big.jpg").unwrap(),
        ui.image_pixel_size("big.jpg").unwrap(),
        ui.image_size("big.bmp").unwrap(),
        ui.image_pixel_size("big.bmp").unwrap(),
        r.width,
        r.height,
        s.decoded,
        s.bytes
    );
    let here = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    rf_testkit::Golden::new(here.join("tests/golden"), here.join("../../out/golden")).check("decode-at-size").text("txt", &text).hash(&surface).finish();
}

#[test]
fn broken_pictures_match_broken() {
    let mut ui = Ui::with_threads(1);
    let mut files = HashMap::new();
    files.insert("bad.png".to_string(), b"\x89PNG\r\n\x1a\nbroken".to_vec());
    ui.set_assets(Mem(files));
    let root = ui.load_markup(r#"<box><image id="a" src="bad.png" style="width: 10; height: 10"/><image id="b" src="none.png"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    until(&mut ui, |ui| ui.assets_pending() == 0);
    ui.update(200.0, 100.0);
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    assert!(ui.matches(a, ":broken").unwrap() && ui.matches(b, ":broken").unwrap());
    assert!(!ui.matches(a, ":loading").unwrap());
    // another src: no longer broken
    ui.set_image("ok", 1, 1, vec![0xFF00_0000]);
    ui.set(a, "src", "ok").unwrap();
    ui.update(200.0, 100.0);
    ui.update(200.0, 100.0);
    assert!(!ui.matches(a, ":broken").unwrap());
    ui.take_warnings();
}

/// A photo gallery: one flex-wrap box of 3,000 pictures in boxes of a set
/// size, scrolled with a mouse wheel for 2 seconds of 60 Hz frames (a notch
/// every third frame). Pictures arrive all the time while it scrolls; a
/// picture in a box of a set size changes no layout, so no frame lays the
/// list out again. Prints the frame times.
#[test]
fn a_wheel_scroll_of_a_gallery_lays_nothing_out() {
    use renderfi::{Input, ScrollSource};
    let log: Log = Arc::default();
    let mut ui = Ui::with_threads(1);
    ui.image_codecs_mut().add_decoder_first(Arc::new(Fake(log.clone())));
    ui.set_image_threads(2);
    let count = 3000;
    let files = (0..count).map(|n| (format!("p/{n}.fake"), fake_file(n, 64, 48))).collect();
    ui.set_assets(Mem(files));
    let items: String = (0..count).map(|n| format!(r#"<image src="p/{n}.fake"/>"#)).collect();
    let root = ui.load_markup(&format!(r#"<box id="grid" style="width: 100%; height: 100%; overflow: scroll; flex-direction: row; flex-wrap: wrap; gap: 4; align-content: flex-start">{items}</box>"#)).unwrap();
    ui.set_stylesheet("t", "image { width: 60; height: 45; flex-shrink: 0; border-radius: 4 } image:loading { background-color: #888 }").unwrap();
    ui.set_root(root).unwrap();
    let grid = ui.find("grid").unwrap();
    let (w, h) = (640.0, 480.0);
    ui.set_time(0.0);
    ui.update(w, h);
    ui.input(Input::PointerMove { x: 100.0, y: 100.0 });
    let frames = 120;
    let (mut times, mut relayouts, mut arrived) = (Vec::new(), 0, 0);
    for k in 0..frames {
        ui.set_time(k as f64 / 60.0);
        if k % 3 == 0 && k < 90 {
            ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
        }
        let before = ui.image_stats().decodes;
        let t = rf_util::time::Instant::now();
        let s = ui.update(w, h);
        let _ = ui.display_list();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        arrived += (ui.image_stats().decodes - before) as usize;
        relayouts += usize::from(s.relayout);
        // (decodes run on 2 threads meanwhile)
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    times.sort_by(f64::total_cmp);
    let p = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    println!("gallery wheel scroll: {frames} frames, p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms; {arrived} pictures arrived; {relayouts} frames laid out", p(0.5), p(0.95), p(1.0));
    assert_eq!(ui.scroll_offset(grid).1, 30.0 * 48.0, "30 notches of 48 px");
    assert!(arrived > 20, "pictures arrived while it scrolled ({arrived})");
    assert_eq!(relayouts, 0, "no frame lays the list out again");
    // and the pictures show: the first one in view is picture 300 (rows of
    // 10 pictures, 49 px apart: row 30 is 30 px down)
    let t = rf_util::time::Instant::now();
    while ui.images_loading() > 0 {
        assert!(t.elapsed().as_secs() < 10, "pictures did not load");
        std::thread::sleep(std::time::Duration::from_millis(1));
        ui.update(w, h);
    }
    let shot = ui.render(w as u32, h as u32, 1.0);
    let want = 0xFF00_0000 | ((300u32.wrapping_mul(0x0010_2030)) & 0xFF_FFFF);
    assert_eq!(shot.pixel(30, 52), want, "picture 300 shows");
}

/// Gap 520: a decoded picture that no node shows on screen or near it is
/// dropped after `set_image_unused_time`, under the budget too; it comes
/// back when it is shown again. `None` keeps it until the budget is full.
#[test]
fn pictures_out_of_use_are_dropped_after_a_while() {
    let (mut ui, _, list) = column(10, 40, 50, 0);
    ui.set_image_time_slice(std::time::Duration::from_secs(5));
    ui.set_image_prefetch(0.0);
    ui.set_time(0.0);
    ui.set_image_unused_time(Some(1.0));
    until(&mut ui, |ui| ui.image_pixel_size("p/0.fake") == Some((40, 50)) && ui.image_pixel_size("p/1.fake") == Some((40, 50)));
    // to the end: 0 and 1 leave the screen
    ui.set_scroll_offset(list, 0.0, 400.0);
    until(&mut ui, |ui| ui.image_pixel_size("p/9.fake") == Some((40, 50)));
    ui.set_time(0.5);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("p/0.fake"), Some((40, 50)), "not yet");
    ui.set_time(1.5);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("p/0.fake"), Some((6, 8)), "dropped: its preview stays");
    assert_eq!(ui.image_size("p/0.fake"), Some((40, 50)), "with its size");
    assert_eq!(ui.image_pixel_size("p/9.fake"), Some((40, 50)), "the one on screen stays");
    // back: decoded again
    ui.set_scroll_offset(list, 0.0, 0.0);
    until(&mut ui, |ui| ui.image_pixel_size("p/0.fake") == Some((40, 50)));
    // with None they stay
    ui.set_image_unused_time(None);
    ui.set_scroll_offset(list, 0.0, 400.0);
    until(&mut ui, |ui| ui.image_pixel_size("p/9.fake") == Some((40, 50)));
    ui.set_time(100.0);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("p/0.fake"), Some((40, 50)));
}

/// Gap 520: a picture whose node took another `src` goes the same way.
#[test]
fn a_picture_no_node_shows_any_more_is_dropped() {
    let (mut ui, _, _) = column(3, 40, 50, 0);
    ui.set_image_time_slice(std::time::Duration::from_secs(5));
    ui.set_time(0.0);
    ui.set_image_unused_time(Some(0.0));
    until(&mut ui, |ui| ui.image_pixel_size("p/0.fake") == Some((40, 50)) && ui.image_pixel_size("p/2.fake") == Some((40, 50)));
    let first = ui.find("i0").unwrap();
    ui.set(first, "src", "p/2.fake").unwrap();
    ui.set_time(0.1);
    until(&mut ui, |ui| ui.image_pixel_size("p/0.fake") == Some((6, 8)));
    assert_eq!(ui.image_pixel_size("p/2.fake"), Some((40, 50)));
}

/// Gap 520 and 522: the calls that drop decoded pixels now. The pictures
/// stay known; one on screen is decoded again; nothing is laid out.
#[test]
fn decoded_pixels_can_be_dropped_now() {
    let (mut ui, _, list) = column(10, 40, 50, 0);
    ui.set_image_time_slice(std::time::Duration::from_secs(5));
    ui.set_image_prefetch(0.0);
    ui.set_image_unused_time(None);
    until(&mut ui, |ui| ui.image_pixel_size("p/1.fake") == Some((40, 50)));
    ui.set_scroll_offset(list, 0.0, 400.0);
    until(&mut ui, |ui| ui.image_pixel_size("p/9.fake") == Some((40, 50)) && ui.images_loading() == 0);
    let decoded = ui.image_stats().decoded;
    let freed = ui.drop_unused_images();
    assert!(freed >= 2 * 8000, "freed {freed}");
    assert_eq!(ui.image_pixel_size("p/0.fake"), Some((6, 8)));
    assert_eq!(ui.image_pixel_size("p/9.fake"), Some((40, 50)), "on screen: kept");
    assert!(ui.image_stats().decoded < decoded);
    // by name, also one on screen: it comes back by itself
    assert_eq!(ui.drop_decoded_images(&["p/9.fake", "not-a-picture"]), 8000);
    assert_eq!(ui.image_pixel_size("p/9.fake"), Some((6, 8)));
    let stats = ui.update(200.0, 100.0);
    assert_eq!(stats.laid_out, 0, "nothing is laid out for it");
    until(&mut ui, |ui| ui.image_pixel_size("p/9.fake") == Some((40, 50)));
}

/// Gap 522: taking out a picture that no node shows styles nothing and
/// lays nothing out; one that a node shows lays out that node only.
#[test]
fn removing_a_picture_touches_only_its_nodes() {
    let mut ui = Ui::with_threads(1);
    let boxes: String = (0..2000).map(|i| format!("<box style=\"height: 10\">{i}</box>")).collect();
    let root = ui.load_markup(&format!(r#"<box style="flex-direction: column">{boxes}<image id="a" src="a" style="align-self: flex-start"/><image id="b" src="b" style="width: 20; height: 20"/></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.set_image("a", 4, 4, vec![0xFF00_0000; 16]);
    ui.set_image("b", 4, 4, vec![0xFF00_0000; 16]);
    ui.set_image("c", 4, 4, vec![0xFF00_0000; 16]);
    ui.update(400.0, 300.0);
    ui.update(400.0, 300.0);
    let a = ui.find("a").unwrap();
    ui.set(a, "src", "c").unwrap();
    ui.update(400.0, 300.0);
    // "a" shows nowhere now
    ui.remove_image("a");
    let stats = ui.update(400.0, 300.0);
    assert_eq!((stats.styled, stats.laid_out), (0, 0), "{stats:?}");
    assert_eq!(ui.image_size("a"), None);
    // "b" shows in one node: that node only
    ui.remove_image("b");
    let stats = ui.update(400.0, 300.0);
    assert_eq!(stats.styled, 0, "{stats:?}");
    assert!(stats.laid_out <= 3, "{stats:?}");
    // a new size of "c": the node that shows it takes it
    ui.set_image("c", 8, 6, vec![0xFF00_0000; 48]);
    let stats = ui.update(400.0, 300.0);
    assert_eq!(stats.styled, 0, "{stats:?}");
    let r = ui.layout(a).unwrap().rect;
    assert_eq!((r.width, r.height), (8.0, 6.0));
    ui.take_warnings();
}

/// A UI with the fake pictures `w/0.fake` to `w/{count - 1}.fake` (20 x 20
/// pixels) and a page that shows `w/1.fake` once `step` is 2 (the web's
/// `new Image()` ahead of a step that shows the picture).
fn warm_page(count: u32, threads: usize) -> (Ui, Log) {
    let log: Log = Arc::default();
    let mut ui = Ui::with_threads(1);
    ui.image_codecs_mut().add_decoder_first(Arc::new(Fake(log.clone())));
    ui.set_image_threads(threads);
    ui.set_image_time_slice(std::time::Duration::from_secs(5));
    ui.set_assets(Mem((0..count).map(|n| (format!("w/{n}.fake"), fake_file(n, 20, 20))).collect()));
    let root = ui.load_markup(r#"<box style="width: 200; height: 100"><show when={step == 2}><image id="later" src="w/1.fake" style="width: 40; height: 50"/></show></box>"#).unwrap();
    ui.set_data("step", 1);
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    (ui, log)
}

/// The colour of the first picture in the display list.
fn drawn_picture(ui: &mut Ui) -> Option<u32> {
    ui.display_list().flatten().cmds.iter().find_map(|c| match c {
        renderfi::Cmd::Image { image, .. } => Some(image.pixels[0]),
        _ => None,
    })
}

#[test]
fn a_warmed_picture_shows_in_the_first_frame_of_its_node() {
    let (mut ui, log) = warm_page(2, 2);
    assert!(order(&log).is_empty(), "no node shows a picture: nothing is decoded");
    ui.warm_image("w/1.fake", Some((40.0, 50.0))).unwrap();
    until(&mut ui, |ui| ui.image_size("w/1.fake").is_some());
    assert_eq!(order(&log), [1]);
    assert_eq!(ui.assets_pending(), 0, "a warmed picture does not count as loading");
    // the step that shows it: drawn in the update that makes the node
    ui.set_data("step", 2);
    ui.update(200.0, 100.0);
    let later = ui.find("later").unwrap();
    assert!(!ui.matches(later, ":loading").unwrap());
    assert_eq!(drawn_picture(&mut ui), Some(0xFF00_0000 | 0x0010_2030), "picture 1 in the first frame");
    assert_eq!(order(&log), [1], "not decoded again");
    // warming it again, or a picture that is there, does nothing
    ui.warm_image("w/1.fake", None).unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(order(&log), [1]);
    // errors: nothing to warm
    assert!(ui.warm_image("", None).is_err());
    assert!(ui.warm_image("w/none.fake", None).unwrap_err().contains("not found"));
    assert!(ui.warm_image("icons/a.svg", None).is_err());
}

#[test]
fn a_node_that_comes_while_its_picture_warms_takes_that_decode() {
    // decodes in `update`: the warm is queued, not run, when the node comes
    let (mut ui, log) = warm_page(2, 0);
    ui.warm_image("w/1.fake", None).unwrap();
    ui.set_data("step", 2);
    until(&mut ui, |ui| ui.image_size("w/1.fake").is_some() && ui.images_loading() == 0);
    let later = ui.find("later").unwrap();
    assert!(!ui.matches(later, ":loading").unwrap());
    assert_eq!(order(&log), [1], "one decode for both");
    // the node goes before a warm is done: the warm goes on
    ui.set_data("step", 1);
    ui.warm_image("w/0.fake", None).unwrap();
    until(&mut ui, |ui| ui.image_size("w/0.fake").is_some());
    assert_eq!(order(&log), [1, 0]);
}

#[test]
fn warming_many_pictures_keeps_to_the_cache_budget() {
    // 20 x 20 pictures: 1600 bytes each; a budget of 4
    let (mut ui, log) = warm_page(30, 0);
    ui.set_image_budget(4 * 1600);
    for n in 0..30 {
        ui.warm_image(&format!("w/{n}.fake"), None).unwrap();
    }
    for _ in 0..5 {
        ui.update(200.0, 100.0);
    }
    // the lowest priority: they wait while the cache is half full
    let s = ui.image_stats();
    assert!(s.bytes <= s.budget / 2 + 1600, "{s:?}");
    assert!(order(&log).len() < 30 && s.held > 0, "{} decoded, {s:?}", order(&log).len());
    // with room, all of them decode; over the budget again, warmed
    // pictures that no node showed are dropped first
    ui.set_image_budget(64 * 1600);
    until(&mut ui, |ui| (0..30).all(|n| ui.image_size(&format!("w/{n}.fake")).is_some()));
    ui.set_data("step", 2); // `w/1.fake` shows now
    ui.update(200.0, 100.0);
    ui.set_image_budget(4 * 1600);
    ui.update(200.0, 100.0);
    let s = ui.image_stats();
    assert!(s.bytes <= s.budget && s.evictions >= 26, "{s:?}");
    assert_eq!(ui.image_pixel_size("w/1.fake"), Some((20, 20)), "the picture on screen stays");
    assert!(ui.image_pixel_size("w/0.fake").is_some_and(|(w, _)| w < 20), "a warmed one is a preview now");
    // warmed pictures of the same rank go in the order of their names
    // (not of the map): the same ones stay in every run
    let full: Vec<u32> = (0..30).filter(|n| ui.image_pixel_size(&format!("w/{n}.fake")) == Some((20, 20))).collect();
    assert_eq!(full, [1, 7, 8, 9], "{s:?}");
}

/// A warmed picture that the app keeps (`keep_image`) is not dropped by
/// the time out of use; after `release_image` it is. Over the budget a
/// kept picture goes last, after every picture that is not kept.
#[test]
fn a_kept_picture_stays_until_it_is_released() {
    let (mut ui, log) = warm_page(4, 0);
    ui.set_time(0.0);
    ui.set_image_unused_time(Some(1.0));
    ui.keep_image("w/0.fake");
    ui.keep_image("w/0.fake");
    for n in 0..2 {
        ui.warm_image(&format!("w/{n}.fake"), None).unwrap();
    }
    until(&mut ui, |ui| ui.image_size("w/0.fake").is_some() && ui.image_size("w/1.fake").is_some());
    ui.set_time(5.0);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("w/1.fake"), Some((8, 8)), "not kept: dropped after its time out of use");
    assert_eq!(ui.image_pixel_size("w/0.fake"), Some((20, 20)), "kept");
    assert_eq!(ui.drop_unused_images(), 0, "a kept picture is in use");
    // one hold of two: still kept
    assert!(ui.release_image("w/0.fake"));
    ui.set_time(10.0);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("w/0.fake"), Some((20, 20)));
    // the last hold: out of use from now, dropped after its time
    assert!(ui.release_image("w/0.fake"));
    assert!(!ui.release_image("w/0.fake"), "no hold left");
    ui.set_time(10.5);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("w/0.fake"), Some((20, 20)), "not yet");
    ui.set_time(11.5);
    ui.update(200.0, 100.0);
    assert_eq!(ui.image_pixel_size("w/0.fake"), Some((8, 8)), "dropped");
    // over the budget: the ones not kept go first, a kept one last, with a warning
    ui.set_image_unused_time(None);
    ui.keep_image("w/2.fake");
    for n in 2..4 {
        ui.warm_image(&format!("w/{n}.fake"), None).unwrap();
    }
    until(&mut ui, |ui| ui.image_pixel_size("w/2.fake") == Some((20, 20)) && ui.image_pixel_size("w/3.fake") == Some((20, 20)));
    ui.take_warnings();
    ui.set_image_budget(1600);
    assert_eq!(ui.image_pixel_size("w/3.fake"), Some((8, 8)), "not kept: first");
    assert_eq!(ui.image_pixel_size("w/2.fake"), Some((20, 20)), "kept: fits the budget");
    ui.set_image_budget(0);
    assert_eq!(ui.image_pixel_size("w/2.fake"), Some((8, 8)), "kept, but over the budget");
    assert!(ui.take_warnings().iter().any(|w| w.contains("w/2.fake") && w.contains("keep_image")));
    assert_eq!(order(&log).len(), 4, "each decoded once");
}

/// Gap 522, with a render target: a node whose picture is taken away
/// (`destroy_target` calls `remove_image`) draws nothing in the next frame,
/// also when its box keeps its size. A GPU backend made the target again
/// from the picture the node still held.
#[test]
fn a_node_whose_picture_is_taken_away_draws_none() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="padding: 10"><image id="thumb" src="copy" style="width: 120; height: 40"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.create_target("copy", 120, 40);
    let images = |ui: &mut Ui| ui.prepare_frame(200.0, 120.0).0.flatten().cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Image { .. })).count();
    assert_eq!(images(&mut ui), 1);
    ui.destroy_target("copy");
    assert_eq!(images(&mut ui), 0, "the node still draws the target");
    ui.take_warnings();
}

/// Gap 607: a picture whose box has no height (or no width) draws
/// nothing, also with `object-fit: cover`, which makes the picture larger
/// than its box. (A GPU showed such pictures in frames of a scroll.) (Its
/// insets alone do not stretch a picture: it is a replaced element.)
#[test]
fn a_picture_in_a_box_with_no_area_draws_none() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("sizes", ".flat { width: 56; height: 0; object-fit: cover } .tall { width: 56; height: 56; object-fit: cover }").unwrap();
    let root = ui
        .load_markup(
            r#"<box style="padding: 10; flex-direction: row">
                 <image id="a" src="copy" class="flat"/>
                 <image id="b" src="copy" style="width: 0; height: 56; object-fit: cover"/>
                 <box style="position: relative; width: 56; height: 0"><image src="copy" style="position: absolute; left: 0; top: 0; right: 0; bottom: 0; width: 100%; height: 100%; object-fit: cover; border-radius: 6"/></box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.create_target("copy", 120, 40);
    let images = |ui: &mut Ui| ui.prepare_frame(200.0, 120.0).0.flatten().cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Image { .. })).count();
    assert_eq!(images(&mut ui), 0);
    // (with an area it draws)
    let a = ui.find("a").unwrap();
    ui.set(a, "class", "tall").unwrap();
    ui.update(200.0, 120.0);
    assert_eq!(images(&mut ui), 1);
    ui.destroy_target("copy");
    ui.take_warnings();
}
