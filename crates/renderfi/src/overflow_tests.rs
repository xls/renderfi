//! `overflow` per axis, `overflow-clip-margin`, `scrollbar-gutter` with
//! `hidden`, `field-sizing: content`, `calc-size()` and `interpolate-size`.

use crate::*;
use rf_core::style::ScrollStyle;
use rf_render::Cmd;

fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no node '{id}'"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

/// The clip rects of the display list.
fn clips(ui: &mut Ui) -> Vec<(f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for c in &ui.display_list().flatten().cmds {
        if let Cmd::PushClip { rect, .. } = c {
            out.push((rect.x, rect.y, rect.width, rect.height));
        }
    }
    out
}

/// `overflow-x: hidden` with `overflow-y: auto` scrolls along y only;
/// `visible` next to `hidden` is `auto`, as CSS says.
#[test]
fn each_axis_has_its_own_overflow() {
    let css = ".s { width: 100; height: 100; overflow-x: hidden; overflow-y: auto } .big { width: 300; height: 300; flex-shrink: 0 }
               .v { width: 100; height: 100; overflow-x: visible; overflow-y: hidden }";
    let ui = page(css, r#"<box><box id="s" class="s"><box class="big"/></box><box id="v" class="v"><box class="big"/></box></box>"#);
    let s = ui.find("s").unwrap();
    assert_eq!(ui.frame.max_scroll(s), (0.0, 200.0), "no scrolling along the hidden axis");
    let style = &ui.layout(s).unwrap().style;
    assert_eq!(style.layout.overflow, rf_layout::Overflow::Scroll);
    assert!(style.scroll.axes & ScrollStyle::FIXED_X != 0 && style.paint.clip);
    // visible next to hidden: the box scrolls along x (auto), not along y
    let v = ui.find("v").unwrap();
    assert_eq!(ui.frame.max_scroll(v), (200.0, 0.0));
}

/// `overflow-x: clip` with `overflow-y: visible` clips along x only: the
/// clip reaches far along y, children below the box show and are hit.
#[test]
fn a_clip_along_one_axis_leaves_the_other_open() {
    let css = ".c { width: 100; height: 50; overflow-x: clip; overflow-y: visible } .big { width: 300; height: 200; flex-shrink: 0; background-color: #00ff00 }";
    let mut ui = page(css, r#"<box><box id="c" class="c"><box id="big" class="big"/></box></box>"#);
    let style = ui.layout(ui.find("c").unwrap()).unwrap().style.clone();
    assert!(!style.paint.clip && style.scroll.axes & ScrollStyle::CLIP_X != 0 && style.scroll.axes & ScrollStyle::CLIP_Y == 0);
    assert_eq!(style.layout.overflow, rf_layout::Overflow::Visible);
    let c = clips(&mut ui);
    assert!(c.iter().any(|r| r.0 == 0.0 && r.2 == 100.0 && r.1 < -1000.0 && r.3 > 2000.0), "{c:?}");
    let big = ui.find("big");
    assert_eq!(ui.hit_test(50.0, 150.0), big, "below the box: shown and hit");
    assert_ne!(ui.hit_test(150.0, 20.0), big, "right of the box: cut");
}

/// `overflow-clip-margin` lets a clip draw that far outside the padding
/// box (and from the border box with `border-box`).
#[test]
fn overflow_clip_margin_grows_the_clip() {
    let css = ".c { width: 100; height: 50; overflow: clip; overflow-clip-margin: 8px } .d { width: 100; height: 50; border-width: 2; overflow: clip; overflow-clip-margin: border-box 4px } .big { width: 300; height: 200; flex-shrink: 0; background-color: #00ff00 }";
    let mut ui = page(css, r#"<box style="flex-direction: column"><box id="c" class="c"><box class="big"/></box><box id="d" class="d"><box class="big"/></box></box>"#);
    let c = clips(&mut ui);
    assert!(c.contains(&(-8.0, -8.0, 116.0, 66.0)), "{c:?}");
    // the padding box of d is 2..98 x 52..98; 2 + 4 out from there
    assert!(c.contains(&(-4.0, 46.0, 108.0, 58.0)), "{c:?}");
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

/// `scrollbar-gutter: stable` keeps room for the bar with `overflow:
/// hidden` too, never with `clip`.
#[test]
fn a_stable_gutter_holds_with_hidden_but_not_with_clip() {
    let css = ".g { display: block; width: 100; height: 50; scrollbar-gutter: stable } .h { overflow: hidden } .c { overflow: clip } .k { height: 10 }";
    let ui = page(css, r#"<box style="flex-direction: column"><box id="h" class="g h"><box id="kh" class="k"/></box><box id="c" class="g c"><box id="kc" class="k"/></box></box>"#);
    assert!(rect(&ui, "kh").2 < 100.0, "{:?}", rect(&ui, "kh"));
    assert_eq!(rect(&ui, "kc").2, 100.0);
}

/// `field-sizing: content`: an input is as wide as its text, a textarea
/// as tall as its lines.
#[test]
fn field_sizing_content_sizes_fields_by_their_text() {
    let css = "input, textarea { font-size: 16 } .grow { field-sizing: content } .ta { width: 100 }";
    let mut ui = page(css, r#"<box style="flex-direction: column; align-items: flex-start"><input id="fixed" text="hi"/><input id="short" class="grow" text="hi"/><input id="long" class="grow" text="a much longer text"/><textarea id="ta" class="grow ta" text="one two three four five six seven"/></box>"#);
    assert_eq!(rect(&ui, "fixed").2, 160.0, "10em without it");
    let (short, long) = (rect(&ui, "short").2, rect(&ui, "long").2);
    assert!(short < 40.0 && long > short * 3.0, "{short} {long}");
    let h = rect(&ui, "ta").3;
    assert!(h > 40.0, "the textarea has several lines: {h}");
    // typing makes it grow
    let s = ui.find("short").unwrap();
    ui.set(s, "text", "hi there, more").unwrap();
    ui.update(400.0, 300.0);
    assert!(rect(&ui, "short").2 > short * 2.0);
}

/// `calc-size()` is read: the basis, with `size` in the expression;
/// `interpolate-size` is read with no problem.
#[test]
fn calc_size_and_interpolate_size_are_read() {
    let css = ":root { interpolate-size: allow-keywords } .a { width: calc-size(auto, size) } .b { width: calc-size(80px, size + 20px) } .c { height: calc-size(fit-content, size) } .k { width: 30; height: 30 }";
    let mut ui = page(css, r#"<box style="flex-direction: column; align-items: flex-start"><box id="a" class="a"><box class="k"/></box><box id="b" class="b"/><box id="c" class="c"><box class="k"/></box></box>"#);
    assert_eq!(rect(&ui, "a").2, 30.0);
    assert_eq!(rect(&ui, "b").2, 100.0);
    assert_eq!(rect(&ui, "c").3, 30.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}
