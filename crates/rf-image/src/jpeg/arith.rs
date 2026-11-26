//! Arithmetic entropy decoding (ITU T.81 Annex D and sections F.2.4 and
//! G.2): the QM coder with its adaptive statistics, for sequential and
//! progressive scans. It follows libjpeg's `jdarith.c`.

use super::{Entropy, FORMAT, Kind, ScanInfo, State, ZIGZAG, find_restart};
use crate::image::Result;
use crate::util::corrupt;

/// Table D.2: (Qe, next index after an LPS, next index after an MPS,
/// switch the MPS after an LPS). Entry 113 is a fixed 0.5 probability.
#[rustfmt::skip]
const QE: [(u16, u8, u8, bool); 114] = [
    (0x5a1d, 1, 1, true), (0x2586, 14, 2, false), (0x1114, 16, 3, false), (0x080b, 18, 4, false),
    (0x03d8, 20, 5, false), (0x01da, 23, 6, false), (0x00e5, 25, 7, false), (0x006f, 28, 8, false),
    (0x0036, 30, 9, false), (0x001a, 33, 10, false), (0x000d, 35, 11, false), (0x0006, 9, 12, false),
    (0x0003, 10, 13, false), (0x0001, 12, 13, false), (0x5a7f, 15, 15, true), (0x3f25, 36, 16, false),
    (0x2cf2, 38, 17, false), (0x207c, 39, 18, false), (0x17b9, 40, 19, false), (0x1182, 42, 20, false),
    (0x0cef, 43, 21, false), (0x09a1, 45, 22, false), (0x072f, 46, 23, false), (0x055c, 48, 24, false),
    (0x0406, 49, 25, false), (0x0303, 51, 26, false), (0x0240, 52, 27, false), (0x01b1, 54, 28, false),
    (0x0144, 56, 29, false), (0x00f5, 57, 30, false), (0x00b7, 59, 31, false), (0x008a, 60, 32, false),
    (0x0068, 62, 33, false), (0x004e, 63, 34, false), (0x003b, 32, 35, false), (0x002c, 33, 9, false),
    (0x5ae1, 37, 37, true), (0x484c, 64, 38, false), (0x3a0d, 65, 39, false), (0x2ef1, 67, 40, false),
    (0x261f, 68, 41, false), (0x1f33, 69, 42, false), (0x19a8, 70, 43, false), (0x1518, 72, 44, false),
    (0x1177, 73, 45, false), (0x0e74, 74, 46, false), (0x0bfb, 75, 47, false), (0x09f8, 77, 48, false),
    (0x0861, 78, 49, false), (0x0706, 79, 50, false), (0x05cd, 48, 51, false), (0x04de, 50, 52, false),
    (0x040f, 50, 53, false), (0x0363, 51, 54, false), (0x02d4, 52, 55, false), (0x025c, 53, 56, false),
    (0x01f8, 54, 57, false), (0x01a4, 55, 58, false), (0x0160, 56, 59, false), (0x0125, 57, 60, false),
    (0x00f6, 58, 61, false), (0x00cb, 59, 62, false), (0x00ab, 61, 63, false), (0x008f, 61, 32, false),
    (0x5b12, 65, 65, true), (0x4d04, 80, 66, false), (0x412c, 81, 67, false), (0x37d8, 82, 68, false),
    (0x2fe8, 83, 69, false), (0x293c, 84, 70, false), (0x2379, 86, 71, false), (0x1edf, 87, 72, false),
    (0x1aa9, 87, 73, false), (0x174e, 72, 74, false), (0x1424, 72, 75, false), (0x119c, 74, 76, false),
    (0x0f6b, 74, 77, false), (0x0d51, 75, 78, false), (0x0bb6, 77, 79, false), (0x0a40, 77, 48, false),
    (0x5832, 80, 81, true), (0x4d1c, 88, 82, false), (0x438e, 89, 83, false), (0x3bdd, 90, 84, false),
    (0x34ee, 91, 85, false), (0x2eae, 92, 86, false), (0x299a, 93, 87, false), (0x2516, 86, 71, false),
    (0x5570, 88, 89, true), (0x4ca9, 95, 90, false), (0x44d9, 96, 91, false), (0x3e22, 97, 92, false),
    (0x3824, 99, 93, false), (0x32b4, 99, 94, false), (0x2e17, 93, 86, false), (0x56a8, 95, 96, true),
    (0x4f46, 101, 97, false), (0x47e5, 102, 98, false), (0x41cf, 103, 99, false), (0x3c3d, 104, 100, false),
    (0x375e, 99, 93, false), (0x5231, 105, 102, false), (0x4c0f, 106, 103, false), (0x4639, 107, 104, false),
    (0x415e, 103, 99, false), (0x5627, 105, 106, true), (0x50e7, 108, 107, false), (0x4b85, 109, 103, false),
    (0x5597, 110, 109, false), (0x504f, 111, 107, false), (0x5a10, 110, 111, true), (0x5522, 112, 109, false),
    (0x59eb, 112, 111, true), (0x5a1d, 113, 113, false),
];

