//! rf-services: desktop services for renderfi apps.
//!
//! - **File dialogs**: open (one or many files, with filters), save (with a
//!   suggested name) and choose a folder: [`Services::open_files`],
//!   [`Services::save_file`], [`Services::choose_folder`].
//! - **Notifications** with a title, body, icon and buttons, and events
//!   when the user clicks them: [`Services::notify`].
//! - **Single instance**: a second launch gives its arguments and working
//!   folder to the first one and exits: [`Services::single_instance`].
//! - **URL schemes and file types** (`myapp://...`, `.myfile`): an install
//!   helper, [`register`], and the URLs as [`Launch`] events.
//! - **Open a URL or a file** with the default app: [`Services::open_url`],
//!   [`Services::open_path`]. Only the schemes in
//!   [`Options::allowed_schemes`] are opened.
//! - **Share** text, a link or files with another app through the system's
//!   share sheet (the web's `navigator.share`): [`Services::share`]. Only
//!   iOS, Android and some browsers have one: [`can_share`].
//! - **Autofill** (feature `autofill`): [`autofill::Autofill`] remembers
//!   what the user submitted in fields with an HTML `autocomplete` field
//!   name and offers it again on the desktop; [`Services::me_card`] reads
//!   the user's own contact card on macOS.
//! - **Secrets**: [`SecretStore`], kept in memory ([`MemoryStore`]) or,
//!   with the feature `credentials`, in the system's store
//!   (`credentials::SystemStore`: the Keychain, the Credential Manager,
//!   the Secret Service, the Android Keystore).
//! - **The system's password picker** (feature `credentials`): the user
//!   picks a saved login of the app's associated domain,
//!   [`Services::pick_password`]. Apple systems and Android have one:
//!   [`can_pick_password`].
//! - **Secrets behind biometry** ("sign in with Face ID"): a secret that
//!   only the user's face or finger opens, [`Services::biometric`]. The
//!   Keychain with Face ID, Touch ID or Optic ID on Apple systems, a key
//!   of the Android Keystore with `BiometricPrompt` on Android (feature
//!   `credentials`); none elsewhere. See [`biometric`].
//!
//! # One async API
//!
//! Nothing blocks the UI thread. A call starts the work and returns a
//! [`RequestId`]; the answer comes later as an [`Event`] in the queue
//! ([`Services::take_events`]), and the waker given to
//! [`Services::set_waker`] runs, so a sleeping event loop wakes up. With
//! rf-platform, `rf_app::services` connects the waker for you.
//!
//! Nothing runs until it is used: creating [`Services`] makes one channel.
//! The first call that needs the OS starts the backend (on Linux: one
//! D-Bus connection and two threads).
//!
//! # Backends
//!
//! | | Linux | Windows | macOS |
//! |---|---|---|---|
//! | dialogs | xdg-desktop-portal `FileChooser` | `IFileOpenDialog` / `IFileSaveDialog` on a worker thread | `NSOpenPanel` / `NSSavePanel` as a sheet |
//! | notifications | `org.freedesktop.Notifications` (portal `Notification` in a sandbox) | tray balloon (`Shell_NotifyIcon`) | `UNUserNotificationCenter` (needs an app bundle) |
//! | single instance | unix socket in `$XDG_RUNTIME_DIR` | named mutex and named pipe | unix socket; the bundle also does it |
//! | URL schemes | `.desktop` file and `mimeapps.list` | registry under `HKCU\Software\Classes` | `Info.plist` (see [`register`]) |
//! | open a URL | portal `OpenURI`, else `xdg-open` | `ShellExecuteW` | `NSWorkspace` |
//! | share | no (`Failed`) | no (`Failed`) | no (`Failed`) |
//!
//! | | iOS | Android |
//! |---|---|---|
//! | dialogs | `UIDocumentPickerViewController`; save: a path in the app's Documents folder | the system's document picker (`ACTION_OPEN_DOCUMENT`, copies in the app's cache); save: a path in the app's Documents folder; no folders |
//! | notifications | `UNUserNotificationCenter` | `NotificationManager` (asks for `POST_NOTIFICATIONS` at the first one) |
//! | open a URL | `UIApplication openURL:` | `ACTION_VIEW`; a file as a `content://` URL of the app's own provider |
//! | share | `UIActivityViewController` | `ACTION_SEND` through the chooser |
//!
//! The iOS and Android backends are in `backend/apple/picker.rs` and
//! `backend/android.rs`; their module docs say the details.
//!
//! The web (`wasm32`) has the browser's file picker: open dialogs give
//! `blob:` URLs with the file's name after the `#` (load them with
//! `fetch`); a save dialog answers at once with the suggested name, and
//! [`write_file`] downloads the bytes. Folders and notifications fail
//! there; URLs open in a new tab; [`Services::share`] uses
//! `navigator.share` where the browser has it.
//!
//! ```no_run
//! use rf_services::{Event, FileDialog, Options, Services};
//! let mut services = Services::new(Options::new("org.example.Notes", "Notes"));
//! // services.set_waker(move || waker.wake());
//! let open = services.open_files(&FileDialog::new("Open a note").filter("Notes", &["*.txt", "*.md"]));
//! // later, in the event loop:
//! for e in services.take_events() {
//!     if let Event::Files { request, paths } = e
//!         && request == open
//!     {
//!         println!("chosen: {paths:?}");
//!     }
//! }
//! ```

