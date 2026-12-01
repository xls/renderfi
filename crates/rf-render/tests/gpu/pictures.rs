//! Pictures that change, drawn on the GPU frame by frame: a new `src` on
//! an `<img>`, many pictures that arrive at once, a box that grows. Every
//! frame shows the old picture or the new one (or, before a picture's
//! first load, the box's background), never an empty or black place.
//!
//! The renderer runs with an upload budget of zero (a window has 2 ms,
//! `rf_app::IMAGE_UPLOAD_BUDGET`): only one new picture per frame may be
//! made, so the frames between are many.
//!
//! Shared by the GPU backends: each backend's `tests/pictures.rs` includes
//! this file. `crate::backend` names the renderer under test.

use crate::backend::{Gpu, Options};
use renderfi::{AssetSink, AssetSource, Ui};
use rf_render::gpu::BuilderOptions;
use rf_render::{DisplayList, Rect};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const CLEAR: u32 = 0xFF00_0000;
/// The background of a card (`#334455`).
const CARD: u32 = 0xFF33_4455;

fn renderer() -> Option<Gpu> {
    let options = Options { builder: BuilderOptions { upload_budget: Some(std::time::Duration::ZERO), ..Default::default() }, ..Default::default() };
    match Gpu::new(&options) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED: no {} device ({e})", crate::backend::NAME);
            None
        }
    }
}

