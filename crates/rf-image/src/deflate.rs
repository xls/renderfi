//! A deflate compressor (RFC 1951, raw, no zlib header).
//!
//! LZ77 with hash chains over a 32 KiB window and lazy matching. Each block
//! is written as dynamic Huffman, fixed Huffman or stored, whichever is the
//! smallest. Huffman lengths are limited with package-merge, so the codes are
//! optimal and complete.

const WINDOW: usize = 1 << 15;
const WMASK: usize = WINDOW - 1;
const HASH_BITS: u32 = 15;
const NONE: u32 = u32::MAX;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
/// Chain steps per search in [`compress`]: small output, slower.
pub const BEST: u32 = 256;
/// Chain steps per search for data that must be packed quickly (PNG
/// files of screenshots): a bit bigger, many times faster.
pub const FAST: u32 = 16;
/// Search less when the previous match is at least this long.
const GOOD: usize = 16;
/// Do not look for a better match after one this long.
const LAZY: usize = 64;
/// Stop the search at a match this long.
const NICE: usize = 258;
/// A 3-byte match further away than this costs more than 3 literals.
const TOO_FAR: usize = 4096;
/// Tokens per block.
const BLOCK_TOKENS: usize = 1 << 14;
/// Bytes per stored block.
const MAX_STORED: usize = 65535;

const END_OF_BLOCK: usize = 256;
const LIT_CODES: usize = 286;
const DIST_CODES: usize = 30;
/// Order of the code-length code lengths in the block header.
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Compress `data` into a raw deflate stream, as small as this compressor
/// can make it.
pub fn compress(data: &[u8]) -> Vec<u8> {
    compress_with(data, BEST)
}

/// Compress `data` into a raw deflate stream, following hash chains at most
/// `max_chain` steps per search ([`BEST`], [`FAST`] or any value from 1).
pub fn compress_with(data: &[u8], max_chain: u32) -> Vec<u8> {
    let n = data.len();
    let mut enc = Encoder::new(n);
    let mut m = Matcher::new(data, max_chain.max(4));
    let mut pos = 0;
    // A match found at `pos - 1`, kept while we look one byte ahead.
    let mut pending = false;
    let (mut prev_len, mut prev_dist) = (0, 0);
    while pos < n {
        let (len, dist) = if pos + MIN_MATCH <= n {
            let cand = m.insert(pos);
            if prev_len < LAZY {
                m.longest(pos, cand, prev_len)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };
        if pending && prev_len >= MIN_MATCH && len <= prev_len {
            enc.add_match(prev_len, prev_dist);
            let end = pos - 1 + prev_len;
            for q in pos + 1..end.min(n.saturating_sub(MIN_MATCH - 1)) {
                m.insert(q);
            }
            pos = end;
            pending = false;
            prev_len = 0;
            enc.flush_if_full(data, pos);
        } else {
            if pending {
                enc.add_literal(data[pos - 1]);
                enc.flush_if_full(data, pos);
            }
            pending = true;
            (prev_len, prev_dist) = (len, dist);
            pos += 1;
        }
    }
    if pending {
        enc.add_literal(data[n - 1]);
    }
    enc.flush(data, n, true);
    enc.bits.finish()
}

/// Compress `data` into a zlib stream (RFC 1950: a header, raw deflate,
/// and the Adler-32 of the data), as PNG files hold it.
pub fn zlib(data: &[u8], max_chain: u32) -> Vec<u8> {
    let body = compress_with(data, max_chain);
    let mut out = Vec::with_capacity(body.len() + 6);
    // 32 KiB window, no dictionary; the check bits make the header a multiple of 31
    out.extend_from_slice(&[0x78, 0x9C]);
    out.extend_from_slice(&body);
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// The Adler-32 checksum of `data`.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    // 5552 bytes is the most that cannot overflow the sums before the modulo
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += u32::from(x);
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    b << 16 | a
}

/// Hash chains over the whole input. Positions are absolute.
struct Matcher<'a> {
    data: &'a [u8],
    head: Vec<u32>,
    prev: Vec<u32>,
    max_chain: u32,
}

impl<'a> Matcher<'a> {
    fn new(data: &'a [u8], max_chain: u32) -> Self {
        Matcher {
            data,
            head: vec![NONE; 1 << HASH_BITS],
            prev: vec![NONE; WINDOW],
            max_chain,
        }
    }

