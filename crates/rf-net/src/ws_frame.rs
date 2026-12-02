//! The WebSocket protocol (RFC 6455) over a byte stream: the opening
//! handshake and the frames. Used where the OS stack gives a connection
//! but no WebSocket API (libcurl's connect-only mode, a Java socket on
//! Android). TLS is done below, by the stack.

#![cfg_attr(not(any(test, target_os = "android", all(unix, not(target_vendor = "apple")))), allow(dead_code))]

use crate::request::random_u64;
use crate::transport::{WsConn, WsFrame};
use crate::{Error, Headers};
use std::sync::Mutex;

/// The largest message we take (a frame or a fragmented message).
const MAX_MESSAGE: usize = 64 << 20;
/// The largest response head of the handshake.
const MAX_HEAD: usize = 64 << 10;
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// A connection below a WebSocket: bytes in, bytes out. `read` and
/// `write_all` are called from different threads at the same time.
pub(crate) trait ByteIo: Send + Sync {
    /// Some bytes; blocks until there are any. 0: the peer closed.
    fn read(&self, buf: &mut [u8]) -> Result<usize, Error>;
    fn write_all(&self, data: &[u8]) -> Result<(), Error>;
    /// Close at once; a blocked `read` returns.
    fn shutdown(&self);
    /// The handshake is over: from now on reads may wait for ever.
    fn handshake_done(&self) {}
}

/// SHA-1 (FIPS 180-4). Only for the handshake's accept key, which the
/// protocol defines with it; never for anything secret.
pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..20 => ((b & c) | (!b & d), 0x5A827999),
                20..40 => (b ^ c ^ d, 0x6ED9EBA1),
                40..60 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// `Sec-WebSocket-Accept` for a key.
pub(crate) fn accept_key(key: &str) -> String {
    rf_util::json::base64(&sha1(format!("{key}{GUID}").as_bytes()))
}

/// A new `Sec-WebSocket-Key`: 16 random bytes in base64.
pub(crate) fn new_key() -> String {
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&random_u64().to_le_bytes());
    b[8..].copy_from_slice(&random_u64().to_le_bytes());
    rf_util::json::base64(&b)
}

/// Sends the opening request over `io` and checks the answer. Returns the
/// protocol the server picked and the bytes that came after the answer's
/// head (the first frames).
pub(crate) fn handshake(io: &dyn ByteIo, http_url: &str, headers: &Headers, protocols: &[String]) -> Result<(String, Vec<u8>), Error> {
    let u = rf_http::parse_url(http_url)?;
    let key = new_key();
    let mut req = format!("GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n", u.path_and_query, u.authority());
    if !protocols.is_empty() {
        req.push_str(&format!("Sec-WebSocket-Protocol: {}\r\n", protocols.join(", ")));
    }
    for (n, v) in headers.iter() {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    io.write_all(req.as_bytes())?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            return Err(Error::Protocol("the handshake answer is too long".into()));
        }
        let n = io.read(&mut chunk)?;
        if n == 0 {
            return Err(Error::Protocol("the server closed the connection during the handshake".into()));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let status_line = head.lines().next().unwrap_or("");
    let status: u16 = status_line.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    if status != 101 {
        return Err(Error::Protocol(format!("the server refused the WebSocket (status {status})")));
    }
    let h = Headers::parse_lines(&head);
    let has = |name: &str, want: &str| h.get_all(name).any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(want)));
    if !has("upgrade", "websocket") || !has("connection", "upgrade") {
        return Err(Error::Protocol("the handshake answer has no Upgrade: websocket".into()));
    }
    if h.get("sec-websocket-accept") != Some(accept_key(&key).as_str()) {
        return Err(Error::Protocol("the handshake answer has a wrong Sec-WebSocket-Accept".into()));
    }
    let protocol = h.get("sec-websocket-protocol").unwrap_or("").to_string();
    if !protocol.is_empty() && !protocols.contains(&protocol) {
        return Err(Error::Protocol(format!("the server picked the protocol {protocol:?}, which was not asked for")));
    }
    Ok((protocol, buf[end..].to_vec()))
}

/// One frame, masked as a client must (RFC 6455, 5.3).
pub(crate) fn encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    let n = payload.len();
    if n < 126 {
        out.push(0x80 | n as u8);
    } else if n <= 0xFFFF {
        out.push(0x80 | 126);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(n as u64).to_be_bytes());
    }
    let mask = (random_u64() as u32).to_be_bytes();
    out.extend_from_slice(&mask);
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    out
}

