//! A sign-in that keeps the user's login in the system's store, and the
//! system's password picker.
//!
//!   cargo run -p rf-services --features credentials --example credentials
//!
//! It runs on the memory store (`--system`: the system's store, under the
//! service `org.renderfi.example.credentials`, removed again at the end).
//! The tests run the same `Login` code on a `MemoryStore`.

use rf_services::credentials::SystemStore;
use rf_services::{Event, MemoryStore, Options, ParentWindow, RequestId, SecretStore, Services};

// region: login
/// The login part of an app. It takes any `SecretStore`: the system's in
/// the app, a `MemoryStore` in tests.
pub struct Login<'a> {
    store: &'a dyn SecretStore,
    service: String,
    picking: Option<RequestId>,
    /// The signed-in account.
    pub account: Option<String>,
}

impl<'a> Login<'a> {
    pub fn new(store: &'a dyn SecretStore, service: &str) -> Login<'a> {
        Login { store, service: service.into(), picking: None, account: None }
    }

    /// After a sign-in worked: keep the password for the next start.
    pub fn remember(&mut self, account: &str, password: &str) -> Result<(), rf_services::Error> {
        self.store.set(&self.service, account, password.as_bytes())?;
        self.account = Some(account.into());
        Ok(())
    }

    /// At the start: the first saved login, if there is one.
    pub fn saved(&self) -> Result<Option<(String, Vec<u8>)>, rf_services::Error> {
        let Some(account) = self.store.list(&self.service)?.into_iter().next() else { return Ok(None) };
        Ok(self.store.get(&self.service, &account)?.map(|secret| (account, secret)))
    }

    /// Sign out: forget the password.
    pub fn forget(&mut self) -> Result<(), rf_services::Error> {
        if let Some(a) = self.account.take() {
            self.store.delete(&self.service, &a)?;
        }
        Ok(())
    }

    /// The "Use a saved password" button: the system's picker, where
    /// there is one (`rf_services::can_pick_password`).
    pub fn pick(&mut self, services: &mut Services) {
        self.picking = Some(services.pick_password(ParentWindow::None));
    }

    /// An event of the services: the picked login fills the form.
    pub fn event(&mut self, e: &Event) -> Option<(String, String)> {
        match e {
            Event::Password { request, account, password } if Some(*request) == self.picking && !account.is_empty() => {
                self.picking = None;
                Some((account.clone(), password.as_str()?.to_string()))
            }
            Event::Password { request, .. } | Event::Failed { request, .. } if Some(*request) == self.picking => {
                self.picking = None;
                None
            }
            _ => None,
        }
    }
}
// endregion

fn main() {
    let system = std::env::args().any(|a| a == "--system");
    let memory = MemoryStore::new();
    let system_store = SystemStore::new();
    let store: &dyn SecretStore = if system { &system_store } else { &memory };
    let mut login = Login::new(store, "org.renderfi.example.credentials");
    login.remember("ada", "correct horse").expect("the store works");
    println!("saved: {:?}", login.saved().map(|s| s.map(|(a, p)| (a, p.len()))));
    login.forget().expect("the store works");
    println!("after sign out: {:?}", login.saved().map(|s| s.is_some()));

    let mut services = Services::new(Options::new("org.renderfi.example", "Example"));
    login.pick(&mut services);
    for e in services.take_events() {
        println!("picker: {:?}", login.event(&e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_kept_and_forgotten() {
        let store = MemoryStore::new();
        let mut login = Login::new(&store, "org.example.Notes");
        assert_eq!(login.saved().unwrap(), None);
        login.remember("ada", "pw").unwrap();
        assert_eq!(login.saved().unwrap(), Some(("ada".to_string(), b"pw".to_vec())));
        login.forget().unwrap();
        assert_eq!(login.saved().unwrap(), None);
    }
}