#[cfg(feature = "autofill")]
pub mod autofill;
mod backend;
pub mod biometric;
#[cfg(feature = "credentials")]
pub mod credentials;
mod instance;
mod register;
mod secret;
mod uri;

pub use biometric::{BiometricAnswer, BiometricInfo, BiometricOp, BiometricStatus, BiometricStore, Biometry, FakeBiometrics, FakePrompt};
pub use instance::{Claim, Launch};
pub use register::{FileType, Registration, register, unregister};
pub use secret::{MemoryStore, Secret, SecretStore, wipe};
pub use uri::{file_url, path_from_file_url, scheme};

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, mpsc};

/// Write `bytes` to `path`, a path from a save dialog. Natively that is
/// `std::fs::write`; on the web the browser downloads the bytes, named
/// after the file name of `path`.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    #[cfg(target_arch = "wasm32")]
    {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "download".into());
        backend::web::download(&name, bytes);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::write(path, bytes).map_err(|e| Error(format!("cannot write {}: {e}", path.display())))
    }
}

/// Names one request; its answer carries the same id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error(e.to_string())
    }
}

/// The window a dialog belongs to. All variants exist on every OS; each
/// backend uses its own and ignores the others (the dialog then has no
/// parent).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ParentWindow {
    #[default]
    None,
    /// Linux: the xdg-desktop-portal window identifier, `x11:<hex id>` or
    /// `wayland:<exported handle>`.
    Portal(String),
    /// Windows: the `HWND`.
    Win32(isize),
    /// macOS: the `NSWindow*`. The dialog opens as a sheet on it.
    AppKit(usize),
}

/// A file type filter in a dialog: a name and patterns like `*.png`. A
/// pattern with a `/` is a MIME type (`image/png`; Linux only, other OSes
/// skip it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<String>,
}

/// What a file dialog shows. Build it with the methods:
/// `FileDialog::new("Open").filter("Images", &["*.png", "*.jpg"]).multiple()`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDialog {
    pub title: String,
    /// The folder it starts in.
    pub folder: Option<PathBuf>,
    /// Save dialogs: the suggested file name.
    pub name: String,
    pub filters: Vec<Filter>,
    /// Open dialogs: more than one file may be chosen.
    pub multiple: bool,
    /// The text of the OK button (empty: the system's).
    pub accept_label: String,
    pub parent: ParentWindow,
}

impl FileDialog {
    pub fn new(title: &str) -> FileDialog {
        FileDialog { title: title.into(), ..Default::default() }
    }
    pub fn filter(mut self, name: &str, patterns: &[&str]) -> FileDialog {
        self.filters.push(Filter { name: name.into(), patterns: patterns.iter().map(|p| p.to_string()).collect() });
        self
    }
    pub fn folder(mut self, folder: impl Into<PathBuf>) -> FileDialog {
        self.folder = Some(folder.into());
        self
    }
    pub fn name(mut self, name: &str) -> FileDialog {
        self.name = name.into();
        self
    }
    pub fn multiple(mut self) -> FileDialog {
        self.multiple = true;
        self
    }
    pub fn accept_label(mut self, label: &str) -> FileDialog {
        self.accept_label = label.into();
        self
    }
    pub fn parent(mut self, parent: ParentWindow) -> FileDialog {
        self.parent = parent;
        self
    }
}

