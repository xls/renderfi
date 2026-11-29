//! The showcase's editors draw their popups: the completion list is in
//! the picture (CPU renderer), not only in the editor's state. Through
//! the same input and frame calls the window uses.

use renderfi::{Action, Input, Key, NodeId, Ui};
use rf_testkit::{Driver, TestApp, css};
use rf_widgets::code;
use rf_widgets::skin::Scheme;
use showcase::Showcase;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

fn open_demo(id: &str) -> (TestApp<App>, NodeId, NodeId) {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    let i = showcase::demos::find(id).unwrap_or_else(|| panic!("no demo {id}"));
    t.app.0.open(&mut t.ui, i);
    t.frame();
    let (sheet, page) = (t.ui.find("css-editor").unwrap(), t.ui.find("markup-editor").unwrap());
    (t, sheet, page)
}

/// The pixels of the window that differ between two pictures, and the box around them.
fn diff(a: &rf_render::Surface, b: &rf_render::Surface) -> (usize, (u32, u32, u32, u32)) {
    let (pa, sa) = a.pixels();
    let (pb, _) = b.pixels();
    let (mut n, mut bx) = (0, (u32::MAX, u32::MAX, 0, 0));
    for y in 0..a.height() {
        for x in 0..a.width() {
            let i = (y * sa + x) as usize;
            if pa[i] != pb[i] {
                n += 1;
                bx = (bx.0.min(x), bx.1.min(y), bx.2.max(x), bx.3.max(y));
            }
        }
    }
    (n, bx)
}

#[test]
fn the_completion_list_is_drawn() {
    let (mut t, sheet, _) = open_demo("transitions/color");
    t.click(css("#css-editor"));
    t.press("Ctrl+End");
    t.type_text("\n.x {\n");
    t.frame();
    let before = t.screenshot();
    t.type_text("wid");
    t.frame();
    assert!(!code::popups(&mut t.ui, sheet).completions.is_empty(), "a list in the state");
    let with_list = t.screenshot();
    let (n, bx) = diff(&before, &with_list);
    // three letters change a few hundred pixels; a list of ten rows many thousands
    assert!(n > 5000 && bx.3 - bx.1 > 60, "the list is not drawn: {n} pixels changed in {bx:?}");
    t.key(Key::Escape);
}
