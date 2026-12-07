//! A box that showed a picture never shows its background between two
//! pictures. A picture that is decoded shows in the frame of its `src`.
//! Several `src` changes in one update show only the last one. Each test
//! counts the frames in which the box draws no picture: there must be none.

use super::tests::{Later, ui_with};
use crate::{NodeId, Ui};
use rf_render::Cmd;

/// A QOI picture of `w x h` pixels of gray `v`.
pub(crate) fn qoi_sized(w: u32, h: u32, v: u8) -> Vec<u8> {
    let mut f = b"qoif".to_vec();
    f.extend_from_slice(&w.to_be_bytes());
    f.extend_from_slice(&h.to_be_bytes());
    f.extend_from_slice(&[3, 0, 0xFE, v, v, v]);
    let mut left = w * h - 1;
    while left > 0 {
        let n = left.min(62);
        f.push(0xC0 | (n - 1) as u8);
        left -= n;
    }
    f.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

fn gray(v: u8) -> u32 {
    0xFF00_0000 | (v as u32) << 16 | (v as u32) << 8 | v as u32
}

/// The color of the middle pixel of each picture the display list draws.
fn shown_all(ui: &mut Ui) -> Vec<u32> {
    let list = ui.display_list().flatten();
    list.cmds.iter().filter_map(|c| if let Cmd::Image { image, .. } = c { Some(image.pixels[image.pixels.len() / 2]) } else { None }).collect()
}

/// The width of the pixels of the picture drawn (a preview is 8 wide).
fn shown_width(ui: &mut Ui) -> Option<u32> {
    let list = ui.display_list().flatten();
    list.cmds.iter().find_map(|c| if let Cmd::Image { image, .. } = c { Some(image.width) } else { None })
}

/// The picture drawn (the first one), as its gray.
fn shown(ui: &mut Ui) -> Option<u32> {
    shown_all(ui).first().copied()
}

const GRAYS: [u8; 5] = [40, 80, 120, 160, 200];

fn url(i: usize) -> String {
    format!("http://h/{i}.qoi")
}

/// Five pictures of 64 x 48 behind a network that answers when asked.
fn net() -> Later {
    let files: Vec<(String, Vec<u8>)> = GRAYS.iter().enumerate().map(|(i, &v)| (url(i), qoi_sized(64, 48, v))).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    Later::with(&refs)
}

fn page(net: &Later, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

const ONE: &str = r#"<box style="background-color: #0000ff; width: 200; height: 200"><image id="p" src="http://h/0.qoi" style="width: 64; height: 48"/></box>"#;

/// Update until `done` (at most 5 s); the network answers in between.
fn settle(ui: &mut Ui, net: &Later, mut done: impl FnMut(&mut Ui) -> bool) {
    let t = rf_util::time::Instant::now();
    loop {
        net.answer();
        ui.update(200.0, 200.0);
        if done(ui) {
            return;
        }
        assert!(t.elapsed().as_secs() < 5, "timed out");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// All five pictures decoded (warmed) and the box showing picture 0.
fn all_decoded(markup: &str) -> (Ui, Later, NodeId) {
    let net = net();
    let mut ui = page(&net, markup);
    for i in 0..5 {
        ui.warm_image(&url(i), Some((64.0, 48.0))).unwrap();
    }
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])) && (0..5).all(|i| ui.image_pixel_size(&url(i)) == Some((64, 48))));
    let p = ui.find("p").unwrap();
    (ui, net, p)
}

