//! A compact binary file of a [`Capture`]. All numbers are little endian.
//!
//! ```text
//! "RFTRACE1"
//! u32 name count,    then per name:   u32 length, UTF-8 bytes
//! u32 thread count,  then per thread: name, u8 kind, u32 row count,
//!                    then per row:    u32 zone count, zones (u64 start, u64 end, u32 name)
//! u32 frame thread + 1 (0: none)
//! u32 frame count,   then frames (u64 index, u64 start, u64 end)
//! u32 counter count, then per track:  u32 name, u32 sample count, samples (u64 time, f64 value)
//! u32 event count,   then events (u64 time, u32 thread, u32 name, f64 value)
//! u64 lost
//! u32 work count,    then work (u64 frame, u32 thread, u64 start, u64 end)
//! ```
//!
//! Files written before the work section existed end after `lost`; they
//! load with no work.

use crate::buffer::LaneKind;
use crate::collect::{Capture, Event, Frame, FrameWork, Thread, Track, ZoneRec};
use std::collections::VecDeque;
use std::io;

const MAGIC: &[u8; 8] = b"RFTRACE1";

struct Reader<'a> {
    bytes: &'a [u8],
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("not a trace capture: {what}"))
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.bytes.len() < n {
            return Err(bad("the file ends too early"));
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8 bytes")))
    }
    fn f64(&mut self) -> io::Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }
    /// A count of items that are at least `item` bytes each: checked
    /// against what is left, so a broken file cannot ask for huge memory.
    fn count(&mut self, item: usize) -> io::Result<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(item) > self.bytes.len() {
            return Err(bad("a count is larger than the file"));
        }
        Ok(n)
    }
    fn string(&mut self) -> io::Result<String> {
        let n = self.count(1)?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| bad("a name is not UTF-8"))
    }
}

fn put_u32(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u32).to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

impl Capture {
    /// The capture as a binary file (see the module text for the layout).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.zone_count() * 20);
        out.extend_from_slice(MAGIC);
        put_u32(&mut out, self.names.len());
        for name in &self.names {
            put_str(&mut out, name);
        }
        put_u32(&mut out, self.threads.len());
        for t in &self.threads {
            put_str(&mut out, &t.name);
            out.push(t.kind.to_u8());
            put_u32(&mut out, t.rows.len());
            for row in &t.rows {
                put_u32(&mut out, row.len());
                for z in row {
                    put_u64(&mut out, z.start);
                    put_u64(&mut out, z.end);
                    put_u32(&mut out, z.name as usize);
                }
            }
        }
        put_u32(&mut out, self.frame_thread.map_or(0, |t| t as usize + 1));
        put_u32(&mut out, self.frames.len());
        for f in &self.frames {
            put_u64(&mut out, f.index);
            put_u64(&mut out, f.start);
            put_u64(&mut out, f.end);
        }
        put_u32(&mut out, self.counters.len());
        for t in &self.counters {
            put_u32(&mut out, t.name as usize);
            put_u32(&mut out, t.samples.len());
            for &(time, value) in &t.samples {
                put_u64(&mut out, time);
                put_u64(&mut out, value.to_bits());
            }
        }
        put_u32(&mut out, self.events.len());
        for e in &self.events {
            put_u64(&mut out, e.time);
            put_u32(&mut out, e.thread as usize);
            put_u32(&mut out, e.name as usize);
            put_u64(&mut out, e.value.to_bits());
        }
        put_u64(&mut out, self.lost);
        put_u32(&mut out, self.work.len());
        for w in &self.work {
            put_u64(&mut out, w.frame);
            put_u32(&mut out, w.thread as usize);
            put_u64(&mut out, w.start);
            put_u64(&mut out, w.end);
        }
        out
    }

    /// Read a capture made by [`Capture::to_bytes`]. A broken file gives an
    /// error, never a panic.
    pub fn from_bytes(bytes: &[u8]) -> io::Result<Capture> {
        let mut r = Reader { bytes };
        if r.take(8).ok() != Some(MAGIC) {
            return Err(bad("wrong signature"));
        }
        let mut c = Capture::default();
        for _ in 0..r.count(4)? {
            c.names.push(r.string()?);
        }
        for _ in 0..r.count(9)? {
            let mut t = Thread { name: r.string()?, kind: LaneKind::from_u8(r.u8()?), rows: Vec::new() };
            for _ in 0..r.count(4)? {
                let mut row = VecDeque::new();
                for _ in 0..r.count(20)? {
                    let (start, end, name) = (r.u64()?, r.u64()?, r.u32()?);
                    row.push_back(ZoneRec { start, end: end.max(start), name });
                }
                t.rows.push(row);
            }
            c.threads.push(t);
        }
        let threads = c.threads.len() as u32;
        c.frame_thread = r.u32()?.checked_sub(1).filter(|&t| t < threads);
        for _ in 0..r.count(24)? {
            let (index, start, end) = (r.u64()?, r.u64()?, r.u64()?);
            c.frames.push_back(Frame { index, start, end: end.max(start) });
        }
        for _ in 0..r.count(8)? {
            let mut t = Track { name: r.u32()?, samples: VecDeque::new() };
            for _ in 0..r.count(16)? {
                t.samples.push_back((r.u64()?, r.f64()?));
            }
            c.counters.push(t);
        }
        for _ in 0..r.count(24)? {
            let e = Event { time: r.u64()?, thread: r.u32()?, name: r.u32()?, value: r.f64()? };
            if e.thread >= threads {
                return Err(bad("an event names a thread that is not there"));
            }
            c.events.push_back(e);
        }
        c.lost = r.u64()?;
        if !r.bytes.is_empty() {
            for _ in 0..r.count(28)? {
                let w = FrameWork { frame: r.u64()?, thread: r.u32()?, start: r.u64()?, end: r.u64()? };
                if w.thread >= threads {
                    return Err(bad("frame work names a thread that is not there"));
                }
                c.work.push_back(FrameWork { end: w.end.max(w.start), ..w });
            }
        }
        Ok(c)
    }

    /// Write the capture to a file.
    pub fn save(&self, path: impl AsRef<std::path::Path>) -> io::Result<()> {
        std::fs::write(path, self.to_bytes())
    }

    /// Read a capture file.
    pub fn load(path: impl AsRef<std::path::Path>) -> io::Result<Capture> {
        Capture::from_bytes(&std::fs::read(path)?)
    }
}
