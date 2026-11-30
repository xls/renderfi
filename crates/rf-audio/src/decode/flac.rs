//! FLAC decoder (Free Lossless Audio Codec), written from the format
//! description at <https://xiph.org/flac/format.html> and RFC 9639.
//!
//! A FLAC file is the mark "fLaC", then metadata blocks, then audio frames.
//! Each frame holds one block of samples for all channels. Each channel of a
//! frame is a "subframe". A subframe stores a prediction (a guess made from the
//! samples before it) and a "residual" (the error of that guess), coded with
//! Rice codes (a short code for small numbers).
//!
//! Use [`decode`] to read a whole file, or [`FlacReader`] to read it frame by
//! frame.

use super::{DecodeError, Decoded};

/// Returns an error with the given message.
fn fail<T>(msg: &str) -> Result<T, DecodeError> {
    Err(DecodeError(msg.to_string()))
}

const CUT_OFF: &str = "FLAC file is cut off: the data ends too early";

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Stream facts from the STREAMINFO metadata block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlacInfo {
    pub sample_rate: u32,
    pub channels: u16,
    /// Bits per sample, 4 to 32.
    pub bits: u16,
    /// Number of frames (one sample per channel) in the file, when the file
    /// says it.
    pub total_frames: Option<u64>,
    /// Smallest block size in samples (the last block can be smaller).
    pub min_block: u16,
    /// Largest block size in samples.
    pub max_block: u16,
}

/// Returns true when the bytes start with the FLAC mark "fLaC". A leading
/// ID3v2 tag is skipped first.
pub fn is_flac(bytes: &[u8]) -> bool {
    let start = skip_id3v2(bytes);
    bytes.get(start..).is_some_and(|b| b.starts_with(b"fLaC"))
}

/// Decodes a whole FLAC file to interleaved f32 samples.
pub fn decode(bytes: &[u8]) -> Result<Decoded, DecodeError> {
    let mut reader = FlacReader::new(bytes)?;
    let info = reader.info();
    let channels = usize::from(info.channels);
    let scale = 1.0 / (1u64 << (info.bits - 1)) as f32;
    let mut samples = Vec::new();
    if let Some(total) = info.total_frames {
        // Do not trust the header with a huge size: limit the first guess.
        let guess = total
            .saturating_mul(channels as u64)
            .min(bytes.len() as u64 * 4);
        samples.reserve(guess as usize);
    }
    let mut block = Vec::new();
    let mut frames = 0u64;
    while let Some(n) = reader.next_frame(&mut block)? {
        frames += n as u64;
        samples.extend(block.iter().map(|&s| s as f32 * scale));
    }
    if let Some(total) = info.total_frames
        && frames < total
    {
        return Err(DecodeError(format!(
            "FLAC file is cut off: it should have {total} frames but has only {frames}"
        )));
    }
    Ok(Decoded {
        sample_rate: info.sample_rate,
        channels: info.channels,
        bits: info.bits,
        samples,
    })
}

/// Reads a FLAC file one frame at a time.
pub struct FlacReader<'a> {
    data: &'a [u8],
    /// Byte position of the next frame.
    pos: usize,
    info: FlacInfo,
    /// Frames (samples per channel) read so far.
    done: u64,
    /// One sample buffer per channel, used again for each frame.
    channels: Vec<Vec<i64>>,
    /// Check the CRC (checksum) of each frame. Tests turn this off to feed
    /// damaged data deeper into the decoder.
    check_crc: bool,
}

impl<'a> FlacReader<'a> {
    /// Reads the metadata blocks and stops at the first audio frame.
    pub fn new(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        let mut pos = skip_id3v2(bytes);
        if bytes.get(pos..pos + 4) != Some(b"fLaC".as_slice()) {
            return fail("not a FLAC file: the \"fLaC\" mark is missing");
        }
        pos += 4;
        let mut info = None;
        loop {
            let Some(head) = bytes.get(pos..pos + 4) else {
                return fail(CUT_OFF);
            };
            let last = head[0] & 0x80 != 0;
            let kind = head[0] & 0x7f;
            let len = usize::from(head[1]) << 16 | usize::from(head[2]) << 8 | usize::from(head[3]);
            pos += 4;
            let Some(body) = bytes.get(pos..pos + len) else {
                return fail(CUT_OFF);
            };
            match kind {
                0 if info.is_some() => return fail("FLAC file has two STREAMINFO blocks"),
                0 => info = Some(parse_streaminfo(body)?),
                127 => return fail("FLAC metadata block has the invalid type 127"),
                _ if info.is_none() => return fail("FLAC file must start with a STREAMINFO block"),
                // Other blocks (tags, pictures, seek tables, padding) are skipped.
                _ => {}
            }
            pos += len;
            if last {
                break;
            }
        }
        let Some(info) = info else {
            return fail("FLAC file has no STREAMINFO block");
        };
        let channels = vec![Vec::new(); usize::from(info.channels)];
        Ok(Self {
            data: bytes,
            pos,
            info,
            done: 0,
            channels,
            check_crc: true,
        })
    }

    /// Stream facts from STREAMINFO.
    pub fn info(&self) -> FlacInfo {
        self.info
    }

    /// Decodes the next frame into `out` as interleaved integer samples.
    /// Returns the number of frames (samples per channel), or `None` at the
    /// end of the stream.
    pub fn next_frame(&mut self, out: &mut Vec<i32>) -> Result<Option<usize>, DecodeError> {
        out.clear();
        if self
            .info
            .total_frames
            .is_some_and(|total| self.done >= total)
        {
            return Ok(None);
        }
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        // The end: no data, an ID3v1 tag, or zero bytes after the last frame.
        if rest.is_empty()
            || (rest.len() == 128 && rest.starts_with(b"TAG"))
            || rest.iter().all(|&b| b == 0)
        {
            return Ok(None);
        }
        let head = parse_frame_header(rest, &self.info)?;
        if self.check_crc && crc8(&rest[..head.len - 1]) != rest[head.len - 1] {
            return fail("FLAC frame header checksum (CRC-8) is wrong: the file is damaged");
        }
        let n = head.block_size;
        let mut bits = BitReader::new(&rest[head.len..]);
        for (ch, buf) in self.channels.iter_mut().enumerate() {
            // The side channel (left minus right) needs one more bit.
            let side = matches!((head.channel_code, ch), (8, 1) | (9, 0) | (10, 1));
            buf.resize(n, 0);
            decode_subframe(&mut bits, head.bits + u32::from(side), &mut buf[..n])?;
        }
        bits.align();
        let end = head.len + bits.byte_pos();
        let Some(crc) = rest.get(end..end + 2) else {
            return fail(CUT_OFF);
        };
        if self.check_crc && crc16(&rest[..end]) != u16::from_be_bytes([crc[0], crc[1]]) {
            return fail("FLAC frame checksum (CRC-16) is wrong: the file is damaged");
        }
        write_output(head.channel_code, &mut self.channels, n, out);
        self.pos += end + 2;
        self.done += n as u64;
        Ok(Some(n))
    }
}

// ---------------------------------------------------------------------------
// Metadata
// ---------------------------------------------------------------------------

/// Returns the length of an ID3v2 tag at the start, or 0 when there is none.
fn skip_id3v2(bytes: &[u8]) -> usize {
    match bytes {
        [b'I', b'D', b'3', _, _, flags, s0, s1, s2, s3, ..] => {
            // The size uses 7 bits per byte ("syncsafe").
            let size = (usize::from(*s0 & 0x7f) << 21)
                | (usize::from(*s1 & 0x7f) << 14)
                | (usize::from(*s2 & 0x7f) << 7)
                | usize::from(*s3 & 0x7f);
            let footer = if flags & 0x10 != 0 { 10 } else { 0 };
            10 + size + footer
        }
        _ => 0,
    }
}