/// Frames in which the box drew no picture, over `frames` updates.
fn blanks(ui: &mut Ui, net: &Later, frames: usize, mut each: impl FnMut(&mut Ui, usize)) -> usize {
    let mut blank = 0;
    for n in 0..frames {
        each(ui, n);
        net.answer();
        ui.update(200.0, 200.0);
        if shown(ui).is_none_or(|c| c >> 24 == 0) {
            blank += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    blank
}

/// (1) Five decoded pictures, one new `src` per frame: each shows in the
/// frame of its `src`.
#[test]
fn decoded_pictures_swap_in_the_frame_of_their_src() {
    let (mut ui, net, p) = all_decoded(ONE);
    for round in 0..3 {
        for i in [1, 2, 3, 4, 0] {
            ui.set(p, "src", &*url(i)).unwrap();
            ui.update(200.0, 200.0);
            assert_eq!(shown(&mut ui), Some(gray(GRAYS[i])), "round {round}: picture {i} in the frame of its src");
        }
    }
    let _ = net;
}

/// (2) The decoded pixels were dropped (the cache keeps a tiny preview):
/// the box keeps the picture it shows until the new one is decoded again.
#[test]
fn dropped_pictures_swap_without_a_blank_frame() {
    // (with no preview, a dropped picture leaves a clear pixel)
    for preview in [8, 0] {
        let (mut ui, net, p) = all_decoded(ONE);
        ui.set_image_preview_size(preview);
        let names: Vec<String> = (1..5).map(url).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        ui.drop_decoded_images(&refs);
        let order = [1, 2, 3, 4];
        let blank = blanks(&mut ui, &net, 5, |ui, n| {
            if let Some(&i) = order.get(n) {
                ui.set(p, "src", &*url(i)).unwrap();
            }
            // the box keeps the picture it shows, never the preview of the new one
            if n > 0 {
                assert_eq!(shown_width(ui), Some(64), "preview {preview}, frame {n}");
            }
        });
        assert_eq!(blank, 0, "preview {preview}");
        settle(&mut ui, &net, |ui| {
            let s = shown(ui);
            assert!(s.is_some_and(|c| c >> 24 != 0), "a blank frame while the last picture decodes");
            assert_eq!(shown_width(ui), Some(64), "the old picture or the new one, decoded");
            s == Some(gray(GRAYS[4]))
        });
    }
    let (mut ui, net, p) = all_decoded(ONE);
    // dropped while unused (the time out of use), and swapped every frame
    ui.set_image_unused_time(Some(0.0));
    for round in 0..3 {
        let blank = blanks(&mut ui, &net, 10, |ui, n| {
            ui.drop_unused_images();
            ui.set(p, "src", &*url(n % 5)).unwrap();
        });
        assert_eq!(blank, 0, "round {round}");
    }
}

/// (3) Pictures still on their way, one new `src` per frame: the box keeps
/// the last picture it showed until the last `src` comes.
#[test]
fn loading_pictures_swap_without_a_blank_frame() {
    let net = net();
    let mut ui = page(&net, ONE);
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])));
    let p = ui.find("p").unwrap();
    let mut blank = 0;
    for i in 1..5 {
        ui.set(p, "src", &*url(i)).unwrap();
        ui.update(200.0, 200.0);
        blank += shown(&mut ui).is_none() as usize;
    }
    assert_eq!(blank, 0, "while the files are on their way");
    settle(&mut ui, &net, |ui| {
        assert!(shown(ui).is_some(), "a blank frame while the last picture loads");
        shown(ui) == Some(gray(GRAYS[4]))
    });
}

/// (4) Five changes in one update: only the last picture shows.
#[test]
fn five_changes_in_one_update_show_the_last() {
    let (mut ui, net, p) = all_decoded(ONE);
    for i in [1, 2, 3, 4] {
        ui.set(p, "src", &*url(i)).unwrap();
    }
    ui.update(200.0, 200.0);
    assert_eq!(shown(&mut ui), Some(gray(GRAYS[4])));
    // the same with pictures that are not decoded: the old one, then the last
    let net2 = super::blank_tests::net();
    let mut ui2 = page(&net2, ONE);
    settle(&mut ui2, &net2, |ui| shown(ui) == Some(gray(GRAYS[0])));
    let p2 = ui2.find("p").unwrap();
    for i in [1, 2, 3, 4] {
        ui2.set(p2, "src", &*url(i)).unwrap();
    }
    ui2.update(200.0, 200.0);
    assert_eq!(shown(&mut ui2), Some(gray(GRAYS[0])));
    settle(&mut ui2, &net2, |ui| {
        let s = shown(ui);
        assert!(s == Some(gray(GRAYS[0])) || s == Some(gray(GRAYS[4])), "only the old or the last picture: {s:?}");
        s == Some(gray(GRAYS[4]))
    });
    let _ = net;
}

