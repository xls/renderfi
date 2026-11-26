//! The Linux backend against fake services: a fake xdg-desktop-portal and
//! a fake notification server, implemented here, on a private
//! `dbus-daemon` (never the user's session bus). Skipped when
//! `dbus-daemon` is not installed. Single instance runs in a temporary
//! runtime folder, scheme registration in temporary XDG folders. No
//! windows, no real notifications, and `xdg-open` never runs.

#![cfg(target_os = "linux")]

#[allow(dead_code)]
#[path = "../examples/services.rs"]
mod example;

use rf_dbus::{Connection, Kind, Message, PrivateBus, Value};
use rf_services::{Claim, Event, FileDialog, FileType, Launch, Notification, Options, Registration, RequestId, Services};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const T: Duration = Duration::from_secs(5);

fn bus() -> Option<PrivateBus> {
    let b = PrivateBus::start();
    if b.is_none() {
        eprintln!("dbus-daemon not found: skipped");
    }
    b
}

/// A temporary folder, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("rf-services-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Services on the private bus, and a channel its waker writes to.
fn services(bus: &PrivateBus, f: impl FnOnce(&mut Options)) -> (Services, mpsc::Receiver<()>) {
    let mut o = Options::new("org.example.Test", "Test");
    o.session_address = Some(bus.address().into());
    o.sandboxed = Some(false);
    // never the real xdg-open: a program that fails
    o.opener = Some("/bin/false".into());
    f(&mut o);
    let mut s = Services::new(o);
    let (tx, rx) = mpsc::channel();
    s.set_waker(move || {
        let _ = tx.send(());
    });
    (s, rx)
}

/// Waits for the next event.
fn next(s: &mut Services, woken: &mpsc::Receiver<()>, pending: &mut Vec<Event>) -> Event {
    loop {
        pending.extend(s.take_events());
        if !pending.is_empty() {
            return pending.remove(0);
        }
        woken.recv_timeout(T).expect("no event in time");
    }
}

/// A call one of the fake services got.
#[derive(Debug)]
struct Got {
    member: String,
    args: Vec<Value>,
}

/// Runs a fake service on its own thread: it owns `names`, answers every
/// call with `answer` and reports the calls. `answer` may also send
/// signals.
fn fake(bus: &PrivateBus, names: &[&str], mut answer: impl FnMut(&mut Connection, &Message, &[Value]) + Send + 'static) -> mpsc::Receiver<Got> {
    let mut c = Connection::open(bus.address()).unwrap();
    for n in names {
        assert!(c.request_name(n).unwrap());
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(m) = c.read() {
            if m.kind != Kind::Call {
                continue;
            }
            let args = m.args().unwrap();
            answer(&mut c, &m, &args);
            if tx.send(Got { member: m.member.clone().unwrap_or_default(), args }).is_err() {
                return;
            }
        }
    });
    rx
}

/// The fake portal answers a request: the request object path from the
/// caller's name and the `handle_token`, then the `Response` signal on it.
fn portal_response(c: &mut Connection, m: &Message, options: &Value, code: u32, results: Vec<(Value, Value)>) {
    let token = options.get("handle_token").and_then(Value::as_str).unwrap().to_string();
    let sender = m.sender.clone().unwrap();
    let path = format!("/org/freedesktop/portal/desktop/request/{}/{token}", sender.trim_start_matches(':').replace('.', "_"));
    c.send(&m.reply().with_args(&[Value::Path(path.clone())])).unwrap();
    let mut s = Message::signal(&path, "org.freedesktop.portal.Request", "Response").with_args(&[Value::U32(code), Value::Dict("s".into(), "v".into(), results)]);
    s.destination = Some(sender);
    c.send(&s).unwrap();
}

fn uris(list: &[&str]) -> Vec<(Value, Value)> {
    vec![(Value::str("uris"), Value::variant(Value::Array("s".into(), list.iter().map(|u| Value::str(*u)).collect())))]
}

