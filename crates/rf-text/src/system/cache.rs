//! The on-disk cache of the font index.
//!
//! One small binary file, little endian:
//!
//! ```text
//! header   magic "RFFONTS\0", version u32, file count u32, face count u32,
//!          range count u32, string bytes u32
//! files    path (offset u32, length u32 in the strings), size u64,
//!          mtime seconds i64, mtime nanos u32, first face u32, face count u32
//! faces    index u32, family (offset u32, length u32), weight u16, bits u16,
//!          coverage (first range u32, range count u32)
//! ranges   first code point u32, last code point u32
//! strings  paths and family names
//! hash     u64 over all bytes before it
//! ```
//!
//! Files are sorted by path. Faces follow the file order. A file that fails
//! any check is not used at all.

use super::face::{COLOR, ITALIC, MONOSPACE, WIDTH_SHIFT};
use super::{FaceInfo, FileRec};
use std::path::Path;

const MAGIC: &[u8; 8] = b"RFFONTS\0";
const VERSION: u32 = 1;
const HEADER: usize = 28;
const FILE_REC: usize = 36;
const FACE_REC: usize = 24;

/// A cache file that passed all checks. Records are decoded when asked for.
pub(crate) struct Cached {
    buf: Vec<u8>,
    files: usize,
    faces_at: usize,
    strings_at: usize,
    pub ranges: Vec<(u32, u32)>,
}

pub(crate) struct CachedFile<'a> {
    pub path: &'a [u8],
    pub size: u64,
    pub mtime: (i64, u32),
    pub first_face: u32,
    pub face_count: u32,
}

pub(crate) struct CachedFace<'a> {
    pub index: u32,
    pub family: &'a str,
    pub weight: u16,
    pub bits: u16,
    pub cov: (u32, u32),
}

#[inline]
fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
#[inline]
fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
#[inline]
fn le64(b: &[u8], o: usize) -> u64 {
    le32(b, o) as u64 | (le32(b, o + 4) as u64) << 32
}

/// A fast hash, eight bytes per step. It finds damaged files; it is not
/// meant to stop someone who forges one (all offsets are checked as well).
fn hash(bytes: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let (words, tail) = bytes.as_chunks::<8>();
    let mut h = bytes.len() as u64;
    for w in words {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*w)).wrapping_mul(K);
    }
    for &b in tail {
        h = (h.rotate_left(5) ^ b as u64).wrapping_mul(K);
    }
    h
}

impl Cached {
    /// Read and check a cache file. `None` when it is missing or not sound.
    pub fn read(path: &Path) -> Option<Cached> {
        Cached::decode(std::fs::read(path).ok()?)
    }

    fn decode(buf: Vec<u8>) -> Option<Cached> {
        if buf.len() < HEADER + 8 || &buf[..8] != MAGIC || le32(&buf, 8) != VERSION {
            return None;
        }
        let [files, faces, ranges, strings] = [12, 16, 20, 24].map(|o| le32(&buf, o) as usize);
        let faces_at = HEADER.checked_add(files.checked_mul(FILE_REC)?)?;
        let ranges_at = faces_at.checked_add(faces.checked_mul(FACE_REC)?)?;
        let strings_at = ranges_at.checked_add(ranges.checked_mul(8)?)?;
        let end = strings_at.checked_add(strings)?;
        if end.checked_add(8)? != buf.len() || hash(&buf[..end]) != le64(&buf, end) {
            return None;
        }
        // Every reference must stay inside its section.
        let string = |o: usize| buf[strings_at..end].get(le32(&buf, o) as usize..)?.get(..le32(&buf, o + 4) as usize);
        for i in 0..files {
            let r = HEADER + i * FILE_REC;
            string(r)?;
            if le32(&buf, r + 28) as u64 + le32(&buf, r + 32) as u64 > faces as u64 {
                return None;
            }
        }
        for i in 0..faces {
            let r = faces_at + i * FACE_REC;
            std::str::from_utf8(string(r + 4)?).ok()?;
            if le32(&buf, r + 16) as u64 + le32(&buf, r + 20) as u64 > ranges as u64 {
                return None;
            }
        }
        let ranges = buf[ranges_at..strings_at].as_chunks::<8>().0.iter().map(|c| (le32(c, 0), le32(c, 4))).collect();
        Some(Cached { buf, files, faces_at, strings_at, ranges })
    }

