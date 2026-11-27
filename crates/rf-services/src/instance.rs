//! Single instance: what a launch is, and the message a second launch
//! sends to the first. The transport is per OS (a unix socket, a named
//! pipe): see `backend`.

// The web has no second launch of an app: the message code is not used there.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::{Event, Handle, uri};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

/// The answer of [`crate::Services::single_instance`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    /// This is the first instance; here are its own arguments.
    Primary(Launch),
    /// Another instance runs and got our launch. Exit now.
    Forwarded,
}

/// One launch of the app: its arguments, its working folder, and the URLs
/// and files in the arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// All arguments, the program first.
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The URLs to open: arguments with one of the app's own schemes, and
    /// `file://` URLs for arguments that are existing files (relative ones
    /// taken from `cwd`). On macOS, what `application:openURLs:` gave.
    pub urls: Vec<String>,
}

impl Launch {
    /// A launch from arguments; `schemes` are the app's own URL schemes
    /// ([`crate::Options::url_schemes`]).
    pub fn new(args: Vec<String>, cwd: PathBuf, schemes: &[String]) -> Launch {
        let mut urls = Vec::new();
        for a in args.iter().skip(1) {
            match uri::scheme(a) {
                Some(s) if s.eq_ignore_ascii_case("file") || schemes.iter().any(|x| x.eq_ignore_ascii_case(s)) => urls.push(a.clone()),
                Some(_) => {}
                None if a.starts_with('-') => {}
                None => {
                    let p = cwd.join(a);
                    if p.exists() {
                        urls.push(uri::file_url(&std::path::absolute(&p).unwrap_or(p)));
                    }
                }
            }
        }
        Launch { args, cwd, urls }
    }

    /// This process's own launch.
    pub fn current(schemes: &[String]) -> Launch {
        let args = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
        Launch::new(args, std::env::current_dir().unwrap_or_default(), schemes)
    }
}

/// While it lives, the first instance listens for later launches.
pub(crate) struct Listener {
    pub(crate) stop: Box<dyn FnMut() + Send>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        (self.stop)()
    }
}

const MAGIC: &[u8; 4] = b"RFI1";
/// A launch message larger than this is refused.
const MAX: usize = 1 << 20;
/// How long either side waits for the other.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(3);
const ACK: &[u8; 2] = b"ok";

/// The message: magic, then the working folder and the arguments, each as
/// a u32 length (little endian) and UTF-8 bytes, after a u32 count.
pub(crate) fn encode(l: &Launch) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let cwd = l.cwd.to_string_lossy();
    out.extend((l.args.len() as u32 + 1).to_le_bytes());
    for f in std::iter::once(&*cwd).chain(l.args.iter().map(String::as_str)) {
        out.extend((f.len() as u32).to_le_bytes());
        out.extend(f.as_bytes());
    }
    out
}

/// The working folder and arguments of a message.
pub(crate) fn decode(b: &[u8]) -> Option<(PathBuf, Vec<String>)> {
    let mut r = b.strip_prefix(MAGIC)?;
    let u32_at = |r: &mut &[u8]| -> Option<usize> {
        let (n, rest) = r.split_first_chunk::<4>()?;
        *r = rest;
        Some(u32::from_le_bytes(*n) as usize)
    };
    let count = u32_at(&mut r)?;
    let mut fields = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let len = u32_at(&mut r)?;
        let (s, rest) = r.split_at_checked(len)?;
        fields.push(String::from_utf8_lossy(s).into_owned());
        r = rest;
    }
    if fields.is_empty() || !r.is_empty() {
        return None;
    }
    let cwd = PathBuf::from(fields.remove(0));
    Some((cwd, fields))
}

/// The second instance: send our launch and wait for the answer.
pub(crate) fn send(mut stream: impl Read + Write, l: &Launch) -> std::io::Result<()> {
    let msg = encode(l);
    stream.write_all(&(msg.len() as u32).to_le_bytes())?;
    stream.write_all(&msg)?;
    stream.flush()?;
    let mut ack = [0u8; 2];
    stream.read_exact(&mut ack)?;
    if &ack != ACK {
        return Err(std::io::Error::other("the first instance did not answer"));
    }
    Ok(())
}

/// The first instance: read one launch from a connection, queue it as an
/// event and answer. An empty message (a stop request) gives false.
pub(crate) fn serve(mut stream: impl Read + Write, schemes: &[String], handle: &Handle) -> bool {
    let mut len = [0u8; 4];
    if stream.read_exact(&mut len).is_err() {
        return false;
    }
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX {
        return len != 0;
    }
    let mut msg = vec![0u8; len];
    if stream.read_exact(&mut msg).is_err() {
        return true;
    }
    if let Some((cwd, args)) = decode(&msg) {
        let _ = stream.write_all(ACK);
        let _ = stream.flush();
        handle.send(Event::Launch(Launch::new(args, cwd, schemes)));
    }
    true
}

/// The stop request a first instance sends itself to end its listener.
pub(crate) fn send_stop(mut stream: impl Write) {
    let _ = stream.write_all(&0u32.to_le_bytes());
}

/// `app_id` as a safe file name part.
pub(crate) fn file_name(app_id: &str) -> String {
    let s: String = app_id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    if s.is_empty() || s.starts_with('.') { format!("app{s}") } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let l = Launch { args: vec!["app".into(), "a b".into(), "ü".into(), String::new()], cwd: "/x y".into(), urls: vec![] };
        let m = encode(&l);
        assert_eq!(decode(&m), Some((PathBuf::from("/x y"), l.args.clone())));
        // broken messages are refused
        assert_eq!(decode(&m[..m.len() - 1]), None);
        assert_eq!(decode(b"RFI1\x00\x00\x00\x00"), None);
        assert_eq!(decode(b"XXXX"), None);
        let mut long = m.clone();
        long.push(0);
        assert_eq!(decode(&long), None);
    }

    #[test]
    fn launches_find_urls_and_files() {
        let dir = std::env::temp_dir();
        let file = dir.join(format!("rf-services-launch-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let args = ["app", "--flag", "myapp://open/1", "https://example.org", &name, "missing.txt", "file:///tmp/a"].map(String::from).to_vec();
        let l = Launch::new(args, dir.clone(), &["myapp".into()]);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(l.urls, ["myapp://open/1".to_string(), uri::file_url(&std::path::absolute(&file).unwrap()), "file:///tmp/a".into()]);
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("org.example.App"), "org.example.App");
        assert_eq!(file_name("../x/y"), "app.._x_y");
        assert_eq!(file_name(""), "app");
    }
}
