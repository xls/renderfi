//! Linux: xdg-desktop-portal and freedesktop services over D-Bus (rf-dbus).
//!
//! - Dialogs: `org.freedesktop.portal.FileChooser` (`OpenFile`,
//!   `SaveFile`; a folder is `OpenFile` with `directory`).
//! - Opening URLs: `org.freedesktop.portal.OpenURI`, and when the portal
//!   is missing or refuses, `xdg-open` (run without a shell).
//! - Notifications: `org.freedesktop.Notifications`, or in a sandbox
//!   `org.freedesktop.portal.Notification`.
//!
//! Portal calls follow the Request/Response pattern: each call carries a
//! `handle_token`, which fixes the path of its request object
//! (`/org/freedesktop/portal/desktop/request/<our name>/<token>`); the
//! answer is the `Response` signal of that object. One match rule covers
//! all our request objects, and it is added before any call, so no answer
//! can be missed.
//!
//! Threads: started on first use. One worker owns all state and sends all
//! messages; one reader thread blocks on the socket and passes messages to
//! the worker. The worker waits on one queue for both, so nothing polls
//! and the UI thread only puts commands in the queue.

pub(crate) mod register;
#[cfg(feature = "credentials")]
pub(crate) mod secret;

use super::{Backend, DialogKind};
use crate::{FileDialog, Handle, Notification, Options, ParentWindow, RequestId, path_from_file_url};
use rf_dbus::{Connection, Kind, Message, Sender, Value};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
const REQUEST_PATH: &str = "/org/freedesktop/portal/desktop/request";
const FILE_CHOOSER: &str = "org.freedesktop.portal.FileChooser";
const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";
const PORTAL_NOTIFY: &str = "org.freedesktop.portal.Notification";
const NOTIFY: &str = "org.freedesktop.Notifications";
const NOTIFY_PATH: &str = "/org/freedesktop/Notifications";

enum Cmd {
    Dialog(RequestId, DialogKind, Box<FileDialog>),
    Notify(RequestId, Box<Notification>),
    Close(RequestId),
    Open(RequestId, String),
}

enum Msg {
    Cmd(Cmd),
    Bus(Message),
    Closed,
    /// The `Services` was dropped.
    Quit,
}

pub(crate) struct Linux {
    tx: mpsc::Sender<Msg>,
}

impl Linux {
    pub(crate) fn new(options: &Options, handle: Handle) -> Linux {
        let (tx, rx) = mpsc::channel();
        let options = options.clone();
        let to_worker = tx.clone();
        let started = std::thread::Builder::new().name("rf-services".into()).spawn(move || Worker::new(options, handle, to_worker).run(rx));
        if let Err(e) = started {
            eprintln!("rf-services: cannot start a thread: {e}");
        }
        Linux { tx }
    }

    fn send(&self, c: Cmd) {
        let _ = self.tx.send(Msg::Cmd(c));
    }
}

impl Drop for Linux {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
    }
}

impl Backend for Linux {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog) {
        self.send(Cmd::Dialog(id, kind, Box::new(d.clone())));
    }
    fn notify(&mut self, id: RequestId, n: &Notification) {
        self.send(Cmd::Notify(id, Box::new(n.clone())));
    }
    fn close_notification(&mut self, id: RequestId) {
        self.send(Cmd::Close(id));
    }
    fn open(&mut self, id: RequestId, url: &str) {
        self.send(Cmd::Open(id, url.into()));
    }
}

/// What a portal request object stands for.
enum Req {
    Dialog,
    Open(String),
}

/// A call whose reply we wait for.
enum Pending {
    /// A portal call: its reply is the request object's path.
    Request(String),
    /// `Notify`: its reply is the server's id.
    Notify(RequestId),
}

