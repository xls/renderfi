//! Exported objects: answering method calls by path and interface, the
//! standard `Properties`, `Introspectable` and `Peer` interfaces, and
//! introspection XML made from the same interface descriptions.

use crate::message::{Kind, Message, NO_REPLY_EXPECTED};
use crate::wire::{Value, split_signature};

pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
pub const PEER: &str = "org.freedesktop.DBus.Peer";

/// A method: name, argument signature, reply signature.
#[derive(Clone, Copy, Debug)]
pub struct Method {
    pub name: &'static str,
    pub args: &'static str,
    pub reply: &'static str,
}

/// A property: name, signature, and whether clients may set it.
#[derive(Clone, Copy, Debug)]
pub struct Property {
    pub name: &'static str,
    pub sig: &'static str,
    pub writable: bool,
}

/// A signal: name and signature.
#[derive(Clone, Copy, Debug)]
pub struct Signal {
    pub name: &'static str,
    pub sig: &'static str,
}

/// What an interface offers. One description serves both the dispatch
/// (argument checks, `GetAll`) and the introspection data.
#[derive(Debug)]
pub struct Interface {
    pub name: &'static str,
    pub methods: &'static [Method],
    pub properties: &'static [Property],
    pub signals: &'static [Signal],
}

impl Interface {
    fn method(&self, name: &str) -> Option<&Method> {
        self.methods.iter().find(|m| m.name == name)
    }
}

/// An error reply: a D-Bus error name and a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub name: &'static str,
    pub text: String,
}

impl Fault {
    pub fn new(name: &'static str, text: impl Into<String>) -> Fault {
        Fault { name, text: text.into() }
    }
    pub fn failed(text: impl Into<String>) -> Fault {
        Fault::new("org.freedesktop.DBus.Error.Failed", text)
    }
    pub fn invalid_args(text: impl Into<String>) -> Fault {
        Fault::new("org.freedesktop.DBus.Error.InvalidArgs", text)
    }
    pub fn unknown_object(path: &str) -> Fault {
        Fault::new("org.freedesktop.DBus.Error.UnknownObject", format!("no object at {path}"))
    }
}

/// A method call, as given to [`Object::call`].
pub struct Call<'a> {
    pub path: &'a str,
    pub interface: &'a str,
    pub member: &'a str,
    pub args: Vec<Value>,
    pub sender: Option<&'a str>,
}

impl Call<'_> {
    /// Argument `i` as an i32 (0 when missing; the signature was checked).
    pub fn i32(&self, i: usize) -> i32 {
        self.args.get(i).and_then(Value::as_i64).unwrap_or(0) as i32
    }
    pub fn u32(&self, i: usize) -> u32 {
        self.args.get(i).and_then(Value::as_i64).unwrap_or(0) as u32
    }
    pub fn str(&self, i: usize) -> &str {
        self.args.get(i).and_then(Value::as_str).unwrap_or("")
    }
}

/// Objects a connection exports. One implementation serves all its paths.
pub trait Object {
    /// The interfaces of the object at `path`, None when there is none
    /// (the standard interfaces are added by [`dispatch`]).
    fn interfaces(&self, path: &str) -> Option<&'static [&'static Interface]>;

    /// The names of the child nodes of `path`, for introspection.
    fn children(&self, _path: &str) -> Vec<String> {
        Vec::new()
    }

    /// Answers a method call; the returned values are the reply body and
    /// must match the method's reply signature.
    fn call(&mut self, call: &Call) -> Result<Vec<Value>, Fault>;

    /// The value of a property (not wrapped in a variant).
    fn get(&self, path: &str, interface: &str, name: &str) -> Option<Value>;

    /// Sets a writable property.
    fn set(&mut self, _path: &str, _interface: &str, _name: &str, _value: &Value) -> Result<(), Fault> {
        Err(Fault::new("org.freedesktop.DBus.Error.PropertyReadOnly", "read only"))
    }
}

/// Answers a method call to `obj`. Returns the reply (or error) to send,
/// None when the caller asked for no reply or `msg` is not a call.
pub fn dispatch(obj: &mut dyn Object, msg: &Message) -> Option<Message> {
    if msg.kind != Kind::Call {
        return None;
    }
    let reply = match answer(obj, msg) {
        Ok(values) => msg.reply().with_args(&values),
        Err(f) => msg.error(f.name, &f.text),
    };
    (msg.flags & NO_REPLY_EXPECTED == 0).then_some(reply)
}