/// The bytes of a frame to send.
pub(crate) fn frame_bytes(frame: &WsFrame) -> Vec<u8> {
    match frame {
        WsFrame::Text(t) => encode_frame(1, t.as_bytes()),
        WsFrame::Binary(b) => encode_frame(2, b),
        WsFrame::Close(code, reason) => {
            let mut p = Vec::new();
            if *code != 1005 {
                p.extend_from_slice(&code.to_be_bytes());
                // a control frame holds at most 125 bytes
                let mut r = reason.as_str();
                while r.len() > 123 {
                    let mut cut = 123;
                    while !r.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    r = &r[..cut];
                }
                p.extend_from_slice(r.as_bytes());
            }
            encode_frame(8, &p)
        }
        WsFrame::Ping(b) => encode_frame(9, &b[..b.len().min(125)]),
        WsFrame::Pong(b) => encode_frame(10, &b[..b.len().min(125)]),
    }
}

/// What the reader keeps between frames.
#[derive(Default)]
pub(crate) struct Reader {
    buf: Vec<u8>,
    /// A fragmented message: its opcode and the bytes so far.
    partial: Option<(u8, Vec<u8>)>,
}

impl Reader {
    pub(crate) fn new(first: Vec<u8>) -> Reader {
        Reader { buf: first, partial: None }
    }

    /// The next whole frame from the bytes so far; `Ok(None)`: more bytes
    /// are needed.
    pub(crate) fn next(&mut self) -> Result<Option<WsFrame>, Error> {
        loop {
            let b = &self.buf;
            if b.len() < 2 {
                return Ok(None);
            }
            let fin = b[0] & 0x80 != 0;
            if b[0] & 0x70 != 0 {
                return Err(Error::Protocol("a frame uses an extension that was not agreed".into()));
            }
            let opcode = b[0] & 0x0F;
            let masked = b[1] & 0x80 != 0;
            let (len, mut at) = match b[1] & 0x7F {
                126 if b.len() >= 4 => (u16::from_be_bytes([b[2], b[3]]) as u64, 4),
                127 if b.len() >= 10 => (u64::from_be_bytes(b[2..10].try_into().unwrap_or_default()), 10),
                126 | 127 => return Ok(None),
                n => (n as u64, 2),
            };
            if len > MAX_MESSAGE as u64 {
                return Err(Error::TooLarge);
            }
            let mask = if masked {
                if b.len() < at + 4 {
                    return Ok(None);
                }
                at += 4;
                Some([b[at - 4], b[at - 3], b[at - 2], b[at - 1]])
            } else {
                None
            };
            let len = len as usize;
            if b.len() < at + len {
                return Ok(None);
            }
            let mut payload = b[at..at + len].to_vec();
            if let Some(m) = mask {
                payload.iter_mut().enumerate().for_each(|(i, x)| *x ^= m[i % 4]);
            }
            self.buf.drain(..at + len);
            let control = opcode >= 8;
            if control && (!fin || len > 125) {
                return Err(Error::Protocol("a control frame is fragmented or too long".into()));
            }
            let whole = match (opcode, self.partial.take()) {
                (0, Some((op, mut data))) => {
                    if data.len() + payload.len() > MAX_MESSAGE {
                        return Err(Error::TooLarge);
                    }
                    data.extend_from_slice(&payload);
                    if !fin {
                        self.partial = Some((op, data));
                        continue;
                    }
                    (op, data)
                }
                (0, None) => return Err(Error::Protocol("a continuation frame without a message".into())),
                (1 | 2, Some(_)) => return Err(Error::Protocol("a new message inside a fragmented one".into())),
                (1 | 2, None) if !fin => {
                    self.partial = Some((opcode, payload));
                    continue;
                }
                (op, partial) => {
                    // a control frame may come between fragments
                    self.partial = partial;
                    (op, payload)
                }
            };
            return Ok(Some(match whole {
                (1, data) => WsFrame::Text(String::from_utf8(data).map_err(|_| Error::Protocol("a text message is not UTF-8".into()))?),
                (2, data) => WsFrame::Binary(data),
                (8, data) => {
                    let code = if data.len() >= 2 { u16::from_be_bytes([data[0], data[1]]) } else { 1005 };
                    WsFrame::Close(code, String::from_utf8_lossy(data.get(2..).unwrap_or(&[])).into_owned())
                }
                (9, data) => WsFrame::Ping(data),
                (10, data) => WsFrame::Pong(data),
                (op, _) => return Err(Error::Protocol(format!("unknown opcode {op}"))),
            }));
        }
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }
}

/// A WebSocket over a [`ByteIo`] with our framing.
pub(crate) struct Framed {
    io: Box<dyn ByteIo>,
    protocol: String,
    reader: Mutex<Reader>,
    writer: Mutex<()>,
}

impl Framed {
    /// Opens a WebSocket over `io`: the handshake, then frames.
    pub(crate) fn open(io: Box<dyn ByteIo>, http_url: &str, headers: &Headers, protocols: &[String]) -> Result<Framed, Error> {
        let (protocol, rest) = handshake(&*io, http_url, headers, protocols)?;
        io.handshake_done();
        Ok(Framed { io, protocol, reader: Mutex::new(Reader::new(rest)), writer: Mutex::new(()) })
    }
}

impl WsConn for Framed {
    fn protocol(&self) -> String {
        self.protocol.clone()
    }

