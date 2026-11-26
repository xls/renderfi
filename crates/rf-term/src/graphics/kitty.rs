//! The kitty graphics protocol: control data and payloads
//! (<https://sw.kovidgoyal.net/kitty/graphics-protocol/>).
//!
//! A command is `ESC _ G keys ; payload ESC \`. This module reads the
//! keys, collects payloads (base64, in chunks) and reads files. What a
//! command does to the screen is in `screen/images.rs`.

use super::{MAX_PAYLOAD, RAW_HEADER, base64};
use std::path::Path;

/// The keys of one command. Missing keys have the protocol's defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// `a`: t (transmit), T (transmit and show), q (query), p (put), d (delete), f/a/c (animation).
    pub action: u8,
    /// `q`: 1 hides OK replies, 2 hides errors too.
    pub quiet: u32,
    /// `f`: 24 (RGB), 32 (RGBA) or 100 (an image file).
    pub format: u32,
    /// `t`: d (direct), f (file), t (temporary file), s (shared memory).
    pub medium: u8,
    /// `s`, `v`: size of raw data in pixels.
    pub width: u32,
    pub height: u32,
    /// `S`, `O`: bytes to read from a file and where to start.
    pub size: u64,
    pub offset: u64,
    /// `i`, `I`, `p`.
    pub id: u32,
    pub number: u32,
    pub placement: u32,
    /// `o`: b'z' for zlib.
    pub compression: u8,
    /// `m`: more chunks follow.
    pub more: bool,
    /// `x`, `y`, `w`, `h`: source rectangle.
    pub src: [u32; 4],
    /// `X`, `Y`: offset in the cell, pixels.
    pub cell_offset: (u32, u32),
    /// `c`, `r`: size in cells.
    pub cols: u32,
    pub rows: u32,
    /// `C=1`: do not move the cursor.
    pub no_move: bool,
    /// `U=1`: unicode placeholders.
    pub unicode: bool,
    /// `z`.
    pub z: i32,
    /// `d`: what to delete.
    pub delete: u8,
}

impl Default for Command {
    fn default() -> Self {
        Command {
            action: b't',
            quiet: 0,
            format: 32,
            medium: b'd',
            width: 0,
            height: 0,
            size: 0,
            offset: 0,
            id: 0,
            number: 0,
            placement: 0,
            compression: 0,
            more: false,
            src: [0; 4],
            cell_offset: (0, 0),
            cols: 0,
            rows: 0,
            no_move: false,
            unicode: false,
            z: 0,
            delete: b'a',
        }
    }
}

/// Read the keys: `a=T,f=100,i=3`. Unknown keys are ignored.
pub fn parse(keys: &[u8]) -> Result<Command, &'static str> {
    let mut c = Command::default();
    for kv in keys.split(|&b| b == b',') {
        if kv.is_empty() {
            continue;
        }
        let [k, b'=', v @ ..] = kv else { return Err("EINVAL:bad key") };
        let ch = || v.first().copied().ok_or("EINVAL:empty value");
        let num = || -> Result<u64, &'static str> {
            if v.is_empty() || v.len() > 10 || !v.iter().all(u8::is_ascii_digit) {
                return Err("EINVAL:bad number");
            }
            Ok(v.iter().fold(0u64, |a, &d| a * 10 + (d - b'0') as u64))
        };
        let u = || num().and_then(|n| u32::try_from(n).map_err(|_| "EINVAL:number too large"));
        match k {
            b'a' => c.action = ch()?,
            b'q' => c.quiet = u()?,
            b'f' => c.format = u()?,
            b't' => c.medium = ch()?,
            b's' => c.width = u()?,
            b'v' => c.height = u()?,
            b'S' => c.size = num()?,
            b'O' => c.offset = num()?,
            b'i' => c.id = u()?,
            b'I' => c.number = u()?,
            b'p' => c.placement = u()?,
            b'o' => c.compression = ch()?,
            b'm' => c.more = u()? == 1,
            b'x' => c.src[0] = u()?,
            b'y' => c.src[1] = u()?,
            b'w' => c.src[2] = u()?,
            b'h' => c.src[3] = u()?,
            b'X' => c.cell_offset.0 = u()?,
            b'Y' => c.cell_offset.1 = u()?,
            b'c' => c.cols = u()?,
            b'r' => c.rows = u()?,
            b'C' => c.no_move = u()? == 1,
            b'U' => c.unicode = u()? == 1,
            b'z' => {
                let (neg, digits) = match v {
                    [b'-', rest @ ..] => (true, rest),
                    _ => (false, v),
                };
                if digits.is_empty() || digits.len() > 10 || !digits.iter().all(u8::is_ascii_digit) {
                    return Err("EINVAL:bad z");
                }
                let n = digits.iter().fold(0i64, |a, &d| a * 10 + (d - b'0') as i64);
                c.z = (if neg { -n } else { n }).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            }
            b'd' => c.delete = ch()?,
            _ => {}
        }
    }
    Ok(c)
}

