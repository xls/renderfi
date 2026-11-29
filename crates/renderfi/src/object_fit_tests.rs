//! How a picture fills its box: CSS `object-fit` and `object-position`
//! (and the `fit` attribute, their markup spelling), and
//! `image-rendering: pixelated`.

use crate::Ui;
use rf_render::{Cmd, Rect, Sampling};

const RED: u32 = 0xFFFF_0000;
const BLACK: u32 = 0xFF00_0000;

/// A black page with one image of a red picture 40 x 20 in a box 60 x 60
/// at (0, 0), styled by `css` (`#pic`).
fn page(css: &str, attrs: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_image("pic", 40, 20, vec![RED; 40 * 20]);
    ui.set_stylesheet("t", &format!("#pic {{ width: 60px; height: 60px }} {css}")).unwrap();
    let root = ui.load_markup(&format!(r#"<box style="width: 200; height: 100; background-color: #000000; align-items: flex-start"><image id="pic" src="pic" {attrs}/></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 100.0);
    ui
}

/// Where the picture is drawn.
fn image_rect(ui: &mut Ui) -> Rect {
    ui.display_list().cmds.iter().find_map(|c| if let Cmd::Image { rect, .. } = c { Some(*rect) } else { None }).expect("an image")
}

#[test]
fn object_fit_sizes_the_picture() {
    for (fit, want) in [
        ("fill", Rect::new(0.0, 0.0, 60.0, 60.0)),
        ("contain", Rect::new(0.0, 15.0, 60.0, 30.0)),
        ("cover", Rect::new(-30.0, 0.0, 120.0, 60.0)),
        ("none", Rect::new(10.0, 20.0, 40.0, 20.0)),
        // the natural size fits: as none
        ("scale-down", Rect::new(10.0, 20.0, 40.0, 20.0)),
    ] {
        let mut ui = page(&format!("#pic {{ object-fit: {fit} }}"), "");
        assert_eq!(image_rect(&mut ui), want, "{fit}");
    }
    // scale-down in a box smaller than the picture: as contain
    let mut ui = page("#pic { object-fit: scale-down; width: 20; height: 20 }", "");
    assert_eq!(image_rect(&mut ui), Rect::new(0.0, 5.0, 20.0, 10.0));
    // cover cuts the picture at the box: nothing red outside it
    let mut ui = page("#pic { object-fit: cover }", "");
    let s = ui.render(200, 100, 1.0);
    assert_eq!((s.pixel(59, 30), s.pixel(61, 30), s.pixel(30, 59)), (RED, BLACK, RED));
}

#[test]
fn object_position_places_the_picture() {
    for (pos, want) in [
        ("left top", (0.0, 0.0)),
        ("right bottom", (20.0, 40.0)),
        ("center", (10.0, 20.0)),
        ("10px 100%", (10.0, 40.0)),
        // a percentage lines up that point of the picture with that point of the box
        ("25% 75%", (5.0, 30.0)),
        ("top", (10.0, 0.0)),
    ] {
        let mut ui = page(&format!("#pic {{ object-fit: none; object-position: {pos} }}"), "");
        let r = image_rect(&mut ui);
        assert_eq!((r.x, r.y), want, "{pos}");
    }
    // with cover: the part that shows
    let mut ui = page("#pic { object-fit: cover; object-position: left }", "");
    assert_eq!(image_rect(&mut ui), Rect::new(0.0, 0.0, 120.0, 60.0));
    // a value that cannot be read: a warning, the center
    let mut ui = page("#pic { object-fit: none; object-position: middle }", "");
    assert_eq!(image_rect(&mut ui), Rect::new(10.0, 20.0, 40.0, 20.0));
    assert!(ui.take_warnings().iter().any(|w| w.starts_with("object-position: 'middle'")));
}

#[test]
fn css_wins_over_the_fit_attribute() {
    // the attribute alone
    let mut ui = page("", r#"fit="fill""#);
    assert_eq!(image_rect(&mut ui), Rect::new(0.0, 0.0, 60.0, 60.0));
    // neither: contain, the default of image
    let mut ui = page("", "");
    assert_eq!(image_rect(&mut ui), Rect::new(0.0, 15.0, 60.0, 30.0));
    // CSS wins
    let mut ui = page("#pic { object-fit: none }", r#"fit="fill""#);
    assert_eq!(image_rect(&mut ui), Rect::new(10.0, 20.0, 40.0, 20.0));
    // object-position alone keeps the attribute's fit
    let mut ui = page("#pic { object-position: left top }", r#"fit="none""#);
    assert_eq!(image_rect(&mut ui), Rect::new(0.0, 0.0, 40.0, 20.0));
    // the attribute takes scale-down too
    let mut ui = page("#pic { width: 20; height: 20 }", r#"fit="scale-down""#);
    assert_eq!(image_rect(&mut ui), Rect::new(0.0, 5.0, 20.0, 10.0));
}

#[test]
fn an_html_img_fills_its_box_as_on_the_web() {
    let mut ui = Ui::with_threads(1);
    ui.set_image("pic", 40, 20, vec![RED; 40 * 20]);
    let root = ui.load_markup(r#"<!DOCTYPE html><link rel="preset" href="html"><div style="width: 200px; height: 100px; align-items: flex-start"><img id="a" src="pic" style="width: 60px; height: 60px"/><img id="b" src="pic" style="width: 60px; height: 60px; object-fit: contain"/></div>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let rects: Vec<Rect> = ui.display_list().cmds.iter().filter_map(|c| if let Cmd::Image { rect, .. } = c { Some(*rect) } else { None }).collect();
    assert_eq!(rects.len(), 2, "{rects:?}");
    assert_eq!((rects[0].width, rects[0].height), (60.0, 60.0), "fill");
    assert_eq!((rects[1].width, rects[1].height), (60.0, 30.0), "contain");
}

#[test]
fn object_position_transitions() {
    let mut ui = page("#pic { object-fit: none; object-position: left top; transition: object-position 100ms linear } #pic.on { object-position: right bottom }", "");
    let pic = ui.find("pic").unwrap();
    ui.set(pic, "class", "on").unwrap();
    ui.update(200.0, 100.0);
    ui.set_time(0.05);
    ui.update(200.0, 100.0);
    let r = image_rect(&mut ui);
    assert_eq!((r.x, r.y), (10.0, 20.0), "half way");
    assert!(!ui.stats().relayout, "paint only");
}

#[test]
fn image_rendering_pixelated_takes_the_nearest_pixel() {
    // a 2 x 2 checker drawn 40 x 40
    let (a, b) = (0xFFE0_3020u32, 0xFF20_60E0u32);
    let build = |css: &str| {
        let mut ui = Ui::with_threads(1);
        ui.set_image("checker", 2, 2, vec![a, b, b, a]);
        ui.set_stylesheet("t", css).unwrap();
        let root = ui.load_markup(r#"<box id="wrap" style="width: 100; height: 50; background-color: #000000; align-items: flex-start"><image id="pic" src="checker" style="width: 40; height: 40"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(100.0, 50.0);
        ui
    };
    let sampling = |ui: &mut Ui| ui.display_list().cmds.iter().find_map(|c| if let Cmd::Image { sampling, .. } = c { Some(*sampling) } else { None }).unwrap();
    let mut smooth = build("");
    assert_eq!(sampling(&mut smooth), Sampling::Smooth);
    let s = smooth.render(100, 50, 1.0);
    assert!(s.pixel(19, 10) != a && s.pixel(19, 10) != b, "smooth: mixed at the middle");
    for css in ["#pic { image-rendering: pixelated }", "#pic { image-rendering: crisp-edges }", "#wrap { image-rendering: pixelated }"] {
        let mut ui = build(css);
        assert_eq!(sampling(&mut ui), Sampling::Nearest, "{css}");
        let s = ui.render(100, 50, 1.0);
        for (x, y, want) in [(0, 0, a), (19, 19, a), (20, 19, b), (19, 20, b), (39, 39, a)] {
            assert_eq!(s.pixel(x, y), want, "{css}: ({x}, {y})");
        }
    }
    // a child takes it back
    let mut ui = build("#wrap { image-rendering: pixelated } #pic { image-rendering: auto }");
    assert_eq!(sampling(&mut ui), Sampling::Smooth);
}
