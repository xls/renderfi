//! VP8L, the WebP lossless format: transforms (predictor, colour
//! transform, subtract green, colour indexing), colour cache, meta Huffman
//! codes and LZ77 backward references.
//!
//! The pixels are decoded into a residual image that grows as decoding goes
//! on (so a broken file with a huge size fails before it costs much
//! memory). Every 16 rows the inverse transforms run on the new rows while
//! they are still in the cache.

use super::{FORMAT, bad};
use crate::image::{Error, Result};
use crate::provider::CancelToken;
use crate::util;

/// The first byte of a VP8L bitstream.
const SIGNATURE: u8 = 0x2F;
/// Bits of the first level of each Huffman lookup table.
const ROOT_BITS: u32 = 8;
const MAX_CODE_LEN: usize = 15;
/// Literals, 24 length prefixes, up to 2048 colour cache entries.
const MAX_ALPHABET: usize = 256 + 24 + 2048;
const NUM_LENGTH_CODES: usize = 24;
const NUM_DISTANCE_CODES: usize = 40;
/// Rows decoded before the transforms run on them.
const BAND_ROWS: usize = 16;
/// The longest backward reference.
const MAX_COPY: usize = 4096;

const CODE_LENGTH_ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// The 120 short distance codes: (dy << 4) | (8 - dx).
const CODE_TO_PLANE: [u8; 120] = [
    0x18, 0x07, 0x17, 0x19, 0x28, 0x06, 0x27, 0x29, 0x16, 0x1a, 0x26, 0x2a, 0x38, 0x05, 0x37, 0x39, 0x15, 0x1b, 0x36, 0x3a, 0x25, 0x2b,
    0x48, 0x04, 0x47, 0x49, 0x14, 0x1c, 0x35, 0x3b, 0x46, 0x4a, 0x24, 0x2c, 0x58, 0x45, 0x4b, 0x34, 0x3c, 0x03, 0x57, 0x59, 0x13, 0x1d,
    0x56, 0x5a, 0x23, 0x2d, 0x44, 0x4c, 0x55, 0x5b, 0x33, 0x3d, 0x68, 0x02, 0x67, 0x69, 0x12, 0x1e, 0x66, 0x6a, 0x22, 0x2e, 0x54, 0x5c,
    0x43, 0x4d, 0x65, 0x6b, 0x32, 0x3e, 0x78, 0x01, 0x77, 0x79, 0x53, 0x5d, 0x11, 0x1f, 0x64, 0x6c, 0x42, 0x4e, 0x76, 0x7a, 0x21, 0x2f,
    0x75, 0x7b, 0x31, 0x3f, 0x63, 0x6d, 0x52, 0x5e, 0x00, 0x74, 0x7c, 0x41, 0x4f, 0x10, 0x20, 0x62, 0x6e, 0x30, 0x73, 0x7d, 0x51, 0x5f,
    0x40, 0x72, 0x7e, 0x61, 0x6f, 0x50, 0x71, 0x7f, 0x60, 0x70,
];

/// Width, height and the "alpha is used" hint of a VP8L bitstream.
pub(super) fn header(data: &[u8]) -> Result<(u32, u32, bool)> {
    let bits = util::le32(data, 1).filter(|_| data[0] == SIGNATURE).ok_or_else(|| bad("bad VP8L header"))?;
    if bits >> 29 != 0 {
        return Err(util::unsupported(FORMAT, "VP8L version"));
    }
    Ok(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1, (bits >> 28) & 1 == 1))
}

/// Decode a VP8L bitstream to straight 0xAARRGGBB pixels.
pub(super) fn decode(data: &[u8], cancel: &CancelToken) -> Result<(u32, u32, Vec<u32>)> {
    let (w, h, _) = header(data)?;
    let px = decode_stream(&data[5..], w, h, cancel)?;
    Ok((w, h, px))
}

