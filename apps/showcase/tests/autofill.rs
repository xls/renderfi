//! The AutoFill demo (`input/autofill`), headless: each form gives the
//! system (iOS, Android, the web) the right fields through
//! `Ui::autofill_form` (field names, keyboards, passwords, read-only), a
//! sent form goes away and ends with "save", and the desktop store keeps
//! what was sent. The store is in memory here: the tests never touch the
//! user's secret store.

use renderfi::{Action, Input, Key, NodeId, Ui, Value};
use rf_testkit::{Driver, TestApp, node};
use rf_util::Keyboard;
use rf_util::autofill::{Form, FormState};
use rf_widgets::skin::{Scheme, Skin};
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

/// The showcase with the AutoFill demo open, and its four cards.
fn open() -> (TestApp<App>, Vec<NodeId>) {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load(&mut ui, Skin::Default, Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    let i = showcase::demos::find("input/autofill").expect("the demo");
    t.app.0.open(&mut t.ui, i);
    t.settle();
    assert!(t.app.0.problems().is_empty(), "{:?}", t.app.0.problems());
    let cards = t.ui.select(".copy .af-card").unwrap();
    assert_eq!(cards.len(), 4);
    (t, cards)
}

/// The first node of `card` that `selector` finds.
fn find(t: &TestApp<App>, card: NodeId, selector: &str) -> NodeId {
    t.ui.select_in(Some(card), selector, 1).unwrap().first().copied().unwrap_or_else(|| panic!("no {selector}"))
}

/// The form the system gets after a frame (rf-app asks for it after each
/// frame on iOS, Android and the web).
fn system_form(t: &mut TestApp<App>) -> FormState {
    t.frame();
    t.ui.autofill_form()
}

/// Each field of the form: its field name, keyboard, password, read-only.
fn fields(form: &Form) -> Vec<(&str, Keyboard, bool, bool)> {
    form.fields.iter().map(|f| (f.hints.autofill.as_str(), f.hints.keyboard, f.hints.secure, f.readonly)).collect()
}

fn text(t: &TestApp<App>, n: NodeId) -> String {
    t.ui.get(n, "text").unwrap().as_str().unwrap_or_default().to_string()
}

#[test]
fn the_sign_in_form_goes_to_the_system_and_ends_with_save() {
    let (mut t, cards) = open();
    let card = cards[0];
    let (user, pass) = (find(&t, card, ".af-user"), find(&t, card, ".af-password"));
    t.click(node(user));
    let state = system_form(&mut t);
    let form = state.form.expect("a form while the user name is edited");
    assert_eq!(fields(&form), [("username", Keyboard::Email, false, false), ("current-password", Keyboard::Text, true, false)]);
    assert_eq!(form.focused, Some(0));
    // sent with a field empty: the form stays, nothing is saved yet
    t.click(node(find(&t, card, "button.primary")));
    assert_eq!(system_form(&mut t).finished, None);
    assert!(t.ui.is_displayed(pass));
    // sent right: the form goes away, the system may offer to save it
    t.fill(node(user), "ada@example.org");
    t.fill(node(pass), "hunter2!");
    t.click(node(find(&t, card, "button.primary")));
    t.frame();
    let state = system_form(&mut t);
    assert_eq!((state.finished, state.form.is_none()), (Some(true), true));
    assert!(!t.ui.is_displayed(user));
    assert!(text(&t, find(&t, card, ".af-said")).starts_with("Signed in as ada@example.org."));
    // Sign out: the form comes back, empty
    t.click(node(find(&t, card, ".af-done button")));
    t.frame();
    assert!(t.ui.is_displayed(user));
    assert_eq!((text(&t, user), text(&t, pass)), (String::new(), String::new()));
}

#[test]
fn the_second_step_has_the_user_name_read_only() {
    let (mut t, cards) = open();
    let card = cards[1];
    let email = find(&t, card, ".af-email");
    t.fill(node(email), "ada@example.org");
    let form = system_form(&mut t).form.expect("step 1");
    assert_eq!(fields(&form), [("username", Keyboard::Email, false, false)]);
    t.click(node(find(&t, card, ".step-1 button.primary")));
    t.frame();
    // step 2: the password has the focus, the e-mail is a read-only user name
    let (user, pass) = (find(&t, card, ".step-2 .af-user"), find(&t, card, ".step-2 .af-password"));
    assert!(t.ui.is_displayed(pass) && !t.ui.is_displayed(email));
    let state = system_form(&mut t);
    assert_eq!(state.finished, Some(true), "step 1 was sent and went away");
    let form = state.form.expect("step 2");
    assert_eq!(fields(&form), [("username", Keyboard::Email, false, true), ("current-password", Keyboard::Text, true, false)]);
    assert_eq!((form.fields[0].text.as_str(), form.focused), ("ada@example.org", Some(1)));
    assert_eq!((form.fields[0].id, form.fields[1].id), (user.0, pass.0));
    // a fill that aims at the read-only field does nothing
    assert!(t.ui.autofill_input(user, "someone@else.org", None).is_empty());
    assert_eq!(text(&t, user), "ada@example.org");
    t.fill(node(pass), "hunter2!");
    t.click(node(find(&t, card, ".step-2 button.primary")));
    t.frame();
    assert_eq!(system_form(&mut t).finished, Some(true));
    assert!(text(&t, find(&t, card, ".af-said")).starts_with("Signed in as ada@example.org."));
}

#[test]
fn the_new_account_form_asks_for_a_new_password() {
    let (mut t, cards) = open();
    let card = cards[2];
    let (user, pass) = (find(&t, card, ".af-user"), find(&t, card, ".af-password"));
    t.click(node(pass));
    let form = system_form(&mut t).form.expect("a form");
    assert_eq!(fields(&form), [("username", Keyboard::Email, false, false), ("new-password", Keyboard::Text, true, false)]);
    t.fill(node(user), "grace@example.org");
    t.fill(node(pass), "a long new password");
    t.click(node(find(&t, card, "button.primary")));
    t.frame();
    assert_eq!(system_form(&mut t).finished, Some(true));
    assert!(text(&t, find(&t, card, ".af-said")).starts_with("Account made for grace@example.org."));
}

#[test]
fn the_address_form_has_every_field_name_and_the_desktop_store_keeps_it() {
    let (mut t, cards) = open();
    let card = cards[3];
    let name = find(&t, card, ".af-name");
    t.click(node(name));
    let form = system_form(&mut t).form.expect("a form");
    assert_eq!(
        fields(&form),
        [
            ("name", Keyboard::Text, false, false),
            ("organization", Keyboard::Text, false, false),
            ("given-name", Keyboard::Text, false, false),
            ("family-name", Keyboard::Text, false, false),
            ("email", Keyboard::Email, false, false),
            ("tel", Keyboard::Tel, false, false),
            ("street-address", Keyboard::Text, false, false),
            ("postal-code", Keyboard::Text, false, false),
            ("country-name", Keyboard::Text, false, false),
            ("one-time-code", Keyboard::Numeric, false, false),
        ]
    );
    let inputs: Vec<NodeId> = form.fields.iter().map(|f| NodeId(f.id)).collect();
    for (&n, v) in inputs.iter().zip(["Ada Lovelace", "Analytical Engines Ltd", "Ada", "Lovelace", "ada@example.org", "+44 20 7946 0000", "12 St James's Square", "SW1Y 4JH", "United Kingdom", "123456"]) {
        t.fill(node(n), v);
    }
    t.click(node(find(&t, card, "button.primary")));
    t.frame();
    assert_eq!(system_form(&mut t).finished, Some(true));
    assert!(text(&t, find(&t, card, ".af-said")).starts_with("Sent. Thank you, Ada Lovelace."));
    // the desktop store (in memory) kept the address, not the code
    let store = t.app.0.widgets.autofill().expect("the demo turned the store on");
    let kept: Vec<String> = store.entries().iter().flat_map(|e| e.values.iter().map(|(k, v)| format!("{k}={v}"))).collect();
    assert!(kept.contains(&"postal-code=SW1Y 4JH".to_string()), "{kept:?}");
    assert!(!kept.iter().any(|k| k.starts_with("one-time-code")), "{kept:?}");
    // the form again, empty; a pick from the list fills the address and
    // the filled fields match :autofill
    t.click(node(find(&t, card, ".af-done button")));
    t.frame();
    assert_eq!(text(&t, name), "");
    t.click(node(name));
    t.type_text("Ada");
    t.settle();
    t.key(Key::Down);
    t.key(Key::Enter);
    t.settle();
    assert_eq!(text(&t, name), "Ada Lovelace");
    let zip = inputs[7];
    assert_eq!(text(&t, zip), "SW1Y 4JH");
    assert_eq!(t.ui.get(zip, "autofilled").unwrap(), Value::Bool(true));
    // (the code is never kept: no pick fills it)
    let tint = t.computed(&node(zip), "border-color");
    let plain = t.computed(&node(inputs[9]), "border-color");
    assert_ne!(tint, plain, ":autofill gives the field its own look");
}