    /// Add position `p` (needs 3 bytes) and return the old chain head.
    #[inline(always)]
    fn insert(&mut self, p: usize) -> u32 {
        let d = self.data;
        let v = u32::from(d[p]) | u32::from(d[p + 1]) << 8 | u32::from(d[p + 2]) << 16;
        let h = (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize;
        let old = self.head[h];
        self.head[h] = p as u32;
        self.prev[p & WMASK] = old;
        old
    }

    /// Longest match at `p` that beats `prev_len`, starting the chain at
    /// `cand`. Returns (0, 0) when there is none.
    fn longest(&self, p: usize, mut cand: u32, prev_len: usize) -> (usize, usize) {
        let d = self.data;
        let max = MAX_MATCH.min(d.len() - p);
        let mut best = prev_len.max(MIN_MATCH - 1);
        if best >= max {
            return (0, 0);
        }
        let mut best_dist = 0;
        let mut chain = if prev_len >= GOOD {
            self.max_chain / 4
        } else {
            self.max_chain
        };
        while cand != NONE {
            let c = cand as usize;
            let dist = p - c;
            if dist >= WINDOW {
                break;
            }
            // Positions within the window still own their `prev` slot.
            if d[c + best] == d[p + best] {
                let l = match_len(d, c, p, max);
                if l > best {
                    best = l;
                    best_dist = dist;
                    if l >= NICE.min(max) {
                        break;
                    }
                }
            }
            chain -= 1;
            if chain == 0 {
                break;
            }
            cand = self.prev[c & WMASK];
        }
        if best_dist == 0 || (best == MIN_MATCH && best_dist > TOO_FAR) {
            return (0, 0);
        }
        (best, best_dist)
    }
}

/// Count equal bytes at `a` and `b` (a < b), up to `max`.
#[inline(always)]
fn match_len(d: &[u8], a: usize, b: usize, max: usize) -> usize {
    let mut l = 0;
    while l + 8 <= max {
        let x = load64(d, a + l) ^ load64(d, b + l);
        if x != 0 {
            return l + (x.trailing_zeros() / 8) as usize;
        }
        l += 8;
    }
    while l < max && d[a + l] == d[b + l] {
        l += 1;
    }
    l
}

#[inline(always)]
fn load64(d: &[u8], i: usize) -> u64 {
    let mut b = [0; 8];
    b.copy_from_slice(&d[i..i + 8]);
    u64::from_le_bytes(b)
}

/// Length symbol (257..=285), extra bit count and extra value.
#[inline(always)]
fn len_code(len: usize) -> (usize, u32, u32) {
    let l = (len - MIN_MATCH) as u32;
    if len == MAX_MATCH {
        (285, 0, 0)
    } else if l < 8 {
        (257 + l as usize, 0, 0)
    } else {
        let nb = 31 - l.leading_zeros();
        let extra = nb - 2;
        let top = (l >> extra) & 3;
        (
            257 + 4 * (nb as usize - 1) + top as usize,
            extra,
            l - ((4 + top) << extra),
        )
    }
}

/// Distance symbol (0..30), extra bit count and extra value.
#[inline(always)]
fn dist_code(dist: usize) -> (usize, u32, u32) {
    let d = (dist - 1) as u32;
    if d < 4 {
        (d as usize, 0, 0)
    } else {
        let nb = 31 - d.leading_zeros();
        let extra = nb - 1;
        let top = (d >> extra) & 1;
        ((2 * nb + top) as usize, extra, d - ((2 + top) << extra))
    }
}

/// Extra bits of length symbol `sym`.
fn len_extra(sym: usize) -> u32 {
    if (265..285).contains(&sym) {
        ((sym - 261) / 4) as u32
    } else {
        0
    }
}

/// Extra bits of distance symbol `sym`.
fn dist_extra(sym: usize) -> u32 {
    if sym >= 4 { (sym / 2 - 1) as u32 } else { 0 }
}

/// LSB-first bit writer.
struct Bits {
    out: Vec<u8>,
    buf: u64,
    n: u32,
}

impl Bits {
    #[inline(always)]
    fn put(&mut self, v: u32, bits: u32) {
        self.buf |= u64::from(v) << self.n;
        self.n += bits;
        if self.n >= 32 {
            self.out.extend_from_slice(&(self.buf as u32).to_le_bytes());
            self.buf >>= 32;
            self.n -= 32;
        }
    }

