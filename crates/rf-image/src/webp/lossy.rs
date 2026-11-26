//! VP8, the WebP lossy format (key frames; WebP has no other kind):
//! boolean entropy decoder, intra prediction, coefficient tokens, inverse
//! WHT and DCT, the simple and normal loop filters, and YUV 4:2:0 to RGB
//! with "fancy" upsampling. The output matches libwebp exactly.
//!
//! Macroblock rows are decoded into full-frame Y, U and V planes that grow
//! row by row (a broken file fails before it costs much memory). Intra
//! prediction uses unfiltered pixels, so the loop filter runs one row
//! behind. The colour conversion runs on all cores at the end.

use super::{FORMAT, bad};
use crate::image::Result;
use crate::provider::CancelToken;
use crate::util;

/// Width and height of a VP8 key frame.
pub(super) fn header(data: &[u8]) -> Result<(u32, u32)> {
    if data.len() < 10 || data[0] & 1 != 0 || data[3..6] != [0x9D, 0x01, 0x2A] {
        return Err(bad("bad VP8 frame header"));
    }
    let w = u32::from(util::le16(data, 6).unwrap_or(0) & 0x3FFF);
    let h = u32::from(util::le16(data, 8).unwrap_or(0) & 0x3FFF);
    util::check_size(w, h)?;
    Ok((w, h))
}

// ---------------------------------------------------------------------------
// Boolean decoder

/// The VP8 boolean entropy decoder, reading 56 bits at a time.
struct BoolReader<'a> {
    data: &'a [u8],
    pos: usize,
    /// Undecoded bits; the top `bits + 8` of them are in use.
    value: u64,
    bits: i32,
    /// The current range minus 1.
    range: u32,
    /// Set once the decoder read past the end.
    eof: bool,
}

impl<'a> BoolReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut br = BoolReader { data, pos: 0, value: 0, bits: -8, range: 255 - 1, eof: false };
        br.load();
        br
    }

    #[inline(always)]
    fn load(&mut self) {
        if let Some(b) = self.data.get(self.pos..self.pos + 8) {
            let word = u64::from_be_bytes(b.try_into().unwrap_or_default()) >> 8;
            self.pos += 7;
            self.value = (self.value << 56) | word;
            self.bits += 56;
        } else {
            self.load_final();
        }
    }

    #[cold]
    fn load_final(&mut self) {
        if let Some(&b) = self.data.get(self.pos) {
            self.pos += 1;
            self.value = (self.value << 8) | u64::from(b);
            self.bits += 8;
        } else if !self.eof {
            self.value <<= 8;
            self.bits += 8;
            self.eof = true;
        } else {
            self.bits = 0;
        }
    }

    /// One bit that is 0 with probability `prob / 256`.
    #[inline(always)]
    fn bit(&mut self, prob: u8) -> bool {
        let mut range = self.range;
        if self.bits < 0 {
            self.load();
        }
        let pos = self.bits as u32;
        let split = (range * u32::from(prob)) >> 8;
        let value = (self.value >> pos) as u32;
        let bit = value > split;
        if bit {
            range -= split;
            self.value -= u64::from(split + 1) << pos;
        } else {
            range = split + 1;
        }
        let shift = range.leading_zeros() ^ 31 ^ 7;
        range <<= shift;
        self.bits -= shift as i32;
        self.range = range - 1;
        bit
    }

    /// An `n`-bit unsigned value, most significant bit first.
    fn value(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |v, _| v << 1 | u32::from(self.bit(0x80)))
    }

    /// An `n`-bit magnitude and a sign bit.
    fn signed(&mut self, n: u32) -> i32 {
        let v = self.value(n) as i32;
        if self.bit(0x80) { -v } else { v }
    }

    /// A flag, then an `n`-bit signed value if the flag is set.
    fn optional_signed(&mut self, n: u32) -> i32 {
        if self.bit(0x80) { self.signed(n) } else { 0 }
    }
}

// ---------------------------------------------------------------------------
// Frame header

const DC_PRED: u8 = 0;
const TM_PRED: u8 = 1;
const V_PRED: u8 = 2;
const H_PRED: u8 = 3;
/// The 4x4 modes, numbered as in RFC 6386 (the first four match the 16x16
/// modes above).
const B_LD_PRED: u8 = 4;
const B_RD_PRED: u8 = 5;
const B_VR_PRED: u8 = 6;
const B_VL_PRED: u8 = 7;
const B_HD_PRED: u8 = 8;
const B_HU_PRED: u8 = 9;

/// The 4x4 mode tree: positive entries are node indexes, others are
/// negated leaf modes.
const BMODE_TREE: [i8; 18] = [0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8, -9];

/// Coefficient band of each position (and 0 after the last).
const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];
const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const CAT3: [u8; 3] = [173, 148, 140];
const CAT4: [u8; 4] = [176, 155, 140, 135];
const CAT5: [u8; 5] = [180, 157, 141, 134, 130];
const CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];

/// Token probabilities: [block type][band][context][node].
type Probs = [[[[u8; 11]; 3]; 8]; 4];

/// Dequantization factors of one segment: [DC, AC].
#[derive(Clone, Copy, Default)]
struct Quant {
    y1: [i32; 2],
    y2: [i32; 2],
    uv: [i32; 2],
}

/// Loop filter settings of one macroblock.
#[derive(Clone, Copy, Default)]
struct FilterInfo {
    /// Edge limit; 0 means no filtering.
    limit: i32,
    inner_limit: i32,
    hev_thresh: i32,
    /// Filter the inner edges too.
    inner: bool,
}

/// The per-column context carried from one macroblock row to the next.
#[derive(Clone, Copy, Default)]
struct Top {
    /// Non-zero flags: 4 Y blocks, 2 U, 2 V (bit per block column), Y2.
    nz_y: u8,
    nz_u: u8,
    nz_v: u8,
    nz_dc: bool,
    /// The 4x4 modes of the bottom row of blocks.
    modes: [u8; 4],
}

/// One decoded macroblock, before reconstruction.
struct Macroblock {
    segment: usize,
    is_i4: bool,
    /// The 16x16 mode, or the 16 4x4 modes.
    ymode: u8,
    bmodes: [u8; 16],
    uvmode: u8,
    /// Dequantized coefficients: 16 Y blocks, 4 U, 4 V.
    coeffs: [i32; 384],
    /// Per block: 0 = nothing, 1 = DC only, 2 = full transform.
    kind: [u8; 24],
    /// No non-zero coefficients at all.
    empty: bool,
}

