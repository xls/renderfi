//! Tests of input method compositions in text fields: the composition is
//! part of the field's text (its `text`, its `{bind}` signal, `on-change`),
//! as on the web, and a blur, a press elsewhere, the input method's finish
//! or a move of the caret keep it as typed text. Gap 614 of the Litty
//! port: on Android a one-word comment that the keyboard still composed
//! left the draft empty and Send off.

use crate::{Action, Input, Key, Modifiers, PointerButton, Ui, Value};

/// The comments sheet of the Litty port, cut down: a line bound to the
/// draft, and Send, off while the draft is empty.
const SHEET: &str = r#"<box style="padding: 10; gap: 10">
  <input id="line" text={bind d} on-change="typed" style="width: 200; height: 24"/>
  <box id="send" on-click="send" disabled={d == ""} style="width: 60; height: 24"/>
</box>"#;

fn sheet() -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(SHEET).unwrap_or_else(|e| panic!("{}", e.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")));
    ui.set_root(root).unwrap();
    ui.set_data("d", "");
    ui.update(400.0, 200.0);
    ui
}

fn press(ui: &mut Ui, id: &str) -> Vec<Action> {
    ui.update(400.0, 200.0);
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    a
}

fn draft(ui: &Ui) -> String {
    ui.data("d").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn text(ui: &Ui) -> String {
    ui.get(ui.find("line").unwrap(), "text").unwrap().as_str().unwrap_or("").to_string()
}

fn send_on(ui: &mut Ui) -> bool {
    ui.update(400.0, 200.0);
    ui.get(ui.find("send").unwrap(), "disabled").unwrap() != Value::Bool(true)
}

fn names(out: &[Action]) -> Vec<String> {
    out.iter().map(|a| format!("{}{}", a.name, if a.composing { " (composing)" } else { "" })).collect()
}

/// The probe of gap 614: a tap on the line, a composition "Hello" as
/// Gboard sends one, no commit. The web: the draft "Hello" and Send on.
#[test]
fn a_composition_is_in_the_field_and_its_signal() {
    let mut ui = sheet();
    press(&mut ui, "line");
    assert!(!send_on(&mut ui));
    let mut changes = Vec::new();
    for word in ["H", "He", "Hel", "Hell", "Hello"] {
        changes.extend(names(&ui.input(Input::ImePreedit(word.into()))));
        assert_eq!(text(&ui), word);
        assert_eq!(draft(&ui), word, "the bound signal holds the composition");
    }
    assert_eq!(changes, vec!["typed (composing)"; 5], "on-change on each composition, marked composing");
    assert!(ui.is_composing());
    assert!(send_on(&mut ui), "Send is on, as on the web");
    // it is drawn: the field's text holds it, underlined before the caret
    let l = ui.layout(ui.find("line").unwrap()).unwrap();
    assert!(l.text.as_ref().is_some_and(|t| t.width > 20.0));
    ui.render(400, 200, 1.0);
}

/// A press on Send ends the composition first: the click sees the whole
/// word, and the input method is told to drop its own.
#[test]
fn a_press_elsewhere_commits_the_composition_before_the_click() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::Text("Hi ".into()));
    ui.input(Input::ImePreedit("there".into()));
    assert!(!ui.take_ime_reset(), "no reset while the composition holds");
    let out = press(&mut ui, "send");
    assert_eq!(names(&out), ["typed", "send"], "the composition ends (one more change, not composing), then the click");
    assert_eq!(draft(&ui), "Hi there", "Send sees the last word");
    assert!(!ui.is_composing() && ui.editing().is_none());
    assert!(ui.take_ime_reset(), "the input method drops its composition");
    assert!(!ui.take_ime_reset(), "once");
    // the input method's late empty composition or finish changes nothing
    ui.input(Input::ImePreedit(String::new()));
    ui.input(Input::ImeFinish);
    assert_eq!(draft(&ui), "Hi there");
}

