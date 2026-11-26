//! Grapheme clusters and emoji properties.
//!
//! A grapheme cluster is what a user sees as one character: a letter with
//! its combining marks, a Hangul syllable, an emoji sequence, a flag.
//! Carets, selection, deletion and terminal cells work on clusters.
//!
//! This module implements the extended grapheme cluster rules of UAX #29
//! (rules GB1 to GB999, with GB9c, GB11 and GB12/13). The Unicode version is
//! [`UNICODE_VERSION`]. The data comes from `scripts/gen_grapheme.py`.
//!
//! How it works: every character has one property byte (two table reads).
//! A [`Breaker`] keeps one state byte. A table maps (state, property byte) to
//! the next state and to "break or not". The table is built at compile time
//! from the rules in `step`, which follow the text of UAX #29 line by line.
//! The official test file checks the result (`tests/grapheme.rs`).
//!
//! Speed, measured with the ignored test `bench` in `tests/grapheme.rs`:
//! about 0.5 ns per character for ASCII text and about 1.2 ns per character
//! for mixed text (accents, CJK, Hangul, Devanagari, emoji) with
//! [`Breaker::push`]; [`graphemes`] costs about 1.8 ns and 2.4 ns per
//! character on the same texts.

use std::iter::FusedIterator;

#[path = "grapheme_table.rs"]
mod table;

pub use table::UNICODE_VERSION;
use table::{BLOCKS, EMOJI, EMOJI_MODIFIER_BASE, LIMIT, STAGE1};

// The property byte of a character (see scripts/gen_grapheme.py).
const GCB_MASK: u8 = 0x0F;
const EXT_PICT: u8 = 0x10;
const INCB_SHIFT: u32 = 5;
const EMOJI_PRESENTATION: u8 = 0x80;
/// The bits of the property byte that the break rules use.
const RULE_BITS: u8 = 0x7F;

// Grapheme_Cluster_Break classes, bits 0-3 of the property byte.
const G_OTHER: u8 = 0;
const G_CR: u8 = 1;
const G_LF: u8 = 2;
const G_CONTROL: u8 = 3;
const G_EXTEND: u8 = 4;
const G_ZWJ: u8 = 5;
const G_RI: u8 = 6;
const G_PREPEND: u8 = 7;
const G_SPACING_MARK: u8 = 8;
const G_L: u8 = 9;
const G_V: u8 = 10;
const G_T: u8 = 11;
const G_LV: u8 = 12;
const G_LVT: u8 = 13;

// Indic_Conjunct_Break values, bits 5-6 of the property byte.
const I_CONSONANT: u8 = 1;
const I_LINKER: u8 = 2;
const I_EXTEND: u8 = 3;

// Breaker states: what the rules must know about the text so far.
/// Start of text, or after Control or LF: a break always follows.
const S_BREAK: u8 = 0;
/// Nothing special before. Also after a complete regional indicator pair.
const S_OTHER: u8 = 1;
const S_CR: u8 = 2;
const S_PREPEND: u8 = 3;
/// After a Hangul L.
const S_L: u8 = 4;
/// After a Hangul V or LV.
const S_V: u8 = 5;
/// After a Hangul T or LVT.
const S_T: u8 = 6;
/// After an odd number of regional indicators.
const S_RI: u8 = 7;
/// After `Extended_Pictographic Extend*`.
const S_PICT: u8 = 8;
/// After `Extended_Pictographic Extend* ZWJ`.
const S_PICT_ZWJ: u8 = 9;
// The next three are S_OTHER, S_PICT and S_PICT_ZWJ, and in addition the
// text ends with `InCB=Linker InCB=Extend*` (GB9c).
const S_OTHER_LINK: u8 = 10;
const S_PICT_LINK: u8 = 11;
const S_PICT_ZWJ_LINK: u8 = 12;
const STATES: usize = 13;

// One entry of TRANS.
/// The next state.
const T_STATE: u8 = 0x0F;
/// The next state is the same for every current state.
const T_SYNC: u8 = 0x40;
/// A cluster boundary lies before the character.
const T_BREAK: u8 = 0x80;

