//! Text fields (`input`, `textarea`): their layout by paragraph, and the
//! painting of every text node, with the selection, IME composition and
//! caret of the field being edited.
//!
//! A textarea's text is laid out one paragraph (text up to a `\n`) at a
//! time. After an edit only the paragraphs that changed are laid out again:
//! the old and new text are compared from both ends, and the paragraphs
//! that lie wholly before or after the change are kept (those after it
//! just move). Painting draws only the lines in view.

use crate::frame::{EditView, FrameState, NodeLayout, Piece, Widths, text_layout};
use crate::FontSet;
use rf_core::style::TextStyle;
use rf_core::{Context, NodeId};
use rf_render::{DisplayList, Fill, GlyphInstance, Rect, with_opacity};
use rf_text::{FontCollection, PositionedGlyph, TextBlock, TextLayout};
use rf_util::FastMap;
use std::borrow::Cow;
use std::sync::Arc;

/// The last two layouts of each textarea (newest first), to lay out only
/// what an edit changed. With two, undoing a big change finds the text
/// from before it.
#[derive(Default)]
pub(crate) struct FieldCache {
    map: FastMap<NodeId, Vec<Field>>,
}

struct Field {
    /// Everything besides the text that the layout depends on.
    key: (u32, u32, u32, u32, u8, u32),
    text: String,
    block: Arc<TextBlock>,
}

/// Length of the common start and the common end of `a` and `b` (they do
/// not overlap).
fn common_ends(a: &[u8], b: &[u8]) -> (usize, usize) {
    // whole chunks first (compared like memcmp), then single bytes
    const C: usize = 64;
    let n = a.len().min(b.len());
    let mut p = 0;
    while p + C <= n && a[p..p + C] == b[p..p + C] {
        p += C;
    }
    while p < n && a[p] == b[p] {
        p += 1;
    }
    let (room, ea, eb) = (n - p, a.len(), b.len());
    let mut s = 0;
    while s + C <= room && a[ea - s - C..ea - s] == b[eb - s - C..eb - s] {
        s += C;
    }
    while s < room && a[ea - s - 1] == b[eb - s - 1] {
        s += 1;
    }
    (p, s)
}

impl FieldCache {
    /// The text of a textarea laid out by paragraph.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout(&mut self, ctx: &Context, fonts: &FontCollection, set: &FontSet, node: NodeId, piece: &Piece, para: &TextStyle, w: Widths) -> Arc<TextBlock> {
        if self.map.len() > 16 && !self.map.contains_key(&node) {
            self.map.retain(|n, _| ctx.node(*n).is_some());
        }
        let st = &piece.style;
        let key = (
            crate::frame::font_for(fonts, set, st).0,
            st.font_size.to_bits(),
            st.line_height.to_bits(),
            w.wrap.map_or(u32::MAX, f32::to_bits),
            para.align as u8,
            w.align.map_or(u32::MAX, f32::to_bits),
        );
        let text: &str = &piece.text;
        let gens = self.map.remove(&node).unwrap_or_default();
        if let Some(f) = gens.first().filter(|f| f.key == key && f.text == text) {
            let block = f.block.clone();
            self.map.insert(node, gens);
            return block;
        }
        // the generation that shares the most with the new text
        let old = gens
            .iter()
            .filter(|f| f.key == key)
            .map(|f| (f, common_ends(f.text.as_bytes(), text.as_bytes())))
            .max_by_key(|(_, (p, s))| p + s);
        let lay = |s: &str| {
            let one = [Piece { text: Cow::Borrowed(s), style: piece.style, node }];
            Arc::new(text_layout(fonts, set, &one, &[], para, w))
        };
        let mut parts: Vec<(usize, Arc<TextLayout>)> = Vec::new();
        // paragraphs kept from the old layout after the change: (index, shift)
        let mut tail = None;
        let mut from = 0;
        if let Some((f, (p, s))) = old {
            let paras = &f.block.paragraphs;
            // before the change: the paragraph and its line break are unchanged
            for q in paras.iter().take_while(|q| q.end() < p) {
                parts.push((q.start, q.layout.clone()));
                from = q.end() + 1;
            }
            // after the change: the line break before the paragraph is unchanged
            let cut = f.text.len() - s;
            let first = paras.partition_point(|q| q.start <= cut).max(parts.len());
            if first < paras.len() {
                tail = Some((first, text.len() as isize - f.text.len() as isize));
            }
        }
        let old_paras = old.map_or(&[][..], |(f, _)| &f.block.paragraphs[..]);
        let to = match tail {
            Some((i, shift)) => (old_paras[i].start as isize + shift) as usize - 1,
            None => text.len(),
        };
        let mut at = from;
        let changed: Vec<(usize, &str)> = text[from..to]
            .split('\n')
            .map(|line| {
                at += line.len() + 1;
                (at - line.len() - 1, line)
            })
            .collect();
        parts.extend(lay_all(&changed, &lay));
        if let Some((i, shift)) = tail {
            parts.extend(old_paras[i..].iter().map(|q| ((q.start as isize + shift) as usize, q.layout.clone())));
        }
        let block = Arc::new(TextBlock::new(parts));
        let newest = Field { key, text: text.to_string(), block: block.clone() };
        self.map.insert(node, std::iter::once(newest).chain(gens.into_iter().take(1)).collect());
        block
    }
}

