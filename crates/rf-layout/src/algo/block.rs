//! Block layout: CSS 2.1 normal flow for block-level boxes (sections 9.4.1,
//! 10.3.3 and 10.6.3). Every in-flow child is treated as block-level; inline
//! formatting contexts are not supported yet (text leaves are measured
//! through `LayoutTree::measure`, as in flex).
//!
//! - Children stack from top to bottom. An auto width fills the containing
//!   block minus the margins (a replaced element keeps its natural width,
//!   or the width its height and ratio give); with a set width, auto
//!   margins center the box (or push it right). Too-wide boxes overflow to the right; with
//!   `direction: rtl` a box sits at the right and overflows to the left.
//! - An auto height is the height of the content.
//! - Vertical margins collapse (CSS 2.1 section 8.3.1) between:
//!   - adjacent siblings;
//!   - a block and its first child, when the block has no top border or
//!     padding;
//!   - a block and its last child, when the block has no bottom border or
//!     padding, an auto height and no min-height;
//!   - the top and bottom margins of an empty block (zero height, no border
//!     or padding), which then collapse with the margins around it.
//!
//!   Only `display: block` boxes with `overflow: visible` let margins pass
//!   through their edges; flex, grid and scroll containers, the root and
//!   blocks inside flex or grid start a new formatting context. Not handled:
//!   clearance and floats (not supported at all).
//! - The width of a block with an auto width that is not filled by its parent
//!   (root of a flex item, grid item, ...) is the CSS fit-content width:
//!   `min(max-content, max(min-content, available))`.

use super::*;

impl<'t, T: LayoutTree> Ctx<'t, T> {
    pub(super) fn block(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        let f = self.frame(node, style, &inp);
        // Child margins that escape through our edges matter to the parent
        // even when our size is fixed, so only skip the work when they cannot.
        if !inp.collapse
            && let Some(out) = f.early(&inp)
        {
            return out;
        }
        let bx = &f.bx;
        let mut kids = Vec::with_capacity(self.tree.child_count(node));
        let (abs, abs_at, hidden) = self.split_placed(node, |c, _| kids.push(c));
        // (where the next box would start, after each in-flow child: the
        // static position of the absolute children after it)
        let mut flow_at: Vec<f32> = Vec::new();

        // --- Content width (CSS 2.1 10.3.3; fit-content when not filled) ------
        let inner_w = match f.inner.width {
            Some(w) => w,
            None => {
                let w = match f.avail.width {
                    Definite(a) => {
                        let max = self.block_intrinsic(&kids, MaxContent);
                        if max <= a { max } else { self.block_intrinsic(&kids, MinContent).max(a) }
                    }
                    a => self.block_intrinsic(&kids, a),
                };
                clamp(w, f.min_inner.width, f.max_inner.width)
            }
        };

        // --- Stack the children, collapsing vertical margins (8.3.1) ---------
        let cb = Size { width: Some(inner_w), height: f.pct.height };
        let top = bx.top();
        let open_top = inp.collapse && top <= 0.0;
        let open_bottom = inp.collapse
            && bx.bor.bottom + bx.pad.bottom <= 0.0
            && f.s.size.height.is_none()
            && f.s.min.height.is_none_or(|m| m <= 0.0);
        let mut y = top; // bottom edge of the last box with height
        let mut pending = Collapse::ZERO; // margins not yet turned into space
        let mut open = open_top; // still at our top edge: margins escape through it
        let mut escaped_top = Collapse::ZERO;
        let mut ext = Extent::new(bx);
        // the baseline of the first child, when it is wanted
        let mut baseline = None;
        let mut i = 0;
        while i < kids.len() {
            if !abs.is_empty() {
                let at = if open { y } else { y + pending.value() };
                flow_at.resize(i + 1, at);
            }
            let c = kids[i];
            let first = inp.baseline && i == 0;
            let cs = self.tree.st(c);
            if cs.inline_level {
                // a run of inline-level boxes: lines (CSS: they sit in line
                // boxes, side by side); no margin collapses through them
                let end = kids[i..].iter().position(|&k| !self.tree.st(k).inline_level).map_or(kids.len(), |e| i + e);
                let cy = if open { y } else { y + pending.value() };
                if open {
                    escaped_top = pending;
                    open = false;
                }
                let (h, b) = self.inline_run(&kids[i..end], cb, inner_w, bx.left(), cy, style.rtl, inp.mode, &mut ext);
                if first {
                    baseline = Some(cy + b);
                }
                y = cy + h;
                pending = Collapse::ZERO;
                i = end;
                continue;
            }
            i += 1;
            let (m, w, extra_l, extra_r) = self.block_slot(c, cs, cb, style.rtl);
            let out = self.compute(
                c,
                Inputs {
                    collapse: true,
                    baseline: first,
                    mode: inp.mode,
                    ..Inputs::measure(
                        Size { width: Some(w), height: None },
                        cb,
                        Size { width: Definite(w), height: MaxContent },
                    )
                },
            );
            pending = pending.join(Collapse::of(m.v.top)).join(out.top);
            let cy = if open { y } else { y + pending.value() };
            if first {
                baseline = Some(cy + out.baseline);
            }
            if out.through {
                // Empty box: its bottom margin joins the same collapsed margin.
                pending = pending.join(Collapse::of(m.v.bottom));
            } else {
                if open {
                    escaped_top = pending;
                    open = false;
                }
                y = cy + out.size.height;
                pending = Collapse::of(m.v.bottom).join(out.bottom);
            }
            if inp.mode == Mode::Layout {
                self.place(c, bx.left() + m.v.left + extra_l, cy, out, Some((m.v.right + extra_r, m.v.bottom)), &mut ext);
            }
        }

        // --- Our own height and the margins that escape (10.6.3) -------------
        let mut out = Output::ZERO;
        let content_h = if open {
            // No child with height: every margin met at our top edge.
            escaped_top = pending;
            if open_bottom {
                out.through = true;
                out.bottom = pending;
            }
            0.0
        } else if open_bottom {
            out.bottom = pending;
            y - top
        } else {
            (y + pending.value() - top).max(0.0)
        };
        out.top = escaped_top;
        let auto_h = clamp(content_h + bx.pb.height, f.s.min.height, f.s.max.height).max(bx.pb.height);
        out.size =
            Size { width: f.s.size.width.unwrap_or(inner_w + bx.pb.width), height: f.s.size.height.unwrap_or(auto_h) };
        if inp.baseline {
            out.baseline = baseline.unwrap_or(out.size.height);
        }
        if inp.mode == Mode::Layout {
            let end = if open { y } else { y + pending.value() };
            let ys: Vec<f32> = abs_at.iter().map(|&k| flow_at.get(k).copied().unwrap_or(end)).collect();
            out.content = self.finish(ext, abs, hidden, out.size, bx, StaticIn::Flow(style, &ys));
        }
        out
    }