/// (10) A lower rung, then back to the higher one, both decoded: no blank.
#[test]
fn a_lower_rung_and_back_shows_no_blank() {
    let (mut ui, net, p) = all_decoded(ONE);
    let blank = blanks(&mut ui, &net, 12, |ui, n| {
        ui.set(p, "src", &*url([0, 1][n % 2])).unwrap();
    });
    assert_eq!(blank, 0);
}

/// (5) CSS `background-image: url()` that changes: the box keeps the old
/// picture until the new one is there.
#[test]
fn a_background_image_swap_keeps_the_old_picture() {
    let net = net();
    let markup = r#"<box style="background-color: #0000ff; width: 200; height: 200"><box id="p" style="width: 64; height: 48; background-image: url(http://h/0.qoi)"/></box>"#;
    let mut ui = page(&net, markup);
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])));
    let p = ui.find("p").unwrap();
    let mut blank = 0;
    for i in 1..5 {
        ui.set_style(p, &format!("width: 64; height: 48; background-image: url({})", url(i))).unwrap();
        ui.update(200.0, 200.0);
        blank += shown(&mut ui).is_none() as usize;
    }
    assert_eq!(blank, 0, "while the files are on their way");
    settle(&mut ui, &net, |ui| {
        assert!(shown(ui).is_some(), "a blank frame while the last picture loads");
        shown(ui) == Some(gray(GRAYS[4]))
    });
    // (the pictures decode on worker threads, not in the order they were
    // asked for: picture 4 can show before picture 1 is decoded. Wait for
    // all of them; what is checked here is the frame of the change.)
    settle(&mut ui, &net, |ui| (0..5).all(|i| ui.image_pixel_size(&url(i)) == Some((64, 48))));
    // decoded ones: in the frame of the change
    for i in [0, 1, 2, 3] {
        ui.set_style(p, &format!("width: 64; height: 48; background-image: url({})", url(i))).unwrap();
        ui.update(200.0, 200.0);
        assert_eq!(shown(&mut ui), Some(gray(GRAYS[i])), "decoded picture {i}");
    }
}

/// (6) The element is made again by markup on each change (a `<show>`, a
/// keyed row with a new key). A new element has no picture before; one
/// whose picture is decoded shows it in its first frame.
#[test]
fn a_new_element_with_a_decoded_picture_shows_it_at_once() {
    let net = net();
    let markup = r#"<box style="background-color: #0000ff; width: 200; height: 200"><repeat each={rows}><image src={item.src} style="width: 64; height: 48"/></repeat></box>"#;
    let mut ui = page(&net, markup);
    for i in 0..5 {
        ui.warm_image(&url(i), Some((64.0, 48.0))).unwrap();
    }
    let rows = |ui: &mut Ui, key: usize, i: usize| ui.set_list("rows", vec![crate::Row::new(key.to_string()).with("src", url(i))]);
    rows(&mut ui, 0, 0);
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])) && (0..5).all(|i| ui.image_pixel_size(&url(i)) == Some((64, 48))));
    for (key, i) in [1, 2, 3, 4, 0].into_iter().enumerate() {
        rows(&mut ui, key + 10, i);
        ui.update(200.0, 200.0);
        assert_eq!(shown(&mut ui), Some(gray(GRAYS[i])), "a new row of picture {i}");
    }
    // a <show> that toggles between two elements
    let markup = r#"<box style="background-color: #0000ff; width: 200; height: 200"><show when={a}><image src="http://h/1.qoi" style="width: 64; height: 48"/></show><show when={!a}><image src="http://h/2.qoi" style="width: 64; height: 48"/></show></box>"#;
    let mut ui = page(&net, markup);
    for i in 0..5 {
        ui.warm_image(&url(i), Some((64.0, 48.0))).unwrap();
    }
    ui.set_data("a", true);
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[1])) && (0..5).all(|i| ui.image_pixel_size(&url(i)) == Some((64, 48))));
    for n in 0..6 {
        let a = n % 2 == 1;
        ui.set_data("a", a);
        ui.update(200.0, 200.0);
        assert_eq!(shown(&mut ui), Some(gray(GRAYS[if a { 1 } else { 2 }])), "toggle {n}");
    }
}