struct Worker {
    options: Options,
    handle: Handle,
    /// None: no session bus.
    out: Option<Sender>,
    /// Our unique name as a path part (`:1.42` is `1_42`).
    me: String,
    next_token: u64,
    sandboxed: bool,
    calls: HashMap<u32, Pending>,
    /// Portal request objects by path.
    requests: HashMap<String, (RequestId, Req)>,
    /// Notification server ids.
    notes: HashMap<u32, RequestId>,
    /// Closed before the server told its id.
    close_early: HashSet<RequestId>,
}

impl Worker {
    fn new(options: Options, handle: Handle, tx: mpsc::Sender<Msg>) -> Worker {
        let sandboxed = options.sandboxed.unwrap_or_else(|| std::path::Path::new("/.flatpak-info").exists());
        let mut w = Worker { options, handle, out: None, me: String::new(), next_token: 1, sandboxed, calls: HashMap::new(), requests: HashMap::new(), notes: HashMap::new(), close_early: HashSet::new() };
        match w.connect(tx) {
            Ok(()) => {}
            Err(e) => eprintln!("rf-services: no session bus ({e}); dialogs and notifications are off"),
        }
        w
    }

    fn connect(&mut self, tx: mpsc::Sender<Msg>) -> Result<(), rf_dbus::Error> {
        let address = self.options.session_address.clone().or_else(rf_dbus::session_address).ok_or_else(|| rf_dbus::Error::Protocol("no address".into()))?;
        let mut c = Connection::open(&address)?;
        self.me = c.unique_name().trim_start_matches(':').replace('.', "_");
        c.add_match(&format!("type='signal',interface='{REQUEST}',member='Response',path_namespace='{REQUEST_PATH}/{}'", self.me))?;
        let notify = if self.sandboxed { PORTAL_NOTIFY } else { NOTIFY };
        c.add_match(&format!("type='signal',interface='{notify}'"))?;
        let (out, mut rx, _) = c.split();
        self.out = Some(out);
        std::thread::Builder::new()
            .name("rf-services-read".into())
            .spawn(move || {
                loop {
                    let m = rx.read();
                    let gone = m.is_err();
                    if tx.send(m.map_or(Msg::Closed, Msg::Bus)).is_err() || gone {
                        return;
                    }
                }
            })
            .map_err(rf_dbus::Error::Io)?;
        Ok(())
    }

    fn run(mut self, rx: mpsc::Receiver<Msg>) {
        for msg in rx.iter() {
            match msg {
                Msg::Cmd(c) => self.command(c),
                Msg::Bus(m) => self.message(m),
                Msg::Closed => self.bus_closed(),
                Msg::Quit => break,
            }
        }
        if let Some(o) = &self.out {
            o.shutdown();
        }
    }

    /// Sends a call; its reply is matched by `pending`. False: no bus.
    fn call(&mut self, m: Message, pending: Pending) -> bool {
        let Some(out) = &mut self.out else { return false };
        match out.send(&m) {
            Ok(serial) => {
                self.calls.insert(serial, pending);
                true
            }
            Err(_) => false,
        }
    }

    /// Sends a call and forgets about its reply.
    fn send(&mut self, m: Message) {
        if let Some(out) = &mut self.out {
            let _ = out.send(&m);
        }
    }

    /// A new request object path and its token.
    fn request_path(&mut self) -> (String, String) {
        let token = format!("rf{}", self.next_token);
        self.next_token += 1;
        (format!("{REQUEST_PATH}/{}/{token}", self.me), token)
    }

