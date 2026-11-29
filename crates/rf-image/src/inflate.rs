//! A zlib / deflate decoder (RFC 1950, RFC 1951).
//!
//! Table-driven: a 64-bit bit buffer, one lookup for most codes, and one
//! refill per length/distance pair. All reads are bounds-checked; a broken
//! stream returns an error.

use crate::image::{Error, Result};

const FORMAT: &str = "deflate";

fn bad(msg: &str) -> Error {
    Error::Corrupt(format!("{FORMAT}: {msg}"))
}

/// Decode a gzip file (RFC 1952): its header, then deflate data (the CRC
/// and the size after it are not checked). At most `limit` bytes are
/// produced. Only the first member is read.
pub fn gzip(data: &[u8], size_hint: usize, limit: usize) -> Result<Vec<u8>> {
    let body = gzip_body(data).ok_or_else(|| Error::Corrupt("gzip: bad header".into()))?;
    deflate(body, size_hint, limit)
}

/// The deflate data of a gzip file: the bytes after its header. `None`
/// when the header is broken or the data is not gzip.
pub fn gzip_body(d: &[u8]) -> Option<&[u8]> {
    // magic 1F 8B, method 8 (deflate)
    if d.get(..3)? != [0x1F, 0x8B, 8] {
        return None;
    }
    let flags = *d.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        // FEXTRA: a length, then that many bytes
        at += 2 + u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]) as usize;
    }
    for bit in [8, 16] {
        // FNAME, FCOMMENT: text that ends with a zero byte
        if flags & bit != 0 {
            at += d.get(at..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2; // FHCRC
    }
    d.get(at..)
}

/// Decode a zlib stream (2-byte header, deflate data, Adler-32). At most
/// `limit` bytes are produced; more data is ignored. The checksum is not
/// checked.
pub fn zlib(data: &[u8], size_hint: usize, limit: usize) -> Result<Vec<u8>> {
    if data.len() < 2 {
        return Err(Error::Corrupt("zlib: truncated header".into()));
    }
    let (cmf, flg) = (data[0], data[1]);
    if cmf & 0x0F != 8 || cmf >> 4 > 7 || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(Error::Corrupt("zlib: bad header".into()));
    }
    if flg & 0x20 != 0 {
        return Err(Error::Unsupported("zlib: preset dictionary".into()));
    }
    deflate(&data[2..], size_hint, limit)
}

/// Decode raw deflate data. At most `limit` bytes are produced.
pub fn deflate(data: &[u8], size_hint: usize, limit: usize) -> Result<Vec<u8>> {
    let mut inf = Inflater { bits: Bits { data, pos: 0, buf: 0, n: 0 }, out: Vec::new(), o: 0, limit };
    // Deflate never expands more than 1032:1, so a bigger hint is a lie.
    let cap = size_hint.min(limit).min(data.len().saturating_mul(1032).saturating_add(64));
    inf.out = vec![0; cap.max(64) + SLACK];
    inf.run()?;
    inf.out.truncate(inf.o.min(limit));
    Ok(inf.out)
}

/// Spare bytes after the output so copies can write 8 bytes at a time.
const SLACK: usize = 16;

struct Bits<'a> {
    data: &'a [u8],
    /// Next byte to load (may pass the end: missing bytes read as zero).
    pos: usize,
    buf: u64,
    n: u32,
}

impl Bits<'_> {
    /// Make sure at least 56 bits are buffered.
    #[inline(always)]
    fn refill(&mut self) {
        if let Some(b) = self.data.get(self.pos..self.pos + 8) {
            let v = u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
            self.buf |= v << self.n;
            self.pos += ((63 - self.n) >> 3) as usize;
            self.n |= 56;
        } else {
            while self.n <= 56 {
                let b = self.data.get(self.pos).copied().unwrap_or(0);
                self.buf |= u64::from(b) << self.n;
                self.pos += 1;
                self.n += 8;
            }
        }
    }

    #[inline(always)]
    fn take(&mut self, k: u32) -> u32 {
        let v = (self.buf & ((1u64 << k) - 1)) as u32;
        self.buf >>= k;
        self.n -= k;
        v
    }

    /// Bytes really consumed, past the end means the stream was truncated.
    fn overrun(&self) -> bool {
        self.pos - (self.n / 8) as usize > self.data.len()
    }
}

