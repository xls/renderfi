//! Right-to-left UI: `direction`, `dir`, `unicode-bidi`, `text-align`, the
//! logical margins and paddings, and text fields with mixed text.

use crate::*;

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// A UI with the Hebrew test font of rf-text behind the default fonts.
fn ui_with_hebrew() -> Ui {
    let mut ui = Ui::with_threads(1);
    let path = format!("{}/../rf-text/tests/fonts/NotoSansHebrew-subset.ttf", env!("CARGO_MANIFEST_DIR"));
    let fonts = ui.fonts_mut();
    let mut chain = fonts.fallbacks().to_vec();
    chain.push(fonts.add(Font::from_bytes(std::fs::read(path).unwrap()).unwrap()));
    fonts.set_fallbacks(chain);
    ui
}

fn load(ui: &mut Ui, markup: &str, size: (f32, f32)) {
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(size.0, size.1);
}

fn rect(ui: &Ui, id: &str) -> Rect {
    ui.layout(ui.find(id).unwrap()).unwrap().rect
}

fn key(ui: &mut Ui, k: Key, mods: Modifiers) {
    ui.input(Input::Key { key: k.clone(), pressed: true, mods });
    ui.input(Input::Key { key: k, pressed: false, mods });
}

/// A click at time `t` (clicks close in time are double clicks).
fn click_at(ui: &mut Ui, x: f32, y: f32, t: f64) {
    ui.set_time(t);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

#[test]
fn dir_rtl_mirrors_rows_and_is_inherited() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box dir="rtl" style="width: 300; height: 100">
             <box id="a" style="width: 50; height: 20"/>
             <box id="b" style="width: 60; height: 20"/>
             <box id="inner" style="flex-grow: 1">
               <box id="c" style="width: 10; height: 10"/>
               <box id="ltr" dir="ltr" style="flex-grow: 1"><box id="d" style="width: 10; height: 10"/></box>
             </box>
           </box>"#,
        (300.0, 100.0),
    );
    // the first child is at the right
    assert_eq!(rect(&ui, "a").x, 250.0);
    assert_eq!(rect(&ui, "b").x, 190.0);
    // a child row is right to left too; dir="ltr" turns it back
    let inner = rect(&ui, "inner");
    assert_eq!(rect(&ui, "c").x, inner.x + inner.width - 10.0);
    assert_eq!(rect(&ui, "d").x, rect(&ui, "ltr").x);
    // changing it at runtime lays out again
    let root = ui.context().root().unwrap();
    ui.set(root, "dir", "ltr").unwrap();
    ui.update(300.0, 100.0);
    assert_eq!(rect(&ui, "a").x, 0.0);
    // the CSS property does the same
    ui.set(root, "dir", "auto").unwrap();
    ui.set(root, "direction", "rtl").unwrap();
    ui.update(300.0, 100.0);
    assert_eq!(rect(&ui, "a").x, 250.0);
}

#[test]
fn logical_margins_and_paddings_follow_the_direction() {
    let markup = |dir: &str| {
        format!(
            r#"<box dir="{dir}" style="width: 300; height: 100; padding: 0 5; padding-inline-start: 20">
                 <box id="a" style="width: 50; height: 20; margin-inline-start: 7; margin-inline-end: 3"/>
                 <box id="b" style="width: 50; height: 20"/>
               </box>"#
        )
    };
    let mut ui = Ui::with_threads(1);
    load(&mut ui, &markup("ltr"), (300.0, 100.0));
    // left padding 20, then a's start margin 7; b after a's end margin 3
    assert_eq!(rect(&ui, "a").x, 27.0);
    assert_eq!(rect(&ui, "b").x, 80.0);
    let mut ui = Ui::with_threads(1);
    load(&mut ui, &markup("rtl"), (300.0, 100.0));
    // the same from the right edge: 300 - 20 - 7 - 50
    assert_eq!(rect(&ui, "a").x, 223.0);
    assert_eq!(rect(&ui, "b").x, 170.0);
}

#[test]
fn text_align_start_and_end_follow_the_direction() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box style="flex-direction: column; width: 300; height: 200; white-space: nowrap">
             <text id="start" style="direction: rtl">abc</text>
             <text id="end" style="direction: rtl; text-align: end">abc</text>
             <text id="left" style="direction: rtl; text-align: left">abc</text>
             <text id="right" style="text-align: right">abc</text>
             <text id="plain">abc</text>
           </box>"#,
        (300.0, 200.0),
    );
    let first_x = |id: &str| {
        let l = ui.layout(ui.find(id).unwrap()).unwrap();
        let t = l.text.as_ref().unwrap();
        t.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min)
    };
    assert!(first_x("start") > 250.0, "start is the right side: {}", first_x("start"));
    assert_eq!(first_x("end"), 0.0);
    assert_eq!(first_x("left"), 0.0);
    assert!(first_x("right") > 250.0);
    assert_eq!(first_x("plain"), 0.0);
}