fn parse_streaminfo(b: &[u8]) -> Result<FlacInfo, DecodeError> {
    if b.len() < 34 {
        return fail("FLAC STREAMINFO block is too short");
    }
    let min_block = u16::from_be_bytes([b[0], b[1]]);
    let max_block = u16::from_be_bytes([b[2], b[3]]);
    let mut x = [0u8; 8];
    x.copy_from_slice(&b[10..18]);
    let x = u64::from_be_bytes(x);
    let sample_rate = (x >> 44) as u32;
    let channels = ((x >> 41) & 7) as u16 + 1;
    let bits = ((x >> 36) & 31) as u16 + 1;
    let total = x & 0xf_ffff_ffff;
    if sample_rate == 0 {
        return fail("FLAC sample rate is zero");
    }
    if bits < 4 {
        return fail("FLAC files need at least 4 bits per sample");
    }
    let total_frames = if total == 0 { None } else { Some(total) };
    Ok(FlacInfo {
        sample_rate,
        channels,
        bits,
        total_frames,
        min_block,
        max_block,
    })
}

// ---------------------------------------------------------------------------
// Frame header
// ---------------------------------------------------------------------------

struct FrameHeader {
    block_size: usize,
    /// 0-7: independent channels, 8: left/side, 9: right/side, 10: mid/side.
    channel_code: u8,
    bits: u32,
    /// Header length in bytes, with the CRC-8 byte.
    len: usize,
}

fn parse_frame_header(d: &[u8], info: &FlacInfo) -> Result<FrameHeader, DecodeError> {
    if d.len() < 4 {
        return fail(CUT_OFF);
    }
    // 14-bit sync code 0x3FFE, then a reserved 0 bit, then the blocking strategy.
    if d[0] != 0xff || d[1] & 0xfe != 0xf8 {
        return fail("FLAC frame sync code is missing: the file is damaged");
    }
    let variable = d[1] & 1 != 0;
    let size_code = d[2] >> 4;
    let rate_code = d[2] & 15;
    let channel_code = d[3] >> 4;
    let bits_code = (d[3] >> 1) & 7;
    if d[3] & 1 != 0 {
        return fail("FLAC frame header has a reserved bit set");
    }

    // The frame number (fixed block size) or first sample number (variable
    // block size), coded like UTF-8: the count of leading 1 bits in the first
    // byte gives the count of extra bytes.
    let get = |i: usize| {
        d.get(i)
            .copied()
            .ok_or_else(|| DecodeError(CUT_OFF.to_string()))
    };
    let first = get(4)?;
    let extra = match first.leading_ones() {
        0 => 0,
        n @ 2..=7 => n as usize - 1,
        _ => return fail("FLAC frame number is badly coded"),
    };
    if extra > 6 || (!variable && extra > 5) {
        return fail("FLAC frame number is too long");
    }
    for i in 0..extra {
        if get(5 + i)? & 0xc0 != 0x80 {
            return fail("FLAC frame number is badly coded");
        }
    }
    let mut p = 5 + extra;

    let block_size = match size_code {
        0 => return fail("FLAC frame uses a reserved block size code"),
        1 => 192,
        2..=5 => 576 << (size_code - 2),
        6 => {
            p += 1;
            usize::from(get(p - 1)?) + 1
        }
        7 => {
            p += 2;
            usize::from(u16::from_be_bytes([get(p - 2)?, get(p - 1)?])) + 1
        }
        _ => 256 << (size_code - 8),
    };

    let sample_rate = match rate_code {
        0 => info.sample_rate,
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8_000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12 => {
            p += 1;
            u32::from(get(p - 1)?) * 1000
        }
        13 => {
            p += 2;
            u32::from(u16::from_be_bytes([get(p - 2)?, get(p - 1)?]))
        }
        14 => {
            p += 2;
            u32::from(u16::from_be_bytes([get(p - 2)?, get(p - 1)?])) * 10
        }
        _ => return fail("FLAC frame uses an invalid sample rate code"),
    };

    let bits = match bits_code {
        0 => u32::from(info.bits),
        1 => 8,
        2 => 12,
        3 => return fail("FLAC frame uses a reserved sample size code"),
        4 => 16,
        5 => 20,
        6 => 24,
        _ => 32,
    };

    let channels = match channel_code {
        0..=7 => channel_code + 1,
        8..=10 => 2,
        _ => return fail("FLAC frame uses a reserved channel code"),
    };

    get(p)?; // The CRC-8 byte must be there.
    if u16::from(channels) != info.channels {
        return fail("FLAC frame has a different channel count than the stream");
    }
    if bits != u32::from(info.bits) {
        return fail("FLAC frame has a different sample size than the stream");
    }
    if sample_rate != info.sample_rate {
        return fail("FLAC frame has a different sample rate than the stream");
    }
    Ok(FrameHeader {
        block_size,
        channel_code,
        bits,
        len: p + 1,
    })
}

// ---------------------------------------------------------------------------
// Subframes
// ---------------------------------------------------------------------------

/// Decodes one channel of a frame into `out` (block size long).
/// `bps` is the bits per sample of this subframe.
fn decode_subframe(br: &mut BitReader, bps: u32, out: &mut [i64]) -> Result<(), DecodeError> {
    let head = br.read_bits(8)?;
    if head & 0x80 != 0 {
        return fail("FLAC subframe padding bit is not zero");
    }
    let kind = (head >> 1) & 0x3f;
    // "Wasted bits": low bits that are zero in every sample. They are not
    // stored; we shift them back in at the end.
    let wasted = if head & 1 != 0 {
        br.read_unary()? + 1
    } else {
        0
    };
    if wasted >= bps {
        return fail("FLAC subframe has more wasted bits than sample bits");
    }
    let bps = bps - wasted;
    match kind {
        // Constant: one value for the whole block.
        0 => out.fill(br.read_signed(bps)?),
        // Verbatim: every sample stored as is.
        1 => {
            for o in out.iter_mut() {
                *o = br.read_signed(bps)?;
            }
        }
        // Fixed predictor of order 0 to 4.
        8..=12 => {
            let order = (kind - 8) as usize;
            read_warm_up(br, bps, order, out)?;
            read_residual(br, order, out)?;
            restore_fixed(order, out);
        }
        // LPC: a linear predictor with coefficients stored in the file.
        32..=63 => {
            let order = (kind - 31) as usize;
            read_warm_up(br, bps, order, out)?;
            let precision = br.read_bits(4)? as u32 + 1;
            if precision == 16 {
                return fail("FLAC LPC subframe uses an invalid coefficient precision");
            }
            let shift = br.read_signed(5)?;
            if shift < 0 {
                return fail("FLAC LPC subframe has a negative shift");
            }
            let mut coefs = [0i64; 32];
            for c in &mut coefs[..order] {
                *c = br.read_signed(precision)?;
            }
            read_residual(br, order, out)?;
            restore_lpc(order, &coefs, shift as u32, out);
        }
        _ => return fail("FLAC subframe uses a reserved type"),
    }
    if wasted > 0 {
        for o in out.iter_mut() {
            *o = o.wrapping_shl(wasted);
        }
    }
    Ok(())
}

/// Reads the first `order` samples, which are stored as is.
fn read_warm_up(
    br: &mut BitReader,
    bps: u32,
    order: usize,
    out: &mut [i64],
) -> Result<(), DecodeError> {
    let Some(warm) = out.get_mut(..order) else {
        return fail("FLAC predictor order is larger than the block");
    };
    for w in warm {
        *w = br.read_signed(bps)?;
    }
    Ok(())
}

