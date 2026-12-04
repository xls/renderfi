//! The code behind the AutoFill demo (`assets/demos/input/autofill`).
//! Each form of the demo is in an `.af-card`. A sent form goes away (the
//! card gets the class `done`), so iOS, Android and the browser may offer
//! to save what was typed; a button brings the form back, empty.
//!
//! | action | what it does |
//! |---|---|
//! | `af.signin`, `af.signup`, `af.contact` | the form was sent (`on-submit`): a line says so and the form goes away |
//! | `af.next` | step 1 of the sign-in in two steps: the e-mail goes into the read-only user name field of step 2, which shows |
//! | `af.back` | step 2 goes back to step 1 |
//! | `af.again` | the form comes back, empty (Sign out, Start again) |
//!
//! On the desktop the demo turns on renderfi's own autofill store
//! (`Widgets::set_autofill`, rf-widgets feature `autofill`) when it opens
//! the first time. The window app keeps its entries in the system's
//! secret store ([`AutofillDemo::use_system_store`]); the tests keep
//! them in memory, so they never touch the user's secrets.

use crate::ancestors;
use renderfi::{Action, NodeId, Ui};
use rf_widgets::Widgets;

/// The app id the store's entries are kept under.
#[cfg(not(target_arch = "wasm32"))]
const APP_ID: &str = "renderfi.showcase";

/// The state of the AutoFill demo.
#[derive(Default)]
pub struct AutofillDemo {
    /// Keep the store's entries in the system's secret store (else in
    /// memory, while the app runs).
    system_store: bool,
}

impl AutofillDemo {
    /// Keep the desktop store's entries in the system's secret store (the
    /// Keychain, the Credential Manager, the Secret Service). Only the
    /// window app calls this.
    pub fn use_system_store(&mut self) {
        self.system_store = true;
    }

    /// The stage was built: when the demo is on it, turn the desktop store
    /// on (once).
    pub fn fill(&mut self, ui: &mut Ui, widgets: &mut Widgets, root: NodeId) {
        if crate::feature_demo::with_class(ui, root, "af-card").is_empty() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if widgets.autofill().is_none() {
            use rf_services::{MemoryStore, SecretStore};
            use std::sync::Arc;
            let secrets: Arc<dyn SecretStore> = if self.system_store { Arc::new(rf_services::credentials::SystemStore::new()) } else { Arc::new(MemoryStore::new()) };
            let store = rf_services::autofill::Autofill::open(secrets, APP_ID);
            widgets.set_autofill(ui, Some(store));
        }
        // (a browser fills the web build's fields itself)
        #[cfg(target_arch = "wasm32")]
        let _ = (widgets, self.system_store);
    }

    /// An action of the demo. True when it was one.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let said = match &*a.name {
            "af.signin" => format!("Signed in as {}. The form is gone, so the system may offer to save the password.", text_in(ui, a.node, ".af-user")),
            "af.signup" => format!("Account made for {}. The system may offer to save the new password.", text_in(ui, a.node, ".af-user")),
            "af.contact" => format!("Sent. Thank you, {}. On the desktop, type in a field again: the list under it shows what you sent.", text_in(ui, a.node, ".af-name")),
            "af.next" => {
                let Some(card) = card_of(ui, a.node) else { return true };
                let email = text_in(ui, a.node, ".af-email");
                if let Some(user) = find_in(ui, card, ".af-user") {
                    let _ = ui.set(user, "text", email);
                }
                let _ = ui.set_class(card, "step2", true);
                if let Some(pass) = find_in(ui, card, ".af-password") {
                    ui.focus(Some(pass));
                }
                return true;
            }
            "af.back" => {
                if let Some(card) = card_of(ui, a.node) {
                    let _ = ui.set_class(card, "step2", false);
                }
                return true;
            }
            "af.again" => {
                if let Some(card) = card_of(ui, a.node) {
                    clear(ui, card);
                    let _ = ui.set_class(card, "done", false);
                    let _ = ui.set_class(card, "step2", false);
                }
                return true;
            }
            _ => return false,
        };
        if let Some(card) = card_of(ui, a.node) {
            if let Some(line) = find_in(ui, card, ".af-said") {
                let _ = ui.set(line, "text", said);
            }
            // the sent form goes away: the system hears that it was sent
            let _ = ui.set_class(card, "done", true);
            ui.focus(None);
        }
        true
    }
}

/// The `.af-card` around `node`.
fn card_of(ui: &Ui, node: NodeId) -> Option<NodeId> {
    std::iter::once(node).chain(ancestors(ui, node)).find(|&n| ui.has_class(n, "af-card"))
}

/// The first node in `card` that `selector` finds.
fn find_in(ui: &Ui, card: NodeId, selector: &str) -> Option<NodeId> {
    ui.select_in(Some(card), selector, 1).ok()?.first().copied()
}

/// The text of the field `selector` in the card of `node`.
fn text_in(ui: &Ui, node: NodeId, selector: &str) -> String {
    let field = card_of(ui, node).and_then(|card| find_in(ui, card, selector));
    field.and_then(|f| ui.get(f, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// Empty every field of the card.
fn clear(ui: &mut Ui, card: NodeId) {
    for field in crate::of_type(ui, card, "input") {
        let _ = ui.set(field, "text", "");
        let _ = ui.set(field, "autofilled", false);
    }
}