/// The fake portal: dialogs pick the file URLs in the title (`|`
/// separated), "cancel" cancels, other titles pick `/tmp/picked.txt`.
/// OpenURI succeeds for https only.
fn fake_portal(bus: &PrivateBus) -> mpsc::Receiver<Got> {
    fake(bus, &["org.freedesktop.portal.Desktop"], |c, m, args| match m.member.as_deref() {
        Some("OpenFile" | "SaveFile") => {
            let title = args[1].as_str().unwrap();
            if title == "cancel" {
                portal_response(c, m, &args[2], 1, Vec::new());
            } else if title.starts_with("file:") {
                let picked: Vec<&str> = title.split('|').collect();
                portal_response(c, m, &args[2], 0, uris(&picked));
            } else {
                portal_response(c, m, &args[2], 0, uris(&["file:///tmp/picked.txt"]));
            }
        }
        Some("OpenURI") => {
            if args[1].as_str().unwrap().starts_with("https:") {
                portal_response(c, m, &args[2], 0, Vec::new());
            } else {
                c.send(&m.error("org.freedesktop.portal.Error.NotAllowed", "no")).unwrap();
            }
        }
        _ => {
            c.send(&m.error("org.freedesktop.DBus.Error.UnknownMethod", "?")).unwrap();
        }
    })
}

#[test]
fn file_dialogs_go_through_the_portal() {
    let Some(bus) = bus() else { return };
    let calls = fake_portal(&bus);
    let (mut s, woken) = services(&bus, |_| {});
    let mut pending = Vec::new();

    // open, many files, with filters and a start folder
    let d = FileDialog::new("file:///home/me/a%20b.txt|file:///tmp/c.md|https://not-a-file")
        .filter("Notes", &["*.txt", "*.md"])
        .filter("Images", &["image/png"])
        .folder("/home/me")
        .multiple()
        .accept_label("Load")
        .parent(rf_services::ParentWindow::Portal("x11:1a2b".into()));
    let id = s.open_files(&d);
    let e = next(&mut s, &woken, &mut pending);
    assert_eq!(e, Event::Files { request: id, paths: vec![PathBuf::from("/home/me/a b.txt"), PathBuf::from("/tmp/c.md")] });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!(got.member, "OpenFile");
    assert_eq!(got.args[0].as_str(), Some("x11:1a2b"));
    let o = &got.args[2];
    assert_eq!(o.get("multiple").and_then(Value::as_bool), Some(true));
    assert_eq!(o.get("modal").and_then(Value::as_bool), Some(true));
    assert_eq!(o.get("accept_label").and_then(Value::as_str), Some("Load"));
    let folder: Vec<u8> = o.get("current_folder").unwrap().items().iter().map(|b| b.as_i64().unwrap() as u8).collect();
    assert_eq!(folder, b"/home/me\0");
    let filters = o.get("filters").unwrap().items();
    assert_eq!(filters.len(), 2);
    assert_eq!(filters[0].items()[0].as_str(), Some("Notes"));
    let globs: Vec<(i64, &str)> = filters[0].items()[1].items().iter().map(|p| (p.items()[0].as_i64().unwrap(), p.items()[1].as_str().unwrap())).collect();
    assert_eq!(globs, [(0, "*.txt"), (0, "*.md")]);
    assert_eq!(filters[1].items()[1].items()[0].items()[0].as_i64(), Some(1), "a MIME type filter");

    // save, with a suggested name
    let id = s.save_file(&FileDialog::new("file:///tmp/new.txt").name("new.txt"));
    assert_eq!(next(&mut s, &woken, &mut pending), Event::Files { request: id, paths: vec![PathBuf::from("/tmp/new.txt")] });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!(got.member, "SaveFile");
    assert_eq!(got.args[2].get("current_name").and_then(Value::as_str), Some("new.txt"));
    assert!(got.args[2].get("multiple").is_none());

    // a folder
    let id = s.choose_folder(&FileDialog::new("file:///srv"));
    assert_eq!(next(&mut s, &woken, &mut pending), Event::Files { request: id, paths: vec![PathBuf::from("/srv")] });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!((got.member.as_str(), got.args[2].get("directory").and_then(Value::as_bool)), ("OpenFile", Some(true)));

    // cancelled: no paths
    let id = s.open_files(&FileDialog::new("cancel"));
    assert_eq!(next(&mut s, &woken, &mut pending), Event::Files { request: id, paths: vec![] });
}

#[test]
fn dialogs_fail_without_a_portal() {
    let Some(bus) = bus() else { return };
    let (mut s, woken) = services(&bus, |_| {});
    let id = s.open_files(&FileDialog::new("Open"));
    match next(&mut s, &woken, &mut Vec::new()) {
        Event::Failed { request, error } => {
            assert_eq!(request, id);
            assert!(error.contains("ServiceUnknown") || error.contains("not provided"), "{error}");
        }
        e => panic!("{e:?}"),
    }
}