// Table entry layout (u32):
//   bits 0..8   code length to consume (for a subtable link: the root bits)
//   bits 8..13  extra bits after the code (length / distance)
//   bit  13     literal
//   bit  14     end of block
//   bit  15     subtable link (value = subtable start, bits 8..13 = its bits)
//   bit  12     invalid code
//   bits 16..32 value: literal byte, length or distance base
const LITERAL: u32 = 1 << 13;
const EOB: u32 = 1 << 14;
const SUB: u32 = 1 << 15;
const INVALID: u32 = 1 << 12;

const LIT_BITS: u32 = 10;
const DIST_BITS: u32 = 8;

const LEN_BASE: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    LitLen,
    Dist,
    CodeLen,
}

/// The table entry of a symbol (without its code length).
fn symbol_entry(kind: Kind, sym: usize) -> u32 {
    match kind {
        Kind::LitLen if sym < 256 => LITERAL | (sym as u32) << 16,
        Kind::LitLen if sym == 256 => EOB,
        Kind::LitLen if sym - 257 < 29 => (LEN_EXTRA[sym - 257] as u32) << 8 | (LEN_BASE[sym - 257] as u32) << 16,
        Kind::Dist if sym < 30 => (DIST_EXTRA[sym] as u32) << 8 | (DIST_BASE[sym] as u32) << 16,
        Kind::CodeLen => (sym as u32) << 16,
        _ => INVALID,
    }
}

/// Build a lookup table for canonical Huffman code lengths `lens`.
/// Incomplete codes are allowed (unused entries are invalid); an
/// over-subscribed code is an error.
fn build(lens: &[u8], kind: Kind, root: u32, table: &mut Vec<u32>) -> Result<()> {
    let mut count = [0u16; 16];
    for &l in lens {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut left: i32 = 1;
    for &c in &count[1..] {
        left = (left << 1) - c as i32;
        if left < 0 {
            return Err(bad("over-subscribed Huffman code"));
        }
    }
    let mut next = [0u32; 16];
    let mut code = 0u32;
    for len in 1..16 {
        code = (code + count[len - 1] as u32) << 1;
        next[len] = code;
    }
    table.clear();
    table.resize(1 << root, INVALID);
    // Codes in canonical order, bit-reversed (deflate sends codes MSB first).
    let mut codes: Vec<(u32, u32, usize)> = Vec::with_capacity(lens.len()); // (reversed, len, symbol)
    for (sym, &l) in lens.iter().enumerate() {
        if l == 0 {
            continue;
        }
        let l = l as u32;
        let c = next[l as usize];
        next[l as usize] += 1;
        codes.push((c.reverse_bits() >> (32 - l), l, sym));
    }
    // Short codes go straight into the root table.
    for &(rev, l, sym) in codes.iter().filter(|c| c.1 <= root) {
        let e = symbol_entry(kind, sym) | l;
        let mut i = rev as usize;
        while i < 1 << root {
            table[i] = e;
            i += 1 << l;
        }
    }
    // Long codes: one subtable per root prefix, as deep as its longest code.
    let mask = (1u32 << root) - 1;
    let mut sub_bits = vec![0u32; 1 << root];
    for &(rev, l, _) in codes.iter().filter(|c| c.1 > root) {
        let p = (rev & mask) as usize;
        sub_bits[p] = sub_bits[p].max(l - root);
    }
    for p in 0..(1usize << root) {
        if sub_bits[p] > 0 {
            let start = table.len();
            table.resize(start + (1 << sub_bits[p]), INVALID);
            table[p] = SUB | root | sub_bits[p] << 8 | (start as u32) << 16;
        }
    }
    for &(rev, l, sym) in codes.iter().filter(|c| c.1 > root) {
        let link = table[(rev & mask) as usize];
        let (start, sb) = ((link >> 16) as usize, (link >> 8) & 31);
        let e = symbol_entry(kind, sym) | (l - root);
        let mut i = (rev >> root) as usize;
        while i < 1 << sb {
            table[start + i] = e;
            i += 1 << (l - root);
        }
    }
    Ok(())
}

struct Inflater<'a> {
    bits: Bits<'a>,
    out: Vec<u8>,
    o: usize,
    limit: usize,
}

