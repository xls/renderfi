//! The text of a text field, kept by paragraph so that an edit costs about
//! the size of the change, not the size of the text.
//!
//! [`TextBuffer`] holds paragraphs (text between `\n`) in a [`Seq`]: finding
//! the paragraph at an offset is O(log n), and an edit rebuilds only the
//! paragraphs it touches. Each paragraph may carry styled runs ([`Attrs`]:
//! bold, italic, underline, colour, link) for rich text. A paragraph
//! without runs is plain, so plain text costs nothing extra.
//!
//! Offsets are byte offsets in the whole text, where paragraph `i + 1`
//! starts one byte (the `\n`) after paragraph `i` ends.

use crate::seq::{Item, Seq};
use std::ops::Range;
use std::sync::Arc;

/// The style of a run of rich text. The default is plain text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attrs {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// A line through the text (rich text editing, rf `s`).
    pub strike: bool,
    /// Inline code (rich text editing, `code`).
    pub code: bool,
    /// Straight alpha 0xAARRGGBB; None: the field's colour.
    pub color: Option<u32>,
    /// The target of a link.
    pub link: Option<Arc<str>>,
    /// The color behind the text (a highlight, rich text editing), straight
    /// alpha 0xAARRGGBB. None: no background.
    pub background: Option<u32>,
    /// The font size in hundredths of a CSS pixel (1800 is 18px; rich text
    /// editing). None: the size of the block.
    pub font_size: Option<u32>,
    /// The CSS `font-family` list, such as `Georgia, serif` (rich text
    /// editing). None: the font of the block.
    pub font_family: Option<Arc<str>>,
}

impl Attrs {
    pub fn is_plain(&self) -> bool {
        *self == Attrs::default()
    }
}

/// Text with styled runs. `runs` holds (end byte, style) in order and
/// covers all of `text`; no runs means all plain.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichText {
    pub text: String,
    pub runs: Vec<(usize, Attrs)>,
}

