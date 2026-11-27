//! Multi-column layout (CSS Multi-column Layout Level 1, in part): a block
//! container with `column-count` or `column-width`.
//!
//! The children are laid out at the column width and then put into the
//! columns one after the other, as whole boxes: a column break comes only
//! between two children (as if every child had `break-inside: avoid`). A
//! run of paragraphs flows from column to column; one long box does not.
//!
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
    /// Where it goes: the column, and the top from the top of its row.
    column: usize,
    y: f32,
}

/// Put `run` into columns no taller than `limit` (a column always takes
/// its first piece). Sets `column` and `y`. Returns the number of columns,
/// the tallest column, and the smallest height above `limit` that would
/// let one more piece stay in its column.
fn fill<N>(run: &mut [Piece<N>], limit: f32) -> (usize, f32, f32) {
    let (mut column, mut y, mut tallest, mut next) = (0, 0.0f32, 0.0f32, f32::INFINITY);
    let mut before: Option<f32> = None; // the bottom margin of the piece above, in this column
    for p in run {
        let mut top = match before {
            Some(b) => y + Collapse::of(b).join(Collapse::of(p.margin_top)).value(),
            None => 0.0,
        };
        if before.is_some() && top + p.height > limit + EPS {
            next = next.min(top + p.height);
            column += 1;
            top = 0.0;
        }
        (p.column, p.y) = (column, top);
        y = top + p.height;
        tallest = tallest.max(y);
        before = Some(p.margin_bottom);
    }
    (column + 1, tallest, next)
}

impl<'t, T: LayoutTree> Ctx<'t, T> {
    pub(super) fn multicol(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        let f = Frame::new(style, &inp);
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
            pieces.push(Piece { node: c, inp: child, height: out.size.height, margin_top: m.v.top, margin_bottom: m.v.bottom, left, right, span, column: 0, y: 0.0 });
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
                self.put(p, px, py, inp.mode, i == 0, &mut baseline, &mut ext);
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
                // balanced: start from an even share and grow to the next
                // height that keeps one more child in its column
                let (_, stack, _) = fill(run, f32::INFINITY);
                let mut limit = (stack / n as f32).max(run.iter().map(|p| p.height).fold(0.0, f32::max));
                let cap = room.unwrap_or(f32::INFINITY);
                let mut tries = 0;
                loop {
                    let (used, tallest, next) = fill(run, limit.min(cap));
                    if used <= n || limit >= cap || !next.is_finite() {
                        break tallest;
                    }
                    tries += 1;
                    // (after many small steps: bigger ones, so a long list ends soon)
                    limit = if tries > 16 { next.max(limit * 1.1) } else { next };
                }
            };
            for (k, p) in run.iter().enumerate() {
                let column = p.column as f32 * (col_w + gap);
                let column = if style.rtl { inner_w - col_w - column } else { column };
                self.put(p, bx.left() + column + p.left, y + p.y, inp.mode, i + k == 0, &mut baseline, &mut ext);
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
            out.content = self.finish(ext, abs, hidden, out.size, bx, None);
        }
        out
    }

    /// Give a measured piece its place (in layout mode), and note the
    /// baseline of the first one.
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, p: &Piece<T::NodeId>, x: f32, y: f32, mode: Mode, first: bool, baseline: &mut Option<f32>, ext: &mut Extent) {
        if mode != Mode::Layout && !(first && p.inp.baseline) {
            return;
        }
        let out = self.compute(p.node, Inputs { mode, ..p.inp });
        if first && p.inp.baseline {
            *baseline = Some(y + out.baseline);
        }
        if mode == Mode::Layout {
            self.place(p.node, x, y, out, (p.right, 0.0), ext);
        }
    }
}
