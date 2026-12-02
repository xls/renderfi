//! OS backends.
//!
//! Each OS is one module behind one `#[cfg]`. It gives:
//!
//! - `new(options, handle) -> Box<dyn Backend>`: dialogs, notifications,
//!   opening URLs and sharing. It is made the first time one of them is used. Its
//!   methods run on the UI thread and must return at once; answers go to
//!   `handle` (from the backend's own threads, or AppKit callbacks).
//! - `claim_instance(options, launch, handle)`: the single instance
//!   transport (shared by all unix systems).
//! - `register(registration, install)`: the URL scheme and file type
//!   install helper.
//!
//! A new OS is a new module and one line in each function here.
//!
//! Helpers that more than one backend needs are here too: the file types
//! of a dialog's filters ([`file_types`]), and the save path of the
//! systems with no save panel (iOS, Android: `save_path` in
//! `documents`).

use crate::instance::{Launch, Listener};
use crate::{Error, FileDialog, Handle, Notification, Options, ParentWindow, Registration, RequestId, Share};
#[cfg(any(target_os = "ios", target_os = "android", test))]
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) mod apple; // macOS and iOS: notifications shared, dialogs and opening per OS
#[cfg(unix)]
mod unix_instance;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web;
#[cfg(target_os = "android")]
mod android;
#[cfg(all(target_os = "android", feature = "credentials"))]
pub(crate) mod android_secrets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialogKind {
    Open,
    Save,
    Folder,
}

pub(crate) trait Backend: Send {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog);
    fn notify(&mut self, id: RequestId, n: &Notification);
    fn close_notification(&mut self, id: RequestId);
    /// `url`'s scheme was checked already.
    fn open(&mut self, id: RequestId, url: &str);
    /// Shows the share sheet. Only called where [`can_share`] is true,
    /// with a share that passed its checks (not empty, the files exist).
    /// `handle` is the queue, for backends without a share sheet.
    fn share(&mut self, id: RequestId, s: &Share, handle: &Handle) {
        let _ = s;
        handle.failed(id, "sharing is not supported on this system");
    }
    /// Reads the user's own contact card (`Services::me_card`).
    #[cfg(feature = "autofill")]
    fn me_card(&mut self, id: RequestId, handle: &Handle) {
        handle.failed(id, "the contact card is read on macOS only");
    }
    /// Shows the system's password picker. Only called where
    /// [`can_pick_password`] is true.
    fn pick_password(&mut self, id: RequestId, parent: ParentWindow, handle: &Handle) {
        let _ = parent;
        handle.failed(id, "the system's password picker is not available on this system");
    }
}

/// True when this system has a password picker (and the feature
/// `credentials` is on).
pub(crate) fn can_pick_password() -> bool {
    #[cfg(all(feature = "credentials", any(target_os = "macos", target_os = "ios")))]
    return apple::can_pick_password();
    #[cfg(all(feature = "credentials", target_os = "android"))]
    return android::can_pick_password();
    #[allow(unreachable_code)]
    false
}

/// True when this system has a share sheet.
pub(crate) fn can_share() -> bool {
    #[cfg(target_arch = "wasm32")]
    return web::can_share();
    #[cfg(not(target_arch = "wasm32"))]
    cfg!(any(target_os = "ios", target_os = "android"))
}

pub(crate) fn new(options: &Options, handle: Handle) -> Box<dyn Backend> {
    #[cfg(target_os = "linux")]
    return Box::new(linux::Linux::new(options, handle));
    #[cfg(windows)]
    return Box::new(windows::Windows::new(options, handle));
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    return Box::new(apple::Apple::new(options, handle));
    #[cfg(target_os = "android")]
    return Box::new(android::Android::new(options, handle));
    #[cfg(target_arch = "wasm32")]
    {
        let _ = options;
        Box::new(web::Web::new(handle))
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_os = "android", target_arch = "wasm32")))]
    {
        let _ = options;
        Box::new(Unsupported(handle))
    }
}

