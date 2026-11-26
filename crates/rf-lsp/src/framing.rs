//! The base protocol of LSP: each message is a header part and a JSON
//! body. The header has a `Content-Length` line (the body size in bytes)
//! and ends with an empty line:
//!
//! ```text
//! Content-Length: 52\r\n
//! \r\n
//! {"jsonrpc":"2.0","id":1,"method":"shutdown"}
//! ```

use std::io::{self, BufRead, Write};

/// The biggest body read (a guard against a broken stream).
const MAX_BODY: usize = 256 << 20;

/// Write one message: the header, then `body`.
pub fn write_message(w: &mut impl Write, body: &str) -> io::Result<()> {
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(body.as_bytes())?;
    w.flush()
}

/// Read the body of the next message. `Ok(None)`: the stream ended
/// between messages. Header lines other than `Content-Length` (such as
/// `Content-Type`) are skipped.
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return if length.is_none() { Ok(None) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
        }
        let l = line.trim_end();
        if l.is_empty() {
            if length.is_some() {
                break;
            }
            // empty lines before a header: skip them
            continue;
        }
        if let Some((name, value)) = l.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let n = length.unwrap_or(0);
    if n > MAX_BODY {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a message of {n} bytes")));
    }
    let mut body = vec![0; n];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut out = Vec::new();
        write_message(&mut out, "{\"a\":1}").unwrap();
        write_message(&mut out, "{\"b\":\"é\"}").unwrap();
        assert!(out.starts_with(b"Content-Length: 7\r\n\r\n{\"a\":1}"));
        // a Content-Type header and a lower case name are fine too
        out.extend_from_slice(b"content-length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}");
        let mut r = io::BufReader::new(&out[..]);
        assert_eq!(read_message(&mut r).unwrap().unwrap(), b"{\"a\":1}");
        assert_eq!(read_message(&mut r).unwrap().unwrap(), "{\"b\":\"é\"}".as_bytes());
        assert_eq!(read_message(&mut r).unwrap().unwrap(), b"{}");
        assert!(read_message(&mut r).unwrap().is_none());
        // a stream cut inside a message is an error
        let mut r = io::BufReader::new(&b"Content-Length: 10\r\n\r\n{}"[..]);
        assert!(read_message(&mut r).is_err());
    }
}
