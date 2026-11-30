//! Connections: bus addresses, the unix socket, SASL EXTERNAL
//! authentication, `Hello`, and blocking calls.
//!
//! D-Bus is native only (a unix socket), so this may use the standard clock.
#![allow(clippy::disallowed_methods)]

use crate::Error;
use crate::message::{Kind, Message};
use crate::wire::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// How long setup steps (connect, authenticate, `Hello`) may take.
const SETUP_TIMEOUT: Duration = Duration::from_secs(5);

pub const BUS_NAME: &str = "org.freedesktop.DBus";
pub const BUS_PATH: &str = "/org/freedesktop/DBus";

unsafe extern "C" {
    fn getuid() -> u32;
}

/// The session bus address: `DBUS_SESSION_BUS_ADDRESS`, else
/// `$XDG_RUNTIME_DIR/bus`.
pub fn session_address() -> Option<String> {
    if let Ok(a) = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        && !a.is_empty()
    {
        return Some(a);
    }
    let dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let path = format!("{dir}/bus");
    std::path::Path::new(&path).exists().then(|| format!("unix:path={path}"))
}

/// Undoes the `%xx` escapes of an address value.
fn unescape(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            // (`get`: the two bytes can be half of a wide character)
            && let Some(Ok(x)) = v.get(i + 1..i + 3).map(|h| u8::from_str_radix(h, 16))
        {
            out.push(x);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a unix socket address points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketAddr {
    Path(String),
    /// A Linux abstract socket name.
    Abstract(String),
}

/// The unix sockets of a bus address like
/// `unix:path=/run/user/1000/bus;unix:abstract=/tmp/x,guid=...`, in order.
/// Other transports (tcp, launchd) are skipped.
pub fn parse_address(address: &str) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for part in address.split(';') {
        let Some(rest) = part.strip_prefix("unix:") else { continue };
        for kv in rest.split(',') {
            match kv.split_once('=') {
                Some(("path", v)) => out.push(SocketAddr::Path(unescape(v))),
                Some(("abstract", v)) => out.push(SocketAddr::Abstract(unescape(v))),
                _ => {}
            }
        }
    }
    out
}

fn connect_socket(addr: &SocketAddr) -> std::io::Result<UnixStream> {
    match addr {
        SocketAddr::Path(p) => UnixStream::connect(p),
        #[cfg(target_os = "linux")]
        SocketAddr::Abstract(name) => {
            use std::os::linux::net::SocketAddrExt;
            let a = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
            UnixStream::connect_addr(&a)
        }
        #[cfg(not(target_os = "linux"))]
        SocketAddr::Abstract(_) => Err(std::io::Error::other("abstract sockets need Linux")),
    }
}

/// The sending half of a connection. Every message gets the next serial.
pub struct Sender {
    stream: UnixStream,
    serial: u32,
}

impl Sender {
    /// Sends a message and returns its serial.
    pub fn send(&mut self, msg: &Message) -> Result<u32, Error> {
        self.serial = self.serial.wrapping_add(1).max(1);
        let bytes = msg.encode(self.serial)?;
        self.stream.write_all(&bytes)?;
        Ok(self.serial)
    }

    /// Closes the connection both ways. A thread blocked reading the
    /// other half wakes up with an error.
    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

/// The receiving half of a connection.
pub struct Receiver {
    reader: BufReader<UnixStream>,
    /// Messages read while waiting for a reply.
    queue: VecDeque<Message>,
}

impl Receiver {
    /// The next message. Blocks (up to the read timeout, if one is set).
    pub fn read(&mut self) -> Result<Message, Error> {
        if let Some(m) = self.queue.pop_front() {
            return Ok(m);
        }
        Message::read_from(&mut self.reader)
    }

    /// Sets the read timeout (None: block until a message comes).
    pub fn set_timeout(&self, t: Option<Duration>) -> Result<(), Error> {
        Ok(self.reader.get_ref().set_read_timeout(t)?)
    }
}

/// A connection to a bus: both halves, for setup and simple clients. Split
/// it with [`Connection::split`] to read on one thread and send on another.
pub struct Connection {
    pub sender: Sender,
    pub receiver: Receiver,
    unique_name: String,
}

impl Connection {
    /// Connects to the bus at `address`, authenticates and says `Hello`.
    pub fn open(address: &str) -> Result<Connection, Error> {
        let mut last = Error::Protocol(format!("no unix socket in the address {address:?}"));
        for addr in parse_address(address) {
            match connect_socket(&addr) {
                Ok(stream) => return Connection::start(stream),
                Err(e) => last = e.into(),
            }
        }
        Err(last)
    }

    /// Connects to the session bus.
    pub fn session() -> Result<Connection, Error> {
        Connection::open(&session_address().ok_or_else(|| Error::Protocol("no session bus".into()))?)
    }

    fn start(stream: UnixStream) -> Result<Connection, Error> {
        stream.set_read_timeout(Some(SETUP_TIMEOUT))?;
        stream.set_write_timeout(Some(SETUP_TIMEOUT))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut stream = stream;
        authenticate(&mut stream, &mut reader)?;
        stream.set_write_timeout(None)?;
        let mut c = Connection { sender: Sender { stream, serial: 0 }, receiver: Receiver { reader, queue: VecDeque::new() }, unique_name: String::new() };
        let reply = c.call(Message::call(Some(BUS_NAME), BUS_PATH, BUS_NAME, "Hello"), SETUP_TIMEOUT)?;
        c.unique_name = reply.args()?.first().and_then(|v| v.as_str()).ok_or_else(|| Error::Protocol("Hello gave no name".into()))?.to_string();
        c.receiver.set_timeout(None)?;
        Ok(c)
    }

    /// The bus name the bus gave us, like `:1.42`.
    pub fn unique_name(&self) -> &str {
        &self.unique_name
    }

    pub fn send(&mut self, msg: &Message) -> Result<u32, Error> {
        self.sender.send(msg)
    }

    pub fn read(&mut self) -> Result<Message, Error> {
        self.receiver.read()
    }

    /// Sends a call and waits up to `timeout` for its reply. Other messages
    /// that arrive meanwhile are kept for [`Connection::read`]. An error
    /// reply becomes [`Error::Remote`].
    pub fn call(&mut self, msg: Message, timeout: Duration) -> Result<Message, Error> {
        let serial = self.sender.send(&msg)?;
        let end = Instant::now() + timeout;
        let mut kept = VecDeque::new();
        let result = loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Err(Error::Timeout);
            }
            self.receiver.reader.get_ref().set_read_timeout(Some(left))?;
            let m = match Message::read_from(&mut self.receiver.reader) {
                Ok(m) => m,
                Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break Err(Error::Timeout),
                Err(e) => break Err(e),
            };
            if m.reply_serial == Some(serial) && matches!(m.kind, Kind::Return | Kind::Error) {
                break if m.kind == Kind::Error { Err(Error::Remote { name: m.error_name.clone().unwrap_or_default(), message: m.error_text() }) } else { Ok(m) };
            }
            kept.push_back(m);
        };
        self.receiver.queue.extend(kept);
        self.receiver.reader.get_ref().set_read_timeout(None)?;
        result
    }

    /// Asks the bus for a well-known name. True when we got it.
    pub fn request_name(&mut self, name: &str) -> Result<bool, Error> {
        let m = Message::call(Some(BUS_NAME), BUS_PATH, BUS_NAME, "RequestName").with_args(&[Value::str(name), Value::U32(4)]);
        let r = self.call(m, SETUP_TIMEOUT)?;
        // 1: primary owner, 4: already the owner
        Ok(matches!(r.args()?.first().and_then(Value::as_i64), Some(1 | 4)))
    }

    /// Adds a match rule, so the bus sends us the signals it matches.
    pub fn add_match(&mut self, rule: &str) -> Result<(), Error> {
        let m = Message::call(Some(BUS_NAME), BUS_PATH, BUS_NAME, "AddMatch").with_args(&[Value::str(rule)]);
        self.call(m, SETUP_TIMEOUT).map(|_| ())
    }

    /// Reads a property with `org.freedesktop.DBus.Properties.Get`.
    pub fn get_property(&mut self, dest: &str, path: &str, interface: &str, name: &str, timeout: Duration) -> Result<Value, Error> {
        let m = Message::call(Some(dest), path, crate::PROPERTIES, "Get").with_args(&[Value::str(interface), Value::str(name)]);
        let r = self.call(m, timeout)?;
        r.args()?.into_iter().next().map(|v| v.unwrap_variant().clone()).ok_or_else(|| Error::Protocol("Get gave no value".into()))
    }

    /// The two halves, for a reading thread and a sending thread.
    pub fn split(self) -> (Sender, Receiver, String) {
        (self.sender, self.receiver, self.unique_name)
    }
}

/// SASL EXTERNAL: the bus checks our user id on the socket.
fn authenticate(stream: &mut UnixStream, reader: &mut BufReader<UnixStream>) -> Result<(), Error> {
    // SAFETY: getuid has no arguments and cannot fail.
    let uid = unsafe { getuid() };
    let hex: String = uid.to_string().bytes().map(|b| format!("{b:02x}")).collect();
    stream.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
    let mut line = String::new();
    reader.read_line(&mut line)?;
    if !line.starts_with("OK ") {
        return Err(Error::Protocol(format!("authentication refused: {}", line.trim())));
    }
    stream.write_all(b"BEGIN\r\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_parse() {
        assert_eq!(parse_address("unix:path=/run/user/1000/bus"), [SocketAddr::Path("/run/user/1000/bus".into())]);
        assert_eq!(
            parse_address("tcp:host=x;unix:abstract=/tmp/dbus-AbC,guid=12;unix:path=/a%20b"),
            [SocketAddr::Abstract("/tmp/dbus-AbC".into()), SocketAddr::Path("/a b".into())]
        );
        assert!(parse_address("").is_empty());
        assert_eq!(unescape("%2"), "%2");
    }
}
