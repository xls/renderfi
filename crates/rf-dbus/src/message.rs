//! D-Bus messages: the fixed header, the header fields and the body.

use crate::Error;
use crate::wire::{Reader, Value, Writer};
use std::io::Read;

/// The four kinds of message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Call = 1,
    Return = 2,
    Error = 3,
    Signal = 4,
}

/// Header flag: the sender wants no reply.
pub const NO_REPLY_EXPECTED: u8 = 0x1;

/// Messages larger than this are refused (the specification's limit).
const MAX_MESSAGE: usize = 128 << 20;

// header field codes
const PATH: u8 = 1;
const INTERFACE: u8 = 2;
const MEMBER: u8 = 3;
const ERROR_NAME: u8 = 4;
const REPLY_SERIAL: u8 = 5;
const DESTINATION: u8 = 6;
const SENDER: u8 = 7;
const SIGNATURE: u8 = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub kind: Kind,
    pub flags: u8,
    /// Set when the message is sent (or read).
    pub serial: u32,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub error_name: Option<String>,
    pub reply_serial: Option<u32>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    /// The body's signature ("" for no body).
    pub signature: String,
    /// The body bytes, starting at an 8-aligned place.
    pub body: Vec<u8>,
    pub big_endian: bool,
}

impl Message {
    fn new(kind: Kind) -> Message {
        Message {
            kind,
            flags: 0,
            serial: 0,
            path: None,
            interface: None,
            member: None,
            error_name: None,
            reply_serial: None,
            destination: None,
            sender: None,
            signature: String::new(),
            body: Vec::new(),
            big_endian: false,
        }
    }

    /// A method call to `destination` (None: to a peer, no bus name).
    pub fn call(destination: Option<&str>, path: &str, interface: &str, member: &str) -> Message {
        Message {
            destination: destination.map(str::to_string),
            path: Some(path.into()),
            interface: Some(interface.into()),
            member: Some(member.into()),
            ..Message::new(Kind::Call)
        }
    }

    /// A signal from `path`.
    pub fn signal(path: &str, interface: &str, member: &str) -> Message {
        Message { path: Some(path.into()), interface: Some(interface.into()), member: Some(member.into()), ..Message::new(Kind::Signal) }
    }

    /// The (empty) reply to this call.
    pub fn reply(&self) -> Message {
        Message { reply_serial: Some(self.serial), destination: self.sender.clone(), flags: NO_REPLY_EXPECTED, ..Message::new(Kind::Return) }
    }

    /// An error reply to this call.
    pub fn error(&self, name: &str, text: &str) -> Message {
        let mut m = Message { error_name: Some(name.into()), ..self.reply() };
        m.kind = Kind::Error;
        m.set_args(&[Value::str(text)]);
        m
    }

    /// Sets the body to these values.
    pub fn set_args(&mut self, args: &[Value]) {
        let mut w = Writer::new();
        let mut sig = String::new();
        for a in args {
            w.value(a);
            sig.push_str(&a.signature());
        }
        self.body = w.buf;
        self.signature = sig;
        self.big_endian = false;
    }

    /// Builder form of [`Message::set_args`].
    pub fn with_args(mut self, args: &[Value]) -> Message {
        self.set_args(args);
        self
    }

    /// The body as values.
    pub fn args(&self) -> Result<Vec<Value>, Error> {
        Reader::new(&self.body, self.big_endian).values(&self.signature)
    }

    /// The text of an error reply.
    pub fn error_text(&self) -> String {
        self.args().ok().and_then(|a| a.first().and_then(|v| v.as_str().map(str::to_string))).unwrap_or_default()
    }

    /// Checks that a message has the fields its kind needs.
    fn check(&self) -> Result<(), Error> {
        let ok = match self.kind {
            Kind::Call => self.path.is_some() && self.member.is_some(),
            Kind::Signal => self.path.is_some() && self.member.is_some() && self.interface.is_some(),
            Kind::Return => self.reply_serial.is_some(),
            Kind::Error => self.reply_serial.is_some() && self.error_name.is_some(),
        };
        if ok { Ok(()) } else { Err(Error::Protocol(format!("{:?} message without its required header fields", self.kind))) }
    }

    /// The message as bytes, with serial `serial`.
    pub fn encode(&self, serial: u32) -> Result<Vec<u8>, Error> {
        self.check()?;
        if self.big_endian && !self.body.is_empty() {
            return Err(Error::Protocol("cannot resend a big endian body".into()));
        }
        let mut w = Writer::new();
        w.u8(b'l');
        w.u8(self.kind as u8);
        w.u8(self.flags);
        w.u8(1);
        w.u32(self.body.len() as u32);
        w.u32(serial);
        let field = |w: &mut Writer, code: u8, sig: &str, v: &Value| {
            w.structure(|w| {
                w.u8(code);
                w.sig(sig);
                w.value(v);
            })
        };
        w.array(8, |w| {
            let strings = [(PATH, "o", &self.path), (INTERFACE, "s", &self.interface), (MEMBER, "s", &self.member), (ERROR_NAME, "s", &self.error_name), (DESTINATION, "s", &self.destination), (SENDER, "s", &self.sender)];
            for (code, sig, v) in strings {
                if let Some(s) = v {
                    let v = if sig == "o" { Value::Path(s.clone()) } else { Value::Str(s.clone()) };
                    field(w, code, sig, &v);
                }
            }
            if let Some(r) = self.reply_serial {
                field(w, REPLY_SERIAL, "u", &Value::U32(r));
            }
            if !self.signature.is_empty() {
                field(w, SIGNATURE, "g", &Value::Sig(self.signature.clone()));
            }
        });
        w.pad(8);
        w.buf.extend_from_slice(&self.body);
        Ok(w.buf)
    }

