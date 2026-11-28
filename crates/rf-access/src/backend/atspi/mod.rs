//! The Linux backend: AT-SPI2 over D-Bus, for Orca and other tools.
//!
//! Threads: one worker owns all state and does all writing; one reader
//! thread per bus connection blocks on its socket and passes the messages
//! to the worker. The worker blocks on one queue that also carries the UI
//! thread's updates, so nothing polls and the UI thread never waits.
//!
//! Start-up: on the session bus, read `org.a11y.Status` (`IsEnabled`,
//! `ScreenReaderEnabled`) and watch it. When it is on (or forced), ask for
//! the accessibility bus address (`org.a11y.Bus.GetAddress`), connect to
//! that bus, embed the application in the registry
//! (`org.a11y.atspi.Socket.Embed`) and ask the UI for snapshots.
//!
//! Objects: the application root has one frame per window (`f<key>`), and
//! each frame the nodes of that window's UI (`w<key>n<node>`, with
//! `p<part>` for the parts of a native widget).
//!
//! Coordinates: on X11 the app tells each window's place on the screen
//! (`Window::set_geometry`), so screen coordinates are real, in device
//! pixels. Wayland does not tell a window where it is: there screen
//! coordinates are the window's own (logical pixels), so mouse review
//! and flat review are off by the window's position.

mod consts;
mod objects;

use crate::{Link, Options, Update, WindowKey, diff};
use objects::{Frame, ROOT_PATH, Tree, frame_in};
use rf_dbus::{Connection, Kind, Message, Receiver, Sender, Value, dispatch};
use std::sync::mpsc;
use std::time::Duration;

const STATUS: &str = "org.a11y.Status";
const A11Y_BUS: &str = "org.a11y.Bus";
const A11Y_BUS_PATH: &str = "/org/a11y/bus";
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Session,
    A11y,
}

enum Event {
    Ui(Update),
    Bus(Source, Message),
    Closed(Source),
}

pub fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    let (tx, rx) = mpsc::channel();
    let to_worker = tx.clone();
    std::thread::Builder::new().name("rf-access".into()).spawn(move || run(options, link, to_worker, rx)).ok()?;
    Some(Box::new(move |u| {
        let _ = tx.send(Event::Ui(u));
    }))
}

/// Reads messages on its own thread and passes them to the worker.
fn read_on_thread(mut r: Receiver, tx: mpsc::Sender<Event>, source: Source) {
    let _ = std::thread::Builder::new().name("rf-access-read".into()).spawn(move || {
        loop {
            match r.read() {
                Ok(m) => {
                    if tx.send(Event::Bus(source, m)).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    let _ = tx.send(Event::Closed(source));
                    return;
                }
            }
        }
    });
}

/// The status flags that turn the bridge on.
#[derive(Default)]
struct Status {
    enabled: bool,
    screen_reader: bool,
}

impl Status {
    fn on(&self) -> bool {
        self.enabled || self.screen_reader
    }

    /// Takes `IsEnabled` and `ScreenReaderEnabled` from a property dict.
    fn read(&mut self, props: &Value) {
        if let Some(v) = props.get("IsEnabled").and_then(Value::as_bool) {
            self.enabled = v;
        }
        if let Some(v) = props.get("ScreenReaderEnabled").and_then(Value::as_bool) {
            self.screen_reader = v;
        }
    }
}

/// The connection to the accessibility bus while the bridge is on.
struct Live {
    out: Sender,
    tree: Tree,
    embed_serial: u32,
}