fn answer(obj: &mut dyn Object, msg: &Message) -> Result<Vec<Value>, Fault> {
    let path = msg.path.as_deref().unwrap_or("/");
    let member = msg.member.as_deref().unwrap_or("");
    let args = msg.args().map_err(|e| Fault::invalid_args(e.to_string()))?;
    let interface = msg.interface.as_deref();
    match (interface, member) {
        (Some(PEER), "Ping") => return Ok(Vec::new()),
        (Some(PEER), "GetMachineId") => {
            let id = std::fs::read_to_string("/etc/machine-id").unwrap_or_default();
            return Ok(vec![Value::str(id.trim())]);
        }
        (Some(INTROSPECTABLE), "Introspect") => return Ok(vec![Value::str(introspect(&*obj, path))]),
        _ => {}
    }
    let ifaces = obj.interfaces(path).ok_or_else(|| Fault::unknown_object(path))?;
    let find = |name: &str| ifaces.iter().find(|i| i.name == name).copied().ok_or_else(|| Fault::new("org.freedesktop.DBus.Error.UnknownInterface", format!("{path} has no interface {name}")));
    let arg_str = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("");
    if interface == Some(PROPERTIES) {
        let unknown = |n: &str| Fault::new("org.freedesktop.DBus.Error.UnknownProperty", format!("no property {n}"));
        return match (member, msg.signature.as_str()) {
            ("Get", "ss") => {
                let iface = find(arg_str(0))?;
                let p = iface.properties.iter().find(|p| p.name == arg_str(1)).ok_or_else(|| unknown(arg_str(1)))?;
                let v = obj.get(path, iface.name, p.name).ok_or_else(|| unknown(p.name))?;
                Ok(vec![Value::variant(v)])
            }
            ("GetAll", "s") => {
                let iface = find(arg_str(0))?;
                let entries = iface.properties.iter().filter_map(|p| obj.get(path, iface.name, p.name).map(|v| (Value::str(p.name), Value::variant(v)))).collect();
                Ok(vec![Value::Dict("s".into(), "v".into(), entries)])
            }
            ("Set", "ssv") => {
                let iface = find(arg_str(0))?;
                let p = iface.properties.iter().find(|p| p.name == arg_str(1)).ok_or_else(|| unknown(arg_str(1)))?;
                if !p.writable {
                    return Err(Fault::new("org.freedesktop.DBus.Error.PropertyReadOnly", format!("{} is read only", p.name)));
                }
                obj.set(path, iface.name, p.name, args[2].unwrap_variant())?;
                Ok(Vec::new())
            }
            _ => Err(Fault::new("org.freedesktop.DBus.Error.UnknownMethod", format!("Properties.{member}({})", msg.signature))),
        };
    }
    // without an interface: the first one that has the method
    let (iface, method) = match interface {
        Some(name) => {
            let i = find(name)?;
            (i, i.method(member))
        }
        None => ifaces.iter().find_map(|i| i.method(member).map(|m| (*i, Some(m)))).unwrap_or((ifaces[0], None)),
    };
    let method = method.ok_or_else(|| Fault::new("org.freedesktop.DBus.Error.UnknownMethod", format!("{} has no method {member}", iface.name)))?;
    if method.args != msg.signature {
        return Err(Fault::invalid_args(format!("{}.{member} takes ({}), not ({})", iface.name, method.args, msg.signature)));
    }
    let call = Call { path, interface: iface.name, member, args, sender: msg.sender.as_deref() };
    let out = obj.call(&call)?;
    debug_assert_eq!(out.iter().map(Value::signature).collect::<String>(), method.reply, "{}.{member} replied with the wrong signature", iface.name);
    Ok(out)
}

const STANDARD: &str = r#"  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Peer">
    <method name="Ping"/>
    <method name="GetMachineId"><arg name="id" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
    <method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method>
    <method name="Set"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/></method>
    <signal name="PropertiesChanged"><arg type="s"/><arg type="a{sv}"/><arg type="as"/></signal>
  </interface>
