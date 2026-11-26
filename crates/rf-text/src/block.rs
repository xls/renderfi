//! Text in paragraphs: one [`TextLayout`] per paragraph, stacked from top
//! to bottom. Text fields keep their text this way: an edit lays out only
//! the paragraphs it changed, and painting can skip what is out of view.
//!
//! The paragraphs sit in a [`Seq`]: the paragraph at an offset or at a
//! height is found in O(log n), and [`TextBlock::splice`] costs about the
//! size of the change, so a million lines stay fast.
//!
//! Offsets are byte offsets in the whole text. Paragraph `i + 1` starts one
//! byte (the `\n`) after paragraph `i` ends.

use crate::seq::{At, Item, Seq};
use crate::{LineInfo, TextLayout};
use std::ops::Range;
use std::sync::Arc;

impl Item for Arc<TextLayout> {
    fn bytes(&self) -> usize {
        self.text_len + 1
    }
    fn height(&self) -> f32 {
        self.height
    }
    fn width(&self) -> f32 {
        self.width
    }
}

/// One paragraph of a [`TextBlock`] with its place.
#[derive(Clone, Debug, PartialEq)]
pub struct Paragraph {
    /// Its index in the block.
    pub index: usize,
    /// Byte offset of its first character in the whole text.
    pub start: usize,
    /// Top edge in the block (pixels).
    pub top: f32,
    pub layout: Arc<TextLayout>,
}

impl Paragraph {
    /// Byte offset just after its last character (its `\n`, or the text end).
    pub fn end(&self) -> usize {
        self.start + self.layout.text_len
    }

    fn of(a: At<'_, Arc<TextLayout>>) -> Paragraph {
        Paragraph { index: a.index, start: a.start, top: a.top as f32, layout: a.item.clone() }
    }
}

/// One visual line of a [`TextBlock`], in block coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockLine {
    pub top: f32,
    pub height: f32,
    /// Width without trailing whitespace.
    pub width: f32,
    /// Byte range in the whole text. For a wrapped line (`soft`) `end` is the
    /// next line's start; else it is the place of the line break (or the end).
    pub start: usize,
    pub end: usize,
    /// The line wraps into the next one (no line break in the text).
    pub soft: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TextBlock {
    paras: Seq<Arc<TextLayout>>,
    /// Widest line (pixels).
    pub width: f32,
    /// Sum of paragraph heights (pixels).
    pub height: f32,
    pub text_len: usize,
    /// The glyphs carry their own colours (rich text); a glyph colour of 0
    /// still means the node's colour.
    pub colored: bool,
}

impl TextBlock {
    /// Stack paragraph layouts, in text order.
    pub fn new(layouts: impl IntoIterator<Item = Arc<TextLayout>>) -> TextBlock {
        let mut b = TextBlock { paras: Seq::new(layouts.into_iter().collect()), ..TextBlock::default() };
        b.sums();
        b
    }

    /// A block of one layout (a one-line field, or text that is not split).
    pub fn single(layout: Arc<TextLayout>) -> TextBlock {
        TextBlock::new([layout])
    }

    fn sums(&mut self) {
        self.width = self.paras.width();
        self.height = self.paras.height() as f32;
        self.text_len = self.paras.bytes().saturating_sub(1);
    }

    /// Replace the paragraphs in `range` (indices) with new layouts.
    pub fn splice(&mut self, range: Range<usize>, layouts: Vec<Arc<TextLayout>>) {
        self.paras.splice(range, layouts);
        self.sums();
    }

    /// Number of paragraphs.
    pub fn len(&self) -> usize {
        self.paras.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paras.len() == 0
    }

    /// Paragraph `i`.
    pub fn paragraph(&self, i: usize) -> Option<Paragraph> {
        self.paras.get(i).map(Paragraph::of)
    }

