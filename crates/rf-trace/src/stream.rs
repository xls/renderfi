//! Trace records as a stream, for a viewer in another process (an app on a
//! phone, the profiler on the desktop).
//!
//! ```
//! use rf_trace::stream::Sender;
//! let _on = rf_trace::hold();          // tracing is on while a viewer listens
//! let mut sender = Sender::new();      // in the app
//! let mut viewer = rf_trace::Collector::remote(10.0); // in the viewer
//! let mut names_sent = 1;
//! {
//!     rf_trace::zone!("work");
//! }
//! rf_trace::frame_mark();
//! // once per turn of the app's loop:
//! let mut packet = Vec::new();
//! sender.poll(&mut packet);
//! let names = rf_trace::stream::names_from(names_sent);
//! // ... the packet and the names go over a socket ...
//! viewer.feed(names_sent, &names, &packet).unwrap();
//! names_sent += names.len() as u32;
//! assert!(viewer.capture().zone_count() >= 1);
//! ```
//!
//! # The packet
//!
//! A packet is a list of blocks, one per lane that has something new.
//! Each block stands alone: a packet that is lost on the way breaks
//! nothing after it. All numbers are LEB128 (`v`), signed ones zigzag
//! (`z`).
//!
//! ```text
//! v lane id
//! u8 flags                 bits 0-1: the lane's kind, bit 2: the lane ended
//! v length, UTF-8 bytes    the lane's name
//! v lost                   records the ring overwrote before they were read
//! v record count
//! records:
//!   u8 tag                 bits 0-2: the kind, bits 3-7: the depth (31: a `v depth` follows)
//!   zone:    v name, z end - time before, v end - start
//!   counter: v name, z time - time before, f64 value (8 bytes, little endian)
//!   event:   the same as a counter
//!   frame:   z time - time before, v frame number
//!   alloc:   v name, v count, v bytes       (of the zone before it)
//!   work:    v frame number                 (of the depth 0 zone before it)
//! ```
//!
//! Times are nanoseconds since the trace epoch of the sending process.
//! "The time before" starts at 0 in each block and is the end of the last
//! zone, or the time of the last counter, event or frame. A zone takes 6
//! to 8 bytes (24 in the ring).
//!
//! The names of zones and counters are not in the packet: they go beside
//! it ([`names_from`]), so that the side that sends can count what each
//! viewer already has.

use crate::buffer::{self, LaneKind};
use crate::collect::{Rec, RingCursor};
use std::io;

const TAG_ZONE: u8 = 0;
const TAG_COUNTER: u8 = 1;
const TAG_EVENT: u8 = 2;
const TAG_FRAME: u8 = 3;
const TAG_WORK: u8 = 4;
const TAG_ALLOC: u8 = 5;
/// The depth that says "the real depth follows".
const DEPTH_FOLLOWS: u16 = 31;
const FLAG_ENDED: u8 = 4;

pub(crate) fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("not a trace packet: {what}"))
}

fn put_v(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_z(out: &mut Vec<u8>, v: i64) {
    put_v(out, ((v << 1) ^ (v >> 63)) as u64);
}

/// The names of zones, counters and events with the ids `first`,
/// `first + 1`, ... (ids start at 1). Empty when there is none yet.
pub fn names_from(first: u32) -> Vec<&'static str> {
    let reg = buffer::registry();
    reg.names.get(first.max(1) as usize - 1..).map(<[_]>::to_vec).unwrap_or_default()
}

/// The id the next new name gets (one more than the number of names).
pub fn next_name() -> u32 {
    buffer::registry().names.len() as u32 + 1
}

struct Cursor {
    ring: RingCursor,
    /// The zone before was left out: its alloc record goes too.
    skipped: bool,
}

/// Reads the rings of this process, like a [`Collector`](crate::Collector),
/// and writes what is new as a packet. It sees records made from when it
/// was made. Several senders and collectors can read at the same time.
pub struct Sender {
    cursors: Vec<Cursor>,
    newest_buf: u32,
    scratch: Vec<[u64; 3]>,
    block: Vec<u8>,
    zones: bool,
    min_zone_ns: u64,
}

impl Default for Sender {
    fn default() -> Sender {
        Sender::new()
    }
}

impl Sender {
    pub fn new() -> Sender {
        let mut s = Sender { cursors: Vec::new(), newest_buf: 0, scratch: Vec::new(), block: Vec::new(), zones: true, min_zone_ns: 0 };
        s.attach();
        let mut scratch = Vec::new();
        for c in &mut s.cursors {
            c.ring.buf.read(&mut c.ring.tail, &mut scratch);
            scratch.clear();
        }
        s
    }

