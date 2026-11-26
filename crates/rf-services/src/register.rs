//! The install helper for URL schemes (deep links) and file types.
//!
//! Apps call [`register`] themselves (at first start, from an installer,
//! or from a settings switch); nothing is written otherwise. What the OS
//! opens later reaches the app as arguments: with
//! [`crate::Services::single_instance`] they arrive in the running
//! instance as [`crate::Event::Launch`], whose `urls` hold them.
//!
//! - **Linux**: `$XDG_DATA_HOME/applications/<app_id>.desktop` with
//!   `MimeType=x-scheme-handler/<scheme>;...` and `Exec=<exe> %U`, the app
//!   as the default handler in `$XDG_CONFIG_HOME/mimeapps.list`, and for
//!   file types a shared-mime-info package in
//!   `$XDG_DATA_HOME/mime/packages/<app_id>.xml`. With
//!   [`Registration::refresh`], `update-desktop-database` and
//!   `update-mime-database` run on those folders when installed.
//! - **Windows**: keys under `HKEY_CURRENT_USER\Software\Classes`: one per
//!   scheme (`URL Protocol`, `shell\open\command` = `"<exe>" "%1"`), one
//!   per extension pointing to the ProgID `<app_id>`, and that ProgID.
//! - **macOS**: nothing is written; schemes and file types belong in the
//!   bundle's `Info.plist`, and Launch Services reads them when the app is
//!   installed:
//!
//! ```xml
//! <key>CFBundleURLTypes</key>
//! <array><dict>
//!   <key>CFBundleURLName</key><string>org.example.Notes</string>
//!   <key>CFBundleURLSchemes</key><array><string>notes</string></array>
//! </dict></array>
//! <key>CFBundleDocumentTypes</key>
//! <array><dict>
//!   <key>CFBundleTypeName</key><string>Notes document</string>
//!   <key>CFBundleTypeRole</key><string>Editor</string>
//!   <key>LSItemContentTypes</key><array><string>org.example.notes.doc</string></array>
//! </dict></array>
//! <key>UTExportedTypeDeclarations</key>
//! <array><dict>
//!   <key>UTTypeIdentifier</key><string>org.example.notes.doc</string>
//!   <key>UTTypeConformsTo</key><array><string>public.data</string></array>
//!   <key>UTTypeTagSpecification</key>
//!   <dict><key>public.filename-extension</key><array><string>note</string></array></dict>
//! </dict></array>
//! ```
//!
//!   The URLs then come through `application:openURLs:` of the
//!   application delegate, which the macOS platform layer passes on as
//!   [`crate::Event::Launch`] with [`crate::Handle::send`].

use crate::Error;
use std::path::PathBuf;

/// A file type the app opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileType {
    /// Like `application/x-notes`.
    pub mime: String,
    /// Without the dot: `note`.
    pub extensions: Vec<String>,
    pub description: String,
}

/// What [`register`] writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registration {
    /// A reverse-DNS id like `org.example.Notes`: the desktop file name
    /// on Linux, the ProgID on Windows.
    pub app_id: String,
    /// The app's name in menus and "open with" lists.
    pub name: String,
    /// The program to run. Empty: this program (`current_exe`).
    pub exec: PathBuf,
    /// An icon name (Linux) or icon file.
    pub icon: String,
    /// URL schemes without `:` (`notes` for `notes://...`).
    pub schemes: Vec<String>,
    pub file_types: Vec<FileType>,
    /// Linux: run `update-desktop-database` and `update-mime-database`
    /// afterwards (when installed).
    pub refresh: bool,
    /// Linux: where to write (default `$XDG_DATA_HOME`, else
    /// `~/.local/share`). Tests give a temporary folder.
    pub data_home: Option<PathBuf>,
    /// Linux: where `mimeapps.list` is (default `$XDG_CONFIG_HOME`, else
    /// `~/.config`).
    pub config_home: Option<PathBuf>,
}

impl Registration {
    pub fn new(app_id: &str, name: &str) -> Registration {
        Registration { app_id: app_id.into(), name: name.into(), refresh: true, ..Default::default() }
    }

    /// The program to run: `exec`, else this program.
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    pub(crate) fn program(&self) -> Result<PathBuf, Error> {
        if self.exec.as_os_str().is_empty() { Ok(std::env::current_exe()?) } else { Ok(self.exec.clone()) }
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        let id_ok = !self.app_id.is_empty() && self.app_id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !id_ok {
            return Err(Error(format!("bad app id {:?}", self.app_id)));
        }
        for s in &self.schemes {
            if crate::scheme(&format!("{s}:")) != Some(s.as_str()) {
                return Err(Error(format!("bad URL scheme {s:?}")));
            }
        }
        for t in &self.file_types {
            let mime_ok = t.mime.split_once('/').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()) && t.mime.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '+' | '_'));
            let ext_ok = t.extensions.iter().all(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')));
            if !mime_ok || !ext_ok {
                return Err(Error(format!("bad file type {:?} {:?}", t.mime, t.extensions)));
            }
        }
        Ok(())
    }
}

/// Makes this app the handler of its URL schemes and file types, for the
/// current user. See the module docs for what each OS writes.
pub fn register(r: &Registration) -> Result<(), Error> {
    r.check()?;
    crate::backend::register(r, true)
}

/// Removes what [`register`] wrote.
pub fn unregister(r: &Registration) -> Result<(), Error> {
    r.check()?;
    crate::backend::register(r, false)
}