/// Reads the residual into `out[order..]`. The block is split into 2^p
/// partitions, each with its own Rice parameter. The first partition is
/// shorter by `order` samples (the warm-up samples).
fn read_residual(br: &mut BitReader, order: usize, out: &mut [i64]) -> Result<(), DecodeError> {
    let (param_bits, escape) = match br.read_bits(2)? {
        0 => (4, 15),
        1 => (5, 31),
        _ => return fail("FLAC residual uses a reserved coding method"),
    };
    let porder = br.read_bits(4)? as u32;
    let n = out.len();
    let parts = 1usize << porder;
    if !n.is_multiple_of(parts) {
        return fail("FLAC block size does not split into the residual partitions");
    }
    let part_len = n >> porder;
    if part_len < order {
        return fail("FLAC residual partition is shorter than the predictor order");
    }
    let mut start = order;
    for p in 0..parts {
        let end = (p + 1) * part_len;
        let dst = &mut out[start..end];
        let k = br.read_bits(param_bits)? as u32;
        if k == escape {
            // Escape: the values are stored as plain signed numbers.
            let raw = br.read_bits(5)? as u32;
            if raw == 0 {
                dst.fill(0);
            } else {
                for d in dst.iter_mut() {
                    *d = br.read_signed(raw)?;
                }
            }
        } else {
            br.read_rice(k, dst)?;
        }
        start = end;
    }
    Ok(())
}

/// Turns residuals into samples with a fixed predictor. The warm-up samples
/// are already in place. Wrapping math keeps damaged input from panicking.
fn restore_fixed(order: usize, out: &mut [i64]) {
    if out.len() <= order {
        return;
    }
    match order {
        1 => {
            let mut a = out[0];
            for x in &mut out[1..] {
                a = x.wrapping_add(a);
                *x = a;
            }
        }
        2 => {
            let (mut a, mut b) = (out[1], out[0]);
            for x in &mut out[2..] {
                let s = x.wrapping_add(a.wrapping_mul(2)).wrapping_sub(b);
                *x = s;
                b = a;
                a = s;
            }
        }
        3 => {
            let (mut a, mut b, mut c) = (out[2], out[1], out[0]);
            for x in &mut out[3..] {
                let p = a.wrapping_sub(b).wrapping_mul(3).wrapping_add(c);
                let s = x.wrapping_add(p);
                *x = s;
                c = b;
                b = a;
                a = s;
            }
        }
        4 => {
            let (mut a, mut b, mut c, mut d) = (out[3], out[2], out[1], out[0]);
            for x in &mut out[4..] {
                let p = a
                    .wrapping_add(c)
                    .wrapping_mul(4)
                    .wrapping_sub(b.wrapping_mul(6))
                    .wrapping_sub(d);
                let s = x.wrapping_add(p);
                *x = s;
                d = c;
                c = b;
                b = a;
                a = s;
            }
        }
        _ => {}
    }
}

/// Turns residuals into samples with an LPC predictor:
/// sample[i] = residual[i] + (sum of coef[j] * sample[i-1-j]) >> shift.
fn restore_lpc(order: usize, coefs: &[i64; 32], shift: u32, out: &mut [i64]) {
    macro_rules! dispatch {
        ($($n:literal)*) => {
            match order {
                $($n => restore_lpc_n::<$n>(coefs, shift, out),)*
                _ => {}
            }
        };
    }
    dispatch!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32);
}

/// LPC restore for a known order, so the compiler can unroll the inner loop.
fn restore_lpc_n<const N: usize>(coefs: &[i64; 32], shift: u32, out: &mut [i64]) {
    // Reverse the coefficients so they line up with the window of the N
    // samples before sample i, oldest first.
    let mut c = [0i64; N];
    for (j, cj) in c.iter_mut().enumerate() {
        *cj = coefs[N - 1 - j];
    }
    for i in N..out.len() {
        let Ok(win) = <&[i64; N]>::try_from(&out[i - N..i]) else {
            return;
        };
        let mut sum = 0i64;
        for (a, b) in c.iter().zip(win) {
            sum = sum.wrapping_add(a.wrapping_mul(*b));
        }
        out[i] = out[i].wrapping_add(sum >> shift);
    }
}

/// Undoes the stereo coding and writes interleaved samples to `out`.
fn write_output(channel_code: u8, chans: &mut [Vec<i64>], n: usize, out: &mut Vec<i32>) {
    if let [a, b] = chans {
        let (a, b) = (&mut a[..n], &mut b[..n]);
        match channel_code {
            // Left and side (side = left - right).
            8 => {
                for (l, s) in a.iter().zip(b.iter_mut()) {
                    *s = l.wrapping_sub(*s);
                }
            }
            // Side and right.
            9 => {
                for (s, r) in a.iter_mut().zip(b.iter()) {
                    *s = s.wrapping_add(*r);
                }
            }
            // Mid and side. Mid lost its lowest bit; side has it.
            10 => {
                for (m, s) in a.iter_mut().zip(b.iter_mut()) {
                    let mid = m.wrapping_shl(1) | (*s & 1);
                    let left = mid.wrapping_add(*s) >> 1;
                    let right = mid.wrapping_sub(*s) >> 1;
                    *m = left;
                    *s = right;
                }
            }
            _ => {}
        }
        out.reserve(2 * n);
        out.extend(
            a.iter()
                .zip(b.iter())
                .flat_map(|(&l, &r)| [l as i32, r as i32]),
        );
        return;
    }
    let count = chans.len();
    out.resize(n * count, 0);
    for (c, buf) in chans.iter().enumerate() {
        for (o, &s) in out[c..].iter_mut().step_by(count).zip(&buf[..n]) {
            *o = s as i32;
        }
    }
}

// ---------------------------------------------------------------------------
// Bit reader
// ---------------------------------------------------------------------------

/// Reads bits from the most significant bit down. It keeps up to 64 bits in
/// `cache`, top-aligned. `nbits` says how many of them are valid. Bits below
/// the valid ones are either zero or the true next bits of the data, so
/// filling the cache again with OR is always correct.
struct BitReader<'a> {
    data: &'a [u8],
    /// Next byte to load into the cache.
    pos: usize,
    cache: u64,
    nbits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            cache: 0,
            nbits: 0,
        }
    }

    /// Fills the cache to at least 56 bits when the data allows it.
    #[inline(always)]
    fn refill(&mut self) {
        if self.nbits > 56 {
            return;
        }
        if let Some(chunk) = self.data.get(self.pos..).and_then(|s| s.first_chunk::<8>()) {
            // Fast path: load 8 bytes at once and keep the whole bytes that fit.
            self.cache |= u64::from_be_bytes(*chunk) >> self.nbits;
            let added = (63 - self.nbits) >> 3;
            self.pos += added as usize;
            self.nbits += added * 8;
        } else {
            while self.nbits <= 56 && self.pos < self.data.len() {
                self.cache |= u64::from(self.data[self.pos]) << (56 - self.nbits);
                self.pos += 1;
                self.nbits += 8;
            }
        }
    }

    /// Reads `n` bits (0 to 32) as an unsigned number.
    #[inline(always)]
    fn read_bits(&mut self, n: u32) -> Result<u64, DecodeError> {
        if self.nbits < n {
            self.refill();
            if self.nbits < n {
                return fail(CUT_OFF);
            }
        }
        // Two shifts so that n = 0 works (a shift by 64 is not allowed).
        let v = (self.cache >> 1) >> (63 - n);
        self.cache <<= n;
        self.nbits -= n;
        Ok(v)
    }

    /// Reads an `n`-bit two's complement signed number (1 to 33 bits).
    #[inline(always)]
    fn read_signed(&mut self, n: u32) -> Result<i64, DecodeError> {
        if n > 32 {
            let high = self.read_signed(n - 32)?;
            let low = self.read_bits(32)? as i64;
            return Ok((high << 32) | low);
        }
        let v = self.read_bits(n)?;
        Ok(((v << (64 - n)) as i64) >> (64 - n))
    }

    /// Counts 0 bits up to the next 1 bit, and skips that 1 bit too.
    fn read_unary(&mut self) -> Result<u32, DecodeError> {
        let mut count = 0u32;
        loop {
            if self.nbits == 0 {
                self.refill();
                if self.nbits == 0 {
                    return fail(CUT_OFF);
                }
            }
            let zeros = self.cache.leading_zeros();
            if zeros < self.nbits {
                self.cache = (self.cache << zeros) << 1;
                self.nbits -= zeros + 1;
                return count
                    .checked_add(zeros)
                    .ok_or_else(|| DecodeError(BAD_RICE.to_string()));
            }
            count = count
                .checked_add(self.nbits)
                .ok_or_else(|| DecodeError(BAD_RICE.to_string()))?;
            self.cache = 0;
            self.nbits = 0;
        }
    }

    /// Reads Rice coded signed values with parameter `k` into `out`.
    /// A Rice code is a unary count q, then k plain bits; the number is
    /// (q << k) | bits. A zigzag step maps it to signed: 0, -1, 1, -2, ...
    #[inline]
    fn read_rice(&mut self, k: u32, out: &mut [i64]) -> Result<(), DecodeError> {
        for o in out.iter_mut() {
            if self.nbits < 48 {
                self.refill();
            }
            let zeros = self.cache.leading_zeros();
            let total = zeros + 1 + k;
            let v = if total <= self.nbits {
                // Fast path: the whole code is in the cache.
                let rest = (self.cache << zeros) << 1;
                let low = (rest >> 1) >> (63 - k);
                self.cache = rest << k;
                self.nbits -= total;
                (u64::from(zeros) << k) | low
            } else {
                let q = u64::from(self.read_unary()?);
                let low = self.read_bits(k)?;
                if q > u64::from(u32::MAX) >> k {
                    return fail(BAD_RICE);
                }
                (q << k) | low
            };
            if v > u64::from(u32::MAX) {
                return fail(BAD_RICE);
            }
            *o = ((v >> 1) as i64) ^ -((v & 1) as i64);
        }
        Ok(())
    }

    /// Skips bits up to the next byte boundary.
    fn align(&mut self) {
        let r = self.nbits % 8;
        self.cache <<= r;
        self.nbits -= r;
    }

    /// Byte position of the read point. Only valid after `align`.
    fn byte_pos(&self) -> usize {
        self.pos - (self.nbits / 8) as usize
    }
}