/// Decode a VP8 key frame to opaque 0xFFRRGGBB pixels.
pub(super) fn decode(data: &[u8], cancel: &CancelToken) -> Result<(u32, u32, Vec<u32>)> {
    let (w, h) = header(data)?;
    let tag = u32::from(data[0]) | u32::from(data[1]) << 8 | u32::from(data[2]) << 16;
    if (tag >> 1) & 7 > 3 {
        return Err(util::unsupported(FORMAT, "VP8 profile"));
    }
    if (tag >> 4) & 1 == 0 {
        return Err(util::unsupported(FORMAT, "hidden VP8 frame"));
    }
    let part0_len = (tag >> 5) as usize;
    let rest = &data[10..];
    let part0 = rest.get(..part0_len).ok_or_else(|| bad("truncated VP8 header"))?;
    let mut br = BoolReader::new(part0);
    let _color_space = br.bit(0x80);
    let _clamping = br.bit(0x80);

    // Segments.
    let mut seg_quant = [0i32; 4];
    let mut seg_filter = [0i32; 4];
    let mut seg_probs = [255u8; 3];
    let (mut use_segments, mut update_map, mut absolute) = (false, false, false);
    if br.bit(0x80) {
        use_segments = true;
        update_map = br.bit(0x80);
        if br.bit(0x80) {
            absolute = br.bit(0x80);
            for q in &mut seg_quant {
                *q = br.optional_signed(7);
            }
            for f in &mut seg_filter {
                *f = br.optional_signed(6);
            }
        }
        if update_map {
            for p in &mut seg_probs {
                *p = if br.bit(0x80) { br.value(8) as u8 } else { 255 };
            }
        }
    }

    // Loop filter.
    let simple = br.bit(0x80);
    let level = br.value(6) as i32;
    let sharpness = br.value(3) as i32;
    let mut ref_delta = 0;
    let mut mode_delta = 0;
    let use_deltas = br.bit(0x80);
    if use_deltas && br.bit(0x80) {
        // Only the intra frame and B_PRED deltas matter for key frames.
        for i in 0..4 {
            let d = br.optional_signed(6);
            if i == 0 {
                ref_delta = d;
            }
        }
        for i in 0..4 {
            let d = br.optional_signed(6);
            if i == 0 {
                mode_delta = d;
            }
        }
    }
    let filter_type = if level == 0 { 0 } else if simple { 1 } else { 2 };

    // Token partitions.
    let num_parts = 1usize << br.value(2);
    let mut part_data = &rest[part0_len..];
    let sizes_len = 3 * (num_parts - 1);
    if part_data.len() < sizes_len {
        return Err(bad("truncated VP8 partitions"));
    }
    let (sizes, mut tail) = part_data.split_at(sizes_len);
    part_data = tail;
    let mut parts = Vec::with_capacity(num_parts);
    for i in 0..num_parts {
        let len = if i + 1 < num_parts {
            let s = &sizes[3 * i..3 * i + 3];
            (usize::from(s[0]) | usize::from(s[1]) << 8 | usize::from(s[2]) << 16).min(part_data.len())
        } else {
            part_data.len()
        };
        (tail, part_data) = part_data.split_at(len);
        parts.push(BoolReader::new(tail));
    }

    // Quantizers.
    let base_q = br.value(7) as i32;
    let dq = [br.optional_signed(4), br.optional_signed(4), br.optional_signed(4), br.optional_signed(4), br.optional_signed(4)];
    let mut quant = [Quant::default(); 4];
    for (s, q) in quant.iter_mut().enumerate() {
        let base = if !use_segments {
            base_q
        } else if absolute {
            seg_quant[s]
        } else {
            seg_quant[s] + base_q
        };
        let dc = |d: i32, max: i32| i32::from(DC_TABLE[(base + d).clamp(0, max) as usize]);
        let ac = |d: i32| i32::from(AC_TABLE[(base + d).clamp(0, 127) as usize]);
        q.y1 = [dc(dq[0], 127), ac(0)];
        // (x * 101581) >> 16 is x * 155 / 100 for all valid x.
        q.y2 = [dc(dq[1], 127) * 2, ((ac(dq[2]) * 101_581) >> 16).max(8)];
        q.uv = [dc(dq[3], 117), ac(dq[4])];
    }

    // Filter strengths per segment and macroblock kind.
    let mut filters = [[FilterInfo::default(); 2]; 4];
    if filter_type > 0 {
        for (s, f) in filters.iter_mut().enumerate() {
            let base = if use_segments { seg_filter[s] + if absolute { 0 } else { level } } else { level };
            for (i4, info) in f.iter_mut().enumerate() {
                let mut l = base;
                if use_deltas {
                    l += ref_delta;
                    if i4 == 1 {
                        l += mode_delta;
                    }
                }
                let l = l.clamp(0, 63);
                if l > 0 {
                    let mut il = l;
                    if sharpness > 0 {
                        il >>= if sharpness > 4 { 2 } else { 1 };
                        il = il.min(9 - sharpness);
                    }
                    let il = il.max(1);
                    *info = FilterInfo { limit: 2 * l + il, inner_limit: il, hev_thresh: if l >= 40 { 2 } else { i32::from(l >= 15) }, inner: i4 == 1 };
                }
            }
        }
    }

    // Token probabilities.
    br.bit(0x80); // "refresh entropy probs": nothing to keep between frames
    let mut probs: Probs = [[[[0; 11]; 3]; 8]; 4];
    for (i, p) in probs.as_flattened_mut().as_flattened_mut().as_flattened_mut().iter_mut().enumerate() {
        *p = if br.bit(COEFF_UPDATE_PROBS[i]) { br.value(8) as u8 } else { COEFF_PROBS[i] };
    }
    let skip_prob = if br.bit(0x80) { Some(br.value(8) as u8) } else { None };

    let mut f = Frame::new(w, h)?;
    let mut tops = vec![Top::default(); f.mbw];
    let mut row_filters = vec![FilterInfo::default(); f.mbw];
    let mut prev_filters = row_filters.clone();
    let mut mb = Macroblock { segment: 0, is_i4: false, ymode: 0, bmodes: [0; 16], uvmode: 0, coeffs: [0; 384], kind: [0; 24], empty: true };
    let mut work = Work::default();
    for mby in 0..f.mbh {
        cancel.check()?;
        f.grow(mby)?;
        let mut left = Top::default();
        let tb = &mut parts[mby & (num_parts - 1)];
        for mbx in 0..f.mbw {
            // Modes come from the first partition.
            mb.segment = if update_map {
                if !br.bit(seg_probs[0]) { usize::from(br.bit(seg_probs[1])) } else { 2 + usize::from(br.bit(seg_probs[2])) }
            } else {
                0
            };
            let skip = skip_prob.is_some_and(|p| br.bit(p));
            read_modes(&mut br, &mut mb, &mut tops[mbx], &mut left);
            if br.eof {
                return Err(bad("VP8 header partition ends too early"));
            }
            // Coefficients come from the token partition.
            if skip {
                mb.empty = true;
                mb.kind = [0; 24];
                tops[mbx].nz_y = 0;
                tops[mbx].nz_u = 0;
                tops[mbx].nz_v = 0;
                (left.nz_y, left.nz_u, left.nz_v) = (0, 0, 0);
                if !mb.is_i4 {
                    tops[mbx].nz_dc = false;
                    left.nz_dc = false;
                }
            } else {
                read_residuals(tb, &probs, &quant[mb.segment], &mut mb, &mut tops[mbx], &mut left);
            }
            if tb.eof {
                return Err(bad("VP8 data ends too early"));
            }
            let mut info = filters[mb.segment][usize::from(mb.is_i4)];
            info.inner |= !mb.empty;
            row_filters[mbx] = info;
            work.reconstruct(&mut f, &mb, mbx, mby);
        }
        if filter_type > 0 && mby > 0 {
            f.filter_row(mby - 1, &prev_filters, filter_type == 1);
        }
        std::mem::swap(&mut row_filters, &mut prev_filters);
    }
    if filter_type > 0 {
        f.filter_row(f.mbh - 1, &prev_filters, filter_type == 1);
    }
    cancel.check()?;
    let px = f.to_rgb()?;
    Ok((w, h, px))
}

/// Read the prediction modes of one macroblock.
fn read_modes(br: &mut BoolReader, mb: &mut Macroblock, top: &mut Top, left: &mut Top) {
    mb.is_i4 = !br.bit(145);
    if !mb.is_i4 {
        let mode = if br.bit(156) {
            if br.bit(128) { TM_PRED } else { H_PRED }
        } else if br.bit(163) {
            V_PRED
        } else {
            DC_PRED
        };
        mb.ymode = mode;
        top.modes = [mode; 4];
        left.modes = [mode; 4];
    } else {
        for y in 0..4 {
            let mut l = left.modes[y];
            for x in 0..4 {
                let p = &BMODE_PROBS[(usize::from(top.modes[x]) * 10 + usize::from(l)) * 9..][..9];
                let mut i = 0usize;
                let mode = loop {
                    let n = BMODE_TREE[i + usize::from(br.bit(p[i >> 1]))];
                    if n <= 0 {
                        break (-n) as u8;
                    }
                    i = n as usize;
                };
                mb.bmodes[y * 4 + x] = mode;
                top.modes[x] = mode;
                l = mode;
            }
            left.modes[y] = l;
        }
    }
    mb.uvmode = if !br.bit(142) {
        DC_PRED
    } else if !br.bit(114) {
        V_PRED
    } else if br.bit(183) {
        TM_PRED
    } else {
        H_PRED
    };
}