    /// Calls a portal method that answers with a request object.
    fn portal_request(&mut self, id: RequestId, req: Req, make: impl FnOnce(String) -> Message) -> bool {
        let (path, token) = self.request_path();
        if !self.call(make(token), Pending::Request(path.clone())) {
            return false;
        }
        self.requests.insert(path, (id, req));
        true
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Dialog(id, kind, d) => {
                let parent = match &d.parent {
                    ParentWindow::Portal(p) => p.clone(),
                    _ => String::new(),
                };
                let method = if kind == DialogKind::Save { "SaveFile" } else { "OpenFile" };
                let sent = self.portal_request(id, Req::Dialog, |token| Message::call(Some(PORTAL), PORTAL_PATH, FILE_CHOOSER, method).with_args(&[Value::str(parent), Value::str(&d.title), dialog_options(kind, &d, token)]));
                if !sent {
                    self.handle.failed(id, "no file dialog: the session bus is not available");
                }
            }
            Cmd::Open(id, uri) => {
                let sent = self.portal_request(id, Req::Open(uri.clone()), |token| Message::call(Some(PORTAL), PORTAL_PATH, OPEN_URI, "OpenURI").with_args(&[Value::str(""), Value::str(&uri), dict(vec![("handle_token", Value::str(token))])]));
                if !sent {
                    self.run_opener(id, uri);
                }
            }
            Cmd::Notify(id, n) => {
                let sent = if self.sandboxed {
                    let m = Message::call(Some(PORTAL), PORTAL_PATH, PORTAL_NOTIFY, "AddNotification").with_args(&[Value::str(portal_note_id(id)), portal_notification(&n)]);
                    self.out.is_some() && {
                        self.send(m);
                        true
                    }
                } else {
                    let m = Message::call(Some(NOTIFY), NOTIFY_PATH, NOTIFY, "Notify").with_args(&notify_args(&self.options, &n));
                    self.call(m, Pending::Notify(id))
                };
                if !sent {
                    self.handle.failed(id, "no notifications: the session bus is not available");
                }
            }
            Cmd::Close(id) => {
                if self.sandboxed {
                    self.send(Message::call(Some(PORTAL), PORTAL_PATH, PORTAL_NOTIFY, "RemoveNotification").with_args(&[Value::str(portal_note_id(id))]));
                    // the portal does not say when a notification goes
                    self.handle.send(crate::Event::NotificationClosed { request: id });
                } else if let Some(&nid) = self.notes.iter().find(|(_, r)| **r == id).map(|(n, _)| n) {
                    self.send(Message::call(Some(NOTIFY), NOTIFY_PATH, NOTIFY, "CloseNotification").with_args(&[Value::U32(nid)]));
                } else if self.calls.values().any(|p| matches!(p, Pending::Notify(r) if *r == id)) {
                    self.close_early.insert(id);
                }
            }
        }
    }

    fn message(&mut self, m: Message) {
        match m.kind {
            Kind::Return | Kind::Error => {
                let Some(p) = m.reply_serial.and_then(|s| self.calls.remove(&s)) else { return };
                self.reply(p, m);
            }
            Kind::Signal => self.signal(m),
            Kind::Call => {
                // we export nothing: say so, so the caller does not wait
                if m.flags & rf_dbus::NO_REPLY_EXPECTED == 0 {
                    self.send(m.error("org.freedesktop.DBus.Error.UnknownMethod", "no such method"));
                }
            }
        }
    }

    fn reply(&mut self, p: Pending, m: Message) {
        let args = m.args().unwrap_or_default();
        match p {
            Pending::Request(path) => {
                if m.kind == Kind::Error {
                    let Some((id, req)) = self.requests.remove(&path) else { return };
                    match req {
                        Req::Dialog => self.handle.failed(id, format!("file dialog: {}", m.error_text())),
                        // no portal, or it refused (some refuse file: URLs)
                        Req::Open(uri) => self.run_opener(id, uri),
                    }
                    return;
                }
                // old portals choose their own path
                if let Some(real) = args.first().and_then(Value::as_str)
                    && real != path
                    && let Some(r) = self.requests.remove(&path)
                {
                    self.requests.insert(real.to_string(), r);
                }
            }
            Pending::Notify(id) => {
                if m.kind == Kind::Error {
                    self.close_early.remove(&id);
                    self.handle.failed(id, format!("notification: {}", m.error_text()));
                    return;
                }
                let Some(nid) = args.first().and_then(Value::as_i64) else { return };
                let nid = nid as u32;
                self.notes.insert(nid, id);
                if self.close_early.remove(&id) {
                    self.send(Message::call(Some(NOTIFY), NOTIFY_PATH, NOTIFY, "CloseNotification").with_args(&[Value::U32(nid)]));
                }
            }
        }
    }

    fn signal(&mut self, m: Message) {
        let Ok(args) = m.args() else { return };
        match (m.interface.as_deref(), m.member.as_deref()) {
            (Some(REQUEST), Some("Response")) => {
                let Some((id, req)) = m.path.as_ref().and_then(|p| self.requests.remove(p)) else { return };
                let code = args.first().and_then(Value::as_i64).unwrap_or(2);
                let results = args.get(1);
                match (req, code) {
                    (Req::Dialog, 0) => {
                        let uris = results.and_then(|r| r.get("uris")).map(Value::items).unwrap_or_default();
                        let paths = uris.iter().filter_map(|u| u.as_str().and_then(path_from_file_url)).collect();
                        self.handle.send(crate::Event::Files { request: id, paths });
                    }
                    (Req::Dialog, 1) => self.handle.send(crate::Event::Files { request: id, paths: Vec::new() }),
                    (Req::Dialog, _) => self.handle.failed(id, "the file dialog failed"),
                    (Req::Open(_), 0) => self.handle.send(crate::Event::Opened { request: id }),
                    (Req::Open(_), 1) => self.handle.failed(id, "cancelled"),
                    (Req::Open(uri), _) => self.run_opener(id, uri),
                }
            }
            (Some(NOTIFY), Some("ActionInvoked")) => {
                let (Some(nid), Some(action)) = (args.first().and_then(Value::as_i64), args.get(1).and_then(Value::as_str)) else { return };
                if let Some(&id) = self.notes.get(&(nid as u32)) {
                    self.handle.send(crate::Event::NotificationAction { request: id, action: action.into() });
                }
            }
            (Some(NOTIFY), Some("NotificationClosed")) => {
                let Some(nid) = args.first().and_then(Value::as_i64) else { return };
                if let Some(id) = self.notes.remove(&(nid as u32)) {
                    self.handle.send(crate::Event::NotificationClosed { request: id });
                }
            }
            (Some(PORTAL_NOTIFY), Some("ActionInvoked")) => {
                let (Some(nid), Some(action)) = (args.first().and_then(Value::as_str), args.get(1).and_then(Value::as_str)) else { return };
                if let Some(id) = nid.strip_prefix("rf").and_then(|n| n.parse().ok()) {
                    self.handle.send(crate::Event::NotificationAction { request: RequestId(id), action: action.into() });
                }
            }
            _ => {}
        }
    }

    /// The bus went away: what waits for it fails.
    fn bus_closed(&mut self) {
        self.out = None;
        self.calls.clear();
        for (_, (id, req)) in std::mem::take(&mut self.requests) {
            match req {
                Req::Dialog => self.handle.failed(id, "the session bus closed"),
                Req::Open(uri) => self.run_opener(id, uri),
            }
        }
        for id in std::mem::take(&mut self.notes).into_values() {
            self.handle.send(crate::Event::NotificationClosed { request: id });
        }
    }

    /// Opens a URL with `xdg-open` (or [`Options::opener`]) on a short
    /// thread that waits for it. No shell: the URL is one argument.
    fn run_opener(&self, id: RequestId, uri: String) {
        let program = self.options.opener.clone().unwrap_or_else(|| "xdg-open".into());
        let handle = self.handle.clone();
        let run = move || {
            use std::process::{Command, Stdio};
            match Command::new(&program).arg(&uri).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
                Ok(s) if s.success() => handle.send(crate::Event::Opened { request: id }),
                Ok(s) => handle.failed(id, format!("{} failed ({s})", program.display())),
                Err(e) => handle.failed(id, format!("cannot run {}: {e}", program.display())),
            }
        };
        if let Err(e) = std::thread::Builder::new().name("rf-services-open".into()).spawn(run) {
            self.handle.failed(id, format!("cannot start a thread: {e}"));
        }
    }
}

