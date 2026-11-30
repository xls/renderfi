//! What the screen reader tests share: a fake AT-SPI bus launcher and
//! registry, a screen reader's view of the app (`Reader`), and waiting.
//! Everything runs on a private `dbus-daemon`, never the user's session bus.

#![allow(dead_code)]

use rf_access::{Bridge, Options};
use rf_dbus::{Call, Connection, Fault, Interface, Kind, Message, Method, Object, PrivateBus, Property, Value, dispatch};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use renderfi::time::Instant;

pub const T: Duration = Duration::from_secs(5);
pub const ATSPI: &str = "org.a11y.atspi.";
pub const ROOT: &str = "/org/a11y/atspi/accessible/root";

pub static BUS: Interface = Interface { name: "org.a11y.Bus", methods: &[Method { name: "GetAddress", args: "", reply: "s" }], properties: &[], signals: &[] };
pub static STATUS: Interface = Interface {
    name: "org.a11y.Status",
    methods: &[],
    properties: &[Property { name: "IsEnabled", sig: "b", writable: false }, Property { name: "ScreenReaderEnabled", sig: "b", writable: false }],
    signals: &[],
};
pub static SOCKET: Interface = Interface { name: "org.a11y.atspi.Socket", methods: &[Method { name: "Embed", args: "(so)", reply: "(so)" }], properties: &[], signals: &[] };

/// The bus launcher and the registry, as far as an app sees them.
pub struct Fake {
    address: String,
    screen_reader: Arc<Mutex<bool>>,
    embedded: mpsc::Sender<String>,
    own_name: String,
}

impl Object for Fake {
    fn interfaces(&self, path: &str) -> Option<Vec<&'static Interface>> {
        match path {
            "/org/a11y/bus" => Some(vec![&BUS, &STATUS]),
            ROOT => Some(vec![&SOCKET]),
            _ => None,
        }
    }
    fn call(&mut self, c: &Call) -> Result<Vec<Value>, Fault> {
        match c.member {
            "GetAddress" => Ok(vec![Value::str(&self.address)]),
            _ => {
                let app = c.args[0].items()[0].as_str().unwrap_or_default().to_string();
                let _ = self.embedded.send(app);
                Ok(vec![Value::Struct(vec![Value::str(&self.own_name), Value::Path(ROOT.into())])])
            }
        }
    }
    fn get(&self, _: &str, _: &str, name: &str) -> Option<Value> {
        Some(Value::Bool(name == "ScreenReaderEnabled" && *self.screen_reader.lock().unwrap()))
    }
}

pub fn start_fake(bus: &PrivateBus, screen_reader: Arc<Mutex<bool>>) -> mpsc::Receiver<String> {
    let mut c = Connection::open(bus.address()).unwrap();
    assert!(c.request_name("org.a11y.Bus").unwrap());
    assert!(c.request_name("org.a11y.atspi.Registry").unwrap());
    let (tx, rx) = mpsc::channel();
    let mut fake = Fake { address: bus.address().to_string(), screen_reader, embedded: tx, own_name: c.unique_name().to_string() };
    std::thread::spawn(move || {
        while let Ok(m) = c.read() {
            if let Some(r) = dispatch(&mut fake, &m) {
                let _ = c.send(&r);
            }
        }
    });
    rx
}

/// A screen reader's view: calls to the app, and its events.
pub struct Reader {
    pub c: Connection,
    pub app: String,
    /// Events read but not checked yet.
    pub events: Vec<Message>,
}

impl Reader {
    pub fn call(&mut self, path: &str, iface: &str, member: &str, args: &[Value]) -> Vec<Value> {
        let m = Message::call(Some(&self.app), path, &format!("{ATSPI}{iface}"), member).with_args(args);
        self.c.call(m, T).unwrap_or_else(|e| panic!("{iface}.{member} on {path}: {e}")).args().unwrap()
    }

    pub fn prop(&mut self, path: &str, iface: &str, name: &str) -> Value {
        self.c.get_property(&self.app, path, &format!("{ATSPI}{iface}"), name, T).unwrap()
    }

