//! Bidirectional text: the Unicode Bidirectional Algorithm (UAX #9).
//!
//! Text is stored in the order it is read and typed (logical order). Hebrew
//! and Arabic run from right to left, numbers and Latin words inside them
//! from left to right. This module finds the direction of every character
//! (its *embedding level*: even is left to right, odd is right to left) and
//! the order in which a line is drawn.
//!
//! - [`has_rtl`]: one scan that says whether a text needs any of this. Text
//!   without right-to-left characters in a left-to-right paragraph is
//!   already in visual order, so callers skip the algorithm for it.
//! - [`Bidi::resolve`]: rules P2 to I2 for one paragraph: classes in,
//!   levels out.
//! - [`line_levels`] and [`visual_runs`] / [`visual_order`]: rules L1 and
//!   L2 for one line.
//! - [`mirror`]: rule L4, the mirror image of a bracket.
//! - [`joining`]: the Arabic joining type of a character (for shaping).
//!
//! The Unicode version is [`UNICODE_VERSION`]. The data comes from
//! `scripts/gen_bidi.py`. The official files `BidiTest.txt` and
//! `BidiCharacterTest.txt` pass in full (`tests/bidi.rs`; fetch them with
//! `scripts/fetch_unicode_tests.sh`, a sample of them is in `tests/data`).
//!
//! Characters that rule X9 removes (embedding and override controls, and
//! boundary neutrals) stay in the text. They get the level of the
//! character before them and never change a rule (UAX #9, section 5.2).

#[path = "bidi_table.rs"]
mod table;

pub use table::UNICODE_VERSION;
use table::{BLOCKS, BRACKETS, LIMIT, MIRROR, STAGE1};

// Bidi classes, bits 0-4 of the property byte (see scripts/gen_bidi.py).
pub const L: u8 = 0;
pub const R: u8 = 1;
pub const AL: u8 = 2;
pub const EN: u8 = 3;
pub const ES: u8 = 4;
pub const ET: u8 = 5;
pub const AN: u8 = 6;
pub const CS: u8 = 7;
pub const NSM: u8 = 8;
pub const BN: u8 = 9;
pub const B: u8 = 10;
pub const S: u8 = 11;
pub const WS: u8 = 12;
pub const ON: u8 = 13;
pub const LRE: u8 = 14;
pub const LRO: u8 = 15;
pub const RLE: u8 = 16;
pub const RLO: u8 = 17;
pub const PDF: u8 = 18;
pub const LRI: u8 = 19;
pub const RLI: u8 = 20;
pub const FSI: u8 = 21;
pub const PDI: u8 = 22;

/// The character that stands for an object in the text (an inline box).
pub const OBJECT: char = '\u{FFFC}';

const CLASS_MASK: u8 = 31;
const JOINING_SHIFT: u32 = 5;

/// The names of the classes, in class number order (as in the Unicode files).
pub const CLASS_NAMES: [&str; 23] = [
    "L", "R", "AL", "EN", "ES", "ET", "AN", "CS", "NSM", "BN", "B", "S", "WS", "ON", "LRE", "LRO", "RLE", "RLO", "PDF",
    "LRI", "RLI", "FSI", "PDI",
];

/// Arabic joining types (Joining_Type), see [`joining`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joining {
    /// Does not join (U).
    None = 0,
    /// Joins to the letter before it only (R), like alef.
    Right = 1,
    /// Joins on both sides (D), like beh.
    Dual = 2,
    /// Makes its neighbours join, has no forms itself (C), like tatweel.
    Causing = 3,
    /// Joins to the letter after it only (L).
    Left = 4,
    /// Not seen by joining (T): marks and format characters.
    Transparent = 5,
}

/// The direction of a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
    /// From the first strong character of each paragraph (rules P2 and
    /// P3; CSS `unicode-bidi: plaintext`). Left to right when there is none.
    Auto,
}

impl Direction {
    #[inline]
    pub fn is_rtl(self) -> bool {
        self == Direction::Rtl
    }
}

/// The property byte of a character.
#[inline]
fn prop(c: char) -> u8 {
    let cp = c as u32;
    if cp < LIMIT {
        return BLOCKS[STAGE1[(cp >> 8) as usize] as usize][(cp & 0xFF) as usize];
    }
    tail_prop(cp)
}