    /// Pad to a byte boundary.
    fn align(&mut self) {
        while self.n > 0 {
            self.out.push(self.buf as u8);
            self.buf >>= 8;
            self.n = self.n.saturating_sub(8);
        }
        self.buf = 0;
    }

    fn finish(mut self) -> Vec<u8> {
        self.align();
        self.out
    }
}

/// A Huffman code: bit lengths and bit-reversed codes.
struct Code<const N: usize> {
    lens: [u8; N],
    codes: [u16; N],
}

impl<const N: usize> Code<N> {
    fn from_lens(lens: [u8; N]) -> Self {
        let mut count = [0u16; 16];
        for &l in &lens {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut next = [0u16; 16];
        let mut code = 0u16;
        for b in 1..16 {
            code = (code + count[b - 1]) << 1;
            next[b] = code;
        }
        let mut codes = [0u16; N];
        for (c, &l) in codes.iter_mut().zip(&lens) {
            if l > 0 {
                let v = next[l as usize];
                next[l as usize] += 1;
                *c = v.reverse_bits() >> (16 - l);
            }
        }
        Code { lens, codes }
    }

    fn build(freq: &[u32; N], max_bits: u32) -> Self {
        let mut lens = [0u8; N];
        limited_lengths(freq, max_bits, &mut lens);
        Self::from_lens(lens)
    }

    /// Bits to write all symbols with these frequencies.
    fn cost(&self, freq: &[u32]) -> u64 {
        freq.iter()
            .zip(&self.lens)
            .map(|(&f, &l)| u64::from(f) * u64::from(l))
            .sum()
    }

    #[inline(always)]
    fn put(&self, bits: &mut Bits, sym: usize) {
        bits.put(u32::from(self.codes[sym]), u32::from(self.lens[sym]));
    }
}

/// Optimal code lengths no longer than `max_bits` (package-merge). Always
/// gives at least two symbols a length, so the code is complete.
fn limited_lengths(freq: &[u32], max_bits: u32, lens: &mut [u8]) {
    lens.fill(0);
    let mut leaves: Vec<(u64, usize)> = freq
        .iter()
        .enumerate()
        .filter(|f| *f.1 > 0)
        .map(|(i, &f)| (u64::from(f), i))
        .collect();
    for s in 0..2 {
        if leaves.len() < 2 && !leaves.iter().any(|l| l.1 == s) {
            leaves.push((1, s));
        }
    }
    leaves.sort_unstable();
    let n = leaves.len();
    // Nodes 0..n are leaves; node n + i is package i with two children.
    let mut weight: Vec<u64> = leaves.iter().map(|l| l.0).collect();
    let mut kids: Vec<(u32, u32)> = Vec::new();
    let mut list: Vec<u32> = (0..n as u32).collect();
    for _ in 1..max_bits {
        let first_pkg = weight.len();
        for pair in list.as_chunks::<2>().0 {
            weight.push(weight[pair[0] as usize] + weight[pair[1] as usize]);
            kids.push((pair[0], pair[1]));
        }
        // Merge leaves and the new packages; both are sorted by weight.
        let mut merged = Vec::with_capacity(n + list.len() / 2);
        let (mut i, mut j) = (0, first_pkg);
        while i < n || j < weight.len() {
            if j >= weight.len() || (i < n && weight[i] <= weight[j]) {
                merged.push(i as u32);
                i += 1;
            } else {
                merged.push(j as u32);
                j += 1;
            }
        }
        list = merged;
    }
    let mut stack = Vec::new();
    for &node in &list[..2 * n - 2] {
        stack.push(node);
        while let Some(x) = stack.pop() {
            let x = x as usize;
            if x < n {
                lens[leaves[x].1] += 1;
            } else {
                let (a, b) = kids[x - n];
                stack.push(a);
                stack.push(b);
            }
        }
    }
}

struct Encoder {
    bits: Bits,
    tokens: Vec<u32>,
    lit: [u32; LIT_CODES],
    dist: [u32; DIST_CODES],
    block_start: usize,
}

/// Token layout: a literal is the byte value; a match is `len << 16 | dist`.
impl Encoder {
    fn new(input_len: usize) -> Self {
        Encoder {
            bits: Bits {
                out: Vec::with_capacity(input_len / 2 + 64),
                buf: 0,
                n: 0,
            },
            tokens: Vec::with_capacity(BLOCK_TOKENS),
            lit: [0; LIT_CODES],
            dist: [0; DIST_CODES],
            block_start: 0,
        }
    }