/// (8) The cache is over its budget while the box swaps: the picture the
/// box shows is never dropped, so the box never shows nothing.
#[test]
fn a_full_cache_never_takes_the_shown_picture() {
    let (mut ui, net, p) = all_decoded(ONE);
    // room for about one picture
    ui.set_image_budget(64 * 48 * 4 + 100);
    for round in 0..3 {
        let blank = blanks(&mut ui, &net, 10, |ui, n| {
            ui.set(p, "src", &*url((n + round) % 5)).unwrap();
        });
        assert_eq!(blank, 0, "round {round}");
    }
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[(9 + 2) % 5])));
}

/// The pictures of the app's own assets (decoded on the worker too).
#[test]
fn local_files_swap_without_a_blank_frame() {
    let files: Vec<(String, Vec<u8>)> = GRAYS.iter().enumerate().map(|(i, &v)| (format!("{i}.qoi"), qoi_sized(64, 48, v))).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let mut ui = ui_with(&refs);
    let root = ui.load_markup(r#"<box style="background-color: #0000ff; width: 200; height: 200"><image id="p" src="0.qoi" style="width: 64; height: 48"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let net = Later::default();
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])));
    let p = ui.find("p").unwrap();
    let blank = blanks(&mut ui, &net, 20, |ui, n| {
        ui.set(p, "src", &*format!("{}.qoi", n % 5)).unwrap();
    });
    assert_eq!(blank, 0);
}

// ---- the frames a GPU draws --------------------------------------------------

/// Builds each frame as a GPU renderer does (`rf_render::gpu::Builder`) and
/// counts the pictures the frame draws (color instances: tiles of pictures
/// from the atlas, or a stand-in in their place).
struct Gpu {
    b: rf_render::gpu::Builder,
    scale: f32,
    size: (f32, f32),
}

impl Gpu {
    /// `budget`: the upload time per frame of a window host (`Some(ZERO)`:
    /// every new picture past the first waits, the worst case).
    fn new(budget: Option<std::time::Duration>, scale: f32) -> Gpu {
        let mut b = rf_render::gpu::Builder::new(rf_render::gpu::BuilderOptions { upload_budget: budget, ..Default::default() });
        b.set_keep(true);
        Gpu { b, scale, size: (200.0, 200.0) }
    }

    /// Draw the frame of `ui`: the pictures it shows (the color instances).
    fn frame(&mut self, ui: &mut Ui) -> usize {
        let (w, h) = self.size;
        let (list, fonts) = ui.prepare_frame(w, h);
        let s = self.scale;
        self.b.build(list, fonts, (w * s) as u32, (h * s) as u32, s);
        let f = self.b.frame();
        // (a tile counts when its texel in the atlas has a color: a tile on
        // a page that was cleared would draw nothing)
        let mut n = 0;
        for batch in f.batches {
            for i in &f.instances[batch.first as usize..(batch.first + batch.count) as usize] {
                if i.kind & 0xFF != rf_render::gpu::KIND_COLOR {
                    continue;
                }
                let page = &self.b.atlas().pages()[batch.color_page as usize];
                let px = page.row(i.uv[1] as u32, i.uv[0] as u32, i.uv[0] as u32 + 1);
                n += (px[3] != 0) as usize;
            }
        }
        self.b.uploads_done();
        n
    }
}