/// Decode a VP8L image stream without the 5-byte header (the ALPH chunk
/// uses this) to straight 0xAARRGGBB pixels.
pub(super) fn decode_stream(data: &[u8], width: u32, height: u32, cancel: &CancelToken) -> Result<Vec<u32>> {
    let total = util::check_size(width, height)?;
    let mut br = BitReader::new(data);
    let w = width as usize;
    let h = height as usize;

    // Transforms, in file order; they are undone in reverse order.
    let mut transforms: Vec<Transform> = Vec::new();
    let mut xsize = w;
    while br.read(1) == 1 {
        let kind = br.read(2);
        if transforms.iter().any(|t| t.kind_id() == kind) {
            return Err(bad("transform used twice"));
        }
        let t = read_transform(&mut br, kind, xsize, h)?;
        if let Transform::Index { bits, .. } = t {
            xsize = xsize.div_ceil(1 << bits);
        }
        transforms.push(t);
        check_overrun(&br)?;
    }
    let codes = read_codes(&mut br, xsize, h, true)?;

    let mut residual = Vec::new();
    if transforms.is_empty() {
        // The residual image is the result.
        decode_pixels(&mut br, &codes, xsize, h, &mut residual, cancel, |_, _, _| Ok(()))?;
        return Ok(residual);
    }
    let mut out: Vec<u32> = Vec::new();
    out.try_reserve_exact(total).map_err(|_| Error::TooLarge { width, height })?;
    let mut band = Band::default();
    decode_pixels(&mut br, &codes, xsize, h, &mut residual, cancel, |data, y0, y1| {
        band.run(&mut transforms, &data[y0 * xsize..y1 * xsize], xsize, y0, y1 - y0);
        out.extend_from_slice(&band.a);
        Ok(())
    })?;
    Ok(out)
}

fn check_overrun(br: &BitReader) -> Result<()> {
    if br.overrun() { Err(bad("VP8L data ends too early")) } else { Ok(()) }
}

// ---------------------------------------------------------------------------
// Bit reader

/// Reads bits least significant first, 64 at a time. Past the end it reads
/// zeros and remembers that it did.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    val: u64,
    nbits: u32,
    /// Zero bytes added past the end.
    pad: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut br = BitReader { data, pos: 0, val: 0, nbits: 0, pad: 0 };
        br.refill();
        br
    }

    /// Make at least 56 bits available.
    #[inline(always)]
    fn refill(&mut self) {
        if let Some(b) = self.data.get(self.pos..self.pos + 8) {
            let word = u64::from_le_bytes(b.try_into().unwrap_or_default());
            // Bits above `nbits` are already the next bytes, so OR is safe.
            self.val |= word << self.nbits;
            let n = (63 - self.nbits) >> 3;
            self.pos += n as usize;
            self.nbits += n << 3;
        } else {
            self.refill_slow();
        }
    }

    #[cold]
    fn refill_slow(&mut self) {
        while self.nbits <= 56 {
            match self.data.get(self.pos) {
                Some(&b) => {
                    self.val |= u64::from(b) << self.nbits;
                    self.pos += 1;
                }
                None => self.pad += 1,
            }
            self.nbits += 8;
        }
    }

    /// True once bits past the end of the data were used.
    fn overrun(&self) -> bool {
        self.pad.saturating_mul(8) > self.nbits as usize
    }

    #[inline(always)]
    fn fill(&mut self) {
        if self.nbits < 32 {
            self.refill();
        }
    }

    #[inline(always)]
    fn peek(&self) -> u64 {
        self.val
    }

    #[inline(always)]
    fn consume(&mut self, n: u32) {
        self.val >>= n;
        self.nbits -= n;
    }

    /// Read `n` bits (`n` at most 32).
    #[inline(always)]
    fn read(&mut self, n: u32) -> u32 {
        self.fill();
        let v = (self.val & ((1u64 << n) - 1)) as u32;
        self.consume(n);
        v
    }
}

// ---------------------------------------------------------------------------
// Huffman codes

/// One lookup table entry: a symbol and its code length, or for long codes
/// a link to a second-level table (`bits` > ROOT_BITS, `value` = offset of
/// that table from the start of the code's table).
#[derive(Clone, Copy, Default)]
struct HCode {
    bits: u8,
    value: u16,
}

