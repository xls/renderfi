//! `Ui::autofill_form`, `Ui::autofill_input` and `Ui::finish_autofill`:
//! the form the system (iOS, Android) fills in, the text it puts into a
//! field, and when a form is over.

use crate::*;

const LOGIN: &str = r#"<link rel="preset" href="html">
<div>
  <form id="login" on-submit="sign-in">
    <input id="user" autocomplete="username" on-change="typed">
    <input id="pass" type="password" autocomplete="current-password">
    <input id="note">
    <input id="old" autocomplete="email" disabled>
    <button id="go">Sign in</button>
  </form>
  <input id="search" type="search">
  <input id="code" autocomplete="one-time-code" inputmode="numeric">
</div>"#;

fn load(src: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    ui
}

fn node(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no #{name}"))
}

/// Focus `name` (None: nothing) and take the frame's form.
fn focus(ui: &mut Ui, name: Option<&str>) -> rf_util::autofill::FormState {
    let n = name.map(|n| node(ui, n));
    ui.focus(n);
    frame(ui)
}

fn frame(ui: &mut Ui) -> rf_util::autofill::FormState {
    ui.update(600.0, 900.0);
    ui.autofill_form()
}

fn text(ui: &Ui, name: &str) -> String {
    ui.get(node(ui, name), "text").unwrap().as_str().unwrap_or_default().to_string()
}

fn enter(ui: &mut Ui) -> Vec<Action> {
    ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() })
}

#[test]
fn no_form_until_a_field_with_a_field_name_is_edited() {
    let mut ui = load(LOGIN);
    assert_eq!(frame(&mut ui), Default::default());
    assert_eq!(focus(&mut ui, Some("search")), Default::default());
    assert_eq!(focus(&mut ui, Some("note")), Default::default(), "a field of the form without a field name");
}

#[test]
fn the_form_of_the_edited_field_has_its_fields_with_a_field_name() {
    let mut ui = load(LOGIN);
    ui.set(node(&ui, "user"), "text", "ada").unwrap();
    let state = focus(&mut ui, Some("user"));
    let form = state.form.expect("a form");
    assert_eq!(state.finished, None);
    assert_eq!(form.id, node(&ui, "login").0);
    // not the plain field, not the disabled one
    assert_eq!(form.fields.iter().map(|f| f.id).collect::<Vec<_>>(), [node(&ui, "user").0, node(&ui, "pass").0]);
    assert_eq!((form.fields[0].hints.autofill.as_str(), form.fields[0].text.as_str()), ("username", "ada"));
    assert!(form.fields[1].hints.secure && form.fields[1].hints.autofill == "current-password");
    // the boxes are the fields' boxes in the window
    let r = ui.screen_rect(node(&ui, "pass")).unwrap();
    assert_eq!(form.fields[1].rect, [r.x, r.y, r.width, r.height]);
    assert!(r.width > 0.0 && r.height > 0.0);
    // a focused input has its text selected
    assert_eq!((form.focused, form.selection), (Some(0), (0, 3)));
}

#[test]
fn the_form_stays_while_the_focus_is_elsewhere() {
    let mut ui = load(LOGIN);
    let first = focus(&mut ui, Some("pass")).form.unwrap();
    assert_eq!(first.focused, Some(1));
    for other in [Some("note"), Some("go"), None, Some("search")] {
        let state = focus(&mut ui, other);
        let form = state.form.unwrap_or_else(|| panic!("the form is there with the focus on {other:?}"));
        assert_eq!((state.finished, form.id, form.focused, form.fields.len()), (None, first.id, None, 2));
    }
    // a field of another form: that one now (the platform forgets the old one)
    let state = focus(&mut ui, Some("code"));
    let form = state.form.unwrap();
    assert_eq!((state.finished, form.id, form.fields.len(), form.focused), (None, node(&ui, "code").0, 1, Some(0)));
    assert_eq!(form.fields[0].hints.keyboard, Keyboard::Numeric);
}

#[test]
fn a_field_in_no_form_is_alone_and_a_group_is_a_form() {
    let mut ui = load(
        r#"<box>
             <box id="group" autofill-group="true">
               <box><input id="mail" autocomplete="email"/></box>
               <input id="pw" password="true"/>
             </box>
             <box autofill-group="false"><input id="alone" autocomplete="tel"/></box>
           </box>"#,
    );
    let form = focus(&mut ui, Some("mail")).form.unwrap();
    assert_eq!(form.id, node(&ui, "group").0);
    // (a password field needs no field name)
    assert_eq!(form.fields.iter().map(|f| f.id).collect::<Vec<_>>(), [node(&ui, "mail").0, node(&ui, "pw").0]);
    let form = focus(&mut ui, Some("alone")).form.unwrap();
    assert_eq!((form.id, form.fields.len()), (node(&ui, "alone").0, 1));
}

