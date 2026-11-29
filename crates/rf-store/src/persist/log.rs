//! The built-in backend: an append log and a snapshot in one folder.
//!
//! - `store.snap`: all records at one moment (the snapshot).
//! - `store.log`: the transactions committed after it, one frame each
//!   (see `codec.rs`: length, CRC-32, payload).
//!
//! Both start with a 16 byte header: `RFSTORE1`, a format version and a
//! generation number. A log belongs to the snapshot of the same generation.
//!
//! Crash safety:
//! - A transaction is one frame, written with one `write` at the end of
//!   the log. A crash can leave the last frame cut off or half written;
//!   opening reads frames up to the first one whose length or CRC is
//!   wrong, and cuts the log there. So the store comes back as it was
//!   after some transaction, never in the middle of one.
//! - Frames are made durable with fsync when the saving thread has nothing
//!   else to do (group commit), and on `Store::flush`.
//! - Compaction writes the new snapshot to `store.snap.tmp`, syncs it,
//!   renames it over `store.snap` (an atomic step), then starts an empty
//!   log of the new generation the same way. A crash between the two
//!   leaves a new snapshot with an old log; the old log's generation is
//!   older, so it is skipped (everything in it is in the snapshot).

use super::{Backend, SaveOp};
use crate::codec::{decode_ops, frame, read_frames};
use crate::store::Writer;
use crate::StoreError;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"RFSTORE1";
const VERSION: u32 = 1;
const HEADER: usize = 16;
/// Records per frame in a snapshot.
const SNAP_FRAME: usize = 1024;
/// The log is compacted when it is bigger than this and than twice the snapshot.
const COMPACT_AFTER: u64 = 4 << 20;

fn io(what: &str, path: &Path, e: std::io::Error) -> StoreError {
    StoreError::Io(format!("{what} {}: {e}", path.display()))
}

/// An append log and a snapshot in a folder (made if missing).
pub struct LogBackend {
    dir: PathBuf,
    log: Option<File>,
    generation: u32,
    log_bytes: u64,
    snap_bytes: u64,
}

fn header(generation: u32) -> [u8; HEADER] {
    let mut h = [0u8; HEADER];
    h[..8].copy_from_slice(MAGIC);
    h[8..12].copy_from_slice(&VERSION.to_le_bytes());
    h[12..16].copy_from_slice(&generation.to_le_bytes());
    h
}

/// The generation of a file's header, or None when it is not ours.
fn generation_of(data: &[u8]) -> Option<u32> {
    (data.len() >= HEADER && &data[..8] == MAGIC && data[8..12] == VERSION.to_le_bytes()).then(|| u32::from_le_bytes(data[12..16].try_into().expect("4 bytes")))
}

/// Make a rename durable: sync the folder (Unix; Windows has no such call).
fn sync_dir(dir: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    File::open(dir).and_then(|d| d.sync_all()).map_err(|e| io("sync", dir, e))?;
    let _ = dir;
    Ok(())
}

/// Write a file whole, safely: a temporary file, synced, renamed over it.
fn write_atomic(dir: &Path, name: &str, data: &[&[u8]]) -> Result<(), StoreError> {
    let tmp = dir.join(format!("{name}.tmp"));
    let path = dir.join(name);
    {
        // (closed before the rename)
        let mut f = File::create(&tmp).map_err(|e| io("create", &tmp, e))?;
        for d in data {
            f.write_all(d).map_err(|e| io("write", &tmp, e))?;
        }
        f.sync_all().map_err(|e| io("sync", &tmp, e))?;
    }
    std::fs::rename(&tmp, &path).map_err(|e| io("rename", &tmp, e))?;
    sync_dir(dir)
}

impl LogBackend {
    /// A backend that saves into `dir`. Nothing is read or written before
    /// the store attaches it.
    pub fn new(dir: impl Into<PathBuf>) -> LogBackend {
        LogBackend { dir: dir.into(), log: None, generation: 0, log_bytes: 0, snap_bytes: 0 }
    }

    fn snap_path(&self) -> PathBuf {
        self.dir.join("store.snap")
    }

    fn log_path(&self) -> PathBuf {
        self.dir.join("store.log")
    }

    /// Start an empty log of this generation and open it for appending.
    fn new_log(&mut self, generation: u32) -> Result<(), StoreError> {
        self.log = None;
        write_atomic(&self.dir, "store.log", &[&header(generation)])?;
        self.open_log(HEADER as u64)
    }