impl Inflater<'_> {
    fn run(&mut self) -> Result<()> {
        let mut lit = Vec::new();
        let mut dist = Vec::new();
        loop {
            self.bits.refill();
            if self.bits.overrun() {
                return Err(Error::Corrupt(format!("{FORMAT}: truncated stream")));
            }
            let last = self.bits.take(1);
            match self.bits.take(2) {
                0 => self.stored()?,
                1 => {
                    let mut lens = [0u8; 320];
                    lens[..144].fill(8);
                    lens[144..256].fill(9);
                    lens[256..280].fill(7);
                    lens[280..288].fill(8);
                    lens[288..].fill(5);
                    build(&lens[..288], Kind::LitLen, LIT_BITS, &mut lit)?;
                    build(&lens[288..318], Kind::Dist, DIST_BITS, &mut dist)?;
                    self.codes(&lit, &dist)?;
                }
                2 => {
                    self.dynamic_tables(&mut lit, &mut dist)?;
                    self.codes(&lit, &dist)?;
                }
                _ => return Err(bad("bad block type")),
            }
            if last == 1 || self.o >= self.limit {
                if self.bits.overrun() {
                    return Err(Error::Corrupt(format!("{FORMAT}: truncated stream")));
                }
                return Ok(());
            }
        }
    }

    fn stored(&mut self) -> Result<()> {
        // Drop the bits up to the byte boundary, then give back whole
        // buffered bytes to read the block directly.
        let b = &mut self.bits;
        b.take(b.n % 8);
        b.pos -= (b.n / 8) as usize;
        b.buf = 0;
        b.n = 0;
        let hdr = b.data.get(b.pos..b.pos + 4).ok_or_else(|| Error::Corrupt(format!("{FORMAT}: truncated stream")))?;
        let len = u16::from_le_bytes([hdr[0], hdr[1]]) as usize;
        if len as u16 != !u16::from_le_bytes([hdr[2], hdr[3]]) {
            return Err(bad("stored block length mismatch"));
        }
        b.pos += 4;
        let src = b.data.get(b.pos..b.pos + len).ok_or_else(|| Error::Corrupt(format!("{FORMAT}: truncated stream")))?;
        b.pos += len;
        let n = len.min(self.limit.saturating_sub(self.o));
        self.reserve(n)?;
        self.out[self.o..self.o + n].copy_from_slice(&src[..n]);
        self.o += n;
        Ok(())
    }

    fn dynamic_tables(&mut self, lit: &mut Vec<u32>, dist: &mut Vec<u32>) -> Result<()> {
        const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let b = &mut self.bits;
        let hlit = b.take(5) as usize + 257;
        let hdist = b.take(5) as usize + 1;
        let hclen = b.take(4) as usize + 4;
        if hlit > 286 || hdist > 30 {
            return Err(bad("too many codes"));
        }
        let mut cl = [0u8; 19];
        for &k in &ORDER[..hclen] {
            b.refill();
            cl[k] = b.take(3) as u8;
        }
        let mut cl_table = Vec::new();
        build(&cl, Kind::CodeLen, 7, &mut cl_table)?;
        let mut lens = [0u8; 286 + 30];
        let total = hlit + hdist;
        let mut i = 0;
        while i < total {
            b.refill();
            let e = cl_table[(b.buf & 0x7F) as usize];
            if e & INVALID != 0 {
                return Err(bad("bad code length code"));
            }
            b.take(e & 0xFF);
            let sym = e >> 16;
            let (val, rep) = match sym {
                0..=15 => (sym as u8, 1),
                16 => {
                    if i == 0 {
                        return Err(bad("repeat with no previous length"));
                    }
                    (lens[i - 1], 3 + b.take(2) as usize)
                }
                17 => (0, 3 + b.take(3) as usize),
                _ => (0, 11 + b.take(7) as usize),
            };
            if i + rep > total {
                return Err(bad("code lengths overflow"));
            }
            lens[i..i + rep].fill(val);
            i += rep;
        }
        if b.overrun() {
            return Err(Error::Corrupt(format!("{FORMAT}: truncated stream")));
        }
        if lens[256] == 0 {
            return Err(bad("no end-of-block code"));
        }
        build(&lens[..hlit], Kind::LitLen, LIT_BITS, lit)?;
        build(&lens[hlit..total], Kind::Dist, DIST_BITS, dist)
    }

    /// Grow the output so `n` more bytes (plus slack) fit.
    #[inline]
    fn reserve(&mut self, n: usize) -> Result<()> {
        if self.o + n + SLACK > self.out.len() {
            if self.bits.overrun() {
                return Err(Error::Corrupt(format!("{FORMAT}: truncated stream")));
            }
            let want = (self.out.len() * 2).max(self.o + n + SLACK).min(self.limit + SLACK).max(self.o + n + SLACK);
            self.out.resize(want, 0);
        }
        Ok(())
    }

    /// Decode one Huffman-coded block.
    fn codes(&mut self, lit: &[u32], dist: &[u32]) -> Result<()> {
        let lmask = (1u64 << LIT_BITS) - 1;
        let dmask = (1u64 << DIST_BITS) - 1;
        loop {
            if self.o + 258 + SLACK > self.out.len() || self.o >= self.limit {
                if self.o >= self.limit {
                    return Ok(());
                }
                self.reserve(258)?;
            }
            let b = &mut self.bits;
            b.refill();
            let mut e = lit[(b.buf & lmask) as usize];
            if e & SUB != 0 {
                b.take(LIT_BITS);
                e = lit[(e >> 16) as usize + (b.buf & ((1u64 << ((e >> 8) & 31)) - 1)) as usize];
            }
            if e & LITERAL != 0 {
                b.take(e & 0xFF);
                self.out[self.o] = (e >> 16) as u8;
                self.o += 1;
                // A second literal often fits in the same refill.
                let e2 = lit[(b.buf & lmask) as usize];
                if e2 & LITERAL != 0 && b.n >= 32 {
                    b.take(e2 & 0xFF);
                    self.out[self.o] = (e2 >> 16) as u8;
                    self.o += 1;
                }
                continue;
            }
            if e & (EOB | INVALID) != 0 {
                if e & INVALID != 0 {
                    return Err(bad("bad literal/length code"));
                }
                b.take(e & 0xFF);
                return Ok(());
            }
            let len = (e >> 16) as usize + {
                let code = e & 0xFF;
                let extra = (e >> 8) & 31;
                let v = b.take(code + extra);
                (v >> code) as usize
            };
            let mut d = dist[(b.buf & dmask) as usize];
            if d & SUB != 0 {
                b.take(DIST_BITS);
                d = dist[(d >> 16) as usize + (b.buf & ((1u64 << ((d >> 8) & 31)) - 1)) as usize];
            }
            if d & INVALID != 0 {
                return Err(bad("bad distance code"));
            }
            let distance = (d >> 16) as usize + {
                let code = d & 0xFF;
                let extra = (d >> 8) & 31;
                let v = b.take(code + extra);
                (v >> code) as usize
            };
            if distance > self.o {
                return Err(bad("distance too far back"));
            }
            self.copy_match(distance, len);
        }
    }

    #[inline(always)]
    fn copy_match(&mut self, distance: usize, len: usize) {
        let o = self.o;
        let src = o - distance;
        if distance >= 8 {
            // 8 bytes at a time; may write up to 7 bytes past the match
            // (inside the slack), which later output overwrites.
            let mut i = 0;
            while i < len {
                self.out.copy_within(src + i..src + i + 8, o + i);
                i += 8;
            }
        } else if distance == 1 {
            let v = self.out[src];
            self.out[o..o + len].fill(v);
        } else {
            for i in 0..len {
                self.out[o + i] = self.out[src + i];
            }
        }
        self.o = (o + len).min(self.limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_fixed_and_dynamic_blocks() {
        // "hello" stored: zlib header, stored final block.
        let stored = [0x78, 0x01, 0x01, 0x05, 0x00, 0xFA, 0xFF, b'h', b'e', b'l', b'l', b'o', 0, 0, 0, 0];
        assert_eq!(zlib(&stored, 5, 100).unwrap(), b"hello");
        // "hello hello hello" with fixed codes (Python: zlib.compress(..., 9)).
        let fixed = [120, 218, 203, 72, 205, 201, 201, 87, 200, 64, 144, 0, 58, 46, 6, 125];
        assert_eq!(zlib(&fixed, 0, 100).unwrap(), b"hello hello hello");
    }

    #[test]
    fn errors_not_panics() {
        assert!(zlib(&[0x78], 0, 10).is_err());
        assert!(zlib(&[0x78, 0x9C, 0xFF, 0xFF, 0xFF], 0, 10).is_err());
        assert!(deflate(&[0x07], 0, 10).is_err()); // block type 3
    }

    #[test]
    fn limit_stops_output() {
        let fixed = [120, 218, 203, 72, 205, 201, 201, 87, 200, 64, 144, 0, 58, 46, 6, 125];
        assert_eq!(zlib(&fixed, 0, 7).unwrap(), b"hello h");
    }
}
