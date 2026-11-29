//! Embed an app's asset folder (markup, CSS, language files, SVG, images,
//! fonts) into a binary, or pack it into a `.rfb` archive for C/C++ apps.
//!
//! Rust apps call [`embed`] from `build.rs`, then
//! `include!(concat!(env!("OUT_DIR"), "/assets.rs"));` and
//! `Bundle::new(ASSETS)`. C apps run `rf-bundle pack ui -o assets.c` and pass
//! the array to `rfSetAssetBundle(ctx, assets, assets_size)`.
//!
//! # The `.rfb` format
//!
//! All numbers are little endian. The index comes first, so a reader keeps
//! the data as ranges into the buffer and copies nothing.
//!
//! | Field          | Size     | Notes                                         |
//! |----------------|----------|-----------------------------------------------|
//! | magic          | 4        | `b"RFB1"`                                     |
//! | file count     | u32      |                                               |
//! | per file:      |          |                                               |
//! | - path length  | u16      |                                               |
//! | - path         | bytes    | UTF-8, `/` separators, no leading `/`, no `.`/`..` parts |
//! | - method       | u8       | 0 = stored, 1 = raw deflate (RFC 1951)        |
//! | - raw length   | u32      | size after decoding                           |
//! | - stored length| u32      | size in the archive                           |
//! | data           | bytes    | all blobs, in index order, no gaps            |
//!
//! A signed archive has a 72 byte trailer after the data (see [`sign`]):
//! an app that embeds a public key loads it with [`Bundle::from_signed_rfb`].

pub use rf_image::deflate;
pub mod ed25519;
pub mod sha512;
pub mod sign;

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

/// One embedded file in a generated table: (path, method, raw_len, data).
pub type Entry = (&'static str, u8, u32, &'static [u8]);
/// The data is stored as is.
pub const STORED: u8 = 0;
/// The data is raw deflate (RFC 1951), no zlib header.
pub const DEFLATE: u8 = 1;
/// Files smaller than this are stored by default.
pub const MIN_COMPRESS_SIZE: usize = 4096;

const MAGIC: &[u8; 4] = b"RFB1";

/// Read-only set of files, sorted by path, found by binary search.
pub struct Bundle {
    index: Index,
}

enum Index {
    Table(Cow<'static, [Entry]>),
    Archive {
        buf: Cow<'static, [u8]>,
        recs: Vec<Rec>,
    },
}

/// One file in an archive, as ranges into the buffer.
#[derive(Clone, Copy)]
struct Rec {
    path: usize,
    path_len: usize,
    method: u8,
    raw_len: u32,
    data: usize,
    data_len: usize,
}

impl Bundle {
    /// Use a generated table. The data is not copied; the index is copied
    /// only when it is not sorted. For a repeated path the first one wins.
    pub fn new(table: &'static [Entry]) -> Bundle {
        let sorted = table.windows(2).all(|w| w[0].0 < w[1].0);
        let table = if sorted {
            Cow::Borrowed(table)
        } else {
            let mut v = table.to_vec();
            v.sort_by(|a, b| a.0.cmp(b.0));
            v.dedup_by(|b, a| a.0 == b.0);
            Cow::Owned(v)
        };
        Bundle {
            index: Index::Table(table),
        }
    }

    /// Use an owned `.rfb` archive.
    pub fn from_rfb(bytes: Vec<u8>) -> Result<Bundle, String> {
        Self::archive(Cow::Owned(bytes))
    }

    /// Use a static `.rfb` archive (for example from `include_bytes!`).
    pub fn from_static_rfb(bytes: &'static [u8]) -> Result<Bundle, String> {
        Self::archive(Cow::Borrowed(bytes))
    }

    /// Use an owned `.rfb` archive only when it is signed with the secret
    /// key of `public` (made by `rf-bundle sign`). Nothing of the file is
    /// parsed before the signature is checked.
    pub fn from_signed_rfb(bytes: Vec<u8>, public: &sign::PublicKey) -> Result<Bundle, String> {
        sign::verify_rfb(&bytes, public)?;
        Self::archive(Cow::Owned(bytes))
    }

    fn archive(buf: Cow<'static, [u8]>) -> Result<Bundle, String> {
        let recs = parse(&buf)?;
        Ok(Bundle {
            index: Index::Archive { buf, recs },
        })
    }

