//! The client against a real `dbus-daemon` (a private one started here;
//! skipped when `dbus-daemon` is not installed).

#![cfg(unix)]

use rf_dbus::{Call, Connection, Fault, Interface, Kind, Message, Method, Object, PrivateBus, Property, Signal, Value, dispatch};
use std::time::Duration;

const T: Duration = Duration::from_secs(5);

fn bus() -> Option<PrivateBus> {
    let b = PrivateBus::start();
    if b.is_none() {
        eprintln!("dbus-daemon not found: skipped");
    }
    b
}

static ECHO: Interface = Interface {
    name: "org.example.Echo",
    methods: &[Method { name: "Echo", args: "v", reply: "v" }, Method { name: "Fail", args: "", reply: "" }],
    properties: &[Property { name: "Count", sig: "u", writable: false }],
    signals: &[Signal { name: "Echoed", sig: "s" }],
};

struct Echo {
    count: u32,
}

static ECHO_IFACES: [&Interface; 1] = [&ECHO];

impl Object for Echo {
    fn interfaces(&self, path: &str) -> Option<&'static [&'static Interface]> {
        (path == "/echo").then_some(&ECHO_IFACES)
    }
    fn call(&mut self, c: &Call) -> Result<Vec<Value>, Fault> {
        match c.member {
            "Echo" => {
                self.count += 1;
                Ok(vec![c.args[0].clone()])
            }
            _ => Err(Fault::failed("asked to fail")),
        }
    }
    fn get(&self, _: &str, _: &str, _: &str) -> Option<Value> {
        Some(Value::U32(self.count))
    }
}

#[test]
fn hello_and_bus_calls() {
    let Some(bus) = bus() else { return };
    let mut c = Connection::open(bus.address()).unwrap();
    assert!(c.unique_name().starts_with(':'));
    // the bus answers ListNames with our name in it
    let r = c.call(Message::call(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames"), T).unwrap();
    let names = r.args().unwrap();
    assert!(names[0].items().iter().any(|n| n.as_str() == Some(c.unique_name())));
    // an unknown method is an error reply
    let err = c.call(Message::call(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "NoSuchMethod"), T).unwrap_err();
    assert!(matches!(err, rf_dbus::Error::Remote { .. }), "{err}");
}

#[test]
fn exported_objects_answer_and_signals_arrive() {
    let Some(bus) = bus() else { return };
    let mut server = Connection::open(bus.address()).unwrap();
    assert!(server.request_name("org.example.Echo").unwrap());
    let server_name = server.unique_name().to_string();
    // the server answers calls on its own thread
    let handle = std::thread::spawn(move || {
        let mut obj = Echo { count: 0 };
        loop {
            let m = server.read().unwrap();
            if m.kind != Kind::Call {
                continue;
            }
            if m.member.as_deref() == Some("Fail") {
                // before failing, send a signal
                server.send(&Message::signal("/echo", "org.example.Echo", "Echoed").with_args(&[Value::str("bye")])).unwrap();
            }
            if let Some(r) = dispatch(&mut obj, &m) {
                server.send(&r).unwrap();
            }
            if m.member.as_deref() == Some("Fail") {
                return obj.count;
            }
        }
    });

    let mut client = Connection::open(bus.address()).unwrap();
    client.add_match("type='signal',interface='org.example.Echo'").unwrap();
    let dict = Value::Dict("s".into(), "v".into(), vec![(Value::str("x"), Value::variant(Value::F64(1.5)))]);
    let call = Message::call(Some("org.example.Echo"), "/echo", "org.example.Echo", "Echo").with_args(&[Value::variant(dict.clone())]);
    let r = client.call(call, T).unwrap();
    assert_eq!(r.args().unwrap(), [Value::variant(dict)]);
    assert_eq!(r.sender.as_deref(), Some(server_name.as_str()));
    assert_eq!(client.get_property("org.example.Echo", "/echo", "org.example.Echo", "Count", T).unwrap(), Value::U32(1));
    let xml = client.call(Message::call(Some("org.example.Echo"), "/echo", rf_dbus::INTROSPECTABLE, "Introspect"), T).unwrap();
    assert!(xml.args().unwrap()[0].as_str().unwrap().contains("org.example.Echo"));
    let err = client.call(Message::call(Some("org.example.Echo"), "/echo", "org.example.Echo", "Fail"), T).unwrap_err();
    assert!(err.to_string().contains("asked to fail"), "{err}");
    // the signal sent before the error reply was kept for read()
    let s = loop {
        let m = client.read().unwrap();
        if m.kind == Kind::Signal && m.member.as_deref() == Some("Echoed") {
            break m;
        }
    };
    assert_eq!(s.args().unwrap(), [Value::str("bye")]);
    assert_eq!(handle.join().unwrap(), 1);
}
