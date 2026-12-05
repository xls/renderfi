//! Typing in the showcase's real window loop (`rf_app::turn` on the
//! headless platform): the events come as a backend sends them (a key
//! press, then the typed text; an input method's pre-edit, then its
//! commit), and the input method is on only while the focus takes text.
//! (A focused `contenteditable` node once got no typed text: the loop
//! passed text and turned the input method on only for text fields.)
use renderfi::NodeId;
use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(16667);
const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn open(demo: &str) -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.turns(10);
        let demo = showcase::demos::find(demo).unwrap();
        let stage = &mut t.app.window().ui;
        stage.show.open(&mut stage.ui, demo);
        t.turns(30);
        t
    }

    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    fn send(&mut self, events: impl IntoIterator<Item = pf::Event>) {
        for e in events {
            self.platform.inject(e);
        }
        self.turns(3);
    }

    fn window(&mut self) -> pf::WindowId {
        self.app.window().id()
    }

    fn click(&mut self, node: NodeId) {
        let r = self.app.window().ui.ui.screen_rect(node).unwrap();
        let (x, y) = (r.x + r.width - 4.0, r.y + r.height - 4.0);
        let window = self.window();
        let press = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE };
        self.send([pf::Event::PointerMoved { window, x, y }, press(true), press(false)]);
    }

    /// A letter as the backends send it: the key press, the typed text,
    /// the key release.
    fn type_char(&mut self, c: char) {
        let window = self.window();
        let key = |pressed| pf::Event::Key { window, key: pf::Key::Char(c), pressed, repeat: false, mods: NONE };
        self.send([key(true), pf::Event::Text { window, text: c.to_string() }, key(false)]);
    }

    /// An input method composes `pre`, then commits `text` (in its place).
    fn ime(&mut self, pre: &str, text: &str) {
        self.compose(pre);
        let window = self.window();
        self.send([pf::Event::Text { window, text: text.into() }]);
    }

    /// An input method composes `pre` (no commit yet).
    fn compose(&mut self, pre: &str) {
        let window = self.window();
        self.send([pf::Event::ImePreedit { window, text: pre.into(), cursor: Some((pre.len(), pre.len())) }]);
    }

    fn ime_state(&mut self) -> pf::ImeState {
        self.app.window().window.ime_state().unwrap()
    }

    fn ime_area(&mut self) -> Option<renderfi::Rect> {
        self.app.window().ui.ui.ime_area()
    }
}

#[test]
fn typing_goes_into_the_rich_text_demo() {
    let mut t = T::open("input/rich-text");
    assert!(!t.ime_state().allowed, "no input method while nothing takes text");
    let doc = t.app.window().ui.ui.find("rich-doc").unwrap();
    let before = t.app.window().ui.ui.editable_text(doc).unwrap();
    // a click into the last block puts the caret at its end
    t.click(doc);
    assert_eq!(t.app.window().ui.ui.focused(), Some(doc), "a click focuses the editable box");
    assert!(t.app.window().ui.ui.takes_text());
    assert!(t.ime_state().allowed, "the input method is on in the editable box");
    for c in " Hi!".chars() {
        t.type_char(c);
    }
    let after = t.app.window().ui.ui.editable_text(doc).unwrap();
    assert!(after.ends_with("changed. Hi!"), "typed text is in the content: {after:?}");
    assert_eq!(after.len(), before.len() + 4);
    // the candidate window sits at the caret
    let area = t.ime_area().expect("an IME area at the caret");
    let (x, y, w, h) = t.ime_state().cursor_area.expect("the window got the IME area");
    assert_eq!((x, y, w, h), (area.x, area.y, area.width, area.height));
    let r = t.app.window().ui.ui.screen_rect(doc).unwrap();
    assert!(area.x > r.x && area.x < r.x + r.width && area.y > r.y && area.y < r.y + r.height, "{area:?} in {r:?}");
    // an input method composes, then commits
    t.ime("ni", "你");
    let after = t.app.window().ui.ui.editable_text(doc).unwrap();
    assert!(after.ends_with("Hi!你"), "the commit is in the content: {after:?}");
    let moved = t.ime_area().unwrap();
    assert!(moved.x > area.x, "the IME area follows the caret: {moved:?} after {area:?}");
    // Enter makes a new block, Backspace deletes
    let window = t.window();
    let key = |k: pf::Key, pressed| pf::Event::Key { window, key: k, pressed, repeat: false, mods: NONE };
    t.send([key(pf::Key::Enter, true), key(pf::Key::Enter, false)]);
    t.type_char('x');
    t.type_char('y');
    t.send([key(pf::Key::Backspace, true), key(pf::Key::Backspace, false)]);
    let after = t.app.window().ui.ui.editable_text(doc).unwrap();
    assert!(after.ends_with("Hi!你\nx"), "Enter and Backspace: {after:?}");
    // the status line saw the input actions
    let status = t.app.window().ui.ui.find("rich-status").unwrap();
    let said = t.app.window().ui.ui.get(status, "text").unwrap();
    assert!(said.as_str().unwrap().starts_with("input:"), "{said:?}");
    // the focus leaves: the input method goes off
    t.app.window().ui.ui.focus(None);
    t.app.window().force = true;
    t.turns(2);
    assert!(!t.ime_state().allowed);
}