    #[inline(always)]
    fn add_literal(&mut self, b: u8) {
        self.tokens.push(u32::from(b));
        self.lit[b as usize] += 1;
    }

    #[inline(always)]
    fn add_match(&mut self, len: usize, dist: usize) {
        self.tokens.push((len as u32) << 16 | dist as u32);
        self.lit[len_code(len).0] += 1;
        self.dist[dist_code(dist).0] += 1;
    }

    #[inline(always)]
    fn flush_if_full(&mut self, data: &[u8], end: usize) {
        if self.tokens.len() >= BLOCK_TOKENS {
            self.flush(data, end, false);
        }
    }

    /// Write the tokens covering `data[block_start..end]` as one block.
    fn flush(&mut self, data: &[u8], end: usize, last: bool) {
        self.lit[END_OF_BLOCK] = 1;
        let lit = Code::build(&self.lit, 15);
        let dist = Code::build(&self.dist, 15);
        let header = DynHeader::new(&lit.lens, &dist.lens);

        let extra: u64 = (257..LIT_CODES)
            .map(|s| u64::from(self.lit[s]) * u64::from(len_extra(s)))
            .sum::<u64>()
            + (0..DIST_CODES)
                .map(|s| u64::from(self.dist[s]) * u64::from(dist_extra(s)))
                .sum::<u64>();
        let dyn_bits = header.bits + lit.cost(&self.lit) + dist.cost(&self.dist) + extra;
        let (flit, fdist) = fixed_codes();
        let fixed_bits = flit.cost(&self.lit) + fdist.cost(&self.dist) + extra;
        let raw = &data[self.block_start..end];
        let chunks = raw.len().div_ceil(MAX_STORED).max(1) as u64;
        // Header, padding and LEN/NLEN per chunk, then the bytes.
        let stored_bits = chunks * (3 + 7 + 32) + 8 * raw.len() as u64;

        let fin = u32::from(last);
        if stored_bits < dyn_bits.min(fixed_bits) {
            let mut parts = raw.chunks(MAX_STORED).peekable();
            if raw.is_empty() {
                self.put_stored(&[], fin);
            }
            while let Some(part) = parts.next() {
                let f = if parts.peek().is_none() { fin } else { 0 };
                self.put_stored(part, f);
            }
        } else if fixed_bits <= dyn_bits {
            self.bits.put(fin | 1 << 1, 3);
            self.put_tokens(flit, fdist);
        } else {
            self.bits.put(fin | 2 << 1, 3);
            header.write(&mut self.bits);
            self.put_tokens(&lit, &dist);
        }

        self.tokens.clear();
        self.lit = [0; LIT_CODES];
        self.dist = [0; DIST_CODES];
        self.block_start = end;
    }

    fn put_stored(&mut self, part: &[u8], fin: u32) {
        self.bits.put(fin, 3);
        self.bits.align();
        let len = part.len() as u16;
        self.bits.out.extend_from_slice(&len.to_le_bytes());
        self.bits.out.extend_from_slice(&(!len).to_le_bytes());
        self.bits.out.extend_from_slice(part);
    }