/// One step of the UAX #29 rules: the breaker is in `state` and reads a
/// character with the property bits `rule_bits`. Returns the next state,
/// plus `T_BREAK` when a boundary lies before the character.
///
/// The generator checks what this function takes for granted:
/// Extended_Pictographic and InCB=Consonant only come with class Other,
/// InCB=Linker with Other or Extend, InCB=Extend with Extend or ZWJ.
const fn step(state: u8, rule_bits: u8) -> u8 {
    let gcb = rule_bits & GCB_MASK;
    let pict = rule_bits & EXT_PICT != 0;
    let incb = rule_bits >> INCB_SHIFT & 3;
    let (base, link) = match state {
        S_OTHER_LINK => (S_OTHER, true),
        S_PICT_LINK => (S_PICT, true),
        S_PICT_ZWJ_LINK => (S_PICT_ZWJ, true),
        s => (s, false),
    };
    let hangul = match base {
        S_L => matches!(gcb, G_L | G_V | G_LV | G_LVT),
        S_V => matches!(gcb, G_V | G_T),
        S_T => gcb == G_T,
        _ => false,
    };
    // The first rule that matches decides, as in UAX #29.
    let no_break = if base == S_BREAK {
        false // GB1, GB4
    } else if base == S_CR {
        gcb == G_LF // GB3, GB4
    } else if matches!(gcb, G_CR | G_LF | G_CONTROL) {
        false // GB5
    } else {
        hangul // GB6, GB7, GB8
            || matches!(gcb, G_EXTEND | G_ZWJ | G_SPACING_MARK) // GB9, GB9a
            || base == S_PREPEND // GB9b
            || (link && incb == I_CONSONANT) // GB9c
            || (base == S_PICT_ZWJ && pict) // GB11
            || (base == S_RI && gcb == G_RI) // GB12, GB13
    };
    let next = match gcb {
        G_CR => S_CR,
        G_LF | G_CONTROL => S_BREAK,
        G_PREPEND => S_PREPEND,
        G_L => S_L,
        G_V | G_LV => S_V,
        G_T | G_LVT => S_T,
        // The second indicator of a pair ends the pair.
        G_RI if base == S_RI => S_OTHER,
        G_RI => S_RI,
        G_EXTEND if base == S_PICT => S_PICT,
        G_ZWJ if base == S_PICT => S_PICT_ZWJ,
        G_OTHER if pict => S_PICT,
        _ => S_OTHER,
    };
    let link = incb == I_LINKER || (link && incb == I_EXTEND);
    let next = match (next, link) {
        (S_OTHER, true) => S_OTHER_LINK,
        (S_PICT, true) => S_PICT_LINK,
        (S_PICT_ZWJ, true) => S_PICT_ZWJ_LINK,
        (s, _) => s,
    };
    if no_break { next } else { next | T_BREAK }
}

/// `TRANS[state << 7 | rule bits]` is the result of [`step`], plus `T_SYNC`.
/// It has 16 rows so that a masked index is always in range (no bounds
/// check). The rows past `STATES` are copies of row 0 and are never used.
static TRANS: [u8; 16 << 7] = {
    let mut table = [0u8; 16 << 7];
    let mut bits = 0;
    while bits < 128 {
        let first = step(0, bits as u8) & T_STATE;
        let mut sync = T_SYNC;
        let mut state = 1;
        while state < STATES {
            if step(state as u8, bits as u8) & T_STATE != first {
                sync = 0;
            }
            state += 1;
        }
        state = 0;
        while state < 16 {
            let from = if state < STATES { state } else { 0 };
            table[state << 7 | bits] = step(from as u8, bits as u8) | sync;
            state += 1;
        }
        bits += 1;
    }
    table
};

/// The property byte of `c`: two table reads.
#[inline]
fn prop(c: char) -> u8 {
    let cp = c as u32;
    if cp >= LIMIT {
        return 0;
    }
    BLOCKS[STAGE1[(cp >> 8) as usize] as usize][(cp & 0xFF) as usize]
}

/// Printable ASCII (U+0020 to U+007E). These have the property byte 0.
#[inline]
fn is_plain_ascii(cp: u32) -> bool {
    cp.wrapping_sub(0x20) < 0x5F
}

