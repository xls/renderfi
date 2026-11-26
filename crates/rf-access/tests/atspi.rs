//! The AT-SPI bridge, driven over D-Bus as a screen reader would drive it.
//!
//! Everything runs on a private `dbus-daemon` started here (skipped when it
//! is not installed), never on the user's session bus. A small fake plays
//! the parts of the AT-SPI bus launcher (`org.a11y.Bus`, `org.a11y.Status`)
//! and of the registry (`Socket.Embed`); the private bus is both the
//! session bus and the accessibility bus.

#![cfg(target_os = "linux")]

use renderfi::Ui;
use rf_access::{AccessId, Bridge, Options};
use rf_dbus::{Call, Connection, Fault, Interface, Kind, Message, Method, Object, PrivateBus, Property, Value, dispatch};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const T: Duration = Duration::from_secs(5);
const ATSPI: &str = "org.a11y.atspi.";
const ROOT: &str = "/org/a11y/atspi/accessible/root";

static BUS: Interface = Interface { name: "org.a11y.Bus", methods: &[Method { name: "GetAddress", args: "", reply: "s" }], properties: &[], signals: &[] };
static STATUS: Interface = Interface {
    name: "org.a11y.Status",
    methods: &[],
    properties: &[Property { name: "IsEnabled", sig: "b", writable: false }, Property { name: "ScreenReaderEnabled", sig: "b", writable: false }],
    signals: &[],
};
static SOCKET: Interface = Interface { name: "org.a11y.atspi.Socket", methods: &[Method { name: "Embed", args: "(so)", reply: "(so)" }], properties: &[], signals: &[] };