/// Read the tokens of one 4x4 block from position `first`, dequantize them
/// into `out` (natural order). Returns the position after the last
/// non-zero coefficient (`first` if none).
#[inline(always)]
fn read_coeffs(br: &mut BoolReader, probs: &[[[u8; 11]; 3]; 8], ctx: usize, dq: [i32; 2], first: usize, out: &mut [i32]) -> usize {
    let mut n = first;
    let mut p = &probs[BANDS[n]][ctx];
    while n < 16 {
        if !br.bit(p[0]) {
            return n; // end of block
        }
        while !br.bit(p[1]) {
            // a zero
            n += 1;
            if n == 16 {
                return 16;
            }
            p = &probs[BANDS[n]][0];
        }
        let v: i32;
        let next = &probs[BANDS[n + 1]];
        if !br.bit(p[2]) {
            v = 1;
            p = &next[1];
        } else {
            v = large_value(br, p);
            p = &next[2];
        }
        let v = if br.bit(0x80) { -v } else { v };
        out[ZIGZAG[n]] = v * dq[usize::from(n > 0)];
        n += 1;
    }
    16
}

/// A token value of 2 or more.
fn large_value(br: &mut BoolReader, p: &[u8; 11]) -> i32 {
    if !br.bit(p[3]) {
        if !br.bit(p[4]) { 2 } else { 3 + i32::from(br.bit(p[5])) }
    } else if !br.bit(p[6]) {
        if !br.bit(p[7]) {
            5 + i32::from(br.bit(159))
        } else {
            7 + 2 * i32::from(br.bit(165)) + i32::from(br.bit(145))
        }
    } else {
        let b1 = usize::from(br.bit(p[8]));
        let b0 = usize::from(br.bit(p[9 + b1]));
        let cat = 2 * b1 + b0;
        let tab: &[u8] = match cat {
            0 => &CAT3,
            1 => &CAT4,
            2 => &CAT5,
            _ => &CAT6,
        };
        let v = tab.iter().fold(0, |v, &pr| v + v + i32::from(br.bit(pr)));
        v + 3 + (8 << cat)
    }
}

/// Read and dequantize all coefficients of a macroblock.
fn read_residuals(br: &mut BoolReader, probs: &Probs, q: &Quant, mb: &mut Macroblock, top: &mut Top, left: &mut Top) {
    mb.coeffs = [0; 384];
    let mut any = false;
    let first;
    let ytype;
    if !mb.is_i4 {
        let mut dc = [0i32; 16];
        let ctx = usize::from(top.nz_dc) + usize::from(left.nz_dc);
        let nz = read_coeffs(br, &probs[1], ctx, q.y2, 0, &mut dc);
        top.nz_dc = nz > 0;
        left.nz_dc = nz > 0;
        if nz > 1 {
            inverse_wht(&dc, &mut mb.coeffs);
        } else {
            let dc0 = (dc[0] + 3) >> 3;
            for b in 0..16 {
                mb.coeffs[b * 16] = dc0;
            }
        }
        first = 1;
        ytype = 0;
    } else {
        first = 0;
        ytype = 3;
    }
    let mut tnz = top.nz_y;
    let mut lnz = left.nz_y;
    for y in 0..4 {
        let mut l = (lnz >> y) & 1;
        for x in 0..4 {
            let b = y * 4 + x;
            let ctx = usize::from(l + ((tnz >> x) & 1));
            let out = &mut mb.coeffs[b * 16..b * 16 + 16];
            let nz = read_coeffs(br, &probs[ytype], ctx, q.y1, first, out);
            l = u8::from(nz > first);
            tnz = (tnz & !(1 << x)) | l << x;
            mb.kind[b] = if nz > 1 { 2 } else { u8::from(out[0] != 0) };
            any |= mb.kind[b] != 0;
        }
        lnz = (lnz & !(1 << y)) | l << y;
    }
    top.nz_y = tnz;
    left.nz_y = lnz;
    for (ch, (t, l)) in [(&mut top.nz_u, &mut left.nz_u), (&mut top.nz_v, &mut left.nz_v)].into_iter().enumerate() {
        let (mut tnz, mut lnz) = (*t, *l);
        for y in 0..2 {
            let mut lb = (lnz >> y) & 1;
            for x in 0..2 {
                let b = 16 + ch * 4 + y * 2 + x;
                let ctx = usize::from(lb + ((tnz >> x) & 1));
                let out = &mut mb.coeffs[b * 16..b * 16 + 16];
                let nz = read_coeffs(br, &probs[2], ctx, q.uv, 0, out);
                lb = u8::from(nz > 0);
                tnz = (tnz & !(1 << x)) | lb << x;
                mb.kind[b] = if nz > 1 { 2 } else { u8::from(out[0] != 0) };
                any |= mb.kind[b] != 0;
            }
            lnz = (lnz & !(1 << y)) | lb << y;
        }
        (*t, *l) = (tnz, lnz);
    }
    mb.empty = !any;
}

// ---------------------------------------------------------------------------
// Transforms

/// The inverse Walsh-Hadamard transform: Y2 coefficients to the DC of the
/// 16 luma blocks.
fn inverse_wht(input: &[i32; 16], out: &mut [i32; 384]) {
    let mut t = [0i32; 16];
    for i in 0..4 {
        let a0 = input[i] + input[12 + i];
        let a1 = input[4 + i] + input[8 + i];
        let a2 = input[4 + i] - input[8 + i];
        let a3 = input[i] - input[12 + i];
        t[i] = a0 + a1;
        t[8 + i] = a0 - a1;
        t[4 + i] = a3 + a2;
        t[12 + i] = a3 - a2;
    }
    for i in 0..4 {
        let dc = t[i * 4] + 3;
        let a0 = dc + t[3 + i * 4];
        let a1 = t[1 + i * 4] + t[2 + i * 4];
        let a2 = t[1 + i * 4] - t[2 + i * 4];
        let a3 = dc - t[3 + i * 4];
        out[(i * 4) * 16] = (a0 + a1) >> 3;
        out[(i * 4 + 1) * 16] = (a3 + a2) >> 3;
        out[(i * 4 + 2) * 16] = (a0 - a1) >> 3;
        out[(i * 4 + 3) * 16] = (a3 - a2) >> 3;
    }
}

#[inline(always)]
fn mul1(a: i32) -> i32 {
    ((a * 20091) >> 16) + a
}

#[inline(always)]
fn mul2(a: i32) -> i32 {
    (a * 35468) >> 16
}

