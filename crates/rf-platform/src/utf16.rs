//! UTF-16 helpers. Windows (and later macOS: `NSString`) talk UTF-16, the
//! rest of renderfi UTF-8. This file has no OS code, so its tests run on
//! every OS.

// Only the Windows backend and the tests use these helpers so far.
#![cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]

/// `s` as UTF-16 with a NUL at the end, for the `W` functions of Win32.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 units as a `String`. Stops at the first NUL, if there is one.
/// Lone surrogates become U+FFFD.
pub fn from_wide(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// UTF-16 units stored as bytes (little endian), as clipboard memory and
/// IMM32 give them. An odd last byte is ignored.
pub fn units_from_bytes(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
}

/// `s` as UTF-16 bytes (little endian) with a NUL at the end.
pub fn to_wide_bytes(s: &str) -> Vec<u8> {
    to_wide(s).iter().flat_map(|u| u.to_le_bytes()).collect()
}

/// The byte offset in the UTF-8 form of `units` that belongs to the UTF-16
/// offset `index`. An index inside a surrogate pair moves to the pair's
/// start; an index past the end gives the full length.
pub fn utf8_offset(units: &[u16], index: usize) -> usize {
    let mut bytes = 0;
    let mut pos = 0;
    for c in char::decode_utf16(units.iter().copied()) {
        let (len16, len8) = match c {
            Ok(c) => (c.len_utf16(), c.len_utf8()),
            Err(_) => (1, 3), // a lone surrogate becomes U+FFFD (3 bytes)
        };
        if pos + len16 > index {
            break;
        }
        pos += len16;
        bytes += len8;
    }
    bytes
}

/// Builds characters from UTF-16 units that arrive one at a time
/// (`WM_CHAR` sends a character outside the basic plane, like an emoji,
/// as two messages).
#[derive(Clone, Copy, Debug, Default)]
pub struct Utf16Decoder {
    /// The first half of a surrogate pair, waiting for the second.
    high: Option<u16>,
}

impl Utf16Decoder {
    /// Takes one unit. Returns a character when one is complete. A half
    /// pair without its partner is dropped.
    pub fn push(&mut self, unit: u16) -> Option<char> {
        match unit {
            0xD800..=0xDBFF => {
                self.high = Some(unit);
                None
            }
            0xDC00..=0xDFFF => {
                let high = self.high.take()?;
                char::decode_utf16([high, unit]).next()?.ok()
            }
            _ => {
                self.high = None;
                char::from_u32(unit as u32)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_round_trip() {
        assert_eq!(to_wide("hé"), [0x68, 0xE9, 0]);
        assert_eq!(from_wide(&to_wide("héllo ✓ 😀")), "héllo ✓ 😀");
        // stops at the NUL
        assert_eq!(from_wide(&[0x61, 0, 0x62]), "a");
        assert_eq!(from_wide(&[]), "");
        // a lone surrogate does not break the rest
        assert_eq!(from_wide(&[0x61, 0xD800, 0x62]), "a\u{fffd}b");
    }

    #[test]
    fn wide_bytes_round_trip() {
        assert_eq!(to_wide_bytes("a✓"), [0x61, 0, 0x13, 0x27, 0, 0]);
        assert_eq!(from_wide(&units_from_bytes(&to_wide_bytes("日本語 😀"))), "日本語 😀");
        // an odd byte at the end is ignored
        assert_eq!(units_from_bytes(&[0x61, 0, 0x62]), [0x61]);
    }

    #[test]
    fn utf8_offsets() {
        // "aé日😀b": UTF-16 lengths 1,1,1,2,1; UTF-8 lengths 1,2,3,4,1
        let units: Vec<u16> = "aé日😀b".encode_utf16().collect();
        assert_eq!(utf8_offset(&units, 0), 0);
        assert_eq!(utf8_offset(&units, 1), 1);
        assert_eq!(utf8_offset(&units, 2), 3);
        assert_eq!(utf8_offset(&units, 3), 6);
        assert_eq!(utf8_offset(&units, 4), 6); // inside the pair
        assert_eq!(utf8_offset(&units, 5), 10);
        assert_eq!(utf8_offset(&units, 6), 11);
        assert_eq!(utf8_offset(&units, 99), 11);
    }

    #[test]
    fn decoder_joins_surrogate_pairs() {
        let mut d = Utf16Decoder::default();
        assert_eq!(d.push(0x61), Some('a'));
        let pair: Vec<u16> = "😀".encode_utf16().collect();
        assert_eq!(d.push(pair[0]), None);
        assert_eq!(d.push(pair[1]), Some('😀'));
        // a low half alone is dropped
        assert_eq!(d.push(pair[1]), None);
        // a high half followed by a normal character: the half is dropped
        assert_eq!(d.push(pair[0]), None);
        assert_eq!(d.push(0x62), Some('b'));
        assert_eq!(d.push(pair[1]), None);
    }
}