/// Code points after the table: all plain, but for the tags, the variation
/// selectors and the noncharacters (gen_bidi.py checks this list).
#[cold]
fn tail_prop(cp: u32) -> u8 {
    const T: u8 = (Joining::Transparent as u8) << JOINING_SHIFT;
    match cp {
        0xE0100..=0xE01EF => NSM | T,
        0xE0001 | 0xE0020..=0xE007F => BN | T,
        0xE0000..=0xE0FFF => BN,
        _ if cp & 0xFFFE == 0xFFFE => BN,
        _ => L,
    }
}

/// The bidi class of a character (one of the constants of this module).
#[inline]
pub fn class(c: char) -> u8 {
    prop(c) & CLASS_MASK
}

/// The Arabic joining type of a character.
#[inline]
pub fn joining(c: char) -> Joining {
    match prop(c) >> JOINING_SHIFT {
        1 => Joining::Right,
        2 => Joining::Dual,
        3 => Joining::Causing,
        4 => Joining::Left,
        5 => Joining::Transparent,
        _ => Joining::None,
    }
}

/// The mirror image of a character (rule L4): `(` gives `)`. `None` for
/// characters without one.
pub fn mirror(c: char) -> Option<char> {
    let cp = c as u32;
    let i = MIRROR.binary_search_by_key(&cp, |m| m.0).ok()?;
    char::from_u32(MIRROR[i].1)
}

/// What rule N0 needs to know about a bracket: 0 for other characters;
/// else the opening bracket of the pair, with [`BRACKET_OPEN`] set when the
/// character is that opening bracket. Brackets of one pair give the same
/// number (but for the flag).
pub fn bracket(c: char) -> u32 {
    let cp = c as u32;
    // (all brackets are from U+0028 on; most text is letters below U+2000)
    if !(0x28..=0x7D).contains(&cp) && cp < 0x0F3A {
        return 0;
    }
    let Ok(i) = BRACKETS.binary_search_by_key(&cp, |b| b.0) else { return 0 };
    // the angle brackets U+2329/U+232A are the same as U+3008/U+3009
    let canon = |c: u32| match c {
        0x2329 => 0x3008,
        0x232A => 0x3009,
        c => c,
    };
    let (_, other, open) = BRACKETS[i];
    if open { canon(cp) | BRACKET_OPEN } else { canon(other) }
}

/// Flag of [`bracket`]: an opening bracket.
pub const BRACKET_OPEN: u32 = 1 << 31;

/// Whether a text has a character that can make text run right to left: a
/// right-to-left letter or number (R, AL, AN) or a right-to-left control
/// (RLE, RLO, RLI, FSI). Without one, every level of a left-to-right
/// paragraph is even and the text is drawn in the order it is stored.
///
/// All such characters are from U+0590 on, whose UTF-8 form starts with a
/// byte of 0xD6 or more. So for most text this is one pass over the bytes.
pub fn has_rtl(text: &str) -> bool {
    // (blocks without an early exit inside: the compiler makes them SIMD)
    let high = text.as_bytes().chunks(64).any(|block| block.iter().fold(false, |any, &b| any | (b >= 0xD6)));
    high && has_rtl_slow(text)
}

#[cold]
fn has_rtl_slow(text: &str) -> bool {
    text.chars().any(|c| c >= '\u{590}' && is_rtl_class(class(c)))
}

/// See [`has_rtl`].
#[inline]
pub fn is_rtl_class(class: u8) -> bool {
    matches!(class, R | AL | AN | RLE | RLO | RLI | FSI)
}