    /// `false`: send frames, counters and events only (little data, for a
    /// slow connection). Default: true.
    pub fn set_zones(&mut self, zones: bool) {
        self.zones = zones;
    }

    /// Leave out zones below the top level that are shorter than this.
    /// Default: 0, every zone is sent.
    pub fn set_min_zone_ns(&mut self, ns: u64) {
        self.min_zone_ns = ns;
    }

    fn attach(&mut self) {
        let reg = buffer::registry();
        for buf in &reg.bufs {
            if buf.id > self.newest_buf {
                self.newest_buf = buf.id;
                self.cursors.push(Cursor { ring: RingCursor::new(buf.clone()), skipped: false });
            }
        }
    }

    /// Add the new records of every lane to `out` as blocks. Returns the
    /// number of records written. Nothing new: nothing is written.
    pub fn poll(&mut self, out: &mut Vec<u8>) -> usize {
        self.attach();
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut block = std::mem::take(&mut self.block);
        let mut total = 0;
        for c in &mut self.cursors {
            scratch.clear();
            block.clear();
            let lost = c.ring.buf.read(&mut c.ring.tail, &mut scratch);
            let ended = c.ring.ended();
            let (mut count, mut prev) = (0u64, 0u64);
            for &raw in &scratch {
                let Some(rec) = c.ring.convert(raw) else { continue };
                let delta = |t: u64, prev: u64| t as i64 - prev as i64;
                match rec {
                    Rec::Zone { name, depth, start, end } => {
                        c.skipped = !self.zones || (depth > 0 && end.saturating_sub(start) < self.min_zone_ns);
                        if c.skipped {
                            continue;
                        }
                        let short = depth.min(DEPTH_FOLLOWS);
                        block.push(TAG_ZONE | (short as u8) << 3);
                        if short == DEPTH_FOLLOWS {
                            put_v(&mut block, depth as u64);
                        }
                        put_v(&mut block, name as u64);
                        put_z(&mut block, delta(end, prev));
                        put_v(&mut block, end.saturating_sub(start));
                        prev = end;
                    }
                    Rec::Counter { name, time, value } | Rec::Event { name, time, value } => {
                        block.push(if matches!(rec, Rec::Counter { .. }) { TAG_COUNTER } else { TAG_EVENT });
                        put_v(&mut block, name as u64);
                        put_z(&mut block, delta(time, prev));
                        block.extend_from_slice(&value.to_bits().to_le_bytes());
                        prev = time;
                    }
                    Rec::Frame { time, number } => {
                        block.push(TAG_FRAME);
                        put_z(&mut block, delta(time, prev));
                        put_v(&mut block, number);
                        prev = time;
                    }
                    Rec::Alloc { name, count, bytes } => {
                        if c.skipped {
                            continue;
                        }
                        block.push(TAG_ALLOC);
                        put_v(&mut block, name as u64);
                        put_v(&mut block, count);
                        put_v(&mut block, bytes);
                    }
                    Rec::Work { number } => {
                        if !self.zones {
                            continue;
                        }
                        block.push(TAG_WORK);
                        put_v(&mut block, number);
                    }
                }
                count += 1;
            }
            if count == 0 && lost == 0 && !ended {
                continue;
            }
            total += count as usize;
            put_v(out, c.ring.buf.id as u64);
            out.push(c.ring.buf.kind.to_u8() | if ended { FLAG_ENDED } else { 0 });
            let name = c.ring.buf.name.lock().unwrap_or_else(|e| e.into_inner());
            put_v(out, name.len() as u64);
            out.extend_from_slice(name.as_bytes());
            drop(name);
            put_v(out, lost);
            put_v(out, count);
            out.extend_from_slice(&block);
        }
        // a lane that ended was told once: forget it
        self.cursors.retain(|c| !c.ring.ended());
        self.scratch = scratch;
        self.block = block;
        total
    }
}

/// The start of a block: which lane, and how many records follow.
pub(crate) struct Head<'a> {
    pub id: u32,
    pub kind: LaneKind,
    pub ended: bool,
    pub name: &'a str,
    pub lost: u64,
    pub records: u64,
}

/// Reads a packet. Every length is checked against what is left, so a
/// broken packet gives an error and asks for no memory.
pub(crate) struct Decoder<'a> {
    bytes: &'a [u8],
    /// The time before, in the block being read.
    prev: u64,
}