/// A transmission being received, maybe over several chunks.
pub struct Transfer {
    pub cmd: Command,
    /// Decoded payload bytes, after [`RAW_HEADER`] spare bytes (so a raw
    /// container can be made without a copy).
    pub data: Vec<u8>,
    b64: base64::Decoder,
    /// Most payload bytes accepted.
    limit: usize,
    /// The data was cut at the limit.
    pub too_big: bool,
}

impl Transfer {
    pub fn new(cmd: Command) -> Transfer {
        // raw direct data has a known size: take no more, reserve it at once
        let raw = cmd.medium == b'd' && cmd.compression == 0 && matches!(cmd.format, 24 | 32);
        let exact = cmd.width as usize * cmd.height as usize * if cmd.format == 24 { 3 } else { 4 };
        let limit = if raw && exact > 0 { exact.min(MAX_PAYLOAD) } else { MAX_PAYLOAD };
        let mut data = Vec::with_capacity(RAW_HEADER + if raw { limit } else { 0 });
        data.resize(RAW_HEADER, 0);
        Transfer { cmd, data, b64: base64::Decoder::new(), limit: limit + RAW_HEADER, too_big: false }
    }

    /// Base64 payload bytes of the current chunk.
    pub fn feed(&mut self, b64: &[u8]) {
        if !self.too_big && !self.b64.feed(b64, &mut self.data, self.limit) {
            self.too_big = self.cmd.compression != 0 || !matches!(self.cmd.format, 24 | 32) || self.cmd.medium != b'd';
        }
    }

    /// The current chunk ended.
    pub fn end_chunk(&mut self) {
        self.b64.finish(&mut self.data, self.limit);
    }

    pub fn bad(&self) -> bool {
        self.b64.is_bad()
    }

    /// The payload bytes (without the spare header).
    pub fn payload(&self) -> &[u8] {
        &self.data[RAW_HEADER..]
    }
}

/// Bytes of a file for `t=f`, `t=t` or `t=s`, after [`RAW_HEADER`] spare bytes.
/// Only regular files are read. Temporary files must be in a temporary
/// directory and have `tty-graphics-protocol` in their name; they and
/// shared memory objects are deleted after reading, as the spec says.
pub fn read_medium(medium: u8, name: &[u8], offset: u64, size: u64) -> Result<Vec<u8>, &'static str> {
    let name = std::str::from_utf8(name).map_err(|_| "EINVAL:bad file name")?;
    if name.is_empty() || name.contains('\0') {
        return Err("EINVAL:bad file name");
    }
    let path = match medium {
        b'f' => std::path::PathBuf::from(name),
        b't' => {
            let p = std::path::PathBuf::from(name);
            if !name.contains("tty-graphics-protocol") || !in_temp_dir(&p) {
                return Err("EPERM:not a temporary file");
            }
            p
        }
        b's' => {
            // POSIX shared memory: on Linux an object is a file in /dev/shm
            let n = name.strip_prefix('/').unwrap_or(name);
            if n.is_empty() || n.contains('/') || n == "." || n == ".." {
                return Err("EINVAL:bad shared memory name");
            }
            if !cfg!(target_os = "linux") {
                return Err("EINVAL:shared memory not supported");
            }
            Path::new("/dev/shm").join(n)
        }
        _ => return Err("EINVAL:unknown medium"),
    };
    let r = read_regular(&path, offset, size);
    if matches!(medium, b't' | b's') && std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        let _ = std::fs::remove_file(&path);
    }
    r
}