/// Rules P2 and P3: the level of a paragraph from its first strong
/// character (0 or 1), skipping isolated text. `None`: no strong character.
pub fn first_strong(classes: &[u8]) -> Option<u8> {
    let mut i = 0;
    while i < classes.len() {
        match classes[i] {
            L => return Some(0),
            R | AL => return Some(1),
            LRI | RLI | FSI => i = matching_pdi(classes, i).unwrap_or(classes.len()),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The PDI that ends the isolate started at `i` (BD9).
fn matching_pdi(classes: &[u8], i: usize) -> Option<usize> {
    let mut depth = 1;
    for (k, &c) in classes.iter().enumerate().skip(i + 1) {
        match c {
            LRI | RLI | FSI => depth += 1,
            PDI => {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            B => return None,
            _ => {}
        }
    }
    None
}

/// Deepest embedding level (BD2).
const MAX_DEPTH: u8 = 125;
/// Most open brackets rule N0 keeps track of (BD16).
const MAX_BRACKETS: usize = 63;

#[inline]
fn removed(class: u8) -> bool {
    matches!(class, BN | LRE | LRO | RLE | RLO | PDF)
}

/// Direction class of a level: R for odd, L for even.
#[inline]
fn dir_of(level: u8) -> u8 {
    level & 1
}

/// The levels of one paragraph, and the buffers to find them (keep one and
/// call [`Bidi::resolve`] many times).
#[derive(Default, Debug)]
pub struct Bidi {
    /// One level per character, after [`Bidi::resolve`].
    pub levels: Vec<u8>,
    /// Working copy of the classes.
    cls: Vec<u8>,
    /// The levels after the explicit rules (X1 to X8).
    explicit: Vec<u8>,
    /// Isolating run sequences that wait for their matching PDI.
    open: Vec<Vec<u32>>,
    /// Bit per character: a valid isolate initiator, or a PDI that matches one.
    linked: Vec<bool>,
    pairs: Vec<(u32, u32)>,
}

impl Bidi {
    pub fn new() -> Bidi {
        Bidi::default()
    }

    /// Find the levels of one paragraph (rules P2 to I2).
    ///
    /// `classes`: the bidi class of every character. `brackets`: [`bracket`]
    /// of every character, or an empty slice when the text has no brackets.
    /// `base`: the paragraph direction. Returns the paragraph level (0 or
    /// 1); the levels are in [`Bidi::levels`].
    ///
    /// A paragraph separator (class B) in the text ends all embeddings, as
    /// if a new paragraph of the same direction started after it.
    pub fn resolve(&mut self, classes: &[u8], brackets: &[u32], base: Direction) -> u8 {
        let para = match base {
            Direction::Ltr => 0,
            Direction::Rtl => 1,
            Direction::Auto => first_strong(classes).unwrap_or(0),
        };
        self.resolve_at(classes, brackets, para);
        para
    }

    /// Like [`Bidi::resolve`], with the paragraph level given.
    pub fn resolve_at(&mut self, classes: &[u8], brackets: &[u32], para: u8) {
        let n = classes.len();
        self.levels.clear();
        self.levels.resize(n, para);
        self.cls.clear();
        self.cls.extend_from_slice(classes);
        self.linked.clear();
        self.linked.resize(n, false);
        self.explicit_levels(classes, para);
        self.explicit.clone_from(&self.levels);
        self.sequences(classes, brackets, para);
        // removed characters take the level of the character before them
        let mut prev = para;
        for (level, &class) in self.levels.iter_mut().zip(classes) {
            if removed(class) {
                *level = prev;
            } else {
                prev = *level;
            }
        }
    }

    /// Rules X1 to X8: levels from the embedding, override and isolate controls.
    fn explicit_levels(&mut self, classes: &[u8], para: u8) {
        // (level, override class or ON for none, is an isolate)
        let mut stack = [(0u8, ON, false); MAX_DEPTH as usize + 2];
        let mut top = 0usize;
        stack[0] = (para, ON, false);
        let (mut over_isolate, mut over_embed, mut valid_isolate) = (0u32, 0u32, 0u32);
        for i in 0..classes.len() {
            let c = classes[i];
            let (level, over, _) = stack[top];
            match c {
                RLE | LRE | RLO | LRO | RLI | LRI | FSI => {
                    let isolate = matches!(c, RLI | LRI | FSI);
                    self.levels[i] = level;
                    if isolate && over != ON {
                        self.cls[i] = over;
                    }
                    let rtl = match c {
                        RLE | RLO | RLI => true,
                        LRE | LRO | LRI => false,
                        _ => {
                            let end = matching_pdi(classes, i).unwrap_or(classes.len());
                            first_strong(&classes[i + 1..end]) == Some(1)
                        }
                    };
                    // the next odd (rtl) or even level
                    let new = if rtl { (level + 1) | 1 } else { (level + 2) & !1 };
                    if new <= MAX_DEPTH && over_isolate == 0 && over_embed == 0 {
                        if isolate {
                            valid_isolate += 1;
                            self.linked[i] = true;
                        }
                        let over = match c {
                            RLO => R,
                            LRO => L,
                            _ => ON,
                        };
                        top += 1;
                        stack[top] = (new, over, isolate);
                    } else if isolate {
                        over_isolate += 1;
                    } else if over_isolate == 0 {
                        over_embed += 1;
                    }
                }
                PDI => {
                    if over_isolate > 0 {
                        over_isolate -= 1;
                    } else if valid_isolate > 0 {
                        over_embed = 0;
                        while !stack[top].2 {
                            top -= 1;
                        }
                        top -= 1;
                        valid_isolate -= 1;
                        self.linked[i] = true;
                    }
                    let (level, over, _) = stack[top];
                    self.levels[i] = level;
                    if over != ON {
                        self.cls[i] = over;
                    }
                }
                PDF => {
                    self.levels[i] = level;
                    if over_isolate > 0 {
                    } else if over_embed > 0 {
                        over_embed -= 1;
                    } else if !stack[top].2 && top > 0 {
                        top -= 1;
                    }
                }
                B => {
                    top = 0;
                    (over_isolate, over_embed, valid_isolate) = (0, 0, 0);
                    self.levels[i] = para;
                }
                BN => self.levels[i] = level,
                _ => {
                    self.levels[i] = level;
                    if over != ON {
                        self.cls[i] = over;
                    }
                }
            }
        }
    }

    /// Rule X10: split the text into isolating run sequences and resolve each.
    fn sequences(&mut self, classes: &[u8], brackets: &[u32], para: u8) {
        let n = classes.len();
        let mut open = std::mem::take(&mut self.open);
        let mut spare: Vec<Vec<u32>> = Vec::new();
        let mut run: Vec<u32> = Vec::new();
        let mut i = 0;
        loop {
            // the next level run: characters of one level, removed ones left out
            while i < n && removed(classes[i]) {
                i += 1;
            }
            if i >= n {
                break;
            }
            let level = self.explicit[i];
            let start = i;
            let mut last = i;
            while i < n && (removed(classes[i]) || self.explicit[i] == level) {
                if !removed(classes[i]) {
                    run.push(i as u32);
                    last = i;
                }
                i += 1;
                if classes[last] == B {
                    break;
                }
            }
            // it goes on a sequence that waits for this PDI, or starts one
            let mut cur = if classes[start] == PDI && self.linked[start] {
                open.pop().unwrap_or_default()
            } else {
                spare.pop().unwrap_or_default()
            };
            cur.append(&mut run);
            if matches!(classes[last], LRI | RLI | FSI) && self.linked[last] {
                open.push(cur);
            } else {
                self.finish(&mut cur, classes, brackets, para);
                spare.push(cur);
            }
            if classes[last] == B {
                // a paragraph ends: no PDI can match what is still open
                for mut s in open.drain(..) {
                    self.finish(&mut s, classes, brackets, para);
                    spare.push(s);
                }
            }
        }
        for mut s in open.drain(..) {
            self.finish(&mut s, classes, brackets, para);
        }
        self.open = open;
    }

    /// Resolve one isolating run sequence (rules W1 to I2) and clear it.
    fn finish(&mut self, seq: &mut Vec<u32>, classes: &[u8], brackets: &[u32], para: u8) {
        let (Some(&first), Some(&last)) = (seq.first(), seq.last()) else { return };
        let (first, last) = (first as usize, last as usize);
        let level = self.explicit[first];
        // sos and eos: the higher of this level and the level next to the sequence
        let before = (0..first).rev().find(|&k| !removed(classes[k])).map_or(para, |k| self.explicit[k]);
        let after = if matches!(classes[last], LRI | RLI | FSI) {
            para
        } else {
            (last + 1..classes.len()).find(|&k| !removed(classes[k])).map_or(para, |k| self.explicit[k])
        };
        let sos = dir_of(level.max(before));
        let eos = dir_of(level.max(after));
        let e = dir_of(level);
        let cls = &mut self.cls;

        // W1: a mark takes the class of the character before it.
        let mut prev = sos;
        for &k in seq.iter() {
            let k = k as usize;
            if cls[k] == NSM {
                cls[k] = if matches!(prev, LRI | RLI | FSI | PDI) { ON } else { prev };
            }
            prev = cls[k];
        }
        // W2: European numbers after an Arabic letter are Arabic numbers.
        // W3: Arabic letters are R.
        let mut strong = sos;
        for &k in seq.iter() {
            let k = k as usize;
            match cls[k] {
                L | R => strong = cls[k],
                AL => {
                    strong = AL;
                    cls[k] = R;
                }
                EN if strong == AL => cls[k] = AN,
                _ => {}
            }
        }
        // W4: one separator between two numbers joins them.
        for w in 1..seq.len().saturating_sub(1) {
            let (p, k, nx) = (cls[seq[w - 1] as usize], seq[w] as usize, cls[seq[w + 1] as usize]);
            if p == nx && ((cls[k] == ES && p == EN) || (cls[k] == CS && (p == EN || p == AN))) {
                cls[k] = p;
            }
        }
        // W5: terminators next to a European number join it.
        // W6: other separators and terminators are neutral.
        let mut w = 0;
        while w < seq.len() {
            let k = seq[w] as usize;
            if cls[k] == ET {
                let mut end = w;
                while end < seq.len() && cls[seq[end] as usize] == ET {
                    end += 1;
                }
                let number = (w > 0 && cls[seq[w - 1] as usize] == EN) || (end < seq.len() && cls[seq[end] as usize] == EN);
                for &t in &seq[w..end] {
                    cls[t as usize] = if number { EN } else { ON };
                }
                w = end;
                continue;
            }
            if matches!(cls[k], ES | CS) {
                cls[k] = ON;
            }
            w += 1;
        }
        // W7: European numbers after L are L.
        let mut strong = sos;
        for &k in seq.iter() {
            let k = k as usize;
            match cls[k] {
                L | R => strong = cls[k],
                EN if strong == L => cls[k] = L,
                _ => {}
            }
        }

        // N0: brackets take the direction of what is in or around them.
        if !brackets.is_empty() {
            self.pairs.clear();
            let mut stack = [(0u32, 0u32); MAX_BRACKETS];
            let mut depth = 0usize;
            for (w, &k) in seq.iter().enumerate() {
                let b = brackets[k as usize];
                if b == 0 || self.cls[k as usize] != ON {
                    continue;
                }
                if b & BRACKET_OPEN != 0 {
                    if depth == MAX_BRACKETS {
                        break;
                    }
                    stack[depth] = (b & !BRACKET_OPEN, w as u32);
                    depth += 1;
                } else if let Some(d) = (0..depth).rev().find(|&d| stack[d].0 == b) {
                    self.pairs.push((stack[d].1, w as u32));
                    depth = d;
                }
            }
            rf_util::sort::sort(&mut self.pairs);
            let cls = &mut self.cls;
            // EN and AN count as R here
            let strong_of = |c: u8| match c {
                L => Some(L),
                R | EN | AN => Some(R),
                _ => None,
            };
            for &(a, b) in &self.pairs {
                let (a, b) = (a as usize, b as usize);
                let mut found_e = false;
                let mut found_o = false;
                for &k in &seq[a + 1..b] {
                    match strong_of(cls[k as usize]) {
                        Some(d) if d == e => {
                            found_e = true;
                            break;
                        }
                        Some(_) => found_o = true,
                        None => {}
                    }
                }
                let dir = if found_e {
                    e
                } else if found_o {
                    // the opposite direction inside: it wins when the text before agrees
                    let before = seq[..a].iter().rev().find_map(|&k| strong_of(cls[k as usize])).unwrap_or(sos);
                    if before != e { before } else { e }
                } else {
                    continue;
                };
                for end in [a, b] {
                    cls[seq[end] as usize] = dir;
                    // marks after the bracket follow it
                    for &k in &seq[end + 1..] {
                        if classes[k as usize] != NSM {
                            break;
                        }
                        cls[k as usize] = dir;
                    }
                }
            }
        }
        let cls = &mut self.cls;

        // N1, N2: neutrals take the direction around them, else the embedding's.
        let is_ni = |c: u8| matches!(c, B | S | WS | ON | FSI | LRI | RLI | PDI);
        let side = |c: u8| if c == L { L } else { R };
        let mut w = 0;
        while w < seq.len() {
            if !is_ni(cls[seq[w] as usize]) {
                w += 1;
                continue;
            }
            let mut end = w;
            while end < seq.len() && is_ni(cls[seq[end] as usize]) {
                end += 1;
            }
            let lead = if w > 0 { side(cls[seq[w - 1] as usize]) } else { sos };
            let trail = if end < seq.len() { side(cls[seq[end] as usize]) } else { eos };
            let dir = if lead == trail { lead } else { e };
            for &k in &seq[w..end] {
                cls[k as usize] = dir;
            }
            w = end;
        }

        // I1, I2: levels from the resolved classes.
        for &k in seq.iter() {
            let k = k as usize;
            let up = match (level & 1, cls[k]) {
                (0, R) => 1,
                (0, AN | EN) => 2,
                (1, L | EN | AN) => 1,
                _ => 0,
            };
            self.levels[k] = level + up;
        }
        seq.clear();
    }
}

/// Rule L1 for one line: set the levels of segment and paragraph
/// separators, and of white space before them or at the end of the line,
/// to the paragraph level. `classes` are the classes of the line as they
/// were before [`Bidi::resolve`]; `levels` is the line's part of the levels.
pub fn line_levels(classes: &[u8], levels: &mut [u8], para: u8) {
    // everything from `reset` on, up to a separator or the end, is white space
    let mut reset = 0;
    for i in 0..classes.len() {
        match classes[i] {
            B | S => {
                levels[reset..=i].fill(para);
                reset = i + 1;
            }
            WS | FSI | LRI | RLI | PDI | BN | LRE | LRO | RLE | RLO | PDF => {}
            _ => reset = i + 1,
        }
    }
    levels[reset..].fill(para);
}

/// Rule L2 for one line: the runs of characters with one direction, from
/// left to right. Each run is `(start, end, level)`: the characters
/// `start..end` of the line; in a run with an odd level the last character
/// is the leftmost. `levels`: after [`line_levels`].
pub fn visual_runs(levels: &[u8], out: &mut Vec<(usize, usize, u8)>) {
    out.clear();
    let mut start = 0;
    let (mut low_odd, mut high) = (u8::MAX, 0);
    for i in 1..=levels.len() {
        if i == levels.len() || levels[i] != levels[start] {
            let l = levels[start];
            out.push((start, i, l));
            high = high.max(l);
            if l & 1 == 1 {
                low_odd = low_odd.min(l);
            }
            start = i;
        }
    }
    // from the highest level down to the lowest odd one, turn around every
    // sequence of runs at that level or higher
    let mut level = high;
    while level >= low_odd && level > 0 {
        let mut i = 0;
        while i < out.len() {
            if out[i].2 < level {
                i += 1;
                continue;
            }
            let mut end = i;
            while end < out.len() && out[end].2 >= level {
                end += 1;
            }
            out[i..end].reverse();
            i = end;
        }
        level -= 1;
    }
}

/// Rule L2 for one line, per character: `out[k]` is the index of the
/// character drawn at place `k`, counted from the left.
pub fn visual_order(levels: &[u8], out: &mut Vec<usize>) {
    let mut runs = Vec::new();
    visual_runs(levels, &mut runs);
    out.clear();
    for (start, end, level) in runs {
        if level & 1 == 1 {
            out.extend((start..end).rev());
        } else {
            out.extend(start..end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan() {
        assert!(!has_rtl("plain text, déjà vu, 123"));
        assert!(!has_rtl("日本語 and emoji 😀"));
        assert!(has_rtl("abc א"));
        assert!(has_rtl("\u{202E}abc"));
        assert!(has_rtl("١٢٣"));
    }

    #[test]
    fn properties() {
        assert_eq!(class('a'), L);
        assert_eq!(class('א'), R);
        assert_eq!(class('ب'), AL);
        assert_eq!(class('1'), EN);
        assert_eq!(class('\u{10FFFF}'), BN);
        assert_eq!(class('\u{E0100}'), NSM);
        assert_eq!(joining('ب'), Joining::Dual);
        assert_eq!(joining('ا'), Joining::Right);
        assert_eq!(joining('\u{64E}'), Joining::Transparent);
        assert_eq!(joining('a'), Joining::None);
        assert_eq!(mirror('('), Some(')'));
        assert_eq!(mirror('a'), None);
        assert_eq!(bracket('(') & !BRACKET_OPEN, bracket(')'));
        assert_eq!(bracket('\u{2329}') & !BRACKET_OPEN, bracket('\u{3009}'));
        assert_eq!(bracket('a'), 0);
    }

    #[test]
    fn mixed_line() {
        // "abc ABC def" with ABC Hebrew
        let text: Vec<char> = "abc אבג def".chars().collect();
        let classes: Vec<u8> = text.iter().map(|&c| class(c)).collect();
        let mut b = Bidi::new();
        assert_eq!(b.resolve(&classes, &[], Direction::Auto), 0);
        assert_eq!(b.levels, [0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0]);
        let mut order = Vec::new();
        visual_order(&b.levels, &mut order);
        assert_eq!(order, [0, 1, 2, 3, 6, 5, 4, 7, 8, 9, 10]);
    }
}
