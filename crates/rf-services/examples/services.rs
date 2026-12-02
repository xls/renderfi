//! Desktop services in an app: a file dialog, a notification with a
//! button, opening a folder, sharing, single instance and URL schemes.
//!
//!   cargo run -p rf-services --example services -- [--register | --unregister]
//!
//! It opens a real dialog and a real notification on your desktop. The
//! tests (tests/linux.rs) run the same `Notes` code against fake services
//! on a private bus.

use rf_services::{Claim, Event, FileDialog, FileType, Launch, Notification, Options, Registration, RequestId, Services, Share};
use std::path::{Path, PathBuf};
use std::time::Duration;

// region: services
/// The parts of a notes app that use desktop services.
pub struct Notes {
    pub services: Services,
    open: Option<RequestId>,
    saved: Option<(RequestId, PathBuf)>,
    /// What the app opened, for the tests.
    pub opened: Vec<String>,
}

impl Notes {
    pub fn new(services: Services) -> Notes {
        Notes { services, open: None, saved: None, opened: Vec::new() }
    }

    /// File > Open…: the answer comes later, as an event.
    pub fn open_dialog(&mut self) {
        let dialog = FileDialog::new("Open a note").filter("Notes", &["*.txt", "*.md"]).filter("All files", &["*"]).multiple();
        self.open = Some(self.services.open_files(&dialog));
    }

    /// After File > Save: say so, with a button that shows the folder.
    pub fn saved(&mut self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let id = self.services.notify(&Notification::new("Note saved", &name).icon("document-save").action("show", "Show folder"));
        self.saved = Some((id, path));
    }

    /// Each turn of the event loop. Returns true when something happened.
    pub fn events(&mut self) -> bool {
        let events = self.services.take_events();
        for e in &events {
            match e {
                Event::Files { request, paths } if Some(*request) == self.open => {
                    // empty when the dialog was cancelled
                    self.opened.extend(paths.iter().map(|p| p.display().to_string()));
                }
                Event::NotificationAction { request, action } if action == "show" && self.saved.as_ref().is_some_and(|s| s.0 == *request) => {
                    let folder = self.saved.as_ref().and_then(|s| s.1.parent()).map(PathBuf::from).unwrap_or_default();
                    if let Err(e) = self.services.open_path(&folder) {
                        eprintln!("cannot open {}: {e}", folder.display());
                    }
                }
                // a second launch, a notes:// link or a file from the file manager
                Event::Launch(launch) => self.opened.extend(launch.urls.iter().cloned()),
                Event::Failed { error, .. } => eprintln!("{error}"),
                _ => {}
            }
        }
        !events.is_empty()
    }
}
// endregion

// region: share
/// Share…: the note as a file, with its name as the text. Where the system
/// has no share sheet (the desktop), the app hides the menu item.
pub fn share_note(services: &mut Services, path: &Path) -> Option<RequestId> {
    if !rf_services::can_share() {
        return None;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // the answer: Event::Shared when the sheet was shown, or Event::Failed
    Some(services.share(&Share::new().title("A note").text(&name).file(path)))
}
// endregion

fn main() {
    // region: single-instance
    let mut options = Options::new("org.example.Notes", "Notes");
    options.url_schemes = vec!["notes".into()];
    let mut services = Services::new(options);
    // first thing: is the app running already?
    let launch = match services.single_instance() {
        Ok(Claim::Primary(launch)) => launch,
        Ok(Claim::Forwarded) => return, // the running instance got our arguments
        Err(e) => {
            eprintln!("single instance: {e}");
            Launch::current(&services.options().url_schemes)
        }
    };
    // with rf-platform: let waker = platform.waker(); services.set_waker(move || waker.wake());
    // endregion

    // region: register
    if std::env::args().any(|a| a == "--register" || a == "--unregister") {
        let mut r = Registration::new("org.example.Notes", "Notes");
        r.schemes = vec!["notes".into()];
        r.file_types = vec![FileType { mime: "application/x-example-note".into(), extensions: vec!["note".into()], description: "Note".into() }];
        let done = if std::env::args().any(|a| a == "--register") { rf_services::register(&r) } else { rf_services::unregister(&r) };
        if let Err(e) = done {
            eprintln!("{e}");
        }
        return;
    }
    // endregion

    println!("started with {:?}", launch.urls);
    let (tx, rx) = std::sync::mpsc::channel();
    services.set_waker(move || {
        let _ = tx.send(());
    });
    let mut notes = Notes::new(services);
    notes.open_dialog();
    // a small event loop: wait for wake-ups, then look at the events
    while rx.recv_timeout(Duration::from_secs(120)).is_ok() {
        if notes.events() && !notes.opened.is_empty() {
            println!("opened: {:?}", notes.opened);
            let path = PathBuf::from(notes.opened.remove(0));
            share_note(&mut notes.services, &path);
            notes.saved(path);
        }
    }
}