/// A notification. Build it with the methods:
/// `Notification::new("Saved", "scene.rf").action("show", "Show")`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    /// An icon name from the icon theme (Linux) or an absolute file path.
    /// Empty: the app's icon.
    pub icon: String,
    /// Buttons: (action id, label). A click on one gives
    /// [`Event::NotificationAction`] with its id. A click on the
    /// notification itself gives the action `"default"`.
    pub actions: Vec<(String, String)>,
}

impl Notification {
    pub fn new(title: &str, body: &str) -> Notification {
        Notification { title: title.into(), body: body.into(), ..Default::default() }
    }
    pub fn icon(mut self, icon: &str) -> Notification {
        self.icon = icon.into();
        self
    }
    pub fn action(mut self, id: &str, label: &str) -> Notification {
        self.actions.push((id.into(), label.into()));
        self
    }
}

/// What to give to another app through the system's share sheet, like
/// the web's `navigator.share({ title, text, url, files })`. Build it with
/// the methods:
/// `Share::new().text("The plan").url("https://example.org/plan")`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Share {
    /// A title or subject. iOS does not show it.
    pub title: String,
    pub text: String,
    /// A link. On Android it is sent as text, after `text` on a line of
    /// its own (Android has no field for a link).
    pub url: String,
    /// Files. Android shares only files in the app's own folders (its
    /// files and cache folders: `$HOME`, `$XDG_CACHE_HOME`, the paths of
    /// open and save dialogs). On the web they are `blob:` URLs of open
    /// dialogs.
    pub files: Vec<PathBuf>,
}

impl Share {
    pub fn new() -> Share {
        Share::default()
    }
    pub fn title(mut self, title: &str) -> Share {
        self.title = title.into();
        self
    }
    pub fn text(mut self, text: &str) -> Share {
        self.text = text.into();
        self
    }
    pub fn url(mut self, url: &str) -> Share {
        self.url = url.into();
        self
    }
    pub fn file(mut self, path: impl Into<PathBuf>) -> Share {
        self.files.push(path.into());
        self
    }

    /// Why it cannot be shared: nothing in it, or a file that is not
    /// there (not checked on the web, where files are `blob:` URLs).
    fn check(&self) -> Result<(), Error> {
        if self.text.is_empty() && self.url.is_empty() && self.files.is_empty() {
            return Err(Error("nothing to share: the text, the URL and the files are empty".into()));
        }
        if cfg!(not(target_arch = "wasm32"))
            && let Some(p) = self.files.iter().find(|p| !p.is_file())
        {
            return Err(Error(format!("cannot share {}: it is not a file", p.display())));
        }
        Ok(())
    }
}

/// True when this system has a share sheet for [`Services::share`]: iOS,
/// Android, and browsers with `navigator.share`. Elsewhere a share fails.
pub fn can_share() -> bool {
    backend::can_share()
}

/// True when this system has a password picker for
/// [`Services::pick_password`]: macOS 10.15 and iOS 13 or later, Android
/// 14 or later (or with androidx.credentials in the app), and only with
/// the feature `credentials`. Elsewhere a pick fails.
pub fn can_pick_password() -> bool {
    backend::can_pick_password()
}

/// What comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A file dialog closed. `paths` is empty when it was cancelled.
    Files { request: RequestId, paths: Vec<PathBuf> },
    /// A URL or file was handed to its default app.
    Opened { request: RequestId },
    /// The system's share sheet was shown ([`Services::share`]). It does
    /// not say whether the user shared: Android's chooser does not tell.
    /// On the web it comes when `navigator.share` is done; a cancel there
    /// is [`Event::Failed`].
    Shared { request: RequestId },
    /// The user clicked the notification (`action` is `"default"`) or one
    /// of its buttons (the button's id).
    NotificationAction { request: RequestId, action: String },
    /// The notification went away (closed by the user, timed out, or
    /// [`Services::close_notification`]). Not every system says so.
    NotificationClosed { request: RequestId },
    /// The system's password picker closed ([`Services::pick_password`]):
    /// the login the user picked, or an empty account and password when
    /// the user cancelled (or had no saved password to pick).
    Password { request: RequestId, account: String, password: Secret },
    /// A request failed.
    Failed { request: RequestId, error: String },
    /// The app was launched again (single instance), or the OS asked it to
    /// open URLs or files (deep links, file types).
    Launch(Launch),
    /// macOS: the dock icon was clicked while the app runs.
    Reopen,
    /// The user's own contact card ([`Services::me_card`], feature
    /// `autofill`): (field name, value) pairs with the field names of HTML
    /// `autocomplete` (`given-name`, `email`, `tel`, `street-address`,
    /// `postal-code`...). Give them to `autofill::Autofill::set_contact`.
    Contact { request: RequestId, fields: Vec<(String, String)> },
    /// The answer of [`Services::biometric`]. A failure is
    /// [`Event::Failed`].
    Biometric { request: RequestId, answer: BiometricAnswer },
}

