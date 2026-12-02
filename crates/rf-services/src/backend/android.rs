//! Android: the services through renderfi's Java activity
//! (`crates/rf-platform/android/com/renderfi/RenderfiActivity.java`),
//! called with rf-jni. The calls run on the app thread; the activity posts
//! to Android's main thread where it must. Answers that come later (a
//! picked file, a click on a notification) come back through
//! `RenderfiActivity.nativeResult` and [`rf_jni::request`].
//!
//! - **Open**: the system's document picker (`ACTION_OPEN_DOCUMENT`). The
//!   chosen files are copied into the app's cache (`picked/<n>/<name>`),
//!   so the paths can be read at once; the activity deletes the old copies
//!   when the app starts again. A cancelled picker gives no paths.
//!   Filters: their extensions become MIME types (Java's `MimeTypeMap`),
//!   MIME types stay as they are; an extension that Android does not know
//!   (`.glb`) allows every file, so such files can still be picked.
//! - **Save**: Android has no save panel. The answer is a path in the
//!   app's Documents folder (`$HOME/Documents`; rf-platform sets `HOME` to
//!   the app's files folder), as on iOS. A file that exists gets " 2",
//!   " 3", ... before its extension.
//! - **Choose a folder**: `Failed`. Android's folder picker
//!   (`ACTION_OPEN_DOCUMENT_TREE`) gives a `content://` tree, not a path,
//!   and files in it can only be read through the content resolver.
//! - **Notifications**: `NotificationManager`, on the channel
//!   "renderfi", with the app's icon. Android 13 and later asks the user
//!   for `POST_NOTIFICATIONS` at the first notification; a refusal is
//!   `Failed`. A click on the notification gives the action `"default"`,
//!   a click on a button its id (both bring the app to the front, through
//!   the activity's `onNewIntent`). A notification that the user swipes
//!   away is not reported. [`crate::Services::close_notification`] takes
//!   it away and gives `NotificationClosed`.
//! - **Open a URL**: `ACTION_VIEW`. A `file://` URL may not leave the app
//!   (Android stops it), so a file is given to the other app as a
//!   `content://` URL of the app's own provider (`com.renderfi.Files`,
//!   authority `<package>.files`) with a read grant. Only files in the
//!   app's files and cache folders can be opened; folders cannot.
//! - **Share**: `ACTION_SEND` (`ACTION_SEND_MULTIPLE` for more than one
//!   file) through the system's chooser. The text and the URL go in
//!   `EXTRA_TEXT` (the URL on a line of its own), the title in
//!   `EXTRA_SUBJECT` and as the chooser's title, the files as
//!   `content://` URLs of the same provider with read grants. The chooser
//!   does not say what the user did: `Shared` comes when it was started.
//! - **The password picker** (feature `credentials`): the Credential
//!   Manager, through `Passwords.java` (androidx.credentials when the app
//!   has it, else the platform's on Android 14 and later).

use super::{Backend, DialogKind, documents, file_types, save_path};
use crate::{Event, FileDialog, Handle, Notification, Options, RequestId, Share, path_from_file_url, scheme};
use rf_jni::{Ret, Value};
use std::collections::HashMap;
use std::path::PathBuf;

pub(crate) struct Android {
    handle: Handle,
    /// The notifications shown: their rf-jni request, which a click
    /// answers.
    notes: HashMap<RequestId, i64>,
}

impl Android {
    pub(crate) fn new(_options: &Options, handle: Handle) -> Android {
        Android { handle, notes: HashMap::new() }
    }
}

/// The text of a Java string that a call returned (None for null).
fn text(env: &rf_jni::Env, v: Value) -> Option<String> {
    match v {
        // SAFETY: the methods called with Ret::Object return a String.
        Value::Object(s) if !s.is_null() => Some(unsafe { env.text(s) }),
        _ => None,
    }
}

/// True when the activity can show a password picker.
#[cfg(feature = "credentials")]
pub(crate) fn can_pick_password() -> bool {
    rf_jni::call("canPickPassword", "()Z", Ret::Bool, &[], |_, v| matches!(v, Value::Bool(true))).unwrap_or(false)
}