impl<'a> Decoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Decoder<'a> {
        Decoder { bytes, prev: 0 }
    }

    fn u8(&mut self) -> io::Result<u8> {
        let (&first, rest) = self.bytes.split_first().ok_or_else(|| bad("it ends too early"))?;
        self.bytes = rest;
        Ok(first)
    }

    fn v(&mut self) -> io::Result<u64> {
        let mut out = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            out |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(bad("a number is too long"))
    }

    fn z(&mut self) -> io::Result<i64> {
        let v = self.v()?;
        Ok((v >> 1) as i64 ^ -((v & 1) as i64))
    }

    fn name(&mut self) -> io::Result<u32> {
        u32::try_from(self.v()?).map_err(|_| bad("a name id is too large"))
    }

    fn time(&mut self) -> io::Result<u64> {
        let t = (self.prev as i64).wrapping_add(self.z()?).max(0) as u64;
        self.prev = t;
        Ok(t)
    }

    /// The next block's start. `None`: the packet is at its end.
    pub fn block(&mut self) -> io::Result<Option<Head<'a>>> {
        if self.bytes.is_empty() {
            return Ok(None);
        }
        let id = u32::try_from(self.v()?).map_err(|_| bad("a lane id is too large"))?;
        let flags = self.u8()?;
        let len = self.v()? as usize;
        if len > self.bytes.len() {
            return Err(bad("a name is longer than the packet"));
        }
        let (name, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        let name = std::str::from_utf8(name).map_err(|_| bad("a name is not UTF-8"))?;
        let lost = self.v()?;
        let records = self.v()?;
        // (a record is at least two bytes)
        if records > self.bytes.len() as u64 {
            return Err(bad("a count is larger than the packet"));
        }
        self.prev = 0;
        Ok(Some(Head { id, kind: LaneKind::from_u8(flags & 3), ended: flags & FLAG_ENDED != 0, name, lost, records }))
    }

    /// The next record of the block.
    pub fn record(&mut self) -> io::Result<Rec> {
        let tag = self.u8()?;
        Ok(match tag & 7 {
            TAG_ZONE => {
                let mut depth = (tag >> 3) as u16;
                if depth == DEPTH_FOLLOWS {
                    depth = u16::try_from(self.v()?).map_err(|_| bad("a depth is too large"))?;
                }
                let name = self.name()?;
                let end = self.time()?;
                let start = end.saturating_sub(self.v()?);
                Rec::Zone { name, depth, start, end }
            }
            kind @ (TAG_COUNTER | TAG_EVENT) => {
                let name = self.name()?;
                let time = self.time()?;
                if self.bytes.len() < 8 {
                    return Err(bad("it ends too early"));
                }
                let (value, rest) = self.bytes.split_at(8);
                self.bytes = rest;
                let value = f64::from_bits(u64::from_le_bytes(value.try_into().expect("8 bytes")));
                if kind == TAG_COUNTER { Rec::Counter { name, time, value } } else { Rec::Event { name, time, value } }
            }
            TAG_FRAME => Rec::Frame { time: self.time()?, number: self.v()? },
            TAG_ALLOC => Rec::Alloc { name: self.name()?, count: self.v()?, bytes: self.v()? },
            TAG_WORK => Rec::Work { number: self.v()? },
            _ => return Err(bad("a record of a kind that is not known")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_round_trip() {
        for v in [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX] {
            let mut out = Vec::new();
            put_v(&mut out, v);
            assert_eq!(Decoder::new(&out).v().unwrap(), v);
        }
        for v in [0i64, 1, -1, 63, -64, 1 << 40, -(1 << 40), i64::MAX, i64::MIN] {
            let mut out = Vec::new();
            put_z(&mut out, v);
            assert_eq!(Decoder::new(&out).z().unwrap(), v);
        }
    }

    #[test]
    fn broken_packets_are_errors() {
        // a lane id and nothing more
        assert!(Decoder::new(&[1]).block().is_err());
        // a name longer than the packet
        assert!(Decoder::new(&[1, 0, 200, 1]).block().is_err());
        // more records than bytes
        assert!(Decoder::new(&[1, 0, 0, 0, 50]).block().is_err());
        // a number that never ends
        assert!(Decoder::new(&[0xff; 12]).v().is_err());
        // a record of an unknown kind
        assert!(Decoder::new(&[7]).record().is_err());
    }
}