/// How the services behave. `Options::new(app_id, name)` gives the
/// defaults.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A reverse-DNS id like `org.example.Notes`. It names the single
    /// instance, the `.desktop` file (`desktop-entry` of notifications) and
    /// the registry entries.
    pub app_id: String,
    /// The app's name, as notifications show it.
    pub app_name: String,
    /// The URL schemes [`Services::open_url`] may open. Default: `http`,
    /// `https`, `mailto` and `file`.
    pub allowed_schemes: Vec<String>,
    /// The app's own URL schemes (`myapp` for `myapp://...`), so
    /// [`Launch::urls`] finds them in the arguments.
    pub url_schemes: Vec<String>,
    /// Linux: use the portal for notifications. None: when running in a
    /// Flatpak sandbox (`/.flatpak-info` exists).
    pub sandboxed: Option<bool>,
    /// Linux: the session bus address (default: `DBUS_SESSION_BUS_ADDRESS`).
    /// Tests give a private bus here.
    pub session_address: Option<String>,
    /// Linux: the program that opens URLs when the portal cannot (default
    /// `xdg-open`). It is run without a shell, with the URL as its only
    /// argument.
    pub opener: Option<PathBuf>,
    /// Unix: where the single-instance socket lives (default:
    /// `$XDG_RUNTIME_DIR`, else a private folder in the temp folder).
    pub runtime_dir: Option<PathBuf>,
}

impl Options {
    pub fn new(app_id: &str, app_name: &str) -> Options {
        Options { app_id: app_id.into(), app_name: app_name.into(), allowed_schemes: ["http", "https", "mailto", "file"].map(String::from).to_vec(), ..Default::default() }
    }
}

type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// Sends events to a [`Services`] queue from any thread, and wakes the
/// event loop. Backends use it; so can the platform layer, for what the OS
/// sends the app (macOS `application:openURLs:` becomes
/// `handle.send(Event::Launch(..))`).
#[derive(Clone)]
pub struct Handle {
    tx: mpsc::Sender<Event>,
    wake: Arc<RwLock<Option<WakeFn>>>,
}

impl Handle {
    pub fn send(&self, e: Event) {
        if self.tx.send(e).is_ok() {
            let wake = self.wake.read().ok().and_then(|w| w.clone());
            if let Some(w) = wake {
                w();
            }
        }
    }

    pub(crate) fn failed(&self, request: RequestId, error: impl Into<String>) {
        self.send(Event::Failed { request, error: error.into() });
    }
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Handle")
    }
}

/// The desktop services of one app. Keep it on the UI thread.
pub struct Services {
    options: Options,
    handle: Handle,
    events: mpsc::Receiver<Event>,
    backend: Option<Box<dyn backend::Backend>>,
    next: u64,
    /// The first instance listens for later launches while this lives.
    instance: Option<instance::Listener>,
    /// Where [`Services::biometric`] keeps secrets.
    biometrics: Arc<dyn BiometricStore>,
}

/// The store of [`Services::biometric`] until the app sets another.
fn system_biometrics() -> Arc<dyn BiometricStore> {
    #[cfg(feature = "credentials")]
    return Arc::new(credentials::SystemBiometrics::new());
    #[cfg(not(feature = "credentials"))]
    Arc::new(biometric::NoBiometrics)
}