impl RichText {
    pub fn plain(text: impl Into<String>) -> RichText {
        RichText { text: text.into(), runs: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn is_plain(&self) -> bool {
        self.runs.is_empty()
    }

    /// Each run as (byte range, style); plain text is one plain run.
    pub fn spans(&self) -> impl Iterator<Item = (Range<usize>, &Attrs)> {
        static PLAIN: Attrs = Attrs { bold: false, italic: false, underline: false, strike: false, code: false, color: None, link: None, background: None, font_size: None, font_family: None };
        let plain = (self.runs.is_empty() && !self.text.is_empty()).then_some((self.text.len(), &PLAIN));
        let mut at = 0;
        self.runs.iter().map(|(e, a)| (*e, a)).chain(plain).map(move |(end, a)| {
            let r = at..end;
            at = end;
            (r, a)
        })
    }

    /// Append text in one style.
    pub fn push(&mut self, s: &str, attrs: &Attrs) {
        if s.is_empty() {
            return;
        }
        if self.runs.is_empty() && attrs.is_plain() {
            self.text.push_str(s);
            return;
        }
        if self.runs.is_empty() && !self.text.is_empty() {
            self.runs.push((self.text.len(), Attrs::default()));
        }
        self.text.push_str(s);
        match self.runs.last_mut() {
            Some((end, a)) if a == attrs => *end = self.text.len(),
            _ => self.runs.push((self.text.len(), attrs.clone())),
        }
    }

    /// Append a line break, in the style before it (a line break shows no
    /// style; this keeps a run that goes on in the next line whole).
    pub fn push_break(&mut self) {
        let attrs = self.runs.last().map(|r| r.1.clone()).unwrap_or_default();
        self.push("\n", &attrs);
    }

    /// Append rich text.
    pub fn push_rich(&mut self, other: &RichText) {
        if other.runs.is_empty() {
            self.push(&other.text, &Attrs::default());
            return;
        }
        for (r, a) in other.spans() {
            self.push(&other.text[r], a);
        }
    }

    /// The part `a..b`, with its styles.
    pub fn slice(&self, a: usize, b: usize) -> RichText {
        let mut out = RichText::default();
        if self.runs.is_empty() {
            out.text.push_str(&self.text[a..b]);
            return out;
        }
        for (r, attrs) in self.spans() {
            let (x, y) = (r.start.max(a), r.end.min(b));
            if x < y {
                out.push(&self.text[x..y], attrs);
            }
        }
        out.tidy();
        out
    }

    /// Drop the runs when they are all plain.
    fn tidy(&mut self) {
        if self.runs.iter().all(|(_, a)| a.is_plain()) {
            self.runs.clear();
        }
    }

    /// Change the style of `a..b` with `f`.
    pub fn restyle(&mut self, a: usize, b: usize, f: &dyn Fn(&mut Attrs)) {
        let mut out = self.slice(0, a);
        let mut mid = self.slice(a, b);
        if mid.runs.is_empty() && !mid.text.is_empty() {
            mid.runs.push((mid.text.len(), Attrs::default()));
        }
        for (_, attrs) in &mut mid.runs {
            f(attrs);
        }
        out.push_rich(&mid);
        out.push_rich(&self.slice(b, self.text.len()));
        out.tidy();
        *self = out;
    }

    /// The style at byte `i`: of the character before it, or of the first
    /// character at the start.
    pub fn attrs_at(&self, i: usize) -> Attrs {
        let probe = i.saturating_sub(1);
        self.runs.iter().find(|(end, _)| *end > probe).map_or_else(Attrs::default, |(_, a)| a.clone())
    }

    /// Split at each `\n` into paragraphs.
    fn lines(self) -> Vec<RichText> {
        if self.runs.is_empty() {
            return self.text.split('\n').map(RichText::plain).collect();
        }
        let mut out = Vec::new();
        let mut at = 0;
        for line in self.text.split('\n') {
            out.push(self.slice(at, at + line.len()));
            at += line.len() + 1;
        }
        out
    }
}

impl Item for RichText {
    fn bytes(&self) -> usize {
        self.text.len() + 1
    }
}

/// What an edit did to the paragraphs: from paragraph `first`, `removed`
/// paragraphs became `inserted` new ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub first: usize,
    pub removed: usize,
    pub inserted: usize,
}

impl Change {
    /// One change that does what `self` and then `next` do.
    pub fn then(self, next: Change) -> Change {
        // the range `self` made, in the paragraphs between the two changes
        let (a, b) = (self.first, self.first + self.inserted);
        let s = a.min(next.first);
        let e = b.max(next.first + next.removed);
        Change { first: s, removed: e - self.inserted + self.removed - s, inserted: e - next.removed + next.inserted - s }
    }
}

/// An edit that removes this many paragraphs keeps them (`take_removed`).
const KEEP_REMOVED: usize = 64;

/// The text of a field by paragraph, with optional styled runs.
#[derive(Clone, Debug)]
pub struct TextBuffer {
    paras: Seq<RichText>,
    /// Paragraphs that have runs.
    rich: usize,
    /// The paragraphs the last edit removed, when it removed many (see
    /// [`TextBuffer::take_removed`]).
    removed: Vec<RichText>,
}

impl Default for TextBuffer {
    fn default() -> TextBuffer {
        TextBuffer::new("")
    }
}

impl TextBuffer {
    pub fn new(text: &str) -> TextBuffer {
        TextBuffer { paras: Seq::new(text.split('\n').map(RichText::plain).collect()), rich: 0, removed: Vec::new() }
    }