impl Backend for Android {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog) {
        match kind {
            DialogKind::Save => {
                let path = save_path(&documents(), &d.name);
                self.handle.send(Event::Files { request: id, paths: vec![path] });
            }
            DialogKind::Folder => self.handle.failed(id, "Android cannot choose a folder: its folder picker gives a content:// tree, not a path"),
            DialogKind::Open => {
                let handle = self.handle.clone();
                let request = rf_jni::request(move |answer| match answer {
                    Ok(paths) => handle.send(Event::Files { request: id, paths: paths.into_iter().map(PathBuf::from).collect() }),
                    Err(e) => handle.failed(id, e),
                });
                let types = file_types(d).unwrap_or_default();
                let types: Vec<&str> = types.iter().map(String::as_str).collect();
                let r = rf_jni::call_built(
                    "pickFiles",
                    "(J[Ljava/lang/String;Z)V",
                    Ret::Void,
                    |env| vec![Value::Long(request), Value::Object(env.strings(&types)), Value::Bool(d.multiple)],
                    |_, _| (),
                );
                if let Err(e) = r {
                    rf_jni::answer(request, Err(format!("cannot show the document picker: {e}")));
                }
            }
        }
    }

    fn notify(&mut self, id: RequestId, n: &Notification) {
        let handle = self.handle.clone();
        // a click answers with its action; close_notification with none
        let request = rf_jni::request(move |answer| match answer {
            Ok(v) => match v.into_iter().next() {
                Some(action) => handle.send(Event::NotificationAction { request: id, action }),
                None => handle.send(Event::NotificationClosed { request: id }),
            },
            Err(e) => handle.failed(id, e),
        });
        // the buttons as id, label, id, label, ...
        let actions: Vec<&str> = n.actions.iter().flat_map(|(a, l)| [a.as_str(), l.as_str()]).collect();
        let r = rf_jni::call_built(
            "showNotification",
            "(JILjava/lang/String;Ljava/lang/String;[Ljava/lang/String;)V",
            Ret::Void,
            |env| {
                vec![
                    Value::Long(request),
                    Value::Int(id.0 as i32),
                    Value::Object(env.string(&n.title)),
                    Value::Object(env.string(&n.body)),
                    Value::Object(env.strings(&actions)),
                ]
            },
            |_, _| (),
        );
        match r {
            Ok(()) => {
                self.notes.insert(id, request);
            }
            Err(e) => rf_jni::answer(request, Err(format!("cannot show the notification: {e}"))),
        }
    }

    fn close_notification(&mut self, id: RequestId) {
        let _ = rf_jni::call_void("cancelNotification", "(I)V", &[Value::Int(id.0 as i32)]);
        if let Some(request) = self.notes.remove(&id) {
            // (nothing happens when a click answered it already)
            rf_jni::answer(request, Ok(Vec::new()));
        }
    }

    fn open(&mut self, id: RequestId, url: &str) {
        let is_file = scheme(url).is_some_and(|s| s.eq_ignore_ascii_case("file"));
        let r = if is_file {
            let Some(path) = path_from_file_url(url) else {
                self.handle.failed(id, format!("not a local file: {url}"));
                return;
            };
            let path = path.to_string_lossy().into_owned();
            // null, or why it failed
            rf_jni::call_built("openFile", "(Ljava/lang/String;)Ljava/lang/String;", Ret::Object, |env| vec![Value::Object(env.string(&path))], text)
        } else {
            rf_jni::call_built("openUrl", "(Ljava/lang/String;)Z", Ret::Bool, |env| vec![Value::Object(env.string(url))], |_, v| {
                (!matches!(v, Value::Bool(true))).then(|| format!("no app opens {url}"))
            })
        };
        match r {
            Ok(None) => self.handle.send(Event::Opened { request: id }),
            Ok(Some(e)) => self.handle.failed(id, e),
            Err(e) => self.handle.failed(id, format!("cannot open {url}: {e}")),
        }
    }

    #[cfg(feature = "credentials")]
    fn pick_password(&mut self, id: RequestId, _: crate::ParentWindow, _: &Handle) {
        let handle = self.handle.clone();
        // the account and the password; nothing: cancelled
        let request = rf_jni::request(move |answer| match answer {
            Ok(v) => {
                let mut v = v.into_iter();
                let account = v.next().unwrap_or_default();
                let password = crate::Secret::from(v.next().unwrap_or_default());
                handle.send(Event::Password { request: id, account, password });
            }
            Err(e) => handle.failed(id, e),
        });
        if let Err(e) = rf_jni::call_void("pickPassword", "(J)V", &[Value::Long(request)]) {
            rf_jni::answer(request, Err(format!("cannot show the password picker: {e}")));
        }
    }

    fn share(&mut self, id: RequestId, s: &Share, _: &Handle) {
        let files: Vec<String> = s.files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let r = rf_jni::call_built(
            "share",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)Ljava/lang/String;",
            Ret::Object,
            |env| vec![Value::Object(env.string(&s.title)), Value::Object(env.string(&s.text)), Value::Object(env.string(&s.url)), Value::Object(env.strings(&files))],
            text,
        );
        match r {
            Ok(None) => self.handle.send(Event::Shared { request: id }),
            Ok(Some(e)) => self.handle.failed(id, e),
            Err(e) => self.handle.failed(id, format!("cannot share: {e}")),
        }
    }
}
