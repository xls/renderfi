//! The AT-SPI bridge, driven over D-Bus as a screen reader would drive it.
//!
//! Everything runs on a private `dbus-daemon` started here (skipped when it
//! is not installed), never on the user's session bus. A small fake plays
//! the parts of the AT-SPI bus launcher (`org.a11y.Bus`, `org.a11y.Status`)
//! and of the registry (`Socket.Embed`); the private bus is both the
//! session bus and the accessibility bus.

#![cfg(target_os = "linux")]

mod common;

use common::*;
use renderfi::Ui;
use rf_access::{AccessId, Bridge, Options};
use rf_dbus::{Connection, Message, PrivateBus, Value};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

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

#[test]
fn scroll_bars_have_a_value_that_a_screen_reader_sets() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box id="list" style="flex-direction: column; width: 100; height: 100; overflow: scroll">
      <box style="height: 300; flex-shrink: 0"/>
    </box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let list = ui.find("list").unwrap();
    let s = rf_access::Snapshot::capture(&ui).unwrap();
    let id = AccessId { node: list, part: renderfi::scrollbar::ACCESS_VERTICAL };
    let bar = s.get(id).expect("the scroll bar is an object");
    assert_eq!((bar.role.as_str(), bar.vertical), ("scrollbar", true));
    let r = bar.range.unwrap();
    assert_eq!((r.value, r.min, r.max), (0.0, 0.0, 200.0));
    // SetCurrentValue scrolls
    rf_access::apply(&mut ui, rf_access::Request::SetValue(id, 120.0));
    assert_eq!(ui.scroll_offset(list), (0.0, 120.0));
    ui.update(300.0, 200.0);
    let s2 = rf_access::Snapshot::capture(&ui).unwrap();
    assert_eq!(s2.get(id).unwrap().range.unwrap().value, 120.0);
    assert!(rf_access::diff(&s, &s2).iter().any(|c| matches!(c, rf_access::Change::Value(_))), "the new value is announced");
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
    let (mut bridge, mut sr) = connect(&bus, Options::new("Test App"));
    bridge.update(&ui, false);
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

/// What a password manager's auto-type (KeePassXC) and a screen reader see
/// of a login form: entries named by their labels, the password as
/// PASSWORD_TEXT with mask dots, both EDITABLE, and SetTextContents fills a
/// field with the same action as typing.
#[test]
fn password_fields_over_atspi() {
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column; width: 300">
      <input id="user" label="User name" style="height: 20" on-change="user"/>
      <input id="pass" label="Password" password="true" text="abc" style="height: 20" on-change="pass"/>
    </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let (mut bridge, mut sr) = connect(&bus, Options::new("Test App"));
    bridge.update(&ui, false);
    const ENTRY: u32 = 79;
    const PASSWORD_TEXT: u32 = 40;
    const EDITABLE: u64 = 1 << 7;
    let user = sr.find(ENTRY, "User name");
    let pass = sr.find(PASSWORD_TEXT, "Password");
    assert_eq!(sr.call(&pass, "Accessible", "GetRoleName", &[]), [Value::str("password text")]);
    assert!(sr.states(&user) & EDITABLE != 0 && sr.states(&pass) & EDITABLE != 0);
    let shown = sr.call(&pass, "Text", "GetText", &[Value::I32(0), Value::I32(-1)]);
    let shown = shown[0].as_str().unwrap().to_string();
    assert_eq!(shown.chars().count(), 3);
    assert!(!shown.contains("abc"), "the text of a password never goes out: {shown:?}");

    // fill both, as a password manager does
    for (path, text, name) in [(&user, "ada", "user"), (&pass, "s3cret", "pass")] {
        assert_eq!(sr.call(path, "EditableText", "SetTextContents", &[Value::str(text)]), [Value::Bool(true)]);
        let mut actions = Vec::new();
        wait_for("the fill", || {
            actions.extend(bridge.actions(&mut ui));
            !actions.is_empty()
        });
        assert!(actions.iter().all(|a| &*a.name == name && a.event == "change"), "{actions:?}");
        let id = ui.find(if name == "user" { "user" } else { "pass" }).unwrap();
        assert_eq!(ui.get(id, "text").unwrap(), renderfi::Value::from(text));
    }
}