/// The bin with the fixed probability 0.5 (it never changes).
const FIXED: u8 = 113;

/// The QM decoder: the C and A registers and the byte input.
struct Coder<'a> {
    d: &'a [u8],
    pos: usize,
    /// A marker was reached: zeros are fed from now on (legal here).
    marker: bool,
    c: u64,
    a: u32,
    ct: i32,
}

impl Coder<'_> {
    fn reset(&mut self) {
        self.c = 0;
        self.a = 0;
        self.ct = -16; // read two bytes first
    }

    fn byte(&mut self) -> u64 {
        if self.marker {
            return 0;
        }
        let Some(&b) = self.d.get(self.pos) else {
            self.marker = true;
            return 0;
        };
        self.pos += 1;
        if b != 0xFF {
            return b as u64;
        }
        while self.d.get(self.pos) == Some(&0xFF) {
            self.pos += 1;
        }
        if self.d.get(self.pos) == Some(&0) {
            self.pos += 1;
            return 0xFF;
        }
        // a marker: leave it for the marker parser
        self.pos -= 1;
        self.marker = true;
        0
    }

    /// Decode a decision with the fixed probability 0.5.
    fn fixed(&mut self) -> bool {
        let mut st = FIXED;
        self.decode(&mut st)
    }

    /// Decode one binary decision with the statistics bin `st` (section
    /// D.2: MPS bit in bit 7, state index below).
    #[inline]
    fn decode(&mut self, st: &mut u8) -> bool {
        while self.a < 0x8000 {
            self.ct -= 1;
            if self.ct < 0 {
                let data = self.byte();
                self.c = (self.c << 8) | data;
                self.ct += 8;
                if self.ct < 0 {
                    self.ct += 1;
                    if self.ct == 0 {
                        self.a = 0x8000; // two bytes are in: becomes 0x10000 below
                    }
                }
            }
            self.a <<= 1;
        }
        let sv = *st;
        let (qe, nlps, nmps, switch) = QE[(sv & 0x7F) as usize % QE.len()];
        let qe = qe as u32;
        let mps = sv & 0x80;
        let after_lps = (if switch { mps ^ 0x80 } else { mps }) | nlps;
        self.a -= qe;
        let temp = (self.a as u64) << (self.ct.clamp(0, 31) as u32);
        if self.c >= temp {
            self.c -= temp;
            // conditional exchange: the LPS sub-interval was taken
            if self.a < qe {
                self.a = qe;
                *st = mps | nmps;
                mps != 0
            } else {
                self.a = qe;
                *st = after_lps;
                mps == 0
            }
        } else if self.a < 0x8000 {
            if self.a < qe {
                *st = after_lps;
                mps == 0
            } else {
                *st = mps | nmps;
                mps != 0
            }
        } else {
            mps != 0
        }
    }
}