    pub fn file_count(&self) -> usize {
        self.files
    }

    fn string(&self, o: usize) -> &[u8] {
        let start = self.strings_at + le32(&self.buf, o) as usize;
        &self.buf[start..start + le32(&self.buf, o + 4) as usize]
    }

    pub fn file(&self, i: usize) -> CachedFile<'_> {
        let (b, r) = (&self.buf, HEADER + i * FILE_REC);
        CachedFile {
            path: self.string(r),
            size: le64(b, r + 8),
            mtime: (le64(b, r + 16) as i64, le32(b, r + 24)),
            first_face: le32(b, r + 28),
            face_count: le32(b, r + 32),
        }
    }

    pub fn face(&self, i: usize) -> CachedFace<'_> {
        let (b, r) = (&self.buf, self.faces_at + i * FACE_REC);
        CachedFace {
            index: le32(b, r),
            family: std::str::from_utf8(self.string(r + 4)).unwrap_or_default(),
            weight: le16(b, r + 12),
            bits: le16(b, r + 14),
            cov: (le32(b, r + 16), le32(b, r + 20)),
        }
    }
}

/// The flag bits of a face, as stored in the cache.
pub(crate) fn bits_of(f: &FaceInfo) -> u16 {
    (f.italic as u16 * ITALIC)
        | (f.monospace as u16 * MONOSPACE)
        | (f.color as u16 * COLOR)
        | ((f.width as u16) << WIDTH_SHIFT)
}

/// Write the cache file: a temp file in the same folder, then a rename, so
/// a reader never sees half a file. Missing folders are made.
pub(crate) fn write(path: &Path, files: &[FileRec], faces: &[FaceInfo], ranges: &[(u32, u32)]) -> std::io::Result<()> {
    let mut strings: Vec<u8> = Vec::new();
    let mut out: Vec<u8> = Vec::with_capacity(HEADER + files.len() * 100 + faces.len() * FACE_REC + ranges.len() * 8);
    let put32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(MAGIC);
    for v in [VERSION, files.len() as u32, faces.len() as u32, ranges.len() as u32, 0] {
        put32(&mut out, v);
    }
    for f in files {
        let p = f.path.as_os_str().as_encoded_bytes();
        put32(&mut out, strings.len() as u32);
        put32(&mut out, p.len() as u32);
        strings.extend_from_slice(p);
        out.extend_from_slice(&f.size.to_le_bytes());
        out.extend_from_slice(&f.mtime.0.to_le_bytes());
        put32(&mut out, f.mtime.1);
        put32(&mut out, f.first_face);
        put32(&mut out, f.face_count);
    }
    // Faces that follow each other often have the same family: store it once.
    let mut last: (&str, u32) = ("", 0);
    for f in faces {
        if f.family != last.0 {
            last = (&f.family, strings.len() as u32);
            strings.extend_from_slice(f.family.as_bytes());
        }
        put32(&mut out, f.index);
        put32(&mut out, last.1);
        put32(&mut out, f.family.len() as u32);
        out.extend_from_slice(&f.weight.to_le_bytes());
        out.extend_from_slice(&bits_of(f).to_le_bytes());
        put32(&mut out, f.coverage.start);
        put32(&mut out, f.coverage.len);
    }
    for &(a, b) in ranges {
        put32(&mut out, a);
        put32(&mut out, b);
    }
    out[24..28].copy_from_slice(&(strings.len() as u32).to_le_bytes());
    out.extend_from_slice(&strings);
    let h = hash(&out);
    out.extend_from_slice(&h.to_le_bytes());

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    let done = std::fs::write(&tmp, &out).and_then(|_| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}
