//! A sign-in that keeps the user's login in the system's store, the
//! system's password picker, and "sign in with Face ID".
//!
//!   cargo run -p rf-services --features credentials --example credentials
//!
//! It runs on the memory store (`--system`: the system's store, under the
//! service `org.renderfi.example.credentials`, removed again at the end).
//! The tests run the same `Login` code on a `MemoryStore`. The Face ID
//! part runs on a `FakeBiometrics` here (`--system`: the system's, which
//! asks for real on a phone or a Mac with Touch ID).

use rf_services::credentials::SystemStore;
use rf_services::{BiometricAnswer, BiometricInfo, BiometricStatus, Biometry, Event, FakeBiometrics, MemoryStore, Options, ParentWindow, RequestId, Secret, SecretStore, Services};
use std::sync::Arc;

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

// region: face-id
/// "Sign in with Face ID": the app's token stays behind the user's face
/// or finger. Each call starts a request; the services run it on a worker
/// thread (a prompt never blocks the UI), and the answers come as events.
#[derive(Default)]
pub struct FaceId {
    /// What the device has, and if a token is kept: show the button only
    /// when `biometry` is not `None` and `saved` is true.
    pub status: BiometricStatus,
    asking: Option<RequestId>,
}

const SERVICE: &str = "org.example.Notes";

impl FaceId {
    /// At the start: ask what the device has (never prompts).
    pub fn check(&mut self, services: &mut Services, account: &str) {
        services.biometric(&BiometricInfo::status(SERVICE, account));
    }

    /// After a sign-in with the password: keep the token (no prompt).
    pub fn keep(&mut self, services: &mut Services, account: &str, token: &str) {
        services.biometric(&BiometricInfo::set(SERVICE, account, token));
    }

    /// The "Sign in with Face ID" button: the system asks the user.
    pub fn sign_in(&mut self, services: &mut Services, account: &str) {
        self.asking = Some(services.biometric(&BiometricInfo::get(SERVICE, account, "Sign in to Notes")));
    }

    /// Sign out: the token goes.
    pub fn forget(&mut self, services: &mut Services, account: &str) {
        services.biometric(&BiometricInfo::delete(SERVICE, account));
        self.status.saved = false;
    }

    /// An event of the services: the token, when the user passed.
    pub fn event(&mut self, e: &Event) -> Option<Secret> {
        match e {
            Event::Biometric { answer: BiometricAnswer::Status(status), .. } => {
                self.status = *status;
                None
            }
            Event::Biometric { answer: BiometricAnswer::Saved, .. } => {
                self.status.saved = true;
                None
            }
            Event::Biometric { request, answer } if Some(*request) == self.asking => {
                self.asking = None;
                match answer {
                    BiometricAnswer::Secret(token) => Some(token.clone()),
                    // the token is gone (another finger was enrolled): sign
                    // in with the password again
                    BiometricAnswer::Missing => {
                        self.status.saved = false;
                        None
                    }
                    // cancelled: the password form stays
                    _ => None,
                }
            }
            Event::Failed { request, .. } if Some(*request) == self.asking => {
                self.asking = None;
                None
            }
            _ => None,
        }
    }
}
// endregion

/// Waits for the services' events (the biometric worker answers soon).
fn events(services: &mut Services, face_id: &mut FaceId) -> Option<Secret> {
    let mut token = None;
    for _ in 0..100 {
        for e in services.take_events() {
            token = face_id.event(&e).or(token);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    token
}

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

    if !system {
        services.set_biometric_store(Arc::new(FakeBiometrics::new(Biometry::FaceId)));
    }
    let mut face_id = FaceId::default();
    face_id.check(&mut services, "ada");
    events(&mut services, &mut face_id);
    println!("biometry: {:?}", face_id.status);
    if face_id.status.biometry != Biometry::None {
        face_id.keep(&mut services, "ada", "token");
        events(&mut services, &mut face_id);
        face_id.sign_in(&mut services, "ada");
        println!("signed in with a token of {:?}", events(&mut services, &mut face_id).map(|t| t.bytes().len()));
        face_id.forget(&mut services, "ada");
        events(&mut services, &mut face_id);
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

    // region: face-id-test
    #[test]
    fn a_cancelled_face_id_keeps_the_password_form() {
        let fake = Arc::new(FakeBiometrics::new(Biometry::FaceId));
        let mut services = Services::new(Options::new("org.example.Notes", "Notes"));
        services.set_biometric_store(fake.clone());
        let mut face_id = FaceId::default();
        face_id.keep(&mut services, "ada", "token");
        events(&mut services, &mut face_id);
        assert!(face_id.status.saved);

        fake.answer_next(rf_services::FakePrompt::Cancel); // the next prompt is cancelled
        face_id.sign_in(&mut services, "ada");
        assert_eq!(events(&mut services, &mut face_id), None);
        face_id.sign_in(&mut services, "ada"); // this one passes
        assert_eq!(events(&mut services, &mut face_id), Some("token".into()));
        assert_eq!(fake.prompts(), ["Sign in to Notes", "Sign in to Notes"]);
    }
    // endregion
}
