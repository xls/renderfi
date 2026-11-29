//! What the tests of the example script hosts share: the age of the C
//! library, and a client of the Language Server Protocol.

#![allow(dead_code)]

use std::path::Path;
use std::time::SystemTime;

pub fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The newest change to what the C library is built from.
pub fn newest_source(root: &Path) -> Option<SystemTime> {
    let mut newest = mtime(&root.join("spec/renderfi.rfspec"))?;
    for e in std::fs::read_dir(root.join("crates/rf-capi/src")).ok()?.flatten() {
        if let Some(t) = mtime(&e.path()) {
            newest = newest.max(t);
        }
    }
    Some(newest)
}

/// One message of the Language Server Protocol: a header, then JSON.
pub fn send(to: &mut impl std::io::Write, json: &str) {
    write!(to, "Content-Length: {}\r\n\r\n{json}", json.len()).unwrap();
    to.flush().unwrap();
}

pub fn receive(from: &mut impl std::io::BufRead) -> rf_util::Json {
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert!(from.read_line(&mut line).unwrap() > 0, "the server ended its output");
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("Content-Length:") {
            length = n.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body).unwrap();
    rf_util::Json::parse(std::str::from_utf8(&body).unwrap()).unwrap()
}

/// Send a request and take messages until its answer comes.
pub fn ask(to: &mut impl std::io::Write, from: &mut impl std::io::BufRead, id: i64, method: &str, params: &str) -> rf_util::Json {
    send(to, &format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#));
    loop {
        let m = receive(from);
        if m.get("id").as_i64() == Some(id) {
            return m;
        }
    }
}