#[test]
fn no_session_bus_fails_at_once() {
    let mut o = Options::new("org.example.Test", "Test");
    o.session_address = Some("unix:path=/nonexistent/rf-services-bus".into());
    let mut s = Services::new(o);
    let (tx, woken) = mpsc::channel();
    s.set_waker(move || {
        let _ = tx.send(());
    });
    let id = s.notify(&Notification::new("x", "y"));
    assert!(matches!(next(&mut s, &woken, &mut Vec::new()), Event::Failed { request, .. } if request == id));
}

/// The fake notification server: ids from 7 up. A notification with a
/// "show" button gets that button clicked at once.
fn fake_notifications(bus: &PrivateBus) -> mpsc::Receiver<Got> {
    let mut next_id = 7u32;
    fake(bus, &["org.freedesktop.Notifications"], move |c, m, args| match m.member.as_deref() {
        Some("Notify") => {
            let id = next_id;
            next_id += 1;
            c.send(&m.reply().with_args(&[Value::U32(id)])).unwrap();
            if args[5].items().iter().any(|a| a.as_str() == Some("show")) {
                let s = Message::signal("/org/freedesktop/Notifications", "org.freedesktop.Notifications", "ActionInvoked").with_args(&[Value::U32(id), Value::str("show")]);
                c.send(&s).unwrap();
            }
        }
        Some("CloseNotification") => {
            c.send(&m.reply()).unwrap();
            let s = Message::signal("/org/freedesktop/Notifications", "org.freedesktop.Notifications", "NotificationClosed").with_args(&[args[0].clone(), Value::U32(3)]);
            c.send(&s).unwrap();
        }
        _ => {
            c.send(&m.error("org.freedesktop.DBus.Error.UnknownMethod", "?")).unwrap();
        }
    })
}

#[test]
fn notifications_show_click_and_close() {
    let Some(bus) = bus() else { return };
    let calls = fake_notifications(&bus);
    let (mut s, woken) = services(&bus, |_| {});
    let mut pending = Vec::new();

    let n = Notification::new("Saved", "scene.rf").icon("/usr/share/icons/x.png").action("show", "Show").action("undo", "Undo");
    let id = s.notify(&n);
    assert_eq!(next(&mut s, &woken, &mut pending), Event::NotificationAction { request: id, action: "show".into() });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!(got.member, "Notify");
    let a = &got.args;
    assert_eq!((a[0].as_str(), a[2].as_str(), a[3].as_str(), a[4].as_str()), (Some("Test"), Some("file:///usr/share/icons/x.png"), Some("Saved"), Some("scene.rf")));
    let actions: Vec<&str> = a[5].items().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(actions, ["default", "", "show", "Show", "undo", "Undo"]);
    assert_eq!(a[6].get("desktop-entry").and_then(Value::as_str), Some("org.example.Test"));

    // close it: the server closes id 7 and says so
    s.close_notification(id);
    assert_eq!(next(&mut s, &woken, &mut pending), Event::NotificationClosed { request: id });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!((got.member.as_str(), got.args[0].as_i64()), ("CloseNotification", Some(7)));

    // closed right away, before the server told its id
    let id = s.notify(&Notification::new("Quick", ""));
    s.close_notification(id);
    assert_eq!(next(&mut s, &woken, &mut pending), Event::NotificationClosed { request: id });
}

#[test]
fn sandboxed_notifications_use_the_portal() {
    let Some(bus) = bus() else { return };
    let calls = fake(&bus, &["org.freedesktop.portal.Desktop"], |c, m, args| {
        if m.member.as_deref() == Some("AddNotification") {
            let s = Message::signal("/org/freedesktop/portal/desktop", "org.freedesktop.portal.Notification", "ActionInvoked").with_args(&[args[0].clone(), Value::str("default"), Value::Array("v".into(), vec![])]);
            c.send(&s).unwrap();
        }
        c.send(&m.reply()).unwrap();
    });
    let (mut s, woken) = services(&bus, |o| o.sandboxed = Some(true));
    let mut pending = Vec::new();
    let id = s.notify(&Notification::new("Hi", "there").icon("dialog-information").action("ok", "OK"));
    assert_eq!(next(&mut s, &woken, &mut pending), Event::NotificationAction { request: id, action: "default".into() });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!(got.member, "AddNotification");
    assert_eq!(got.args[0].as_str(), Some(format!("rf{}", id.0).as_str()));
    let n = &got.args[1];
    assert_eq!((n.get("title").and_then(Value::as_str), n.get("body").and_then(Value::as_str)), (Some("Hi"), Some("there")));
    let button = &n.get("buttons").unwrap().items()[0];
    assert_eq!((button.get("label").and_then(Value::as_str), button.get("action").and_then(Value::as_str)), (Some("OK"), Some("ok")));
    assert_eq!(n.get("icon").unwrap().items()[0].as_str(), Some("themed"));
    s.close_notification(id);
    assert_eq!(next(&mut s, &woken, &mut pending), Event::NotificationClosed { request: id });
    assert_eq!(calls.recv_timeout(T).unwrap().member, "RemoveNotification");
}