impl Services {
    /// Creates the queue. Nothing else runs until a service is used.
    pub fn new(options: Options) -> Services {
        let (tx, events) = mpsc::channel();
        Services { options, handle: Handle { tx, wake: Arc::new(RwLock::new(None)) }, events, backend: None, next: 1, instance: None, biometrics: system_biometrics() }
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    /// Runs `wake` (on any thread) after each event is queued. With
    /// rf-platform: `move || waker.wake()`.
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut w) = self.handle.wake.write() {
            *w = Some(Arc::new(wake));
        }
    }

    /// A sender into this queue, for other threads and the platform layer.
    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    /// All events that came in since the last call. Never blocks.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    fn next_id(&mut self) -> RequestId {
        self.next += 1;
        RequestId(self.next - 1)
    }

    fn backend(&mut self) -> &mut dyn backend::Backend {
        let (options, handle) = (&self.options, &self.handle);
        self.backend.get_or_insert_with(|| backend::new(options, handle.clone())).as_mut()
    }

    fn dialog(&mut self, kind: backend::DialogKind, d: &FileDialog) -> RequestId {
        let id = self.next_id();
        self.backend().dialog(id, kind, d);
        id
    }

    /// Shows an open dialog. The answer is [`Event::Files`].
    pub fn open_files(&mut self, d: &FileDialog) -> RequestId {
        self.dialog(backend::DialogKind::Open, d)
    }

    /// Shows a save dialog. The answer is [`Event::Files`] with one path.
    /// The dialog asks before a file is replaced.
    pub fn save_file(&mut self, d: &FileDialog) -> RequestId {
        self.dialog(backend::DialogKind::Save, d)
    }

    /// Shows a folder chooser. The answer is [`Event::Files`].
    pub fn choose_folder(&mut self, d: &FileDialog) -> RequestId {
        self.dialog(backend::DialogKind::Folder, d)
    }

    /// Shows a notification. Clicks come back as
    /// [`Event::NotificationAction`] with this id.
    pub fn notify(&mut self, n: &Notification) -> RequestId {
        let id = self.next_id();
        self.backend().notify(id, n);
        id
    }

    /// Takes a notification away.
    pub fn close_notification(&mut self, id: RequestId) {
        self.backend().close_notification(id);
    }

    /// Opens a URL with its default app. Its scheme must be in
    /// [`Options::allowed_schemes`], else this fails at once. The answer is
    /// [`Event::Opened`] or [`Event::Failed`].
    pub fn open_url(&mut self, url: &str) -> Result<RequestId, Error> {
        let s = scheme(url).ok_or_else(|| Error(format!("not a URL: {url:?}")))?;
        if !self.options.allowed_schemes.iter().any(|a| a.eq_ignore_ascii_case(s)) {
            return Err(Error(format!("the scheme {s:?} is not allowed")));
        }
        let id = self.next_id();
        self.backend().open(id, url);
        Ok(id)
    }

    /// Opens a file or folder with its default app (as a `file://` URL, so
    /// `file` must be allowed). A relative path is taken from the working
    /// folder.
    pub fn open_path(&mut self, path: &Path) -> Result<RequestId, Error> {
        let abs = std::path::absolute(path)?;
        self.open_url(&file_url(&abs))
    }

    /// Shows the system's share sheet with `s`. The answer is
    /// [`Event::Shared`] or [`Event::Failed`]: nothing to share, a file
    /// that is not there, or a system without a share sheet
    /// ([`can_share`]).
    pub fn share(&mut self, s: &Share) -> RequestId {
        let id = self.next_id();
        if !can_share() {
            // no backend is started for it
            self.handle.failed(id, "sharing is not supported on this system");
            return id;
        }
        match s.check() {
            Ok(()) => {
                let handle = self.handle.clone();
                self.backend().share(id, s, &handle);
            }
            Err(e) => self.handle.failed(id, e.0),
        }
        id
    }

    /// Reads the user's own contact card (the "Me" card of Contacts) for
    /// autofill. macOS only: the first call asks the user for access
    /// (the app's `Info.plist` needs `NSContactsUsageDescription`, the text
    /// the system shows). The answer is [`Event::Contact`], or
    /// [`Event::Failed`]: no access, no card, or another system (iOS
    /// offers the card in its keyboard by itself).
    #[cfg(feature = "autofill")]
    pub fn me_card(&mut self) -> RequestId {
        let id = self.next_id();
        let handle = self.handle.clone();
        self.backend().me_card(id, &handle);
        id
    }

    /// Shows the system's password picker: the user picks a saved login
    /// of the app's associated domains (the Associated Domains entitlement
    /// on Apple systems, Digital Asset Links on Android; see
    /// docs/guide/credentials.md). The answer is [`Event::Password`] or
    /// [`Event::Failed`]. Without a picker ([`can_pick_password`]) it
    /// fails at once. `parent`: macOS shows the sheet on that window
    /// (else on the key window).
    pub fn pick_password(&mut self, parent: ParentWindow) -> RequestId {
        let id = self.next_id();
        if !can_pick_password() {
            // no backend is started for it
            self.handle.failed(id, "the system's password picker is not available on this system");
            return id;
        }
        let handle = self.handle.clone();
        self.backend().pick_password(id, parent, &handle);
        id
    }

    /// Runs a biometric request on a worker thread, so a prompt never
    /// blocks the UI thread: ask what the device has, keep a secret behind
    /// the user's face or finger, read it (the system asks the user with
    /// `info.reason`), or remove it. The answer is [`Event::Biometric`] or
    /// [`Event::Failed`]. A request that fails its checks (no service, a
    /// get without a reason) fails at once. See [`biometric`].
    pub fn biometric(&mut self, info: &BiometricInfo) -> RequestId {
        let id = self.next_id();
        if let Err(e) = info.check() {
            self.handle.failed(id, e.0);
            return id;
        }
        let (store, info, handle) = (self.biometrics.clone(), info.clone(), self.handle.clone());
        let work = move || match store.run(&info) {
            Ok(answer) => handle.send(Event::Biometric { request: id, answer }),
            Err(e) => handle.failed(id, e.0),
        };
        // the web has no threads, and no store that waits
        #[cfg(target_arch = "wasm32")]
        work();
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = std::thread::Builder::new().name("rf-biometric".into()).spawn(work) {
            self.handle.failed(id, format!("cannot start the biometric thread: {e}"));
        }
        id
    }

    /// The store of [`Services::biometric`]: a [`FakeBiometrics`] in
    /// tests. By default the system's (feature `credentials`), else one
    /// without biometry.
    pub fn set_biometric_store(&mut self, store: Arc<dyn BiometricStore>) {
        self.biometrics = store;
    }

    /// Makes this the only running instance of the app (by
    /// [`Options::app_id`]). Call it at the start, before opening a window.
    ///
    /// - [`Claim::Primary`]: this is the first instance. Later launches come
    ///   as [`Event::Launch`] while this `Services` lives. The `Launch` is
    ///   this run's own arguments.
    /// - [`Claim::Forwarded`]: another instance runs and got our arguments
    ///   and working folder. Exit now.
    pub fn single_instance(&mut self) -> Result<Claim, Error> {
        let launch = Launch::current(&self.options.url_schemes);
        self.claim_instance(launch)
    }

    /// [`Services::single_instance`] with given arguments (for tests and
    /// for apps that change their arguments first).
    pub fn claim_instance(&mut self, launch: Launch) -> Result<Claim, Error> {
        if self.instance.is_some() {
            return Ok(Claim::Primary(launch));
        }
        match backend::claim_instance(&self.options, &launch, self.handle.clone())? {
            Some(l) => {
                self.instance = Some(l);
                Ok(Claim::Primary(launch))
            }
            None => Ok(Claim::Forwarded),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_url_checks_the_scheme_first() {
        let mut s = Services::new(Options::new("org.example.Test", "Test"));
        assert!(s.open_url("javascript:alert(1)").is_err());
        assert!(s.open_url("no scheme").is_err());
        assert!(s.open_url("ftp://example.org").is_err());
        // nothing was started
        assert!(s.backend.is_none());
    }

    #[test]
    fn a_share_is_built_and_checked_before_the_backend_starts() {
        let s = Share::new().title("Plan").text("Look").url("https://example.org").file("/a").file("/b");
        assert_eq!(s.title, "Plan");
        assert_eq!(s.text, "Look");
        assert_eq!(s.url, "https://example.org");
        assert_eq!(s.files, [PathBuf::from("/a"), PathBuf::from("/b")]);

        assert!(s.check().unwrap_err().0.contains("cannot share /a"), "a file that is not there");
        assert!(Share::new().title("only a title").check().unwrap_err().0.contains("nothing to share"));
        assert_eq!(Share::new().text("hello").check(), Ok(()));
        assert_eq!(Share::new().url("https://example.org").check(), Ok(()));
    }

    #[test]
    fn sharing_fails_on_systems_without_a_share_sheet() {
        let file = std::env::temp_dir().join(format!("rf-share-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let mut services = Services::new(Options::default());
        let id = services.share(&Share::new().text("hello").file(&file));
        std::fs::remove_file(&file).unwrap();
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            assert!(!can_share());
            assert_eq!(services.take_events(), [Event::Failed { request: id, error: "sharing is not supported on this system".into() }]);
            assert!(services.backend.is_none(), "nothing was started");
        }
    }

    #[test]
    fn the_password_picker_fails_at_once_on_desktops_without_one() {
        let mut services = Services::new(Options::default());
        let id = services.pick_password(ParentWindow::None);
        if cfg!(any(target_os = "linux", windows)) || cfg!(not(feature = "credentials")) {
            assert!(!can_pick_password());
            assert_eq!(services.take_events(), [Event::Failed { request: id, error: "the system's password picker is not available on this system".into() }]);
            assert!(services.backend.is_none(), "nothing was started");
        }
    }

    /// Waits for the answer of one request (the worker thread sends it).
    fn wait(s: &mut Services, id: RequestId) -> Event {
        for _ in 0..500 {
            if let Some(e) = s.take_events().into_iter().find(|e| matches!(e, Event::Biometric { request, .. } | Event::Failed { request, .. } if *request == id)) {
                return e;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no answer for {id:?}");
    }

    #[test]
    fn biometric_requests_answer_from_a_worker() {
        let fake = Arc::new(FakeBiometrics::new(Biometry::FaceId));
        let mut s = Services::new(Options::default());
        s.set_biometric_store(fake.clone());
        let mut run = |info: BiometricInfo| {
            let id = s.biometric(&info);
            match wait(&mut s, id) {
                Event::Biometric { answer, .. } => Ok(answer),
                Event::Failed { error, .. } => Err(error),
                e => panic!("{e:?}"),
            }
        };
        let (svc, ada) = ("org.example.Test", "ada");
        assert_eq!(run(BiometricInfo::status(svc, ada)), Ok(BiometricAnswer::Status(BiometricStatus { biometry: Biometry::FaceId, saved: false })));
        assert_eq!(run(BiometricInfo::get(svc, ada, "Sign in")), Ok(BiometricAnswer::Missing));
        assert_eq!(run(BiometricInfo::set(svc, ada, "token")), Ok(BiometricAnswer::Saved));
        assert_eq!(run(BiometricInfo::status(svc, ada)), Ok(BiometricAnswer::Status(BiometricStatus { biometry: Biometry::FaceId, saved: true })));
        assert_eq!(run(BiometricInfo::get(svc, ada, "Sign in")), Ok(BiometricAnswer::Secret("token".into())));
        fake.answer_next(FakePrompt::Cancel);
        assert_eq!(run(BiometricInfo::get(svc, ada, "Sign in")), Ok(BiometricAnswer::Cancelled));
        fake.answer_next(FakePrompt::Fail("the sensor is locked".into()));
        assert_eq!(run(BiometricInfo::get(svc, ada, "Sign in")), Err("the sensor is locked".into()));
        assert_eq!(run(BiometricInfo::get(svc, ada, "")), Err("a biometric get needs a reason: the text the prompt shows".into()), "checked at once");
        assert_eq!(run(BiometricInfo::delete(svc, ada)), Ok(BiometricAnswer::Deleted));
        assert_eq!(run(BiometricInfo::get(svc, ada, "Sign in")), Ok(BiometricAnswer::Missing));
        assert_eq!(fake.prompts(), ["Sign in", "Sign in", "Sign in"]);
        assert!(s.backend.is_none(), "no OS backend was started");
    }

    #[test]
    fn the_waker_runs_for_each_event() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let mut s = Services::new(Options::default());
        let count = Arc::new(AtomicU32::new(0));
        let c = count.clone();
        s.set_waker(move || {
            c.fetch_add(1, Ordering::Relaxed);
        });
        let h = s.handle();
        std::thread::spawn(move || h.send(Event::Reopen)).join().unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(s.take_events(), [Event::Reopen]);
        assert!(s.take_events().is_empty());
    }
}