    /// Reads one message from a stream (blocks until it is complete).
    pub fn read_from(r: &mut impl Read) -> Result<Message, Error> {
        let mut fixed = [0u8; 16];
        r.read_exact(&mut fixed)?;
        let big_endian = match fixed[0] {
            b'l' => false,
            b'B' => true,
            _ => return Err(Error::Protocol("bad byte order mark".into())),
        };
        let num = |b: &[u8]| {
            let a = [b[0], b[1], b[2], b[3]];
            if big_endian { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) }
        };
        let body_len = num(&fixed[4..8]) as usize;
        let fields_len = num(&fixed[12..16]) as usize;
        let header_len = (16 + fields_len).next_multiple_of(8);
        let total = header_len + body_len;
        if total > MAX_MESSAGE {
            return Err(Error::Protocol(format!("message of {total} bytes is too large")));
        }
        let mut buf = vec![0u8; total];
        buf[..16].copy_from_slice(&fixed);
        r.read_exact(&mut buf[16..])?;
        Message::decode(&buf, header_len)
    }

    /// Parses a whole message whose header (with padding) is `header_len` bytes.
    fn decode(buf: &[u8], header_len: usize) -> Result<Message, Error> {
        let big_endian = buf[0] == b'B';
        let kind = match buf[1] {
            1 => Kind::Call,
            2 => Kind::Return,
            3 => Kind::Error,
            4 => Kind::Signal,
            k => return Err(Error::Protocol(format!("unknown message type {k}"))),
        };
        let mut m = Message::new(kind);
        m.flags = buf[2];
        m.big_endian = big_endian;
        let mut r = Reader::at(&buf[..header_len], 12, big_endian);
        m.serial = Reader::at(buf, 8, big_endian).u32()?;
        let Value::Array(_, fields) = r.value("a(yv)")? else { unreachable!() };
        for f in fields {
            let [Value::Byte(code), v] = f.items() else { continue };
            let v = v.unwrap_variant();
            match *code {
                PATH => m.path = v.as_str().map(str::to_string),
                INTERFACE => m.interface = v.as_str().map(str::to_string),
                MEMBER => m.member = v.as_str().map(str::to_string),
                ERROR_NAME => m.error_name = v.as_str().map(str::to_string),
                DESTINATION => m.destination = v.as_str().map(str::to_string),
                SENDER => m.sender = v.as_str().map(str::to_string),
                SIGNATURE => m.signature = v.as_str().unwrap_or_default().to_string(),
                REPLY_SERIAL => m.reply_serial = v.as_i64().map(|x| x as u32),
                _ => {}
            }
        }
        m.body = buf[header_len..].to_vec();
        m.check()?;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_has_known_bytes() {
        // org.freedesktop.DBus.Hello, as every client sends it first
        let m = Message::call(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello");
        let b = m.encode(1).unwrap();
        assert_eq!(&b[..12], &[b'l', 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0]);
        // the path field: code 1, signature "o", the path
        assert_eq!(&b[16..24], &[1, 1, b'o', 0, 21, 0, 0, 0]);
        assert_eq!(&b[24..46], b"/org/freedesktop/DBus\0");
        assert_eq!(b.len() % 8, 0);
        let back = Message::read_from(&mut &b[..]).unwrap();
        assert_eq!(back, Message { serial: 1, ..m });
    }

    #[test]
    fn bodies_round_trip() {
        let call = Message::call(None, "/a", "x.Y", "Do").with_args(&[Value::I32(5), Value::str("hi")]);
        let mut back = Message::read_from(&mut &call.encode(7).unwrap()[..]).unwrap();
        assert_eq!(back.signature, "is");
        assert_eq!(back.args().unwrap(), [Value::I32(5), Value::str("hi")]);
        back.sender = Some(":1.5".into());
        let err = back.error("x.Error.Bad", "no");
        let err = Message::read_from(&mut &err.encode(8).unwrap()[..]).unwrap();
        assert_eq!(err.kind, Kind::Error);
        assert_eq!(err.reply_serial, Some(7));
        assert_eq!(err.destination.as_deref(), Some(":1.5"));
        assert_eq!(err.error_text(), "no");
    }

    #[test]
    fn missing_fields_are_refused() {
        let mut m = Message::signal("/a", "x.Y", "Z");
        m.interface = None;
        assert!(m.encode(1).is_err());
    }
}