/// Build the lookup table of a canonical code from its code lengths and add
/// it to `table`. Returns where it starts.
fn build_table(lengths: &[u8], table: &mut Vec<HCode>) -> Result<usize> {
    let start = table.len();
    let mut count = [0u16; MAX_CODE_LEN + 1];
    for &l in lengths {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut offset = [0u16; MAX_CODE_LEN + 2];
    for len in 1..=MAX_CODE_LEN {
        offset[len + 1] = offset[len] + count[len];
    }
    let used = offset[MAX_CODE_LEN + 1] as usize;
    if used == 0 {
        return Err(bad("empty Huffman code"));
    }
    let mut sorted = [0u16; MAX_ALPHABET];
    for (sym, &l) in lengths.iter().enumerate() {
        if l != 0 {
            sorted[offset[l as usize] as usize] = sym as u16;
            offset[l as usize] += 1;
        }
    }
    let root_bits = ROOT_BITS as usize;
    let root_size = 1usize << root_bits;
    table.resize(start + root_size, HCode::default());
    if used == 1 {
        // One symbol: it takes no bits.
        table[start..].fill(HCode { bits: 0, value: sorted[0] });
        return Ok(start);
    }

    let mut key = 0usize; // the reversed code
    let mut num_nodes = 1i32;
    let mut num_open = 1i32;
    let mut sym = 0usize;
    let mut step = 2usize;
    for (len, &n) in count.iter().enumerate().take(root_bits + 1).skip(1) {
        num_open <<= 1;
        num_nodes += num_open;
        num_open -= i32::from(n);
        if num_open < 0 {
            return Err(bad("bad Huffman code"));
        }
        for _ in 0..n {
            replicate(&mut table[start + key..start + root_size], step, HCode { bits: len as u8, value: sorted[sym] });
            sym += 1;
            key = next_key(key, len);
        }
        step <<= 1;
    }
    // Second-level tables for the longer codes.
    let mut low = usize::MAX;
    let mut sub_start = start + root_size;
    let mut sub_size = 0usize;
    let mask = root_size - 1;
    step = 2;
    for len in root_bits + 1..=MAX_CODE_LEN {
        num_open <<= 1;
        num_nodes += num_open;
        num_open -= i32::from(count[len]);
        if num_open < 0 {
            return Err(bad("bad Huffman code"));
        }
        while count[len] > 0 {
            if key & mask != low {
                sub_start += sub_size;
                let sub_bits = next_table_bits(&count, len, root_bits);
                sub_size = 1 << sub_bits;
                table.resize(sub_start + sub_size, HCode::default());
                low = key & mask;
                table[start + low] = HCode { bits: (sub_bits + root_bits) as u8, value: (sub_start - start) as u16 };
            }
            let code = HCode { bits: (len - root_bits) as u8, value: sorted[sym] };
            let first = sub_start + (key >> ROOT_BITS);
            replicate(&mut table[first..sub_start + sub_size], step, code);
            sym += 1;
            key = next_key(key, len);
            count[len] -= 1;
        }
        step <<= 1;
    }
    if num_nodes != 2 * used as i32 - 1 {
        return Err(bad("incomplete Huffman code"));
    }
    Ok(start)
}

/// Write `code` at 0, step, 2*step... of `t`.
fn replicate(t: &mut [HCode], step: usize, code: HCode) {
    for e in t.iter_mut().step_by(step) {
        *e = code;
    }
}

/// The next reversed code of length `len` after `key`.
fn next_key(key: usize, len: usize) -> usize {
    let mut step = 1 << (len - 1);
    while key & step != 0 {
        step >>= 1;
    }
    if step == 0 { key } else { (key & (step - 1)) + step }
}

/// Bits of the second-level table that starts with a code of length `len`.
fn next_table_bits(count: &[u16; MAX_CODE_LEN + 1], mut len: usize, root_bits: usize) -> usize {
    let mut left = 1i32 << (len - root_bits);
    while len < MAX_CODE_LEN {
        left -= i32::from(count[len]);
        if left <= 0 {
            break;
        }
        len += 1;
        left <<= 1;
    }
    len - root_bits
}

/// Read one symbol with the table at `start`.
#[inline(always)]
fn read_symbol(table: &[HCode], start: usize, br: &mut BitReader) -> u32 {
    br.fill();
    let val = br.peek() as usize;
    let mut i = start + (val & ((1 << ROOT_BITS) - 1));
    let mut e = table[i];
    if u32::from(e.bits) > ROOT_BITS {
        let sub = u32::from(e.bits) - ROOT_BITS;
        br.consume(ROOT_BITS);
        i = start + e.value as usize + ((val >> ROOT_BITS) & ((1 << sub) - 1));
        e = table[i];
    }
    br.consume(u32::from(e.bits));
    u32::from(e.value)
}

/// Read one Huffman code of `alphabet` symbols and add its table.
fn read_code(br: &mut BitReader, alphabet: usize, lengths: &mut Vec<u8>, table: &mut Vec<HCode>) -> Result<usize> {
    lengths.clear();
    lengths.resize(alphabet.max(256), 0);
    if br.read(1) == 1 {
        // Simple code: one or two symbols.
        let two = br.read(1) == 1;
        let first_bits = if br.read(1) == 1 { 8 } else { 1 };
        lengths[br.read(first_bits) as usize] = 1;
        if two {
            lengths[br.read(8) as usize] = 1;
        }
    } else {
        let mut cl_lengths = [0u8; 19];
        let n = 4 + br.read(4) as usize;
        for &i in &CODE_LENGTH_ORDER[..n] {
            cl_lengths[i] = br.read(3) as u8;
        }
        let mut cl_table = Vec::with_capacity(1 << ROOT_BITS);
        build_table(&cl_lengths, &mut cl_table)?;
        let mut max_symbol = alphabet;
        if br.read(1) == 1 {
            let nbits = 2 + 2 * br.read(3);
            max_symbol = 2 + br.read(nbits) as usize;
            if max_symbol > alphabet {
                return Err(bad("too many Huffman code lengths"));
            }
        }
        let mut prev = 8u8;
        let mut sym = 0;
        while sym < alphabet {
            if max_symbol == 0 {
                break;
            }
            max_symbol -= 1;
            let c = read_symbol(&cl_table, 0, br);
            if c < 16 {
                lengths[sym] = c as u8;
                sym += 1;
                if c != 0 {
                    prev = c as u8;
                }
            } else {
                let (extra, base, val) = match c {
                    16 => (2, 3, prev),
                    17 => (3, 3, 0),
                    _ => (7, 11, 0),
                };
                let n = base + br.read(extra) as usize;
                if sym + n > alphabet {
                    return Err(bad("Huffman code lengths overflow"));
                }
                lengths[sym..sym + n].fill(val);
                sym += n;
            }
        }
        check_overrun(br)?;
    }
    build_table(&lengths[..alphabet], table)
}

/// The five codes used for one part of the image.
#[derive(Clone, Copy, Default)]
struct Group {
    /// Table starts: green (with lengths and cache), red, blue, alpha,
    /// distance.
    t: [usize; 5],
    /// Red, blue and alpha take no bits: their fixed values are here.
    literal: Option<u32>,
}

/// The entropy codes of one image stream.
struct Codes {
    table: Vec<HCode>,
    groups: Vec<Group>,
    /// Group index per tile, and the tile size in bits (0 = one group).
    meta: Vec<u32>,
    meta_bits: u32,
    meta_w: usize,
    cache_bits: u32,
}

impl Codes {
    #[inline(always)]
    fn group_at(&self, x: usize, y: usize) -> Group {
        if self.meta_bits == 0 {
            return self.groups[0];
        }
        let i = (y >> self.meta_bits) * self.meta_w + (x >> self.meta_bits);
        self.groups[self.meta[i] as usize]
    }
}

/// Read the colour cache size, the meta codes (main image only) and all
/// Huffman codes of a `w x h` image stream.
fn read_codes(br: &mut BitReader, w: usize, h: usize, main: bool) -> Result<Codes> {
    let mut cache_bits = 0;
    if br.read(1) == 1 {
        cache_bits = br.read(4);
        if !(1..=11).contains(&cache_bits) {
            return Err(bad("bad colour cache size"));
        }
    }
    let (mut meta, mut meta_bits, mut meta_w) = (Vec::new(), 0, 0);

    // Group number in the file -> index of the kept group (unused ones are
    // read but not kept).
    let mut map: Vec<u32> = vec![0];
    if main && br.read(1) == 1 {
        meta_bits = 2 + br.read(3);
        meta_w = w.div_ceil(1 << meta_bits);
        let meta_h = h.div_ceil(1 << meta_bits);
        meta = decode_sub_image(br, meta_w, meta_h)?;
        let max = meta.iter().map(|&p| (p >> 8) & 0xFFFF).max().unwrap_or(0) as usize;
        let num_groups = max + 1;
        map = vec![u32::MAX; num_groups];
        let mut kept = 0;
        for p in meta.iter_mut() {
            let g = ((*p >> 8) & 0xFFFF) as usize;
            if map[g] == u32::MAX {
                map[g] = kept;
                kept += 1;
            }
            *p = map[g];
        }
    }
    let kept = map.iter().filter(|&&m| m != u32::MAX).count();
    let cache_size = if cache_bits > 0 { 1 << cache_bits } else { 0 };
    let alphabets = [256 + NUM_LENGTH_CODES + cache_size, 256, 256, 256, NUM_DISTANCE_CODES];
    let mut table = Vec::new();
    let mut scratch = Vec::new();
    let mut lengths = Vec::new();
    let mut groups = vec![Group::default(); kept];
    for &m in &map {
        let keep = m != u32::MAX;
        let mut g = Group::default();
        for (k, &alphabet) in alphabets.iter().enumerate() {
            let tab = if keep { &mut table } else { &mut scratch };
            g.t[k] = read_code(br, alphabet, &mut lengths, tab)?;
        }
        if keep {
            // Red, blue and alpha with one symbol each: a literal is just
            // the green symbol.
            let single = |k: usize| (table[g.t[k]].bits == 0).then(|| u32::from(table[g.t[k]].value));
            if let (Some(r), Some(b), Some(a)) = (single(1), single(2), single(3)) {
                g.literal = Some(a << 24 | r << 16 | b);
            }
            groups[m as usize] = g;
        } else {
            scratch.clear();
        }
        check_overrun(br)?;
    }
    Ok(Codes { table, groups, meta, meta_bits, meta_w, cache_bits })
}

/// Decode a sub-image (transform data, meta codes, palette): no transforms
/// and one group of codes.
fn decode_sub_image(br: &mut BitReader, w: usize, h: usize) -> Result<Vec<u32>> {
    let codes = read_codes(br, w, h, false)?;
    let mut px = Vec::new();
    decode_pixels(br, &codes, w, h, &mut px, &CancelToken::new(), |_, _, _| Ok(()))?;
    Ok(px)
}

/// The value of a length or distance prefix symbol with its extra bits.
#[inline(always)]
fn prefix_value(sym: u32, br: &mut BitReader) -> usize {
    if sym < 4 {
        return sym as usize + 1;
    }
    let extra = (sym - 2) >> 1;
    let offset = (2 + (sym & 1)) << extra;
    (offset + br.read(extra)) as usize + 1
}

/// Turn a distance code into a pixel distance.
#[inline(always)]
fn plane_distance(w: usize, code: usize) -> usize {
    if code > 120 {
        return code - 120;
    }
    let c = CODE_TO_PLANE[code - 1] as usize;
    let d = (c >> 4) * w + 8;
    d.saturating_sub(c & 15).max(1)
}

/// Decode the entropy-coded pixels of a `w x h` image into `data` (which
/// grows as needed). `rows(data, y0, y1)` is called for each finished band
/// of rows.
fn decode_pixels(
    br: &mut BitReader,
    codes: &Codes,
    w: usize,
    h: usize,
    data: &mut Vec<u32>,
    cancel: &CancelToken,
    mut rows: impl FnMut(&[u32], usize, usize) -> Result<()>,
) -> Result<()> {
    let total = w * h;
    data.clear();
    data.try_reserve_exact(total).map_err(|_| Error::TooLarge { width: w as u32, height: h as u32 })?;
    let table = &codes.table[..];
    let mut cache = vec![0u32; if codes.cache_bits > 0 { 1 << codes.cache_bits } else { 0 }];
    let cache_shift = 32 - codes.cache_bits;
    let cache_mask = cache.len().wrapping_sub(1);
    let mut last_cached = 0;
    let meta_mask = if codes.meta_bits == 0 { usize::MAX } else { (1 << codes.meta_bits) - 1 };

    let (mut pos, mut x, mut y) = (0usize, 0usize, 0usize);
    let mut done_rows = 0;
    let mut g = codes.group_at(0, 0);
    // Grow `data` so a whole row and the longest copy fit.
    let grow = |data: &mut Vec<u32>, y: usize| {
        let need = ((y + 1) * w + MAX_COPY).min(total);
        if need > data.len() {
            data.resize((need + (1 << 16)).min(total), 0);
        }
    };
    grow(data, 0);
    while pos < total {
        if x & meta_mask == 0 {
            g = codes.group_at(x, y);
        }
        let code = read_symbol(table, g.t[0], br);
        if code < 256 {
            let argb = match g.literal {
                Some(lit) => lit | code << 8,
                None => {
                    let r = read_symbol(table, g.t[1], br);
                    br.fill();
                    let b = read_symbol(table, g.t[2], br);
                    let a = read_symbol(table, g.t[3], br);
                    a << 24 | r << 16 | code << 8 | b
                }
            };
            data[pos] = argb;
            pos += 1;
            x += 1;
            if x == w {
                x = 0;
                y += 1;
                grow(data, y);
            }
        } else if code < 256 + NUM_LENGTH_CODES as u32 {
            let len = prefix_value(code - 256, br);
            let dsym = read_symbol(table, g.t[4], br);
            br.fill();
            let dist = plane_distance(w, prefix_value(dsym, br));
            if dist > pos || len > total - pos {
                return Err(bad("bad backward reference"));
            }
            if dist >= len {
                data.copy_within(pos - dist..pos - dist + len, pos);
            } else {
                for i in pos..pos + len {
                    data[i] = data[i - dist];
                }
            }
            pos += len;
            x += len;
            if x >= w {
                y += x / w;
                x %= w;
                grow(data, y);
            }
            if pos < total {
                g = codes.group_at(x, y);
            }
        } else {
            let key = (code - 256 - NUM_LENGTH_CODES as u32) as usize;
            if key >= cache.len() {
                return Err(bad("bad colour cache index"));
            }
            while last_cached < pos {
                let p = data[last_cached];
                cache[(0x1E35_A7BDu32.wrapping_mul(p) >> cache_shift) as usize & cache_mask] = p;
                last_cached += 1;
            }
            data[pos] = cache[key];
            pos += 1;
            x += 1;
            if x == w {
                x = 0;
                y += 1;
                grow(data, y);
            }
        }
        if y >= done_rows + BAND_ROWS || (pos == total && done_rows < h) {
            check_overrun(br)?;
            cancel.check()?;
            let y1 = y.min(h);
            rows(data, done_rows, y1)?;
            done_rows = y1;
        }
    }
    check_overrun(br)
}

// ---------------------------------------------------------------------------
// Transforms

enum Transform {
    /// Predictor modes per tile, and the last output row (for the next band).
    Predictor { bits: u32, tiles: Vec<u32>, prev: Vec<u32> },
    /// Colour transform multipliers per tile.
    Color { bits: u32, tiles: Vec<u32> },
    SubtractGreen,
    /// A palette (padded to 256 colours with transparent black); `bits`
    /// gives how many pixels share one stored pixel (1 << bits).
    Index { bits: u32, width: usize, palette: Box<[u32; 256]> },
}

impl Transform {
    fn kind_id(&self) -> u32 {
        match self {
            Transform::Predictor { .. } => 0,
            Transform::Color { .. } => 1,
            Transform::SubtractGreen => 2,
            Transform::Index { .. } => 3,
        }
    }
}

fn read_transform(br: &mut BitReader, kind: u32, w: usize, h: usize) -> Result<Transform> {
    Ok(match kind {
        0 | 1 => {
            let bits = 2 + br.read(3);
            let tiles = decode_sub_image(br, w.div_ceil(1 << bits), h.div_ceil(1 << bits))?;
            if kind == 0 { Transform::Predictor { bits, tiles, prev: Vec::new() } } else { Transform::Color { bits, tiles } }
        }
        2 => Transform::SubtractGreen,
        _ => {
            let n = br.read(8) as usize + 1;
            let bits = match n {
                0..=2 => 3,
                3..=4 => 2,
                5..=16 => 1,
                _ => 0,
            };
            let colors = decode_sub_image(br, n, 1)?;
            let mut palette = Box::new([0u32; 256]);
            // Each colour is stored as the difference from the one before.
            let mut last = 0;
            for (p, &c) in palette.iter_mut().zip(&colors) {
                last = add_pixels(last, c);
                *p = last;
            }
            Transform::Index { bits, width: w, palette }
        }
    })
}

/// Two working buffers for one band of rows.
#[derive(Default)]
struct Band {
    a: Vec<u32>,
    b: Vec<u32>,
}

impl Band {
    /// Undo all transforms on `rows` (residual rows `y0..y0 + n`, `w`
    /// wide). The result is left in `self.a`.
    fn run(&mut self, transforms: &mut [Transform], rows: &[u32], mut w: usize, y0: usize, n: usize) {
        self.a.clear();
        self.a.extend_from_slice(rows);
        for t in transforms.iter_mut().rev() {
            match t {
                Transform::Predictor { bits, tiles, prev } => {
                    predict_rows(&mut self.a, w, y0, *bits, tiles, prev);
                    prev.clear();
                    prev.extend_from_slice(&self.a[(n - 1) * w..n * w]);
                }
                Transform::Color { bits, tiles } => color_rows(&mut self.a, w, y0, *bits, tiles),
                Transform::SubtractGreen => {
                    for p in self.a.iter_mut() {
                        let g = (*p >> 8) & 0xFF;
                        let rb = (*p & 0x00FF_00FF).wrapping_add(g << 16 | g);
                        *p = (*p & 0xFF00_FF00) | (rb & 0x00FF_00FF);
                    }
                }
                Transform::Index { bits, width, palette } => {
                    expand_rows(&self.a, &mut self.b, w, *width, n, *bits, palette);
                    std::mem::swap(&mut self.a, &mut self.b);
                    w = *width;
                }
            }
        }
    }
}

/// Per-channel sum modulo 256.
#[inline(always)]
fn add_pixels(a: u32, b: u32) -> u32 {
    let ag = (a & 0xFF00_FF00).wrapping_add(b & 0xFF00_FF00);
    let rb = (a & 0x00FF_00FF).wrapping_add(b & 0x00FF_00FF);
    (ag & 0xFF00_FF00) | (rb & 0x00FF_00FF)
}

#[inline(always)]
fn average2(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xFEFE_FEFE) >> 1).wrapping_add(a & b)
}