/// Lay out paragraphs given as (start, text). Many of them (a new text, a
/// new width) are shared out over threads.
fn lay_all(paras: &[(usize, &str)], lay: &(dyn Fn(&str) -> Arc<TextLayout> + Sync)) -> Vec<(usize, Arc<TextLayout>)> {
    const CHUNK: usize = 512;
    rf_trace::zone!("textarea.layout");
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(paras.len() / CHUNK);
    if threads <= 1 {
        return paras.iter().map(|&(at, s)| (at, lay(s))).collect();
    }
    std::thread::scope(|scope| {
        let jobs: Vec<_> = paras.chunks(paras.len().div_ceil(threads)).map(|c| scope.spawn(move || c.iter().map(|&(at, s)| (at, lay(s))).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().expect("text layout thread")).collect()
    })
}

/// The scroll offset of a field's text (the scroll offset of the node).
fn scroll_of(scroll: &std::collections::HashMap<NodeId, (f32, f32)>, id: NodeId) -> (f32, f32) {
    scroll.get(&id).copied().unwrap_or((0.0, 0.0))
}

/// Paint the text of a text node whose content box starts at (cx, cy) on
/// screen; for the edited field also the selection, composition and caret.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_text(frame: &FrameState, dl: &mut DisplayList, l: &NodeLayout, edit: Option<EditView>, scroll: &std::collections::HashMap<NodeId, (f32, f32)>, (cx, cy): (f32, f32), op: f32) {
    let op = if l.placeholder { op * 0.45 } else { op };
    let Some(b) = &l.field else {
        if let Some(t) = &l.text {
            paint_glyphs(frame, dl, l, &t.glyphs, (cx, cy), 0, op);
        }
        return;
    };
    let (sx, sy) = scroll_of(scroll, l.id);
    let view = Rect::new(cx, cy, l.content.width, l.content.height);
    // a field's text scrolls inside its content box
    let clip = edit.is_some() || sx != 0.0 || sy != 0.0 || l.style.paint.clip;
    if clip {
        dl.push_clip(view, 0.0);
    }
    let (ox, oy) = (cx - sx, cy - sy);
    let color = l.style.text.color;
    let (top, bottom) = (sy, sy + l.content.height);
    if let Some(e) = edit.filter(|_| !l.placeholder) {
        let (a, z) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
        if a < z {
            // the composition sits at the caret, so the selection end moves with it
            let shift = |i: usize| if i > e.caret { i + e.preedit } else { i };
            let full = sx + l.content.width;
            paint_range(dl, b, (shift(a), shift(z)), (top, bottom), (ox, oy), Some(full), Fill::Solid(with_opacity(color, 0.3 * op)), |r| r);
        }
    }
    for p in b.visible(top, bottom) {
        let lines = &p.layout.lines;
        let i0 = lines.partition_point(|ln| p.top + ln.top + ln.height <= top);
        let i1 = lines.partition_point(|ln| p.top + ln.top < bottom).max(i0);
        if i0 == i1 {
            continue;
        }
        let glyphs = &p.layout.glyphs[lines[i0].glyph_start..lines[i1 - 1].glyph_end];
        paint_glyphs(frame, dl, l, glyphs, (ox, oy + p.top), p.start, op);
    }
    if let Some(e) = edit {
        if e.preedit > 0 {
            // underline the composition (on every line it reaches)
            let fill = Fill::Solid(with_opacity(color, op));
            paint_range(dl, b, (e.caret, e.caret + e.preedit), (top, bottom), (ox, oy), None, fill, |r| Rect::new(r.x, r.y + r.height - 2.0, r.width, 1.0));
        }
        let (x, ct, h) = if l.placeholder { (0.0, 0.0, b.height) } else { b.caret(e.caret + e.preedit) };
        dl.rect(Rect::new((ox + x).round() - 0.5, oy + ct, 1.5, h), 0.0, Fill::Solid(with_opacity(color, op)));
    }
    if clip {
        dl.pop_clip();
    }
}

