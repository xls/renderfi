//! `Ui::text_input_hints`: what the keyboard on the screen should be like
//! for the focused field, from its attributes (plain RFML and the HTML
//! preset).

use crate::*;

fn load(src: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    ui
}

fn focused(ui: &mut Ui, name: &str) -> TextInputHints {
    let node = ui.find(name).unwrap_or_else(|| panic!("no #{name}"));
    ui.focus(Some(node));
    ui.update(600.0, 900.0);
    ui.text_input_hints().unwrap_or_else(|| panic!("#{name} takes no text"))
}

#[test]
fn no_field_no_hints() {
    let ui = load(r#"<box><input id="a"/></box>"#);
    assert_eq!(ui.text_input_hints(), None);
}

#[test]
fn plain_rfml_fields_take_the_html_attributes() {
    let mut ui = load(
        r#"<box>
             <input id="plain"/>
             <input id="code" inputmode="numeric" enterkeyhint="done" autocomplete="one-time-code"/>
             <input id="name" autocapitalize="words" autocorrect="off"/>
             <input id="secret" password="true"/>
             <input id="nospell" spellcheck="false"/>
             <textarea id="notes" enterkeyhint="send"/>
           </box>"#,
    );
    assert_eq!(focused(&mut ui, "plain"), TextInputHints { autocorrect: true, ..TextInputHints::default() });
    let code = focused(&mut ui, "code");
    assert_eq!((code.keyboard, code.enter, code.autofill.as_str()), (Keyboard::Numeric, EnterKey::Done, "one-time-code"));
    let name = focused(&mut ui, "name");
    assert_eq!((name.capitalize, name.autocorrect), (Capitalize::Words, false));
    let secret = focused(&mut ui, "secret");
    assert!(secret.secure && !secret.autocorrect, "{secret:?}");
    // `spellcheck` is a boolean property of its own
    assert!(!focused(&mut ui, "nospell").autocorrect);
    let notes = focused(&mut ui, "notes");
    assert!(notes.multiline && notes.enter == EnterKey::Send, "{notes:?}");
}

#[test]
fn html_preset_inputs_pick_the_keyboard_by_type() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
           <div>
             <input id="mail" type="email" enterkeyhint="send" autocomplete="email">
             <input id="site" type="url">
             <input id="find" type="search">
             <input id="pw" type="password" autocomplete="current-password">
           </div>"#,
    );
    let mail = focused(&mut ui, "mail");
    assert_eq!((mail.keyboard, mail.enter, mail.capitalize, mail.autocorrect, mail.autofill.as_str()), (Keyboard::Email, EnterKey::Send, Capitalize::None, false, "email"));
    assert_eq!(focused(&mut ui, "site").keyboard, Keyboard::Url);
    let find = focused(&mut ui, "find");
    assert_eq!((find.keyboard, find.enter), (Keyboard::Search, EnterKey::Search));
    let pw = focused(&mut ui, "pw");
    assert!(pw.secure && pw.autofill == "current-password", "{pw:?}");
}

/// `:autofill` (and the old `:-webkit-autofill`): a field autofill filled
/// in (`autofilled`), until the user edits it.
#[test]
fn autofill_matches_until_the_user_edits() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("app", "input:autofill { background-color: #ff0000 } #b:-webkit-autofill { border-color: #00ff00 } input { border-width: 1px }").unwrap();
    let root = ui.load_markup(r#"<box><input id="a" autocomplete="email"/><input id="b"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    assert_ne!(ui.layout(a).unwrap().style.paint.background, 0xFFFF_0000);
    for n in [a, b] {
        ui.set(n, "text", "ada@example.org").unwrap();
        ui.set(n, "autofilled", true).unwrap();
    }
    ui.update(600.0, 400.0);
    assert_eq!(ui.layout(a).unwrap().style.paint.background, 0xFFFF_0000, ":autofill");
    assert_eq!(ui.layout(b).unwrap().style.paint.background, 0xFFFF_0000, ":autofill");
    assert_eq!(ui.layout(b).unwrap().style.paint.border_color, 0xFF00_FF00, ":-webkit-autofill");
    // the user types: the field is the user's now
    ui.focus(Some(a));
    ui.update(600.0, 400.0);
    ui.input(Input::Text("x".into()));
    ui.update(600.0, 400.0);
    assert_eq!(ui.get(a, "autofilled").unwrap(), Value::Bool(false));
    assert_ne!(ui.layout(a).unwrap().style.paint.background, 0xFFFF_0000, "edited: not :autofill");
    assert_eq!(ui.layout(b).unwrap().style.paint.background, 0xFFFF_0000, "the other field keeps it");
}
