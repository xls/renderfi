//! Tests of what the engine does for every native widget, so no widget
//! writes it again: no input for a disabled or inert widget, the focus
//! rules, the edit keys, selection by `user-select`, copy, the cursor and
//! drops.

use super::*;
use crate::{EditCommand, Kind, Ui, atoms};
use rf_render::Cmd;
use std::sync::Mutex;

type Log = Arc<Mutex<Vec<String>>>;

/// What a test widget offers for selection.
#[derive(Clone, Copy, PartialEq)]
enum Offer {
    Nothing,
    Whole,
    Text,
    Own,
}

/// A widget that writes down what it gets and does nothing itself: no
/// focus on a press, no key table, no selection code.
struct Plain {
    log: Log,
    offer: Offer,
    /// Use the commands it gets (else they are left to the engine).
    commands: bool,
    /// Ask for the focus on every press, as a widget that ignores the rules would.
    grabs: bool,
}

const TEXT: &str = "0123456789";
/// The width of one character of a `Plain` widget with text.
const CELL: f32 = 10.0;

impl Plain {
    fn say(&self, s: impl Into<String>) {
        self.log.lock().unwrap().push(s.into());
    }
}

impl NativeWidget for Plain {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(TEXT.len() as f32 * CELL, 20.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        self.say(format!("paint focused={} visible={} disabled={}", cx.is_focused(), cx.focus_visible(), cx.is_disabled()));
        p.rect(Rect::new(0.0, 0.0, s.width, 2.0), 0xFF20_3040);
        if cx.focus_ring(p, Rect::new(0.0, 0.0, s.width, s.height), 0.0) {
            self.say("ring");
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        match e {
            Event::PointerDown { .. } => {
                self.say("down");
                if self.grabs {
                    cx.focus();
                }
            }
            Event::PointerMove { .. } => self.say("move"),
            Event::PointerUp { .. } => self.say("up"),
            Event::Wheel { .. } => self.say("wheel"),
            Event::Key { key, pressed: true, .. } => self.say(format!("key {key:?}")),
            Event::Text(t) => self.say(format!("text {t}")),
            Event::FocusIn => self.say("focus-in"),
            Event::FocusOut => self.say("focus-out"),
            Event::DropOver { x, .. } => self.say(format!("drop-over {x}")),
            Event::DropLeave => self.say("drop-leave"),
            Event::Drop { x, mime, data, .. } => self.say(format!("drop {x} {mime} {}", String::from_utf8_lossy(data))),
            _ => {}
        }
        Handled::No
    }

    fn command(&mut self, _cx: &mut WidgetCx, command: EditCommand) -> Handled {
        self.say(format!("command {}", command.name()));
        if self.commands { Handled::Yes } else { Handled::No }
    }

    fn selectable(&self) -> Selectable<'_> {
        match self.offer {
            Offer::Nothing => Selectable::None,
            Offer::Whole => Selectable::Whole,
            Offer::Text => Selectable::Text(TEXT.into()),
            Offer::Own => Selectable::Own,
        }
    }

    fn select_at(&self, _cx: &WidgetCx, x: f32, _y: f32) -> usize {
        (x / CELL).round().clamp(0.0, TEXT.len() as f32) as usize
    }

    fn select_rects(&self, _cx: &WidgetCx, start: usize, end: usize) -> Vec<Rect> {
        vec![Rect::new(start as f32 * CELL, 0.0, (end - start) as f32 * CELL, 20.0)]
    }

    fn copy(&self, _cx: &WidgetCx, range: std::ops::Range<usize>) -> Option<Clip> {
        match self.offer {
            Offer::Whole => Some(Clip { text: "whole".into(), html: Some("<b>whole</b>".into()) }),
            Offer::Own => Some(Clip { text: "own".into(), html: None }),
            Offer::Text => TEXT.get(range).map(|t| Clip { text: t.into(), html: None }),
            Offer::Nothing => None,
        }
    }
}

struct Setup {
    ui: Ui,
    log: Log,
}