/// As [`blanks`], with each frame drawn by `gpu` as well: a frame counts as
/// blank when the display list or the GPU frame has no picture.
fn gpu_blanks(ui: &mut Ui, net: &Later, gpu: &mut Gpu, frames: usize, mut each: impl FnMut(&mut Ui, usize)) -> usize {
    let mut blank = 0;
    for n in 0..frames {
        each(ui, n);
        net.answer();
        ui.update(200.0, 200.0);
        let drawn = gpu.frame(ui);
        if shown(ui).is_none_or(|c| c >> 24 == 0) || drawn == 0 {
            blank += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    blank
}

/// (1), (2), (3) and (10) as a GPU draws them, with and without an upload
/// budget.
#[test]
fn the_gpu_frames_have_no_blank_either() {
    for budget in [None, Some(std::time::Duration::ZERO)] {
        // decoded
        let (mut ui, net, p) = all_decoded(ONE);
        let mut gpu = Gpu::new(budget, 1.0);
        assert_eq!(gpu_blanks(&mut ui, &net, &mut gpu, 3, |_, _| {}), 0);
        let blank = gpu_blanks(&mut ui, &net, &mut gpu, 20, |ui, n| {
            ui.set(p, "src", &*url([1, 2, 3, 4, 0, 1, 0, 1, 0][n % 9])).unwrap();
        });
        assert_eq!(blank, 0, "decoded, budget {budget:?}");
        // dropped
        ui.set_image_unused_time(Some(0.0));
        let blank = gpu_blanks(&mut ui, &net, &mut gpu, 20, |ui, n| {
            ui.drop_unused_images();
            ui.set(p, "src", &*url(n % 5)).unwrap();
        });
        assert_eq!(blank, 0, "dropped, budget {budget:?}");
        // loading
        let net = super::blank_tests::net();
        let mut ui = page(&net, ONE);
        let mut gpu = Gpu::new(budget, 1.0);
        settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])));
        assert_eq!(gpu_blanks(&mut ui, &net, &mut gpu, 3, |_, _| {}), 0);
        let p = ui.find("p").unwrap();
        let blank = gpu_blanks(&mut ui, &net, &mut gpu, 20, |ui, n| {
            if n < 5 {
                ui.set(p, "src", &*url(n)).unwrap();
            }
        });
        assert_eq!(blank, 0, "loading, budget {budget:?}");
    }
}

/// (7) Large pictures on a window host: they are made in parts over some
/// frames, and the place shows its last picture (or a small copy) in the
/// meantime, never nothing.
#[test]
fn large_pictures_in_parts_have_no_blank_frame() {
    let files: Vec<(String, Vec<u8>)> = GRAYS.iter().enumerate().map(|(i, &v)| (url(i), qoi_sized(640, 480 + 40 * i as u32, v))).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let net = Later::with(&refs);
    let mut ui = page(&net, r#"<box style="background-color: #0000ff; width: 200; height: 200"><image id="p" src="http://h/0.qoi" style="width: 160; height: 120; object-fit: cover"/></box>"#);
    ui.set_pixel_scale(3.0);
    for i in 0..5 {
        ui.warm_image(&url(i), Some((160.0, 120.0))).unwrap();
    }
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(GRAYS[0])) && (0..5).all(|i| ui.image_size(&url(i)).is_some()));
    let p = ui.find("p").unwrap();
    let mut gpu = Gpu::new(Some(std::time::Duration::ZERO), 3.0);
    assert_eq!(gpu_blanks(&mut ui, &net, &mut gpu, 3, |_, _| {}), 0);
    let blank = gpu_blanks(&mut ui, &net, &mut gpu, 30, |ui, n| {
        if n < 10 {
            ui.set(p, "src", &*url((n + 1) % 5)).unwrap();
        }
    });
    assert_eq!(blank, 0);
}

// ---- gap 534: a switch of tabs in the Litty port --------------------------------

/// The markup of the port's probe 534: a News card made again by a keyed
/// row on each switch of tabs, its `<img>` over the card's red.
const PROBE_534: &str = r#"<link rel="preset" href="html">
<div style="display: flex; flex-direction: column; width: 412px">
  <repeat each={route}>
    <div class="route-anim" style="display: flex; flex-direction: column">
      <show when={tab == "news"}>
        <div style="position: relative; width: 380px; height: 214px; margin: 88px 16px 0; background: #ff0000">
          <img id="a" alt="" data-pic="" style="position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover">
        </div>
      </show>
      <show when={tab == "shows"}><div style="height: 600px; background: #202020"></div></show>
    </div>
  </repeat>
</div>"#;

fn lod(n: usize) -> String {
    format!("https://cdn.test/probe/lod-{n}.qoi")
}

