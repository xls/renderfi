//! Text fields (`input`, `textarea`): their text, its layout by
//! paragraph, and the painting of every text node, with the selection, IME
//! composition and caret of the field being edited.
//!
//! Each field has a [`Field`]: its text in a [`TextBuffer`] (by paragraph,
//! with styled runs for rich text) and, for a textarea, its layout in a
//! [`TextBlock`]. An edit changes the buffer and notes which paragraphs
//! changed ([`Change`]); the next layout lays out only those and splices
//! them into the block. So typing costs about the size of the change, even
//! in a million lines. Painting draws only the lines in view.
//!
//! The `text` property follows the buffer: at once for an input or a short
//! text, and only when asked (`Ui::get`, `Ui::sync_field_text`, the end of
//! the edit) for a long one, so typing never copies a big text. When the
//! app sets `text`, the buffer takes over the difference.

use crate::frame::{DECORATION_WAVY, Decoration, EditView, FrameState, NodeLayout, Piece, SPAN_BOX, SPAN_END, SPAN_START, Widths, text_layout};
use crate::{FontSet, atoms};
use rf_core::deco::TextShadows;
use rf_core::style::TextStyle;
use rf_core::{Context, NodeId, Value};
use rf_render::{DisplayList, Fill, FillRule, GlyphInstance, Paint, Rect, with_opacity};
use rf_text::{Change, FontCollection, PositionedGlyph, RichText, TextBlock, TextBuffer, TextLayout};
use rf_util::FastMap;
use std::borrow::Cow;
use std::sync::Arc;

/// Texts up to this size (bytes) are written to the `text` property after
/// every edit; longer ones only when asked.
const EAGER_LIMIT: usize = 64 * 1024;

/// The fields by node.
#[derive(Default)]
pub(crate) struct FieldCache {
    map: FastMap<NodeId, Field>,
}

/// What the layout of a textarea depends on besides its text: the font,
/// the text style of the pieces and of the paragraph (without the colours
/// and `visibility`, which only painting reads), and the widths.
type Key = (u32, TextStyle, TextStyle, u32, u32);

pub(crate) struct Field {
    pub doc: TextBuffer,
    /// The `text` property value the buffer was made from or last written
    /// to (None: not set). Another value means the app set the text.
    synced: Option<Arc<str>>,
    /// The buffer has edits the property does not have yet.
    dirty: bool,
    /// Grows when the app sets another text: undo steps no longer fit.
    pub version: u64,
    /// The field takes styles from the keyboard (Ctrl+B) and HTML paste.
    pub rich: bool,
    key: Option<Key>,
    block: Option<Arc<TextBlock>>,
    /// Paragraphs changed since the block was laid out, and by how many edits.
    pending: Option<Change>,
    edits: u32,
    /// Layouts of paragraphs a big edit removed, by their text: undoing
    /// that edit finds them here instead of laying them out again.
    spare: FastMap<String, Arc<TextLayout>>,
}