#[inline(always)]
fn channel(p: u32, s: u32) -> i32 {
    ((p >> s) & 0xFF) as i32
}

/// Mode 11: the one of T and L closer to the gradient estimate L + T - TL.
#[inline(always)]
fn select(t: u32, l: u32, tl: u32) -> u32 {
    let mut d = 0;
    for s in [0, 8, 16, 24] {
        let (a, b, c) = (channel(t, s), channel(l, s), channel(tl, s));
        d += (b - c).abs() - (a - c).abs();
    }
    if d <= 0 { t } else { l }
}

/// Mode 12: per channel clamp(a + b - c).
#[inline(always)]
fn clamp_add_sub_full(a: u32, b: u32, c: u32) -> u32 {
    let mut out = 0;
    for s in [0, 8, 16, 24] {
        let v = (channel(a, s) + channel(b, s) - channel(c, s)).clamp(0, 255) as u32;
        out |= v << s;
    }
    out
}

/// Mode 13: per channel clamp(a + (a - b) / 2).
#[inline(always)]
fn clamp_add_sub_half(a: u32, b: u32) -> u32 {
    let mut out = 0;
    for s in [0, 8, 16, 24] {
        let (x, y) = (channel(a, s), channel(b, s));
        out |= ((x + (x - y) / 2).clamp(0, 255) as u32) << s;
    }
    out
}