fn in_temp_dir(p: &Path) -> bool {
    let Ok(p) = p.canonicalize() else { return false };
    let mut dirs = vec![std::env::temp_dir(), "/tmp".into(), "/dev/shm".into()];
    if let Some(d) = std::env::var_os("TMPDIR") {
        dirs.push(d.into());
    }
    dirs.iter().filter_map(|d| d.canonicalize().ok()).any(|d| p.starts_with(d))
}

fn read_regular(path: &Path, offset: u64, size: u64) -> Result<Vec<u8>, &'static str> {
    use std::io::{Read, Seek, SeekFrom};
    // checked before opening: opening a FIFO would block
    let meta = std::fs::metadata(path).map_err(|_| "EBADF:cannot open file")?;
    if !meta.is_file() {
        return Err("EINVAL:not a regular file");
    }
    let mut f = std::fs::File::open(path).map_err(|_| "EBADF:cannot open file")?;
    let len = f.metadata().map_err(|_| "EBADF:cannot read file")?.len();
    let avail = len.saturating_sub(offset);
    let n = if size > 0 { size.min(avail) } else { avail };
    if n > MAX_PAYLOAD as u64 {
        return Err("EFBIG:file too large");
    }
    let mut data = Vec::with_capacity(RAW_HEADER + n as usize);
    data.resize(RAW_HEADER, 0);
    f.seek(SeekFrom::Start(offset)).map_err(|_| "EBADF:cannot read file")?;
    f.take(n).read_to_end(&mut data).map_err(|_| "EBADF:cannot read file")?;
    Ok(data)
}

/// A reply: `ESC _G i=..[,I=..][,p=..];message ESC \`.
pub fn reply(id: u32, number: u32, placement: u32, msg: &str) -> String {
    let mut s = format!("\x1b_Gi={id}");
    if number != 0 {
        s += &format!(",I={number}");
    }
    if placement != 0 {
        s += &format!(",p={placement}");
    }
    s + ";" + msg + "\x1b\\"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let c = parse(b"a=T,f=100,i=7,p=2,q=1,m=1,c=10,r=5,z=-1073741825,C=1,o=z,x=1,y=2,w=3,h=4,X=5,Y=6").unwrap();
        assert_eq!((c.action, c.format, c.id, c.placement, c.quiet, c.more), (b'T', 100, 7, 2, 1, true));
        assert_eq!((c.cols, c.rows, c.z, c.no_move, c.compression), (10, 5, -1073741825, true, b'z'));
        assert_eq!((c.src, c.cell_offset), ([1, 2, 3, 4], (5, 6)));
        assert_eq!(parse(b"").unwrap(), Command::default());
        assert!(parse(b"i=x").is_err());
        assert!(parse(b"i=99999999999").is_err());
        assert!(parse(b"junk").is_err());
    }

    #[test]
    fn chunks_decode_as_one() {
        let mut t = Transfer::new(parse(b"f=100").unwrap());
        // "hello world" in two chunks, the first a multiple of 4
        t.feed(b"aGVs");
        t.end_chunk();
        t.feed(b"bG8gd29ybGQ=");
        t.end_chunk();
        assert_eq!(t.payload(), b"hello world");
    }

    #[test]
    fn files_must_be_regular_and_temp_files_are_deleted() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("rf-term-tty-graphics-protocol-{}", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let p = path.to_str().unwrap().as_bytes();
        assert_eq!(&read_medium(b'f', p, 2, 3).unwrap()[RAW_HEADER..], b"234");
        assert!(path.exists());
        assert_eq!(&read_medium(b't', p, 0, 0).unwrap()[RAW_HEADER..], b"0123456789");
        assert!(!path.exists(), "temp file deleted");
        // a directory, a missing file and a temp file outside the temp dirs are refused
        assert!(read_medium(b'f', dir.to_str().unwrap().as_bytes(), 0, 0).is_err());
        assert!(read_medium(b'f', b"/no/such/file", 0, 0).is_err());
        assert!(read_medium(b't', b"/etc/passwd", 0, 0).is_err());
        assert!(read_medium(b's', b"/../etc/passwd", 0, 0).is_err());
        assert!(read_medium(b's', b"a/b", 0, 0).is_err());
    }
}
