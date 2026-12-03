//! The built-in HTTP/1.1 client for `http://` URLs.
//!
//! One connection per request (`Connection: close`): plain http is for
//! local servers and tests, where a connect costs nothing. Bodies come by
//! Content-Length, chunked encoding, or by reading until the server closes.
//! Name lookup uses the OS resolver and cannot be cut short by the timeout.

use crate::{Error, Headers, Hop, Reply, Request, Url, push_body, remaining};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use rf_util::time::Instant;
use std::time::Duration;

const BUF_SIZE: usize = 16 * 1024;
const MAX_LINE: usize = 8 * 1024;
const MAX_HEAD: usize = 64 * 1024;
/// How often a blocked read wakes up to look at the cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(20);

/// One GET of the `http://` URL `url` with the request headers
/// `headers`. It follows no redirect: a redirect comes back without its
/// body.
pub fn once(req: &Request, url: &Url, headers: &Headers, deadline: Instant) -> Result<Reply, Error> {
    let mut conn = Conn::open(req, (url.host, url.port), deadline)?;
    let mut request = format!("GET {} HTTP/1.1\r\nHost: {}\r\n", url.path_and_query, url.authority());
    for (n, v) in headers.iter() {
        request.push_str(&format!("{n}: {v}\r\n"));
    }
    request.push_str("Accept-Encoding: identity\r\nConnection: close\r\n\r\n");
    conn.write(request.as_bytes())?;
    let head = conn.read_head()?;
    let redirect = matches!(head.status, 301 | 302 | 303 | 307 | 308) && head.headers.contains("location");
    let body = if redirect { Vec::new() } else { conn.read_body(head.body)? };
    Ok(Reply { status: head.status, status_text: head.status_text, headers: head.headers, body })
}

/// How the body of a response ends.
#[derive(Clone, Copy, Debug)]
enum BodyKind {
    None,
    Length(u64),
    Chunked,
    UntilClose,
}

struct Head {
    status: u16,
    status_text: String,
    headers: Headers,
    body: BodyKind,
}

/// A connection with a read buffer, a deadline and the request limits.
struct Conn<'r> {
    stream: TcpStream,
    buf: Box<[u8]>,
    start: usize,
    end: usize,
    req: &'r Request<'r>,
    deadline: Instant,
}