fn same(a: &Option<Arc<str>>, b: &Option<Arc<str>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn prop_text(ctx: &Context, node: NodeId) -> Option<Arc<str>> {
    match ctx.get_set(node, atoms::TEXT) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Length of the common start and the common end of `a` and `b` (they do
/// not overlap), on character boundaries.
fn common_ends(a: &str, b: &str) -> (usize, usize) {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    // whole chunks first (compared like memcmp), then single bytes
    const C: usize = 64;
    let n = x.len().min(y.len());
    let mut p = 0;
    while p + C <= n && x[p..p + C] == y[p..p + C] {
        p += C;
    }
    while p < n && x[p] == y[p] {
        p += 1;
    }
    while !a.is_char_boundary(p) || !b.is_char_boundary(p) {
        p -= 1;
    }
    let (room, ea, eb) = (n - p, x.len(), y.len());
    let mut s = 0;
    while s + C <= room && x[ea - s - C..ea - s] == y[eb - s - C..eb - s] {
        s += C;
    }
    while s < room && x[ea - s - 1] == y[eb - s - 1] {
        s += 1;
    }
    while !a.is_char_boundary(ea - s) || !b.is_char_boundary(eb - s) {
        s -= 1;
    }
    (p, s)
}

impl Field {
    fn new(prop: Option<Arc<str>>) -> Field {
        let doc = TextBuffer::new(prop.as_deref().unwrap_or(""));
        Field { doc, synced: prop, dirty: false, version: 0, rich: false, key: None, block: None, pending: None, edits: 0, spare: FastMap::default() }
    }

    fn note(&mut self, change: Change) {
        self.pending = Some(self.pending.map_or(change, |p| p.then(change)));
        self.edits += 1;
    }

    /// The app set the property to `prop`: take over the difference (the
    /// styles of the rest stay).
    fn adopt(&mut self, prop: Option<Arc<str>>) {
        let new = prop.as_deref().unwrap_or("");
        let old = self.doc.text();
        let (p, s) = common_ends(&old, new);
        if old.len() != new.len() || p + s < old.len() {
            let change = self.doc.replace(p, old.len() - s, &RichText::plain(&new[p..new.len() - s]));
            self.note(change);
            self.version += 1;
        }
        self.synced = prop;
        self.dirty = false;
    }

    /// Write the buffer to the `text` property.
    fn write(&mut self, ctx: &mut Context, node: NodeId) {
        let _ = ctx.set(node, atoms::TEXT, Value::String(Arc::from(self.doc.text())));
        self.synced = prop_text(ctx, node);
        self.dirty = false;
    }
}

impl FieldCache {
    /// The field of `node`, its buffer in line with the `text` property.
    pub(crate) fn field(&mut self, ctx: &Context, node: NodeId) -> &mut Field {
        if self.map.len() > 16 && !self.map.contains_key(&node) {
            self.map.retain(|n, _| ctx.node(*n).is_some());
        }
        let prop = prop_text(ctx, node);
        let f = self.map.entry(node).or_insert_with(|| Field::new(prop.clone()));
        if !same(&f.synced, &prop) {
            f.adopt(prop);
        }
        f
    }

    /// The field of `node` if its buffer is in line with the property.
    pub(crate) fn synced(&self, ctx: &Context, node: NodeId) -> Option<&Field> {
        self.map.get(&node).filter(|f| same(&f.synced, &prop_text(ctx, node)))
    }

    /// After the buffer of `node` changed by `change`: lay out the changed
    /// paragraphs at the next update, and write the property now when the
    /// text changed and is small (or `eager`).
    pub(crate) fn edited(&mut self, ctx: &mut Context, node: NodeId, change: Change, text_changed: bool, eager: bool) {
        let Some(f) = self.map.get_mut(&node) else { return };
        f.note(change);
        if text_changed {
            if eager || f.doc.len() <= EAGER_LIMIT {
                f.write(ctx, node);
            } else {
                f.dirty = true;
            }
        }
        ctx.mark_layout_dirty(node);
    }

    /// The text of `node` when its buffer is newer than its property (for
    /// `Ui::get`).
    pub(crate) fn newer_text(&self, ctx: &Context, node: NodeId) -> Option<Arc<str>> {
        let f = self.map.get(&node).filter(|f| f.dirty)?;
        same(&f.synced, &prop_text(ctx, node)).then(|| Arc::from(f.doc.text()))
    }

    /// Write the buffer of `node` to its property if it has newer text.
    pub(crate) fn sync(&mut self, ctx: &mut Context, node: NodeId) {
        if let Some(f) = self.map.get_mut(&node).filter(|f| f.dirty) {
            f.write(ctx, node);
        }
    }

    /// Write every buffer with newer text to its property.
    pub(crate) fn sync_all(&mut self, ctx: &mut Context) {
        for (&node, f) in self.map.iter_mut().filter(|(_, f)| f.dirty) {
            f.write(ctx, node);
        }
    }

    /// The buffer of `node`, as it is (for painting).
    fn doc_of(&self, node: NodeId) -> Option<&TextBuffer> {
        self.map.get(&node).map(|f| &f.doc)
    }

    /// The text of a textarea laid out by paragraph, and whether it shows
    /// its placeholder (`piece` holds the placeholder text when `placeholder`
    /// is set). `ime`: a composition at a caret, shown in the layout.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout(
        &mut self,
        ctx: &Context,
        fonts: &FontCollection,
        set: &FontSet,
        node: NodeId,
        piece: &Piece,
        placeholder: bool,
        para: &TextStyle,
        w: Widths,
        ime: Option<(usize, &str)>,
    ) -> (Arc<TextBlock>, bool) {
        let st = &piece.style;
        // (word-break, white-space, text-transform and the other packed
        // bits change the lines too)
        let shape = |t: &TextStyle| TextStyle { color: 0, hidden: false, ..*t };
        let key = (crate::frame::font_for(fonts, set, st).0, shape(st), shape(para), w.wrap.map_or(u32::MAX, f32::to_bits), w.align.map_or(u32::MAX, f32::to_bits));
        // glyph colour 0: the node's colour, read when painting
        let base = TextStyle { color: 0, ..*st };
        let lay = |t: &RichText| lay_rich(fonts, set, node, t, &base, para, w);
        let ime = ime.filter(|i| !i.1.is_empty());
        if placeholder && ime.is_none() && self.field(ctx, node).doc.is_empty() {
            return (Arc::new(TextBlock::single(lay(&RichText::plain(piece.text.as_ref())))), true);
        }
        let f = self.field(ctx, node);
        let removed = f.doc.take_removed();
        let edits = std::mem::take(&mut f.edits);
        match (&mut f.block, f.pending.take()) {
            (Some(block), Some(ch)) if f.key == Some(key) => {
                if edits == 1 && removed.len() == ch.removed {
                    // one big edit: keep what it removes for its undo
                    let old = block.paragraphs_from(ch.first).take(ch.removed).map(|p| p.layout);
                    f.spare = removed.into_iter().zip(old).filter(|(t, _)| t.is_plain()).map(|(t, l)| (t.text, l)).collect();
                }
                let spare = &f.spare;
                let new: Vec<&RichText> = f.doc.paragraphs_from(ch.first).take(ch.inserted).map(|(_, p)| p).collect();
                let layouts = lay_all(&new, &|t: &&RichText| match spare.get(&t.text).filter(|_| t.is_plain()) {
                    Some(l) => l.clone(),
                    None => lay(t),
                });
                Arc::make_mut(block).splice(ch.first..ch.first + ch.removed, layouts);
            }
            (Some(_), None) if f.key == Some(key) => {}
            _ => {
                // all of it: a new field, font or width
                let all: Vec<&RichText> = f.doc.paragraphs_from(0).map(|(_, p)| p).collect();
                f.block = Some(Arc::new(TextBlock::new(lay_all(&all, &|t: &&RichText| lay(t)))));
                f.key = Some(key);
                f.spare.clear();
            }
        }
        let rich = f.doc.is_rich();
        let block = f.block.get_or_insert_default();
        if block.colored != rich {
            Arc::make_mut(block).colored = rich;
        }
        if let Some((caret, pre)) = ime {
            // the composition sits at the caret until the IME commits it; the
            // paragraph is laid out from the buffer again at the next update
            let i = f.doc.paragraph_of(caret);
            if let Some((start, p)) = f.doc.paragraph(i) {
                // (the caret is from before the app set another text: fit it)
                let at = p.text.floor_char_boundary(caret.saturating_sub(start));
                let mut t = p.slice(0, at);
                t.push(pre, &p.attrs_at(at));
                t.push_rich(&p.slice(at, p.len()));
                Arc::make_mut(block).splice(i..i + 1, vec![lay(&t)]);
                f.note(Change { first: i, removed: 1, inserted: 1 });
            }
        }
        (f.block.clone().unwrap(), false)
    }
}

/// Lay out one paragraph: one piece per styled run.
fn lay_rich(fonts: &FontCollection, set: &FontSet, node: NodeId, t: &RichText, base: &TextStyle, para: &TextStyle, w: Widths) -> Arc<TextLayout> {
    let pieces: Vec<Piece> = if t.is_plain() {
        vec![Piece { text: Cow::Borrowed(&t.text), style: *base, node }]
    } else {
        t.spans()
            .map(|(r, a)| Piece {
                text: Cow::Borrowed(&t.text[r]),
                style: TextStyle { weight: if a.bold { base.weight.max(700) } else { base.weight }, italic: base.italic || a.italic, color: a.color.unwrap_or(0), ..*base },
                node,
            })
            .collect()
    };
    Arc::new(text_layout(fonts, set, &pieces, &[], para, w))
}

/// Lay out paragraphs. Many of them (a new text, a new width) are shared
/// out over threads.
fn lay_all<T: Sync>(paras: &[T], lay: &(dyn Fn(&T) -> Arc<TextLayout> + Sync)) -> Vec<Arc<TextLayout>> {
    const CHUNK: usize = 512;
    rf_trace::zone!("textarea.layout");
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(paras.len() / CHUNK);
    if threads <= 1 {
        return paras.iter().map(lay).collect();
    }
    std::thread::scope(|scope| {
        let jobs: Vec<_> = paras.chunks(paras.len().div_ceil(threads)).map(|c| scope.spawn(move || c.iter().map(lay).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().expect("text layout thread")).collect()
    })
}

/// The scroll offset of a field's text (the scroll offset of the node).
fn scroll_of(scroll: &std::collections::HashMap<NodeId, (f32, f32)>, id: NodeId) -> (f32, f32) {
    scroll.get(&id).copied().unwrap_or((0.0, 0.0))
}

/// What is behind selected content: the background of `::selection`, else
/// `color` at 30%.
fn selection_fill_of(own: u32, color: u32, op: f32) -> Fill {
    if own >> 24 != 0 { Fill::Solid(with_opacity(own, op)) } else { Fill::Solid(with_opacity(color, 0.3 * op)) }
}

/// What is behind the selected part of a node with this text style (text
/// nodes, and native widgets that take part in the text selection).
pub(crate) fn selection_fill(text: &rf_core::style::TextStyle, op: f32) -> Fill {
    let own = if text.rare != 0 { text.rare().selection_background } else { 0 };
    selection_fill_of(own, text.color, op)
}

/// Where a text is painted: its content box starts at `at` (the layout's
/// place, without the scrolling) less `off` (the offsets of the scroll
/// containers above).
///
/// The glyph runs are placed from `origin()`: the whole pixels of `at`,
/// less `off`. Each glyph's own place (`rel()` plus its place in the text)
/// does not depend on `off`. So a text that only moved by whole pixels has
/// the very same glyph places, bit for bit, and a kept run of children
/// moved by an offset draws what a new recording draws (`Cmd::Glyphs`).
#[derive(Clone, Copy)]
pub(crate) struct TextAt {
    pub at: (f32, f32),
    pub off: (f32, f32),
}

impl TextAt {
    /// The content box on screen.
    pub fn screen(&self) -> (f32, f32) {
        (self.at.0 - self.off.0, self.at.1 - self.off.1)
    }
    /// The origin of the glyph runs.
    fn origin(&self) -> (f32, f32) {
        (self.at.0.floor() - self.off.0, self.at.1.floor() - self.off.1)
    }
    /// The content box from the origin (less than a pixel).
    fn rel(&self) -> (f32, f32) {
        (self.at.0 - self.at.0.floor(), self.at.1 - self.at.1.floor())
    }
}

/// Paint the text of a text node at `at` (see [`TextAt`]); for the edited
/// field also the selection, composition and caret.
/// `moving`: the text is drawn off the pixel grid (see `FrameState::text_render`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_text(frame: &FrameState, dl: &mut DisplayList, l: &NodeLayout, edit: Option<EditView>, scroll: &std::collections::HashMap<NodeId, (f32, f32)>, at: TextAt, op: f32, moving: bool) {
    let (cx, cy) = at.screen();
    let (origin, (rx, ry)) = (at.origin(), at.rel());
    // the placeholder: in its own look (::placeholder, placeholder.rs)
    let look = l.placeholder_look();
    // (its background is not faded: only a text with no color of its own is)
    let bg_op = look.map_or(op, |ph| op * ph.opacity);
    let op = look.map_or(op, |ph| ph.opacity(op));
    // what is behind selected text (::selection), else the text color at 30%
    let rare = if l.style.text.rare != 0 { l.style.text.rare() } else { Default::default() };
    let selection = |color: u32| selection_fill_of(rare.selection_background, color, op);
    // the color of selected text (::selection { color }), when it has one
    let selected_color = (rare.selection_color >> 24 != 0).then(|| with_opacity(rare.selection_color, op));
    let render = |color: u32| frame.text_render(&l.style.text, color, moving);
    // the selected parts, to draw their text again in `selected_color`
    let mut sel_rects = Vec::new();
    let Some(b) = &l.field else {
        if let Some(t) = &l.text {
            // the backgrounds of ::first-line and ::first-letter
            if let Some(f) = l.first() {
                for &(a, z, color) in &f.fills {
                    let fill = Fill::Solid(with_opacity(color, op));
                    for (i, ln) in t.lines.iter().enumerate().filter(|(_, ln)| a < ln.end && z > ln.start) {
                        t.line_range(i, a.max(ln.start), z.min(ln.end), &mut |x0, x1| dl.rect(Rect::new(cx + x0, cy + ln.top, x1 - x0, ln.height), 0.0, fill));
                    }
                }
            }
            // selected plain text (select.rs): behind the glyphs, like a field's selection
            if !frame.selected.is_empty()
                && let Some(&(a, z)) = frame.selected.get(&l.id)
            {
                let fill = selection(l.style.text.color);
                for (i, ln) in t.lines.iter().enumerate().filter(|(_, ln)| a < ln.end.max(ln.start + 1) && z > ln.start) {
                    t.line_range(i, a.max(ln.start), z.min(ln.end), &mut |x0, x1| {
                        let r = Rect::new(cx + x0, cy + ln.top, x1 - x0, ln.height);
                        dl.rect(r, 0.0, fill);
                        if selected_color.is_some() {
                            sel_rects.push(r);
                        }
                    });
                }
            }
            if let Some(lines) = &l.decorations {
                paint_span_boxes(frame, dl, lines, (cx, cy), op);
            }
            paint_glyphs(frame, dl, l, &t.glyphs, origin, (rx, ry), 0, false, op, moving);
            if let Some(c) = selected_color {
                let all: Vec<GlyphInstance> = t.glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: rx + g.x, y: ry + g.y, size: g.size }).collect();
                paint_in(dl, &sel_rects, c, origin, &all, render(c));
            }
            if let Some(lines) = &l.decorations {
                paint_decorations(frame, dl, l, lines, (cx, cy), op);
            }
            // the caret of editable content (rich/)
            if let Some((_, at, upstream)) = frame.rich_caret.filter(|c| c.0 == l.id) {
                let caret = rare.caret(l.style.text.color);
                if caret >> 24 != 0 {
                    let (x, ct, h) = TextBlock::single(t.clone()).caret_at(at, upstream);
                    dl.rect(Rect::new((cx + x).round() - 0.5, cy + ct, 1.5, h), 0.0, Fill::Solid(with_opacity(caret, op)));
                }
            }
        }
        return;
    };
    let (sx, sy) = scroll_of(scroll, l.id);
    // (an input, which has both `text` and `field`, cuts its line at the
    // padding box above and below, like browsers: the line is in the
    // middle of a content box that may be lower than it)
    let input = l.text.is_some();
    let view = if input {
        let b = &l.style.layout.border;
        let top = cy - (l.content.y - l.rect.y - b.top);
        Rect::new(cx, top, l.content.width, (l.rect.height - b.top - b.bottom).max(0.0))
    } else {
        Rect::new(cx, cy, l.content.width, l.content.height)
    };
    // a field's text scrolls inside its content box; an input always cuts
    // its line (browsers give `<input>` `overflow: clip`)
    let clip = input || edit.is_some() || sx != 0.0 || sy != 0.0 || l.style.paint.clip;
    if clip {
        dl.push_clip(view, 0.0);
    }
    let (ox, oy) = (cx - sx, cy - sy);
    // (the glyphs: from the origin)
    let (gx, gy) = (rx - sx, ry - sy);
    let color = l.style.text.color;
    let (top, bottom) = (sy, sy + l.content.height);
    if let Some(e) = edit.filter(|_| !l.placeholder) {
        let (a, z) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
        if a < z {
            // the composition sits at the caret, so the selection end moves with it
            let shift = |i: usize| if i > e.caret { i + e.preedit } else { i };
            let full = sx + l.content.width;
            paint_range(dl, b, (shift(a), shift(z)), (top, bottom), (ox, oy), Some(full), selection(color), |r| r);
            if selected_color.is_some() {
                range_rects(b, (shift(a), shift(z)), (top, bottom), None, |r| sel_rects.push(Rect::new(ox + r.x, oy + r.y, r.width, r.height)));
            }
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
        if let Some(ph) = &look {
            // its background: behind its lines, as wide as the field (the
            // placeholder of the web is a block)
            if ph.background >> 24 != 0 {
                let fill = Fill::Solid(with_opacity(ph.background, bg_op));
                for ln in &lines[i0..i1] {
                    dl.rect(Rect::new(view.x, oy + p.top + ln.top, view.width.max(b.width), ln.height), 0.0, fill);
                }
            }
            let all: Vec<GlyphInstance> = glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: gx + g.x, y: gy + p.top + g.y, size: g.size }).collect();
            // (text-shadow: the last one at the bottom)
            if !ph.text.shadows.is_none() {
                for sh in ph.text.shadows.visible().iter().rev() {
                    let color = with_opacity(sh.color, op);
                    dl.text_shadow(color, origin, &all, frame.text_render(&ph.text, color, moving), sh.dx, sh.dy, sh.blur);
                }
            }
            let color = with_opacity(ph.text.color, op);
            dl.glyphs_at(color, origin, all, frame.text_render(&ph.text, color, moving));
            continue;
        }
        paint_glyphs(frame, dl, l, glyphs, origin, (gx, gy + p.top), p.start, b.colored, op, moving);
        if let Some(c) = selected_color.filter(|_| !sel_rects.is_empty()) {
            let all: Vec<GlyphInstance> = glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: gx + g.x, y: gy + p.top + g.y, size: g.size }).collect();
            paint_in(dl, &sel_rects, c, origin, &all, render(c));
        }
    }
    if b.colored && !l.placeholder
        && let Some(doc) = frame.fields.doc_of(l.id)
    {
        paint_underlines(dl, b, doc, (top, bottom), (ox, oy), color, op);
    }
    // the text-decoration of the placeholder
    if look.is_some()
        && let Some(lines) = &l.decorations
    {
        paint_decorations(frame, dl, l, lines, (ox, oy), op);
    }
    if let Some(e) = edit {
        if e.preedit > 0 {
            // underline the composition (on every line it reaches)
            let fill = Fill::Solid(with_opacity(color, op));
            paint_range(dl, b, (e.caret, e.caret + e.preedit), (top, bottom), (ox, oy), None, fill, |r| Rect::new(r.x, r.y + r.height - 2.0, r.width, 1.0));
        }
        // caret-color: its own color, or the text color; transparent hides it
        let caret = rare.caret(color);
        if caret >> 24 != 0 && e.caret_shown {
            let (x, ct, h) = if l.placeholder { (0.0, 0.0, b.height) } else { b.caret_at(e.caret + e.preedit, e.upstream && e.preedit == 0) };
            dl.rect(Rect::new((ox + x).round() - 0.5, oy + ct, 1.5, h), 0.0, Fill::Solid(with_opacity(caret, op)));
        }
    }
    if clip {
        dl.pop_clip();
    }
}