"#;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The introspection XML of `path`: its interfaces and child nodes.
pub fn introspect(obj: &dyn Object, path: &str) -> String {
    use std::fmt::Write;
    let mut x = String::from("<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n<node>\n");
    if let Some(ifaces) = obj.interfaces(path) {
        x.push_str(STANDARD);
        for i in ifaces {
            let _ = writeln!(x, "  <interface name=\"{}\">", i.name);
            let args = |x: &mut String, sig: &str, dir: &str| {
                for t in split_signature(sig).unwrap_or_default() {
                    let _ = write!(x, "<arg type=\"{t}\"{dir}/>");
                }
            };
            for m in i.methods {
                let _ = write!(x, "    <method name=\"{}\">", m.name);
                args(&mut x, m.args, " direction=\"in\"");
                args(&mut x, m.reply, " direction=\"out\"");
                x.push_str("</method>\n");
            }
            for p in i.properties {
                let access = if p.writable { "readwrite" } else { "read" };
                let _ = writeln!(x, "    <property name=\"{}\" type=\"{}\" access=\"{access}\"/>", p.name, p.sig);
            }
            for s in i.signals {
                let _ = write!(x, "    <signal name=\"{}\">", s.name);
                args(&mut x, s.sig, "");
                x.push_str("</signal>\n");
            }
            x.push_str("  </interface>\n");
        }
    }
    for c in obj.children(path) {
        let _ = writeln!(x, "  <node name=\"{}\"/>", xml_escape(&c));
    }
    x.push_str("</node>\n");
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    static CALC: Interface = Interface {
        name: "org.example.Calc",
        methods: &[Method { name: "Add", args: "ii", reply: "i" }],
        properties: &[Property { name: "Total", sig: "i", writable: true }, Property { name: "Name", sig: "s", writable: false }],
        signals: &[Signal { name: "Changed", sig: "i" }],
    };

    struct Calc {
        total: i32,
    }

    static CALC_IFACES: [&Interface; 1] = [&CALC];

    impl Object for Calc {
        fn interfaces(&self, path: &str) -> Option<&'static [&'static Interface]> {
            (path == "/calc").then_some(&CALC_IFACES)
        }
        fn children(&self, path: &str) -> Vec<String> {
            if path == "/" { vec!["calc".into()] } else { Vec::new() }
        }
        fn call(&mut self, c: &Call) -> Result<Vec<Value>, Fault> {
            self.total = c.i32(0) + c.i32(1);
            Ok(vec![Value::I32(self.total)])
        }
        fn get(&self, _: &str, _: &str, name: &str) -> Option<Value> {
            match name {
                "Total" => Some(Value::I32(self.total)),
                "Name" => Some(Value::str("calc")),
                _ => None,
            }
        }
        fn set(&mut self, _: &str, _: &str, _: &str, v: &Value) -> Result<(), Fault> {
            self.total = v.as_i64().ok_or_else(|| Fault::invalid_args("not a number"))? as i32;
            Ok(())
        }
    }

    fn call(obj: &mut Calc, path: &str, iface: &str, member: &str, args: &[Value]) -> Message {
        let mut m = Message::call(None, path, iface, member).with_args(args);
        m.serial = 3;
        m.sender = Some(":1.9".into());
        dispatch(obj, &m).unwrap()
    }

    #[test]
    fn calls_dispatch_by_path_and_interface() {
        let mut c = Calc { total: 0 };
        let r = call(&mut c, "/calc", "org.example.Calc", "Add", &[Value::I32(2), Value::I32(3)]);
        assert_eq!(r.kind, Kind::Return);
        assert_eq!(r.reply_serial, Some(3));
        assert_eq!(r.args().unwrap(), [Value::I32(5)]);
        let r = call(&mut c, "/calc", "org.example.Calc", "Add", &[Value::I32(2)]);
        assert_eq!(r.error_name.as_deref(), Some("org.freedesktop.DBus.Error.InvalidArgs"));
        let r = call(&mut c, "/nope", "org.example.Calc", "Add", &[]);
        assert_eq!(r.error_name.as_deref(), Some("org.freedesktop.DBus.Error.UnknownObject"));
        let r = call(&mut c, "/calc", "org.example.Other", "Add", &[]);
        assert_eq!(r.error_name.as_deref(), Some("org.freedesktop.DBus.Error.UnknownInterface"));
    }

    #[test]
    fn properties_work() {
        let mut c = Calc { total: 7 };
        let r = call(&mut c, "/calc", PROPERTIES, "Get", &[Value::str("org.example.Calc"), Value::str("Total")]);
        assert_eq!(r.args().unwrap(), [Value::variant(Value::I32(7))]);
        let r = call(&mut c, "/calc", PROPERTIES, "GetAll", &[Value::str("org.example.Calc")]);
        let all = &r.args().unwrap()[0];
        assert_eq!(all.get("Name").and_then(Value::as_str), Some("calc"));
        call(&mut c, "/calc", PROPERTIES, "Set", &[Value::str("org.example.Calc"), Value::str("Total"), Value::variant(Value::I32(1))]);
        assert_eq!(c.total, 1);
        let r = call(&mut c, "/calc", PROPERTIES, "Set", &[Value::str("org.example.Calc"), Value::str("Name"), Value::variant(Value::str("x"))]);
        assert_eq!(r.error_name.as_deref(), Some("org.freedesktop.DBus.Error.PropertyReadOnly"));
    }

    #[test]
    fn introspection_lists_interfaces_and_children() {
        let mut c = Calc { total: 0 };
        let r = call(&mut c, "/calc", INTROSPECTABLE, "Introspect", &[]);
        let xml = r.args().unwrap()[0].as_str().unwrap().to_string();
        assert!(xml.contains("<interface name=\"org.example.Calc\">"));
        assert!(xml.contains("<method name=\"Add\"><arg type=\"i\" direction=\"in\"/><arg type=\"i\" direction=\"in\"/><arg type=\"i\" direction=\"out\"/></method>"));
        assert!(xml.contains("<property name=\"Total\" type=\"i\" access=\"readwrite\"/>"));
        assert!(xml.contains("<signal name=\"Changed\"><arg type=\"i\"/></signal>"));
        let root = introspect(&c, "/");
        assert!(root.contains("<node name=\"calc\"/>") && !root.contains("interface"));
    }

    #[test]
    fn no_reply_when_none_is_expected() {
        let mut c = Calc { total: 0 };
        let mut m = Message::call(None, "/calc", PEER, "Ping");
        m.flags = NO_REPLY_EXPECTED;
        assert!(dispatch(&mut c, &m).is_none());
    }
}