const BAD_RICE: &str = "FLAC residual value is too large: the file is damaged";

// ---------------------------------------------------------------------------
// Checksums
// ---------------------------------------------------------------------------

/// CRC-8 with polynomial x^8 + x^2 + x + 1, start value 0.
fn crc8(data: &[u8]) -> u8 {
    data.iter().fold(0, |c, &b| CRC8[usize::from(c ^ b)])
}

/// CRC-16 with polynomial x^16 + x^15 + x^2 + 1, start value 0. It works on
/// 8 bytes per step with 8 tables ("slicing by 8"), which is much faster than
/// one byte per step.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    let (chunks, rest) = data.as_chunks::<8>();
    for c in chunks {
        let t = &CRC16;
        crc = t[7][usize::from(c[0] ^ (crc >> 8) as u8)]
            ^ t[6][usize::from(c[1] ^ crc as u8)]
            ^ t[5][usize::from(c[2])]
            ^ t[4][usize::from(c[3])]
            ^ t[3][usize::from(c[4])]
            ^ t[2][usize::from(c[5])]
            ^ t[1][usize::from(c[6])]
            ^ t[0][usize::from(c[7])];
    }
    for &b in rest {
        crc = (crc << 8) ^ CRC16[0][usize::from((crc >> 8) as u8 ^ b)];
    }
    crc
}

