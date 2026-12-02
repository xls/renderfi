//! Desktop autofill (feature `autofill`): what the user submitted in
//! fields with an `autocomplete` field name shows again under the field,
//! and a pick fills the form.

use renderfi::{Key, Modifiers, Value};
use rf_services::autofill::Autofill;
use rf_services::{MemoryStore, SecretStore};
use std::sync::Arc;
use rf_testkit::id;

mod common;
use common::{Test, WidgetTest};

const FORM: &str = r##"<link rel="preset" href="html">
<style>input:autofill { background-color: #ffff00 }</style>
<div>
  <form id="f" on-submit="sent">
    <input id="name" autocomplete="shipping name" on-change="name-typed">
    <input id="street" autocomplete="shipping address-line1">
    <input id="zip" autocomplete="shipping postal-code">
    <input id="mail" autocomplete="email">
    <input id="pw" type="password" autocomplete="current-password">
    <input id="code" autocomplete="one-time-code">
    <input id="note" autocomplete="off">
    <button id="send">Send</button>
  </form>
</div>"##;

/// The secret store the autofill store keeps its entries in (the system's
/// in an app; here one in memory that outlives the app, so a second app
/// "runs again").
type Vault = Arc<dyn SecretStore>;

const APP: &str = "org.example.Shop";

fn vault() -> Vault {
    Arc::new(MemoryStore::new())
}

/// The form with autofill on a store in `vault`.
fn open(vault: &Vault) -> Test {
    let mut t = Test::open(FORM);
    let (widgets, ui) = (&mut t.app, &mut t.ui);
    // region: turn-on
    // the entries are kept in a secret store: the system's in an app
    // (`rf_services::credentials::SystemStore`), here one in memory
    let store = Autofill::open(vault.clone(), "org.example.Shop");
    widgets.set_autofill(ui, Some(store));
    // endregion
    t
}

fn text(t: &Test, n: &str) -> String {
    t.ui.get(t.by_id(n), "text").unwrap().as_str().unwrap_or_default().to_string()
}

fn filled(t: &Test, n: &str) -> bool {
    t.ui.get(t.by_id(n), "autofilled") == Ok(Value::Bool(true))
}

/// Type into the form and send it.
fn submit(vault: &Vault, values: &[(&str, &str)]) {
    let mut t = open(vault);
    for (n, v) in values {
        t.fill(id(n), v);
    }
    t.click(id("send"));
    assert!(t.take_log().iter().any(|a| &*a.name == "sent" && a.event == "submit"), "the form was sent");
}

#[test]
fn typed_values_come_back_and_a_pick_fills_the_address() {
    let vault = vault();
    submit(&vault, &[("name", "Ada Lovelace"), ("street", "12 St James's Square"), ("zip", "SW1Y 4JH"), ("mail", "ada@example.org"), ("pw", "hunter2"), ("code", "123456"), ("note", "private")]);
    // kept: the address as one entry, the e-mail as another; no password,
    // no code, nothing of the field with autocomplete="off"
    let store = Autofill::open(vault.clone(), APP);
    let kept: Vec<String> = store.entries().iter().flat_map(|e| e.values.iter().map(|(k, v)| format!("{}:{k}={v}", e.group))).collect();
    assert_eq!(kept, ["shipping:name=Ada Lovelace", "shipping:address-line1=12 St James's Square", "shipping:postal-code=SW1Y 4JH", ":email=ada@example.org"]);

    // the app runs again: the list shows under the field when it is clicked
    let mut t = open(&vault);
    t.click(id("zip"));
    assert_eq!(t.row_texts(), ["SW1Y 4JH"]);
    let popup = t.rect_of(t.popup().unwrap());
    let field = t.rect_of(t.by_id("zip"));
    assert!(popup.y >= field.y + field.height - 0.5, "under the field: {popup:?} {field:?}");
    // a letter that fits no value closes it, Backspace brings it back
    t.type_text("x");
    assert_eq!(t.popup(), None);
    t.key(Key::Backspace);
    assert_eq!(t.row_texts(), ["SW1Y 4JH"]);
    // Down and Enter take it: the address fills in, the other group does not
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(t.popup(), None);
    assert_eq!((text(&t, "name"), text(&t, "street"), text(&t, "zip")), ("Ada Lovelace".into(), "12 St James's Square".into(), "SW1Y 4JH".into()));
    assert_eq!(text(&t, "mail"), "");
    assert!(filled(&t, "name") && filled(&t, "zip") && !filled(&t, "mail"));
    // :autofill shows it; an edit by the user ends it for that field
    t.expect(id("name")).computed("background-color", "#ffff00");
    t.key(Key::Backspace);
    assert!(!filled(&t, "zip") && filled(&t, "name"));
    assert_eq!(text(&t, "zip"), "SW1Y 4J");
}

#[test]
fn a_click_on_a_row_picks_it_and_typed_fields_stay() {
    let vault = vault();
    submit(&vault, &[("name", "Ada Lovelace"), ("zip", "SW1Y 4JH")]);
    submit(&vault, &[("name", "Charles Babbage"), ("zip", "W1 1AA")]);
    let mut t = open(&vault);
    t.fill(id("zip"), "1");
    t.click(id("name"));
    assert_eq!(t.row_texts(), ["Charles Babbage", "Ada Lovelace"], "the last used first");
    // a word inside the value fits too
    t.type_text("lov");
    assert_eq!(t.row_texts(), ["Ada Lovelace"]);
    let row = t.rows()[0];
    let at = t.center_of(row);
    t.click(at);
    assert_eq!(text(&t, "name"), "Ada Lovelace");
    assert_eq!(text(&t, "zip"), "1", "a field the user typed in is left alone");
    assert!(t.take_log().iter().any(|a| &*a.name == "name-typed" && a.event == "change"), "the field sent its change");
}

#[test]
fn enter_without_a_highlight_submits_and_escape_closes() {
    let vault = vault();
    submit(&vault, &[("mail", "ada@example.org")]);
    let mut t = open(&vault);
    t.click(id("mail"));
    assert_eq!(t.row_texts(), ["ada@example.org"]);
    t.key(Key::Escape);
    assert_eq!(t.popup(), None);
    assert!(t.ui.editing().is_some(), "Escape closes only the list");
    t.key(Key::Down);
    assert_eq!(t.row_texts(), ["ada@example.org"], "Down shows it again");
    t.key(Key::Escape);
    t.type_text("bob@example.org");
    let sent = t.key(Key::Enter);
    assert!(sent.0.iter().any(|a| &*a.name == "sent"), "Enter submits: {:?}", sent.0);
    assert_eq!(Autofill::open(vault, APP).suggest("", "email", "", 8).len(), 2);
}

#[test]
fn shift_delete_and_clear_take_values_away() {
    let vault = vault();
    submit(&vault, &[("mail", "ada@example.org")]);
    submit(&vault, &[("mail", "bob@example.org")]);
    let mut t = open(&vault);
    t.click(id("mail"));
    assert_eq!(t.row_texts(), ["bob@example.org", "ada@example.org"]);
    t.key(Key::Down);
    t.key_with(Key::Delete, Modifiers { shift: true, ..Modifiers::default() });
    assert_eq!(t.row_texts(), ["ada@example.org"]);
    assert_eq!(text(&t, "mail"), "", "the field is not touched");
    t.app.autofill().unwrap().clear();
    t.key(Key::Escape);
    t.click(id("zip"));
    t.click(id("mail"));
    assert_eq!(t.popup(), None, "nothing left");
    assert!(Autofill::open(vault, APP).entries().is_empty());
}

#[test]
fn the_contact_card_is_offered_and_not_kept() {
    let vault = vault();
    let mut t = open(&vault);
    t.app.autofill().unwrap().set_contact(vec![("name".into(), "Ada Lovelace".into()), ("email".into(), "ada@example.org".into()), ("postal-code".into(), "SW1Y 4JH".into())]);
    t.click(id("name"));
    assert_eq!(t.row_texts(), ["Ada Lovelace"]);
    t.key(Key::Down);
    t.key(Key::Enter);
    // the card has no group: it fills the shipping fields of the form too
    assert_eq!(text(&t, "zip"), "SW1Y 4JH");
    assert!(Autofill::open(vault, APP).entries().is_empty(), "the card is never stored");
}

#[test]
fn without_a_store_nothing_shows() {
    let vault = vault();
    submit(&vault, &[("mail", "ada@example.org")]);
    let mut t = Test::open(FORM);
    t.click(id("mail"));
    assert_eq!(t.popup(), None);
    t.app.set_autofill(&mut t.ui, Some(Autofill::open(vault.clone(), APP)));
    t.frame();
    assert_eq!(t.row_texts(), ["ada@example.org"], "a field focused before shows its list at the next frame");
    t.app.set_autofill(&mut t.ui, None);
    assert_eq!(t.popup(), None, "off again: the list goes");
}