/// Draw `glyphs` (placed from `origin`) in `color` inside each of `rects`
/// only: the selected text in the color of `::selection`, over the text
/// drawn before.
fn paint_in(dl: &mut DisplayList, rects: &[Rect], color: u32, origin: (f32, f32), glyphs: &[GlyphInstance], render: rf_render::TextRender) {
    for r in rects {
        dl.push_clip(*r, 0.0);
        dl.glyphs_at(color, origin, glyphs.to_vec(), render);
        dl.pop_clip();
    }
}

/// The rectangles of the byte range `a..z` (only lines in the band
/// `top..bottom`), relative to the top left of the text: one per line, or
/// one per piece of a line where text of both directions is selected
/// (`TextLayout::line_range`). With `full`, a selected line break reaches
/// to x = `full`, like the selection in code editors (in a right-to-left
/// paragraph: to the left edge).
pub(crate) fn range_rects(b: &TextBlock, (a, z): (usize, usize), (top, bottom): (f32, f32), full: Option<f32>, mut emit: impl FnMut(Rect)) {
    for (p, ln) in b.lines_in(top, bottom) {
        // a wrapped line ends before its `end` (that offset is on the next line)
        let past_end = z > ln.end && !ln.soft;
        if a > ln.end || z < ln.start || (a >= ln.end && !past_end) {
            continue;
        }
        // the line break: from the end of the text to the edge
        let mut tail = None;
        if let Some(f) = full.filter(|_| past_end) {
            let end = p.layout.caret(ln.end - p.start).0;
            tail = Some(if ln.rtl { (end.min(0.0) - 4.0, end) } else { (end, f.max(end + 4.0)) });
        }
        p.layout.line_range(ln.index, a.saturating_sub(p.start), z.saturating_sub(p.start), &mut |x0, x1| {
            // the piece that ends the line goes on over the line break
            let (x0, x1) = match tail {
                Some((t0, t1)) if x1 == t0 || x0 == t1 => {
                    tail = None;
                    (x0.min(t0), x1.max(t1))
                }
                _ => (x0, x1),
            };
            emit(Rect::new(x0, ln.top, x1 - x0, ln.height));
        });
        if let Some((t0, t1)) = tail {
            emit(Rect::new(t0, ln.top, t1 - t0, ln.height));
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

/// Draw the boxes of the spans of a text node whose text starts at (x, y):
/// the background, then the border. A piece with both ends has the
/// span's radius; a piece cut at a line end has square corners.
fn paint_span_boxes(frame: &FrameState, dl: &mut DisplayList, lines: &[Decoration], (x, y): (f32, f32), op: f32) {
    for d in lines.iter().filter(|d| d.style & SPAN_BOX != 0) {
        let Some(s) = frame.layout(d.node).map(|s| &s.style) else { continue };
        let r = Rect::new(x + d.rect.x, y + d.rect.y, d.rect.width, d.rect.height);
        let whole = d.style & (SPAN_START | SPAN_END) == SPAN_START | SPAN_END;
        let radius = if whole { s.paint.border_radius.min(r.height * 0.5).min(r.width * 0.5) } else { 0.0 };
        if s.paint.background >> 24 != 0 {
            dl.rect(r, radius, Fill::Solid(with_opacity(s.paint.background, op)));
        }
        let sides = s.paint.border_sides();
        let b = s.layout.border;
        if b.top + b.right + b.bottom + b.left <= 0.0 {
            continue;
        }
        let color = |i: usize| Fill::Solid(with_opacity(sides[i].1, op));
        if whole && radius > 0.0 && b.top == b.right && b.top == b.bottom && b.top == b.left && sides.iter().all(|s| s.1 == sides[0].1) {
            dl.border(r, radius, b.top, with_opacity(sides[0].1, op));
            continue;
        }
        if b.top > 0.0 {
            dl.rect(Rect::new(r.x, r.y, r.width, b.top), 0.0, color(0));
        }
        if b.bottom > 0.0 {
            dl.rect(Rect::new(r.x, r.y + r.height - b.bottom, r.width, b.bottom), 0.0, color(2));
        }
        if b.left > 0.0 && d.style & SPAN_START != 0 {
            dl.rect(Rect::new(r.x, r.y, b.left, r.height), 0.0, color(3));
        }
        if b.right > 0.0 && d.style & SPAN_END != 0 {
            dl.rect(Rect::new(r.x + r.width - b.right, r.y, b.right, r.height), 0.0, color(1));
        }
    }
}

/// Draw the lines of `text-decoration` of a text node whose text starts at
/// (x, y). The color is read now: the line's own, else the text color of
/// the node or span it belongs to.
fn paint_decorations(frame: &FrameState, dl: &mut DisplayList, l: &NodeLayout, lines: &[Decoration], (x, y): (f32, f32), op: f32) {
    for d in lines.iter().filter(|d| d.style & SPAN_BOX == 0) {
        let st = if d.node == l.id { &l.style.text } else { frame.layout(d.node).map_or(&l.style.text, |s| &s.style.text) };
        let own = st.rare().decoration_color;
        let color = if d.color != 0 { d.color } else if own >> 24 != 0 { own } else { st.color };
        let fill = Fill::Solid(with_opacity(color, op));
        let r = Rect::new(x + d.rect.x, y + d.rect.y, d.rect.width, d.rect.height);
        match d.style {
            // double: two lines with a gap of one line
            1 => {
                dl.rect(r, 0.0, fill);
                dl.rect(Rect::new(r.x, r.y + 2.0 * r.height, r.width, r.height), 0.0, fill);
            }
            // dotted: round dots as wide as the line, one dot apart; dashed:
            // dashes of 3 times the thickness, 2 apart. The pattern starts at
            // the left of the text (d.rect is from there), so the pieces of
            // a line join; it is cut at the ends of the piece.
            2 | 3 => {
                let h = r.height;
                let (on, step, radius) = if d.style == 2 { (h, 2.0 * h, h * 0.5) } else { (3.0 * h, 5.0 * h, 0.0) };
                let end = r.x + r.width;
                let mut at = x + (d.rect.x / step).floor() * step;
                while at < end {
                    let (a, z) = (at.max(r.x), (at + on).min(end));
                    // a dot is drawn whole or not at all
                    if z > a && (radius == 0.0 || z - a >= on * 0.999) {
                        dl.rect(Rect::new(a, r.y, z - a, h), radius, fill);
                    }
                    at += step;
                }
            }
            // wavy: the band made with the layout
            DECORATION_WAVY => {
                if let Some(wave) = &d.wave {
                    let paint = Paint::Solid(with_opacity(color, op));
                    dl.path(wave.clone(), [1.0, 0.0, 0.0, 1.0, x, y], Some((paint, FillRule::NonZero)), None);
                }
            }
            _ => dl.rect(r, 0.0, fill),
        }
    }
}

/// Underline the underlined and linked runs of a rich field in the band
/// `top..bottom`.
fn paint_underlines(dl: &mut DisplayList, b: &TextBlock, doc: &TextBuffer, band: (f32, f32), (ox, oy): (f32, f32), color: u32, op: f32) {
    for p in b.visible(band.0, band.1) {
        let Some((start, para)) = doc.paragraph(p.index) else { continue };
        for (r, a) in para.spans().filter(|(_, a)| a.underline || a.link.is_some()) {
            let fill = Fill::Solid(with_opacity(a.color.unwrap_or(color), op));
            paint_range(dl, b, (start + r.start, start + r.end), band, (ox, oy), None, fill, |r| Rect::new(r.x, r.y + (r.height * 0.86).round(), r.width, 1.0));
        }
    }
}

/// Glyphs at (x, y) from `origin` (see [`TextAt`]). Rich text takes each
/// span's current color; `base` is the byte offset of the glyphs' layout
/// in the whole text. With `colored` the glyphs carry their colours (0:
/// the node's colour). The glyphs of a span with `visibility: hidden` are
/// not drawn.
#[allow(clippy::too_many_arguments)]
fn paint_glyphs(frame: &FrameState, dl: &mut DisplayList, l: &NodeLayout, glyphs: &[PositionedGlyph], origin: (f32, f32), (x, y): (f32, f32), base: usize, colored: bool, op: f32, moving: bool) {
    let glyph = |g: &PositionedGlyph| GlyphInstance { font: g.font, glyph: g.glyph, x: x + g.x, y: y + g.y, size: g.size };
    // the style of the span a glyph is in (None: the node's own)
    let span_of = |g: &PositionedGlyph| {
        let spans = l.spans();
        let i = spans.partition_point(|&(end, _)| end <= base + g.cluster).min(spans.len() - 1);
        frame.layout(spans[i].1).map(|s| &s.style)
    };
    let shown = |g: &&PositionedGlyph| colored || l.spans().is_empty() || span_of(g).is_none_or(|s| !s.text.hidden);
    // ::first-line and ::first-letter: their glyphs have their own colors
    // (and the first line maybe its own shadows)
    let first = l.first().filter(|_| !colored);
    let in_first = |g: &PositionedGlyph| first.is_some_and(|f| base + g.cluster < f.end);
    // text-shadow: under the text, the last one at the bottom (nearly no text has one)
    let first_shadows = first.and_then(|f| f.shadows);
    for (shadows, part) in [(l.style.text.shadows, false), (first_shadows.unwrap_or(TextShadows::NONE), true)] {
        if shadows.is_none() {
            continue;
        }
        // (with shadows of its own, the first line has no others)
        let all: Vec<GlyphInstance> = glyphs.iter().filter(shown).filter(|g| first_shadows.is_none() || in_first(g) == part).map(glyph).collect();
        for s in shadows.visible().iter().rev() {
            let color = with_opacity(s.color, op);
            dl.text_shadow(color, origin, &all, frame.text_render(&l.style.text, color, moving), s.dx, s.dy, s.blur);
        }
    }
    if l.spans().is_empty() && !colored && first.is_none() {
        // one style: its current color (no new layout needed when it changes)
        let color = with_opacity(l.style.text.color, op);
        let mut run = frame.spare_glyphs();
        run.extend(glyphs.iter().map(glyph));
        dl.glyphs_at(color, origin, run, frame.text_render(&l.style.text, color, moving));
        return;
    }
    let color_at = |g: &PositionedGlyph| {
        if colored {
            return if g.color == 0 { l.style.text.color } else { g.color };
        }
        if let Some(f) = first.filter(|_| in_first(g)) {
            return f.color_at(base + g.cluster);
        }
        if l.spans().is_empty() {
            return l.style.text.color;
        }
        span_of(g).map_or(l.style.text.color, |s| s.text.color)
    };
    let flush = |dl: &mut DisplayList, color: u32, run: Vec<GlyphInstance>| dl.glyphs_at(color, origin, run, frame.text_render(&l.style.text, color, moving));
    let mut run = Vec::new();
    let mut color = None;
    for g in glyphs.iter().filter(shown) {
        let c = with_opacity(color_at(g), op);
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
        assert_eq!(common_ends("hello", "hello"), (5, 0));
        assert_eq!(common_ends("aa", "aaa"), (2, 0));
        assert_eq!(common_ends("abcd", "abXcd"), (2, 2));
        assert_eq!(common_ends("", "x"), (0, 0));
        // never inside a character: é and è share their first byte
        assert_eq!(common_ends("aé", "aè"), (1, 0));
    }
}