/// Arithmetic decoder for one scan.
pub(super) struct ArithDecoder<'a> {
    coder: Coder<'a>,
    kind: Kind,
    ss: usize,
    se: usize,
    al: u32,
    ns: usize,
    dc_tab: [usize; 4],
    ac_tab: [usize; 4],
    /// Conditioning (DAC): DC lower and upper bounds, AC Kx.
    dc_l: [u8; 4],
    dc_u: [u8; 4],
    ac_k: [u8; 4],
    dc_stats: [[u8; 64]; 4],
    ac_stats: [[u8; 256]; 4],
    dc_context: [usize; 4],
    last_dc: [i32; 4],
}

fn overflow() -> crate::image::Error {
    corrupt(FORMAT, "bad arithmetic code")
}

impl ArithDecoder<'_> {
    /// Clear the statistics this scan uses (start of scan and restarts).
    fn reset_stats(&mut self) {
        for sc in 0..self.ns {
            if matches!(self.kind, Kind::Sequential | Kind::DcFirst) {
                self.dc_stats[self.dc_tab[sc]] = [0; 64];
                self.last_dc[sc] = 0;
                self.dc_context[sc] = 0;
            }
            if matches!(self.kind, Kind::Sequential | Kind::AcFirst | Kind::AcRefine) {
                self.ac_stats[self.ac_tab[sc]] = [0; 256];
            }
        }
        self.coder.reset();
    }

    /// The magnitude and the bits of a value (figures F.23 and F.24).
    /// `st` is the bin after the sign; `x1` the first magnitude bin.
    fn value(&mut self, ac: bool, t: usize, mut st: usize, x1: usize) -> Result<i32> {
        let stats: &mut [u8] = if ac { &mut self.ac_stats[t] } else { &mut self.dc_stats[t] };
        let mut m = self.coder.decode(&mut stats[st]) as i32;
        if m != 0 && (!ac || self.coder.decode(&mut stats[st])) {
            m <<= ac as u32;
            st = x1;
            while self.coder.decode(&mut stats[st]) {
                m <<= 1;
                if m >= 0x8000 {
                    return Err(overflow());
                }
                st += 1;
            }
        }
        let mut v = m;
        st += 14;
        let mut bit = m >> 1;
        while bit != 0 {
            if self.coder.decode(&mut stats[st]) {
                v |= bit;
            }
            bit >>= 1;
        }
        Ok(v + 1)
    }

    /// A DC difference (figure F.19) added to the prediction.
    fn dc(&mut self, sc: usize) -> Result<i32> {
        let t = self.dc_tab[sc];
        let s0 = self.dc_context[sc];
        if !self.coder.decode(&mut self.dc_stats[t][s0]) {
            self.dc_context[sc] = 0;
        } else {
            let sign = self.coder.decode(&mut self.dc_stats[t][s0 + 1]);
            let st = s0 + 2 + sign as usize;
            // the context needs the magnitude category: peek at it through `value`
            let v = self.value(false, t, st, 20)?;
            let m = v - 1; // the magnitude without its low bits is enough below
            let cat = if m == 0 { 0 } else { 1 << (31 - (m as u32).leading_zeros()) };
            let (l, u) = (self.dc_l[t] as u32, self.dc_u[t] as u32);
            self.dc_context[sc] = if cat < (1 << l) >> 1 {
                0
            } else if cat > (1 << u) >> 1 {
                12 + 4 * sign as usize
            } else {
                4 + 4 * sign as usize
            };
            self.last_dc[sc] = self.last_dc[sc].wrapping_add(if sign { -v } else { v }) & 0xFFFF;
        }
        Ok(self.last_dc[sc])
    }

    /// AC coefficients `k0..=se` (figure F.20 and G.2).
    fn ac_first(&mut self, sc: usize, blk: &mut [i16; 64], k0: usize) -> Result<()> {
        let t = self.ac_tab[sc];
        let kx = self.ac_k[t] as usize;
        let mut k = k0;
        while k <= self.se {
            let mut st = 3 * (k - 1);
            if self.coder.decode(&mut self.ac_stats[t][st]) {
                break; // end of block
            }
            while !self.coder.decode(&mut self.ac_stats[t][st + 1]) {
                st += 3;
                k += 1;
                if k > self.se {
                    return Err(overflow());
                }
            }
            let sign = self.coder.fixed();
            let v = self.value(true, t, st + 2, if k <= kx { 189 } else { 217 })?;
            let v = if sign { -v } else { v };
            blk[ZIGZAG[k] as usize] = v.wrapping_shl(self.al) as i16;
            k += 1;
        }
        Ok(())
    }

    fn ac_refine(&mut self, blk: &mut [i16; 64]) -> Result<()> {
        let t = self.ac_tab[0];
        let p1 = (1i32 << self.al) as i16;
        let m1 = (-1i32 << self.al) as i16;
        // end of block of the earlier scans
        let mut kex = self.se;
        while kex > 0 && blk[ZIGZAG[kex] as usize] == 0 {
            kex -= 1;
        }
        let mut k = self.ss;
        while k <= self.se {
            let mut st = 3 * (k - 1);
            if k > kex && self.coder.decode(&mut self.ac_stats[t][st]) {
                break;
            }
            loop {
                let c = &mut blk[ZIGZAG[k] as usize];
                if *c != 0 {
                    if self.coder.decode(&mut self.ac_stats[t][st + 2]) {
                        *c = if *c < 0 { c.wrapping_add(m1) } else { c.wrapping_add(p1) };
                    }
                    break;
                }
                if self.coder.decode(&mut self.ac_stats[t][st + 1]) {
                    *c = if self.coder.fixed() { m1 } else { p1 };
                    break;
                }
                st += 3;
                k += 1;
                if k > self.se {
                    return Err(overflow());
                }
            }
            k += 1;
        }
        Ok(())
    }
}