/// The rectangles of the byte range `a..z`, one per line (only lines in
/// the band `top..bottom`), relative to the top left of the text. With
/// `full`, a selected line break reaches to x = `full`, like the selection
/// in code editors.
pub(crate) fn range_rects(b: &TextBlock, (a, z): (usize, usize), (top, bottom): (f32, f32), full: Option<f32>, mut emit: impl FnMut(Rect)) {
    for (p, ln) in b.lines_in(top, bottom) {
        let (lo, hi) = (a.max(ln.start), z.min(ln.end));
        // a wrapped line ends before its `end` (that offset is on the next line)
        let past_end = z > ln.end && !ln.soft;
        if lo > hi || (lo == hi && !past_end) || (ln.soft && lo >= ln.end) {
            continue;
        }
        let x_at = |i: usize| p.layout.caret(i - p.start).0;
        let x0 = x_at(lo);
        let x1 = match full {
            Some(f) if past_end => f.max(x0 + 4.0),
            // a wrapped line selected to its end: up to its last letter
            _ if ln.soft && hi >= ln.end => ln.width.max(x0),
            _ => x_at(hi),
        };
        if x1 > x0 {
            emit(Rect::new(x0, ln.top, x1 - x0, ln.height));
        }
    }
}

/// Paint the byte range `a..z` line by line (see `range_rects`). `shape`
/// turns a line's piece into the rectangle drawn (an underline for the
/// composition).
#[allow(clippy::too_many_arguments)]
fn paint_range(dl: &mut DisplayList, b: &TextBlock, range: (usize, usize), band: (f32, f32), (ox, oy): (f32, f32), full: Option<f32>, fill: Fill, shape: impl Fn(Rect) -> Rect) {
    range_rects(b, range, band, full, |r| dl.rect(shape(Rect::new(ox + r.x, oy + r.y, r.width, r.height)), 0.0, fill));
}

/// Glyphs at (x, y). Rich text takes each span's current color; `base` is
/// the byte offset of the glyphs' layout in the whole text.
fn paint_glyphs(frame: &FrameState, dl: &mut DisplayList, l: &NodeLayout, glyphs: &[PositionedGlyph], (x, y): (f32, f32), base: usize, op: f32) {
    let glyph = |g: &PositionedGlyph| GlyphInstance { font: g.font, glyph: g.glyph, x: x + g.x, y: y + g.y, size: g.size };
    if l.spans.is_empty() {
        // one style: its current color (no new layout needed when it changes)
        let color = with_opacity(l.style.text.color, op);
        dl.glyphs_with(color, glyphs.iter().map(glyph).collect(), frame.text_render(&l.style.text, color));
        return;
    }
    let color_at = |cluster: usize| {
        let i = l.spans.partition_point(|&(end, _)| end <= base + cluster).min(l.spans.len() - 1);
        frame.layout(l.spans[i].1).map_or(l.style.text.color, |s| s.style.text.color)
    };
    let flush = |dl: &mut DisplayList, color: u32, run: Vec<GlyphInstance>| dl.glyphs_with(color, run, frame.text_render(&l.style.text, color));
    let mut run = Vec::new();
    let mut color = None;
    for g in glyphs {
        let c = with_opacity(color_at(g.cluster), op);
        if color.is_some_and(|x| x != c) {
            flush(dl, color.unwrap(), std::mem::take(&mut run));
        }
        color = Some(c);
        run.push(glyph(g));
    }
    if let Some(c) = color {
        flush(dl, c, run);
    }
}

#[cfg(test)]
mod tests {
    use super::common_ends;

    #[test]
    fn common_ends_do_not_overlap() {
        assert_eq!(common_ends(b"hello", b"hello"), (5, 0));
        assert_eq!(common_ends(b"aa", b"aaa"), (2, 0));
        assert_eq!(common_ends(b"abcd", b"abXcd"), (2, 2));
        assert_eq!(common_ends(b"", b"x"), (0, 0));
    }
}
