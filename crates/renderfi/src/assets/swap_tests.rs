//! A picture that changes: the node keeps the old picture until the new
//! one is decoded, then shows the new one in one frame. No frame between
//! shows nothing (as in browsers: an `<img>` whose `src` changes shows its
//! old picture until the new one is ready).

use super::tests::{Later, qoi};
use crate::{NodeId, Ui};
use rf_render::Cmd;

const BACKGROUND: u32 = 0xFF00_00FF;

/// The gray of `qoi(v)`, as a pixel.
fn gray(v: u8) -> u32 {
    0xFF00_0000 | (v as u32) << 16 | (v as u32) << 8 | v as u32
}

/// The first pixel of the picture the display list draws (None: none).
fn shown(ui: &mut Ui) -> Option<u32> {
    let list = ui.display_list().flatten();
    list.cmds.iter().find_map(|c| if let Cmd::Image { image, .. } = c { Some(image.pixels[0]) } else { None })
}

/// A page with one picture of `src`, 30 x 20 on a blue box.
fn page(net: &Later, src: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    let root = ui
        .load_markup(&format!(r#"<box style="background-color: #0000ff; width: 60; height: 40"><image id="p" src="{src}" style="width: 30; height: 20"/></box>"#))
        .unwrap();
    ui.set_root(root).unwrap();
    let p = ui.find("p").unwrap();
    (ui, p)
}

/// Update until `done`, at most 5 seconds; `each` checks every frame.
fn frames(ui: &mut Ui, mut each: impl FnMut(&mut Ui, usize), mut done: impl FnMut(&mut Ui) -> bool) -> usize {
    let t = rf_util::time::Instant::now();
    for n in 0.. {
        ui.update(60.0, 40.0);
        each(ui, n);
        if done(ui) {
            return n;
        }
        assert!(t.elapsed().as_secs() < 5, "timed out");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    unreachable!()
}

/// The page shows picture `v` (or the box only), in the display list and
/// in the pixels the CPU renderer draws.
fn check(ui: &mut Ui, v: Option<u8>, at: &str) {
    assert_eq!(shown(ui), v.map(gray), "{at}: the display list");
    let s = ui.render(60, 40, 1.0);
    assert_eq!(s.pixel(10, 10), v.map_or(BACKGROUND, gray), "{at}: the pixels");
}

fn loaded(net: &Later, src: &str, v: u8) -> (Ui, NodeId) {
    let (mut ui, p) = page(net, src);
    ui.update(60.0, 40.0);
    net.answer();
    frames(&mut ui, |_, _| {}, |ui| shown(ui) == Some(gray(v)));
    (ui, p)
}

#[test]
fn a_new_src_keeps_the_old_picture_until_the_new_one_is_decoded() {
    let net = Later::with(&[("http://h/a.qoi", &qoi(90)), ("http://h/b.qoi", &qoi(200))]);
    let (mut ui, p) = loaded(&net, "http://h/a.qoi", 90);
    check(&mut ui, Some(90), "a");
    ui.set(p, "src", "http://h/b.qoi").unwrap();
    // the file of b is on its way: a stays
    for i in 0..4 {
        ui.update(60.0, 40.0);
        check(&mut ui, Some(90), &format!("frame {i} while b loads"));
    }
    net.answer();
    // b comes in one frame: every frame before shows a
    frames(&mut ui, |ui, n| assert!(matches!(shown(ui), Some(c) if c == gray(90) || c == gray(200)), "frame {n}: a or b"), |ui| shown(ui) == Some(gray(200)));
    check(&mut ui, Some(200), "b");
}

#[test]
fn a_src_changed_twice_goes_from_the_first_to_the_last() {
    let net = Later::with(&[("http://h/a.qoi", &qoi(90)), ("http://h/b.qoi", &qoi(200)), ("http://h/c.qoi", &qoi(30))]);
    let (mut ui, p) = loaded(&net, "http://h/a.qoi", 90);
    ui.set(p, "src", "http://h/b.qoi").unwrap();
    ui.update(60.0, 40.0);
    check(&mut ui, Some(90), "b asked for");
    // b never comes in time: c replaces it
    ui.set(p, "src", "http://h/c.qoi").unwrap();
    ui.update(60.0, 40.0);
    check(&mut ui, Some(90), "c asked for");
    net.answer();
    frames(&mut ui, |ui, n| assert!(matches!(shown(ui), Some(c) if c == gray(90) || c == gray(30)), "frame {n}: a or c, never b"), |ui| shown(ui) == Some(gray(30)));
    check(&mut ui, Some(30), "c");
}

#[test]
fn a_new_src_that_fails_shows_no_picture() {
    // as in Chromium: the old picture stays while the new one loads; when
    // the new one cannot be loaded, the image is broken (no picture)
    let net = Later::with(&[("http://h/a.qoi", &qoi(90))]);
    let (mut ui, p) = loaded(&net, "http://h/a.qoi", 90);
    ui.set(p, "src", "http://h/gone.qoi").unwrap();
    ui.update(60.0, 40.0);
    check(&mut ui, Some(90), "gone asked for");
    net.answer();
    frames(&mut ui, |_, _| {}, |ui| shown(ui).is_none());
    check(&mut ui, None, "broken");
    // a later good src shows again
    ui.set(p, "src", "http://h/a.qoi").unwrap();
    frames(&mut ui, |_, _| {}, |ui| shown(ui) == Some(gray(90)));
}

#[test]
fn an_empty_src_shows_no_picture() {
    let net = Later::with(&[("http://h/a.qoi", &qoi(90)), ("http://h/b.qoi", &qoi(200))]);
    let (mut ui, p) = loaded(&net, "http://h/a.qoi", 90);
    ui.set(p, "src", "").unwrap();
    ui.update(60.0, 40.0);
    check(&mut ui, None, "no src");
    // a new src after none: nothing (not a) until it comes
    ui.set(p, "src", "http://h/b.qoi").unwrap();
    ui.update(60.0, 40.0);
    check(&mut ui, None, "b asked for");
    net.answer();
    frames(&mut ui, |ui, n| assert!(shown(ui).is_none_or(|c| c == gray(200)), "frame {n}"), |ui| shown(ui) == Some(gray(200)));
}

#[test]
fn a_picture_sized_by_its_file_keeps_its_size_while_the_next_one_loads() {
    let net = Later::with(&[("http://h/a.qoi", &qoi(90)), ("http://h/b.qoi", &qoi(200))]);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    let root = ui.load_markup(r#"<box style="align-items: flex-start"><image id="p" src="http://h/a.qoi"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(60.0, 40.0);
    net.answer();
    frames(&mut ui, |_, _| {}, |ui| shown(ui) == Some(gray(90)));
    let p = ui.find("p").unwrap();
    let size = |ui: &Ui| ui.layout(p).map(|l| (l.rect.width, l.rect.height));
    assert_eq!(size(&ui), Some((3.0, 2.0)));
    ui.set(p, "src", "http://h/b.qoi").unwrap();
    for _ in 0..3 {
        ui.update(60.0, 40.0);
        assert_eq!((size(&ui), shown(&mut ui)), (Some((3.0, 2.0)), Some(gray(90))), "no jump to 0 x 0 while b loads");
    }
    net.answer();
    frames(&mut ui, |ui, n| assert_eq!(size(ui), Some((3.0, 2.0)), "frame {n}"), |ui| shown(ui) == Some(gray(200)));
}

/// `loading="lazy"`: the box until the first picture comes (nothing was
/// there before), then a new `src` keeps that picture until the next one.
#[test]
fn a_lazy_picture_comes_into_its_box_and_swaps_like_any_other() {
    let net = Later::with(&[("http://h/a.qoi", &qoi(90)), ("http://h/b.qoi", &qoi(200))]);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    let root = ui
        .load_markup(r#"<box style="background-color: #0000ff; width: 60; height: 40"><image id="p" loading="lazy" src="http://h/a.qoi" style="width: 30; height: 20"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(60.0, 40.0);
    ui.update(60.0, 40.0);
    check(&mut ui, None, "a on its way");
    net.answer();
    frames(&mut ui, |ui, n| assert!(shown(ui).is_none_or(|c| c == gray(90)), "frame {n}: the box or a"), |ui| shown(ui) == Some(gray(90)));
    let p = ui.find("p").unwrap();
    ui.set(p, "src", "http://h/b.qoi").unwrap();
    ui.update(60.0, 40.0);
    check(&mut ui, Some(90), "b asked for");
    net.answer();
    frames(&mut ui, |ui, n| assert!(matches!(shown(ui), Some(c) if c == gray(90) || c == gray(200)), "frame {n}: a or b"), |ui| shown(ui) == Some(gray(200)));
}

#[test]
fn a_bound_src_of_local_files_swaps_in_one_frame() {
    // files of the app's assets decode on a worker: the same rule
    let mut ui = super::tests::ui_with(&[("a.qoi", &qoi(90)), ("b.qoi", &qoi(200))]);
    let root = ui
        .load_markup(r#"<box style="background-color: #0000ff; width: 60; height: 40"><image id="p" src={pic} style="width: 30; height: 20"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("pic", "a.qoi");
    frames(&mut ui, |_, _| {}, |ui| shown(ui) == Some(gray(90)));
    ui.set_data("pic", "b.qoi");
    frames(&mut ui, |ui, n| assert!(matches!(shown(ui), Some(c) if c == gray(90) || c == gray(200)), "frame {n}: a or b"), |ui| shown(ui) == Some(gray(200)));
    check(&mut ui, Some(200), "b");
}
