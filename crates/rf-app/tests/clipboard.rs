//! Copy, cut and paste with no app code: an `AppWindow` on the headless
//! backend, whose clipboard and primary selection are data inside the
//! backend (never the desktop's). Each key table (macOS; Windows and
//! Linux with the Insert keys and Super), each editable widget (input,
//! textarea, rich textarea, code editor), the primary selection and a
//! middle click, and a big paste.

use renderfi::{EditKeys, NodeId, Ui};
use rf_app::AppWindow;
use rf_platform as pf;
use rf_widgets::code;
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r#"<box style="flex-direction: column; gap: 8; padding: 8">
  <input id="in" style="width: 300; height: 24; font-size: 12"/>
  <textarea id="area" style="width: 300; height: 60; font-size: 12"/>
  <textarea id="rich" style="width: 300; height: 60; font-size: 12"/>
  <code-editor id="code" style="width: 400; height: 120"/>
</box>"#;

const W: u32 = 640;
const H: u32 = 400;

struct T {
    platform: pf::Platform,
    win: AppWindow,
    /// Another window of the app: it reads and sets the clipboard as a
    /// second app would.
    probe: pf::Window,
}

const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const CTRL: pf::Modifiers = pf::Modifiers { ctrl: true, ..NONE };
const SHIFT: pf::Modifiers = pf::Modifiers { shift: true, ..NONE };
const LOGO: pf::Modifiers = pf::Modifiers { logo: true, ..NONE };

impl T {
    fn new(keys: EditKeys) -> T {
        let mut platform = pf::Platform::headless();
        let mut ui = Ui::with_threads(1);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        ui.set_edit_keys(keys);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        let rich = ui.find("rich").unwrap();
        ui.set_rich_text(rich, true);
        let desc = pf::WindowDesc { width: W, height: H, ..Default::default() };
        let win = AppWindow::open(&mut platform, &desc, ui, None).unwrap();
        let probe = platform.create_window(&desc).unwrap();
        let mut t = T { platform, win, probe };
        t.turn(Vec::new());
        t
    }

    fn node(&self, id: &str) -> NodeId {
        self.win.ui.find(id).unwrap()
    }

    /// Give events to the window as the app's loop does, until the
    /// clipboard's answers are in.
    fn turn(&mut self, events: Vec<pf::Event>) {
        for e in events {
            self.platform.inject(e);
        }
        for _ in 0..3 {
            for e in self.platform.wait_events(Some(Duration::from_millis(1))) {
                self.win.event(&e);
            }
            self.win.ui.update(W as f32, H as f32);
            // (what `AppWindow::draw` does first: the app's own changes)
            self.win.clipboard.serve(&mut self.win.window, &mut self.win.ui);
        }
    }

    fn key(&mut self, key: &pf::Key, mods: pf::Modifiers) {
        let window = self.win.id();
        self.turn(vec![pf::Event::Key { window, key: key.clone(), pressed: true, repeat: false, mods }, pf::Event::Key { window, key: key.clone(), pressed: false, repeat: false, mods }]);
    }

    fn chord(&mut self, c: char, mods: pf::Modifiers) {
        self.key(&pf::Key::Char(c), mods);
    }

    fn button(&mut self, x: f32, y: f32, button: pf::MouseButton, pressed: bool) {
        let window = self.win.id();
        self.turn(vec![pf::Event::PointerMoved { window, x, y }, pf::Event::PointerButton { window, x, y, button, pressed, mods: NONE }]);
    }

    /// What the backend's clipboard (or primary selection) holds, read by
    /// the other window.
    fn clipboard(&mut self, selection: pf::Selection, mime: &str) -> Option<String> {
        self.probe.request_clipboard_data(selection, &[mime]);
        let probe = self.probe.id();
        let events = self.platform.wait_events(Some(Duration::from_millis(1)));
        events.into_iter().find_map(|e| match e {
            pf::Event::ClipboardData { window, data, .. } if window == probe => Some(data.and_then(|d| d.text())),
            _ => None,
        })?
    }

    fn copied(&mut self) -> Option<String> {
        self.clipboard(pf::Selection::Clipboard, pf::mime::TEXT)
    }

    /// Another app copies this.
    fn other_app_copies(&mut self, data: pf::MimeData) {
        self.probe.set_clipboard_data(pf::Selection::Clipboard, data);
    }

    fn text(&self, id: &str) -> String {
        self.win.ui.get(self.node(id), "text").unwrap().as_str().unwrap().to_string()
    }

    /// Edit field `id` with `text` and select `a..b`.
    fn field(&mut self, id: &str, text: &str, a: usize, b: usize) {
        let n = self.node(id);
        self.win.ui.set(n, "text", text).unwrap();
        self.win.ui.focus(Some(n));
        self.win.ui.select_text(n, a, b);
    }

    fn code(&mut self, text: &str, sels: &[(usize, usize)]) -> NodeId {
        let n = self.node("code");
        code::set_text(&mut self.win.ui, n, text);
        self.win.ui.focus(Some(n));
        code::set_selections(&mut self.win.ui, n, sels);
        n
    }