#[inline]
fn transition(state: u8, prop: u8) -> u8 {
    TRANS[((state & T_STATE) as usize) << 7 | (prop & RULE_BITS) as usize]
}

/// Finds cluster boundaries one character at a time (a terminal feeds
/// characters as they arrive). The state is one byte.
#[derive(Clone, Copy, Debug, Default)]
pub struct Breaker {
    state: u8,
}

impl Breaker {
    pub fn new() -> Breaker {
        Breaker { state: S_BREAK }
    }

    /// Feed the next character. True: a cluster boundary lies before `c`
    /// (always true for the first character).
    #[inline]
    pub fn push(&mut self, c: char) -> bool {
        // Printable ASCII has the property byte 0: it breaks from what is
        // before it, except after a Prepend character. No table read.
        if is_plain_ascii(c as u32) {
            let boundary = self.state != S_PREPEND;
            self.state = S_OTHER;
            return boundary;
        }
        let t = transition(self.state, prop(c));
        self.state = t & T_STATE;
        t & T_BREAK != 0
    }

    /// Forget the text so far. The next character starts a cluster.
    pub fn reset(&mut self) {
        self.state = S_BREAK;
    }
}

/// The clusters of a text. See [`graphemes`].
#[derive(Clone, Debug)]
pub struct Graphemes<'a> {
    text: &'a str,
    /// Start of the next cluster.
    pos: usize,
}

impl<'a> Graphemes<'a> {
    /// The byte offset of the next cluster (the text length at the end).
    pub fn offset(&self) -> usize {
        self.pos
    }
}

impl<'a> Iterator for Graphemes<'a> {
    type Item = &'a str;

    #[inline]
    fn next(&mut self) -> Option<&'a str> {
        let rest = &self.text[self.pos..];
        let len = match rest.as_bytes() {
            [] => return None,
            // Two printable ASCII characters always break.
            [a, b, ..] if is_plain_ascii(*a as u32) && is_plain_ascii(*b as u32) => 1,
            _ => {
                // A cluster start is a boundary whatever comes before it, so
                // a new breaker gives the same result as one that has read
                // the whole text.
                let mut breaker = Breaker::new();
                rest.char_indices()
                    .find(|&(i, c)| breaker.push(c) && i > 0)
                    .map_or(rest.len(), |(i, _)| i)
            }
        };
        self.pos += len;
        Some(&rest[..len])
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.text.len() - self.pos;
        (left.min(1), Some(left))
    }
}

impl FusedIterator for Graphemes<'_> {}

/// The clusters of `text`, in order.
pub fn graphemes(text: &str) -> Graphemes<'_> {
    Graphemes { text, pos: 0 }
}

/// The start and the end of the cluster that holds the byte at `offset`.
/// `offset` must be less than the text length. It may be inside a character.
///
/// Cost: this does not scan from the start of the text. It walks back from
/// `offset` to the nearest place where a boundary is certain whatever comes
/// before, then reads forward to the end of the cluster. A boundary is
/// certain when the character before it puts the breaker in a known state
/// (most characters do: letters, digits, controls, Hangul, emoji) and that
/// state breaks before the next character. So the cost is the length of one
/// or two clusters in normal text. Only Extend, ZWJ and regional indicator
/// characters keep the walk going: a long run of flags or of combining marks
/// is walked back to its start.
fn cluster_at(text: &str, offset: usize) -> (usize, usize) {
    let mut start = offset;
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut breaker = Breaker::new();
    let mut after = text[start..].chars().next().map_or(0, prop);
    while let Some(c) = text[..start].chars().next_back() {
        let p = prop(c);
        let t = transition(S_BREAK, p);
        if t & T_SYNC != 0 && transition(t, after) & T_BREAK != 0 {
            breaker.state = t & T_STATE;
            break;
        }
        start -= c.len_utf8();
        after = p;
    }
    let mut last = start;
    for (i, c) in text[start..].char_indices() {
        if breaker.push(c) {
            let at = start + i;
            if at > offset {
                return (last, at);
            }
            last = at;
        }
    }
    (last, text.len())
}

/// The first boundary after `offset` (the text length when there is none).
/// `offset` may be inside a cluster or inside a character.
///
/// Cost: about one or two clusters, see [`floor_boundary`].
pub fn next_boundary(text: &str, offset: usize) -> usize {
    if offset >= text.len() {
        text.len()
    } else {
        cluster_at(text, offset).1
    }
}