    /// File `i`: (path, method, raw length, stored data).
    fn item(&self, i: usize) -> (&str, u8, u32, &[u8]) {
        match &self.index {
            Index::Table(t) => t[i],
            Index::Archive { buf, recs } => rec_item(buf, &recs[i]),
        }
    }

    fn find(&self, path: &str) -> Option<usize> {
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.item(mid).0.cmp(path) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    /// The contents of `path`: borrowed when stored, owned after inflating.
    /// `None` when the file is missing or its data is broken.
    pub fn get(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        let (_, method, raw_len, data) = self.item(self.find(path)?);
        decode(method, raw_len, data).ok()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.find(path).is_some()
    }

    /// All paths, sorted.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.entries().map(|e| e.0)
    }

    /// All files, sorted: (path, method, raw length, stored length).
    pub fn entries(&self) -> impl Iterator<Item = (&str, u8, u32, usize)> {
        (0..self.len()).map(|i| {
            let (path, method, raw_len, data) = self.item(i);
            (path, method, raw_len, data.len())
        })
    }

    pub fn len(&self) -> usize {
        match &self.index {
            Index::Table(t) => t.len(),
            Index::Archive { recs, .. } => recs.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Total bytes of data as stored.
    pub fn stored_size(&self) -> usize {
        self.entries().map(|e| e.3).sum()
    }

    /// Total bytes of data after decoding.
    pub fn raw_size(&self) -> usize {
        self.entries().map(|e| e.2 as usize).sum()
    }
}

fn rec_item<'a>(buf: &'a [u8], r: &Rec) -> (&'a str, u8, u32, &'a [u8]) {
    // The path was checked to be UTF-8 by `parse`.
    let path = std::str::from_utf8(&buf[r.path..r.path + r.path_len]).unwrap_or("");
    (path, r.method, r.raw_len, &buf[r.data..r.data + r.data_len])
}

/// Decode one file's data.
fn decode(method: u8, raw_len: u32, data: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    let raw = raw_len as usize;
    match method {
        STORED => Ok(Cow::Borrowed(data)),
        DEFLATE => {
            let out = rf_image::inflate::deflate(data, raw, raw).map_err(|e| e.to_string())?;
            if out.len() != raw {
                return Err(format!("inflated to {} bytes, expected {raw}", out.len()));
            }
            Ok(Cow::Owned(out))
        }
        m => Err(format!("unknown method {m}")),
    }
}

/// Check a path in an archive: not empty, no leading `/`, no backslash,
/// no empty, `.` or `..` parts.
fn check_path(path: &str) -> Result<(), String> {
    if path.contains('\\') || path.contains('\0') {
        return Err(format!("bad character in path {path:?}"));
    }
    if path
        .split('/')
        .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(format!("bad path {path:?}"));
    }
    Ok(())
}

/// Little-endian reader with bounds checks.
struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize, what: &str) -> Result<&'a [u8], String> {
        let s = self
            .b
            .get(self.pos..self.pos.saturating_add(n))
            .ok_or_else(|| format!("truncated archive (in {what})"))?;
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self, what: &str) -> Result<u8, String> {
        Ok(self.take(1, what)?[0])
    }

    fn u16(&mut self, what: &str) -> Result<u16, String> {
        let s = self.take(2, what)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    fn u32(&mut self, what: &str) -> Result<u32, String> {
        let s = self.take(4, what)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
}

/// Parse and check an archive index. Records come back sorted by path.
fn parse(bytes: &[u8]) -> Result<Vec<Rec>, String> {
    // the trailer of a signed archive is not part of the data
    let bytes = sign::split_signature(bytes).0;
    if bytes.get(..4) != Some(MAGIC) {
        return Err("not an .rfb archive (bad magic)".into());
    }
    let mut r = Reader { b: bytes, pos: 4 };
    let count = r.u32("file count")? as usize;
    // Each index record takes at least 12 bytes.
    if count > (bytes.len() - r.pos) / 12 {
        return Err(format!("file count {count} does not fit in the archive"));
    }
    let mut recs = Vec::with_capacity(count);
    for i in 0..count {
        let path_len = r.u16("path length")? as usize;
        let path_start = r.pos;
        let path = r.take(path_len, "path")?;
        let path = std::str::from_utf8(path).map_err(|_| format!("file {i}: path is not UTF-8"))?;
        check_path(path).map_err(|e| format!("file {i}: {e}"))?;
        let method = r.u8("method")?;
        let raw_len = r.u32("raw length")?;
        let data_len = r.u32("stored length")? as usize;
        match method {
            STORED if raw_len as usize != data_len => {
                return Err(format!(
                    "{path}: stored file has raw length {raw_len} but stored length {data_len}"
                ));
            }
            STORED | DEFLATE => {}
            m => return Err(format!("{path}: unknown method {m}")),
        }
        recs.push(Rec {
            path: path_start,
            path_len,
            method,
            raw_len,
            data: 0,
            data_len,
        });
    }
    let mut off = r.pos;
    for rec in &mut recs {
        rec.data = off;
        off = off.saturating_add(rec.data_len);
    }
    if off > bytes.len() {
        return Err(format!(
            "truncated archive: data needs {off} bytes, have {}",
            bytes.len()
        ));
    }
    if off < bytes.len() {
        return Err(format!(
            "{} unexpected bytes at the end of the archive",
            bytes.len() - off
        ));
    }
    let key = |r: &Rec| &bytes[r.path..r.path + r.path_len];
    if !recs.windows(2).all(|w| key(&w[0]) < key(&w[1])) {
        recs.sort_by(|a, b| key(a).cmp(key(b)));
        if let Some(w) = recs.windows(2).find(|w| key(&w[0]) == key(&w[1])) {
            return Err(format!(
                "duplicate path {:?}",
                String::from_utf8_lossy(key(&w[0]))
            ));
        }
    }
    Ok(recs)
}

/// Read every file of an archive, decoded, sorted by path.
pub fn read_rfb(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    parse(bytes)?
        .iter()
        .map(|r| {
            let (path, method, raw_len, data) = rec_item(bytes, r);
            let data = decode(method, raw_len, data).map_err(|e| format!("{path}: {e}"))?;
            Ok((path.to_string(), data.into_owned()))
        })
        .collect()
}

/// Compress `data` when asked, big enough and it saves at least 10%.
fn pack(data: &[u8], compress: bool, min_size: usize) -> (u8, Cow<'_, [u8]>) {
    if compress && data.len() >= min_size.max(1) {
        let c = deflate::compress(data);
        if c.len() * 10 < data.len() * 9 {
            return (DEFLATE, Cow::Owned(c));
        }
    }
    (STORED, Cow::Borrowed(data))
}

/// Build a `.rfb` archive. Files may come in any order.
///
/// Panics on a bad or repeated path, a path over 65535 bytes or a file over
/// 4 GiB ([`collect`] never gives those).
pub fn write_rfb(files: &[(String, Vec<u8>)], compress: bool) -> Vec<u8> {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (i, (path, raw)) in sorted.iter().enumerate() {
        if let Err(e) = check_path(path) {
            panic!("rf-bundle: {e}");
        }
        assert!(
            path.len() <= u16::MAX as usize,
            "rf-bundle: path too long: {path}"
        );
        assert!(
            raw.len() <= u32::MAX as usize,
            "rf-bundle: {path} is too big"
        );
        assert!(
            i == 0 || sorted[i - 1].0 != *path,
            "rf-bundle: duplicate path {path:?}"
        );
    }
    let packed: Vec<_> = sorted
        .iter()
        .map(|(_, d)| pack(d, compress, MIN_COMPRESS_SIZE))
        .collect();
    let index: usize = sorted.iter().map(|(p, _)| 11 + p.len()).sum();
    let data: usize = packed.iter().map(|(_, d)| d.len()).sum();
    let mut out = Vec::with_capacity(8 + index + data);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(
        &u32::try_from(files.len())
            .expect("rf-bundle: too many files")
            .to_le_bytes(),
    );
    for ((path, raw), (method, data)) in sorted.iter().zip(&packed) {
        out.extend_from_slice(&(path.len() as u16).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.push(*method);
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    }
    for (_, data) in &packed {
        out.extend_from_slice(data);
    }
    out
}

/// A C source file that holds a `.rfb` archive:
/// `const unsigned char <symbol>[] = {...};` and
/// `const unsigned long <symbol>_size = N;`. `symbol` must be a C name.
pub fn write_c(files: &[(String, Vec<u8>)], symbol: &str, compress: bool) -> String {
    let bytes = write_rfb(files, compress);
    let mut s = String::with_capacity(bytes.len() * 5 + 200);
    s.push_str("/* @generated by rf-bundle: an .rfb archive for rfSetAssetBundle. */\n");
    let _ = writeln!(s, "const unsigned char {symbol}[] = {{");
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for line in bytes.chunks(16) {
        for &b in line {
            s.push_str("0x");
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 15) as usize] as char);
            s.push(',');
        }
        s.push('\n');
    }
    let _ = writeln!(
        s,
        "}};\nconst unsigned long {symbol}_size = {};",
        bytes.len()
    );
    s
}

