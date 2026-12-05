//! Text and password fields as screen readers and password managers
//! (1Password, Bitwarden, KeePassXC's auto-type) see them: the role, the
//! name from the label, the value (mask dots for a password), the
//! editable state, and a new text set through accessibility, which makes
//! the same actions as typing. Runs on every OS; no bus, no window.

use renderfi::{Action, Input, NodeId, Ui, Value};
use rf_access::{AccessId, ClipboardOp, Request, Snapshot, apply};

const W: f32 = 400.0;
const H: f32 = 300.0;

const FORM: &str = r#"
<box style="flex-direction: column; gap: 8; padding: 10">
  <box style="flex-direction: row; gap: 8">
    <text>User name</text>
    <input id="user" style="width: 200; height: 24" on-change="user-changed"/>
  </box>
  <box style="flex-direction: row; gap: 8">
    <text>Password</text>
    <input id="pass" password="true" style="width: 200; height: 24" on-change="pass-changed"/>
  </box>
  <input id="code" label="Code" readonly="true" text="1234" style="width: 200; height: 24" on-change="code-changed"/>
</box>"#;

fn form() -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(FORM).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    ui
}

fn node(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no #{id}"))
}

fn item<'a>(s: &'a Snapshot, ui: &Ui, id: &str) -> &'a rf_access::Item {
    s.get(AccessId::node(node(ui, id))).unwrap_or_else(|| panic!("#{id} is not in the tree"))
}

