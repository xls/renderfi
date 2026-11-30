//! The code app in its real window loop (`rf_app::turn` on the headless
//! platform): typing a word start opens the completion list, as nodes in
//! the top layer. (The app once made no `Widgets`, and the editor's popups
//! are nodes that only a running `Widgets` makes: the list never showed.)
//! A picture goes to out/code-completion.png.

use rf_app::{App as _, Flow};
use rf_platform as pf;
use rf_widgets::{Widgets, code as editor};
use std::time::Duration;
use renderfi::time::Instant;

const DISPLAY: Duration = Duration::from_micros(16667);
const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

struct T {
    platform: pf::Platform,
    app: code::App,
}

impl T {
    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    /// Turns until `done` holds (files load on a thread: real time).
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut code::App) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(&mut self.app) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            self.turns(1);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn send(&mut self, events: impl IntoIterator<Item = pf::Event>) {
        for e in events {
            self.platform.inject(e);
        }
        self.turns(3);
    }

    fn key(&mut self, key: pf::Key, text: Option<&str>) {
        let window = self.app.window().id();
        let k = |pressed| pf::Event::Key { window, key: key.clone(), pressed, repeat: false, mods: NONE };
        let mut events = vec![k(true)];
        events.extend(text.map(|t| pf::Event::Text { window, text: t.into() }));
        events.push(k(false));
        self.send(events);
    }
}

#[test]
fn typing_a_word_start_opens_the_completion_list() {
    let mut platform = pf::Platform::headless();
    platform.set_virtual_clock(DISPLAY);
    let mut app = code::App::new(None);
    app.init(&mut platform).expect("a headless window");
    let mut t = T { platform, app };
    t.until("main.rs", |a| a.demo().is_loaded("project/src/main.rs"));
    t.turns(5);
    let ed = t.app.demo().editor().expect("an open tab");
    assert!(Widgets::running(&t.app.window().ui), "the code app runs the widgets");

    // a click in the text gives the editor the focus
    let r = t.app.window().ui.screen_rect(ed).unwrap();
    let window = t.app.window().id();
    let (x, y) = (r.x + r.width / 2.0, r.y + 40.0);
    let press = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE };
    t.send([pf::Event::PointerMoved { window, x, y }, press(true), press(false)]);
    assert_eq!(t.app.window().ui.focused(), Some(ed), "the editor has the focus");

    // a new line, then the start of a word of the file
    t.key(pf::Key::End, None);
    t.key(pf::Key::Enter, None);
    for c in ["s", "p"] {
        t.key(pf::Key::Char(c.chars().next().unwrap()), Some(c));
    }
    t.turns(5);

    let ui = &mut t.app.window().ui;
    assert!(editor::completion_open(ui, ed), "the editor has a completion list");
    let labels = editor::popups(ui, ed).completions;
    assert!(labels.iter().any(|l| l == "spawn"), "the list has spawn: {labels:?}");
    // the list is on screen: a popup node in the top layer with rows
    let nodes = Widgets::with(ui, |w, _| w.overlays_of(ed)).expect("widgets in the UI");
    assert!(!nodes.is_empty(), "no popup node for the completion list");
    let list = nodes[0];
    let rect = ui.screen_rect(list).expect("the list has a layout");
    assert!(rect.width > 100.0 && rect.height > 20.0, "the list is too small: {rect:?}");
    let rows = ui.select("native-popup.completion native-popup-row").unwrap();
    assert!(rows.len() >= 2, "rows: {}", rows.len());
    assert!(ui.take_warnings().iter().all(|w| !w.contains("code-editor")), "no warning about missing widgets");

    let (w, h) = (1200, 760);
    std::fs::create_dir_all("../../out").ok();
    let _ = ui.render(w, h, 1.0).save(std::path::Path::new("../../out/code-completion.png"));
}

/// Without a running `Widgets` the popups cannot show: the editor says so.
#[test]
fn an_editor_without_widgets_warns() {
    let mut ui = renderfi::Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    let root = ui.load_markup(r#"<box><code-editor id="ed" text="let a = 1;" style="width: 300; height: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let ed = ui.find("ed").unwrap();
    let list = editor::Completions { items: vec![editor::CompletionItem::new("alpha", editor::CompletionKind::Variable)], start: 0, end: None };
    editor::set_completions(&mut ui, ed, Some(list));
    assert_eq!(ui.take_warnings(), vec![editor::POPUPS_NEED_WIDGETS.to_string()]);
}