    /// Byte length of the whole text.
    pub fn len(&self) -> usize {
        self.paras.bytes() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Some paragraph has styled runs.
    pub fn is_rich(&self) -> bool {
        self.rich > 0
    }

    /// Number of paragraphs (one more than the line breaks).
    pub fn paragraph_count(&self) -> usize {
        self.paras.len()
    }

    /// Paragraph `i`: its first byte and its text.
    pub fn paragraph(&self, i: usize) -> Option<(usize, &RichText)> {
        self.paras.get(i).map(|a| (a.start, a.item))
    }

    /// Index of the paragraph that holds byte `i` (a `\n` belongs to the
    /// paragraph it ends).
    pub fn paragraph_of(&self, i: usize) -> usize {
        self.paras.at_byte(i).map_or(0, |a| a.index)
    }

    /// The paragraphs from `i` on, each with its first byte.
    pub fn paragraphs_from(&self, i: usize) -> impl Iterator<Item = (usize, &RichText)> {
        self.paras.iter_from(i).map(|a| (a.start, a.item))
    }

    /// True when `i` is in the text and on a character boundary.
    pub fn is_char_boundary(&self, i: usize) -> bool {
        match self.paras.at_byte(i) {
            Some(a) => i <= self.len() && a.item.text.is_char_boundary(i - a.start),
            None => i == 0,
        }
    }

    /// Text `a..b` as one string.
    pub fn slice(&self, a: usize, b: usize) -> String {
        let mut out = String::with_capacity(b.saturating_sub(a));
        let Some(first) = self.paras.at_byte(a) else { return out };
        for (start, p) in self.paragraphs_from(first.index) {
            if start > b {
                break;
            }
            let (x, y) = (a.max(start) - start, b.min(start + p.text.len()).max(start) - start);
            out.push_str(&p.text[x.min(y)..y]);
            if b > start + p.text.len() && a <= start + p.text.len() {
                out.push('\n');
            }
        }
        out
    }

    /// Text `a..b` with its styles.
    pub fn slice_rich(&self, a: usize, b: usize) -> RichText {
        let mut out = RichText::default();
        let Some(first) = self.paras.at_byte(a) else { return out };
        for (start, p) in self.paragraphs_from(first.index) {
            if start > b {
                break;
            }
            let end = start + p.text.len();
            out.push_rich(&p.slice(a.max(start) - start, b.min(end).max(a.max(start)) - start));
            if b > end && a <= end {
                out.push_break();
            }
        }
        out.tidy();
        out
    }

    /// The paragraphs around byte `i` (`k` before and after its own) as one
    /// string, and the byte where that string starts. Word moves look at
    /// this window instead of the whole text.
    pub fn window(&self, i: usize, k: usize) -> (usize, String) {
        let p = self.paragraph_of(i);
        let first = p.saturating_sub(k);
        let start = self.paragraph(first).map_or(0, |(s, _)| s);
        let mut out = String::new();
        for (n, (_, para)) in self.paragraphs_from(first).take(p - first + k + 1).enumerate() {
            if n > 0 {
                out.push('\n');
            }
            out.push_str(&para.text);
        }
        (start, out)
    }

    /// The whole text as one string.
    pub fn text(&self) -> String {
        self.slice(0, self.len())
    }

    /// True when the text is `s`.
    pub fn eq_str(&self, s: &str) -> bool {
        if s.len() != self.len() {
            return false;
        }
        let mut rest = s;
        for (n, (_, p)) in self.paragraphs_from(0).enumerate() {
            if n > 0 {
                let Some(r) = rest.strip_prefix('\n') else { return false };
                rest = r;
            }
            let Some(r) = rest.strip_prefix(p.text.as_str()) else { return false };
            rest = r;
        }
        rest.is_empty()
    }

    /// The style at byte `i` (of the character before it).
    pub fn attrs_at(&self, i: usize) -> Attrs {
        match self.paras.at_byte(i) {
            Some(a) if !a.item.runs.is_empty() => a.item.attrs_at(i - a.start),
            _ => Attrs::default(),
        }
    }

    /// True when every character in `a..b` has a style that passes `test`.
    pub fn all_attrs(&self, a: usize, b: usize, test: &dyn Fn(&Attrs) -> bool) -> bool {
        let Some(first) = self.paras.at_byte(a) else { return false };
        for (start, p) in self.paragraphs_from(first.index) {
            if start >= b {
                break;
            }
            for (r, attrs) in p.spans() {
                if r.start + start < b && r.end + start > a && !test(attrs) {
                    return false;
                }
            }
        }
        true
    }

    /// Replace the paragraphs `first..first + count` (whose text starts at
    /// byte `start`) with the paragraphs of `text`.
    fn put(&mut self, first: usize, count: usize, text: RichText) -> Change {
        let gone = self.paras.iter_from(first).take(count).filter(|a| !a.item.runs.is_empty()).count();
        self.removed = if count >= KEEP_REMOVED { self.paras.iter_from(first).take(count).map(|a| a.item.clone()).collect() } else { Vec::new() };
        let new = text.lines();
        self.rich = self.rich - gone + new.iter().filter(|p| !p.runs.is_empty()).count();
        let inserted = new.len();
        self.paras.splice(first..first + count, new);
        Change { first, removed: count, inserted }
    }

    /// The paragraphs the last edit removed, when it removed many (a layout
    /// can keep theirs, so undoing a big change does not lay them out again).
    pub fn take_removed(&mut self) -> Vec<RichText> {
        std::mem::take(&mut self.removed)
    }

    /// Replace bytes `a..b` with `insert` (which may hold `\n`).
    pub fn replace(&mut self, a: usize, b: usize, insert: &RichText) -> Change {
        let (Some(pa), Some(pb)) = (self.paras.at_byte(a), self.paras.at_byte(b)) else { return Change { first: 0, removed: 0, inserted: 0 } };
        let (first, last) = (pa.index, pb.index);
        let mut text = pa.item.slice(0, a - pa.start);
        text.push_rich(insert);
        text.push_rich(&pb.item.slice(b - pb.start, pb.item.text.len()));
        self.put(first, last + 1 - first, text)
    }

    /// Change the style of bytes `a..b` with `f`.
    pub fn restyle(&mut self, a: usize, b: usize, f: &dyn Fn(&mut Attrs)) -> Change {
        let first = self.paragraph_of(a);
        let last = self.paragraph_of(b);
        let mut text = RichText::default();
        for (n, (start, p)) in self.paragraphs_from(first).take(last + 1 - first).enumerate() {
            if n > 0 {
                text.push_break();
            }
            let mut p = p.clone();
            let end = start + p.text.len();
            p.restyle(a.clamp(start, end) - start, b.clamp(start, end) - start, f);
            text.push_rich(&p);
        }
        self.put(first, last + 1 - first, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> Attrs {
        Attrs { bold: true, ..Attrs::default() }
    }

    #[test]
    fn edits_keep_the_text_and_report_the_paragraphs() {
        let mut b = TextBuffer::new("one\ntwo\nthree");
        assert_eq!((b.len(), b.paragraph_count()), (13, 3));
        assert_eq!(b.replace(5, 5, &RichText::plain("X")), Change { first: 1, removed: 1, inserted: 1 });
        assert_eq!(b.text(), "one\ntXwo\nthree");
        assert_eq!(b.replace(2, 7, &RichText::plain("a\nb\nc")), Change { first: 0, removed: 2, inserted: 3 });
        assert_eq!(b.text(), "ona\nb\nco\nthree");
        assert!(b.eq_str("ona\nb\nco\nthree") && !b.eq_str("ona\nb\nco\nthre!"));
        assert_eq!(b.slice(2, 8), "a\nb\nco");
        assert_eq!(b.window(5, 0), (4, "b".to_string()));
        assert_eq!(b.window(5, 1), (0, "ona\nb\nco".to_string()));
        b.replace(0, b.len(), &RichText::plain(""));
        assert_eq!((b.text(), b.paragraph_count()), (String::new(), 1));
        assert!(b.is_char_boundary(0) && !b.is_char_boundary(1));
        let b = TextBuffer::new("é\n");
        assert!(!b.is_char_boundary(1) && b.is_char_boundary(2) && b.is_char_boundary(3));
    }

    #[test]
    fn runs_split_merge_and_follow_edits() {
        let mut b = TextBuffer::new("hello world\nnext");
        b.restyle(6, 14, &|a| a.bold = true);
        assert!(b.is_rich());
        let r = b.slice_rich(0, b.len());
        // (the line break takes the style before it)
        assert_eq!(r.runs, vec![(6, Attrs::default()), (14, bold()), (16, Attrs::default())]);
        // typing inside a bold run with its style keeps one run
        b.replace(8, 8, &{
            let mut t = RichText::default();
            t.push("Z", &bold());
            t
        });
        assert_eq!(b.paragraph(0).unwrap().1.runs, vec![(6, Attrs::default()), (12, bold())]);
        assert_eq!(b.attrs_at(8), bold());
        assert!(b.all_attrs(6, 12, &|a| a.bold) && !b.all_attrs(5, 12, &|a| a.bold));
        // a line break inside a run splits it over the paragraphs
        b.replace(9, 9, &RichText::plain("\n"));
        assert_eq!(b.paragraph(1).unwrap().1.runs, vec![(3, bold())]);
        // un-bold all: back to plain
        b.restyle(0, b.len(), &|a| a.bold = false);
        assert!(!b.is_rich());
        assert_eq!(b.text(), "hello woZ\nrld\nnext");
    }

    #[test]
    fn changes_join() {
        // change paragraph 5, then insert two after paragraph 1
        let c = Change { first: 5, removed: 1, inserted: 1 }.then(Change { first: 1, removed: 0, inserted: 2 });
        assert_eq!(c, Change { first: 1, removed: 5, inserted: 7 });
        let c = Change { first: 2, removed: 1, inserted: 3 }.then(Change { first: 3, removed: 1, inserted: 1 });
        assert_eq!(c, Change { first: 2, removed: 1, inserted: 3 });
    }
}