/// Add predictions to `row[x0..x1]` with one predictor. `up` is the row
/// above. For the last pixel of a row, the top-right pixel is the first
/// pixel of the current row.
#[inline(always)]
fn predict_run(row: &mut [u32], up: &[u32], x0: usize, x1: usize, f: impl Fn(u32, u32, u32, u32) -> u32) {
    let w = row.len();
    let up = &up[..w];
    let end = x1.min(w - 1);
    let mut left = row[x0 - 1];
    for x in x0..end {
        let p = add_pixels(row[x], f(left, up[x], up[x + 1], up[x - 1]));
        row[x] = p;
        left = p;
    }
    if x1 == w && end < w {
        row[w - 1] = add_pixels(row[w - 1], f(left, up[w - 1], row[0], up[w - 2]));
    }
}

/// Undo the predictor transform on the band `rows` (first row `y0`).
fn predict_rows(rows: &mut [u32], w: usize, y0: usize, bits: u32, tiles: &[u32], prev: &[u32]) {
    let tw = w.div_ceil(1 << bits);
    for (i, row_start) in (0..rows.len()).step_by(w).enumerate() {
        let y = y0 + i;
        let (done, rest) = rows.split_at_mut(row_start);
        let row = &mut rest[..w];
        if y == 0 {
            row[0] = add_pixels(row[0], 0xFF00_0000);
            for x in 1..w {
                row[x] = add_pixels(row[x], row[x - 1]);
            }
            continue;
        }
        let up = if i == 0 { prev } else { &done[row_start - w..] };
        row[0] = add_pixels(row[0], up[0]);
        if w == 1 {
            continue;
        }
        let trow = &tiles[(y >> bits) * tw..];
        let mut x = 1;
        while x < w {
            let x1 = (((x >> bits) + 1) << bits).min(w);
            let mode = (trow[x >> bits] >> 8) & 15;
            match mode {
                1 => predict_run(row, up, x, x1, |l, _, _, _| l),
                2 => predict_run(row, up, x, x1, |_, t, _, _| t),
                3 => predict_run(row, up, x, x1, |_, _, tr, _| tr),
                4 => predict_run(row, up, x, x1, |_, _, _, tl| tl),
                5 => predict_run(row, up, x, x1, |l, t, tr, _| average2(average2(l, tr), t)),
                6 => predict_run(row, up, x, x1, |l, _, _, tl| average2(l, tl)),
                7 => predict_run(row, up, x, x1, |l, t, _, _| average2(l, t)),
                8 => predict_run(row, up, x, x1, |_, t, _, tl| average2(tl, t)),
                9 => predict_run(row, up, x, x1, |_, t, tr, _| average2(t, tr)),
                10 => predict_run(row, up, x, x1, |l, t, tr, tl| average2(average2(l, tl), average2(t, tr))),
                11 => predict_run(row, up, x, x1, |l, t, _, tl| select(t, l, tl)),
                12 => predict_run(row, up, x, x1, |l, t, _, tl| clamp_add_sub_full(l, t, tl)),
                13 => predict_run(row, up, x, x1, |l, t, _, tl| clamp_add_sub_half(average2(l, t), tl)),
                // 0, and 14 and 15 which act like 0
                _ => {
                    for p in &mut row[x..x1] {
                        *p = add_pixels(*p, 0xFF00_0000);
                    }
                }
            }
            x = x1;
        }
    }
}