    /// The width of the block-level child `c` in a containing block `cb`
    /// (its width is known), and where the child sits across it: the
    /// margins, the width, and the extra space left and right of the
    /// margin box (auto margins, or the side the direction leaves free).
    pub(super) fn block_slot(&mut self, c: T::NodeId, cs: &Style, cb: Size<Option<f32>>, rtl: bool) -> (Margins, f32, f32, f32) {
        let mut m = margins(cs, cb.width);
        if cs.inline_level {
            // (in a line: auto margins are 0)
            m.auto = Edges::all(false);
        }
        let pb = box_edges(cs, cb.width).pb;
        let limits = self.content_limits(c, cs, NONE, cb, cb.width.map_or(MaxContent, Definite), 0);
        let s = node_sizes(cs, NONE, cb, pb, 0, limits.as_ref());
        let room = cb.width.unwrap_or(0.0) - m.v.left - m.v.right;
        let w = match s.size.width {
            Some(w) => w,
            // a width taken from the content (an inline-level box with
            // an auto width: fit-content; a replaced element: its natural
            // width, or the width its height and ratio give, CSS 2 10.3.4)
            None if cs.size.width.is_intrinsic() || cs.inline_level || cs.fit_in_block || aligned(cs.justify_self) || (cs.justify_self != AlignSelf::Stretch && self.tree.is_replaced(c)) => {
                let avail = Size { width: Definite(room.max(0.0)), height: MaxContent };
                self.compute(c, Inputs::measure(NONE, cb, avail)).size.width
            }
            None => clamp(room, s.min.width, s.max.width).max(pb.width),
        };
        let (_, mut extra_l, mut extra_r) = align_box(room - w, AlignItems::FlexStart, m.auto.left, m.auto.right);
        if aligned(cs.justify_self) && !m.auto.left && !m.auto.right {
            // justify-self (CSS Align 3, block containers): across the
            // room; a box larger than it starts at the start, unless `unsafe`
            let free = room - w;
            let k = inline_side(cs.justify_self, rtl, cs.rtl);
            let k = if free < 0.0 && cs.self_safety & 3 != Style::UNSAFE { rtl as u8 as f32 } else { k };
            (extra_l, extra_r) = (k * free, (1.0 - k) * free);
        } else if rtl && !m.auto.left && !m.auto.right {
            // right to left: a box that does not fill the width sits at the right
            (extra_l, extra_r) = (room - w, 0.0);
        }
        (m, w, extra_l, extra_r)
    }