#[test]
fn text_from_the_system_is_typed_into_the_edited_field() {
    let mut ui = load(LOGIN);
    let user = node(&ui, "user");
    focus(&mut ui, Some("user"));
    // the keyboard types into the system's field: a character at a time
    let a = ui.autofill_input(user, "a", Some((1, 1)));
    assert_eq!(a.iter().map(|a| (&*a.name, a.event)).collect::<Vec<_>>(), [("typed", "change")]);
    ui.autofill_input(user, "ad", Some((2, 2)));
    ui.autofill_input(user, "ada", Some((3, 3)));
    assert_eq!(text(&ui, "user"), "ada");
    assert_eq!(ui.get(user, "autofilled").unwrap(), Value::Bool(false), "typed, not filled in");
    assert_eq!(ui.selection(), Some((user, 3, 3)));
    // a change in the middle, and a delete
    ui.autofill_input(user, "aXda", Some((2, 2)));
    assert_eq!((text(&ui, "user"), ui.selection()), ("aXda".to_string(), Some((user, 2, 2))));
    ui.autofill_input(user, "ada", Some((1, 1)));
    assert_eq!(text(&ui, "user"), "ada");
    // the same text again: only the caret moves, no action
    assert!(ui.autofill_input(user, "ada", Some((0, 3))).is_empty());
    assert_eq!(ui.selection(), Some((user, 0, 3)));
    // the form shows what the system gave
    let form = frame(&mut ui).form.unwrap();
    assert_eq!((form.fields[0].text.as_str(), form.selection), ("ada", (0, 3)));
    // undo takes the typing back, as after keys
    ui.input(Input::Key { key: Key::Char('z'), pressed: true, mods: Modifiers { ctrl: true, ..Default::default() } });
    assert_ne!(text(&ui, "user"), "ada");
}

#[test]
fn a_saved_login_fills_both_fields_and_they_are_autofilled() {
    let mut ui = load(LOGIN);
    ui.set_stylesheet("app", "input:autofill { background-color: #ff0000 }").unwrap();
    let (user, pass) = (node(&ui, "user"), node(&ui, "pass"));
    focus(&mut ui, Some("user"));
    // the system fills the edited field and the other one
    let a = ui.autofill_input(user, "ada@example.org", Some((15, 15)));
    assert_eq!(a.len(), 1, "on-change of the user name: {a:?}");
    ui.autofill_input(pass, "secret", None);
    assert_eq!((text(&ui, "user"), text(&ui, "pass")), ("ada@example.org".to_string(), "secret".to_string()));
    assert_eq!(ui.editing(), Some(user), "the focus stays");
    ui.update(600.0, 900.0);
    for n in [user, pass] {
        assert_eq!(ui.get(n, "autofilled").unwrap(), Value::Bool(true));
        assert_eq!(ui.layout(n).unwrap().style.paint.background, 0xFFFF_0000, ":autofill");
    }
    // the user edits one: it is the user's again
    ui.autofill_input(user, "ada@example.or", Some((14, 14)));
    assert_eq!(ui.get(user, "autofilled").unwrap(), Value::Bool(false));
    assert_eq!(ui.get(pass, "autofilled").unwrap(), Value::Bool(true));
    // a field that is not one of the system's takes nothing
    assert!(ui.autofill_input(node(&ui, "old"), "x", None).is_empty());
    assert!(ui.autofill_input(node(&ui, "note"), "x", None).is_empty());
    assert_eq!(text(&ui, "note"), "");
}

/// The password page of a sign-in in two steps, as the web writes it: the
/// e-mail address from the first page in a user name field that is
/// read-only and not shown, next to the password.
#[test]
fn a_read_only_user_name_is_in_the_form_and_takes_no_fill() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
           <div>
             <form id="step2" on-submit="sign-in">
               <input id="user" autocomplete="username" value="ada@example.org" readonly style="display: none">
               <input id="seen" autocomplete="email" value="ada@example.org" readonly>
               <input id="token" type="hidden" name="t" value="1">
               <input id="gone" autocomplete="tel" disabled>
               <input id="pass" type="password" autocomplete="current-password">
               <button>Sign in</button>
             </form>
           </div>"#,
    );
    // (the button: Enter submits a form with more than one text field
    // only through its submit button, HTML's implicit submission)
    let state = focus(&mut ui, Some("pass"));
    let form = state.form.expect("a form");
    let (user, seen, pass) = (node(&ui, "user"), node(&ui, "seen"), node(&ui, "pass"));
    // not the hidden input (it is no text field), not the disabled one
    assert_eq!(form.fields.iter().map(|f| (f.id, f.readonly)).collect::<Vec<_>>(), [(user.0, true), (seen.0, true), (pass.0, false)]);
    assert_eq!((form.fields[0].hints.autofill.as_str(), form.fields[0].text.as_str()), ("username", "ada@example.org"));
    assert_eq!(form.fields[0].rect, [0.0; 4], "not shown: no box");
    assert!(form.fields[1].rect[2] > 0.0);
    assert_eq!(form.focused, Some(2));
    // a fill that aims at a read-only field does nothing
    for n in [user, seen] {
        assert!(ui.autofill_input(n, "someone@else.org", None).is_empty());
        assert_eq!(ui.get(n, "text").unwrap().as_str(), Some("ada@example.org"));
        assert_ne!(ui.get(n, "autofilled").unwrap(), Value::Bool(true));
    }
    ui.autofill_input(pass, "secret", Some((6, 6)));
    assert_eq!(text(&ui, "pass"), "secret");
    // sent and gone: the system has the user name and the password to save
    enter(&mut ui);
    ui.destroy(node(&ui, "step2")).unwrap();
    assert_eq!(frame(&mut ui).finished, Some(true));
}

