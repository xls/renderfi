//! Multi-column layout (CSS Multi-column Layout Level 1, in part): a block
//! container with `column-count` or `column-width`.
//!
//! The children are laid out at the column width and then put into the
//! columns one after the other. A column break comes between two children,
//! or between two lines of a text leaf ([`LayoutTree::line_bottoms`]): a
//! long paragraph flows from column to column. Other boxes stay whole, as
//! does a leaf with `break-inside: avoid`.
//!
//! - A leaf breaks with at least two lines on each side (the CSS default
//!   of `orphans` and `widows`), unless it starts at the top of a column
//!   and does not fit: then at least one line stays. Its rect is its first
//!   piece; the others are [`Fragment`]s. A piece after the first starts
//!   at its line, without the padding and border at the top.
//! - The columns of a row are balanced: the row gets the smallest height
//!   that fits the children into the column count. With `column-fill:
//!   auto` and a set height the columns are filled to that height, one
//!   after the other.
//! - With a set height (or max-height) no column is taller than it; the
//!   columns that do not fit go on to the right (the left with
//!   `direction: rtl`) and overflow the box.
//! - A child with `column-span: all` takes the whole width; the children
//!   before it and after it are rows of columns of their own.
//! - The box starts a new block formatting context. Inside a column the
//!   margins between two children collapse; the margin at the top and at
//!   the bottom of a column is left out, so column tops line up.

use super::*;

/// The fewest lines of a leaf on each side of a break (CSS `orphans` and
/// `widows`, at their initial value).
const KEEP: usize = 2;

/// One in-flow child, measured.
struct Piece<N> {
    node: N,
    /// The inputs it was measured with (the layout pass uses the same).
    inp: Inputs,
    height: f32,
    margin_top: f32,
    margin_bottom: f32,
    /// Left edge from the left of its column (or of the content box), and
    /// the space after its right edge.
    left: f32,
    right: f32,
    span: bool,
    /// A column starts before it (`break-before: column`, or
    /// `break-after: column` on the piece before).
    force: bool,
    /// No break before it when the piece before can go with it
    /// (`break-before: avoid`, or `break-after: avoid` on the piece before).
    keep: bool,
    /// A leaf that may break between lines: the bottom of each line, from
    /// the top of its border box. Empty: it stays whole.
    lines: Vec<f32>,
    /// Where it goes: the column, and the top from the top of its row.
    column: usize,
    y: f32,
    /// The pieces after the first when it is broken: (column, top, first line).
    rest: Vec<(usize, f32, usize)>,
}

impl<N> Piece<N> {
    /// The top of line `line` from the top of the border box (0 for the
    /// first: the piece then starts with the padding and border).
    fn line_top(&self, line: usize) -> f32 {
        if line == 0 { 0.0 } else { self.lines[line - 1] }
    }

    /// The height of the part from line `from` to the end.
    fn tail(&self, from: usize) -> f32 {
        self.height - self.line_top(from)
    }

    /// Where the part that starts at line `from` breaks when only `room`
    /// px are left in the column: the first line of the next part. `top`:
    /// the part is at the top of its column (a line must stay).
    fn break_at(&self, from: usize, room: f32, top: bool) -> Option<usize> {
        let n = self.lines.len();
        let base = self.line_top(from);
        // the lines that fit
        let fit = self.lines[from..].partition_point(|&b| b - base <= room + EPS) + from;
        let k = fit.min(n.saturating_sub(KEEP));
        if k >= from + KEEP && k < n {
            Some(k)
        } else if top && fit > from && fit < n {
            Some(fit)
        } else if top && fit == from && from + 1 < n {
            // not even one line fits: one stays and sticks out
            Some(from + 1)
        } else {
            None
        }
    }
}