    fn code_text(&mut self) -> String {
        let n = self.node("code");
        code::text(&mut self.win.ui, n).unwrap()
    }
}

/// Copy, cut and paste in every editable widget with the keys `copy`,
/// `cut` and `paste` (key, modifiers).
fn every_widget(keys: EditKeys, copy: (pf::Key, pf::Modifiers), cut: (pf::Key, pf::Modifiers), paste: (pf::Key, pf::Modifiers)) {
    let mut t = T::new(keys);
    for id in ["in", "area", "rich"] {
        t.field(id, "hello world", 0, 5);
        t.key(&copy.0, copy.1);
        assert_eq!(t.copied().as_deref(), Some("hello"), "{keys:?} copy in {id}");
        t.field(id, "hello world", 6, 11);
        t.key(&cut.0, cut.1);
        assert_eq!(t.copied().as_deref(), Some("world"), "{keys:?} cut in {id}");
        assert_eq!(t.text(id), "hello ");
        t.other_app_copies(pf::MimeData::from_text("there"));
        t.key(&paste.0, paste.1);
        assert_eq!(t.text(id), "hello there", "{keys:?} paste in {id}");
    }
    // the code editor
    t.code("let a = 1;\n", &[(4, 5)]);
    t.key(&copy.0, copy.1);
    assert_eq!(t.copied().as_deref(), Some("a"), "{keys:?} copy in the code editor");
    t.code("let a = 1;\n", &[(8, 9)]);
    t.key(&cut.0, cut.1);
    assert_eq!(t.copied().as_deref(), Some("1"));
    assert_eq!(t.code_text(), "let a = ;\n");
    t.other_app_copies(pf::MimeData::from_text("42"));
    t.key(&paste.0, paste.1);
    assert_eq!(t.code_text(), "let a = 42;\n", "{keys:?} paste in the code editor");
}

#[test]
fn windows_and_linux_keys_in_every_widget() {
    let c = |ch| (pf::Key::Char(ch), CTRL);
    every_widget(EditKeys::Pc, c('c'), c('x'), c('v'));
}

#[test]
fn the_insert_keys_in_every_widget() {
    every_widget(EditKeys::Pc, (pf::Key::Insert, CTRL), (pf::Key::Delete, SHIFT), (pf::Key::Insert, SHIFT));
}

#[test]
fn mac_keys_in_every_widget() {
    let c = |ch| (pf::Key::Char(ch), LOGO);
    every_widget(EditKeys::Mac, c('c'), c('x'), c('v'));
}

#[test]
fn super_keys_and_omarchy() {
    let c = |ch| (pf::Key::Char(ch), LOGO);
    // Super+C, X, V passed on by the desktop
    every_widget(EditKeys::Pc, c('c'), c('x'), c('v'));
    // Omarchy sends Ctrl+C while Super is still held
    let mut t = T::new(EditKeys::Pc);
    t.field("in", "abc", 0, 2);
    t.chord('c', pf::Modifiers { ctrl: true, logo: true, ..NONE });
    assert_eq!(t.copied().as_deref(), Some("ab"));
    // the Mac table does not take Ctrl+C
    let mut t = T::new(EditKeys::Mac);
    t.field("in", "abc", 0, 2);
    t.chord('c', CTRL);
    assert_eq!(t.copied(), None);
}

#[test]
fn select_all_undo_and_redo() {
    for (keys, m) in [(EditKeys::Pc, CTRL), (EditKeys::Mac, LOGO)] {
        let mut t = T::new(keys);
        t.field("in", "abc", 3, 3);
        let window = t.win.id();
        t.turn(vec![pf::Event::Text { window, text: "d".into() }]);
        assert_eq!(t.text("in"), "abcd");
        t.chord('z', m);
        assert_eq!(t.text("in"), "abc");
        t.chord('z', pf::Modifiers { shift: true, ..m });
        assert_eq!(t.text("in"), "abcd");
        t.chord('a', m);
        t.chord('c', m);
        assert_eq!(t.copied().as_deref(), Some("abcd"));
        // the code editor
        t.code("x", &[(1, 1)]);
        t.turn(vec![pf::Event::Text { window, text: "y".into() }]);
        assert_eq!(t.code_text(), "xy");
        t.chord('z', m);
        assert_eq!(t.code_text(), "x");
        t.chord('y', m);
        assert_eq!(t.code_text(), "xy");
        t.chord('a', m);
        t.chord('c', m);
        assert_eq!(t.copied().as_deref(), Some("xy"));
    }
}