    fn put_tokens(&mut self, lit: &Code<LIT_CODES>, dist: &Code<DIST_CODES>) {
        let bits = &mut self.bits;
        for &t in &self.tokens {
            if t < 256 {
                lit.put(bits, t as usize);
            } else {
                let (sym, nb, v) = len_code((t >> 16) as usize);
                lit.put(bits, sym);
                bits.put(v, nb);
                let (sym, nb, v) = dist_code((t & 0xFFFF) as usize);
                dist.put(bits, sym);
                bits.put(v, nb);
            }
        }
        lit.put(bits, END_OF_BLOCK);
    }
}

/// The fixed Huffman codes (built once).
fn fixed_codes() -> &'static (Code<LIT_CODES>, Code<DIST_CODES>) {
    static FIXED: std::sync::OnceLock<(Code<LIT_CODES>, Code<DIST_CODES>)> =
        std::sync::OnceLock::new();
    FIXED.get_or_init(|| {
        // The code is defined over 288 symbols. 286 and 287 are never
        // used, but they count when the codes are given out: without them
        // every 9-bit code (literals 144 to 255) would be off by 4.
        let mut all = [8u8; 288];
        all[144..256].fill(9);
        all[256..280].fill(7);
        let full = Code::from_lens(all);
        let mut lit = Code { lens: [0; LIT_CODES], codes: [0; LIT_CODES] };
        lit.lens.copy_from_slice(&full.lens[..LIT_CODES]);
        lit.codes.copy_from_slice(&full.codes[..LIT_CODES]);
        (lit, Code::from_lens([5; DIST_CODES]))
    })
}

/// The code-length part of a dynamic block header.
struct DynHeader {
    /// Run-length coded lengths: (symbol 0..19, extra value).
    rle: Vec<(u8, u8)>,
    cl: Code<19>,
    hlit: usize,
    hdist: usize,
    hclen: usize,
    /// Header size in bits, without the 3-bit block header.
    bits: u64,
}

impl DynHeader {
    fn new(lit: &[u8; LIT_CODES], dist: &[u8; DIST_CODES]) -> Self {
        let hlit = 257.max(LIT_CODES - lit.iter().rev().take_while(|&&l| l == 0).count());
        let hdist = 1.max(DIST_CODES - dist.iter().rev().take_while(|&&l| l == 0).count());
        let all: Vec<u8> = lit[..hlit].iter().chain(&dist[..hdist]).copied().collect();
        let rle = rle_lengths(&all);
        let mut freq = [0u32; 19];
        for &(s, _) in &rle {
            freq[s as usize] += 1;
        }
        let cl = Code::build(&freq, 7);
        let hclen = 4.max(
            19 - CL_ORDER
                .iter()
                .rev()
                .take_while(|&&s| cl.lens[s] == 0)
                .count(),
        );
        let extra = u64::from(freq[16]) * 2 + u64::from(freq[17]) * 3 + u64::from(freq[18]) * 7;
        let bits = 14 + 3 * hclen as u64 + cl.cost(&freq) + extra;
        DynHeader {
            rle,
            cl,
            hlit,
            hdist,
            hclen,
            bits,
        }
    }