#[test]
fn typing_goes_into_a_plain_field() {
    let mut t = T::open("input/keyboard");
    let field = t.app.window().ui.ui.select("input.field").unwrap()[0];
    t.click(field);
    assert_eq!(t.app.window().ui.ui.editing(), Some(field));
    assert!(t.ime_state().allowed);
    for c in "ab".chars() {
        t.type_char(c);
    }
    t.ime("ka", "か");
    let text = t.app.window().ui.ui.get(field, "text").unwrap();
    assert_eq!(text.as_str(), Some("abか"));
    let area = t.ime_area().unwrap();
    let (x, y, _, _) = t.ime_state().cursor_area.unwrap();
    assert_eq!((x, y), (area.x, area.y));
}

/// Gap 614 of the Litty port, in the window loop: the word an input
/// method still composes is the field's text, and a press on a button
/// keeps it and tells the input method to drop its own (Android's keyboard
/// would else commit it again, or lose it).
#[test]
fn a_press_elsewhere_keeps_the_composition() {
    let mut t = T::open("input/keyboard");
    let ui = &t.app.window().ui.ui;
    let (field, button) = (ui.select("input.field").unwrap()[0], ui.select("button.try").unwrap()[0]);
    t.click(field);
    t.compose("Hel");
    t.compose("Hello");
    let text = |t: &mut T| t.app.window().ui.ui.get(field, "text").unwrap().as_str().unwrap_or("").to_string();
    assert_eq!(text(&mut t), "Hello", "the composition is the field's text");
    assert_eq!(t.ime_state().resets, 0);
    t.click(button);
    assert_eq!(t.app.window().ui.ui.editing(), None);
    assert_eq!(text(&mut t), "Hello", "kept");
    assert_eq!(t.ime_state().resets, 1, "the input method drops its composition");
    assert!(!t.ime_state().allowed);
    // what an input method may still send changes nothing
    let window = t.window();
    t.send([pf::Event::ImeFinish { window }, pf::Event::ImePreedit { window, text: String::new(), cursor: None }]);
    assert_eq!(text(&mut t), "Hello");
    // Android's keyboard finishes a composition itself: the text stays
    t.click(field);
    let window = t.window();
    let end = pf::Event::Key { window, key: pf::Key::End, pressed: true, repeat: false, mods: NONE };
    t.send([end]);
    t.compose(" w");
    t.send([pf::Event::ImeFinish { window }]);
    t.type_char('!');
    assert_eq!(text(&mut t), "Hello w!");
    assert_eq!(t.ime_state().resets, 1, "the input method ended it itself: no reset");
}