/// A 3 x 2 QOI picture of one color (0xRRGGBB).
fn qoi(rgb: u32) -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    f.extend_from_slice(&[0xFE, (rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

/// A network: requests wait until the test answers them.
#[derive(Clone, Default)]
struct Net {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    sinks: Arc<Mutex<Vec<(String, AssetSink)>>>,
}

impl Net {
    fn answer(&self) {
        let sinks = std::mem::take(&mut *self.sinks.lock().unwrap());
        for (p, s) in sinks {
            let r = self.files.lock().unwrap().get(&p).cloned().ok_or_else(|| "404".to_string());
            s.finish(r);
        }
    }
}

impl AssetSource for Net {
    fn read(&self, _: &str) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn is_async(&self) -> bool {
        true
    }
    fn request(&self, path: &str, sink: AssetSink) {
        self.sinks.lock().unwrap().push((path.to_string(), sink));
    }
}

const W: u32 = 200;
const H: u32 = 60;

/// Cards as the News screens of a port have them: a picture that covers
/// the card (absolute, `object-fit: cover`, rounded) over its background.
fn cards(net: &Net, n: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    ui.set_stylesheet(
        "cards",
        ".page { width: 200; height: 60; flex-direction: row; gap: 10; padding: 5; background-color: #000000 }
         .card { position: relative; width: 50; height: 50; border-radius: 8; overflow: hidden; background-color: #334455; isolation: isolate }
         .card image { position: absolute; left: 0; top: 0; width: 100%; height: 100%; object-fit: cover; z-index: -1; border-radius: inherit }",
    )
    .unwrap();
    let mut markup = String::from(r#"<box class="page">"#);
    for i in 0..n {
        markup += &format!(r#"<box class="card"><image src={{pic{i}}}/></box>"#);
    }
    markup += "</box>";
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// The middle pixel of card `i`.
fn card_pixel(s: &rf_render::Surface, i: usize) -> u32 {
    s.pixel(5 + i as u32 * 60 + 25, 30)
}

/// One frame of the UI on the GPU.
fn frame(ui: &mut Ui, gpu: &mut Gpu) -> rf_render::Surface {
    ui.update(W as f32, H as f32);
    let (list, fonts) = ui.prepare_frame(W as f32, H as f32);
    gpu.render_to_surface(list, fonts, W, H, 1.0, CLEAR).unwrap()
}

/// Frames until every card shows `want`; each frame every card shows
/// one of `may` (its colors, by card).
fn frames_until(ui: &mut Ui, gpu: &mut Gpu, want: &[u32], may: &[&[u32]]) -> usize {
    let t = rf_util::time::Instant::now();
    for n in 0.. {
        let s = frame(ui, gpu);
        let shown: Vec<u32> = (0..want.len()).map(|i| card_pixel(&s, i)).collect();
        for (i, c) in shown.iter().enumerate() {
            assert!(may[i].contains(c), "frame {n}, card {i}: {c:#x} is none of {:x?}", may[i]);
        }
        if shown == want {
            return n;
        }
        assert!(t.elapsed().as_secs() < 5, "timed out: {shown:x?}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    unreachable!()
}

fn color(rgb: u32) -> u32 {
    0xFF00_0000 | rgb
}

#[test]
fn pictures_of_cards_come_in_and_change_without_an_empty_frame() {
    let Some(mut gpu) = renderer() else { return };
    let net = Net::default();
    let rgb = [[0xAA0000, 0x00AA00, 0x0000AA, 0xAAAA00], [0xFF4040, 0x40FF40, 0x4040FF, 0xFFFF40]];
    for (i, c) in rgb[0].iter().enumerate() {
        net.files.lock().unwrap().insert(format!("http://h/a{i}.qoi"), qoi(*c));
        net.files.lock().unwrap().insert(format!("http://h/b{i}.qoi"), qoi(rgb[1][i]));
    }
    let mut ui = cards(&net, 3);
    for i in 0..3 {
        ui.set_data(&format!("pic{i}"), format!("http://h/a{i}.qoi"));
    }
    // the page opens: the cards show their background while the files load
    for _ in 0..3 {
        let s = frame(&mut ui, &mut gpu);
        assert_eq!((0..3).map(|i| card_pixel(&s, i)).collect::<Vec<_>>(), [CARD; 3]);
    }
    // all files come at once: each card goes from its background to its
    // picture (one per frame, the budget), never black
    net.answer();
    let a: Vec<u32> = rgb[0][..3].iter().map(|&c| color(c)).collect();
    let b: Vec<u32> = rgb[1][..3].iter().map(|&c| color(c)).collect();
    let may: Vec<Vec<u32>> = (0..3).map(|i| vec![CARD, a[i]]).collect();
    frames_until(&mut ui, &mut gpu, &a, &may.iter().map(Vec::as_slice).collect::<Vec<_>>());
    // a background refresh gives every card a new `src` (another level of
    // detail): each card shows its old picture until its new one is
    // decoded and on the GPU, then the new one
    for i in 0..3 {
        ui.set_data(&format!("pic{i}"), format!("http://h/b{i}.qoi"));
    }
    for _ in 0..3 {
        let s = frame(&mut ui, &mut gpu);
        assert_eq!((0..3).map(|i| card_pixel(&s, i)).collect::<Vec<_>>(), a, "the old pictures while the new ones load");
    }
    net.answer();
    let may: Vec<Vec<u32>> = (0..3).map(|i| vec![a[i], b[i]]).collect();
    frames_until(&mut ui, &mut gpu, &b, &may.iter().map(Vec::as_slice).collect::<Vec<_>>());
}

/// The same picture that a new node starts to show (the card's picture
/// in an article that opens): it is on the GPU already, so it shows in the
/// node's first frame.
#[test]
fn a_picture_on_the_gpu_shows_at_once_in_a_new_node() {
    let Some(mut gpu) = renderer() else { return };
    let net = Net::default();
    net.files.lock().unwrap().insert("http://h/a0.qoi".into(), qoi(0xAA0000));
    net.files.lock().unwrap().insert("http://h/a1.qoi".into(), qoi(0x00AA00));
    let mut ui = cards(&net, 2);
    ui.set_data("pic0", "http://h/a0.qoi");
    ui.set_data("pic1", "http://h/a1.qoi");
    frame(&mut ui, &mut gpu);
    net.answer();
    frames_until(&mut ui, &mut gpu, &[color(0xAA0000), color(0x00AA00)], &[&[CARD, color(0xAA0000)], &[CARD, color(0x00AA00)]]);
    // card 1 now shows the picture of card 0 too (`<img>` in a new view)
    ui.set_data("pic1", "http://h/a0.qoi");
    let s = frame(&mut ui, &mut gpu);
    assert_eq!([card_pixel(&s, 0), card_pixel(&s, 1)], [color(0xAA0000); 2], "in the first frame");
}

/// A display list of pictures at places: (picture, place, size).
fn pictures(list: &[(&Arc<rf_render::Image>, u32, f32)]) -> DisplayList {
    let mut dl = DisplayList::new();
    for (p, place, size) in list {
        dl.image(Rect::new(*place as f32 * 50.0, 0.0, *size, *size), (*p).clone());
    }
    dl
}

/// Pictures that grow while another new picture takes the frame's time:
/// the old copy, scaled, stands in until the new size is made.
#[test]
fn a_picture_that_grows_keeps_showing() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = rf_text::FontCollection::new();
    let picture = |rgb: u32| Arc::new(rf_render::Image::new(8, 8, vec![color(rgb); 64]));
    let (a, other) = (picture(0xAA0000), picture(0x00AA00));
    gpu.render_to_surface(&pictures(&[(&a, 0, 30.0)]), &fonts, W, H, 1.0, CLEAR).unwrap();
    for n in 0..3 {
        let s = gpu.render_to_surface(&pictures(&[(&other, 1, 40.0), (&a, 0, 40.0)]), &fonts, W, H, 1.0, CLEAR).unwrap();
        // the corner of the grown box too: the stand-in fills all of it
        assert_eq!([s.pixel(20, 20), s.pixel(38, 38), s.pixel(70, 20)], [color(0xAA0000), color(0xAA0000), color(0x00AA00)], "frame {n}");
    }
}