impl Live {
    fn connect(address: &str, options: &Options, link: &Link, frames: &[Frame], tx: &mpsc::Sender<Event>) -> Option<Live> {
        let c = match Connection::open(address) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("accessibility: cannot connect to the accessibility bus: {e}");
                return None;
            }
        };
        let (mut out, receiver, name) = c.split();
        read_on_thread(receiver, tx.clone(), Source::A11y);
        let mut tree = Tree::new(name.clone(), options.app_name.clone(), link.clone());
        tree.frames = frames.iter().map(|f| Frame { snap: None, title: f.title.clone(), ..*f }).collect();
        let embed = Message::call(Some("org.a11y.atspi.Registry"), ROOT_PATH, "org.a11y.atspi.Socket", "Embed").with_args(&[Value::Struct(vec![Value::str(name), Value::Path(ROOT_PATH.into())])]);
        let embed_serial = out.send(&embed).ok()?;
        link.set_active(true);
        Some(Live { out, tree, embed_serial })
    }

    fn send_all(&mut self, msgs: Vec<Message>) {
        for m in msgs {
            let _ = self.out.send(&m);
        }
    }

    fn message(&mut self, m: Message) {
        match m.kind {
            Kind::Call => {
                if let Some(reply) = dispatch(&mut self.tree, &m) {
                    let _ = self.out.send(&reply);
                }
            }
            Kind::Return if m.reply_serial == Some(self.embed_serial) => {
                // the registry's desktop is our parent
                if let Ok(args) = m.args()
                    && let [Value::Struct(f)] = args.as_slice()
                    && let [bus, path] = f.as_slice()
                {
                    self.tree.desktop = (bus.as_str().unwrap_or_default().into(), path.as_str().unwrap_or_default().into());
                }
                let msgs: Vec<Message> = self.tree.frames.iter().filter(|f| f.focused).flat_map(|f| self.tree.window_events(f.key)).collect();
                self.send_all(msgs);
            }
            Kind::Error if m.reply_serial == Some(self.embed_serial) => {
                eprintln!("accessibility: the registry did not embed us: {}", m.error_text());
            }
            _ => {}
        }
    }

    /// The frame of `key`; a new one is announced.
    fn frame(&mut self, key: WindowKey) -> &mut Frame {
        if !self.tree.frames.iter().any(|f| f.key == key) {
            self.tree.frame(key);
            let m = self.tree.frame_event(key, true);
            let _ = self.out.send(&m);
        }
        self.tree.frame(key)
    }

    fn snapshot(&mut self, key: WindowKey, s: crate::Snapshot) {
        // the first snapshot is only answered from; later ones are compared
        if let Some(old) = self.frame(key).snap.replace(s) {
            let new = self.tree.frame(key).snap.as_ref().unwrap();
            let changes = diff(&old, new);
            let msgs = self.tree.events(key, &old, &changes);
            self.send_all(msgs);
        }
    }

    fn window(&mut self, key: WindowKey, title: &str, focused: bool) {
        let f = self.frame(key);
        let (new_title, new_focus) = (f.title != title, f.focused != focused);
        (f.title, f.focused) = (title.to_string(), focused);
        let mut msgs = Vec::new();
        if new_title {
            msgs.extend(self.tree.title_event(key));
        }
        if new_focus {
            msgs.extend(self.tree.window_events(key));
        }
        self.send_all(msgs);
    }

    fn close(&mut self, key: WindowKey) {
        if self.tree.frames.iter().any(|f| f.key == key) {
            let m = self.tree.frame_event(key, false);
            self.tree.frames.retain(|f| f.key != key);
            let _ = self.out.send(&m);
        }
    }
}

/// What the worker knows of the windows while no screen reader listens:
/// titles, focus and places (no snapshots).
fn remember(frames: &mut Vec<Frame>, u: &Update, app_name: &str) {
    match u {
        Update::Snapshot(key, _) => {
            frame_in(frames, *key, app_name);
        }
        Update::Window { key, title, focused } => {
            let f = frame_in(frames, *key, app_name);
            (f.title, f.focused) = (title.clone(), *focused);
        }
        Update::Geometry { key, origin, scale } => {
            let f = frame_in(frames, *key, app_name);
            (f.origin, f.scale) = (*origin, *scale);
        }
        Update::Close(key) => frames.retain(|f| f.key != *key),
        // (AT-SPI needs no OS window)
        Update::Native(..) | Update::Quit => {}
    }
}

/// The session bus side: the status and where the accessibility bus is.
struct Session {
    out: Option<Sender>,
    /// The accessibility bus address, once known.
    address: Option<String>,
    /// The serial of a `GetAddress` call that has no answer yet.
    asking: Option<u32>,
}

fn get_address() -> Message {
    Message::call(Some(A11Y_BUS), A11Y_BUS_PATH, A11Y_BUS, "GetAddress")
}

