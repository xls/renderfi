//! `<math editable>` in a `Ui`: the focus, typed text, keys, the input
//! method, the pointer, the clipboard (the fake one: the requests of the
//! engine), a two-way binding, the actions, beforeinput, screen readers,
//! and the native widget rules. Pictures go to out/math-edit-*.png.

use renderfi::{ClipboardRequest, EditCommand, Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_math::edit::{Command, Move, Pos, Step, Structure};
use rf_testkit::{NativeCase, check_native_widgets};
use std::sync::{Arc, Mutex};

const W: f32 = 500.0;
const H: f32 = 200.0;
const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, logo: false };

fn ui(markup: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(renderfi::EditKeys::Pc);
    rf_math::register(&mut ui).unwrap();
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    frame(&mut ui);
    let m = ui.find("m").unwrap();
    (ui, m)
}

fn frame(ui: &mut Ui) {
    for _ in 0..2 {
        ui.update(W, H);
        ui.display_list();
    }
}

fn typ(ui: &mut Ui, text: &str) -> Vec<renderfi::Action> {
    let mut out = Vec::new();
    for c in text.chars() {
        out.extend(ui.input(Input::Key { key: Key::Char(c), pressed: true, mods: NONE }));
        out.extend(ui.input(Input::Text(c.to_string())));
        out.extend(ui.input(Input::Key { key: Key::Char(c), pressed: false, mods: NONE }));
        frame(ui);
    }
    out
}

fn key(ui: &mut Ui, k: Key, mods: Modifiers) -> Vec<renderfi::Action> {
    let mut out = ui.input(Input::Key { key: k.clone(), pressed: true, mods });
    out.extend(ui.input(Input::Key { key: k, pressed: false, mods }));
    frame(ui);
    out
}

fn tex(ui: &mut Ui, m: NodeId) -> String {
    rf_math::with_editor(ui, m, |e, _| e.tex()).unwrap()
}

fn caret(ui: &mut Ui, m: NodeId) -> Pos {
    rf_math::with_editor(ui, m, |e, _| e.caret().clone()).unwrap()
}

fn click_at(ui: &mut Ui, x: f32, y: f32, mods: Modifiers) {
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods });
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    frame(ui);
}

/// The window point of a caret place of the formula.
fn point_of(ui: &mut Ui, m: NodeId, p: &Pos) -> (f32, f32) {
    let r = ui.screen_rect(m).unwrap();
    let (x, top, bottom) = rf_math::with_editor(ui, m, |_, g| g.caret(p)).flatten().unwrap();
    let (x0, base) = ui.with_native::<rf_math::MathWidget, _>(m, |w, cx| w.origin(cx)).unwrap();
    (r.x + x0 + x, r.y + base + (top + bottom) / 2.0)
}

fn copied(ui: &mut Ui) -> Vec<renderfi::Clip> {
    ui.take_clipboard_requests().into_iter().filter_map(|r| if let ClipboardRequest::Set { primary: false, clip } = r { Some(clip) } else { None }).collect()
}

fn save(ui: &mut Ui, name: &str) {
    std::fs::create_dir_all("../../out").ok();
    let _ = ui.render(W as u32, H as u32, 2.0).save(std::path::Path::new(&format!("../../out/math-edit-{name}.png")));
}

const PAGE: &str = r#"<box style="flex-direction: column; padding: 20; gap: 10; font-size: 28; background-color: #ffffff; color: #202020">
  <math id="m" editable="true" display="block" text={bind eq.ml} on-input="typed" on-beforeinput="before" on-selectionchange="moved"/>
  <box id="other" focusable="true" style="width: 20; height: 10"/>
</box>"#;