/// An `a{sv}` dictionary.
fn dict(entries: Vec<(&str, Value)>) -> Value {
    Value::Dict("s".into(), "v".into(), entries.into_iter().map(|(k, v)| (Value::str(k), Value::variant(v))).collect())
}

/// A byte string with a trailing zero (`ay`), as the portal wants paths.
fn bytes_z(path: &std::path::Path) -> Value {
    use std::os::unix::ffi::OsStrExt;
    let mut b: Vec<Value> = path.as_os_str().as_bytes().iter().map(|&b| Value::Byte(b)).collect();
    b.push(Value::Byte(0));
    Value::Array("y".into(), b)
}

/// The options of `OpenFile` and `SaveFile`.
fn dialog_options(kind: DialogKind, d: &FileDialog, token: String) -> Value {
    let mut o = vec![("handle_token", Value::str(token)), ("modal", Value::Bool(true))];
    if !d.accept_label.is_empty() {
        o.push(("accept_label", Value::str(&d.accept_label)));
    }
    match kind {
        DialogKind::Open => o.push(("multiple", Value::Bool(d.multiple))),
        DialogKind::Folder => o.push(("directory", Value::Bool(true))),
        DialogKind::Save if !d.name.is_empty() => o.push(("current_name", Value::str(&d.name))),
        DialogKind::Save => {}
    }
    if !d.filters.is_empty() && kind != DialogKind::Folder {
        // a(sa(us)): name, then (0, glob) or (1, MIME type)
        let filters = d
            .filters
            .iter()
            .map(|f| {
                let pats = f.patterns.iter().map(|p| Value::Struct(vec![Value::U32(p.contains('/') as u32), Value::str(p)])).collect();
                Value::Struct(vec![Value::str(&f.name), Value::Array("(us)".into(), pats)])
            })
            .collect();
        o.push(("filters", Value::Array("(sa(us))".into(), filters)));
    }
    if let Some(folder) = &d.folder {
        o.push(("current_folder", bytes_z(folder)));
    }
    dict(o)
}