#[test]
fn max_length_cuts_what_the_system_gives() {
    let mut ui = load(r#"<box><input id="code" autocomplete="one-time-code" max-length="4"/></box>"#);
    let code = node(&ui, "code");
    focus(&mut ui, Some("code"));
    ui.autofill_input(code, "123456", Some((6, 6)));
    assert_eq!(text(&ui, "code"), "1234");
    // the form has the app's text: the platform writes it back to the system
    assert_eq!(frame(&mut ui).form.unwrap().fields[0].text, "1234");
}

#[test]
fn a_sent_form_that_goes_away_may_be_saved() {
    // Enter in a field of the form: the preset sends the form's submit
    let mut ui = load(LOGIN);
    focus(&mut ui, Some("pass"));
    let a = enter(&mut ui);
    assert!(a.iter().any(|a| &*a.name == "sign-in" && a.event == "submit"), "{a:?}");
    assert_eq!(frame(&mut ui).finished, None, "sent, and still there: a wrong password keeps the form");
    ui.destroy(node(&ui, "login")).unwrap();
    let state = frame(&mut ui);
    assert_eq!((state.finished, state.form), (Some(true), None));
    assert_eq!(frame(&mut ui), Default::default(), "said once");
}

#[test]
fn a_click_on_the_submit_button_sends_the_form() {
    let mut ui = load(LOGIN);
    focus(&mut ui, Some("user"));
    let go = node(&ui, "go");
    let a = ui.activate(go);
    assert!(a.iter().any(|a| a.event == "submit"), "{a:?}");
    ui.destroy(node(&ui, "login")).unwrap();
    assert_eq!(frame(&mut ui).finished, Some(true));
}

#[test]
fn a_form_that_goes_away_unsent_is_forgotten() {
    let mut ui = load(LOGIN);
    focus(&mut ui, Some("user"));
    ui.destroy(node(&ui, "login")).unwrap();
    let state = frame(&mut ui);
    assert_eq!((state.finished, state.form), (Some(false), None));
}

#[test]
fn a_hidden_form_is_gone() {
    let mut ui = load(LOGIN);
    focus(&mut ui, Some("pass"));
    enter(&mut ui);
    ui.set_style(node(&ui, "login"), "display: none").unwrap();
    // (a field without a box is not edited any more)
    ui.focus(None);
    let state = frame(&mut ui);
    assert_eq!((state.finished, state.form), (Some(true), None));
}

#[test]
fn a_field_with_its_own_submit_is_sent_too() {
    let mut ui = load(r#"<box id="page"><input id="code" autocomplete="one-time-code" on-submit="check"/></box>"#);
    focus(&mut ui, Some("code"));
    assert_eq!(enter(&mut ui)[0].event, "submit");
    ui.destroy(node(&ui, "code")).unwrap();
    assert_eq!(frame(&mut ui).finished, Some(true));
}

#[test]
fn the_app_ends_the_form_itself() {
    let mut ui = load(LOGIN);
    focus(&mut ui, Some("pass"));
    // a sign-in by a plain button of the app went through
    ui.finish_autofill(true);
    let state = frame(&mut ui);
    assert_eq!((state.finished, state.form), (Some(true), None));
    // the same field keeps the focus: no new form
    assert_eq!(frame(&mut ui), Default::default());
    // another field is edited: a form again
    let state = focus(&mut ui, Some("user"));
    assert!(state.finished.is_none() && state.form.is_some());
    // the user gives up
    ui.finish_autofill(false);
    assert_eq!(frame(&mut ui).finished, Some(false));
    // without a form: nothing
    ui.finish_autofill(true);
    assert_eq!(frame(&mut ui), Default::default());
}

#[test]
fn the_next_form_starts_with_the_end_of_the_one_before() {
    // a sign-in in two steps: the first form is sent and replaced, and
    // the app focuses the field of the second
    let mut ui = load(
        r#"<link rel="preset" href="html">
           <div id="page">
             <form id="one"><input id="user" autocomplete="username"></form>
           </div>"#,
    );
    focus(&mut ui, Some("user"));
    enter(&mut ui);
    ui.destroy(node(&ui, "one")).unwrap();
    let page = node(&ui, "page");
    let two = ui.add(Some(page), "form", "").unwrap();
    let pass = ui.add(Some(two), "input", "").unwrap();
    ui.set(pass, "autocomplete", "current-password").unwrap();
    ui.set(pass, "password", true).unwrap();
    ui.update(600.0, 900.0);
    ui.focus(Some(pass));
    let state = frame(&mut ui);
    let form = state.form.unwrap();
    assert_eq!((state.finished, form.id, form.focused), (Some(true), two.0, Some(0)));
}