impl<'a> Entropy<'a> for ArithDecoder<'a> {
    fn new(st: &'a State, scan: &ScanInfo, d: &'a [u8], pos: usize) -> Result<Self> {
        let ns = scan.comps.len();
        let mut e = ArithDecoder {
            coder: Coder { d, pos, marker: false, c: 0, a: 0, ct: -16 },
            kind: scan.kind,
            ss: scan.ss,
            se: scan.se,
            al: scan.al,
            ns,
            dc_tab: [0; 4],
            ac_tab: [0; 4],
            dc_l: [0; 4],
            dc_u: [0; 4],
            ac_k: [0; 4],
            dc_stats: [[0; 64]; 4],
            ac_stats: [[0; 256]; 4],
            dc_context: [0; 4],
            last_dc: [0; 4],
        };
        for i in 0..ns {
            e.dc_tab[i] = scan.dc_tab[i];
            e.ac_tab[i] = scan.ac_tab[i];
        }
        for t in 0..4 {
            e.dc_l[t] = st.dac_dc[t] & 15;
            e.dc_u[t] = st.dac_dc[t] >> 4;
            e.ac_k[t] = st.dac_ac[t];
        }
        e.reset_stats();
        Ok(e)
    }

    #[inline]
    fn block(&mut self, sc: usize, blk: &mut [i16; 64]) -> Result<()> {
        match self.kind {
            Kind::Sequential => {
                *blk = [0; 64];
                blk[0] = self.dc(sc)? as i16;
                self.ac_first(sc, blk, 1)
            }
            Kind::DcFirst => {
                blk[0] = self.dc(sc)?.wrapping_shl(self.al) as i16;
                Ok(())
            }
            Kind::DcRefine => {
                if self.coder.fixed() {
                    blk[0] |= (1i32 << self.al) as i16;
                }
                Ok(())
            }
            Kind::AcFirst => self.ac_first(sc, blk, self.ss),
            Kind::AcRefine => self.ac_refine(blk),
        }
    }

    fn restart(&mut self) {
        let (pos, marker) = find_restart(self.coder.d, self.coder.pos);
        self.coder.pos = pos;
        self.coder.marker = marker;
        self.reset_stats();
    }

    fn end(&self) -> usize {
        self.coder.pos
    }
}