/// An icon name, or a file path as a `file://` URL.
fn icon_ref(icon: &str) -> String {
    if icon.starts_with('/') { crate::file_url(std::path::Path::new(icon)) } else { icon.to_string() }
}

/// The arguments of `org.freedesktop.Notifications.Notify`.
fn notify_args(options: &Options, n: &Notification) -> Vec<Value> {
    // "default" is the click on the notification itself
    let mut actions = vec![Value::str("default"), Value::str("")];
    for (id, label) in &n.actions {
        actions.push(Value::str(id));
        actions.push(Value::str(label));
    }
    let mut hints = Vec::new();
    if !options.app_id.is_empty() {
        hints.push(("desktop-entry", Value::str(&options.app_id)));
    }
    vec![
        Value::str(&options.app_name),
        Value::U32(0),
        Value::str(icon_ref(&n.icon)),
        Value::str(&n.title),
        Value::str(&n.body),
        Value::Array("s".into(), actions),
        dict(hints),
        Value::I32(-1),
    ]
}

fn portal_note_id(id: RequestId) -> String {
    format!("rf{}", id.0)
}

/// The notification for the portal's `AddNotification`.
fn portal_notification(n: &Notification) -> Value {
    let mut o = vec![("title", Value::str(&n.title)), ("body", Value::str(&n.body)), ("default-action", Value::str("default"))];
    if !n.icon.is_empty() && !n.icon.starts_with('/') {
        // a serialized GIcon: ("themed", <["name"]>)
        o.push(("icon", Value::Struct(vec![Value::str("themed"), Value::variant(Value::Array("s".into(), vec![Value::str(&n.icon)]))])));
    }
    if !n.actions.is_empty() {
        let buttons = n.actions.iter().map(|(id, label)| dict(vec![("label", Value::str(label)), ("action", Value::str(id))])).collect();
        o.push(("buttons", Value::Array("a{sv}".into(), buttons)));
    }
    dict(o)
}