    /// All paragraphs, in order.
    pub fn paragraphs(&self) -> impl Iterator<Item = Paragraph> + '_ {
        self.paras.iter_from(0).map(Paragraph::of)
    }

    /// The paragraphs from index `i` on.
    pub fn paragraphs_from(&self, i: usize) -> impl Iterator<Item = Paragraph> + '_ {
        self.paras.iter_from(i).map(Paragraph::of)
    }

    /// The paragraph holding `offset`.
    pub fn paragraph_of(&self, offset: usize) -> Option<Paragraph> {
        self.paras.at_byte(offset).map(Paragraph::of)
    }

    /// The paragraphs that reach into the band `top..bottom`.
    pub fn visible(&self, top: f32, bottom: f32) -> impl Iterator<Item = Paragraph> + '_ {
        let first = self.paras.at_height(top as f64).map_or(usize::MAX, |a| a.index);
        let first = if self.paras.get(first).is_some_and(|a| a.top + a.item.height as f64 <= top as f64) { first + 1 } else { first };
        self.paras.iter_from(first).take_while(move |a| a.top < bottom as f64).map(Paragraph::of)
    }

    /// Caret for `offset`: (x, line top, line height), like [`TextLayout::caret`].
    pub fn caret(&self, offset: usize) -> (f32, f32, f32) {
        self.caret_at(offset, false)
    }

    /// Like [`TextBlock::caret`]. With `upstream`, an offset where a line
    /// wraps is drawn at the end of the wrapped line, not at the start of
    /// the next one.
    pub fn caret_at(&self, offset: usize, upstream: bool) -> (f32, f32, f32) {
        let Some(p) = self.paragraph_of(offset.min(self.text_len)) else { return (0.0, 0.0, 0.0) };
        let local = offset.min(self.text_len) - p.start;
        if upstream && let Some(ln) = wrapped_before(&p.layout, local) {
            return (ln.width, p.top + ln.top, ln.height);
        }
        let (x, top, h) = p.layout.caret(local);
        (x, p.top + top, h)
    }

    /// Byte offset of the caret place closest to (x, y), like [`TextLayout::hit_test`].
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        match self.paras.at_height(y as f64) {
            Some(a) => a.start + a.item.hit_test(x, y - a.top as f32),
            None => 0,
        }
    }

    /// Like [`TextBlock::hit_test`], and whether the place is the end of a
    /// wrapped line (a point right of its text): see [`TextBlock::caret_at`].
    pub fn hit(&self, x: f32, y: f32) -> (usize, bool) {
        let Some(p) = self.paras.at_height(y as f64).map(Paragraph::of) else { return (0, false) };
        let local_y = y - p.top;
        let lines = &p.layout.lines;
        let i = lines.partition_point(|ln| ln.top + ln.height <= local_y).min(lines.len().saturating_sub(1));
        if let Some(ln) = lines.get(i)
            && lines.get(i + 1).is_some_and(|n| n.start == ln.end)
            && x >= ln.width
        {
            return (p.start + ln.end, true);
        }
        (p.start + p.layout.hit_test(x, local_y), false)
    }

    /// The visual line the caret at `offset` is on (`upstream`: see
    /// [`TextBlock::caret_at`]).
    pub fn line_of(&self, offset: usize, upstream: bool) -> Option<BlockLine> {
        let p = self.paragraph_of(offset.min(self.text_len))?;
        let local = offset.min(self.text_len) - p.start;
        let l = &p.layout;
        let mut i = l.lines.partition_point(|ln| ln.start <= local).checked_sub(1)?;
        if upstream && wrapped_before(l, local).is_some() {
            i -= 1;
        }
        Some(block_line(&p, i))
    }

    /// Every visual line in the band `top..bottom`, with its paragraph.
    pub fn lines_in(&self, top: f32, bottom: f32) -> impl Iterator<Item = (Paragraph, BlockLine)> + '_ {
        self.visible(top, bottom).flat_map(move |p| {
            let ls = &p.layout.lines;
            let a = ls.partition_point(|ln| p.top + ln.top + ln.height <= top);
            let b = ls.partition_point(|ln| p.top + ln.top < bottom).max(a);
            (a..b).map(move |i| (p.clone(), block_line(&p, i)))
        })
    }
}

/// The wrapped line that ends at `local`, when `local` starts a line that
/// a wrap made.
fn wrapped_before(l: &TextLayout, local: usize) -> Option<&LineInfo> {
    let i = l.lines.partition_point(|ln| ln.start < local);
    if local == 0 || l.lines.get(i)?.start != local {
        return None;
    }
    l.lines.get(i.checked_sub(1)?).filter(|prev| prev.end == local)
}

fn block_line(p: &Paragraph, i: usize) -> BlockLine {
    let lines = &p.layout.lines;
    let ln: &LineInfo = &lines[i];
    // the next line in the same layout starts where this one ends: a wrap
    let soft = lines.get(i + 1).is_some_and(|n| n.start == ln.end);
    BlockLine { top: p.top + ln.top, height: ln.height, width: ln.width, start: p.start + ln.start, end: p.start + ln.end, soft }
}