/// Put `run` into columns no taller than `limit` (a column always takes
/// its first piece). Sets `column`, `y` and `rest`. Returns the number of
/// columns, the tallest column, and the smallest height above `limit`
/// that would let one more piece or line stay in its column.
fn fill<N>(run: &mut [Piece<N>], limit: f32) -> (usize, f32, f32) {
    let (mut column, mut y, mut tallest, mut next) = (0, 0.0f32, 0.0f32, f32::INFINITY);
    let mut before: Option<f32> = None; // the bottom margin of the piece above, in this column
    for i in 0..run.len() {
        let (done, rest) = run.split_at_mut(i);
        let p = &mut rest[0];
        p.rest.clear();
        // a forced break: a new column
        if p.force && before.is_some() {
            (column, before) = (column + 1, None);
        }
        let mut top = match before {
            Some(b) => y + Collapse::of(b).join(Collapse::of(p.margin_top)).value(),
            None => 0.0,
        };
        let mut at_top = before.is_none();
        let mut from = 0; // the first line of the part being placed
        loop {
            let h = p.tail(from);
            if top + h <= limit + EPS {
                break;
            }
            if !p.lines.is_empty()
                && let Some(k) = p.break_at(from, limit - top, at_top)
            {
                // the lines before `k` stay; one more would need this height
                next = next.min(top + p.lines[k] - p.line_top(from));
                tallest = tallest.max(top + p.lines[k - 1] - p.line_top(from));
                if from == 0 {
                    (p.column, p.y) = (column, top);
                } else {
                    p.rest.push((column, top, from));
                }
                (column, top, from, at_top) = (column + 1, 0.0, k, true);
                continue;
            }
            if at_top {
                break; // it sticks out of this column
            }
            // (it would stay with room for its first lines, or else for all of it)
            let first = if p.lines.is_empty() { h } else { p.lines[(from + KEEP).min(p.lines.len()) - 1] - p.line_top(from) };
            next = next.min(top + if top + first > limit + EPS { first } else { h });
            (column, top, at_top) = (column + 1, 0.0, true);
            // `break-before: avoid`: the whole piece before goes with it
            if p.keep
                && from == 0
                && let Some(q) = done.last_mut()
                && q.rest.is_empty()
                && q.column + 1 == column
                && q.y > 0.0
            {
                (q.column, q.y) = (column, 0.0);
                top = q.height + Collapse::of(q.margin_bottom).join(Collapse::of(p.margin_top)).value();
                at_top = false;
            }
        }
        if from == 0 {
            (p.column, p.y) = (column, top);
        } else {
            p.rest.push((column, top, from));
        }
        y = top + p.tail(from);
        tallest = tallest.max(y);
        before = Some(p.margin_bottom);
    }
    (column + 1, tallest, next)
}

/// Put `run` into `n` columns no taller than `cap`, as short as they can
/// be (`column-fill: balance`). Leaves `run` filled that way and returns
/// the tallest column.
///
/// A taller limit never needs more columns, so the least height is found
/// by bisection between a limit that is too small (`lo`) and the height of
/// a fill that fits (`hi`). A try that does not fit moves `lo` up to the
/// next height at which more stays in a column; one that fits moves `hi`
/// down to the tallest column it made. Both are then heights the content
/// can have, and the search ends on the least of them: the answer depends
/// on the content only, not on where the search started (a small change of
/// the content gives a small change of the columns).
fn balance<N>(run: &mut [Piece<N>], n: usize, cap: f32) -> f32 {
    // all in one column fits
    let (_, stack, _) = fill(run, f32::INFINITY);
    let (mut best, mut hi) = (f32::INFINITY, stack);
    if cap < stack {
        let (used, tallest, _) = fill(run, cap);
        if used > n {
            // too much for the height: the columns overflow (`run` is filled so)
            return tallest;
        }
        (best, hi) = (cap, tallest);
    }
    // no column is shorter than an even share of the pieces, nor than a
    // piece that stays whole (or the first lines of one that breaks)
    let least = |p: &Piece<N>| if p.lines.is_empty() { p.height } else { p.lines[KEEP.min(p.lines.len()) - 1] };
    let share = run.iter().map(|p| p.height).sum::<f32>() / n as f32;
    let mut lo = run.iter().map(least).fold(share, f32::max);
    // (about 12 halvings for a box of some thousand px, then a few steps
    // of less than half a pixel)
    for _ in 0..64 {
        if lo >= hi {
            break;
        }
        let try_at = if hi - lo > 0.5 { lo + (hi - lo) / 2.0 } else { lo };
        let (used, tallest, next) = fill(run, try_at);
        if used <= n {
            (best, hi) = (try_at, tallest);
        } else {
            lo = next.max(try_at + EPS);
        }
    }
    fill(run, best).1
}