/// A stand-in for `xdg-open` that writes its arguments to a file.
fn fake_opener(dir: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let log = dir.join("opened.txt");
    let script = dir.join("open.sh");
    std::fs::write(&script, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\n", log.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

#[test]
fn urls_open_through_the_portal_or_the_fallback() {
    let Some(bus) = bus() else { return };
    let calls = fake_portal(&bus);
    let dir = TempDir::new("open");
    let (script, log) = fake_opener(&dir.0);
    let (mut s, woken) = services(&bus, |o| o.opener = Some(script.clone()));
    let mut pending = Vec::new();

    // the portal opens https
    let id = s.open_url("https://example.org/a?b=c").unwrap();
    assert_eq!(next(&mut s, &woken, &mut pending), Event::Opened { request: id });
    let got = calls.recv_timeout(T).unwrap();
    assert_eq!((got.member.as_str(), got.args[1].as_str()), ("OpenURI", Some("https://example.org/a?b=c")));
    assert!(got.args[2].get("handle_token").is_some());

    // the portal refuses this one: the fallback program opens it
    let id = s.open_path(Path::new("/tmp/some file.txt")).unwrap();
    assert_eq!(next(&mut s, &woken, &mut pending), Event::Opened { request: id });
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "file:///tmp/some%20file.txt\n");

    // schemes the app did not allow never get anywhere
    assert!(s.open_url("smb://server/share").is_err());
    let mut strict = Options::new("x", "x");
    strict.allowed_schemes = vec!["https".into()];
    assert!(Services::new(strict).open_url("mailto:a@b.c").is_err());
}

#[test]
fn the_guide_example_works() {
    let Some(bus) = bus() else { return };
    let _portal = fake_portal(&bus);
    let _notifications = fake_notifications(&bus);
    let dir = TempDir::new("example");
    let (script, log) = fake_opener(&dir.0);
    let (s, woken) = services(&bus, |o| o.opener = Some(script.clone()));
    let mut notes = example::Notes::new(s);
    // File > Open: the fake portal picks /tmp/picked.txt
    notes.open_dialog();
    while notes.opened.is_empty() {
        woken.recv_timeout(T).expect("no answer");
        notes.events();
    }
    assert_eq!(notes.opened, ["/tmp/picked.txt"]);
    // saved: the fake server clicks "Show folder", and the folder opens
    notes.saved(dir.0.join("note.txt"));
    while !log.exists() {
        woken.recv_timeout(T).expect("no answer");
        notes.events();
    }
    while std::fs::read_to_string(&log).unwrap().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(std::fs::read_to_string(&log).unwrap(), format!("{}\n", rf_services::file_url(&dir.0)));
}

#[test]
fn a_second_instance_forwards_its_launch() {
    let dir = TempDir::new("instance");
    let make = || {
        let mut o = Options::new("org.example.Single", "Single");
        o.runtime_dir = Some(dir.0.clone());
        o.url_schemes = vec!["single".into()];
        let mut s = Services::new(o);
        let (tx, rx) = mpsc::channel();
        s.set_waker(move || {
            let _ = tx.send(());
        });
        (s, rx)
    };
    let (mut first, woken) = make();
    let own = Launch::new(vec!["app".into()], "/".into(), &[]);
    assert_eq!(first.claim_instance(own.clone()).unwrap(), Claim::Primary(own));

    // a second launch on another thread (a separate process works the same)
    let (mut second, _) = make();
    let launch = Launch::new(vec!["app".into(), "single://item/42".into(), "--verbose".into()], "/work".into(), &[]);
    let forwarded = std::thread::spawn(move || second.claim_instance(launch).unwrap()).join().unwrap();
    assert_eq!(forwarded, Claim::Forwarded);
    match next(&mut first, &woken, &mut Vec::new()) {
        Event::Launch(l) => {
            assert_eq!(l.args, ["app", "single://item/42", "--verbose"]);
            assert_eq!(l.cwd, Path::new("/work"));
            assert_eq!(l.urls, ["single://item/42"]);
        }
        e => panic!("{e:?}"),
    }

    // when the first instance ends, the next launch is the first again
    drop(first);
    let (mut third, _) = make();
    assert!(matches!(third.claim_instance(Launch::default()).unwrap(), Claim::Primary(_)));
}

#[test]
fn a_stale_socket_is_replaced() {
    let dir = TempDir::new("stale");
    // a socket file left by a crashed instance (no lock is held)
    let stale = std::os::unix::net::UnixListener::bind(dir.0.join("org.example.Stale.socket")).unwrap();
    drop(stale);
    let mut o = Options::new("org.example.Stale", "Stale");
    o.runtime_dir = Some(dir.0.clone());
    let mut s = Services::new(o);
    assert!(matches!(s.claim_instance(Launch::default()).unwrap(), Claim::Primary(_)));
}

#[test]
fn schemes_and_file_types_register_into_xdg_folders() {
    let dir = TempDir::new("register");
    let data = dir.0.join("data");
    let config = dir.0.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("mimeapps.list"), "[Default Applications]\ntext/html=firefox.desktop;\n").unwrap();
    let mut r = Registration::new("org.example.Notes", "Notes");
    r.exec = "/opt/my notes/notes".into();
    r.icon = "notes".into();
    r.schemes = vec!["notes".into()];
    r.file_types = vec![FileType { mime: "application/x-example-note".into(), extensions: vec!["note".into()], description: "A <note>".into() }];
    r.refresh = false;
    r.data_home = Some(data.clone());
    r.config_home = Some(config.clone());
    rf_services::register(&r).unwrap();

    let desktop = std::fs::read_to_string(data.join("applications/org.example.Notes.desktop")).unwrap();
    assert_eq!(desktop, "[Desktop Entry]\nType=Application\nName=Notes\nExec=\"/opt/my notes/notes\" %U\nIcon=notes\nTerminal=false\nMimeType=x-scheme-handler/notes;application/x-example-note;\n");
    let list = std::fs::read_to_string(config.join("mimeapps.list")).unwrap();
    assert_eq!(list, "[Default Applications]\ntext/html=firefox.desktop;\nx-scheme-handler/notes=org.example.Notes.desktop;\napplication/x-example-note=org.example.Notes.desktop;\n");
    let package = std::fs::read_to_string(data.join("mime/packages/org.example.Notes.xml")).unwrap();
    assert!(package.contains("<mime-type type=\"application/x-example-note\">") && package.contains("<glob pattern=\"*.note\"/>") && package.contains("A &lt;note&gt;"), "{package}");

    rf_services::unregister(&r).unwrap();
    assert!(!data.join("applications/org.example.Notes.desktop").exists());
    assert!(!data.join("mime/packages/org.example.Notes.xml").exists());
    assert_eq!(std::fs::read_to_string(config.join("mimeapps.list")).unwrap(), "[Default Applications]\ntext/html=firefox.desktop;\n");

    // bad input is refused before anything is written
    let mut bad = r.clone();
    bad.schemes = vec!["no spaces".into()];
    assert!(rf_services::register(&bad).is_err());
    bad = r.clone();
    bad.app_id = "../x".into();
    assert!(rf_services::register(&bad).is_err());
    bad = r.clone();
    bad.name = "two\nlines".into();
    assert!(rf_services::register(&bad).is_err());
}

#[test]
fn request_ids_are_unique() {
    // no bus, and a fallback that does nothing: nothing opens
    let mut o = Options::new("x", "x");
    o.session_address = Some("unix:path=/nonexistent/rf-services-bus".into());
    o.opener = Some("/bin/false".into());
    let mut s = Services::new(o);
    let a = s.open_url("https://a").unwrap();
    let b = s.open_url("https://b").unwrap();
    assert_ne!(a, b);
    assert!(a < b);
    let _: RequestId = a;
}