#[test]
fn the_code_editor_copies_and_pastes_one_line_per_caret() {
    let mut t = T::new(EditKeys::Pc);
    // three carets select three words
    let n = t.code("one = 1\ntwo = 2\nsix = 6\n", &[(0, 3), (8, 11), (16, 19)]);
    t.chord('c', CTRL);
    assert_eq!(t.copied().as_deref(), Some("one\ntwo\nsix"));
    // three carets at the line ends: each gets its line
    code::set_selections(&mut t.win.ui, n, &[(7, 7), (15, 15), (23, 23)]);
    t.chord('v', CTRL);
    assert_eq!(t.code_text(), "one = 1one\ntwo = 2two\nsix = 6six\n");
    // two carets and three lines: each caret gets all of it
    t.code("a\nb\n", &[(1, 1), (3, 3)]);
    t.other_app_copies(pf::MimeData::from_text("x\ny\nz"));
    t.chord('v', CTRL);
    assert_eq!(t.code_text(), "ax\ny\nz\nbx\ny\nz\n");
}

#[test]
fn rich_text_keeps_html() {
    let mut t = T::new(EditKeys::Pc);
    t.field("rich", "", 0, 0);
    t.other_app_copies(pf::MimeData::from_text("bold move").with_html("<b>bold</b> move"));
    t.chord('v', CTRL);
    let rich = t.node("rich");
    assert_eq!(t.win.ui.field_html(rich), "<b>bold</b> move");
    // copy gives the HTML next to the text
    t.win.ui.select_text(rich, 0, 9);
    t.chord('c', CTRL);
    assert_eq!(t.copied().as_deref(), Some("bold move"));
    assert_eq!(t.clipboard(pf::Selection::Clipboard, pf::mime::HTML).as_deref(), Some("<b>bold</b> move"));
    // a plain field takes only the text
    t.field("area", "", 0, 0);
    t.chord('v', CTRL);
    assert_eq!(t.text("area"), "bold move");
}

#[test]
fn primary_selection_and_middle_click_paste() {
    let mut t = T::new(EditKeys::Pc);
    t.field("in", "pick me", 0, 0);
    t.field("area", "", 0, 0);
    // select with the mouse in the input: the primary selection follows at the release
    let r = t.win.ui.layout(t.node("in")).unwrap().rect;
    let y = r.y + r.height / 2.0;
    t.button(r.x + 1.0, y, pf::MouseButton::Left, true);
    t.button(r.x + r.width - 2.0, y, pf::MouseButton::Left, false);
    assert_eq!(t.win.ui.selected_text().as_deref(), Some("pick me"));
    assert_eq!(t.clipboard(pf::Selection::Primary, pf::mime::TEXT).as_deref(), Some("pick me"));
    // the clipboard is not touched
    assert_eq!(t.copied(), None);
    // a middle click in the textarea pastes it there
    let a = t.win.ui.layout(t.node("area")).unwrap().rect;
    t.button(a.x + 4.0, a.y + 4.0, pf::MouseButton::Middle, true);
    t.button(a.x + 4.0, a.y + 4.0, pf::MouseButton::Middle, false);
    assert_eq!(t.text("area"), "pick me");
    // and in the code editor
    let c = t.win.ui.layout(t.node("code")).unwrap().content;
    t.code("", &[(0, 0)]);
    t.button(c.x + c.width - 60.0, c.y + 4.0, pf::MouseButton::Middle, true);
    t.button(c.x + c.width - 60.0, c.y + 4.0, pf::MouseButton::Middle, false);
    assert_eq!(t.code_text(), "pick me");
    // selecting in the code editor sets the primary selection too
    let n = t.node("code");
    code::set_selections(&mut t.win.ui, n, &[(0, 4)]);
    t.turn(Vec::new());
    assert_eq!(t.clipboard(pf::Selection::Primary, pf::mime::TEXT).as_deref(), Some("pick"));
}

#[test]
fn an_app_can_keep_the_keys() {
    let mut t = T::new(EditKeys::Pc);
    t.win.ui.set_clipboard_keys(false);
    t.field("in", "keep", 0, 4);
    t.chord('c', CTRL);
    t.chord('x', CTRL);
    assert_eq!(t.copied(), None);
    assert_eq!(t.text("in"), "keep");
    t.code("keep", &[(0, 4)]);
    t.chord('c', CTRL);
    assert_eq!(t.copied(), None, "the editor only sends its event");
}

#[test]
fn a_big_paste_stays_fast() {
    let mut t = T::new(EditKeys::Pc);
    let big: String = (0..40_000).map(|i| format!("line {i} with some words in it\n")).collect();
    assert!(big.len() > 1_000_000);
    t.other_app_copies(pf::MimeData::from_text(&big));
    t.field("area", "", 0, 0);
    let start = Instant::now();
    t.chord('v', CTRL);
    let n = t.node("area");
    t.win.ui.sync_field_text();
    assert_eq!(t.win.ui.get(n, "text").unwrap().as_str().map(str::len), Some(big.len()));
    t.code("", &[(0, 0)]);
    t.chord('v', CTRL);
    assert_eq!(t.code_text().len(), big.len());
    // (generous: a debug build and a busy machine)
    assert!(start.elapsed() < Duration::from_secs(20), "pasting took {:?}", start.elapsed());
}
