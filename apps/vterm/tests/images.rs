//! vterm images without a window: a byte stream with one image per
//! protocol in, pixels out; device-pixel sharpness on HiDPI; scrolling.

use renderfi::Ui;
use rf_term::graphics::Placement;
use vterm::{Vterm, demo};

const W: f32 = 800.0;
const H: f32 = 480.0;
/// The grid starts after the theme's padding.
const PAD: (f32, f32) = (8.0, 6.0);

fn setup() -> (Ui, Vterm) {
    let mut ui = Ui::with_threads(1);
    let vt = Vterm::new(&mut ui, W, H);
    (ui, vt)
}

fn near(p: u32, rgb: u32, tolerance: u32) -> bool {
    (0..3).all(|i| ((p >> (i * 8)) & 0xFF).abs_diff((rgb >> (i * 8)) & 0xFF) <= tolerance)
}

/// The center of a placement in logical pixels (scale 1, live view).
fn center(vt: &Vterm, p: &Placement) -> (u32, u32) {
    let m = vt.view.metrics().unwrap();
    let x = PAD.0 + p.col as f32 * m.cell_w + p.size.0 / 2.0;
    let y = PAD.1 + p.row as f32 * m.cell_h + p.size.1 / 2.0;
    (x as u32, y as u32)
}

#[test]
fn one_image_per_protocol() {
    let (mut ui, mut vt) = setup();
    vt.feed(&demo::images_session(120, 72));
    vt.finish_images(&mut ui, W, H);
    let ps = vt.term.screen.graphics().placements().to_vec();
    assert_eq!(ps.len(), 4);
    assert_eq!(vt.view.images.shown(), 4);
    let s = ui.render(W as u32, H as u32, 1.0);
    // kitty and iTerm2: PNG, exact colors; sixel: colors cut to 6 levels
    for (i, tolerance) in [(0, 2), (1, 2), (2, 30)] {
        let (x, y) = center(&vt, &ps[i]);
        assert!(near(s.pixel(x, y), demo::IMAGE_COLORS[i], tolerance), "image {i}: {:08X} at {x},{y}", s.pixel(x, y));
    }
    // iTerm2 width=20: 20 cells wide, aspect ratio kept
    let m = vt.view.metrics().unwrap();
    assert!((ps[1].size.0 - 20.0 * m.cell_w).abs() < 0.01);
    assert!((ps[1].size.1 - 20.0 * m.cell_w * 72.0 / 120.0).abs() < 0.01);
    // the strip under the text (z < 0): its colors show between the letters, the text is on top
    let strip = &ps[3];
    assert!(strip.z < 0);
    let y = (PAD.1 + (strip.row as f32 + 0.5) * m.cell_h) as u32;
    let x_end = (PAD.0 + 58.0 * m.cell_w) as u32;
    let bg = vt.view.palette().unwrap().bg;
    assert_ne!(s.pixel(x_end, y), bg, "strip shows past the text");
    let row: Vec<u32> = (PAD.0 as u32..x_end).map(|x| s.pixel(x, y)).collect();
    assert!(row.iter().any(|&p| near(p, 0xFFFFFF, 80)), "light text over the strip");
}

#[test]
fn natural_size_is_one_to_one_on_hidpi() {
    let mut ui = Ui::with_threads(1);
    let mut vt = Vterm::new(&mut ui, W, H);
    vt.set_scale(&mut ui, 2.0);
    vt.resize(&mut ui, W, H);
    // the program sees the cell size in device pixels
    let m = vt.view.metrics().unwrap();
    let answer = vt.feed(b"\x1b[16t");
    assert_eq!(answer, format!("\x1b[6;{};{}t", (m.cell_h * 2.0).round(), (m.cell_w * 2.0).round()).into_bytes());
    assert_eq!(vt.pty_size().width_px, (vt.size().0 as f32 * m.cell_w * 2.0).round() as u16);
    // a 1-pixel checkerboard, 50x30, at its natural size
    let (w, h) = (50u32, 30u32);
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| if (i % w + i / w) % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    vt.feed(&demo::kitty_chunks("a=T,f=32,s=50,v=30,q=2", &rgba));
    vt.finish_images(&mut ui, W, H);
    let s = ui.render((W * 2.0) as u32, (H * 2.0) as u32, 2.0);
    // every device pixel is one image pixel
    let (x0, y0) = ((PAD.0 * 2.0).round() as u32, (PAD.1 * 2.0).round() as u32);
    for y in 0..h {
        for x in 0..w {
            let want = if (x + y) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 };
            assert_eq!(s.pixel(x0 + x, y0 + y), want, "device pixel {x},{y}");
        }
    }
    // and nothing beyond it
    assert_ne!(s.pixel(x0 + w, y0 + 2), 0xFFFF_FFFF);
    assert_ne!(s.pixel(x0 + w, y0 + 3), 0xFF00_0000);
}

#[test]
fn images_scroll_away_and_back() {
    let (mut ui, mut vt) = setup();
    let rows = vt.size().1;
    vt.feed(&demo::kitty_chunks("a=T,f=100,q=2", &demo::png(60, 40, &demo::picture(60, 40, 0xFF0000))));
    vt.finish_images(&mut ui, W, H);
    assert_eq!(vt.view.images.shown(), 1);
    for i in 0..rows + 5 {
        vt.feed(format!("\r\nline {i}").as_bytes());
    }
    vt.sync(&mut ui);
    // off screen: no nodes
    assert_eq!(vt.view.images.shown(), 0);
    let p = vt.term.screen.graphics().placements()[0].clone();
    assert!(p.row < 0);
    // scroll the view back to it: shown again, at its line
    vt.term.screen.scroll_view(-p.row as isize);
    vt.sync(&mut ui);
    assert_eq!(vt.view.images.shown(), 1);
    let s = ui.render(W as u32, H as u32, 1.0);
    let m = vt.view.metrics().unwrap();
    let (x, y) = ((PAD.0 + p.col as f32 * m.cell_w + 30.0) as u32, (PAD.1 + 20.0) as u32);
    assert!(near(s.pixel(x, y), 0xFF0000, 2), "{:08X}", s.pixel(x, y));
    // clear screen and history: the image is gone and its pixels are freed
    vt.term.screen.reset_view();
    vt.feed(b"\x1b[H\x1b[2J\x1b[3J\x1b_Ga=d,d=A\x1b\\");
    vt.sync(&mut ui);
    assert_eq!(vt.view.images.shown(), 0);
    assert!(vt.term.screen.graphics().images().is_empty());
}