/// The probe's writes of `src`, frame by frame, with each frame drawn by a
/// GPU builder of a phone (3 device pixels a CSS pixel) with an upload
/// budget. Returns the frames that showed the card's color where the
/// picture was (the display list or the GPU frame drew no picture).
fn probe_534(budget: Option<std::time::Duration>) -> Vec<String> {
    let sizes = [(64, 36), (200, 113), (480, 270), (1140, 642)];
    let files: Vec<(String, Vec<u8>)> = sizes.iter().enumerate().map(|(i, &(w, h))| (lod(i + 1), qoi_sized(w, h, 60 + 40 * i as u8))).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let net = Later::with(&refs);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    ui.set_pixel_scale(3.0);
    let root = ui.load_markup(PROBE_534).unwrap();
    ui.set_root(root).unwrap();
    let mut gpu = Gpu::new(budget, 3.0);
    gpu.size = (412.0, 839.0);
    let mut blank = Vec::new();
    let mut step = |ui: &mut Ui, what: &str, picture: bool| {
        ui.set_time(ui.now() + 1.0 / 60.0);
        net.answer();
        ui.update(412.0, 839.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
        let drawn = gpu.frame(ui);
        let listed = shown_all(ui).iter().filter(|c| **c >> 24 != 0).count();
        if picture && (drawn == 0 || listed == 0) {
            blank.push(format!("{what}: display list {listed}, gpu {drawn}"));
        }
    };
    let route = |ui: &mut Ui, n: u32| ui.set_list("route", vec![crate::Row::new(format!("m{n}"))]);
    ui.set_data("tab", "news");
    route(&mut ui, 1);
    step(&mut ui, "first", false);
    ui.set_image("thumbhash:probe", 32, 21, vec![0xff80_8080; 32 * 21]);
    let a = ui.find("a").unwrap();
    ui.set(a, "src", "thumbhash:probe").unwrap();
    step(&mut ui, "climb 0", true);
    let writes = [(1, 1), (2, 2), (4, 3), (6, 4)];
    for f in 1..=12 {
        if let Some(&(_, n)) = writes.iter().find(|(at, _)| *at == f) {
            ui.set(a, "src", &*lod(n)).unwrap();
        }
        step(&mut ui, &format!("climb {f}"), true);
    }
    for f in 0..30 {
        step(&mut ui, &format!("climb {}", f + 13), true);
    }
    ui.set_data("tab", "shows");
    route(&mut ui, 2);
    step(&mut ui, "shows", false);
    ui.drop_decoded_images(&[&lod(4)]);
    for _ in 0..180 {
        step(&mut ui, "shows", false);
    }
    // back: a new node, its first `src` the rung it had (only its preview is decoded)
    ui.set_data("tab", "news");
    route(&mut ui, 3);
    ui.update(412.0, 839.0);
    let a = ui.find("a").unwrap();
    ui.set(a, "src", &*lod(4)).unwrap();
    for f in 0..30 {
        step(&mut ui, &format!("back {f}"), true);
    }
    // the box shows the picture decoded again, not its preview
    let list = ui.display_list().flatten();
    let sizes: Vec<(u32, u32)> = list.cmds.iter().filter_map(|c| if let Cmd::Image { image, .. } = c { Some((image.width, image.height)) } else { None }).collect();
    if !sizes.iter().all(|&(w, _)| w > 64) {
        blank.push(format!("at the end the box shows pictures of {sizes:?}, not the picture decoded again"));
    }
    blank
}

/// Gap 534: no frame of the probe shows the card's color where the
/// picture was, on a GPU without and with an upload budget.
#[test]
fn a_tab_switch_draws_no_empty_frame() {
    for budget in [None, Some(std::time::Duration::from_millis(2)), Some(std::time::Duration::ZERO)] {
        let blank = probe_534(budget);
        assert!(blank.is_empty(), "budget {budget:?}: {blank:#?}");
    }
}

// ---- a ladder of ten rungs ----------------------------------------------------

/// Ten rungs of one picture, from small to large, behind a network that
/// answers when asked.
fn rungs() -> (Later, Vec<String>) {
    let names: Vec<String> = (1..=10).map(|i| format!("http://h/rung-{i}.qoi")).collect();
    let files: Vec<(String, Vec<u8>)> = names.iter().enumerate().map(|(i, n)| (n.clone(), qoi_sized(8 * (i as u32 + 1), 6 * (i as u32 + 1), 20 + 20 * i as u8))).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    (Later::with(&refs), names)
}

const RUNG: &str = r#"<box style="background-color: #0000ff; width: 200; height: 200"><image id="p" src="http://h/rung-1.qoi" style="width: 80; height: 60"/></box>"#;

/// The rungs set one a frame, all decoded: each shows in its frame.
#[test]
fn ten_decoded_rungs_one_a_frame_show_no_blank() {
    let (net, names) = rungs();
    let mut ui = page(&net, RUNG);
    for n in &names {
        ui.warm_image(n, Some((80.0, 60.0))).unwrap();
    }
    settle(&mut ui, &net, |ui| names.iter().all(|n| ui.image_state(n) == crate::ImageState::Decoded) && shown(ui).is_some());
    let p = ui.find("p").unwrap();
    let mut gpu = Gpu::new(Some(std::time::Duration::ZERO), 1.0);
    gpu.frame(&mut ui);
    for (i, n) in names.iter().enumerate() {
        ui.set(p, "src", n.as_str()).unwrap();
        ui.update(200.0, 200.0);
        assert_eq!(shown(&mut ui), Some(gray(20 + 20 * i as u8)), "rung {} in its frame", i + 1);
        assert!(gpu.frame(&mut ui) > 0, "rung {}: the GPU frame draws it", i + 1);
    }
}

/// The rungs set in one update: only the last one is fetched, decoded and
/// drawn. The rungs set one a frame while they load: the ones a later
/// `src` replaced before they came are not decoded, and never show.
#[test]
fn superseded_rungs_are_not_decoded_and_never_show() {
    let (net, names) = rungs();
    let mut ui = page(&net, RUNG);
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(20)));
    let p = ui.find("p").unwrap();
    let (requests, decodes) = (net.requests.load(std::sync::atomic::Ordering::Relaxed), ui.image_stats().decodes);
    for n in &names[1..] {
        ui.set(p, "src", n.as_str()).unwrap();
    }
    settle(&mut ui, &net, |ui| {
        let s = shown(ui);
        assert!(s == Some(gray(20)) || s == Some(gray(200)), "the first or the last rung: {s:?}");
        s == Some(gray(200))
    });
    assert_eq!(net.requests.load(std::sync::atomic::Ordering::Relaxed) - requests, 1, "one file asked for");
    assert_eq!(ui.image_stats().decodes - decodes, 1, "one decode");

    // one a frame, each before the last one came: the files come late
    let (net, names) = rungs();
    let mut ui = page(&net, RUNG);
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(20)));
    let p = ui.find("p").unwrap();
    let (decodes, cancelled) = (ui.image_stats().decodes, ui.image_stats().cancelled);
    for n in &names[1..] {
        ui.set(p, "src", n.as_str()).unwrap();
        ui.update(200.0, 200.0);
        assert_eq!(shown(&mut ui), Some(gray(20)), "the first rung stays while {n} loads");
    }
    // every file comes now, the last one too
    settle(&mut ui, &net, |ui| {
        let s = shown(ui);
        assert!(s == Some(gray(20)) || s == Some(gray(200)), "never a rung that was replaced: {s:?}");
        s == Some(gray(200))
    });
    for _ in 0..5 {
        net.answer();
        ui.update(200.0, 200.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_eq!(shown(&mut ui), Some(gray(200)), "a late rung does not show");
    }
    let s = ui.image_stats();
    assert_eq!(s.decodes - decodes, 1, "only the last rung is decoded");
    assert_eq!(s.cancelled - cancelled, 8, "the loads of the eight rungs between are stopped");
    assert_eq!(ui.image_state(&names[4]), crate::ImageState::Missing, "a rung replaced while it loaded is not decoded");
    assert_eq!(ui.image_state(&names[9]), crate::ImageState::Decoded);
    // a node that shows one of them later decodes it from its file
    ui.set(p, "src", names[4].as_str()).unwrap();
    settle(&mut ui, &net, |ui| shown(ui) == Some(gray(100)));
}