#[test]
fn typing_keys_and_the_signal() {
    let (mut ui, m) = ui(PAGE);
    assert!(!ui.takes_text());
    ui.focus(Some(m));
    frame(&mut ui);
    assert!(ui.takes_text(), "an editable formula takes typed text");
    let out = typ(&mut ui, "x^2");
    let events: Vec<&str> = out.iter().filter(|a| a.event != "selectionchange").map(|a| a.event).collect();
    assert_eq!(&events[..2], ["beforeinput", "input"]);
    assert_eq!(out.iter().find(|a| a.event == "input").unwrap().payload.as_str(), Some("insertText"));
    assert!(out.iter().any(|a| a.event == "input" && a.payload.as_str() == Some("insertSuperscript")));
    assert_eq!(rf_math::edit_state(&mut ui, m).unwrap().structure, Structure::Script);
    key(&mut ui, Key::Right, NONE);
    typ(&mut ui, "+1/2");
    assert_eq!(tex(&mut ui, m), r"x^2+\frac{1}{2}");
    // the signal holds the formula as MathML
    let ml = ui.data("eq.ml").and_then(|v| v.as_str().map(str::to_string)).unwrap();
    assert!(ml.starts_with("<math") && ml.contains("<mfrac>") && ml.contains("<msup>"), "{ml}");
    save(&mut ui, "typed");
    // Backspace: the 2, then the empty denominator takes the fraction apart
    for _ in 0..2 {
        key(&mut ui, Key::Backspace, NONE);
    }
    assert_eq!(tex(&mut ui, m), "x^2+1");
    // undo and redo by the keys of the platform
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(tex(&mut ui, m), r"x^2+\frac{1}{}");
    key(&mut ui, Key::Char('y'), CTRL);
    assert_eq!(tex(&mut ui, m), "x^2+1");
    // Ctrl+M: a matrix
    key(&mut ui, Key::Char('m'), CTRL);
    assert_eq!(rf_math::edit_state(&mut ui, m).unwrap().structure, Structure::Matrix);
    key(&mut ui, Key::Char('z'), CTRL);
    // the app writes the signal: the formula follows, the history starts over
    ui.set_data("eq.ml", "<math><mi>y</mi><mo>=</mo><mn>3</mn></math>");
    frame(&mut ui);
    assert_eq!(tex(&mut ui, m), "y=3");
    assert!(!rf_math::edit_state(&mut ui, m).unwrap().can_undo);
    // the formula's own writes do not start it over
    typ(&mut ui, "4");
    assert!(rf_math::edit_state(&mut ui, m).unwrap().can_undo);
    assert_eq!(caret(&mut ui, m), Pos::new(vec![], 4));
}

#[test]
fn arrows_shift_and_the_pointer() {
    let (mut ui, m) = ui(PAGE);
    ui.focus(Some(m));
    rf_math::edit(&mut ui, m, &Command::InsertTex(r"a+\frac{b}{c}".into())).unwrap();
    frame(&mut ui);
    // Home, then Right into the numerator; Down to the denominator
    key(&mut ui, Key::Home, NONE);
    for _ in 0..3 {
        key(&mut ui, Key::Right, NONE);
    }
    assert_eq!(caret(&mut ui, m), Pos::new(vec![Step { item: 2, slot: 0 }], 0));
    key(&mut ui, Key::Down, NONE);
    assert_eq!(caret(&mut ui, m).path, [Step { item: 2, slot: 1 }]);
    // Shift+Right past the end of the denominator selects the fraction
    key(&mut ui, Key::Right, SHIFT);
    key(&mut ui, Key::Right, SHIFT);
    let sel = rf_math::with_editor(&mut ui, m, |e, _| e.selection()).unwrap();
    assert_eq!(sel, Some((vec![], 2, 3)));
    save(&mut ui, "selected");
    // Ctrl+C: the linear form as text, MathML as HTML
    ui.take_clipboard_requests();
    key(&mut ui, Key::Char('c'), CTRL);
    let clips = copied(&mut ui);
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].text, r"\frac{b}{c}");
    assert!(clips[0].html.as_deref().is_some_and(|h| h.contains("<mfrac>")));
    assert_eq!(ui.copy_selection().map(|c| c.text), Some(r"\frac{b}{c}".to_string()));
    // a cut, then a paste of the MathML puts it back
    key(&mut ui, Key::Char('x'), CTRL);
    assert_eq!(tex(&mut ui, m), "a+");
    key(&mut ui, Key::Char('v'), CTRL);
    assert!(ui.take_clipboard_requests().iter().any(|r| matches!(r, ClipboardRequest::Paste { .. })), "Ctrl+V asks the host");
    let html = clips[0].html.clone().unwrap();
    ui.paste(Some(&html), None);
    frame(&mut ui);
    assert_eq!(tex(&mut ui, m), r"a+\frac{b}{c}");
    // a paste of the linear form
    ui.paste(Some(r"\sqrt{2}"), None);
    frame(&mut ui);
    assert_eq!(tex(&mut ui, m), r"a+\frac{b}{c}\sqrt{2}");
    // a click lands at the nearest place: here, in the denominator after c
    let target = Pos::new(vec![Step { item: 2, slot: 1 }], 1);
    let (x, y) = point_of(&mut ui, m, &target);
    click_at(&mut ui, x, y, NONE);
    assert_eq!(ui.focused(), Some(m));
    assert_eq!(caret(&mut ui, m), target);
    // Shift+click: from there to the start of the formula
    let start = point_of(&mut ui, m, &Pos::new(vec![], 0));
    click_at(&mut ui, start.0, start.1, SHIFT);
    assert_eq!(rf_math::with_editor(&mut ui, m, |e, _| e.selection()).unwrap(), Some((vec![], 0, 3)));
    // a drag selects too
    let (a, b) = (point_of(&mut ui, m, &Pos::new(vec![], 0)), point_of(&mut ui, m, &Pos::new(vec![], 2)));
    ui.input(Input::PointerMove { x: a.0, y: a.1 });
    ui.input(Input::PointerDown { x: a.0, y: a.1, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerMove { x: b.0, y: b.1 });
    ui.input(Input::PointerUp { x: b.0, y: b.1, button: PointerButton::Primary });
    frame(&mut ui);
    assert_eq!(rf_math::with_editor(&mut ui, m, |e, _| e.selection()).unwrap(), Some((vec![], 0, 2)));
    // the edit menu's Select All
    ui.edit_command(EditCommand::SelectAll);
    assert_eq!(rf_math::with_editor(&mut ui, m, |e, _| e.selection()).unwrap(), Some((vec![], 0, 4)));
    assert!(rf_math::move_caret(&mut ui, m, Move::Right, false));
}