#[inline(always)]
fn clip8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Add the inverse DCT of `c` to the 4x4 block at `o` of a work buffer.
fn idct_add(c: &[i32], kind: u8, buf: &mut [u8], o: usize) {
    match kind {
        0 => {}
        1 => {
            let dc = (c[0] + 4) >> 3;
            for y in 0..4 {
                for p in &mut buf[o + y * BPS..o + y * BPS + 4] {
                    *p = clip8(i32::from(*p) + dc);
                }
            }
        }
        _ => {
            let mut t = [0i32; 16];
            for i in 0..4 {
                let a = c[i] + c[8 + i];
                let b = c[i] - c[8 + i];
                let cc = mul2(c[4 + i]) - mul1(c[12 + i]);
                let d = mul1(c[4 + i]) + mul2(c[12 + i]);
                t[i * 4] = a + d;
                t[i * 4 + 1] = b + cc;
                t[i * 4 + 2] = b - cc;
                t[i * 4 + 3] = a - d;
            }
            for i in 0..4 {
                let dc = t[i] + 4;
                let a = dc + t[8 + i];
                let b = dc - t[8 + i];
                let cc = mul2(t[4 + i]) - mul1(t[12 + i]);
                let d = mul1(t[4 + i]) + mul2(t[12 + i]);
                let row = &mut buf[o + i * BPS..o + i * BPS + 4];
                for (p, v) in row.iter_mut().zip([a + d, b + cc, b - cc, a - d]) {
                    *p = clip8(i32::from(*p) + (v >> 3));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Prediction and reconstruction

/// Row stride of the work buffers.
const BPS: usize = 32;
/// Offset of pixel (0, 0) in a work buffer (one row and column of context).
const ORIGIN: usize = BPS + 1;

/// Work buffers for one macroblock with its context pixels: row -1 above,
/// column -1 on the left, and for Y 4 more pixels top right.
struct Work {
    y: [u8; 17 * BPS],
    u: [u8; 9 * BPS],
    v: [u8; 9 * BPS],
}

impl Default for Work {
    fn default() -> Self {
        Work { y: [0; 17 * BPS], u: [0; 9 * BPS], v: [0; 9 * BPS] }
    }
}

#[inline(always)]
fn avg3(a: u8, b: u8, c: u8) -> u8 {
    ((u32::from(a) + 2 * u32::from(b) + u32::from(c) + 2) >> 2) as u8
}

#[inline(always)]
fn avg2(a: u8, b: u8) -> u8 {
    ((u32::from(a) + u32::from(b) + 1) >> 1) as u8
}

/// Fill an `n x n` block at `o` with `v`.
fn fill(buf: &mut [u8], o: usize, n: usize, v: u8) {
    for y in 0..n {
        buf[o + y * BPS..o + y * BPS + n].fill(v);
    }
}

/// 16x16 and chroma prediction for a block of `n x n` pixels at `o`.
fn predict_block(buf: &mut [u8], o: usize, n: usize, mode: u8, has_top: bool, has_left: bool) {
    match mode {
        DC_PRED => {
            let shift = n.trailing_zeros();
            let top: u32 = buf[o - BPS..o - BPS + n].iter().map(|&p| u32::from(p)).sum();
            let left: u32 = (0..n).map(|y| u32::from(buf[o + y * BPS - 1])).sum();
            let dc = match (has_top, has_left) {
                (true, true) => (top + left + n as u32) >> (shift + 1),
                (true, false) => (top + (n as u32 >> 1)) >> shift,
                (false, true) => (left + (n as u32 >> 1)) >> shift,
                (false, false) => 0x80,
            };
            fill(buf, o, n, dc as u8);
        }
        TM_PRED => {
            let tl = i32::from(buf[o - BPS - 1]);
            for y in 0..n {
                let l = i32::from(buf[o + y * BPS - 1]) - tl;
                for x in 0..n {
                    buf[o + y * BPS + x] = clip8(i32::from(buf[o - BPS + x]) + l);
                }
            }
        }
        V_PRED => {
            for y in 0..n {
                buf.copy_within(o - BPS..o - BPS + n, o + y * BPS);
            }
        }
        _ => {
            for y in 0..n {
                let l = buf[o + y * BPS - 1];
                buf[o + y * BPS..o + y * BPS + n].fill(l);
            }
        }
    }
}

/// 4x4 prediction at `o`. The 8 pixels above (4 of them top right), the
/// top-left pixel and the 4 on the left must be in place.
fn predict4(buf: &mut [u8], o: usize, mode: u8) {
    let t = |i: usize| buf[o - BPS + i];
    let (a, b, c, d, e, f, g, h) = (t(0), t(1), t(2), t(3), t(4), t(5), t(6), t(7));
    let x = buf[o - BPS - 1];
    let (i, j, k, l) = (buf[o - 1], buf[o + BPS - 1], buf[o + 2 * BPS - 1], buf[o + 3 * BPS - 1]);
    let mut out = [[0u8; 4]; 4]; // [row][column]
    match mode {
        DC_PRED => {
            let s: u32 = [a, b, c, d, i, j, k, l].iter().map(|&v| u32::from(v)).sum();
            out = [[((s + 4) >> 3) as u8; 4]; 4];
        }
        TM_PRED => {
            for (r, &lv) in [i, j, k, l].iter().enumerate() {
                for (col, &tv) in [a, b, c, d].iter().enumerate() {
                    out[r][col] = clip8(i32::from(lv) + i32::from(tv) - i32::from(x));
                }
            }
        }
        V_PRED => {
            out = [[avg3(x, a, b), avg3(a, b, c), avg3(b, c, d), avg3(c, d, e)]; 4];
        }
        H_PRED => {
            out = [[avg3(x, i, j); 4], [avg3(i, j, k); 4], [avg3(j, k, l); 4], [avg3(k, l, l); 4]];
        }
        B_RD_PRED => {
            out = [
                [avg3(i, x, a), avg3(x, a, b), avg3(a, b, c), avg3(b, c, d)],
                [avg3(j, i, x), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
                [avg3(k, j, i), avg3(j, i, x), avg3(i, x, a), avg3(x, a, b)],
                [avg3(l, k, j), avg3(k, j, i), avg3(j, i, x), avg3(i, x, a)],
            ];
        }
        B_LD_PRED => {
            out = [
                [avg3(a, b, c), avg3(b, c, d), avg3(c, d, e), avg3(d, e, f)],
                [avg3(b, c, d), avg3(c, d, e), avg3(d, e, f), avg3(e, f, g)],
                [avg3(c, d, e), avg3(d, e, f), avg3(e, f, g), avg3(f, g, h)],
                [avg3(d, e, f), avg3(e, f, g), avg3(f, g, h), avg3(g, h, h)],
            ];
        }
        B_VR_PRED => {
            out = [
                [avg2(x, a), avg2(a, b), avg2(b, c), avg2(c, d)],
                [avg3(i, x, a), avg3(x, a, b), avg3(a, b, c), avg3(b, c, d)],
                [avg3(j, i, x), avg2(x, a), avg2(a, b), avg2(b, c)],
                [avg3(k, j, i), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
            ];
        }
        B_VL_PRED => {
            out = [
                [avg2(a, b), avg2(b, c), avg2(c, d), avg2(d, e)],
                [avg3(a, b, c), avg3(b, c, d), avg3(c, d, e), avg3(d, e, f)],
                [avg2(b, c), avg2(c, d), avg2(d, e), avg3(e, f, g)],
                [avg3(b, c, d), avg3(c, d, e), avg3(d, e, f), avg3(f, g, h)],
            ];
        }
        B_HD_PRED => {
            out = [
                [avg2(i, x), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
                [avg2(j, i), avg3(j, i, x), avg2(i, x), avg3(i, x, a)],
                [avg2(k, j), avg3(k, j, i), avg2(j, i), avg3(j, i, x)],
                [avg2(l, k), avg3(l, k, j), avg2(k, j), avg3(k, j, i)],
            ];
        }
        _ => {
            // B_HU_PRED
            out = [
                [avg2(i, j), avg3(i, j, k), avg2(j, k), avg3(j, k, l)],
                [avg2(j, k), avg3(j, k, l), avg2(k, l), avg3(k, l, l)],
                [avg2(k, l), avg3(k, l, l), l, l],
                [l, l, l, l],
            ];
        }
    }
    for (r, row) in out.iter().enumerate() {
        buf[o + r * BPS..o + r * BPS + 4].copy_from_slice(row);
    }
}

impl Work {
    /// Predict and reconstruct one macroblock into the frame planes.
    fn reconstruct(&mut self, f: &mut Frame, mb: &Macroblock, mbx: usize, mby: usize) {
        let (ys, uvs) = (f.ystride, f.uvstride);
        let (x0, y0) = (mbx * 16, mby * 16);
        // Context: row above (127 on the first row), column on the left
        // (129 on the first column), and the corner.
        if mby == 0 {
            self.y[..22].fill(127);
            self.u[..10].fill(127);
            self.v[..10].fill(127);
        } else {
            let ya = (y0 - 1) * ys + x0;
            self.y[1..17].copy_from_slice(&f.y[ya..ya + 16]);
            if mbx + 1 < f.mbw {
                self.y[17..21].copy_from_slice(&f.y[ya + 16..ya + 20]);
            } else {
                self.y[17..21].fill(f.y[ya + 15]);
            }
            let ca = (y0 / 2 - 1) * uvs + x0 / 2;
            self.u[1..9].copy_from_slice(&f.u[ca..ca + 8]);
            self.v[1..9].copy_from_slice(&f.v[ca..ca + 8]);
            let corner = |p: &[u8], i: usize| if mbx == 0 { 129 } else { p[i - 1] };
            self.y[0] = corner(&f.y, ya);
            self.u[0] = corner(&f.u, ca);
            self.v[0] = corner(&f.v, ca);
        }
        for r in 0..16 {
            self.y[ORIGIN + r * BPS - 1] = if mbx == 0 { 129 } else { f.y[(y0 + r) * ys + x0 - 1] };
        }
        for r in 0..8 {
            let i = (y0 / 2 + r) * uvs + x0 / 2;
            self.u[ORIGIN + r * BPS - 1] = if mbx == 0 { 129 } else { f.u[i - 1] };
            self.v[ORIGIN + r * BPS - 1] = if mbx == 0 { 129 } else { f.v[i - 1] };
        }

        let (has_top, has_left) = (mby > 0, mbx > 0);
        if mb.is_i4 {
            // The top-right pixels of the macroblock are used by the right
            // column of blocks on every row.
            let tr: [u8; 4] = self.y[17..21].try_into().unwrap_or_default();
            for r in [3, 7, 11] {
                self.y[ORIGIN + r * BPS + 16..ORIGIN + r * BPS + 20].copy_from_slice(&tr);
            }
            for b in 0..16 {
                let o = ORIGIN + (b / 4) * 4 * BPS + (b % 4) * 4;
                predict4(&mut self.y, o, mb.bmodes[b]);
                idct_add(&mb.coeffs[b * 16..], mb.kind[b], &mut self.y, o);
            }
        } else {
            predict_block(&mut self.y, ORIGIN, 16, mb.ymode, has_top, has_left);
            for b in 0..16 {
                let o = ORIGIN + (b / 4) * 4 * BPS + (b % 4) * 4;
                idct_add(&mb.coeffs[b * 16..], mb.kind[b], &mut self.y, o);
            }
        }
        for (ch, buf) in [&mut self.u, &mut self.v].into_iter().enumerate() {
            predict_block(buf, ORIGIN, 8, mb.uvmode, has_top, has_left);
            for k in 0..4 {
                let b = 16 + ch * 4 + k;
                let o = ORIGIN + (k / 2) * 4 * BPS + (k % 2) * 4;
                idct_add(&mb.coeffs[b * 16..], mb.kind[b], buf, o);
            }
        }

        for r in 0..16 {
            let d = (y0 + r) * ys + x0;
            f.y[d..d + 16].copy_from_slice(&self.y[ORIGIN + r * BPS..ORIGIN + r * BPS + 16]);
        }
        for r in 0..8 {
            let d = (y0 / 2 + r) * uvs + x0 / 2;
            f.u[d..d + 8].copy_from_slice(&self.u[ORIGIN + r * BPS..ORIGIN + r * BPS + 8]);
            f.v[d..d + 8].copy_from_slice(&self.v[ORIGIN + r * BPS..ORIGIN + r * BPS + 8]);
        }
    }
}

// ---------------------------------------------------------------------------
// Frame planes and the loop filter

struct Frame {
    width: usize,
    height: usize,
    mbw: usize,
    mbh: usize,
    ystride: usize,
    uvstride: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Frame {
    fn new(w: u32, h: u32) -> Result<Frame> {
        let (mbw, mbh) = (w.div_ceil(16) as usize, h.div_ceil(16) as usize);
        let (ys, uvs) = (mbw * 16, mbw * 8);
        let mut f = Frame { width: w as usize, height: h as usize, mbw, mbh, ystride: ys, uvstride: uvs, y: Vec::new(), u: Vec::new(), v: Vec::new() };
        let err = |_| crate::image::Error::TooLarge { width: w, height: h };
        f.y.try_reserve_exact(ys * mbh * 16).map_err(err)?;
        f.u.try_reserve_exact(uvs * mbh * 8).map_err(err)?;
        f.v.try_reserve_exact(uvs * mbh * 8).map_err(err)?;
        Ok(f)
    }

    /// Make room for macroblock row `mby`.
    fn grow(&mut self, mby: usize) -> Result<()> {
        self.y.resize(self.ystride * (mby + 1) * 16, 0);
        self.u.resize(self.uvstride * (mby + 1) * 8, 0);
        self.v.resize(self.uvstride * (mby + 1) * 8, 0);
        Ok(())
    }

    /// Run the loop filter on macroblock row `mby`.
    fn filter_row(&mut self, mby: usize, infos: &[FilterInfo], simple: bool) {
        let (ys, uvs) = (self.ystride, self.uvstride);
        for (mbx, fi) in infos.iter().enumerate() {
            if fi.limit == 0 {
                continue;
            }
            let yo = mby * 16 * ys + mbx * 16;
            let uvo = mby * 8 * uvs + mbx * 8;
            let (limit, il, hev) = (fi.limit, fi.inner_limit, fi.hev_thresh);
            if simple {
                if mbx > 0 {
                    simple_edge(&mut self.y, yo, 1, ys, limit + 4);
                }
                if fi.inner {
                    for i in [4, 8, 12] {
                        simple_edge(&mut self.y, yo + i, 1, ys, limit);
                    }
                }
                if mby > 0 {
                    simple_edge(&mut self.y, yo, ys, 1, limit + 4);
                }
                if fi.inner {
                    for i in [4, 8, 12] {
                        simple_edge(&mut self.y, yo + i * ys, ys, 1, limit);
                    }
                }
                continue;
            }
            if mbx > 0 {
                edge(&mut self.y, yo, 1, ys, 16, limit + 4, il, hev, true);
                edge(&mut self.u, uvo, 1, uvs, 8, limit + 4, il, hev, true);
                edge(&mut self.v, uvo, 1, uvs, 8, limit + 4, il, hev, true);
            }
            if fi.inner {
                for i in [4, 8, 12] {
                    edge(&mut self.y, yo + i, 1, ys, 16, limit, il, hev, false);
                }
                edge(&mut self.u, uvo + 4, 1, uvs, 8, limit, il, hev, false);
                edge(&mut self.v, uvo + 4, 1, uvs, 8, limit, il, hev, false);
            }
            if mby > 0 {
                edge(&mut self.y, yo, ys, 1, 16, limit + 4, il, hev, true);
                edge(&mut self.u, uvo, uvs, 1, 8, limit + 4, il, hev, true);
                edge(&mut self.v, uvo, uvs, 1, 8, limit + 4, il, hev, true);
            }
            if fi.inner {
                for i in [4, 8, 12] {
                    edge(&mut self.y, yo + i * ys, ys, 1, 16, limit, il, hev, false);
                }
                edge(&mut self.u, uvo + 4 * uvs, uvs, 1, 8, limit, il, hev, false);
                edge(&mut self.v, uvo + 4 * uvs, uvs, 1, 8, limit, il, hev, false);
            }
        }
    }

    /// Convert to 0xFFRRGGBB with fancy upsampling of the chroma.
    fn to_rgb(&self) -> Result<Vec<u32>> {
        let (w, h) = (self.width, self.height);
        let mut px = util::alloc::<u32>(w * h, w as u32, h as u32)?;
        let ch = h.div_ceil(2);
        let uvs = self.uvstride;
        util::parallel_rows(&mut px, w, |y0, band| {
            for (i, out) in band.chunks_exact_mut(w).enumerate() {
                let y = y0 + i;
                // The nearer chroma row gets weight 3, the other weight 1.
                let (near, far) = if y == 0 {
                    (0, 0)
                } else if y & 1 == 1 {
                    ((y - 1) / 2, ((y + 1) / 2).min(ch - 1))
                } else {
                    (y / 2, y / 2 - 1)
                };
                let (u, v) = (&self.u[..], &self.v[..]);
                let row = |r: usize| r * uvs..r * uvs + uvs;
                upsample_row(
                    &self.y[y * self.ystride..y * self.ystride + w],
                    [&u[row(near)], &u[row(far)]],
                    [&v[row(near)], &v[row(far)]],
                    out,
                );
            }
        });
        Ok(px)
    }
}

/// One output row: luma `y`, and chroma rows (near, far) for U and V.
fn upsample_row(y: &[u8], u: [&[u8]; 2], v: [&[u8]; 2], out: &mut [u32]) {
    let w = y.len();
    // Chroma for one sample position: 3/4 near + 1/4 far vertically, and
    // the same mix horizontally between columns `a` (3) and `b` (1).
    let pair = |c: [&[u8]; 2], x: usize| (u32::from(c[0][x]), u32::from(c[1][x]));
    let edge = |c: [&[u8]; 2], x: usize| {
        let (n, f) = pair(c, x);
        (3 * n + f + 2) >> 2
    };
    out[0] = yuv_to_rgb(y[0], edge(u, 0), edge(v, 0));
    let inner = |c: [&[u8]; 2], x: usize| {
        // libwebp's diagonal form: exact for the 9-3-3-1 filter.
        let (tl, l) = pair(c, x - 1);
        let (t, cur) = pair(c, x);
        let avg = tl + t + l + cur + 8;
        let d12 = (avg + 2 * (t + l)) >> 3;
        let d03 = (avg + 2 * (tl + cur)) >> 3;
        ((d12 + tl) >> 1, (d03 + t) >> 1)
    };
    let pairs = (w - 1) >> 1;
    for x in 1..=pairs {
        let (u0, u1) = inner(u, x);
        let (v0, v1) = inner(v, x);
        out[2 * x - 1] = yuv_to_rgb(y[2 * x - 1], u0, v0);
        out[2 * x] = yuv_to_rgb(y[2 * x], u1, v1);
    }
    if w & 1 == 0 {
        out[w - 1] = yuv_to_rgb(y[w - 1], edge(u, pairs), edge(v, pairs));
    }
}

/// libwebp's fixed-point YUV to RGB (14-bit precision).
#[inline(always)]
fn yuv_to_rgb(y: u8, u: u32, v: u32) -> u32 {
    let mult = |v: i32, c: i32| (v * c) >> 8;
    let clip = |v: i32| if v & !16383 == 0 { (v >> 6) as u32 } else if v < 0 { 0 } else { 255 };
    let (y, u, v) = (mult(i32::from(y), 19077), u as i32, v as i32);
    let r = clip(y + mult(v, 26149) - 14234);
    let g = clip(y - mult(u, 6419) - mult(v, 13320) + 8708);
    let b = clip(y + mult(u, 33050) - 17685);
    0xFF00_0000 | r << 16 | g << 8 | b
}

#[inline(always)]
fn sclip(v: i32, lo: i32, hi: i32) -> i32 {
    v.clamp(lo, hi)
}

/// The simple filter across one 16-pixel edge. `step` crosses the edge,
/// `along` moves along it.
fn simple_edge(p: &mut [u8], o: usize, step: usize, along: usize, limit: i32) {
    let t = 2 * limit + 1;
    for i in 0..16 {
        let c = o + i * along;
        let (p1, p0, q0, q1) = (i32::from(p[c - 2 * step]), i32::from(p[c - step]), i32::from(p[c]), i32::from(p[c + step]));
        if 4 * (p0 - q0).abs() + (p1 - q1).abs() <= t {
            filter2(p, c, step, p1, p0, q0, q1);
        }
    }
}

/// Adjust p0 and q0 (the filter used on high-variance edges too).
#[inline(always)]
fn filter2(p: &mut [u8], c: usize, step: usize, p1: i32, p0: i32, q0: i32, q1: i32) {
    let a = 3 * (q0 - p0) + sclip(p1 - q1, -128, 127);
    let a1 = sclip((a + 4) >> 3, -16, 15);
    let a2 = sclip((a + 3) >> 3, -16, 15);
    p[c - step] = clip8(p0 + a2);
    p[c] = clip8(q0 - a1);
}

/// The normal filter across one edge of `n` pixels: macroblock edges
/// (`mb_edge`) change 3 pixels on each side, inner edges 2.
#[allow(clippy::too_many_arguments)]
fn edge(p: &mut [u8], o: usize, step: usize, along: usize, n: usize, limit: i32, inner_limit: i32, hev_thresh: i32, mb_edge: bool) {
    let t = 2 * limit + 1;
    for i in 0..n {
        let c = o + i * along;
        let px = |k: isize| i32::from(p[(c as isize + k * step as isize) as usize]);
        let (p3, p2, p1, p0, q0, q1, q2, q3) = (px(-4), px(-3), px(-2), px(-1), px(0), px(1), px(2), px(3));
        if 4 * (p0 - q0).abs() + (p1 - q1).abs() > t {
            continue;
        }
        let il = inner_limit;
        if (p3 - p2).abs() > il || (p2 - p1).abs() > il || (p1 - p0).abs() > il || (q3 - q2).abs() > il || (q2 - q1).abs() > il || (q1 - q0).abs() > il {
            continue;
        }
        if (p1 - p0).abs() > hev_thresh || (q1 - q0).abs() > hev_thresh {
            filter2(p, c, step, p1, p0, q0, q1);
        } else if mb_edge {
            let a = sclip(3 * (q0 - p0) + sclip(p1 - q1, -128, 127), -128, 127);
            let a1 = (27 * a + 63) >> 7;
            let a2 = (18 * a + 63) >> 7;
            let a3 = (9 * a + 63) >> 7;
            p[c - 3 * step] = clip8(p2 + a3);
            p[c - 2 * step] = clip8(p1 + a2);
            p[c - step] = clip8(p0 + a1);
            p[c] = clip8(q0 - a1);
            p[c + step] = clip8(q1 - a2);
            p[c + 2 * step] = clip8(q2 - a3);
        } else {
            let a = 3 * (q0 - p0);
            let a1 = sclip((a + 4) >> 3, -16, 15);
            let a2 = sclip((a + 3) >> 3, -16, 15);
            let a3 = (a1 + 1) >> 1;
            p[c - 2 * step] = clip8(p1 + a3);
            p[c - step] = clip8(p0 + a2);
            p[c] = clip8(q0 - a1);
            p[c + step] = clip8(q1 - a3);
        }
    }
}

// ---------------------------------------------------------------------------
// Tables from RFC 6386

/// Probabilities of the 4x4 intra modes, by the modes above and left.
const BMODE_PROBS: [u8; 900] = [
    231, 120, 48, 89, 115, 113, 120, 152, 112, 152, 179, 64, 126, 170, 118, 46, 70, 95,
    175, 69, 143, 80, 85, 82, 72, 155, 103, 56, 58, 10, 171, 218, 189, 17, 13, 152,
    144, 71, 10, 38, 171, 213, 144, 34, 26, 114, 26, 17, 163, 44, 195, 21, 10, 173,
    121, 24, 80, 195, 26, 62, 44, 64, 85, 170, 46, 55, 19, 136, 160, 33, 206, 71,
    63, 20, 8, 114, 114, 208, 12, 9, 226, 81, 40, 11, 96, 182, 84, 29, 16, 36,
    134, 183, 89, 137, 98, 101, 106, 165, 148, 72, 187, 100, 130, 157, 111, 32, 75, 80,
    66, 102, 167, 99, 74, 62, 40, 234, 128, 41, 53, 9, 178, 241, 141, 26, 8, 107,
    104, 79, 12, 27, 217, 255, 87, 17, 7, 74, 43, 26, 146, 73, 166, 49, 23, 157,
    65, 38, 105, 160, 51, 52, 31, 115, 128, 87, 68, 71, 44, 114, 51, 15, 186, 23,
    47, 41, 14, 110, 182, 183, 21, 17, 194, 66, 45, 25, 102, 197, 189, 23, 18, 22,
    88, 88, 147, 150, 42, 46, 45, 196, 205, 43, 97, 183, 117, 85, 38, 35, 179, 61,
    39, 53, 200, 87, 26, 21, 43, 232, 171, 56, 34, 51, 104, 114, 102, 29, 93, 77,
    107, 54, 32, 26, 51, 1, 81, 43, 31, 39, 28, 85, 171, 58, 165, 90, 98, 64,
    34, 22, 116, 206, 23, 34, 43, 166, 73, 68, 25, 106, 22, 64, 171, 36, 225, 114,
    34, 19, 21, 102, 132, 188, 16, 76, 124, 62, 18, 78, 95, 85, 57, 50, 48, 51,
    193, 101, 35, 159, 215, 111, 89, 46, 111, 60, 148, 31, 172, 219, 228, 21, 18, 111,
    112, 113, 77, 85, 179, 255, 38, 120, 114, 40, 42, 1, 196, 245, 209, 10, 25, 109,
    100, 80, 8, 43, 154, 1, 51, 26, 71, 88, 43, 29, 140, 166, 213, 37, 43, 154,
    61, 63, 30, 155, 67, 45, 68, 1, 209, 142, 78, 78, 16, 255, 128, 34, 197, 171,
    41, 40, 5, 102, 211, 183, 4, 1, 221, 51, 50, 17, 168, 209, 192, 23, 25, 82,
    125, 98, 42, 88, 104, 85, 117, 175, 82, 95, 84, 53, 89, 128, 100, 113, 101, 45,
    75, 79, 123, 47, 51, 128, 81, 171, 1, 57, 17, 5, 71, 102, 57, 53, 41, 49,
    115, 21, 2, 10, 102, 255, 166, 23, 6, 38, 33, 13, 121, 57, 73, 26, 1, 85,
    41, 10, 67, 138, 77, 110, 90, 47, 114, 101, 29, 16, 10, 85, 128, 101, 196, 26,
    57, 18, 10, 102, 102, 213, 34, 20, 43, 117, 20, 15, 36, 163, 128, 68, 1, 26,
    138, 31, 36, 171, 27, 166, 38, 44, 229, 67, 87, 58, 169, 82, 115, 26, 59, 179,
    63, 59, 90, 180, 59, 166, 93, 73, 154, 40, 40, 21, 116, 143, 209, 34, 39, 175,
    57, 46, 22, 24, 128, 1, 54, 17, 37, 47, 15, 16, 183, 34, 223, 49, 45, 183,
    46, 17, 33, 183, 6, 98, 15, 32, 183, 65, 32, 73, 115, 28, 128, 23, 128, 205,
    40, 3, 9, 115, 51, 192, 18, 6, 223, 87, 37, 9, 115, 59, 77, 64, 21, 47,
    104, 55, 44, 218, 9, 54, 53, 130, 226, 64, 90, 70, 205, 40, 41, 23, 26, 57,
    54, 57, 112, 184, 5, 41, 38, 166, 213, 30, 34, 26, 133, 152, 116, 10, 32, 134,
    75, 32, 12, 51, 192, 255, 160, 43, 51, 39, 19, 53, 221, 26, 114, 32, 73, 255,
    31, 9, 65, 234, 2, 15, 1, 118, 73, 88, 31, 35, 67, 102, 85, 55, 186, 85,
    56, 21, 23, 111, 59, 205, 45, 37, 192, 55, 38, 70, 124, 73, 102, 1, 34, 98,
    102, 61, 71, 37, 34, 53, 31, 243, 192, 69, 60, 71, 38, 73, 119, 28, 222, 37,
    68, 45, 128, 34, 1, 47, 11, 245, 171, 62, 17, 19, 70, 146, 85, 55, 62, 70,
    75, 15, 9, 9, 64, 255, 184, 119, 16, 37, 43, 37, 154, 100, 163, 85, 160, 1,
    63, 9, 92, 136, 28, 64, 32, 201, 85, 86, 6, 28, 5, 64, 255, 25, 248, 1,
    56, 8, 17, 132, 137, 255, 55, 116, 128, 58, 15, 20, 82, 135, 57, 26, 121, 40,
    164, 50, 31, 137, 154, 133, 25, 35, 218, 51, 103, 44, 131, 131, 123, 31, 6, 158,
    86, 40, 64, 135, 148, 224, 45, 183, 128, 22, 26, 17, 131, 240, 154, 14, 1, 209,
    83, 12, 13, 54, 192, 255, 68, 47, 28, 45, 16, 21, 91, 64, 222, 7, 1, 197,
    56, 21, 39, 155, 60, 138, 23, 102, 213, 85, 26, 85, 85, 128, 128, 32, 146, 171,
    18, 11, 7, 63, 144, 171, 4, 4, 246, 35, 27, 10, 146, 174, 171, 12, 26, 128,
    190, 80, 35, 99, 180, 80, 126, 54, 45, 85, 126, 47, 87, 176, 51, 41, 20, 32,
    101, 75, 128, 139, 118, 146, 116, 128, 85, 56, 41, 15, 176, 236, 85, 37, 9, 62,
    146, 36, 19, 30, 171, 255, 97, 27, 20, 71, 30, 17, 119, 118, 255, 17, 18, 138,
    101, 38, 60, 138, 55, 70, 43, 26, 142, 138, 45, 61, 62, 219, 1, 81, 188, 64,
    32, 41, 20, 117, 151, 142, 20, 21, 163, 112, 19, 12, 61, 195, 128, 48, 4, 24,
];

/// The default token probabilities.
const COEFF_PROBS: [u8; 1056] = [
    128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128,
    128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 253, 136, 254, 255, 228, 219, 128, 128, 128, 128, 128,
    189, 129, 242, 255, 227, 213, 255, 219, 128, 128, 128, 106, 126, 227, 252, 214, 209, 255, 255, 128, 128, 128,
    1, 98, 248, 255, 236, 226, 255, 255, 128, 128, 128, 181, 133, 238, 254, 221, 234, 255, 154, 128, 128, 128,
    78, 134, 202, 247, 198, 180, 255, 219, 128, 128, 128, 1, 185, 249, 255, 243, 255, 128, 128, 128, 128, 128,
    184, 150, 247, 255, 236, 224, 128, 128, 128, 128, 128, 77, 110, 216, 255, 236, 230, 128, 128, 128, 128, 128,
    1, 101, 251, 255, 241, 255, 128, 128, 128, 128, 128, 170, 139, 241, 252, 236, 209, 255, 255, 128, 128, 128,
    37, 116, 196, 243, 228, 255, 255, 255, 128, 128, 128, 1, 204, 254, 255, 245, 255, 128, 128, 128, 128, 128,
    207, 160, 250, 255, 238, 128, 128, 128, 128, 128, 128, 102, 103, 231, 255, 211, 171, 128, 128, 128, 128, 128,
    1, 152, 252, 255, 240, 255, 128, 128, 128, 128, 128, 177, 135, 243, 255, 234, 225, 128, 128, 128, 128, 128,
    80, 129, 211, 255, 194, 224, 128, 128, 128, 128, 128, 1, 1, 255, 128, 128, 128, 128, 128, 128, 128, 128,
    246, 1, 255, 128, 128, 128, 128, 128, 128, 128, 128, 255, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128,
    198, 35, 237, 223, 193, 187, 162, 160, 145, 155, 62, 131, 45, 198, 221, 172, 176, 220, 157, 252, 221, 1,
    68, 47, 146, 208, 149, 167, 221, 162, 255, 223, 128, 1, 149, 241, 255, 221, 224, 255, 255, 128, 128, 128,
    184, 141, 234, 253, 222, 220, 255, 199, 128, 128, 128, 81, 99, 181, 242, 176, 190, 249, 202, 255, 255, 128,
    1, 129, 232, 253, 214, 197, 242, 196, 255, 255, 128, 99, 121, 210, 250, 201, 198, 255, 202, 128, 128, 128,
    23, 91, 163, 242, 170, 187, 247, 210, 255, 255, 128, 1, 200, 246, 255, 234, 255, 128, 128, 128, 128, 128,
    109, 178, 241, 255, 231, 245, 255, 255, 128, 128, 128, 44, 130, 201, 253, 205, 192, 255, 255, 128, 128, 128,
    1, 132, 239, 251, 219, 209, 255, 165, 128, 128, 128, 94, 136, 225, 251, 218, 190, 255, 255, 128, 128, 128,
    22, 100, 174, 245, 186, 161, 255, 199, 128, 128, 128, 1, 182, 249, 255, 232, 235, 128, 128, 128, 128, 128,
    124, 143, 241, 255, 227, 234, 128, 128, 128, 128, 128, 35, 77, 181, 251, 193, 211, 255, 205, 128, 128, 128,
    1, 157, 247, 255, 236, 231, 255, 255, 128, 128, 128, 121, 141, 235, 255, 225, 227, 255, 255, 128, 128, 128,
    45, 99, 188, 251, 195, 217, 255, 224, 128, 128, 128, 1, 1, 251, 255, 213, 255, 128, 128, 128, 128, 128,
    203, 1, 248, 255, 255, 128, 128, 128, 128, 128, 128, 137, 1, 177, 255, 224, 255, 128, 128, 128, 128, 128,
    253, 9, 248, 251, 207, 208, 255, 192, 128, 128, 128, 175, 13, 224, 243, 193, 185, 249, 198, 255, 255, 128,
    73, 17, 171, 221, 161, 179, 236, 167, 255, 234, 128, 1, 95, 247, 253, 212, 183, 255, 255, 128, 128, 128,
    239, 90, 244, 250, 211, 209, 255, 255, 128, 128, 128, 155, 77, 195, 248, 188, 195, 255, 255, 128, 128, 128,
    1, 24, 239, 251, 218, 219, 255, 205, 128, 128, 128, 201, 51, 219, 255, 196, 186, 128, 128, 128, 128, 128,
    69, 46, 190, 239, 201, 218, 255, 228, 128, 128, 128, 1, 191, 251, 255, 255, 128, 128, 128, 128, 128, 128,
    223, 165, 249, 255, 213, 255, 128, 128, 128, 128, 128, 141, 124, 248, 255, 255, 128, 128, 128, 128, 128, 128,
    1, 16, 248, 255, 255, 128, 128, 128, 128, 128, 128, 190, 36, 230, 255, 236, 255, 128, 128, 128, 128, 128,
    149, 1, 255, 128, 128, 128, 128, 128, 128, 128, 128, 1, 226, 255, 128, 128, 128, 128, 128, 128, 128, 128,
    247, 192, 255, 128, 128, 128, 128, 128, 128, 128, 128, 240, 128, 255, 128, 128, 128, 128, 128, 128, 128, 128,
    1, 134, 252, 255, 255, 128, 128, 128, 128, 128, 128, 213, 62, 250, 255, 255, 128, 128, 128, 128, 128, 128,
    55, 93, 255, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128,
    128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128,
    202, 24, 213, 235, 186, 191, 220, 160, 240, 175, 255, 126, 38, 182, 232, 169, 184, 228, 174, 255, 187, 128,
    61, 46, 138, 219, 151, 178, 240, 170, 255, 216, 128, 1, 112, 230, 250, 199, 191, 247, 159, 255, 255, 128,
    166, 109, 228, 252, 211, 215, 255, 174, 128, 128, 128, 39, 77, 162, 232, 172, 180, 245, 178, 255, 255, 128,
    1, 52, 220, 246, 198, 199, 249, 220, 255, 255, 128, 124, 74, 191, 243, 183, 193, 250, 221, 255, 255, 128,
    24, 71, 130, 219, 154, 170, 243, 182, 255, 255, 128, 1, 182, 225, 249, 219, 240, 255, 224, 128, 128, 128,
    149, 150, 226, 252, 216, 205, 255, 171, 128, 128, 128, 28, 108, 170, 242, 183, 194, 254, 223, 255, 255, 128,
    1, 81, 230, 252, 204, 203, 255, 192, 128, 128, 128, 123, 102, 209, 247, 188, 196, 255, 233, 128, 128, 128,
    20, 95, 153, 243, 164, 173, 255, 203, 128, 128, 128, 1, 222, 248, 255, 216, 213, 128, 128, 128, 128, 128,
    168, 175, 246, 252, 235, 205, 255, 255, 128, 128, 128, 47, 116, 215, 255, 211, 212, 255, 255, 128, 128, 128,
    1, 121, 236, 253, 212, 214, 255, 255, 128, 128, 128, 141, 84, 213, 252, 201, 202, 255, 219, 128, 128, 128,
    42, 80, 160, 240, 162, 185, 255, 205, 128, 128, 128, 1, 1, 255, 128, 128, 128, 128, 128, 128, 128, 128,
    244, 1, 255, 128, 128, 128, 128, 128, 128, 128, 128, 238, 1, 255, 128, 128, 128, 128, 128, 128, 128, 128,
];

/// Probabilities that a token probability is updated in the header.
const COEFF_UPDATE_PROBS: [u8; 1056] = [
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 176, 246, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    223, 241, 252, 255, 255, 255, 255, 255, 255, 255, 255, 249, 253, 253, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 244, 252, 255, 255, 255, 255, 255, 255, 255, 255, 234, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    253, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 246, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    239, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255, 254, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 248, 254, 255, 255, 255, 255, 255, 255, 255, 255, 251, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    251, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255, 254, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 254, 253, 255, 254, 255, 255, 255, 255, 255, 255, 250, 255, 254, 255, 254, 255, 255, 255, 255, 255, 255,
    254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    217, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 225, 252, 241, 253, 255, 255, 254, 255, 255, 255, 255,
    234, 250, 241, 250, 253, 255, 253, 254, 255, 255, 255, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    223, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255, 238, 253, 254, 254, 255, 255, 255, 255, 255, 255, 255,
    255, 248, 254, 255, 255, 255, 255, 255, 255, 255, 255, 249, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 253, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    247, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255, 252, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    253, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 254, 253, 255, 255, 255, 255, 255, 255, 255, 255, 250, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    186, 251, 250, 255, 255, 255, 255, 255, 255, 255, 255, 234, 251, 244, 254, 255, 255, 255, 255, 255, 255, 255,
    251, 251, 243, 253, 254, 255, 254, 255, 255, 255, 255, 255, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    236, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255, 251, 253, 253, 254, 254, 255, 255, 255, 255, 255, 255,
    255, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255, 254, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    254, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    248, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 250, 254, 252, 254, 255, 255, 255, 255, 255, 255, 255,
    248, 254, 249, 253, 255, 255, 255, 255, 255, 255, 255, 255, 253, 253, 255, 255, 255, 255, 255, 255, 255, 255,
    246, 253, 253, 255, 255, 255, 255, 255, 255, 255, 255, 252, 254, 251, 254, 254, 255, 255, 255, 255, 255, 255,
    255, 254, 252, 255, 255, 255, 255, 255, 255, 255, 255, 248, 254, 253, 255, 255, 255, 255, 255, 255, 255, 255,
    253, 255, 254, 254, 255, 255, 255, 255, 255, 255, 255, 255, 251, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    245, 251, 254, 255, 255, 255, 255, 255, 255, 255, 255, 253, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 251, 253, 255, 255, 255, 255, 255, 255, 255, 255, 252, 253, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 252, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    249, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 254, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 253, 255, 255, 255, 255, 255, 255, 255, 255, 250, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    254, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
];

const DC_TABLE: [u16; 128] = [
    4, 5, 6, 7, 8, 9, 10, 10, 11, 12, 13, 14, 15, 16, 17, 17,
    18, 19, 20, 20, 21, 21, 22, 22, 23, 23, 24, 25, 25, 26, 27, 28,
    29, 30, 31, 32, 33, 34, 35, 36, 37, 37, 38, 39, 40, 41, 42, 43,
    44, 45, 46, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58,
    59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74,
    75, 76, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89,
    91, 93, 95, 96, 98, 100, 101, 102, 104, 106, 108, 110, 112, 114, 116, 118,
    122, 124, 126, 128, 130, 132, 134, 136, 138, 140, 143, 145, 148, 151, 154, 157,
];

const AC_TABLE: [u16; 128] = [
    4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
    20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35,
    36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51,
    52, 53, 54, 55, 56, 57, 58, 60, 62, 64, 66, 68, 70, 72, 74, 76,
    78, 80, 82, 84, 86, 88, 90, 92, 94, 96, 98, 100, 102, 104, 106, 108,
    110, 112, 114, 116, 119, 122, 125, 128, 131, 134, 137, 140, 143, 146, 149, 152,
    155, 158, 161, 164, 167, 170, 173, 177, 181, 185, 189, 193, 197, 201, 205, 209,
    213, 217, 221, 225, 229, 234, 239, 245, 249, 254, 259, 264, 269, 274, 279, 284,
];