/// Connects to the session bus: reads the status and keeps watching it.
/// Asks for the accessibility bus address only when it is needed (asking
/// can start the AT-SPI bus launcher).
fn session(options: &Options, status: &mut Status, tx: &mpsc::Sender<Event>) -> Option<Session> {
    let preset = options.a11y_address.clone().or_else(|| std::env::var("AT_SPI_BUS_ADDRESS").ok().filter(|a| !a.is_empty()));
    if options.force && preset.is_some() {
        return Some(Session { out: None, address: preset, asking: None });
    }
    let address = options.session_address.clone().or_else(rf_dbus::session_address)?;
    let mut c = Connection::open(&address).ok()?;
    if !options.force {
        let m = Message::call(Some(A11Y_BUS), A11Y_BUS_PATH, rf_dbus::PROPERTIES, "GetAll").with_args(&[Value::str(STATUS)]);
        if let Ok(r) = c.call(m, TIMEOUT)
            && let Ok(args) = r.args()
            && let Some(props) = args.first()
        {
            status.read(props);
        }
        let _ = c.add_match(&format!("type='signal',interface='{}',member='PropertiesChanged',path='{A11Y_BUS_PATH}'", rf_dbus::PROPERTIES));
    }
    let mut a11y = preset;
    if a11y.is_none() && (options.force || status.on()) {
        let r = c.call(get_address(), TIMEOUT).ok()?;
        a11y = Some(r.args().ok()?.first()?.as_str()?.to_string());
    }
    if options.force {
        return Some(Session { out: None, address: a11y, asking: None });
    }
    let (sender, receiver, _) = c.split();
    read_on_thread(receiver, tx.clone(), Source::Session);
    Some(Session { out: Some(sender), address: a11y, asking: None })
}

fn run(options: Options, link: Link, tx: mpsc::Sender<Event>, rx: mpsc::Receiver<Event>) {
    let mut status = Status::default();
    let Some(mut session) = session(&options, &mut status, &tx) else { return };
    // the windows' titles, focus and places, kept while no screen reader listens
    let mut frames: Vec<Frame> = Vec::new();
    let mut live: Option<Live> = None;
    let wanted = |s: &Status| options.force || s.on();
    if wanted(&status)
        && let Some(a) = &session.address
    {
        live = Live::connect(a, &options, &link, &frames, &tx);
    }
    for ev in rx.iter() {
        match ev {
            Event::Ui(Update::Quit) => break,
            Event::Ui(u) => {
                remember(&mut frames, &u, &options.app_name);
                let Some(l) = &mut live else { continue };
                match u {
                    Update::Snapshot(key, s) => l.snapshot(key, s),
                    Update::Window { key, title, focused } => l.window(key, &title, focused),
                    Update::Geometry { key, origin, scale } => {
                        let f = l.frame(key);
                        (f.origin, f.scale) = (origin, scale);
                    }
                    Update::Close(key) => l.close(key),
                    Update::Native(..) | Update::Quit => {}
                }
            }
            Event::Bus(Source::A11y, m) => {
                if let Some(l) = &mut live {
                    l.message(m);
                }
            }
            Event::Bus(Source::Session, m) if m.kind == Kind::Return && m.reply_serial.is_some() && m.reply_serial == session.asking => {
                // the answer to GetAddress
                session.asking = None;
                session.address = m.args().ok().and_then(|a| a.first().and_then(Value::as_str).map(str::to_string));
                if let Some(a) = &session.address
                    && live.is_none()
                    && wanted(&status)
                {
                    live = Live::connect(a, &options, &link, &frames, &tx);
                }
            }
            Event::Bus(Source::Session, m) => {
                // PropertiesChanged(interface, changed, invalidated) of org.a11y.Status
                let Ok(args) = m.args() else { continue };
                if m.kind != Kind::Signal || args.first().and_then(Value::as_str) != Some(STATUS) {
                    continue;
                }
                status.read(&args[1]);
                match (&live, wanted(&status), &session.address) {
                    (None, true, Some(a)) => live = Live::connect(a, &options, &link, &frames, &tx),
                    (None, true, None) if session.asking.is_none() => {
                        session.asking = session.out.as_mut().and_then(|o| o.send(&get_address()).ok());
                    }
                    (Some(_), on, _) => link.set_active(on),
                    _ => {}
                }
            }
            Event::Closed(Source::A11y) => {
                live = None;
                link.set_active(false);
            }
            Event::Closed(Source::Session) => {}
        }
    }
    link.set_active(false);
    if let Some(l) = live {
        l.out.shutdown();
    }
    if let Some(s) = session.out {
        s.shutdown();
    }
}