impl<'t, T: LayoutTree> Ctx<'t, T> {
    pub(super) fn multicol(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        let f = self.frame(node, style, &inp);
        if let Some(out) = f.early(&inp) {
            return out;
        }
        let bx = &f.bx;
        let mut kids = Vec::with_capacity(self.tree.child_count(node));
        let (abs, hidden) = self.split(node, |c, _| kids.push(c));
        let gap = san(style.gap.width).max(0.0);

        // --- Content width: given, or the columns side by side -----------------
        let inner_w = match f.inner.width {
            Some(w) => w,
            None => {
                let n = style.columns.count.max(1) as f32;
                let mut side_by_side = |mode: AvailableSpace| {
                    let one = self.block_intrinsic(&kids, mode);
                    // (a column width is a wish: content narrower than it still gets it)
                    let one = if mode == MinContent { one } else { one.max(san(style.columns.width)) };
                    n * one + (n - 1.0) * gap
                };
                let w = match f.avail.width {
                    Definite(a) => {
                        let max = side_by_side(MaxContent);
                        if max <= a { max } else { side_by_side(MinContent).max(a) }
                    }
                    a => side_by_side(a),
                };
                clamp(w, f.min_inner.width, f.max_inner.width)
            }
        };
        let (n, col_w) = style.columns.resolve(inner_w, gap);

        // --- Measure every child at the width of its place ----------------------
        let mut pieces: Vec<Piece<T::NodeId>> = Vec::with_capacity(kids.len());
        for (i, &c) in kids.iter().enumerate() {
            let cs = self.tree.style(c);
            let span = cs.column_span;
            let cb = Size { width: Some(if span { inner_w } else { col_w }), height: f.pct.height };
            let (m, width, extra_l, extra_r) = self.block_slot(c, cs, cb, style.rtl);
            let (left, right) = (m.v.left + extra_l, m.v.right + extra_r);
            let known = Size { width: Some(width), height: None };
            let avail = Size { width: Definite(width), height: MaxContent };
            let child = Inputs { baseline: inp.baseline && i == 0, ..Inputs::measure(known, cb, avail) };
            let out = self.compute(c, child);
            let lines = if span || cs.break_avoid || self.tree.child_count(c) != 0 { Vec::new() } else { self.lines(c, cs, cb.width, width, out.size.height) };
            let after = pieces.last().map_or(Break::Auto, |p: &Piece<T::NodeId>| self.tree.style(p.node).break_after);
            let force = cs.break_before == Break::Column || after == Break::Column;
            let keep = !force && (cs.break_before == Break::Avoid || after == Break::Avoid);
            pieces.push(Piece { node: c, inp: child, height: out.size.height, margin_top: m.v.top, margin_bottom: m.v.bottom, left, right, span, force, keep, lines, column: 0, y: 0.0, rest: Vec::new() });
        }

        // --- Rows: a run of children in columns, or one spanning child ----------
        let top = bx.top();
        // no column is taller than a set height
        let max_h = f.inner.height.or(f.max_inner.height);
        let mut y = top;
        let mut ext = Extent::new(bx);
        let mut baseline = None;
        let mut i = 0;
        while i < pieces.len() {
            if pieces[i].span {
                let p = &pieces[i];
                let (px, py) = (bx.left() + p.left, y + p.margin_top);
                y = py + p.height + p.margin_bottom;
                self.put(p, px, py, inp.mode, i == 0, &mut baseline, &mut ext, None);
                if inp.mode == Mode::Layout {
                    self.frags.push((p.node, Vec::new()));
                }
                i += 1;
                continue;
            }
            let end = pieces[i..].iter().position(|p| p.span).map_or(pieces.len(), |k| i + k);
            let run = &mut pieces[i..end];
            let room = max_h.map(|h| (h - (y - top)).max(0.0));
            let row_h = if style.columns.fill_auto {
                // filled one after the other (to no end without a height)
                fill(run, room.unwrap_or(f32::INFINITY)).1
            } else {
                balance(run, n, room.unwrap_or(f32::INFINITY))
            };
            let x_at = |p: &Piece<T::NodeId>, column: usize| {
                let x = column as f32 * (col_w + gap);
                bx.left() + p.left + if style.rtl { inner_w - col_w - x } else { x }
            };
            for (k, p) in run.iter().enumerate() {
                let (x0, y0) = (x_at(p, p.column), y + p.y);
                // the pieces after the first of a broken leaf
                let mut frags = Vec::new();
                for (j, &(column, top, line)) in p.rest.iter().enumerate() {
                    let end = p.rest.get(j + 1).map_or(p.height, |r| p.line_top(r.2));
                    let (fx, fy, height) = (x_at(p, column), y + top, end - p.line_top(line));
                    frags.push(Fragment { line: line as u32, dx: fx - x0, dy: fy - y0 - p.line_top(line), height });
                    if inp.mode == Mode::Layout {
                        ext.add(fx, fy, Size { width: p.inp.known.width.unwrap_or(0.0), height }, p.right, 0.0);
                    }
                }
                let cut = p.rest.first().map(|r| p.line_top(r.2));
                self.put(p, x0, y0, inp.mode, i + k == 0, &mut baseline, &mut ext, cut);
                if inp.mode == Mode::Layout {
                    self.frags.push((p.node, frags));
                }
            }
            y += row_h;
            i = end;
        }

        // --- Our own size ----------------------------------------------------------
        let auto_h = clamp(y - top + bx.pb.height, f.s.min.height, f.s.max.height).max(bx.pb.height);
        let mut out = Output::sized(Size { width: f.s.size.width.unwrap_or(inner_w + bx.pb.width), height: f.s.size.height.unwrap_or(auto_h) });
        if inp.baseline {
            out.baseline = baseline.unwrap_or(out.size.height);
        }
        if inp.mode == Mode::Layout {
            // (a child that left the flow is no longer broken)
            self.frags.extend(abs.iter().chain(&hidden).map(|&c| (c, Vec::new())));
            out.content = self.finish(ext, abs, hidden, out.size, bx, None);
        }
        out
    }