impl Setup {
    /// A UI with the types `plain` (nothing to select), `whole`, `texty`
    /// and `own`, all focusable, and `grabby`: not focusable by its type,
    /// but it asks for the focus on a press.
    fn new(markup: &str) -> Setup {
        let mut ui = Ui::with_threads(1);
        let log: Log = Default::default();
        for (name, offer, grabs) in [("plain", Offer::Nothing, false), ("whole", Offer::Whole, false), ("texty", Offer::Text, false), ("own", Offer::Own, false), ("grabby", Offer::Nothing, true)] {
            let l = log.clone();
            let defaults: &[(&str, Value)] = if grabs { &[] } else { &[("focusable", Value::Bool(true))] };
            ui.register_native(name, "box", vec![prop("commands", Kind::Bool, false)], defaults, move |cx| Box::new(Plain { log: l.clone(), offer, commands: cx.prop_bool("commands"), grabs })).unwrap();
        }
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        ui.display_list();
        log.lock().unwrap().clear();
        Setup { ui, log }
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    /// What the widgets got, without the paints.
    fn events(&self) -> Vec<String> {
        self.take().into_iter().filter(|l| !l.starts_with("paint") && l != "ring").collect()
    }

    fn node(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap()
    }

    /// The window point at `frac` of the width of a node's content box.
    fn at(&self, id: &str, frac: f32) -> (f32, f32) {
        let c = self.ui.layout(self.node(id)).unwrap().content;
        (c.x + c.width * frac, c.y + c.height * 0.5)
    }

    fn press(&mut self, id: &str, frac: f32) -> Vec<Action> {
        let (x, y) = self.at(id, frac);
        self.ui.input(Input::PointerMove { x, y });
        let mut a = self.ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        a.extend(self.ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
        a
    }

    fn drag(&mut self, from: (&str, f32), to: (&str, f32)) {
        let (a, b) = (self.at(from.0, from.1), self.at(to.0, to.1));
        self.ui.input(Input::PointerDown { x: a.0, y: a.1, button: PointerButton::Primary, mods: Modifiers::default() });
        self.ui.input(Input::PointerMove { x: (a.0 + b.0) / 2.0, y: (a.1 + b.1) / 2.0 });
        self.ui.input(Input::PointerMove { x: b.0, y: b.1 });
        self.ui.input(Input::PointerUp { x: b.0, y: b.1, button: PointerButton::Primary });
    }

    fn key(&mut self, key: Key, mods: Modifiers) -> Vec<Action> {
        self.ui.input(Input::Key { key, pressed: true, mods })
    }

    fn frame(&mut self) {
        self.ui.update(400.0, 300.0);
        self.ui.display_list();
    }

    /// The texts put on the clipboard since the last call.
    fn copied(&mut self) -> Vec<Clip> {
        self.ui.take_clipboard_requests().into_iter().filter_map(|r| if let ClipboardRequest::Set { primary: false, clip } = r { Some(clip) } else { None }).collect()
    }
}

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };

fn page(body: &str) -> String {
    format!(r#"<box id="root" style="flex-direction: column; align-items: flex-start; padding: 10; gap: 10">{body}</box>"#)
}

#[test]
fn a_disabled_or_inert_widget_gets_no_input() {
    for (what, markup) in [
        ("disabled", r#"<plain id="p" disabled="true"/>"#),
        ("below a disabled node", r#"<box disabled="true"><plain id="p"/></box>"#),
        ("inert", r#"<box inert="true"><plain id="p"/></box>"#),
    ] {
        let mut s = Setup::new(&page(markup));
        let p = s.node("p");
        s.press("p", 0.5);
        let (x, y) = s.at("p", 0.5);
        s.ui.input(Input::Wheel { dx: 0.0, dy: 30.0 });
        assert_eq!(s.events(), Vec::<String>::new(), "{what}: the pointer and the wheel");
        assert_ne!(s.ui.focused(), Some(p), "{what}: a press gives no focus");
        // the focus from code (an app that calls `focus`): still no keys
        s.ui.focus(Some(p));
        s.take();
        s.key(Key::Char('a'), Modifiers::default());
        s.key(Key::Char('c'), CTRL);
        s.ui.input(Input::Text("x".into()));
        s.ui.edit_command(EditCommand::Copy);
        s.ui.paste(Some("pasted"), None);
        assert_eq!(s.events(), Vec::<String>::new(), "{what}: keys, text, commands and paste");
        assert!(!s.ui.access_action(p, 1, "click"), "{what}: no action of a screen reader");
        // a drop
        s.ui.set(p, "on-drop", "dropped").unwrap();
        s.ui.input(Input::DropEnter { x, y, mimes: vec!["text/plain".into()] });
        assert_eq!(s.events(), Vec::<String>::new(), "{what}: drops");
        // the widget knows it for its picture
        s.ui.with_native::<Plain, _>(p, |_, cx| assert!(cx.is_disabled(), "{what}"));
    }
    // enabled again: input comes
    let mut s = Setup::new(&page(r#"<plain id="p" disabled="true"/>"#));
    let p = s.node("p");
    s.ui.set(p, "disabled", false).unwrap();
    s.frame();
    s.take();
    s.press("p", 0.5);
    assert!(s.events().contains(&"down".to_string()));
    assert!(s.take().is_empty());
    s.frame();
    assert!(s.take().iter().any(|l| l.contains("disabled=false")), "painted again when the state changed");
}

#[test]
fn a_widget_outside_the_modal_gets_no_keys() {
    let mut s = Setup::new(&page(r#"<plain id="p"/><box id="m" modal="false" style="width: 50; height: 20"><plain id="q"/></box>"#));
    let p = s.node("p");
    s.ui.focus(Some(p));
    s.take();
    s.key(Key::Char('a'), Modifiers::default());
    assert_eq!(s.events(), ["key Char('a')"]);
    let m = s.node("m");
    s.ui.set(m, "modal", true).unwrap();
    s.frame();
    s.take();
    // (the scope moved the focus into the modal; put it back as code could)
    s.ui.focus(Some(p));
    s.take();
    s.key(Key::Char('b'), Modifiers::default());
    assert!(!s.events().iter().any(|l| l.starts_with("key")), "outside the open modal");
}

#[test]
fn the_engine_gives_the_focus_and_shows_it() {
    let mut s = Setup::new(&page(r#"<plain id="a"/><plain id="b"/><plain id="off" focusable="false"/><grabby id="g"/><grabby id="dead" disabled="true"/>"#));
    let (a, b, g) = (s.node("a"), s.node("b"), s.node("g"));
    // a press focuses a widget that Tab stops at; the widget asked for nothing
    s.press("a", 0.5);
    assert_eq!(s.ui.focused(), Some(a));
    let got = s.events();
    assert!(got.contains(&"focus-in".to_string()) && got.contains(&"down".to_string()), "{got:?}");
    // it is painted again by itself, and the focus of a press does not show
    s.frame();
    let paints = s.take();
    assert_eq!(paints, ["paint focused=true visible=false disabled=false"], "one paint for the new focus, no ring");
    // Tab: the next widget, and now the focus shows: the ring is drawn
    s.key(Key::Tab, Modifiers::default());
    assert_eq!(s.ui.focused(), Some(b));
    s.frame();
    let paints = s.take();
    assert!(paints.contains(&"paint focused=false visible=false disabled=false".to_string()), "the old one is painted again: {paints:?}");
    assert!(paints.contains(&"paint focused=true visible=true disabled=false".to_string()) && paints.contains(&"ring".to_string()), "{paints:?}");
    // Tab skips `focusable: false`, and stops at no widget that is not focusable
    assert_eq!(s.ui.focus_order(None), [a, b]);
    // a widget may ask for the focus (a canvas that takes keys after a press)
    s.press("g", 0.5);
    assert_eq!(s.ui.focused(), Some(g));
    // but not one that takes no input
    let dead = s.node("dead");
    s.ui.with_native::<Plain, _>(dead, |_, cx| cx.focus());
    assert_eq!(s.ui.focused(), Some(g), "focus() of a disabled widget is refused");
}

#[test]
fn the_edit_keys_come_as_commands() {
    // a widget with command code gets every edit key as a command, not as a key
    let mut s = Setup::new(&page(r#"<own id="w" commands="true"/><own id="lazy"/><plain id="p"/>"#));
    s.press("w", 0.5);
    s.take();
    s.key(Key::Char('c'), CTRL);
    s.key(Key::Insert, CTRL);
    s.key(Key::Char('z'), CTRL);
    s.key(Key::Char('a'), CTRL);
    assert_eq!(s.events(), ["command copy", "command copy", "command undo", "command select-all"]);
    // the Mac table: the same widget, no code of its own for it
    s.ui.set_edit_keys(crate::EditKeys::Mac);
    s.key(Key::Char('v'), Modifiers { logo: true, ..Modifiers::default() });
    assert_eq!(s.events(), ["command paste"]);
    s.ui.set_edit_keys(crate::EditKeys::Pc);
    // a widget without command code: the engine copies what it gives, and
    // the other keys come as keys
    s.press("lazy", 0.5);
    s.take();
    s.copied();
    s.key(Key::Char('c'), CTRL);
    assert_eq!(s.events(), ["command copy"]);
    assert_eq!(s.copied(), [Clip { text: "own".into(), html: None }]);
    s.key(Key::Char('z'), CTRL);
    assert_eq!(s.events(), ["command undo", "key Char('z')"]);
    // the edit menu and screen readers: the same path
    s.ui.edit_command(EditCommand::Copy);
    assert_eq!(s.copied().len(), 1);
    assert_eq!(s.ui.selected_text().as_deref(), Some("own"), "the selection of the UI is the widget's");
    // the app serves the clipboard keys itself: the key copies nothing
    s.ui.set_clipboard_keys(false);
    s.take();
    s.key(Key::Char('c'), CTRL);
    assert_eq!(s.copied(), []);
    assert_eq!(s.events(), ["command copy", "key Char('c')"]);
    // a widget with nothing to copy
    s.ui.set_clipboard_keys(true);
    s.press("p", 0.5);
    s.take();
    s.key(Key::Char('c'), CTRL);
    assert_eq!(s.copied(), []);
}

#[test]
fn user_select_decides_for_a_widget_selected_as_a_whole() {
    let body = r#"<text id="t1">before</text><whole id="w"/><text id="t2">after</text>"#;
    // nothing set: selection is opt-in, a press selects nothing
    let mut s = Setup::new(&page(body));
    let w = s.node("w");
    s.press("w", 0.5);
    assert!(s.ui.text_selection().is_empty(), "auto at the top is none");
    assert_eq!(s.ui.selected_text(), None);
    let (x, y) = s.at("w", 0.5);
    assert_eq!(s.ui.selectable_text_at(x, y), None);
    // `user-select: none` on the widget, `text` above it
    let mut s = Setup::new(&page(&format!(r#"<style>#root {{ user-select: text }} #w {{ user-select: none }}</style>{body}"#)));
    s.press("w", 0.5);
    assert!(s.ui.text_selection().is_empty(), "none on the widget");
    // text: a press selects the whole widget; the engine paints the selection
    let mut s = Setup::new(&page(&format!(r#"<style>#root {{ user-select: text }} whole::selection {{ background-color: #ff0000 }}</style>{body}"#)));
    let w2 = s.node("w");
    s.ui.display_list();
    let red = |ui: &mut Ui| ui.display_list().cmds.iter().filter(|c| matches!(c, Cmd::Rect { fill: rf_render::Fill::Solid(0xFFFF_0000), .. })).count();
    assert_eq!(red(&mut s.ui), 0);
    s.press("w", 0.2);
    assert_eq!(s.ui.text_selection(), [(w2, 0, 1)]);
    assert_eq!(red(&mut s.ui), 1, "the selection is painted by the engine");
    assert_eq!(s.ui.focused(), Some(w2), "(the type is focusable: the press also focused it)");
    assert_eq!(s.ui.selected_text().as_deref(), Some("whole"));
    let (x, y) = s.at("w", 0.5);
    assert_eq!(s.ui.selectable_text_at(x, y), Some(w2), "the edit menu opens on it");
    // Ctrl+C: what the widget gives, with its richer form
    s.copied();
    s.key(Key::Char('c'), CTRL);
    assert_eq!(s.copied(), [Clip { text: "whole".into(), html: Some("<b>whole</b>".into()) }]);
    // the edit menu's Copy
    s.ui.edit_command(EditCommand::Copy);
    assert_eq!(s.copied().len(), 1);
    // a press somewhere else drops it
    s.press("t1", 0.5);
    assert_eq!(red(&mut s.ui), 0);
    // a drag over text and the widget takes all of them, in tree order
    s.drag(("t1", 0.0), ("t2", 0.99));
    assert_eq!(s.ui.selected_text().as_deref(), Some("before\nwhole\nafter"));
    // Select All takes it too
    s.press("t1", 0.5);
    s.ui.select_all_text(None);
    assert_eq!(s.ui.selected_text().as_deref(), Some("before\nwhole\nafter"));
    // a widget selected as a whole keeps the arrow
    let (x, y) = s.at("w", 0.5);
    s.ui.input(Input::PointerMove { x, y });
    assert_eq!(s.ui.cursor(), atoms::DEFAULT);
    let _ = w;
}

#[test]
fn a_widget_with_text_selects_ranges_like_a_text_node() {
    let body = r#"<text id="t1">before</text><texty id="w"/>"#;
    let mut s = Setup::new(&page(&format!(r#"<style>#root {{ user-select: text }} texty::selection {{ background-color: #ff0000 }}</style>{body}"#)));
    let w = s.node("w");
    // a drag inside the widget
    s.drag(("w", 0.2), ("w", 0.6));
    assert_eq!(s.ui.text_selection(), [(w, 2, 6)]);
    assert_eq!(s.ui.selected_text().as_deref(), Some("2345"));
    // the engine paints the rectangles the widget names
    let c = s.ui.layout(w).unwrap().content;
    let rects: Vec<Rect> = s.ui.display_list().cmds.iter().filter_map(|c| if let Cmd::Rect { rect, fill: rf_render::Fill::Solid(0xFFFF_0000), .. } = c { Some(*rect) } else { None }).collect();
    assert_eq!(rects, [Rect::new(c.x + 2.0 * CELL, c.y, 4.0 * CELL, 20.0)]);
    s.copied();
    s.key(Key::Char('c'), CTRL);
    assert_eq!(s.copied(), [Clip { text: "2345".into(), html: None }]);
    // a drag from the text above into the widget: both, in part
    s.drag(("t1", 0.0), ("w", 0.3));
    assert_eq!(s.ui.selected_text().as_deref(), Some("before\n012"));
    // the text cursor over text the user can select
    let (x, y) = s.at("w", 0.5);
    s.ui.input(Input::PointerMove { x, y });
    assert_eq!(s.ui.cursor(), atoms::TEXT);
    // not when `user-select` says no
    let mut s = Setup::new(&page(body));
    s.drag(("w", 0.2), ("w", 0.6));
    assert!(s.ui.text_selection().is_empty());
    let (x, y) = s.at("w", 0.5);
    s.ui.input(Input::PointerMove { x, y });
    assert_eq!(s.ui.cursor(), atoms::DEFAULT);
}

#[test]
fn a_widget_is_a_drop_target_like_any_node() {
    let mut s = Setup::new(&page(r#"<plain id="p" on-drop="files" drop-accept="text"/><plain id="q"/>"#));
    let (x, y) = s.at("p", 0.5);
    let c = s.ui.layout(s.node("p")).unwrap().content;
    let a = s.ui.input(Input::DropEnter { x, y, mimes: vec!["text/plain".into()] });
    assert!(a.iter().any(|a| a.event == "drop-enter"));
    s.ui.input(Input::DropMove { x: x + 10.0, y });
    assert_eq!(s.events(), [format!("drop-over {}", x - c.x), format!("drop-over {}", x + 10.0 - c.x)]);
    // over a widget that takes no drops: the first one is left
    let (qx, qy) = s.at("q", 0.5);
    s.ui.input(Input::DropMove { x: qx, y: qy });
    assert_eq!(s.events(), ["drop-leave"]);
    s.ui.input(Input::DropMove { x, y });
    s.take();
    let a = s.ui.input(Input::Drop { x, y, mime: "text/plain".into(), data: b"hello".to_vec() });
    assert!(a.iter().any(|a| a.event == "drop" && &*a.name == "files"), "the app gets the action as for any node");
    assert_eq!(s.events(), [format!("drop {} text/plain hello", x - c.x)]);
}