    fn write(&self, bits: &mut Bits) {
        bits.put((self.hlit - 257) as u32, 5);
        bits.put((self.hdist - 1) as u32, 5);
        bits.put((self.hclen - 4) as u32, 4);
        for &s in &CL_ORDER[..self.hclen] {
            bits.put(u32::from(self.cl.lens[s]), 3);
        }
        for &(s, v) in &self.rle {
            self.cl.put(bits, s as usize);
            match s {
                16 => bits.put(u32::from(v), 2),
                17 => bits.put(u32::from(v), 3),
                18 => bits.put(u32::from(v), 7),
                _ => {}
            }
        }
    }
}

/// Run-length code a list of code lengths with symbols 16, 17 and 18.
fn rle_lengths(lens: &[u8]) -> Vec<(u8, u8)> {
    let mut out = Vec::with_capacity(lens.len());
    let mut i = 0;
    while i < lens.len() {
        let l = lens[i];
        let run = lens[i..].iter().take_while(|&&x| x == l).count();
        if l == 0 && run >= 3 {
            let r = run.min(138);
            if r >= 11 {
                out.push((18, (r - 11) as u8))
            } else {
                out.push((17, (r - 3) as u8))
            }
            i += r;
        } else if l != 0 && run >= 4 {
            out.push((l, 0));
            let r = (run - 1).min(6);
            out.push((16, (r - 3) as u8));
            i += 1 + r;
        } else {
            out.push((l, 0));
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(data: &[u8]) -> usize {
        // the fast setting must make a valid stream too
        let fast = compress_with(data, FAST);
        let out = crate::inflate::deflate(&fast, data.len(), data.len().max(1)).expect("inflate (fast)");
        assert!(out == data, "round trip differs (fast)");
        let z = zlib(data, FAST);
        assert_eq!(crate::inflate::zlib(&z, data.len(), data.len().max(1)).expect("zlib"), data);
        let packed = compress(data);
        let out =
            crate::inflate::deflate(&packed, data.len(), data.len().max(1)).expect("inflate");
        assert_eq!(out.len(), data.len());
        assert!(out == data, "round trip differs");
        packed.len()
    }

    fn random(n: usize, mut seed: u64) -> Vec<u8> {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect()
    }

    #[test]
    fn codes_match_spec() {
        assert_eq!(len_code(3), (257, 0, 0));
        assert_eq!(len_code(10), (264, 0, 0));
        assert_eq!(len_code(11), (265, 1, 0));
        assert_eq!(len_code(12), (265, 1, 1));
        assert_eq!(len_code(227), (284, 5, 0));
        assert_eq!(len_code(257), (284, 5, 30));
        assert_eq!(len_code(258), (285, 0, 0));
        assert_eq!(dist_code(1), (0, 0, 0));
        assert_eq!(dist_code(4), (3, 0, 0));
        assert_eq!(dist_code(5), (4, 1, 0));
        assert_eq!(dist_code(6), (4, 1, 1));
        assert_eq!(dist_code(32768), (29, 13, 8191));
        assert_eq!(len_extra(265), 1);
        assert_eq!(len_extra(284), 5);
        assert_eq!(dist_extra(29), 13);
    }

    #[test]
    fn limited_lengths_are_complete() {
        // Fibonacci weights force long codes without a limit.
        let mut freq = [0u32; 40];
        let (mut a, mut b) = (1u32, 1u32);
        for f in freq.iter_mut() {
            *f = a;
            (a, b) = (b, a.saturating_add(b));
        }
        let mut lens = [0u8; 40];
        limited_lengths(&freq, 7, &mut lens);
        assert!(lens.iter().all(|&l| (1..=7).contains(&l)));
        let kraft: u32 = lens.iter().map(|&l| 1u32 << (7 - l)).sum();
        assert_eq!(kraft, 1 << 7);
    }

    #[test]
    fn empty_and_tiny() {
        round_trip(b"");
        round_trip(b"a");
        round_trip(b"ab");
        round_trip(b"aaaa");
    }

    #[test]
    fn random_bytes() {
        let data = random(200_000, 0x1234_5678);
        let size = round_trip(&data);
        // Random data falls back to stored blocks.
        assert!(size < data.len() + data.len() / 100 + 64, "{size}");
    }

    #[test]
    fn fixed_blocks_with_high_literals() {
        // short data that repeats, with bytes from 144 up (9-bit codes),
        // is written as a fixed block
        let mut data = vec![1, 0, 0, 0, 7, 0, 1, 4, 0, 5, 1, 0, 0];
        for _ in 0..20 {
            data.extend_from_slice(&[255, 0, 0, 2, 0, 0]);
        }
        data.extend_from_slice(&[150, 200, 250, 144, 255]);
        assert_eq!((compress(&data)[0] >> 1) & 3, 1, "a fixed block");
        round_trip(&data);
    }

    #[test]
    fn image_like_rows() {
        for (w, h) in [(37usize, 19usize), (64, 33), (300, 200)] {
            let mut data = Vec::new();
            for y in 0..h {
                data.push((y % 5) as u8);
                for x in 0..w {
                    data.extend_from_slice(&[(x * 7) as u8, (y * 5) as u8, (x ^ y) as u8]);
                }
            }
            round_trip(&data);
        }
    }

    #[test]
    fn repetitive() {
        let data = vec![7u8; 100_000];
        assert!(round_trip(&data) < 1000);
        let data: Vec<u8> = (0..300_000).map(|i| (i % 37) as u8).collect();
        assert!(round_trip(&data) < 3000);
    }

    #[test]
    fn text() {
        let mut data = Vec::new();
        for i in 0..5000 {
            data.extend_from_slice(
                format!("line {i}: the quick brown fox jumps over the lazy dog\n").as_bytes(),
            );
        }
        let size = round_trip(&data);
        assert!(size * 5 < data.len(), "{size} of {}", data.len());
    }

    #[test]
    fn large_with_runs() {
        let mut data = Vec::new();
        let noise = random(4096, 99);
        let mut i = 0;
        while data.len() < 1_500_000 {
            data.extend(std::iter::repeat_n((i % 251) as u8, 1000 + i * 37 % 50_000));
            data.extend_from_slice(&noise[..(i * 131) % 4096]);
            i += 1;
        }
        let size = round_trip(&data);
        assert!(size * 10 < data.len(), "{size} of {}", data.len());
    }

    #[test]
    fn mixed_random_and_text_blocks() {
        let mut data = random(70_000, 5);
        data.extend(std::iter::repeat_n(b"abcdefgh".as_slice(), 20_000).flatten());
        data.extend(random(150_000, 6));
        round_trip(&data);
    }
}
