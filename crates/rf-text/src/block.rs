//! Text in paragraphs: one [`TextLayout`] per paragraph, stacked from top
//! to bottom. Text fields keep their text this way: an edit lays out only
//! the paragraph it changed, and painting can skip what is out of view.
//!
//! Offsets are byte offsets in the whole text. Paragraph `i + 1` starts one
//! byte (the `\n`) after paragraph `i` ends.

use crate::{LineInfo, TextLayout};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Paragraph {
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
    /// Start of the last caret unit on the line (where End goes on a wrapped line).
    pub last_unit: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextBlock {
    pub paragraphs: Vec<Paragraph>,
    /// Widest line (pixels).
    pub width: f32,
    /// Sum of paragraph heights (pixels).
    pub height: f32,
    pub text_len: usize,
}

impl TextBlock {
    /// Stack paragraphs given as (start byte, layout), in text order.
    pub fn new(parts: impl IntoIterator<Item = (usize, Arc<TextLayout>)>) -> TextBlock {
        let mut b = TextBlock::default();
        for (start, layout) in parts {
            b.width = b.width.max(layout.width);
            let top = b.height;
            b.height += layout.height;
            b.text_len = start + layout.text_len;
            b.paragraphs.push(Paragraph { start, top, layout });
        }
        b
    }

    /// A block of one layout (a one-line field, or text that is not split).
    pub fn single(layout: Arc<TextLayout>) -> TextBlock {
        TextBlock::new([(0, layout)])
    }

    /// The paragraph holding `offset`.
    pub fn paragraph_of(&self, offset: usize) -> Option<&Paragraph> {
        let i = self.paragraphs.partition_point(|p| p.start <= offset).checked_sub(1)?;
        self.paragraphs.get(i)
    }

    /// The paragraph at height `y` (clamped to the first and last).
    fn paragraph_at(&self, y: f32) -> Option<&Paragraph> {
        let i = self.paragraphs.partition_point(|p| p.top + p.layout.height <= y);
        self.paragraphs.get(i.min(self.paragraphs.len().checked_sub(1)?))
    }

    /// The paragraphs that reach into the band `top..bottom`.
    pub fn visible(&self, top: f32, bottom: f32) -> &[Paragraph] {
        let a = self.paragraphs.partition_point(|p| p.top + p.layout.height <= top);
        let b = self.paragraphs.partition_point(|p| p.top < bottom).max(a);
        &self.paragraphs[a..b]
    }

    /// Caret for `offset`: (x, line top, line height), like [`TextLayout::caret`].
    pub fn caret(&self, offset: usize) -> (f32, f32, f32) {
        match self.paragraph_of(offset.min(self.text_len)) {
            Some(p) => {
                let (x, top, h) = p.layout.caret(offset - p.start);
                (x, p.top + top, h)
            }
            None => (0.0, 0.0, 0.0),
        }
    }

    /// Byte offset of the caret place closest to (x, y), like [`TextLayout::hit_test`].
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        match self.paragraph_at(y) {
            Some(p) => p.start + p.layout.hit_test(x, y - p.top),
            None => 0,
        }
    }

    /// The visual line the caret at `offset` is on.
    pub fn line_of(&self, offset: usize) -> Option<BlockLine> {
        let p = self.paragraph_of(offset.min(self.text_len))?;
        let l = &p.layout;
        let i = l.lines.partition_point(|ln| ln.start <= offset - p.start).checked_sub(1)?;
        Some(block_line(p, i))
    }

    /// Every visual line in the band `top..bottom`, with its paragraph.
    pub fn lines_in(&self, top: f32, bottom: f32) -> impl Iterator<Item = (&Paragraph, BlockLine)> {
        self.visible(top, bottom).iter().flat_map(move |p| {
            let ls = &p.layout.lines;
            let a = ls.partition_point(|ln| p.top + ln.top + ln.height <= top);
            let b = ls.partition_point(|ln| p.top + ln.top < bottom).max(a);
            (a..b).map(move |i| (p, block_line(p, i)))
        })
    }
}

fn block_line(p: &Paragraph, i: usize) -> BlockLine {
    let lines = &p.layout.lines;
    let ln: &LineInfo = &lines[i];
    // the next line in the same layout starts where this one ends: a wrap
    let soft = lines.get(i + 1).is_some_and(|n| n.start == ln.end);
    let last = p.layout.glyphs.get(ln.glyph_start..ln.glyph_end).and_then(|g| g.last()).map_or(ln.start, |g| g.cluster);
    BlockLine {
        top: p.top + ln.top,
        height: ln.height,
        width: ln.width,
        start: p.start + ln.start,
        end: p.start + ln.end,
        soft,
        last_unit: p.start + last,
    }
}