impl<'r> Conn<'r> {
    fn open(req: &'r Request<'r>, addr: (&str, u16), deadline: Instant) -> Result<Self, Error> {
        let addrs = addr.to_socket_addrs().map_err(|e| Error::Io(format!("cannot resolve {}: {e}", addr.0)))?;
        let mut last = None;
        let mut blocked = None;
        for a in addrs {
            if req.cancelled() {
                return Err(Error::Cancelled);
            }
            if let Err(e) = req.allow(Hop::Addr(a.ip())) {
                blocked = Some(e);
                continue;
            }
            match TcpStream::connect_timeout(&a, remaining(deadline)?.min(req.connect_timeout)) {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    let buf = vec![0; BUF_SIZE].into_boxed_slice();
                    return Ok(Conn { stream, buf, start: 0, end: 0, req, deadline });
                }
                Err(e) => last = Some(e),
            }
        }
        Err(match last {
            Some(e) => match io_error(e) {
                Error::Io(e) => Error::Io(format!("cannot connect to {}:{}: {e}", addr.0, addr.1)),
                e => e,
            },
            None => blocked.unwrap_or_else(|| Error::Io(format!("no address for {}", addr.0))),
        })
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.stream.set_write_timeout(Some(remaining(self.deadline)?)).map_err(io_error)?;
        self.stream.write_all(data).map_err(io_error)
    }

    /// Reads more bytes into the empty buffer. Returns false at the end of
    /// the stream.
    fn fill(&mut self) -> Result<bool, Error> {
        debug_assert_eq!(self.start, self.end);
        loop {
            if self.req.cancelled() {
                return Err(Error::Cancelled);
            }
            let mut wait = remaining(self.deadline)?;
            if self.req.cancel.is_some() {
                wait = wait.min(CANCEL_POLL);
            }
            self.stream.set_read_timeout(Some(wait)).map_err(io_error)?;
            match self.stream.read(&mut self.buf) {
                Ok(n) => {
                    (self.start, self.end) = (0, n);
                    return Ok(n > 0);
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                Err(e) => return Err(io_error(e)),
            }
        }
    }

    /// Reads one line without its line end. `budget` limits the total
    /// head size.
    fn read_line(&mut self, budget: &mut usize) -> Result<String, Error> {
        let mut line = Vec::new();
        loop {
            if self.start == self.end && !self.fill()? {
                return Err(Error::Protocol("connection closed in the middle of a line".into()));
            }
            let data = &self.buf[self.start..self.end];
            let (n, done) = match data.iter().position(|&b| b == b'\n') {
                Some(i) => (i + 1, true),
                None => (data.len(), false),
            };
            line.extend_from_slice(&data[..n]);
            self.start += n;
            if line.len() > MAX_LINE || line.len() > *budget {
                return Err(Error::Protocol("header line too long".into()));
            }
            if done {
                *budget -= line.len();
                while line.last().is_some_and(|&b| b == b'\n' || b == b'\r') {
                    line.pop();
                }
                return Ok(String::from_utf8_lossy(&line).into_owned());
            }
        }
    }

    /// Reads the status line and headers. Skips 1xx interim responses.
    fn read_head(&mut self) -> Result<Head, Error> {
        let mut budget = MAX_HEAD;
        loop {
            let line = self.read_line(&mut budget)?;
            let status = parse_status(&line)?;
            let status_text = line.splitn(3, ' ').nth(2).unwrap_or("").trim().to_string();
            let mut head = Head { status, status_text, headers: Headers::new(), body: BodyKind::UntilClose };
            let (mut length, mut chunked, mut has_te) = (None, false, false);
            loop {
                let line = self.read_line(&mut budget)?;
                if line.is_empty() {
                    break;
                }
                let (name, value) =
                    line.split_once(':').ok_or_else(|| Error::Protocol(format!("bad header line {line:?}")))?;
                let value = value.trim();
                if name.eq_ignore_ascii_case("content-length") {
                    let n: u64 = value.parse().map_err(|_| Error::Protocol(format!("bad Content-Length {value:?}")))?;
                    if length.is_some_and(|l| l != n) {
                        return Err(Error::Protocol("two different Content-Length headers".into()));
                    }
                    length = Some(n);
                } else if name.eq_ignore_ascii_case("transfer-encoding") {
                    has_te = true;
                    chunked = value.rsplit(',').next().is_some_and(|c| c.trim().eq_ignore_ascii_case("chunked"));
                }
                head.headers.append(name.trim(), value);
            }
            if status == 101 {
                return Err(Error::Protocol("unexpected 101 Switching Protocols".into()));
            }
            if (100..200).contains(&status) {
                continue;
            }
            head.body = if status == 204 || status == 304 {
                BodyKind::None
            } else if has_te {
                if chunked { BodyKind::Chunked } else { BodyKind::UntilClose }
            } else {
                length.map_or(BodyKind::UntilClose, BodyKind::Length)
            };
            return Ok(head);
        }
    }

    /// Moves up to `max` buffered or newly read bytes into `body`.
    /// Returns how many, 0 at the end of the stream.
    fn copy_body(&mut self, body: &mut Vec<u8>, max: u64) -> Result<usize, Error> {
        if self.start == self.end && !self.fill()? {
            return Ok(0);
        }
        let n = (self.end - self.start).min(usize::try_from(max).unwrap_or(usize::MAX));
        push_body(self.req, body, &self.buf[self.start..self.start + n])?;
        self.start += n;
        Ok(n)
    }

    /// Reads exactly `n` body bytes.
    fn copy_exact(&mut self, body: &mut Vec<u8>, mut n: u64) -> Result<(), Error> {
        while n > 0 {
            match self.copy_body(body, n)? {
                0 => return Err(Error::Protocol("connection closed before the body ended".into())),
                got => n -= got as u64,
            }
        }
        Ok(())
    }

    fn read_body(&mut self, kind: BodyKind) -> Result<Vec<u8>, Error> {
        let mut body = Vec::new();
        match kind {
            BodyKind::None => {}
            BodyKind::Length(n) => {
                if n > self.req.max_bytes as u64 {
                    return Err(Error::TooLarge);
                }
                body.reserve_exact(n as usize);
                self.copy_exact(&mut body, n)?;
            }
            BodyKind::UntilClose => while self.copy_body(&mut body, u64::MAX)? > 0 {},
            BodyKind::Chunked => {
                let mut budget = MAX_HEAD;
                loop {
                    let line = self.read_line(&mut budget)?;
                    let size = line.split(';').next().unwrap_or("").trim();
                    let size = u64::from_str_radix(size, 16)
                        .map_err(|_| Error::Protocol(format!("bad chunk size {line:?}")))?;
                    if size == 0 {
                        // Trailers end with an empty line.
                        while !self.read_line(&mut budget)?.is_empty() {}
                        break;
                    }
                    if body.len() as u64 + size > self.req.max_bytes as u64 {
                        return Err(Error::TooLarge);
                    }
                    self.copy_exact(&mut body, size)?;
                    if !self.read_line(&mut budget)?.is_empty() {
                        return Err(Error::Protocol("chunk does not end with a line end".into()));
                    }
                    // Chunk lines count against the head budget; give it back.
                    budget = MAX_HEAD;
                }
            }
        }
        Ok(body)
    }
}

/// Parses "HTTP/1.1 200 OK" into 200.
fn parse_status(line: &str) -> Result<u16, Error> {
    let mut parts = line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    let code = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/1.") || code.len() != 3 {
        return Err(Error::Protocol(format!("bad status line {line:?}")));
    }
    code.parse().map_err(|_| Error::Protocol(format!("bad status line {line:?}")))
}

fn io_error(e: std::io::Error) -> Error {
    match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => Error::Timeout,
        _ => Error::Io(e.to_string()),
    }
}