/// The bus launcher and the registry, as far as an app sees them.
struct Fake {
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

fn start_fake(bus: &PrivateBus, screen_reader: Arc<Mutex<bool>>) -> mpsc::Receiver<String> {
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
struct Reader {
    c: Connection,
    app: String,
    /// Events read but not checked yet.
    events: Vec<Message>,
}

impl Reader {
    fn call(&mut self, path: &str, iface: &str, member: &str, args: &[Value]) -> Vec<Value> {
        let m = Message::call(Some(&self.app), path, &format!("{ATSPI}{iface}"), member).with_args(args);
        self.c.call(m, T).unwrap_or_else(|e| panic!("{iface}.{member} on {path}: {e}")).args().unwrap()
    }

    fn prop(&mut self, path: &str, iface: &str, name: &str) -> Value {
        self.c.get_property(&self.app, path, &format!("{ATSPI}{iface}"), name, T).unwrap()
    }

    fn children(&mut self, path: &str) -> Vec<String> {
        let r = self.call(path, "Accessible", "GetChildren", &[]);
        r[0].items().iter().map(|s| s.items()[1].as_str().unwrap().to_string()).collect()
    }

    fn role(&mut self, path: &str) -> u32 {
        self.call(path, "Accessible", "GetRole", &[])[0].as_i64().unwrap() as u32
    }

    fn name(&mut self, path: &str) -> String {
        self.prop(path, "Accessible", "Name").as_str().unwrap().to_string()
    }

    fn states(&mut self, path: &str) -> u64 {
        let r = self.call(path, "Accessible", "GetState", &[]);
        let w = r[0].items();
        w[0].as_i64().unwrap() as u64 | (w[1].as_i64().unwrap() as u64) << 32
    }

    /// Walks the tree from the application root: (path, role, name) of every object.
    fn walk(&mut self) -> Vec<(String, u32, String)> {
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

    fn find(&mut self, role: u32, name: &str) -> String {
        let all = self.walk();
        all.iter().find(|(_, r, n)| *r == role && n == name).unwrap_or_else(|| panic!("no role {role} named {name:?} in {all:#?}")).0.clone()
    }

    /// Waits for an event (an `org.a11y.atspi.Event.Object` signal).
    /// Other events are kept for later calls, so the order of the checks
    /// does not matter.
    fn event(&mut self, path: &str, member: &str, detail: &str) -> Vec<Value> {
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

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + T;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const MARKUP: &str = r#"<box style="flex-direction: column; width: 300">
  <box id="tools" role="toolbar" label="Tools" style="flex-direction: row">
    <box id="save" on-click="save" style="height: 20"><text>Save</text></box>
    <box id="grid" role="checkbox" on-click="grid" label="Show grid" style="height: 20; width: 20"/>
  </box>
  <input id="name" text="hello" style="height: 20"/>
  <box id="rough" role="slider" value-text="0.35" label="Roughness" focusable style="height: 20"/>
  <text id="status">Ready</text>
</box>"#;

#[test]
fn a_screen_reader_drives_the_bridge() {
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    for tool in ["orca", "accerciser"] {
        if std::process::Command::new("which").arg(tool).output().is_ok_and(|o| o.status.success()) {
            eprintln!("note: {tool} is installed (not run by this test)");
        }
    }
    let screen_reader = Arc::new(Mutex::new(false));
    let embedded = start_fake(&bus, screen_reader.clone());

    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let woken = Arc::new(Mutex::new(0));
    let w = woken.clone();
    // no limit on snapshots: each change below is checked at once
    let opts = Options { session_address: Some(bus.address().into()), snapshots_per_second: u32::MAX, ..Options::new("Test App") };
    let mut bridge = Bridge::start(opts, move || *w.lock().unwrap() += 1);

    // no screen reader: the bridge stays off and builds nothing
    std::thread::sleep(Duration::from_millis(200));
    assert!(!bridge.is_active());
    assert!(embedded.try_recv().is_err());

    // a screen reader starts: the status changes, the bridge embeds the app
    *screen_reader.lock().unwrap() = true;
    let mut other = Connection::open(bus.address()).unwrap();
    let changed = Value::Dict("s".into(), "v".into(), vec![(Value::str("ScreenReaderEnabled"), Value::variant(Value::Bool(true)))]);
    let signal = Message::signal("/org/a11y/bus", rf_dbus::PROPERTIES, "PropertiesChanged").with_args(&[Value::str("org.a11y.Status"), changed, Value::Array("s".into(), vec![])]);
    other.send(&signal).unwrap();
    let app = embedded.recv_timeout(T).expect("the app embeds itself in the registry");
    wait_for("the bridge to start", || bridge.is_active());
    assert!(*woken.lock().unwrap() > 0, "the UI thread was woken to send the tree");
    bridge.update(&ui, false);

    let mut sr = Reader { c: Connection::open(bus.address()).unwrap(), app, events: Vec::new() };
    sr.c.add_match("type='signal',interface='org.a11y.atspi.Event.Object'").unwrap();

    // the tree: application, frame, then renderfi's nodes
    assert_eq!(sr.role(ROOT), 75);
    assert_eq!(sr.name(ROOT), "Test App");
    assert_eq!(sr.prop(ROOT, "Application", "ToolkitName").as_str(), Some("renderfi"));
    let frame = sr.children(ROOT)[0].clone();
    assert_eq!((sr.role(&frame), sr.name(&frame)), (23, "Test App".to_string()));
    let save = sr.find(43, "Save");
    let grid = sr.find(7, "Show grid");
    let tools = sr.find(63, "Tools");
    let rough = sr.find(51, "Roughness");
    let status = sr.find(29, "Ready");
    let walk = sr.walk();
    let (input, ..) = walk.iter().find(|(_, r, _)| *r == 79).expect("an entry").clone();
    // parents and positions
    let parent = sr.prop(&save, "Accessible", "Parent");
    assert_eq!(parent.items()[1].as_str(), Some(tools.as_str()));
    assert_eq!(sr.call(&grid, "Accessible", "GetIndexInParent", &[])[0], Value::I32(1));
    // states: a check box can be checked, all are enabled and showing
    let s = sr.states(&grid);
    assert!(s & (1 << 41) != 0 && s & (1 << 4) == 0 && s & (1 << 8) != 0 && s & (1 << 25) != 0, "{s:b}");
    // interfaces, introspection, extents
    let ifaces = sr.call(&save, "Accessible", "GetInterfaces", &[]);
    let ifaces: Vec<&str> = ifaces[0].items().iter().filter_map(Value::as_str).collect();
    assert!(ifaces.contains(&"org.a11y.atspi.Action") && ifaces.contains(&"org.a11y.atspi.Component"), "{ifaces:?}");
    let xml = sr.c.call(Message::call(Some(&sr.app), &save, rf_dbus::INTROSPECTABLE, "Introspect"), T).unwrap();
    assert!(xml.args().unwrap()[0].as_str().unwrap().contains("<method name=\"DoAction\">"));
    let ext = sr.call(&save, "Component", "GetExtents", &[Value::U32(1)]);
    assert_eq!(ext[0].items()[3], Value::I32(20));
    // text and value
    assert_eq!(sr.call(&input, "Text", "GetText", &[Value::I32(0), Value::I32(-1)]), [Value::str("hello")]);
    assert_eq!(sr.prop(&input, "Text", "CharacterCount"), Value::I32(5));
    assert_eq!(sr.prop(&rough, "Value", "CurrentValue"), Value::F64(0.35));
    assert_eq!(sr.call(&status, "Text", "GetTextAtOffset", &[Value::I32(1), Value::U32(1)]), [Value::str("Ready"), Value::I32(0), Value::I32(5)]);

    // an action from the screen reader arrives as the renderfi action
    assert_eq!(sr.call(&save, "Action", "GetName", &[Value::I32(0)]), [Value::str("click")]);
    assert_eq!(sr.call(&grid, "Action", "GetName", &[Value::I32(0)]), [Value::str("toggle")]);
    assert_eq!(sr.call(&save, "Action", "DoAction", &[Value::I32(0)]), [Value::Bool(true)]);
    let mut actions = Vec::new();
    wait_for("the action", || {
        actions.extend(bridge.actions(&mut ui));
        !actions.is_empty()
    });
    assert_eq!((&*actions[0].name, actions[0].event), ("save", "click"));

    // focus moves to the text field: a focus event, and the caret
    let name_node = ui.find("name").unwrap();
    ui.focus(Some(name_node));
    ui.update(300.0, 200.0);
    bridge.update(&ui, true);
    let ev = sr.event(&input, "StateChanged", "focused");
    assert_eq!(ev[1], Value::I32(1));
    assert_eq!(sr.event(&input, "TextCaretMoved", "")[1], Value::I32(5));
    assert_eq!(sr.prop(&input, "Text", "CaretOffset"), Value::I32(5));
    assert_eq!(sr.call(&input, "Text", "GetSelection", &[Value::I32(0)]), [Value::I32(0), Value::I32(5)]);

    // typing replaces the selection: only the changed part is announced
    ui.insert_text("hi");
    ui.update(300.0, 200.0);
    bridge.update(&ui, true);
    let del = sr.event(&input, "TextChanged", "delete");
    assert_eq!((&del[1], &del[2], &del[3]), (&Value::I32(1), &Value::I32(4), &Value::variant(Value::str("ello"))));
    let ins = sr.event(&input, "TextChanged", "insert");
    assert_eq!(ins[3], Value::variant(Value::str("i")));
    let caret = sr.event(&input, "TextCaretMoved", "");
    assert_eq!(caret[1], Value::I32(2));

    // the screen reader sets the text (EditableText)
    assert_eq!(sr.call(&input, "EditableText", "SetTextContents", &[Value::str("new name")]), [Value::Bool(true)]);
    wait_for("the text", || {
        bridge.actions(&mut ui);
        ui.get(name_node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).as_deref() == Some("new name")
    });

    // a name change, a checked state, and a new child
    let status_node = ui.find("status").unwrap();
    ui.set(status_node, "text", "Saved").unwrap();
    ui.set(ui.find("grid").unwrap(), "checked", true).unwrap();
    let tools_node = ui.find("tools").unwrap();
    let new = ui.add(Some(tools_node), "box", "height: 20").unwrap();
    ui.set(new, "on-click", "open").unwrap();
    ui.add_text(new, "Open", "").unwrap();
    ui.update(300.0, 200.0);
    bridge.update(&ui, true);
    let ev = sr.event(&tools, "ChildrenChanged", "add");
    assert_eq!(ev[1], Value::I32(2));
    let open = ev[3].unwrap_variant().items()[1].as_str().unwrap().to_string();
    let ev = sr.event(&status, "PropertyChange", "accessible-name");
    assert_eq!(ev[3], Value::variant(Value::str("Saved")));
    let ev = sr.event(&grid, "StateChanged", "checked");
    assert_eq!(ev[1], Value::I32(1));
    assert_eq!(sr.name(&open), "Open");

    // removed: the old object is gone
    ui.destroy(new).unwrap();
    ui.update(300.0, 200.0);
    bridge.update(&ui, true);
    let ev = sr.event(&tools, "ChildrenChanged", "remove");
    assert_eq!(ev[1], Value::I32(2));
    let gone = sr.c.call(Message::call(Some(&sr.app), &open, "org.a11y.atspi.Accessible", "GetRole"), T).unwrap_err();
    assert!(gone.to_string().contains("UnknownObject"), "{gone}");

    // the window loses the focus (an "active" event from the start, when
    // the registry answered, may come first)
    bridge.set_window("Test App", false);
    while sr.event(&frame, "StateChanged", "active")[1] != Value::I32(0) {}
    drop(bridge);
}

#[test]
fn off_bridges_cost_nothing() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let mut b = Bridge::off();
    b.update(&ui, true);
    assert!(!b.is_active());
    assert!(b.actions(&mut ui).is_empty());
}

#[test]
fn snapshots_and_requests_without_a_bus() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let s = rf_access::Snapshot::capture(&ui).unwrap();
    let rough = s.get(AccessId::node(ui.find("rough").unwrap())).unwrap();
    assert_eq!(rough.range.map(|r| r.value), Some(0.35));
    let save = ui.find("save").unwrap();
    let acts = rf_access::apply(&mut ui, rf_access::Request::Click(AccessId::node(save)));
    assert_eq!(&*acts[0].name, "save");
    assert_eq!(ui.focused(), Some(save));
    // a change shows up in the diff
    ui.set(ui.find("status").unwrap(), "text", "Busy").unwrap();
    ui.update(300.0, 200.0);
    let s2 = rf_access::Snapshot::capture(&ui).unwrap();
    let changes = rf_access::diff(&s, &s2);
    assert!(changes.iter().any(|c| matches!(c, rf_access::Change::Name(_))), "{changes:?}");
    assert!(changes.iter().any(|c| matches!(c, rf_access::Change::Focus { .. })), "{changes:?}");
}

/// The client side Orca uses (libatspi, through Python), walking the tree
/// and pressing a button. Prints one line per object, then the action.
const LIBATSPI_WALK: &str = r#"
import sys, gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
desktop = Atspi.get_desktop(0)
apps = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
app = next((a for a in apps if a is not None and a.get_name() == 'Test App'), None)
if app is None:
    print('no app among', [a.get_name() for a in apps if a is not None])
    sys.exit(1)
found = {}
def walk(o, depth):
    role, name = o.get_role_name(), o.get_name()
    found[(role, name)] = o
    print('  ' * depth + role + ' ' + repr(name))
    for i in range(o.get_child_count()):
        walk(o.get_child_at_index(i), depth + 1)
walk(app, 0)
entry = next(o for (r, n), o in found.items() if r == 'entry')
print('text', repr(Atspi.Text.get_text(entry, 0, -1)), Atspi.Text.get_character_count(entry))
print('states', found[('check box', 'Show grid')].get_state_set().contains(Atspi.StateType.CHECKABLE))
print('value', Atspi.Value.get_current_value(found[('slider', 'Roughness')]))
save = found[('button', 'Save')]
print('action', Atspi.Action.get_action_name(save, 0), Atspi.Action.do_action(save, 0))
# events, as Orca gets them: the test moves the focus after "ready"
from gi.repository import GLib
loop = GLib.MainLoop()
def on_event(e):
    print('event', e.type, e.source.get_role_name(), e.detail1, flush=True)
    if e.type.startswith('object:state-changed:focused') and e.detail1 == 1:
        loop.quit()
listener = Atspi.EventListener.new(on_event)
listener.register('object:state-changed:focused')
GLib.timeout_add_seconds(5, loop.quit)
print('ready', flush=True)
loop.run()
"#;

/// With the real registry (at-spi2-registryd) and the real client library
/// (libatspi through Python's gi), when both are installed.
#[test]
fn libatspi_sees_the_app_through_the_real_registry() {
    let registryd = ["/usr/lib/at-spi2-registryd", "/usr/libexec/at-spi2-registryd", "/usr/lib/at-spi2-core/at-spi2-registryd"].into_iter().find(|p| std::path::Path::new(p).exists());
    let has_gi = std::process::Command::new("python3").args(["-I", "-c", "import gi; gi.require_version('Atspi', '2.0')"]).output().is_ok_and(|o| o.status.success());
    let (Some(registryd), true, Some(bus)) = (registryd, has_gi, PrivateBus::start()) else {
        eprintln!("at-spi2-registryd, python3 gi with Atspi, or dbus-daemon not found: skipped");
        return;
    };
    // the children only ever see the private bus
    let env = [("DBUS_SESSION_BUS_ADDRESS", bus.address()), ("AT_SPI_BUS_ADDRESS", bus.address()), ("GSETTINGS_BACKEND", "memory"), ("NO_AT_BRIDGE", "1")];
    let mut registry = std::process::Command::new(registryd).envs(env).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut c = Connection::open(bus.address()).unwrap();
    wait_for("the registry", || {
        let m = Message::call(Some(rf_dbus::BUS_NAME), rf_dbus::BUS_PATH, rf_dbus::BUS_NAME, "NameHasOwner").with_args(&[Value::str("org.a11y.atspi.Registry")]);
        c.call(m, T).is_ok_and(|r| r.args().unwrap()[0] == Value::Bool(true))
    });

    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let opts = Options { force: true, a11y_address: Some(bus.address().into()), ..Options::new("Test App") };
    let mut bridge = Bridge::start(opts, || {});
    wait_for("the bridge to start", || bridge.is_active());
    bridge.update(&ui, false);

    let mut child = std::process::Command::new("python3").args(["-I", "-c", LIBATSPI_WALK]).envs(env).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    // keep the UI loop running while the client works; move the focus
    // when it listens for events
    let mut actions = Vec::new();
    let mut text = String::new();
    loop {
        actions.extend(bridge.actions(&mut ui));
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(line) => {
                if line == "ready" {
                    ui.focus(ui.find("name"));
                    ui.update(300.0, 200.0);
                    bridge.update(&ui, true);
                }
                text += &line;
                text.push('\n');
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let out = child.wait_with_output().unwrap();
    let _ = registry.kill();
    let _ = registry.wait();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "libatspi client failed:\n{text}\n{errors}");
    assert!(!errors.contains("WARNING"), "libatspi warned:\n{errors}");
    for want in ["application 'Test App'", "  frame 'Test App'", "tool bar 'Tools'", "button 'Save'", "check box 'Show grid'", "slider 'Roughness'", "label 'Ready'", "text 'hello' 5", "states True", "value 0.35", "action click True", "event object:state-changed:focused entry 1"] {
        assert!(text.contains(want), "{want:?} missing in:\n{text}");
    }
    wait_for("the action", || {
        actions.extend(bridge.actions(&mut ui));
        !actions.is_empty()
    });
    assert_eq!(&*actions[0].name, "save");
}

/// A native widget that shows two cells and says which one was selected.
struct Cells;

impl renderfi::NativeWidget for Cells {
    fn paint(&mut self, _: &mut renderfi::WidgetCx, _: &mut renderfi::native::Painter) {}
    fn event(&mut self, cx: &mut renderfi::WidgetCx, e: &renderfi::native::Event) -> renderfi::native::Handled {
        if let renderfi::native::Event::AccessAction { id, action } = e {
            cx.emit("cell", format!("{action} {id}"));
        }
        renderfi::native::Handled::Yes
    }
    fn access(&self, _: &renderfi::WidgetCx, b: &mut renderfi::native::AccessBuilder) {
        for i in 0..2u64 {
            b.begin(10 + i, "cell", &format!("A{}", i + 1), renderfi::Rect::new(i as f32 * 50.0, 0.0, 50.0, 20.0));
            b.action("select");
            b.end();
        }
    }
}

#[test]
fn parts_of_native_widgets_are_objects_too() {
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut ui = Ui::with_threads(1);
    ui.register_native("cells", "box", Vec::new(), &[], |_| Box::new(Cells)).unwrap();
    let root = ui.load_markup(r#"<box style="width: 200"><cells id="c" label="Sheet" style="height: 20"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let opts = Options { force: true, a11y_address: Some(bus.address().into()), ..Options::new("Test App") };
    let mut bridge = Bridge::start(opts, || {});
    wait_for("the bridge to start", || bridge.is_active());
    bridge.update(&ui, false);
    // no registry on this bus: the Embed call fails, the objects still answer
    let mut names = Connection::open(bus.address()).unwrap();
    let r = names.call(Message::call(Some(rf_dbus::BUS_NAME), rf_dbus::BUS_PATH, rf_dbus::BUS_NAME, "ListNames"), T).unwrap();
    let app = r.args().unwrap()[0].items().iter().filter_map(Value::as_str).find(|n| n.starts_with(':') && *n != names.unique_name()).unwrap().to_string();
    let mut sr = Reader { c: names, app, events: Vec::new() };
    let cell = sr.find(56, "A2");
    assert!(cell.ends_with("pb"), "{cell}");
    assert_eq!(sr.call(&cell, "Action", "GetName", &[Value::I32(0)]), [Value::str("select")]);
    assert_eq!(sr.call(&cell, "Action", "DoAction", &[Value::I32(0)]), [Value::Bool(true)]);
    let mut actions = Vec::new();
    wait_for("the widget's action", || {
        actions.extend(bridge.actions(&mut ui));
        !actions.is_empty()
    });
    assert_eq!((&*actions[0].name, &actions[0].payload), ("cell", &renderfi::Value::from("select 11")));
}