    fn send(&self, frame: WsFrame) -> Result<(), Error> {
        let bytes = frame_bytes(&frame);
        let _one_at_a_time = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        self.io.write_all(&bytes)
    }

    fn recv(&self) -> Result<WsFrame, Error> {
        let mut r = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = vec![0u8; 16 << 10];
        loop {
            if let Some(f) = r.next()? {
                return Ok(f);
            }
            let n = self.io.read(&mut buf)?;
            if n == 0 {
                return Err(Error::Closed);
            }
            r.feed(&buf[..n]);
        }
    }

    fn shutdown(&self) {
        self.io.shutdown();
    }
}

/// A plain TCP connection (`ws://` in tests).
#[cfg(test)]
pub(crate) struct TcpIo(pub std::net::TcpStream);

#[cfg(test)]
impl ByteIo for TcpIo {
    fn read(&self, buf: &mut [u8]) -> Result<usize, Error> {
        use std::io::Read;
        (&self.0).read(buf).map_err(|e| Error::Io(e.to_string()))
    }
    fn write_all(&self, data: &[u8]) -> Result<(), Error> {
        use std::io::Write;
        (&self.0).write_all(data).map_err(|e| Error::Io(e.to_string()))
    }
    fn shutdown(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        assert_eq!(hex(&sha1(&[b'a'; 1000])), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
        // RFC 6455, section 1.3
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    /// The server's side: frames without a mask.
    fn server_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![(if fin { 0x80 } else { 0 }) | opcode];
        match payload.len() {
            n if n < 126 => out.push(n as u8),
            n if n <= 0xFFFF => {
                out.push(126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                out.push(127);
                out.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn frames_round_trip_and_fragments_join() {
        // our masked frames read back
        for f in [WsFrame::Text("hé".into()), WsFrame::Binary(vec![7; 70000]), WsFrame::Ping(vec![1, 2]), WsFrame::Close(1000, "bye".into()), WsFrame::Close(1005, String::new())] {
            let mut r = Reader::new(frame_bytes(&f));
            assert_eq!(r.next().unwrap(), Some(f));
        }
        // a message in three pieces with a ping in the middle, fed byte by byte
        let mut bytes = server_frame(false, 1, b"Hel");
        bytes.extend(server_frame(true, 9, b"p"));
        bytes.extend(server_frame(false, 0, b"lo "));
        bytes.extend(server_frame(true, 0, b"world"));
        bytes.extend(server_frame(true, 2, &[0; 300]));
        let mut r = Reader::default();
        let mut got = Vec::new();
        for b in bytes {
            r.feed(&[b]);
            while let Some(f) = r.next().unwrap() {
                got.push(f);
            }
        }
        assert_eq!(got, [WsFrame::Ping(b"p".to_vec()), WsFrame::Text("Hello world".into()), WsFrame::Binary(vec![0; 300])]);
    }

    #[test]
    fn bad_frames_are_errors() {
        let cases = [server_frame(true, 0, b"x"), server_frame(false, 9, b"x"), server_frame(true, 1, &[0xff, 0xfe]), vec![0xC1, 0x00], server_frame(true, 9, &[0; 126])];
        for c in cases {
            assert!(Reader::new(c.clone()).next().is_err(), "{c:x?}");
        }
    }

    #[test]
    fn handshake_over_tcp() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut key = String::new();
            let mut proto = String::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(k) = line.strip_prefix("Sec-WebSocket-Key: ") {
                    key = k.trim().to_string();
                }
                if let Some(p) = line.strip_prefix("Sec-WebSocket-Protocol: ") {
                    proto = p.trim().to_string();
                }
            }
            assert_eq!(proto, "chat, json");
            let mut answer = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\nSec-WebSocket-Protocol: json\r\n\r\n", accept_key(&key)).into_bytes();
            answer.extend(server_frame(true, 1, b"welcome"));
            s.write_all(&answer).unwrap();
            // echo one client frame back as text
            let mut reader = Reader::default();
            let mut buf = [0u8; 1024];
            let frame = loop {
                use std::io::Read;
                let n = r.read(&mut buf).unwrap();
                reader.feed(&buf[..n]);
                if let Some(f) = reader.next().unwrap() {
                    break f;
                }
            };
            let WsFrame::Text(t) = frame else { panic!("{frame:?}") };
            s.write_all(&server_frame(true, 1, format!("echo {t}").as_bytes())).unwrap();
        });
        let tcp = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let ws = Framed::open(Box::new(TcpIo(tcp)), &format!("http://127.0.0.1:{port}/ws"), &Headers::new(), &["chat".into(), "json".into()]).unwrap();
        assert_eq!(ws.protocol(), "json");
        assert_eq!(ws.recv().unwrap(), WsFrame::Text("welcome".into()));
        ws.send(WsFrame::Text("hi".into())).unwrap();
        assert_eq!(ws.recv().unwrap(), WsFrame::Text("echo hi".into()));
        server.join().unwrap();
    }
}