/// The field loses the focus (a blur): the composition stays.
#[test]
fn a_blur_commits_the_composition() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::ImePreedit("Hello".into()));
    ui.focus(None);
    assert_eq!(text(&ui), "Hello");
    ui.update(400.0, 200.0);
    assert_eq!(draft(&ui), "Hello");
    assert!(ui.take_ime_reset());
    // typing again starts after it, nothing is replaced
    press(&mut ui, "line");
    ui.input(Input::Key { key: Key::End, pressed: true, mods: Modifiers::default() });
    ui.input(Input::ImePreedit("!".into()));
    ui.input(Input::Text("!".into()));
    assert_eq!(text(&ui), "Hello!");
}

/// The input method finishes (Android's finishComposingText): the text
/// stays, and the next text goes after it.
#[test]
fn the_input_method_finishes_the_composition() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::ImePreedit("Hello".into()));
    let out = ui.input(Input::ImeFinish);
    assert_eq!(names(&out), ["typed"], "one more change, not composing");
    assert!(!ui.is_composing());
    assert!(!ui.take_ime_reset(), "the input method ended it itself");
    ui.input(Input::Text(" ".into()));
    ui.input(Input::ImePreedit("w".into()));
    ui.input(Input::ImeFinish);
    assert_eq!(text(&ui), "Hello w");
    assert_eq!(draft(&ui), "Hello w");
    // a finish with no composition does nothing
    assert!(ui.input(Input::ImeFinish).is_empty());
    assert_eq!(text(&ui), "Hello w");
}

/// A conversion (Japanese): the commit takes the place of the
/// composition, and undo takes back the whole word in one step.
#[test]
fn a_commit_replaces_the_composition_and_undoes_in_one_step() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::Text("a".into()));
    for kana in ["\u{304b}", "\u{304b}\u{3093}", "\u{304b}\u{3093}\u{3058}"] {
        ui.input(Input::ImePreedit(kana.into()));
    }
    assert_eq!(text(&ui), "a\u{304b}\u{3093}\u{3058}");
    let out = ui.input(Input::Text("\u{6f22}\u{5b57}".into()));
    assert_eq!(names(&out), ["typed"]);
    assert_eq!(text(&ui), "a\u{6f22}\u{5b57}", "the commit only, not both");
    assert_eq!(draft(&ui), "a\u{6f22}\u{5b57}");
    assert!(!ui.is_composing() && !ui.take_ime_reset());
    let undo = Input::Key { key: Key::Char('z'), pressed: true, mods: Modifiers { ctrl: true, ..Default::default() } };
    ui.input(undo.clone());
    assert_eq!(text(&ui), "a", "the word goes in one step");
    ui.input(Input::Key { key: Key::Char('z'), pressed: true, mods: Modifiers { ctrl: true, shift: true, ..Default::default() } });
    assert_eq!(text(&ui), "a\u{6f22}\u{5b57}", "redo brings the commit");
    ui.input(undo.clone());
    ui.input(undo);
    assert_eq!(text(&ui), "");
}

/// An input method that sends an empty composition before its commit (the
/// old order) ends with the commit too.
#[test]
fn an_empty_composition_before_the_commit_ends_the_same() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::Text("ab".into()));
    ui.input(Input::ImePreedit("xyz".into()));
    assert_eq!(text(&ui), "abxyz");
    // taken away: the text is as before
    ui.input(Input::ImePreedit(String::new()));
    assert_eq!(text(&ui), "ab");
    ui.input(Input::Text("XYZ".into()));
    assert_eq!(text(&ui), "abXYZ");
    assert_eq!(draft(&ui), "abXYZ");
}

/// A composition takes the place of the selection; taken away, the
/// selection does not come back (as on the web).
#[test]
fn a_composition_replaces_the_selection() {
    let mut ui = sheet();
    ui.set_data("d", "one two");
    ui.update(400.0, 200.0);
    let line = ui.find("line").unwrap();
    ui.focus(Some(line));
    ui.select_text(line, 4, 7);
    ui.input(Input::ImePreedit("2".into()));
    assert_eq!(text(&ui), "one 2");
    ui.input(Input::ImePreedit("22".into()));
    assert_eq!(text(&ui), "one 22");
    ui.input(Input::Text("II".into()));
    assert_eq!(text(&ui), "one II");
    assert_eq!(ui.selection(), Some((line, 6, 6)));
}

