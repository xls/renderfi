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

/// A clip along one axis in a box whose corners differ (the first button
/// of a joined group) is a plain clip, and leaving the box closes that
/// clip, not a layer: the boxes after it are not cut by it.
#[test]
fn a_clip_along_one_axis_in_a_box_with_other_corners_closes() {
    let css = ".c { width: 60; height: 20; overflow-y: clip; overflow-clip-margin: border-box; border-width: 1; border-color: #ffffff;
               border-top-left-radius: 8; border-bottom-left-radius: 8; background-color: #333333 }
               .after { width: 60; height: 60; background-color: #00ff00 }";
    let mut ui = page(css, r#"<box><box class="c"><box style="width: 10; height: 40"/></box><box class="c"/><box id="after" class="after"/></box>"#);
    let list = ui.display_list().flatten();
    let (mut clips, mut layers) = (0i32, 0i32);
    for c in &list.cmds {
        match c {
            Cmd::PushClip { .. } => clips += 1,
            Cmd::PopClip => clips -= 1,
            Cmd::PushLayer(_) => layers += 1,
            Cmd::PopLayer => layers -= 1,
            _ => {}
        }
        assert!(clips >= 0 && layers >= 0, "a pop without its push: {:?}", list.cmds);
    }
    assert_eq!((clips, layers), (0, 0), "every clip and layer is closed: {:?}", list.cmds);
    // the box after the clipped ones is drawn whole (it is higher than they are)
    let shot = ui.render(400, 300, 1.0);
    assert_eq!(shot.pixel(150, 50) & 0xFF_FFFF, 0x00_FF00, "the box after them shows below their clip");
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

/// `field-sizing: content` on a textarea: each typed Enter makes it a
/// line taller, a deleted line a line shorter, within min- and
/// max-height (then the text scrolls). The layout after each key is the
/// layout a full update makes.
#[test]
fn a_content_sized_textarea_follows_its_lines() {
    let css = "textarea { font-size: 16; line-height: 20px; field-sizing: content; width: 200; min-height: 40px; max-height: 100px }";
    let mut ui = page(css, r#"<box style="flex-direction: column; align-items: flex-start"><textarea id="ta" text="one"/></box>"#);
    let ta = ui.find("ta").unwrap();
    assert_eq!(rect(&ui, "ta").3, 40.0, "min-height");
    ui.focus(Some(ta));
    ui.input(Input::Key { key: Key::End, pressed: true, mods: Modifiers::default() });
    let mut heights = vec![];
    for _ in 0..6 {
        ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
        ui.input(Input::Text("x".into()));
        ui.update(400.0, 300.0);
        heights.push(rect(&ui, "ta").3);
        // incremental equals full
        let mut full = page(css, &format!(r#"<box style="flex-direction: column; align-items: flex-start"><textarea id="ta" text="{}"/></box>"#, ui.get(ta, "text").unwrap().as_str().unwrap().replace('\n', "&#10;")));
        full.update(400.0, 300.0);
        assert_eq!(rect(&full, "ta"), rect(&ui, "ta"), "incremental = full");
    }
    assert_eq!(heights, [40.0, 60.0, 80.0, 100.0, 100.0, 100.0], "a line per Enter, up to max-height");
    // then the text scrolls inside
    ui.display_list();
    assert_eq!(ui.scroll_offset(ta).1, 40.0, "the text scrolls to the caret");
    // deleting lines: a line shorter each
    let mut shrink = vec![];
    for _ in 0..5 {
        ui.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
        ui.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
        ui.update(400.0, 300.0);
        shrink.push(rect(&ui, "ta").3);
    }
    assert_eq!(shrink, [100.0, 100.0, 80.0, 60.0, 40.0], "a line shorter per deleted line");
    assert_eq!(ui.get(ta, "text").unwrap().as_str(), Some("one\nx"));
}

/// `field-sizing: content` on an input: it gets wider with each typed
/// letter and narrower with each deleted one, within min- and max-width.
#[test]
fn a_content_sized_input_grows_as_one_types() {
    let css = "input { font-size: 16; field-sizing: content; min-width: 30px; max-width: 120px }";
    let mut ui = page(css, r#"<box style="flex-direction: column; align-items: flex-start"><input id="i"/></box>"#);
    let i = ui.find("i").unwrap();
    assert_eq!(rect(&ui, "i").2, 30.0, "min-width when empty");
    ui.focus(Some(i));
    let mut widths = vec![];
    for _ in 0..20 {
        ui.input(Input::Text("w".into()));
        ui.update(400.0, 300.0);
        widths.push(rect(&ui, "i").2);
    }
    assert!(widths[4] > 30.0 && widths[5] > widths[4], "grows: {widths:?}");
    assert_eq!(widths[19], 120.0, "max-width: {widths:?}");
    for _ in 0..17 {
        ui.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    }
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, "i").2, widths[2], "shrinks: {widths:?}");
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

/// A box with a transform counts where it is drawn in the scroll size of
/// the scroll container (gap 531), also when only the transform changes
/// (no other layout property): the parent is laid out again.
#[test]
fn a_transform_that_changes_changes_the_scroll_size() {
    let css = ".s { width: 200; height: 100; overflow: auto } .b { width: 150; height: 20; flex-shrink: 0 }";
    let mut ui = page(css, r#"<box><box id="s" class="s"><box id="b" class="b"/></box></box>"#);
    let (s, b) = (ui.find("s").unwrap(), ui.find("b").unwrap());
    assert_eq!(ui.frame.max_scroll(s), (0.0, 0.0));
    // one change at a time, a second apart
    let at = |ui: &mut Ui, t: f64, style: &str| {
        ui.set_time(t);
        if !style.is_empty() {
            ui.set_style(b, style).unwrap();
        }
        ui.update(400.0, 300.0);
    };
    // moved 100 px to the right: it ends at 250
    at(&mut ui, 1.0, "transform: translateX(100px)");
    assert_eq!(ui.layout(s).unwrap().content_size.0, 250.0);
    assert_eq!(ui.frame.max_scroll(s), (50.0, 0.0));
    // moved back in: no scroll range
    at(&mut ui, 2.0, "transform: translateX(-100px)");
    assert_eq!(ui.frame.max_scroll(s), (0.0, 0.0));
    // scaled by 2 around its middle: x -75 to 225, y -10 to 30
    at(&mut ui, 3.0, "transform: scale(2)");
    assert_eq!(ui.layout(s).unwrap().content_size, (225.0, 30.0));
    // moved by the app in each frame: past the padding box of the parent,
    // so the parent is laid out again each time
    at(&mut ui, 4.0, "transform: translateX(10px)");
    at(&mut ui, 4.016, "transform: translateX(20px)");
    at(&mut ui, 4.032, "transform: translateX(80px)");
    assert_eq!(ui.layout(s).unwrap().content_size.0, 230.0);
    // back inside, then moved inside the padding box of the parent: that
    // changes no scroll size, and stays paint only
    at(&mut ui, 5.0, "transform: translateX(10px)");
    assert_eq!(ui.frame.max_scroll(s), (0.0, 0.0));
    at(&mut ui, 6.0, "transform: translateX(20px)");
    assert!(!ui.stats().relayout, "paint only");
    assert_eq!(ui.frame.max_scroll(s), (0.0, 0.0));
}