/// None: another instance got the launch.
pub(crate) fn claim_instance(options: &Options, launch: &Launch, handle: Handle) -> Result<Option<Listener>, Error> {
    #[cfg(unix)]
    return unix_instance::claim(options, launch, handle);
    #[cfg(windows)]
    return windows::instance::claim(options, launch, handle);
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (options, launch, handle);
        Err(Error("single instance is not supported on this system".into()))
    }
}

/// `install` false: remove what an earlier install wrote.
pub(crate) fn register(r: &Registration, install: bool) -> Result<(), Error> {
    #[cfg(target_os = "linux")]
    return linux::register::run(r, install);
    #[cfg(windows)]
    return windows::register::run(r, install);
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        // macOS and iOS: the bundle's Info.plist declares schemes and file
        // types; Android: the manifest's intent filters
        let _ = (r, install);
        Ok(())
    }
}

/// The file types of a dialog's filters, for systems that filter by
/// extension or MIME type (iOS, Android, the web): `png` for `*.png`, a
/// MIME type (`image/png`) as it is. None: every file (a `*` pattern, a
/// pattern with other wild cards, or no pattern at all).
#[cfg_attr(not(any(target_os = "ios", target_os = "android", target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn file_types(d: &FileDialog) -> Option<Vec<String>> {
    let mut types: Vec<String> = Vec::new();
    for p in d.filters.iter().flat_map(|f| &f.patterns) {
        let t = if p.contains('/') {
            p.clone()
        } else {
            p.strip_prefix("*.").filter(|e| !e.is_empty() && !e.contains(['*', '?']))?.to_string()
        };
        if !types.contains(&t) {
            types.push(t);
        }
    }
    (!types.is_empty()).then_some(types)
}

/// The app's Documents folder (`$HOME/Documents`, made when missing): where
/// a save goes on iOS and Android, which have no save panel. On both,
/// `HOME` is the app's own folder (Android: rf-platform sets it to the
/// app's files folder at start).
#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn documents() -> PathBuf {
    let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Documents");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Where a save goes on iOS and Android: `name` (only its last part) in
/// `dir`, " 2", " 3", ... before the extension when a file of that name
/// exists.
#[cfg(any(target_os = "ios", target_os = "android", test))]
pub(crate) fn save_path(dir: &Path, name: &str) -> PathBuf {
    let name = Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty()).unwrap_or("Untitled");
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..10_000).map(|n| dir.join(format!("{stem} {n}{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// Other systems: every request fails.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_os = "android", target_arch = "wasm32")))]
struct Unsupported(Handle);

#[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_os = "android", target_arch = "wasm32")))]
impl Backend for Unsupported {
    fn dialog(&mut self, id: RequestId, _: DialogKind, _: &FileDialog) {
        self.0.failed(id, "not supported on this system");
    }
    fn notify(&mut self, id: RequestId, _: &Notification) {
        self.0.failed(id, "not supported on this system");
    }
    fn close_notification(&mut self, _: RequestId) {}
    fn open(&mut self, id: RequestId, _: &str) {
        self.0.failed(id, "not supported on this system");
    }
}

#[cfg(test)]
mod tests {
    use super::{file_types, save_path};
    use crate::FileDialog;

    #[test]
    fn a_save_path_does_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("rf-save-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(save_path(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        assert_eq!(save_path(&dir, "a.txt"), dir.join("a 2.txt"));
        assert_eq!(save_path(&dir, "../../etc/b"), dir.join("b"), "only the name counts");
        assert_eq!(save_path(&dir, ""), dir.join("Untitled"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn filters_become_extensions_and_mime_types() {
        let d = FileDialog::new("Open").filter("Images", &["*.png", "*.jpg"]).filter("Scenes", &["*.glb", "model/gltf+json", "*.png"]);
        assert_eq!(file_types(&d), Some(vec!["png".into(), "jpg".into(), "glb".into(), "model/gltf+json".into()]));
        assert_eq!(file_types(&FileDialog::new("Open")), None, "no filter: every file");
        assert_eq!(file_types(&d.clone().filter("All files", &["*"])), None, "a * allows every file");
        assert_eq!(file_types(&FileDialog::new("Open").filter("Logs", &["log-*.txt"])), None, "other wild cards too");
    }
}