    /// The line bottoms of a leaf child that is `width` px wide (its
    /// border box), from the top of its border box, when it may break
    /// between them: it has lines, and its height is theirs.
    fn lines(&self, c: T::NodeId, cs: &Style, cb_width: Option<f32>, width: f32, height: f32) -> Vec<f32> {
        let b = box_edges(cs, cb_width);
        let Some(mut lines) = self.tree.line_bottoms(c, (width - b.pb.width).max(0.0)) else { return Vec::new() };
        let last = lines.last().copied().unwrap_or(0.0);
        // (a height of its own, or one from min-height or an aspect ratio: it stays whole)
        if lines.len() < 2 || (b.pb.height + last - height).abs() > 1.0 || lines.iter().any(|v| !v.is_finite()) {
            return Vec::new();
        }
        lines.iter_mut().for_each(|v| *v += b.top());
        lines
    }

    /// Give a measured piece its place (in layout mode), and note the
    /// baseline of the first one. `cut`: the piece is broken, and its
    /// first part is this tall.
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, p: &Piece<T::NodeId>, x: f32, y: f32, mode: Mode, first: bool, baseline: &mut Option<f32>, ext: &mut Extent, cut: Option<f32>) {
        if mode != Mode::Layout && !(first && p.inp.baseline) {
            return;
        }
        let mut out = self.compute(p.node, Inputs { mode, ..p.inp });
        if first && p.inp.baseline {
            *baseline = Some(y + out.baseline);
        }
        if mode == Mode::Layout {
            if let Some(h) = cut {
                let top = san(self.tree.style(p.node).border.top).max(0.0);
                out.size.height = h;
                out.content.height = (h - top).max(0.0);
            }
            self.place(p.node, x, y, out, (p.right, 0.0), ext);
        }
    }
}