    pub fn children(&mut self, path: &str) -> Vec<String> {
        let r = self.call(path, "Accessible", "GetChildren", &[]);
        r[0].items().iter().map(|s| s.items()[1].as_str().unwrap().to_string()).collect()
    }

    pub fn role(&mut self, path: &str) -> u32 {
        self.call(path, "Accessible", "GetRole", &[])[0].as_i64().unwrap() as u32
    }

    pub fn name(&mut self, path: &str) -> String {
        self.prop(path, "Accessible", "Name").as_str().unwrap().to_string()
    }

    pub fn states(&mut self, path: &str) -> u64 {
        let r = self.call(path, "Accessible", "GetState", &[]);
        let w = r[0].items();
        w[0].as_i64().unwrap() as u64 | (w[1].as_i64().unwrap() as u64) << 32
    }

    /// Walks the tree from the application root: (path, role, name) of every object.
    pub fn walk(&mut self) -> Vec<(String, u32, String)> {
        let mut out = Vec::new();
        let mut stack = vec![ROOT.to_string()];
        while let Some(p) = stack.pop() {
            let (role, name) = (self.role(&p), self.name(&p));
            let kids = self.children(&p);
            stack.extend(kids.into_iter().rev());
            out.push((p, role, name));
        }
        out
    }

    pub fn find(&mut self, role: u32, name: &str) -> String {
        let all = self.walk();
        all.iter().find(|(_, r, n)| *r == role && n == name).unwrap_or_else(|| panic!("no role {role} named {name:?} in {all:#?}")).0.clone()
    }

    /// Waits for an event (an `org.a11y.atspi.Event.Object` signal).
    /// Other events are kept for later calls, so the order of the checks
    /// does not matter.
    pub fn event(&mut self, path: &str, member: &str, detail: &str) -> Vec<Value> {
        let matches = |m: &Message| {
            let args = m.args().unwrap();
            m.path.as_deref() == Some(path) && m.member.as_deref() == Some(member) && args[0].as_str() == Some(detail)
        };
        if let Some(i) = self.events.iter().position(matches) {
            return self.events.remove(i).args().unwrap();
        }
        self.c.receiver.set_timeout(Some(T)).unwrap();
        loop {
            let m = self.c.read().unwrap_or_else(|e| {
                let seen: Vec<_> = self.events.iter().map(|m| (m.path.clone(), m.member.clone(), m.args().unwrap()[0].clone())).collect();
                panic!("no {member}:{detail} on {path} ({e}); saw {seen:#?}")
            });
            if m.kind != Kind::Signal || m.interface.as_deref() != Some("org.a11y.atspi.Event.Object") {
                continue;
            }
            if matches(&m) {
                return m.args().unwrap();
            }
            self.events.push(m);
        }
    }
}

pub fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + T;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A bridge on a private bus without a registry (the `Embed` call fails;
/// the objects still answer), and a screen reader's view of it.
pub fn connect(bus: &PrivateBus, opts: Options) -> (Bridge, Reader) {
    let opts = Options { force: true, a11y_address: Some(bus.address().into()), ..opts };
    let bridge = Bridge::start(opts, || {});
    wait_for("the bridge to start", || bridge.is_active());
    (bridge, reader_of(bus))
}

/// A screen reader's view of the only app on a bus without a registry,
/// listening to its events.
pub fn reader_of(bus: &PrivateBus) -> Reader {
    let mut c = Connection::open(bus.address()).unwrap();
    let r = c.call(Message::call(Some(rf_dbus::BUS_NAME), rf_dbus::BUS_PATH, rf_dbus::BUS_NAME, "ListNames"), T).unwrap();
    let app = r.args().unwrap()[0].items().iter().filter_map(Value::as_str).find(|n| n.starts_with(':') && *n != c.unique_name()).unwrap().to_string();
    c.add_match("type='signal',interface='org.a11y.atspi.Event.Object'").unwrap();
    Reader { c, app, events: Vec::new() }
}