/// Files and folders found under a root.
struct Walk {
    /// (relative path with `/`, full path), sorted.
    files: Vec<(String, PathBuf)>,
    /// Every folder, the root first.
    dirs: Vec<PathBuf>,
}

/// Walk `root`. Hidden names (starting with `.`) are skipped. Symlinks are
/// followed, but each real folder is visited once, so loops end.
fn walk(root: &Path) -> io::Result<Walk> {
    let mut w = Walk {
        files: Vec::new(),
        dirs: Vec::new(),
    };
    let mut seen = HashSet::new();
    walk_dir(root, "", &mut w, &mut seen)?;
    w.files.sort();
    Ok(w)
}

fn walk_dir(dir: &Path, prefix: &str, w: &mut Walk, seen: &mut HashSet<PathBuf>) -> io::Result<()> {
    if !seen.insert(std::fs::canonicalize(dir)?) {
        return Ok(());
    }
    w.dirs.push(dir.to_path_buf());
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let path = entry.path();
        let bad = |what| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{what}: {}", path.display()),
            )
        };
        let name = name.to_str().ok_or_else(|| bad("file name is not UTF-8"))?;
        if name.starts_with('.') {
            continue;
        }
        if name.contains('\\') {
            return Err(bad("file name has a backslash"));
        }
        let rel = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let meta = std::fs::metadata(&path)?;
        if meta.is_dir() {
            walk_dir(&path, &rel, w, seen)?;
        } else if meta.is_file() {
            w.files.push((rel, path));
        }
    }
    Ok(())
}