    fn open_log(&mut self, len: u64) -> Result<(), StoreError> {
        let path = self.log_path();
        let mut f = OpenOptions::new().read(true).write(true).open(&path).map_err(|e| io("open", &path, e))?;
        f.seek(SeekFrom::Start(len)).map_err(|e| io("seek", &path, e))?;
        self.log = Some(f);
        self.log_bytes = len;
        Ok(())
    }
}

impl Backend for LogBackend {
    fn load(&mut self, out: &mut dyn FnMut(SaveOp), _later: &Writer) -> Result<(), StoreError> {
        std::fs::create_dir_all(&self.dir).map_err(|e| io("create", &self.dir, e))?;
        for tmp in ["store.snap.tmp", "store.log.tmp"] {
            let _ = std::fs::remove_file(self.dir.join(tmp));
        }
        // the snapshot: written whole, so it must read whole
        let snap = self.snap_path();
        self.generation = 0;
        if let Ok(mut f) = File::open(&snap) {
            let mut data = Vec::new();
            f.read_to_end(&mut data).map_err(|e| io("read", &snap, e))?;
            self.generation = generation_of(&data).ok_or_else(|| StoreError::Corrupt(format!("{} is not a store snapshot", snap.display())))?;
            let mut err = Ok(());
            let whole = read_frames(&data[HEADER..], &mut |p| {
                if err.is_ok() {
                    err = decode_ops(p, out);
                }
            });
            err?;
            if HEADER + whole != data.len() {
                return Err(StoreError::Corrupt(format!("{} is damaged", snap.display())));
            }
            self.snap_bytes = data.len() as u64;
        }
        // the log: read the whole frames of this generation, cut the rest
        let log = self.log_path();
        let data = match File::open(&log) {
            Ok(mut f) => {
                let mut d = Vec::new();
                f.read_to_end(&mut d).map_err(|e| io("read", &log, e))?;
                Some(d)
            }
            Err(_) => None,
        };
        match data.as_deref().map(|d| (d, generation_of(d))) {
            Some((d, Some(g))) if g == self.generation => {
                let mut err = Ok(());
                let whole = read_frames(&d[HEADER..], &mut |p| {
                    if err.is_ok() {
                        err = decode_ops(p, out);
                    }
                });
                err?;
                let end = (HEADER + whole) as u64;
                if end != d.len() as u64 {
                    // a frame cut by a crash: drop it
                    let f = OpenOptions::new().write(true).open(&log).map_err(|e| io("open", &log, e))?;
                    f.set_len(end).map_err(|e| io("truncate", &log, e))?;
                    f.sync_all().map_err(|e| io("sync", &log, e))?;
                }
                self.open_log(end)?;
            }
            // no log, a log of an older generation (all in the snapshot),
            // or a header cut by a crash while the log was made
            _ => self.new_log(self.generation)?,
        }
        Ok(())
    }

    fn save(&mut self, ops: &[SaveOp]) -> Result<(), StoreError> {
        let path = self.log_path();
        let f = self.log.as_mut().ok_or_else(|| StoreError::Io("the log is not open".into()))?;
        let data = frame(ops);
        if let Err(e) = f.write_all(&data) {
            // leave no half frame behind
            let _ = f.set_len(self.log_bytes);
            let _ = f.seek(SeekFrom::Start(self.log_bytes));
            return Err(io("write", &path, e));
        }
        self.log_bytes += data.len() as u64;
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        let path = self.log_path();
        match &self.log {
            Some(f) => f.sync_data().map_err(|e| io("sync", &path, e)),
            None => Ok(()),
        }
    }

    fn compact(&mut self, all: &[SaveOp]) -> Result<(), StoreError> {
        // the log first: what is in it must be on disk before the
        // snapshot that replaces it
        self.sync()?;
        let next = self.generation.wrapping_add(1);
        let frames: Vec<Vec<u8>> = all.chunks(SNAP_FRAME).map(frame).collect();
        let h = header(next);
        let mut parts: Vec<&[u8]> = vec![&h];
        parts.extend(frames.iter().map(Vec::as_slice));
        write_atomic(&self.dir, "store.snap", &parts)?;
        self.snap_bytes = parts.iter().map(|p| p.len() as u64).sum();
        self.generation = next;
        self.new_log(next)
    }

    fn wants_compaction(&self) -> bool {
        self.log_bytes > COMPACT_AFTER && self.log_bytes > 2 * self.snap_bytes
    }
}
