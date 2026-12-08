//! Small helpers shared by renderfi crates, so no crate keeps its own copy.

pub mod autofill;
pub mod background;
pub mod cancel;
pub mod env;
pub mod json;
pub mod mem;
pub mod log;
mod material;
pub mod time;
mod mode;
pub mod paths;
pub mod pattern;
pub mod plugin;
pub mod pool;
pub mod promise;
pub mod sort;
pub mod suggest;
pub mod text;
mod text_input;
pub mod uri;

pub use cancel::{CancelReason, CancelToken};
pub use json::Json;
pub use promise::Promise;
pub use material::{Material, MaterialQuery};
pub use mode::Mode;
pub use text_input::{Capitalize, EnterKey, Keyboard, TextInputHints};

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A fast hasher for small keys and short strings (the "Fx" multiply-rotate
/// hash). Not resistant to crafted collisions, which is fine for UI data.
/// Strings are hashed 8 bytes at a time.
#[derive(Clone, Copy, Default)]
pub struct FastHasher(u64);

const K: u64 = 0x517c_c1b7_2722_0a95;

impl FastHasher {
    #[inline]
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(K);
    }
}

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.add(u64::from_le_bytes(*c));
        }
        for &b in rest {
            self.add(b as u64);
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.add(v as u64)
    }
    fn write_u16(&mut self, v: u16) {
        self.add(v as u64)
    }
    fn write_u32(&mut self, v: u32) {
        self.add(v as u64)
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v)
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64)
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;
pub type FastSet<K> = HashSet<K, BuildHasherDefault<FastHasher>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_work_and_strings_spread() {
        let mut m: FastMap<String, u32> = FastMap::default();
        for i in 0..1000 {
            m.insert(format!("key-{i}"), i);
        }
        assert_eq!(m.len(), 1000);
        assert_eq!(m["key-500"], 500);
        let h = |s: &str| {
            let mut h = FastHasher::default();
            h.write(s.as_bytes());
            h.finish()
        };
        assert_ne!(h("abcdefgh1"), h("abcdefgh2"));
    }
}

/// Small deterministic random numbers (xorshift), for tests and demos that
/// must give the same result on every run. Not for anything secret.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// `seed` must not be 0.
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }
    pub fn bits(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// A number in `0..n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.bits() % n as u64) as usize
    }
    /// True once in `n` calls on average.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    /// One of `of` (which must not be empty).
    pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
    /// Text of up to `pieces` hard pieces of Unicode, for tests that feed
    /// random text to parsers and editors: characters of 2, 3 and 4 bytes,
    /// combining marks, emoji joined with zero width joiners, flags, right
    /// to left text and its control characters, odd spaces and line breaks.
    pub fn unicode(&mut self, pieces: usize) -> String {
        (0..self.below(pieces + 1)).map(|_| *self.pick(UNICODE_PIECES)).collect()
    }
}

/// The pieces of [`Rng::unicode`].
pub const UNICODE_PIECES: &[&str] = &[
    "a",
    "b ",
    "Z",
    "0",
    " ",
    "\n",
    "\r\n",
    "\t",
    // 2, 3 and 4 bytes
    "\u{e9}",
    "\u{df}",
    "\u{130}",
    "\u{4e2d}\u{6587}",
    "\u{65e5}\u{672c}\u{8a9e}",
    "\u{1F600}",
    "\u{1D11E}",
    // combining marks: one, many, and one with nothing before it
    "e\u{301}",
    "a\u{300}\u{301}\u{302}\u{303}",
    "\u{301}",
    "\u{20dd}",
    // emoji: a joined family, a skin tone, a flag, half a flag, a keycap, a variation selector
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
    "\u{1F44D}\u{1F3FD}",
    "\u{1F1E9}\u{1F1EA}",
    "\u{1F1E9}",
    "1\u{FE0F}\u{20E3}",
    "\u{2764}\u{FE0F}",
    "\u{200D}",
    "\u{FE0F}",
    // right to left text and the bidi controls
    "\u{5d0}\u{5d1}\u{5d2} ",
    "\u{627}\u{644}\u{633}\u{644}\u{627}\u{645} ",
    "\u{202E}",
    "\u{2067}",
    "\u{2069}",
    "\u{200F}",
    // spaces and breaks that are not ASCII
    "\u{a0}",
    "\u{3000}",
    "\u{2028}",
    "\u{2029}",
    "\u{85}",
    "\u{feff}",
    "\u{ad}",
    // the ends of the planes, and controls
    "\u{0}",
    "\u{7f}",
    "\u{fffd}",
    "\u{10FFFF}",
    // letters that change length with their case
    "\u{fb03}",
    "\u{1e9e}",
    // characters that parsers give a meaning
    "&",
    "<",
    ">",
    "(",
    ")",
    "[",
    "]",
    "{",
    "}",
    "\"",
    "'",
    "\\",
    "/",
    "*",
    "_",
    "`",
    "#",
    "-",
    ":",
    ";",
    "%",
    "$",
    "=",
    ",",
    ".",
    "|",
    "^",
    "~",
    "@",
    "!",
];