/// The last boundary before `offset` (0 when there is none).
///
/// Cost: about one or two clusters, see [`floor_boundary`].
pub fn prev_boundary(text: &str, offset: usize) -> usize {
    match offset.min(text.len()) {
        0 => 0,
        end => cluster_at(text, end - 1).0,
    }
}

/// True when a cluster starts or the text ends at `offset`. False for an
/// offset inside a character or past the end.
///
/// Cost: about one or two clusters, see [`floor_boundary`].
pub fn is_boundary(text: &str, offset: usize) -> bool {
    offset == text.len() || (offset < text.len() && cluster_at(text, offset).0 == offset)
}

/// `offset` moved back to the start of the cluster it is in (itself when it
/// is a boundary). An offset past the end gives the text length.
///
/// Cost: this does not scan from the start of the text. It walks back to the
/// nearest boundary that is certain whatever comes before, then reads
/// forward: one or two clusters in normal text. Only a long run of regional
/// indicators (flags), combining marks or ZWJ is walked back to its start.
pub fn floor_boundary(text: &str, offset: usize) -> usize {
    if offset >= text.len() {
        text.len()
    } else {
        cluster_at(text, offset).0
    }
}

const VS15: char = '\u{FE0E}';
const VS16: char = '\u{FE0F}';
const ZWJ: char = '\u{200D}';
const KEYCAP: char = '\u{20E3}';

fn in_ranges(ranges: &[(u32, u32)], c: char) -> bool {
    let cp = c as u32;
    ranges
        .binary_search_by(|&(first, last)| {
            if last < cp {
                std::cmp::Ordering::Less
            } else if first > cp {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Emoji=Yes. Note: this includes the digits, `#` and `*` (keycap bases).
pub fn is_emoji(c: char) -> bool {
    // U+00A9 is the first one after ASCII. This keeps plain text fast.
    if c.is_ascii() {
        matches!(c, '#' | '*' | '0'..='9')
    } else {
        in_ranges(&EMOJI, c)
    }
}

/// Emoji_Presentation=Yes: shown as colour emoji without a variation selector.
#[inline]
pub fn is_emoji_presentation(c: char) -> bool {
    prop(c) & EMOJI_PRESENTATION != 0
}

/// Extended_Pictographic=Yes.
#[inline]
pub fn is_extended_pictographic(c: char) -> bool {
    prop(c) & EXT_PICT != 0
}

/// Emoji_Modifier=Yes: the skin tones U+1F3FB to U+1F3FF.
#[inline]
pub fn is_emoji_modifier(c: char) -> bool {
    matches!(c, '\u{1F3FB}'..='\u{1F3FF}')
}

/// Emoji_Modifier_Base=Yes: an emoji that can take a skin tone.
pub fn is_emoji_modifier_base(c: char) -> bool {
    in_ranges(&EMOJI_MODIFIER_BASE, c)
}

/// U+1F1E6 to U+1F1FF. Two of them make a flag.
#[inline]
pub fn is_regional_indicator(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

/// True when a whole cluster shows as (colour) emoji:
/// - its first character has Emoji_Presentation and is not followed by VS15
///   (U+FE0E); this covers flags (pairs of regional indicators);
/// - or it starts with an Emoji character and has VS16 (U+FE0F), a keycap
///   mark (`[0-9#*] FE0F? 20E3`), an emoji modifier, a ZWJ that joins a
///   pictograph, or a tag character (subdivision flags).
pub fn is_emoji_cluster(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !is_emoji(first) {
        return false;
    }
    if is_emoji_presentation(first) && !chars.as_str().starts_with(VS15) {
        return true;
    }
    let mut prev = first;
    for c in chars {
        // The only ASCII emoji characters are the keycap bases.
        if c == VS16
            || (c == KEYCAP && first.is_ascii())
            || is_emoji_modifier(c)
            || matches!(c, '\u{E0020}'..='\u{E007F}')
            || (prev == ZWJ && is_extended_pictographic(c))
        {
            return true;
        }
        prev = c;
    }
    false
}