#[test]
fn unicode_bidi_is_not_inherited() {
    let mut ui = ui_with_hebrew();
    load(
        &mut ui,
        r#"<box style="flex-direction: column; width: 300; height: 200; unicode-bidi: bidi-override; direction: rtl">
             <text id="child">abc</text>
             <text id="over" style="unicode-bidi: bidi-override">abc</text>
             <text id="auto" style="unicode-bidi: plaintext">abc</text>
           </box>"#,
        (300.0, 200.0),
    );
    let clusters = |id: &str| {
        let l = ui.layout(ui.find(id).unwrap()).unwrap();
        let mut v: Vec<usize> = l.text.as_ref().unwrap().glyphs.iter().map(|g| g.cluster).collect();
        v.dedup();
        v
    };
    // the box's override does not reach its children; its direction does
    assert_eq!(clusters("child"), [3, 0, 1, 2]);
    assert_eq!(clusters("over"), [3, 2, 1, 0]);
    // plaintext: the text decides, so this is a left-to-right paragraph
    assert_eq!(clusters("auto"), [0, 1, 2, 3]);
}

#[test]
fn editing_mixed_text() {
    let mut ui = ui_with_hebrew();
    // bytes: a0 b1 ' '2 alef3 bet5 gimel7 ' '9 c10 d11, end 12
    load(&mut ui, r#"<input id="f" style="width: 300; height: 24; font-size: 16" text="ab אבג cd"/>"#, (300.0, 24.0));
    let f = ui.find("f").unwrap();
    let c = ui.layout(f).unwrap().content;
    let b = ui.layout(f).unwrap().field.clone().unwrap();
    let x = |i: usize| c.x + b.caret(i).0;
    let y = c.y + c.height / 2.0;
    // The caret at an edge of the Hebrew word is where English would go
    // on: before the word at its left edge, after it at its right edge.
    // A click there gives that offset.
    assert!(x(3) < x(7) && x(7) < x(5) && x(5) < x(9));
    click_at(&mut ui, x(3) + 1.0, y, 1.0);
    assert_eq!(ui.selection(), Some((f, 3, 3)));
    click_at(&mut ui, x(9) - 1.0, y, 2.0);
    assert_eq!(ui.selection(), Some((f, 9, 9)));
    // inside the word: the left half of alef is after alef in the text
    click_at(&mut ui, x(5) + 1.0, y, 3.0);
    assert_eq!(ui.selection(), Some((f, 5, 5)));
    click_at(&mut ui, x(3) + 1.0, y, 4.0);
    // Right moves forward in the text, so to the left inside the Hebrew word
    key(&mut ui, Key::Right, NONE);
    assert_eq!(ui.selection(), Some((f, 5, 5)));
    key(&mut ui, Key::Right, NONE);
    assert_eq!(ui.selection(), Some((f, 7, 7)));
    // Home and End: the ends of the line in text order
    key(&mut ui, Key::Home, NONE);
    assert_eq!(ui.selection(), Some((f, 0, 0)));
    key(&mut ui, Key::End, NONE);
    assert_eq!(ui.selection(), Some((f, 12, 12)));
    // select "b", the space and alef: the selection is drawn in two pieces
    key(&mut ui, Key::Home, NONE);
    key(&mut ui, Key::Right, NONE);
    for _ in 0..3 {
        key(&mut ui, Key::Right, SHIFT);
    }
    assert_eq!(ui.selected_text().as_deref(), Some("b א"));
    let mut pieces = Vec::new();
    crate::textfield::range_rects(&b, (1, 5), (f32::MIN, f32::MAX), None, |r| pieces.push(r));
    assert_eq!(pieces.len(), 2);
    assert!(pieces[0].x + pieces[0].width < pieces[1].x, "{pieces:?}");
    // typing replaces the selection
    ui.input(Input::Text("X".into()));
    assert_eq!(ui.get(f, "text").unwrap(), Value::String("aXבג cd".into()));
}

#[test]
fn a_right_to_left_field_starts_at_its_right_edge() {
    let mut ui = ui_with_hebrew();
    load(&mut ui, r#"<input id="f" dir="rtl" style="width: 300; height: 24; font-size: 16" text="אב"/>"#, (300.0, 24.0));
    let f = ui.find("f").unwrap();
    let c = ui.layout(f).unwrap().content;
    let b = ui.layout(f).unwrap().field.clone().unwrap();
    // the caret before the first letter is at the right edge of the content
    assert!((b.caret(0).0 - c.width).abs() < 1.0, "{} in {}", b.caret(0).0, c.width);
    assert!(b.caret(4).0 < b.caret(2).0 && b.caret(2).0 < b.caret(0).0);
    // a click right of the text is the start, left of it the end
    let y = c.y + c.height / 2.0;
    click_at(&mut ui, c.x + c.width - 1.0, y, 1.0);
    assert_eq!(ui.selection(), Some((f, 0, 0)));
    click_at(&mut ui, c.x + 5.0, y, 2.0);
    assert_eq!(ui.selection(), Some((f, 4, 4)));
}