/// The caret moves during a composition (an arrow key, a click): the
/// composition stays as typed text and the input method drops its own,
/// so its next composition starts at the caret.
#[test]
fn a_moved_caret_ends_the_composition() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::ImePreedit("Hello".into()));
    ui.input(Input::Key { key: Key::Home, pressed: true, mods: Modifiers::default() });
    assert!(!ui.is_composing());
    assert!(ui.take_ime_reset());
    ui.input(Input::ImePreedit(">".into()));
    ui.input(Input::Text("> ".into()));
    assert_eq!(text(&ui), "> Hello");
}

/// The app sets another text during a composition (Send cleared the
/// draft): the composition is over, the input method drops its own.
#[test]
fn the_app_setting_the_text_ends_the_composition() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::ImePreedit("Hello".into()));
    ui.set_data("d", "");
    ui.update(400.0, 200.0);
    assert_eq!(text(&ui), "");
    assert!(!ui.is_composing());
    assert!(ui.take_ime_reset());
    ui.input(Input::ImePreedit("Hi".into()));
    assert_eq!(text(&ui), "Hi");
    // the app writes back what the user composed: nothing ends
    ui.set_data("d", "Hi");
    ui.update(400.0, 200.0);
    assert!(ui.is_composing() && !ui.take_ime_reset());
    ui.input(Input::Text("Hey".into()));
    assert_eq!(text(&ui), "Hey");
}

/// A textarea holds the composition like an input; a read-only field
/// takes none; `max-length` cuts it.
#[test]
fn textarea_readonly_and_max_length() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="padding: 10; gap: 10">
              <textarea id="a" style="width: 200; height: 60"/>
              <input id="r" text="x" readonly="true" style="width: 200; height: 24"/>
              <input id="m" max-length="3" style="width: 200; height: 24"/>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    let get = |ui: &Ui, id: &str| ui.get(ui.find(id).unwrap(), "text").unwrap().as_str().unwrap_or("").to_string();
    ui.focus(ui.find("a"));
    ui.input(Input::Text("line\n".into()));
    ui.input(Input::ImePreedit("\u{306b}\u{307b}".into()));
    assert_eq!(get(&ui, "a"), "line\n\u{306b}\u{307b}");
    ui.update(400.0, 200.0);
    ui.render(400, 200, 1.0);
    ui.input(Input::Text("\u{65e5}\u{672c}".into()));
    assert_eq!(get(&ui, "a"), "line\n\u{65e5}\u{672c}");
    ui.focus(ui.find("r"));
    assert!(ui.input(Input::ImePreedit("y".into())).is_empty());
    assert_eq!(get(&ui, "r"), "x");
    assert!(!ui.is_composing());
    ui.focus(ui.find("m"));
    ui.input(Input::ImePreedit("abcdef".into()));
    assert_eq!(get(&ui, "m"), "abc");
    ui.input(Input::Text("abcdef".into()));
    assert_eq!(get(&ui, "m"), "abc");
}

/// Android sends a commit and the next composition together ("Hello " and
/// "w"): both reach the field and its signal, in one frame.
#[test]
fn a_commit_and_a_composition_in_one_frame() {
    let mut ui = sheet();
    press(&mut ui, "line");
    ui.input(Input::ImePreedit("Hello".into()));
    ui.update(400.0, 200.0);
    ui.input(Input::Text("Hello ".into()));
    ui.input(Input::ImePreedit("w".into()));
    ui.update(400.0, 200.0);
    assert_eq!(text(&ui), "Hello w");
    assert_eq!(draft(&ui), "Hello w");
    assert!(ui.is_composing() && !ui.take_ime_reset());
    // the same for plain typing: the commit and two keys in one frame
    ui.input(Input::Text("w".into()));
    ui.input(Input::Text("o".into()));
    ui.input(Input::Text("w".into()));
    ui.update(400.0, 200.0);
    assert_eq!(text(&ui), "Hello wow");
    assert_eq!(draft(&ui), "Hello wow");
}