/// Read all files under `dir`: relative paths with `/`, sorted. Hidden
/// files and folders are skipped; symlinks are followed without loops.
pub fn collect(dir: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    walk(dir)?
        .files
        .into_iter()
        .map(|(rel, path)| Ok((rel, std::fs::read(path)?)))
        .collect()
}

/// The folder of a bundle where script artifacts made ahead of time are
/// (the engine's `renderfi::SCRIPT_CACHE_FOLDER`).
pub const SCRIPT_CACHE_FOLDER: &str = "rf-script-cache";

/// Build the script sections of the markup in `dir` ahead of time and add
/// the artifacts to `files` under [`SCRIPT_CACHE_FOLDER`]. `command` is a
/// program of the app with its first arguments: it is run with `dir` and a
/// new empty folder as the last two arguments, and writes one `KEY.rfsc`
/// file per section into that folder. The app does this with
/// `rfCompileScripts` (C) or `Ui::compile_scripts_ahead` (Rust), with its
/// script hosts registered: `rf_as_host --compile-scripts` is the
/// AngelScript host's. Returns how many artifacts were added. Err: the
/// command could not run or failed (its output says why).
pub fn add_compiled_scripts(files: &mut Vec<(String, Vec<u8>)>, dir: &Path, command: &[String]) -> Result<usize, String> {
    let (program, args) = command.split_first().ok_or("--compile-scripts needs a command")?;
    let out = std::env::temp_dir().join(format!("rf-bundle-scripts-{}-{}", std::process::id(), files.len()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let status = std::process::Command::new(program).args(args).arg(dir).arg(&out).status().map_err(|e| format!("{program}: {e}"))?;
    let result = if status.success() {
        let mut added = 0;
        let mut names: Vec<_> = std::fs::read_dir(&out).map_err(|e| format!("{}: {e}", out.display()))?.flatten().map(|e| e.path()).collect();
        names.sort();
        for path in names.into_iter().filter(|p| p.extension().is_some_and(|x| x == "rfsc")) {
            let name = format!("{SCRIPT_CACHE_FOLDER}/{}", path.file_name().unwrap_or_default().to_string_lossy());
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            files.retain(|(p, _)| *p != name);
            files.push((name, bytes));
            added += 1;
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(added)
    } else {
        Err(format!("{program} failed ({status}): the scripts did not build"))
    };
    let _ = std::fs::remove_dir_all(&out);
    result
}

/// Embed `dir` from `build.rs` with compression on. See [`Embed`].
pub fn embed(dir: impl AsRef<Path>, out_file: &str) -> io::Result<()> {
    Embed::new(dir).write(out_file)
}

/// Builder for [`embed`]:
/// `Embed::new("ui").compress(true).min_compress_size(4096).symbol("ASSETS").write("assets.rs")`.
pub struct Embed {
    dir: PathBuf,
    compress: bool,
    min_compress_size: usize,
    symbol: String,
}

impl Embed {
    /// `dir` is relative to `CARGO_MANIFEST_DIR`, or absolute.
    pub fn new(dir: impl AsRef<Path>) -> Embed {
        Embed {
            dir: dir.as_ref().to_path_buf(),
            compress: true,
            min_compress_size: MIN_COMPRESS_SIZE,
            symbol: "ASSETS".into(),
        }
    }

    pub fn compress(mut self, on: bool) -> Embed {
        self.compress = on;
        self
    }

    /// Files smaller than this are stored.
    pub fn min_compress_size(mut self, bytes: usize) -> Embed {
        self.min_compress_size = bytes;
        self
    }

    /// Name of the generated static (default `ASSETS`).
    pub fn symbol(mut self, name: &str) -> Embed {
        self.symbol = name.into();
        self
    }

    /// Write `$OUT_DIR/<out_file>` with the table and tell Cargo to rerun
    /// when any file or folder changes. Compressed files go to
    /// `$OUT_DIR/rf-bundle/`. Files are only rewritten when they change.
    pub fn write(&self, out_file: &str) -> io::Result<()> {
        let err = |msg: String| io::Error::other(format!("rf-bundle: {msg}"));
        let out_dir = PathBuf::from(
            std::env::var_os("OUT_DIR")
                .ok_or_else(|| err("OUT_DIR is not set (call this from build.rs)".into()))?,
        );
        let base = std::env::var_os("CARGO_MANIFEST_DIR")
            .map(PathBuf::from)
            .unwrap_or_default();
        let dir = std::path::absolute(base.join(&self.dir))?;
        let w = walk(&dir)?;
        for d in &w.dirs {
            println!("cargo:rerun-if-changed={}", d.display());
        }

        let blob_dir = out_dir.join("rf-bundle");
        let mut blobs = HashSet::new();
        let mut src = format!(
            "// @generated by rf-bundle\npub static {}: &[(&str, u8, u32, &[u8])] = &[\n",
            self.symbol
        );
        for (rel, path) in &w.files {
            println!("cargo:rerun-if-changed={}", path.display());
            let data = std::fs::read(path)?;
            let raw_len =
                u32::try_from(data.len()).map_err(|_| err(format!("{rel} is too big")))?;
            let (method, packed) = pack(&data, self.compress, self.min_compress_size);
            let include = if method == DEFLATE {
                let name = format!("{:016x}.deflate", fnv1a(rel.as_bytes()));
                if !blobs.insert(name.clone()) {
                    return Err(err(format!("hash clash for {rel}")));
                }
                std::fs::create_dir_all(&blob_dir)?;
                let blob = blob_dir.join(name);
                write_if_changed(&blob, &packed)?;
                blob
            } else {
                path.clone()
            };
            let include = include
                .to_str()
                .ok_or_else(|| err(format!("path is not UTF-8: {}", include.display())))?;
            let _ = writeln!(
                src,
                "    ({rel:?}, {method}, {raw_len}, include_bytes!({include:?})),"
            );
        }
        src.push_str("];\n");

        // Remove blobs of files that are gone or no longer compressed.
        if let Ok(entries) = std::fs::read_dir(&blob_dir) {
            for e in entries.flatten() {
                let name = e.file_name();
                if name
                    .to_str()
                    .is_some_and(|n| n.ends_with(".deflate") && !blobs.contains(n))
                {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        write_if_changed(&out_dir.join(out_file), src.as_bytes())
    }
}

/// 64-bit FNV-1a hash.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// Write a file only when its contents differ, so Cargo does not rebuild.
fn write_if_changed(path: &Path, data: &[u8]) -> io::Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == data) {
        return Ok(());
    }
    std::fs::write(path, data)
}

#[cfg(test)]
mod tests;