    /// Lay out a run of inline-level children (`Style::inline_level`) in
    /// lines `inner_w` wide from `y`: each as wide as its content, side by
    /// side from the start (the right with `rtl`), a new line when the next
    /// does not fit. In a line the boxes sit on one baseline (an empty box:
    /// its bottom margin edge). Returns the height of the lines and the
    /// first baseline from `y`.
    #[allow(clippy::too_many_arguments)]
    fn inline_run(&mut self, run: &[T::NodeId], cb: Size<Option<f32>>, inner_w: f32, left: f32, y: f32, rtl: bool, mode: Mode, ext: &mut Extent) -> (f32, f32) {
        // (node, output, margins, x of the margin box, baseline from the margin box top)
        let mut line: Vec<(T::NodeId, Output, Margins, f32, f32)> = Vec::with_capacity(run.len());
        let (mut top, mut x, mut first) = (0.0f32, 0.0f32, None);
        let mut flush = |ctx: &mut Self, line: &mut Vec<(T::NodeId, Output, Margins, f32, f32)>, top: &mut f32, first: &mut Option<f32>| {
            let base = line.iter().map(|e| e.4).fold(0.0f32, f32::max);
            let h = line.iter().map(|e| base - e.4 + e.1.size.height + e.2.v.top + e.2.v.bottom).fold(0.0f32, f32::max);
            first.get_or_insert(*top + base);
            if mode == Mode::Layout {
                for &(c, out, ref m, lx, b) in line.iter() {
                    let w = out.size.width + m.v.left + m.v.right;
                    let cx = if rtl { left + inner_w - lx - w } else { left + lx };
                    ctx.place(c, cx + m.v.left, y + *top + base - b + m.v.top, out, Some((m.v.right, m.v.bottom)), ext);
                }
            }
            line.clear();
            *top += h;
        };
        for &c in run {
            let cs = self.tree.st(c);
            let (m, w, _, _) = self.block_slot(c, cs, cb, rtl);
            let out = self.compute(
                c,
                Inputs { baseline: true, mode, ..Inputs::measure(Size { width: Some(w), height: None }, cb, Size { width: Definite(w), height: MaxContent }) },
            );
            let outer = w + m.v.left + m.v.right;
            if x > 0.0 && x + outer > inner_w + EPS {
                flush(self, &mut line, &mut top, &mut first);
                x = 0.0;
            }
            // (no baseline inside, which the layout gives as the bottom of
            // the box: the bottom margin edge)
            let b = if out.baseline > 0.0 && out.baseline < out.size.height - EPS { m.v.top + out.baseline } else { m.v.top + out.size.height + m.v.bottom };
            line.push((c, out, m, x, b));
            x += outer;
        }
        if !line.is_empty() {
            flush(self, &mut line, &mut top, &mut first);
        }
        (top, first.unwrap_or(0.0))
    }

    /// Min- or max-content width of a block's content: the widest child
    /// margin box (a run of inline-level boxes: side by side for the
    /// max-content width).
    pub(super) fn block_intrinsic(&mut self, kids: &[T::NodeId], mode: AvailableSpace) -> f32 {
        let (mut w, mut run): (f32, f32) = (0.0, 0.0);
        for &c in kids {
            let cs = self.tree.st(c);
            let m = margins(cs, None).v;
            let out = self.compute(c, Inputs::measure(NONE, NONE, Size { width: mode, height: MaxContent }));
            let outer = out.size.width + m.left + m.right;
            if cs.inline_level && mode == MaxContent {
                run += outer;
                w = w.max(run);
            } else {
                run = 0.0;
                w = w.max(outer);
            }
        }
        w
    }
}
