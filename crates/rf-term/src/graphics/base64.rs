//! A streaming base64 decoder (RFC 4648, standard alphabet).
//!
//! Image payloads come in many small pieces (pty reads, protocol chunks),
//! so the decoder keeps the bits of an unfinished group between calls.
//! Padding (`=`) and white space are skipped; any other byte outside the
//! alphabet makes the data bad.

/// 255: not in the alphabet; 254: skipped ('=', white space).
const TABLE: [u8; 256] = {
    let mut t = [255u8; 256];
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut i = 0;
    while i < 64 {
        t[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    t[b'=' as usize] = 254;
    t[b' ' as usize] = 254;
    t[b'\n' as usize] = 254;
    t[b'\r' as usize] = 254;
    t[b'\t' as usize] = 254;
    // the URL-safe alphabet too ('-' and '_'), some programs send it
    t[b'-' as usize] = 62;
    t[b'_' as usize] = 63;
    t
};

/// Decodes base64 given in pieces.
#[derive(Clone, Debug, Default)]
pub struct Decoder {
    /// Bits of the unfinished group (6 per character).
    acc: u32,
    /// Characters in `acc` (0..=3).
    n: u32,
    bad: bool,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// True once a byte outside the alphabet was seen.
    pub fn is_bad(&self) -> bool {
        self.bad
    }

    /// Decode `input`, appending bytes to `out` but never past `limit`
    /// bytes in `out` in total. Returns false when the limit was reached
    /// (the rest is dropped).
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>, limit: usize) -> bool {
        out.reserve((input.len() / 4 * 3 + 3).min(limit.saturating_sub(out.len())));
        let mut i = 0;
        // fast path: whole groups of 4 good characters, when no group is open
        if self.n == 0 {
            while i + 4 <= input.len() && out.len() + 3 <= limit {
                let (a, b, c, d) = (TABLE[input[i] as usize], TABLE[input[i + 1] as usize], TABLE[input[i + 2] as usize], TABLE[input[i + 3] as usize]);
                if (a | b | c | d) >= 64 {
                    break;
                }
                let v = (a as u32) << 18 | (b as u32) << 12 | (c as u32) << 6 | d as u32;
                out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
                i += 4;
            }
        }
        for &ch in &input[i..] {
            let v = TABLE[ch as usize];
            if v >= 64 {
                if v == 255 {
                    self.bad = true;
                }
                continue;
            }
            self.acc = self.acc << 6 | v as u32;
            self.n += 1;
            if self.n == 4 {
                if out.len() + 3 > limit {
                    return false;
                }
                let a = self.acc;
                out.extend_from_slice(&[(a >> 16) as u8, (a >> 8) as u8, a as u8]);
                self.acc = 0;
                self.n = 0;
            }
        }
        out.len() < limit || self.n == 0
    }

    /// End of the data: write the bytes of a last, short group.
    pub fn finish(&mut self, out: &mut Vec<u8>, limit: usize) {
        let bytes: &[u8] = match self.n {
            2 => &[(self.acc >> 4) as u8],
            3 => &[(self.acc >> 10) as u8, (self.acc >> 2) as u8],
            _ => &[],
        };
        for &b in bytes {
            if out.len() < limit {
                out.push(b);
            }
        }
        self.acc = 0;
        self.n = 0;
    }
}

/// Encode bytes as base64 with padding (for programs that send images,
/// and for tests).
pub fn encode(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(v >> 18) as usize & 63]);
        out.push(A[(v >> 12) as usize & 63]);
        out.push(if c.len() > 1 { A[(v >> 6) as usize & 63] } else { b'=' });
        out.push(if c.len() > 2 { A[v as usize & 63] } else { b'=' });
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Decode a whole base64 string (None when it holds bad bytes).
pub fn decode(input: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut d = Decoder::new();
    let mut out = Vec::new();
    d.feed(input, &mut out, limit);
    d.finish(&mut out, limit);
    (!d.is_bad()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_and_in_pieces() {
        assert_eq!(decode(b"aGVsbG8gd29ybGQ=", 100).unwrap(), b"hello world");
        assert_eq!(decode(b"YQ==", 100).unwrap(), b"a");
        assert_eq!(decode(b"YWI=", 100).unwrap(), b"ab");
        assert_eq!(decode(b"YW Jj\n", 100).unwrap(), b"abc");
        assert!(decode(b"YW*j", 100).is_none());
        // every split point gives the same bytes
        let text = b"VGhlIHF1aWNrIGJyb3duIGZveCBqdW1wcw==";
        for cut in 0..text.len() {
            let mut d = Decoder::new();
            let mut out = Vec::new();
            d.feed(&text[..cut], &mut out, 1000);
            d.feed(&text[cut..], &mut out, 1000);
            d.finish(&mut out, 1000);
            assert_eq!(out, b"The quick brown fox jumps", "cut at {cut}");
        }
    }

    #[test]
    fn random_input_never_panics_and_keeps_the_limit() {
        let mut seed = 0xDEAD_BEEFu32;
        for _ in 0..500 {
            let input: Vec<u8> = (0..(seed % 300) as usize)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect();
            let mut d = Decoder::new();
            let mut out = Vec::new();
            d.feed(&input, &mut out, 100);
            d.finish(&mut out, 100);
            assert!(out.len() <= 100);
        }
        // encode and decode agree
        for n in 0..40 {
            let data: Vec<u8> = (0..n).map(|i| (i * 37) as u8).collect();
            assert_eq!(decode(encode(&data).as_bytes(), 1000).unwrap(), data);
        }
    }

    #[test]
    fn limit_is_kept() {
        let mut d = Decoder::new();
        let mut out = Vec::new();
        assert!(!d.feed(b"aGVsbG8gd29ybGQ=", &mut out, 4));
        assert!(out.len() <= 4);
    }
}