#[test]
fn the_input_method_and_beforeinput() {
    let (mut ui, m) = ui(PAGE);
    ui.focus(Some(m));
    frame(&mut ui);
    // a composition shows at the caret, then commits as typed text
    ui.input(Input::ImePreedit("al".into()));
    frame(&mut ui);
    assert_eq!(rf_math::with_editor(&mut ui, m, |e, _| e.preedit().to_string()).unwrap(), "al");
    assert_eq!(tex(&mut ui, m), "", "a composition is not in the formula");
    let area = ui.ime_area().expect("the candidate window goes to the caret");
    let r = ui.screen_rect(m).unwrap();
    assert!(area.x > r.x && area.x < r.x + r.width, "{area:?} in {r:?}");
    save(&mut ui, "composing");
    ui.input(Input::ImePreedit(String::new()));
    ui.input(Input::Text("α".into()));
    frame(&mut ui);
    assert_eq!(tex(&mut ui, m), r"\alpha");
    // beforeinput: no digits, no fractions
    type Seen = Vec<(String, Option<String>)>;
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let s = seen.clone();
    assert!(rf_math::set_before_input(
        &mut ui,
        m,
        Some(Box::new(move |kind, data| {
            s.lock().unwrap().push((kind.to_string(), data.map(str::to_string)));
            kind != "insertFraction" && !data.is_some_and(|d| d.chars().all(|c| c.is_ascii_digit()))
        }))
    ));
    let out = typ(&mut ui, "7");
    assert!(!out.iter().any(|a| a.event == "input"), "a cancelled edit sends no input");
    typ(&mut ui, "b");
    assert_eq!(rf_math::edit(&mut ui, m, &Command::Fraction), Some(false));
    assert_eq!(tex(&mut ui, m), r"\alpha b");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen[0], ("insertText".to_string(), Some("7".to_string())));
    assert_eq!(seen[2].0, "insertFraction");
    // not an editable formula: no editor
    let (mut plain, p) = ui_plain();
    assert!(rf_math::edit(&mut plain, p, &Command::Undo).is_none());
    assert!(!rf_math::set_before_input(&mut plain, p, None));
}

fn ui_plain() -> (Ui, NodeId) {
    ui(r#"<box><math id="m" tex="x"/></box>"#)
}

#[test]
fn screen_readers_hear_the_formula_and_the_caret() {
    let (mut ui, m) = ui(PAGE);
    ui.focus(Some(m));
    rf_math::edit(&mut ui, m, &Command::InsertTex(r"\frac{1}{2}".into())).unwrap();
    rf_math::edit(&mut ui, m, &Command::DeleteBackward).unwrap();
    frame(&mut ui);
    let tree = ui.accessibility_tree().unwrap();
    fn find(n: &renderfi::AccessNode, f: &dyn Fn(&renderfi::AccessNode) -> bool) -> Option<renderfi::AccessNode> {
        if f(n) {
            return Some(n.clone());
        }
        n.children.iter().find_map(|c| find(c, f))
    }
    let node = find(&tree, &|n| n.node == m && n.virtual_id == 0).unwrap();
    assert_eq!(node.role, "math");
    assert_eq!(node.name, "fraction 1 over 2 end fraction");
    let field = find(&tree, &|n| n.node == m && n.role == "textbox").unwrap();
    assert_eq!(field.value.as_deref(), Some(r"\frac{1}{2}"));
    assert!(field.focused);
    let status = find(&tree, &|n| n.node == m && n.role == "status").unwrap();
    assert_eq!(status.name, "in the denominator, after 2");
}

#[test]
fn editable_math_keeps_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        rf_math::register(&mut ui).unwrap();
        Box::new(ui)
    };
    let cases = [NativeCase::new("math").markup(r#"<math id="w" editable="true" style="font-size: 30" tex="\frac{a}{b}+\sqrt{x}"/>"#)];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // without editable: selected as a whole, as before
    let (mut ui, m) = ui_plain();
    assert_eq!(ui.native_selectable(m), Some(renderfi::Selectable::Whole));
    assert!(!ui.can_focus(m));
    // editable later: it takes the focus and text
    ui.set(m, "editable", true).unwrap();
    frame(&mut ui);
    assert!(ui.can_focus(m));
    ui.focus(Some(m));
    frame(&mut ui);
    assert!(ui.takes_text());
    typ(&mut ui, "+1");
    assert_eq!(ui.get(m, "tex").unwrap().as_str(), Some("x+1"), "a TeX formula is written back as TeX");
}