/// Undo the colour transform on the band `rows` (first row `y0`).
fn color_rows(rows: &mut [u32], w: usize, y0: usize, bits: u32, tiles: &[u32]) {
    let tw = w.div_ceil(1 << bits);
    let delta = |m: u32, c: u32| (i32::from(m as u8 as i8) * i32::from(c as u8 as i8)) >> 5;
    for (i, row) in rows.chunks_exact_mut(w).enumerate() {
        let trow = &tiles[((y0 + i) >> bits) * tw..];
        for (t, seg) in row.chunks_mut(1 << bits).enumerate() {
            let m = trow[t];
            let (g2r, g2b, r2b) = (m & 0xFF, (m >> 8) & 0xFF, (m >> 16) & 0xFF);
            for p in seg {
                let argb = *p;
                let g = argb >> 8;
                let r = ((argb >> 16) as i32 + delta(g2r, g)) as u32 & 0xFF;
                let b = ((argb as i32 + delta(g2b, g) + delta(r2b, r)) as u32) & 0xFF;
                *p = (argb & 0xFF00_FF00) | r << 16 | b;
            }
        }
    }
}

/// Undo colour indexing: `src` holds `n` rows of `pw` packed pixels; `dst`
/// gets `n` rows of `w` palette colours.
fn expand_rows(src: &[u32], dst: &mut Vec<u32>, pw: usize, w: usize, n: usize, bits: u32, palette: &[u32; 256]) {
    dst.clear();
    dst.resize(w * n, 0);
    if bits == 0 {
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = palette[((s >> 8) & 0xFF) as usize];
        }
        return;
    }
    let per = 1usize << bits;
    let bpp = 8 >> bits;
    let mask = (1u32 << bpp) - 1;
    for (drow, srow) in dst.chunks_exact_mut(w).zip(src.chunks_exact(pw)) {
        for (dchunk, &s) in drow.chunks_mut(per).zip(srow) {
            let mut v = (s >> 8) & 0xFF;
            for d in dchunk {
                *d = palette[(v & mask) as usize];
                v >>= bpp;
            }
        }
    }
}