#[test]
fn the_rich_text_demo_colors_and_sizes_the_selection() {
    let mut t = T::open("input/rich-text");
    let ui = &t.app.window().ui.ui;
    let (doc, picker, size, clear) = (ui.find("rich-doc").unwrap(), ui.find("rt-color").unwrap(), ui.find("rt-size").unwrap(), ui.find("rt-clear").unwrap());
    t.click(doc);
    // Ctrl+A selects all
    let window = t.window();
    let ctrl = pf::Modifiers { ctrl: true, ..NONE };
    let key = |pressed| pf::Event::Key { window, key: pf::Key::Char('a'), pressed, repeat: false, mods: ctrl };
    t.send([key(true), key(false)]);
    // the picker and the select send their change, as after a pick
    let change = |name: &str, node| renderfi::Action { name: name.into(), event: "change", node, target: node, ..Default::default() };
    let stage = &mut t.app.window().ui;
    rf_widgets::color::set_value(&mut stage.ui, picker, 0xFF12_3456).unwrap();
    stage.show.take(&mut stage.ui, vec![change("rich.color", picker)]);
    rf_widgets::select::set_value(&mut stage.ui, size, "20px").unwrap();
    stage.show.take(&mut stage.ui, vec![change("rich.size", size)]);
    t.turns(3);
    let ui = &t.app.window().ui.ui;
    let m = ui.editable_markup(doc).unwrap();
    assert!(m.contains("<span style=\"color: #123456; font-size: 20px\">Release notes</span>"), "{m}");
    let f = ui.text_format(Some(doc)).unwrap();
    assert_eq!((f.marks.color, f.marks.font_size), (Some(0xFF12_3456), Some(2000)));
    assert_eq!(ui.focused(), Some(doc), "the editor has the focus again after the size");
    assert_eq!(rf_widgets::select::value(ui, size), "20px", "the select shows the size of the selection");
    // Clear takes the styles away again
    t.click(clear);
    let m = t.app.window().ui.ui.editable_markup(doc).unwrap();
    assert!(!m.contains("color:") && !m.contains("<strong>"), "{m}");
}

/// The field-sizing demo, as a user reported it: the message box (a
/// textarea with `field-sizing: content`) gets a line taller for each
/// Enter, a line shorter for each deleted line, and stops at its
/// max-height.
#[test]
fn the_message_box_grows_with_its_lines() {
    let mut t = T::open("layout/field-sizing");
    let ui = &t.app.window().ui.ui;
    let msg = ui.select("textarea.message").unwrap()[0];
    let h0 = ui.screen_rect(msg).unwrap().height;
    t.click(msg);
    assert_eq!(t.app.window().ui.ui.editing(), Some(msg));
    let window = t.window();
    let key = |k: pf::Key, pressed| pf::Event::Key { window, key: k, pressed, repeat: false, mods: NONE };
    let mut heights = vec![h0];
    for _ in 0..3 {
        t.send([key(pf::Key::Enter, true), key(pf::Key::Enter, false)]);
        t.type_char('x');
        heights.push(t.app.window().ui.ui.screen_rect(msg).unwrap().height);
    }
    let text = t.app.window().ui.ui.get(msg, "text").unwrap();
    assert_eq!(text.as_str().unwrap().lines().count(), 5, "{text:?}");
    let line = heights[1] - heights[0];
    assert!(line > 15.0, "a line taller after Enter: {heights:?}");
    for w in heights.windows(2) {
        assert!((w[1] - w[0] - line).abs() < 1.0, "one line per Enter: {heights:?}");
    }
    // max-height: 8lh, then the text scrolls
    for _ in 0..6 {
        t.send([key(pf::Key::Enter, true), key(pf::Key::Enter, false)]);
        t.type_char('x');
    }
    let top = t.app.window().ui.ui.screen_rect(msg).unwrap().height;
    assert!(top > heights[3] + 2.0 * line && top < heights[0] + 6.0 * line + 1.0, "eight lines at most: {top} {heights:?}");
    t.send([key(pf::Key::Enter, true), key(pf::Key::Enter, false)]);
    assert_eq!(t.app.window().ui.ui.screen_rect(msg).unwrap().height, top, "no taller than max-height");
    assert!(t.app.window().ui.ui.scroll_offset(msg).1 > 0.0, "the text scrolls to the caret");
    // deleted lines: shorter again (an empty last line, then six lines)
    for _ in 0..13 {
        t.send([key(pf::Key::Backspace, true), key(pf::Key::Backspace, false)]);
    }
    let h = t.app.window().ui.ui.screen_rect(msg).unwrap().height;
    assert!((h - heights[3]).abs() < 1.0, "back to five lines: {h} {heights:?}");
}