/// Gap 535: a fixed box with a picture inside a scroll box that scrolled
/// far: the picture is on screen, so the image cache never drops it (it
/// was placed as if it scrolled with the box, counted far, and dropped
/// after its time out of use: the story reader went blurry).
#[test]
fn a_fixed_picture_in_a_scrolled_box_stays_decoded() {
    let picture = r#"<image id="p" src="http://h/0.qoi" style="width: 412; height: 300"/>"#;
    let spacer = r#"<box style="height: 10000; flex-shrink: 0"/>"#;
    let fixed = format!(r#"{spacer}<box style="position: fixed; left: 0; top: 0; width: 412; height: 300">{picture}</box>"#);
    let sticky = format!(r#"<box style="position: sticky; top: 0; width: 412; height: 300; flex-shrink: 0">{picture}</box>{spacer}"#);
    for (wrap, inner) in [("fixed", fixed), ("sticky", sticky)] {
        let net = net();
        let markup = format!(r#"<box style="width: 412; height: 839"><box id="list" style="width: 412; height: 839; overflow: scroll; flex-direction: column">{inner}</box></box>"#);
        let mut ui = page(&net, &markup);
        ui.set_time(0.0);
        ui.set_image_unused_time(Some(2.0));
        let p = ui.find("p").unwrap();
        let list = ui.find("list").unwrap();
        let full = |ui: &Ui| ui.image_pixel_size("http://h/0.qoi").is_some_and(|(w, _)| w > 8);
        settle(&mut ui, &net, |ui| full(ui));
        assert!(ui.scroll_to(list, crate::ScrollOptions { y: Some(4000.0), behavior: crate::ScrollBehavior::Instant, ..Default::default() }));
        for f in 1..=300 {
            ui.set_time(f as f64 / 60.0);
            ui.update(412.0, 839.0);
            assert!(full(&ui), "{wrap:?} frame {f}: the picture on screen was dropped: {:?}", ui.image_pixel_size("http://h/0.qoi"));
        }
        assert!(ui.layout(p).is_some());
    }
}

/// Gap 560: a picture in an absolute box inside a scroll box, whose
/// containing block is outside the scroll box, does not scroll with it
/// (CSS: the scroll box is not on its containing block chain). The image
/// cache places it where it is drawn: it stays decoded while the scroll
/// box scrolls far.
#[test]
fn an_escaped_picture_in_a_scrolled_box_stays_decoded() {
    let net = net();
    let markup = r#"<link rel="preset" href="html"><body style="margin: 0"><div style="position: relative; width: 412px; height: 839px">
        <div id="list" style="width: 412px; height: 839px; overflow: scroll">
            <div style="height: 10000px"></div>
            <img id="p" src="http://h/0.qoi" style="position: absolute; left: 0; top: 0; width: 412px; height: 300px">
        </div></div></body>"#;
    let mut ui = page(&net, markup);
    ui.set_time(0.0);
    ui.set_image_unused_time(Some(2.0));
    let list = ui.find("list").unwrap();
    let full = |ui: &Ui| ui.image_pixel_size("http://h/0.qoi").is_some_and(|(w, _)| w > 8);
    settle(&mut ui, &net, |ui| full(ui));
    assert!(ui.scroll_to(list, crate::ScrollOptions { y: Some(4000.0), behavior: crate::ScrollBehavior::Instant, ..Default::default() }));
    for f in 1..=300 {
        ui.set_time(f as f64 / 60.0);
        ui.update(412.0, 839.0);
        assert!(full(&ui), "frame {f}: the picture on screen was dropped: {:?}", ui.image_pixel_size("http://h/0.qoi"));
    }
    let p = ui.find("p").unwrap();
    assert_eq!(ui.screen_rect(p).map(|r| r.y), Some(0.0));
}

/// `Ui::image_state` follows a picture from not known to decoded, dropped
/// and decoded again.
#[test]
fn image_state_says_how_far_a_picture_is() {
    use crate::ImageState as S;
    let net = net();
    let mut ui = page(&net, ONE);
    assert_eq!(ui.image_state(&url(1)), S::Missing);
    ui.warm_image(&url(1), None).unwrap();
    assert_eq!(ui.image_state(&url(1)), S::Loading);
    settle(&mut ui, &net, |ui| ui.image_state(&url(1)) == S::Decoded);
    ui.drop_decoded_images(&[&url(1)]);
    assert_eq!(ui.image_state(&url(1)), S::Dropped);
    ui.warm_image(&url(1), None).unwrap();
    settle(&mut ui, &net, |ui| ui.image_state(&url(1)) == S::Decoded);
    ui.set_image("mine", 2, 2, vec![0xFF00_0000; 4]);
    assert_eq!(ui.image_state("mine"), S::Decoded);
    let p = ui.find("p").unwrap();
    ui.set(p, "src", "http://h/none.qoi").unwrap();
    settle(&mut ui, &net, |ui| ui.image_state("http://h/none.qoi") == S::Failed);
}