static CRC8: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u8;
        let mut j = 0;
        while j < 8 {
            c = if c & 0x80 != 0 {
                (c << 1) ^ 0x07
            } else {
                c << 1
            };
            j += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// CRC16[k][b] is the CRC of byte b followed by k zero bytes.
static CRC16: [[u16; 256]; 8] = {
    let mut t = [[0u16; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u16) << 8;
        let mut j = 0;
        while j < 8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x8005
            } else {
                c << 1
            };
            j += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = t[k - 1][i];
            t[k][i] = (prev << 8) ^ t[0][(prev >> 8) as usize];
            i += 1;
        }
        k += 1;
    }
    t
};

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // --- Test signals ---------------------------------------------------

    /// Small fast random number maker (xorshift64).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Signal {
        Sine,
        Noise,
        Silence,
        Square,
        Mix,
        /// A sine with the low 3 bits zero, for the wasted bits path.
        Wasted,
        /// Full scale up and down every sample.
        Extremes,
    }

    const SIGNALS: [Signal; 7] = [
        Signal::Sine,
        Signal::Noise,
        Signal::Silence,
        Signal::Square,
        Signal::Mix,
        Signal::Wasted,
        Signal::Extremes,
    ];

    /// Makes interleaved samples that fit in `bits` bits.
    fn signal(kind: Signal, frames: usize, channels: usize, bits: u32, seed: u64) -> Vec<i32> {
        let max = ((1i64 << (bits - 1)) - 1) as f64;
        let min = -(1i64 << (bits - 1));
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut out = Vec::with_capacity(frames * channels);
        for i in 0..frames {
            for c in 0..channels {
                let t = i as f64 / 44_100.0;
                let f = 220.0 * (c + 1) as f64;
                let v: i64 = match kind {
                    Signal::Sine => ((t * f * std::f64::consts::TAU).sin() * max * 0.9) as i64,
                    Signal::Noise => (rng.next() as i64) >> (64 - bits),
                    Signal::Silence => 0,
                    Signal::Square => {
                        if (i / (50 + c * 7)) % 2 == 0 {
                            (max * 0.7) as i64
                        } else {
                            -(max * 0.7) as i64
                        }
                    }
                    Signal::Mix => {
                        let s = (t * f * std::f64::consts::TAU).sin() * max * 0.5;
                        let noise = ((rng.next() as i64) >> (64 - bits)) / 16;
                        s as i64 + noise
                    }
                    Signal::Wasted => {
                        let s = ((t * f * std::f64::consts::TAU).sin() * max * 0.8) as i64;
                        s & !7
                    }
                    Signal::Extremes => {
                        if (i + c) % 2 == 0 {
                            max as i64
                        } else {
                            min
                        }
                    }
                };
                out.push(v.clamp(min, max as i64) as i32);
            }
        }
        out
    }

    // --- A small FLAC encoder ------------------------------------------

    struct BitWriter {
        bytes: Vec<u8>,
        cur: u8,
        n: u32,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                bytes: Vec::new(),
                cur: 0,
                n: 0,
            }
        }

        fn put(&mut self, v: u64, bits: u32) {
            for i in (0..bits).rev() {
                self.cur = (self.cur << 1) | ((v >> i) & 1) as u8;
                self.n += 1;
                if self.n == 8 {
                    self.bytes.push(self.cur);
                    self.cur = 0;
                    self.n = 0;
                }
            }
        }

        fn put_signed(&mut self, v: i64, bits: u32) {
            let mask = if bits == 64 { !0 } else { (1u64 << bits) - 1 };
            self.put(v as u64 & mask, bits);
        }

        fn put_unary(&mut self, zeros: u64) {
            for _ in 0..zeros {
                self.put(0, 1);
            }
            self.put(1, 1);
        }

        fn align(&mut self) {
            while self.n != 0 {
                self.put(0, 1);
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Stereo {
        Independent,
        LeftSide,
        RightSide,
        MidSide,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Sub {
        Verbatim,
        Fixed(usize),
        /// LPC with order, coefficient precision and shift.
        Lpc(usize, u32, u32),
        /// Constant when possible, else the best fixed order or verbatim.
        Auto,
    }

    #[derive(Clone, Debug)]
    struct Opts {
        /// Block sizes, used in turn. More than one size means variable
        /// block size frames.
        blocks: Vec<usize>,
        stereo: Stereo,
        sub: Sub,
        max_porder: u32,
        /// Store every odd partition with an escape code.
        escape: bool,
        /// Always use 5-bit Rice parameters.
        rice5: bool,
        /// Add PADDING and APPLICATION blocks after STREAMINFO.
        extra_meta: bool,
    }

    impl Default for Opts {
        fn default() -> Self {
            Self {
                blocks: vec![4096],
                stereo: Stereo::Independent,
                sub: Sub::Auto,
                max_porder: 6,
                escape: false,
                rice5: false,
                extra_meta: false,
            }
        }
    }

    fn encode(samples: &[i32], channels: usize, bits: u32, rate: u32, o: &Opts) -> Vec<u8> {
        let total = samples.len() / channels;
        let mut out = b"fLaC".to_vec();
        // STREAMINFO.
        let min_b = *o.blocks.iter().min().unwrap() as u64;
        let max_b = *o.blocks.iter().max().unwrap() as u64;
        let mut w = BitWriter::new();
        w.put(u64::from(!o.extra_meta), 1);
        w.put(0, 7);
        w.put(34, 24);
        w.put(min_b.min(65_535), 16);
        w.put(max_b.min(65_535), 16);
        w.put(0, 24);
        w.put(0, 24);
        w.put(u64::from(rate), 20);
        w.put(channels as u64 - 1, 3);
        w.put(u64::from(bits) - 1, 5);
        w.put(total as u64, 36);
        w.put(0, 64);
        w.put(0, 64);
        out.extend(&w.bytes);
        if o.extra_meta {
            out.extend([1, 0, 0, 10]);
            out.extend([0u8; 10]);
            out.extend([0x80 | 2, 0, 0, 6]);
            out.extend(b"test!!");
        }

        let variable = o.blocks.len() > 1;
        let mut pos = 0;
        let mut index = 0;
        while pos < total {
            let n = o.blocks[index % o.blocks.len()].min(total - pos);
            let frame = &samples[pos * channels..(pos + n) * channels];
            out.extend(encode_frame(
                frame,
                channels,
                bits,
                rate,
                o,
                variable,
                if variable { pos } else { index },
            ));
            pos += n;
            index += 1;
        }
        out
    }

    /// Codes a number like UTF-8 (up to 7 bytes, 36 bits).
    fn utf8_number(v: u64) -> Vec<u8> {
        if v < 0x80 {
            return vec![v as u8];
        }
        // With `extra` continuation bytes there are 6 * extra bits in them
        // and 6 - extra bits in the first byte.
        let mut extra = 1;
        while extra < 6 && v >= 1u64 << (6 * extra + 6 - extra) {
            extra += 1;
        }
        let mut out = vec![0u8; extra + 1];
        for (i, o) in out.iter_mut().enumerate().skip(1) {
            *o = 0x80 | ((v >> (6 * (extra - i))) & 0x3f) as u8;
        }
        let lead = (0xff00u16 >> (extra + 1)) as u8;
        out[0] = lead | (v >> (6 * extra)) as u8;
        out
    }

    fn encode_frame(
        frame: &[i32],
        channels: usize,
        bits: u32,
        rate: u32,
        o: &Opts,
        variable: bool,
        number: usize,
    ) -> Vec<u8> {
        let n = frame.len() / channels;
        let mut h = vec![0xff, 0xf8 | u8::from(variable)];
        let (size_code, size_extra): (u8, Vec<u8>) = match n {
            192 => (1, vec![]),
            576 => (2, vec![]),
            1152 => (3, vec![]),
            2304 => (4, vec![]),
            4608 => (5, vec![]),
            256 | 512 | 1024 | 2048 | 4096 | 8192 | 16384 | 32768 => {
                (n.trailing_zeros() as u8, vec![])
            }
            1..=256 => (6, vec![(n - 1) as u8]),
            _ => (7, ((n - 1) as u16).to_be_bytes().to_vec()),
        };
        let table = [
            88_200, 176_400, 192_000, 8000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000,
        ];
        let (rate_code, rate_extra): (u8, Vec<u8>) =
            if let Some(i) = table.iter().position(|&r| r == rate) {
                (i as u8 + 1, vec![])
            } else if rate.is_multiple_of(1000) && rate / 1000 < 256 {
                (12, vec![(rate / 1000) as u8])
            } else if rate < 65536 {
                (13, (rate as u16).to_be_bytes().to_vec())
            } else if rate.is_multiple_of(10) && rate / 10 < 65536 {
                (14, ((rate / 10) as u16).to_be_bytes().to_vec())
            } else {
                (0, vec![])
            };
        h.push(size_code << 4 | rate_code);
        let stereo = if channels == 2 {
            o.stereo
        } else {
            Stereo::Independent
        };
        let ch_code = match stereo {
            Stereo::Independent => channels as u8 - 1,
            Stereo::LeftSide => 8,
            Stereo::RightSide => 9,
            Stereo::MidSide => 10,
        };
        let bits_code = match bits {
            8 => 1,
            12 => 2,
            16 => 4,
            20 => 5,
            24 => 6,
            32 => 7,
            _ => 0,
        };
        h.push(ch_code << 4 | bits_code << 1);
        h.extend(utf8_number(number as u64));
        h.extend(size_extra);
        h.extend(rate_extra);
        h.push(crc8(&h));

        // Split the channels and apply the stereo coding.
        let chan = |c: usize| -> Vec<i64> {
            frame
                .iter()
                .skip(c)
                .step_by(channels)
                .map(|&s| i64::from(s))
                .collect()
        };
        let list: Vec<(Vec<i64>, u32)> = if stereo == Stereo::Independent {
            (0..channels).map(|c| (chan(c), bits)).collect()
        } else {
            let (l, r) = (chan(0), chan(1));
            let side: Vec<i64> = l.iter().zip(&r).map(|(a, b)| a - b).collect();
            match stereo {
                Stereo::LeftSide => vec![(l, bits), (side, bits + 1)],
                Stereo::RightSide => vec![(side, bits + 1), (r, bits)],
                _ => {
                    let mid = l.iter().zip(&r).map(|(a, b)| (a + b) >> 1).collect();
                    vec![(mid, bits), (side, bits + 1)]
                }
            }
        };

        let mut w = BitWriter::new();
        for &b in &h {
            w.put(u64::from(b), 8);
        }
        for (x, bps) in &list {
            encode_subframe(&mut w, x, *bps, o);
        }
        w.align();
        let crc = crc16(&w.bytes);
        w.put(u64::from(crc), 16);
        w.bytes
    }

    fn zigzag(r: i64) -> u64 {
        ((r << 1) ^ (r >> 63)) as u64
    }

    /// Fixed predictor residual of the given order.
    fn fixed_residual(y: &[i64], order: usize) -> Vec<i64> {
        let mut r = y.to_vec();
        for i in order..y.len() {
            let p = match order {
                0 => 0,
                1 => y[i - 1],
                2 => 2 * y[i - 1] - y[i - 2],
                3 => 3 * y[i - 1] - 3 * y[i - 2] + y[i - 3],
                _ => 4 * y[i - 1] - 6 * y[i - 2] + 4 * y[i - 3] - y[i - 4],
            };
            r[i] = y[i] - p;
        }
        r
    }

    /// Rice cost estimate of a residual (in bits), with one parameter.
    fn rice_cost(res: &[i64]) -> u64 {
        let vals: Vec<u64> = res.iter().map(|&r| zigzag(r)).collect();
        if vals.iter().any(|&v| v > u64::from(u32::MAX)) {
            return u64::MAX;
        }
        (0..31)
            .map(|k| vals.iter().map(|v| (v >> k) + 1 + k).sum::<u64>())
            .min()
            .unwrap_or(0)
    }

    fn encode_subframe(w: &mut BitWriter, x: &[i64], bps: u32, o: &Opts) {
        let n = x.len();
        let or = x.iter().fold(0, |a, &v| a | v);
        let wasted = if or == 0 {
            0
        } else {
            or.trailing_zeros().min(bps - 1)
        };
        let y: Vec<i64> = x.iter().map(|v| v >> wasted).collect();
        let b = bps - wasted;
        let constant = y.iter().all(|&v| v == y[0]);

        // Pick the subframe type.
        let mut sub = o.sub;
        if sub == Sub::Auto && !constant {
            let mut best = (n as u64 * u64::from(b), Sub::Verbatim);
            for order in 0..=4.min(n) {
                let cost = rice_cost(&fixed_residual(&y, order)[order..]);
                if cost < best.0 {
                    best = (cost, Sub::Fixed(order));
                }
            }
            sub = best.1;
        }
        if let Sub::Fixed(order) = sub
            && order > n
        {
            sub = Sub::Verbatim;
        }
        if let Sub::Lpc(order, _, _) = sub
            && order >= n
        {
            sub = Sub::Verbatim;
        }
        let kind = match sub {
            Sub::Auto => 0,
            Sub::Verbatim => 1,
            Sub::Fixed(order) => 8 + order as u64,
            Sub::Lpc(order, _, _) => 31 + order as u64,
        };
        w.put(0, 1);
        w.put(kind, 6);
        if wasted > 0 {
            w.put(1, 1);
            w.put_unary(u64::from(wasted) - 1);
        } else {
            w.put(0, 1);
        }
        match sub {
            Sub::Auto => w.put_signed(y[0], b),
            Sub::Verbatim => y.iter().for_each(|&v| w.put_signed(v, b)),
            Sub::Fixed(order) => {
                y[..order].iter().for_each(|&v| w.put_signed(v, b));
                write_residual(w, &fixed_residual(&y, order), order, o);
            }
            Sub::Lpc(order, precision, shift) => {
                // Coefficients: a scaled copy of the previous sample, plus
                // small varied values on the other taps.
                let limit = (1i64 << (precision - 1)) - 1;
                let coefs: Vec<i64> = (0..order)
                    .map(|j| {
                        let c = if j == 0 {
                            1i64 << shift
                        } else {
                            (j as i64 % 5) - 2
                        };
                        c.clamp(-limit - 1, limit)
                    })
                    .collect();
                let mut res = y.clone();
                for i in order..n {
                    let sum: i64 = coefs
                        .iter()
                        .enumerate()
                        .map(|(j, c)| c * y[i - 1 - j])
                        .sum();
                    res[i] = y[i] - (sum >> shift);
                }
                y[..order].iter().for_each(|&v| w.put_signed(v, b));
                w.put(u64::from(precision) - 1, 4);
                w.put_signed(i64::from(shift), 5);
                coefs.iter().for_each(|&c| w.put_signed(c, precision));
                write_residual(w, &res, order, o);
            }
        }
    }

    /// Writes `res[order..]` with Rice coding.
    fn write_residual(w: &mut BitWriter, res: &[i64], order: usize, o: &Opts) {
        let n = res.len();
        let porder = (0..=o.max_porder.min(15))
            .rev()
            .find(|&p| p == 0 || (n.is_multiple_of(1 << p) && (n >> p) > order))
            .unwrap();
        let part_len = n >> porder;
        let parts: Vec<&[i64]> = (0..1usize << porder)
            .map(|p| {
                let start = if p == 0 { order } else { p * part_len };
                &res[start..(p + 1) * part_len]
            })
            .collect();
        let best_k = |part: &[i64]| -> u32 {
            (0..31u32)
                .min_by_key(|&k| {
                    part.iter()
                        .map(|&r| (zigzag(r) >> k) + u64::from(k))
                        .sum::<u64>()
                })
                .unwrap()
        };
        let ks: Vec<u32> = parts.iter().map(|p| best_k(p)).collect();
        let five = o.rice5 || ks.iter().any(|&k| k > 14);
        let (pbits, escape) = if five { (5, 31) } else { (4, 15) };
        w.put(u64::from(five), 2);
        w.put(u64::from(porder), 4);
        for (i, part) in parts.iter().enumerate() {
            let raw = part
                .iter()
                .map(|&r| 65 - (r ^ (r >> 63)).leading_zeros())
                .max()
                .unwrap_or(0);
            let raw = if part.iter().all(|&r| r == 0) { 0 } else { raw };
            if o.escape && i % 2 == 1 && raw <= 31 {
                w.put(escape, pbits);
                w.put(u64::from(raw), 5);
                if raw > 0 {
                    part.iter().for_each(|&r| w.put_signed(r, raw));
                }
            } else {
                let k = ks[i];
                w.put(u64::from(k), pbits);
                for &r in part.iter() {
                    let v = zigzag(r);
                    w.put_unary(v >> k);
                    w.put(v & ((1u64 << k) - 1), k);
                }
            }
        }
    }

    // --- Helpers ---------------------------------------------------------

    /// Decodes to integers with the frame reader.
    fn decode_ints(bytes: &[u8]) -> Result<(FlacInfo, Vec<i32>), DecodeError> {
        let mut r = FlacReader::new(bytes)?;
        let mut all = Vec::new();
        let mut buf = Vec::new();
        while r.next_frame(&mut buf)?.is_some() {
            all.extend_from_slice(&buf);
        }
        Ok((r.info(), all))
    }

    fn check(samples: &[i32], channels: usize, bits: u32, rate: u32, o: &Opts, what: &str) {
        let file = encode(samples, channels, bits, rate, o);
        let (info, got) = decode_ints(&file).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(info.channels as usize, channels, "{what}");
        assert_eq!(u32::from(info.bits), bits, "{what}");
        assert_eq!(info.sample_rate, rate, "{what}");
        assert_eq!(got.len(), samples.len(), "{what}: length");
        if let Some(i) = got.iter().zip(samples).position(|(a, b)| a != b) {
            panic!(
                "{what}: sample {i} is {} but should be {}",
                got[i], samples[i]
            );
        }
    }

    // --- Round trip tests with our encoder ------------------------------

    #[test]
    fn round_trip_common_sizes() {
        let configs = [
            Opts::default(),
            Opts {
                blocks: vec![1152],
                sub: Sub::Verbatim,
                ..Opts::default()
            },
            Opts {
                blocks: vec![1000],
                stereo: Stereo::LeftSide,
                ..Opts::default()
            },
            Opts {
                blocks: vec![17],
                stereo: Stereo::RightSide,
                max_porder: 0,
                ..Opts::default()
            },
            Opts {
                blocks: vec![192],
                stereo: Stereo::MidSide,
                max_porder: 3,
                ..Opts::default()
            },
            Opts {
                blocks: vec![100, 4096, 37, 576, 1],
                stereo: Stereo::MidSide,
                extra_meta: true,
                ..Opts::default()
            },
            Opts {
                blocks: vec![4608],
                escape: true,
                max_porder: 4,
                ..Opts::default()
            },
            Opts {
                blocks: vec![2048],
                rice5: true,
                stereo: Stereo::LeftSide,
                max_porder: 8,
                ..Opts::default()
            },
            Opts {
                blocks: vec![999],
                max_porder: 15,
                ..Opts::default()
            },
        ];
        let mut seed = 1;
        for bits in [8, 16, 24] {
            for channels in [1, 2] {
                for sig in SIGNALS {
                    for (ci, o) in configs.iter().enumerate() {
                        seed += 1;
                        let s = signal(sig, 5003, channels, bits, seed);
                        check(
                            &s,
                            channels,
                            bits,
                            44_100,
                            o,
                            &format!("{bits} bit, {channels} ch, {sig:?}, config {ci}"),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn round_trip_fixed_orders() {
        for order in 0..=4 {
            for stereo in [
                Stereo::Independent,
                Stereo::LeftSide,
                Stereo::RightSide,
                Stereo::MidSide,
            ] {
                for bits in [8, 16, 24] {
                    for sig in SIGNALS {
                        for escape in [false, true] {
                            let o = Opts {
                                blocks: vec![1023, 4096],
                                stereo,
                                sub: Sub::Fixed(order),
                                escape,
                                ..Opts::default()
                            };
                            let s = signal(sig, 3000, 2, bits, order as u64 + 77);
                            check(
                                &s,
                                2,
                                bits,
                                48_000,
                                &o,
                                &format!("order {order}, {stereo:?}, {bits} bit, {sig:?}"),
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn round_trip_lpc_orders() {
        for order in 1..=32 {
            for (precision, shift) in [(15, 12), (8, 5), (2, 0), (15, 0)] {
                for sig in [Signal::Sine, Signal::Mix, Signal::Wasted] {
                    let o = Opts {
                        blocks: vec![4096, 333],
                        stereo: Stereo::MidSide,
                        sub: Sub::Lpc(order, precision, shift),
                        ..Opts::default()
                    };
                    let s = signal(sig, 6000, 2, 16, order as u64);
                    check(
                        &s,
                        2,
                        16,
                        44_100,
                        &o,
                        &format!("LPC order {order}, precision {precision}, shift {shift}"),
                    );
                }
            }
        }
    }

    #[test]
    fn round_trip_odd_bit_depths() {
        for bits in [4, 5, 12, 17, 20, 31, 32] {
            for stereo in [
                Stereo::Independent,
                Stereo::LeftSide,
                Stereo::RightSide,
                Stereo::MidSide,
            ] {
                for sig in SIGNALS {
                    let o = Opts {
                        blocks: vec![4096, 1],
                        stereo,
                        ..Opts::default()
                    };
                    let s = signal(sig, 4500, 2, bits, u64::from(bits));
                    check(
                        &s,
                        2,
                        bits,
                        44_100,
                        &o,
                        &format!("{bits} bit, {stereo:?}, {sig:?}"),
                    );
                }
            }
        }
        // 32-bit side channels have 33 bits; verbatim is the only way for noise.
        let s = signal(Signal::Noise, 3000, 2, 32, 5);
        let o = Opts {
            stereo: Stereo::MidSide,
            sub: Sub::Verbatim,
            ..Opts::default()
        };
        check(&s, 2, 32, 44_100, &o, "32 bit verbatim mid/side");
    }

    #[test]
    fn round_trip_rates_channels_and_big_blocks() {
        for rate in [
            8000, 22_050, 44_100, 96_000, 192_000, 12_000, 44_101, 100_010, 700_001, 1,
        ] {
            let s = signal(Signal::Sine, 2000, 1, 16, 3);
            check(&s, 1, 16, rate, &Opts::default(), &format!("rate {rate}"));
        }
        for channels in 1..=8 {
            let s = signal(Signal::Mix, 3000, channels, 16, channels as u64);
            check(
                &s,
                channels,
                16,
                44_100,
                &Opts::default(),
                &format!("{channels} channels"),
            );
        }
        let s = signal(Signal::Mix, 70_000, 1, 16, 9);
        check(
            &s,
            1,
            16,
            44_100,
            &Opts {
                blocks: vec![65_535],
                ..Opts::default()
            },
            "block 65535",
        );
        check(
            &s,
            1,
            16,
            44_100,
            &Opts {
                blocks: vec![65_536],
                ..Opts::default()
            },
            "block 65536",
        );
        check(
            &s,
            1,
            16,
            44_100,
            &Opts {
                blocks: vec![32_768],
                ..Opts::default()
            },
            "block 32768",
        );
    }

    #[test]
    fn coded_numbers_up_to_seven_bytes() {
        // Variable block size frames carry the sample number, up to 36 bits.
        let info = FlacInfo {
            sample_rate: 44_100,
            channels: 1,
            bits: 16,
            total_frames: None,
            min_block: 16,
            max_block: 4096,
        };
        for number in [
            0u64,
            0x7f,
            0x80,
            0x7ff,
            0x800,
            0xffff,
            0x1f_ffff,
            0x3ff_ffff,
            0x7fff_ffff,
            0xf_ffff_ffff,
        ] {
            let mut h = vec![0xff, 0xf9, 0x19, 0x08];
            h.extend(utf8_number(number));
            h.push(crc8(&h));
            let head = parse_frame_header(&h, &info).unwrap_or_else(|e| panic!("{number:#x}: {e}"));
            assert_eq!(head.len, h.len());
            assert_eq!(head.block_size, 192);
        }
        assert_eq!(utf8_number(0xf_ffff_ffff).len(), 7);
        // Fixed block size frames allow at most 6 bytes.
        let mut h = vec![0xff, 0xf8, 0x19, 0x08];
        h.extend(utf8_number(0xf_ffff_ffff));
        h.push(crc8(&h));
        assert!(parse_frame_header(&h, &info).is_err());
    }

    #[test]
    fn float_output_and_id3() {
        let s = signal(Signal::Extremes, 1000, 2, 16, 1);
        let file = encode(&s, 2, 16, 44_100, &Opts::default());
        assert!(is_flac(&file));
        let mut tagged = vec![b'I', b'D', b'3', 4, 0, 0, 0, 0, 1, 2];
        tagged.extend(vec![0u8; 130]);
        tagged.extend(&file);
        assert!(is_flac(&tagged));
        assert!(!is_flac(b"RIFF1234WAVE"));
        assert!(!is_flac(b""));
        for bytes in [&file, &tagged] {
            let d = decode(bytes).unwrap();
            assert_eq!((d.sample_rate, d.channels, d.bits), (44_100, 2, 16));
            assert_eq!(d.samples.len(), s.len());
            for (f, &i) in d.samples.iter().zip(&s) {
                assert_eq!(*f, i as f32 / 32768.0);
                assert!((-1.0..1.0).contains(f));
            }
        }
    }

    #[test]
    fn cut_files_are_reported() {
        let s = signal(Signal::Sine, 10_000, 2, 16, 1);
        let file = encode(&s, 2, 16, 44_100, &Opts::default());
        // Cut at a frame boundary: STREAMINFO says more frames should follow.
        let mut r = FlacReader::new(&file).unwrap();
        let mut buf = Vec::new();
        r.next_frame(&mut buf).unwrap();
        let cut = &file[..r.pos];
        assert!(decode(cut).unwrap_err().0.contains("cut off"));
        assert!(decode(&file[..file.len() - 1]).is_err());
        assert!(decode(b"fLaC").is_err());
        assert!(decode(b"OggS").is_err());
    }

    // --- Damaged input must never panic ---------------------------------

    #[test]
    fn damaged_input_never_panics() {
        let mut files = Vec::new();
        let s = signal(Signal::Mix, 3000, 2, 16, 4);
        files.push(encode(
            &s,
            2,
            16,
            44_100,
            &Opts {
                blocks: vec![700, 1024],
                stereo: Stereo::MidSide,
                ..Opts::default()
            },
        ));
        files.push(encode(
            &s,
            2,
            16,
            44_100,
            &Opts {
                sub: Sub::Lpc(12, 15, 10),
                escape: true,
                ..Opts::default()
            },
        ));
        files.push(encode(
            &s,
            2,
            16,
            44_100,
            &Opts {
                sub: Sub::Lpc(32, 15, 14),
                ..Opts::default()
            },
        ));
        let s24 = signal(Signal::Noise, 2000, 1, 24, 4);
        files.push(encode(
            &s24,
            1,
            24,
            96_000,
            &Opts {
                sub: Sub::Verbatim,
                ..Opts::default()
            },
        ));
        let s32 = signal(Signal::Sine, 2000, 2, 32, 4);
        files.push(encode(
            &s32,
            2,
            32,
            96_000,
            &Opts {
                stereo: Stereo::LeftSide,
                ..Opts::default()
            },
        ));
        if let Some(f) = flac_cli_file(&signal(Signal::Mix, 8000, 2, 16, 8), 2, 16, &["-8"]) {
            files.push(f);
        }

        let mut rng = Rng(12345);
        for file in &files {
            // Every cut length (in steps for long files).
            let step = (file.len() / 400).max(1);
            for len in (0..file.len()).step_by(step) {
                let _ = decode(&file[..len]);
            }
            // Random bit flips, with and without the CRC checks.
            for round in 0..3000 {
                let mut bad = file.clone();
                for _ in 0..1 + rng.next() % 4 {
                    let i = (rng.next() % bad.len() as u64) as usize;
                    bad[i] ^= 1 << (rng.next() % 8);
                }
                if round % 2 == 0 {
                    let _ = decode(&bad);
                } else if let Ok(mut r) = FlacReader::new(&bad) {
                    r.check_crc = false;
                    let mut buf = Vec::new();
                    let mut frames = 0;
                    while let Ok(Some(_)) = r.next_frame(&mut buf) {
                        frames += 1;
                        if frames > 1000 {
                            break;
                        }
                    }
                }
            }
        }
        // Random bytes after the mark and a valid STREAMINFO.
        let head = &files[0][..42];
        for _ in 0..2000 {
            let mut bad = head.to_vec();
            let len = rng.next() % 300;
            bad.extend((0..len).map(|_| rng.next() as u8));
            if let Ok(mut r) = FlacReader::new(&bad) {
                r.check_crc = false;
                let mut buf = Vec::new();
                while let Ok(Some(_)) = r.next_frame(&mut buf) {}
            }
        }
    }

    // --- Cross-check with the real flac encoder -------------------------

    /// Writes a PCM WAV file (16 or 24 bit) in the "extensible" form, which
    /// the flac program wants for more than 16 bits.
    fn wav(samples: &[i32], channels: usize, bits: u32) -> Vec<u8> {
        let bytes_per = (bits / 8) as usize;
        let data_len = samples.len() * bytes_per;
        let mut w = Vec::with_capacity(68 + data_len);
        w.extend(b"RIFF");
        w.extend((60 + data_len as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(40u32.to_le_bytes());
        w.extend(0xfffeu16.to_le_bytes());
        w.extend((channels as u16).to_le_bytes());
        w.extend(44_100u32.to_le_bytes());
        w.extend((44_100 * (channels * bytes_per) as u32).to_le_bytes());
        w.extend(((channels * bytes_per) as u16).to_le_bytes());
        w.extend((bits as u16).to_le_bytes());
        w.extend(22u16.to_le_bytes());
        w.extend((bits as u16).to_le_bytes());
        w.extend((if channels == 1 { 4u32 } else { 3 }).to_le_bytes());
        // The PCM sub-format GUID.
        w.extend([
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
        ]);
        w.extend(b"data");
        w.extend((data_len as u32).to_le_bytes());
        for &s in samples {
            w.extend(&s.to_le_bytes()[..bytes_per]);
        }
        w
    }

    fn flac_available() -> bool {
        std::process::Command::new("flac")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// Encodes the samples with the `flac` program. Returns None when the
    /// program is not there.
    fn flac_cli_file(
        samples: &[i32],
        channels: usize,
        bits: u32,
        args: &[&str],
    ) -> Option<Vec<u8>> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        if !flac_available() {
            return None;
        }
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("flacdev-test-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.wav");
        let output = dir.join("out.flac");
        std::fs::write(&input, wav(samples, channels, bits)).unwrap();
        let status = std::process::Command::new("flac")
            .arg("--silent")
            .args(args)
            .arg("-o")
            .arg(&output)
            .arg(&input)
            .status()
            .unwrap();
        let file = std::fs::read(&output);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(status.success(), "flac {args:?} failed");
        Some(file.unwrap())
    }

    #[test]
    fn matches_the_flac_program() {
        if !flac_available() {
            println!("note: the `flac` program is not on PATH, so this test is skipped");
            return;
        }
        let modes: [&[&str]; 4] = [
            &["-8"],
            &["-8", "--lax", "-l", "32"],
            &["-0"],
            &["-5", "-b", "1152"],
        ];
        let cases = [
            (2, 16, Signal::Mix),
            (2, 16, Signal::Sine),
            (1, 16, Signal::Noise),
            (2, 24, Signal::Mix),
            (1, 24, Signal::Sine),
            (2, 16, Signal::Square),
            (2, 16, Signal::Silence),
            (2, 24, Signal::Wasted),
        ];
        for args in modes {
            for (i, &(channels, bits, sig)) in cases.iter().enumerate() {
                let s = signal(sig, 44_100 * 2 + 17, channels, bits, i as u64 + 3);
                let file = flac_cli_file(&s, channels, bits, args).unwrap();
                let (info, got) =
                    decode_ints(&file).unwrap_or_else(|e| panic!("flac {args:?} case {i}: {e}"));
                assert_eq!(info.total_frames, Some((s.len() / channels) as u64));
                assert_eq!(got.len(), s.len(), "flac {args:?} case {i}: length");
                assert!(
                    got == s,
                    "flac {args:?} case {i} ({sig:?}, {bits} bit): samples differ"
                );
                let d = decode(&file).unwrap();
                assert_eq!(d.samples.len(), s.len());
            }
        }
    }

    /// Prints the decode speed. Run with:
    /// cargo test --release -- --ignored --nocapture speed
    #[test]
    #[ignore]
    fn speed() {
        if !flac_available() {
            println!("note: the `flac` program is not on PATH, so this test is skipped");
            return;
        }
        // 10 seconds of stereo music-like sound: a few tones with a moving
        // volume, and some noise.
        let frames = 441_000;
        let mut rng = Rng(99);
        let mut s = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / 44_100.0;
            let env = 0.5 + 0.5 * (t * 0.7).sin();
            for c in 0..2 {
                let tones: f64 = [220.0, 277.2, 329.6, 440.0]
                    .iter()
                    .map(|f| (t * (f + c as f64) * std::f64::consts::TAU).sin())
                    .sum();
                let noise = ((rng.next() >> 52) as f64 - 2048.0) * 0.5;
                s.push((tones * 6000.0 * env + noise) as i32);
            }
        }
        let file = flac_cli_file(&s, 2, 16, &["-8"]).unwrap();
        let rounds = 20;
        let start = rf_util::time::Instant::now();
        for _ in 0..rounds {
            let d = decode(&file).unwrap();
            assert_eq!(d.samples.len(), s.len());
        }
        let secs = start.elapsed().as_secs_f64() / rounds as f64;
        let start = rf_util::time::Instant::now();
        let mut buf = Vec::new();
        let mut n = 0;
        for _ in 0..rounds {
            let mut reader = FlacReader::new(&file).unwrap();
            while let Some(f) = reader.next_frame(&mut buf).unwrap() {
                n += f;
            }
        }
        let int_secs = start.elapsed().as_secs_f64() / rounds as f64;
        assert_eq!(n, frames * rounds);
        let mb = file.len() as f64 / 1e6;
        let pcm_mb = (frames * 4) as f64 / 1e6;
        println!(
            "speed: {mb:.2} MB flac file; decode() to f32: {:.1} ms = {:.0} MB/s in, {:.0} MB/s 16-bit PCM out, {:.0}x real time",
            secs * 1e3,
            mb / secs,
            pcm_mb / secs,
            10.0 / secs
        );
        println!(
            "speed: frame reader to i32 only: {:.1} ms = {:.0} MB/s in, {:.0}x real time",
            int_secs * 1e3,
            mb / int_secs,
            10.0 / int_secs
        );
    }
}