fn text(ui: &Ui, id: &str) -> String {
    match ui.get(node(ui, id), "text") {
        Ok(Value::String(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// The kinds of actions: (name, event, node), each once.
fn kinds(actions: &[Action]) -> Vec<(String, &'static str, NodeId)> {
    let mut v: Vec<_> = actions.iter().map(|a| (a.name.to_string(), a.event, a.node)).collect();
    v.dedup();
    v
}

/// Types `s` into field `id`, one character at a time, as a keyboard does.
fn type_in(ui: &mut Ui, id: &str, s: &str) -> Vec<Action> {
    ui.focus(Some(node(ui, id)));
    let mut out = Vec::new();
    for c in s.chars() {
        out.extend(ui.input(Input::Text(c.to_string())));
    }
    ui.update(W, H);
    out
}

fn set_text(ui: &mut Ui, id: &str, s: &str) -> Vec<Action> {
    let out = apply(ui, Request::SetText(AccessId::node(node(ui, id)), s.into()));
    ui.update(W, H);
    out
}

#[test]
fn fields_say_their_role_name_value_and_state() {
    let mut ui = form();
    type_in(&mut ui, "user", "ada");
    type_in(&mut ui, "pass", "pässwort");
    let s = Snapshot::capture(&ui).unwrap();

    let user = item(&s, &ui, "user");
    assert_eq!((user.role.as_str(), user.name.as_str(), user.value.as_deref()), ("textbox", "User name", Some("ada")));
    assert!(user.actions.contains(&"edit") && user.writable() && !user.protected && !user.readonly);

    // a password: named by its label, protected, and its value is one dot
    // per character, never the text
    let pass = item(&s, &ui, "pass");
    assert_eq!((pass.role.as_str(), pass.name.as_str()), ("textbox", "Password"));
    assert!(pass.protected && pass.writable());
    let value = pass.value.as_deref().unwrap();
    assert_eq!(value.chars().count(), "pässwort".chars().count());
    assert!(!value.contains('p') && !value.contains("wort"), "{value:?}");
    assert_eq!(text(&ui, "pass"), "pässwort", "the field keeps the real text");

    // readonly: read, not written
    let code = item(&s, &ui, "code");
    assert_eq!((code.name.as_str(), code.value.as_deref()), ("Code", Some("1234")));
    assert!(code.readonly && !code.writable() && !code.protected);

    let dump = ui.dump_accessibility();
    assert!(dump.lines().any(|l| l.contains("textbox \"Password\"") && l.contains(" protected")), "{dump}");
    assert!(dump.lines().any(|l| l.contains("textbox \"Code\"") && l.contains(" readonly")), "{dump}");
    assert!(!dump.contains("pässwort"), "{dump}");
}

#[test]
fn a_text_set_through_accessibility_acts_like_typing() {
    for (id, name, s) in [("user", "user-changed", "ada@example.org"), ("pass", "pass-changed", "Secret 12!")] {
        let mut typed = form();
        let by_keys = type_in(&mut typed, id, s);
        let mut filled = form();
        let by_access = set_text(&mut filled, id, s);
        assert_eq!(text(&typed, id), s);
        assert_eq!(text(&filled, id), s);
        let field = node(&filled, id);
        assert_eq!(kinds(&by_access), [(name.to_string(), "change", field)], "one change, as a paste");
        assert_eq!(kinds(&by_keys), kinds(&by_access), "{id}: the same actions as typing");

        // a new text replaces the old one, an empty one clears it
        assert_eq!(kinds(&set_text(&mut filled, id, "other")), [(name.to_string(), "change", field)]);
        assert_eq!(text(&filled, id), "other");
        assert_eq!(kinds(&set_text(&mut filled, id, "")), [(name.to_string(), "change", field)]);
        assert_eq!(text(&filled, id), "");
        // the same text again changes nothing
        assert!(set_text(&mut filled, id, "").is_empty());
    }
}

#[test]
fn readonly_fields_and_passwords_keep_their_text() {
    let mut ui = form();
    assert!(set_text(&mut ui, "code", "9999").is_empty());
    assert_eq!(text(&ui, "code"), "1234");

    // a password cannot be copied or cut through accessibility; a plain
    // field can
    set_text(&mut ui, "pass", "hidden");
    set_text(&mut ui, "user", "shown");
    let copy = |ui: &mut Ui, id: &str, op| apply(ui, Request::Clipboard(AccessId::node(node(ui, id)), op, 0, 3));
    assert!(copy(&mut ui, "pass", ClipboardOp::Copy).is_empty());
    assert!(copy(&mut ui, "pass", ClipboardOp::Cut).is_empty());
    assert_eq!(text(&ui, "pass"), "hidden");
    assert!(ui.take_clipboard_requests().is_empty(), "nothing of the password went to the clipboard");
    // a plain field: as the copy key, a request of the UI for the clipboard
    assert!(copy(&mut ui, "user", ClipboardOp::Copy).is_empty());
    let clips = ui.take_clipboard_requests();
    assert!(matches!(clips.as_slice(), [renderfi::ClipboardRequest::Set { clip, .. }] if clip.text == "sho"), "{clips:?}");
    // an app that serves the clipboard itself (the keys off) gets an action
    ui.set_clipboard_keys(false);
    assert!(copy(&mut ui, "pass", ClipboardOp::Copy).is_empty());
    let a = copy(&mut ui, "user", ClipboardOp::Copy);
    assert_eq!(a.iter().map(|a| (&*a.name, a.event)).collect::<Vec<_>>(), [(rf_access::CLIPBOARD, "copy")]);
}

#[test]
fn html_password_inputs_are_protected_and_named_by_their_label() {
    let page = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><body>
  <form>
    <label for="email">Email</label>
    <input id="email" type="email">
    <label for="pw">Password</label>
    <input id="pw" type="password" value="Secret12">
  </form>
</body></html>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let s = Snapshot::capture(&ui).unwrap();
    let email = item(&s, &ui, "email");
    assert_eq!(email.name, "Email");
    assert!(!email.protected && email.writable());
    let pw = item(&s, &ui, "pw");
    assert_eq!(pw.name, "Password");
    assert!(pw.protected && pw.writable());
    assert_eq!(pw.value.as_deref().map(|v| v.chars().count()), Some(8));
    assert_ne!(pw.value.as_deref(), Some("Secret12"));

    let actions = set_text(&mut ui, "pw", "filled-in");
    assert_eq!(text(&ui, "pw"), "filled-in");
    assert!(actions.iter().all(|a| a.node == node(&ui, "pw")), "{actions:?}");
}
