//! Grid layout: a subset of CSS Grid Layout Level 1, with subgrids from
//! Level 2.
//!
//! Supported:
//! - explicit tracks: px, %, fr, auto, min-content, max-content, minmax();
//! - implicit tracks sized by `grid_auto_rows` / `grid_auto_columns`, also
//!   before the explicit grid when negative lines reach past it;
//! - placement by line numbers (negative counts from the end) and spans;
//! - auto-placement (section 8.5) in row or column flow, sparse or dense;
//! - gaps, the track sizing algorithm (section 11), content distribution
//!   (`justify_content` / `align_content`) and self alignment
//!   (`justify_items` / `justify_self`, `align_items` / `align_self`;
//!   their `normal` is `start` for a replaced element, which keeps its size).
//!
//! - named lines, `grid-template-areas` (an area names the lines at its
//!   edges `name-start` and `name-end`), `repeat(auto-fill | auto-fit)`
//!   and `fit-content()`.
//!
//! - subgrids (`grid-template-columns: subgrid`, Level 2 section 9), see
//!   "Subgrids" below.
//!
//! - `align-self: baseline` lines up the first baselines of the items in
//!   one row (the row is not made taller for it).
//!
//! Not supported: baseline alignment of columns and of items that span
//! rows, `span name`, masonry.
//!
//! Subgrids: a grid item whose own grid takes the tracks of its parent in
//! an axis. The parent lends it what it needs ([`Subs`]): the number of
//! tracks, the line names, the gap, and once they are sized, where the
//! tracks are. To size its tracks, the parent asks each subgrid for its
//! items (`hand_over`): they count as the parent's items, with the
//! subgrid's margin, border and padding as an extra margin at its edges
//! (and half the difference of the gaps inside). A subgrid keeps no cached
//! results, since the tracks it is lent are not in its constraints.
//!
//! Notes:
//! - `JustifyContent::Normal` (the default, CSS `normal` and `stretch`)
//!   stretches `auto` columns to fill the grid; `start` (`FlexStart`) does not. `AlignContent::Stretch` (the
//!   default) does the same for rows.
//! - Item margins in percent resolve against the grid's content width (like
//!   flex), not against the grid area.
//! - An absolutely positioned child is placed against the grid's padding box,
//!   ignoring its grid placement. With no insets on an axis it sits where
//!   `justify-self` / `align-self` put it in that padding box (CSS Grid 9.4).

use super::*;
use crate::{GridAutoFlow, GridLine, GridPlacement, TrackSize};

/// Line numbers and spans are clamped to this (see `crate::MAX_TRACKS`).
const MAX_LINE: i32 = crate::MAX_TRACKS as i32;

/// One side of a track's sizing function, with percentages resolved.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sz {
    Fixed(f32),
    Auto,
    MinContent,
    MaxContent,
    Fr(f32),
}

impl Sz {
    fn of(t: &TrackSize, base: Option<f32>) -> Sz {
        match *t {
            TrackSize::Px(v) => Sz::Fixed(san(v).max(0.0)),
            TrackSize::Percent(p) => {
                base.and_then(|b| finite(b * p / 100.0)).map_or(Sz::Auto, |v| Sz::Fixed(v.max(0.0)))
            }
            TrackSize::Fr(f) => Sz::Fr(san(f).max(0.0)),
            TrackSize::Auto | TrackSize::MinMax(..) | TrackSize::FitContent(_) => Sz::Auto,
            TrackSize::MinContent => Sz::MinContent,
            TrackSize::MaxContent => Sz::MaxContent,
            TrackSize::Len(d) => resolve(d, base).map_or(Sz::Auto, |v| Sz::Fixed(v.max(0.0))),
        }
    }
    fn intrinsic(self) -> bool {
        matches!(self, Sz::Auto | Sz::MinContent | Sz::MaxContent)
    }
}

struct Track {
    min: Sz,
    max: Sz,
    /// `fit-content(limit)`: the growth limit is at most this.
    fit: Option<f32>,
    base: f32,
    /// Growth limit (may be infinite while sizing).
    limit: f32,
    /// Offset from the content-box start, after content distribution.
    pos: f32,
    /// Scratch values for the sizing steps.
    planned: f32,
    inc: f32,
    frozen: bool,
}

impl Track {
    fn new(t: &TrackSize, base: Option<f32>) -> Track {
        let (min, max, fit) = match t {
            TrackSize::MinMax(a, b) => (Sz::of(a, base), Sz::of(b, base), None),
            // auto up to the limit: minmax(auto, max-content), capped
            TrackSize::FitContent(l) => (Sz::Auto, Sz::MaxContent, match Sz::of(l, base) {
                Sz::Fixed(v) => Some(v),
                _ => None,
            }),
            t => (Sz::of(t, base), Sz::of(t, base), None),
        };
        // `1fr` alone means minmax(auto, 1fr); a flexible minimum is invalid.
        let min = if let Sz::Fr(_) = min { Sz::Auto } else { min };
        Track { min, max, fit, base: 0.0, limit: 0.0, pos: 0.0, planned: 0.0, inc: 0.0, frozen: false }
    }
    fn fr(&self) -> Option<f32> {
        if let Sz::Fr(f) = self.max { Some(f) } else { None }
    }
}

/// Total size of a track list including gaps.
fn total(tracks: &[Track], gap: f32) -> f32 {
    tracks.iter().map(|t| t.base).sum::<f32>() + gap * tracks.len().saturating_sub(1) as f32
}

#[inline]
fn ax<T: Copy>(s: Size<T>, a: usize) -> T {
    if a == 0 { s.width } else { s.height }
}

/// Which item contribution to use (CSS Grid 11.5).
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Minimum,
    MinContent,
    MaxContent,
}

#[derive(Clone)]
pub(super) struct GridItem<N> {
    node: N,
    /// Resolved placement per axis ([columns, rows]): definite start line
    /// (0-based, negative = before the explicit grid) and span.
    lines: [(Option<i32>, u32); 2],
    /// Spanned tracks per axis: start..end indices.
    span: [(usize, usize); 2],
    m: Margins,
    /// Sum of the margins per axis.
    msum: [f32; 2],
    pb: Size<f32>,
    /// Self alignment per axis ([justify, align]).
    align: [AlignItems; 2],
    /// Final border-box size per axis.
    size: [f32; 2],
    /// Size of the grid area per axis.
    area: [f32; 2],
    /// The item is a subgrid in these axes (bit 1: columns, bit 2: rows),
    /// or a stand-in with no content: only its margins count (`HOLLOW`, see
    /// `hand_over`).
    sub: u8,
}

/// `GridItem::sub` of a stand-in item.
const HOLLOW: u8 = 4;

impl<N> GridItem<N> {
    fn new(node: N, cs: &Style, grid: &Style, base_w: Option<f32>, explicit: [usize; 2], names: &[Vec<(u32, usize)>; 2], replaced: bool) -> GridItem<N> {
        let m = margins(cs, base_w);
        // `normal` (no alignment of its own, the grid's default) is `start`
        // for a replaced element: it keeps its size (CSS Align 3, as Chromium)
        let normal = |own: AlignSelf, parent: AlignItems| match self_align(own, parent) {
            AlignItems::Stretch if replaced && own == AlignSelf::Auto => AlignItems::FlexStart,
            a => a,
        };
        GridItem {
            sub: subgrid_bits(cs),
            node,
            lines: [resolve_lines(cs.grid_column, explicit[0], &names[0]), resolve_lines(cs.grid_row, explicit[1], &names[1])],
            span: [(0, 1); 2],
            msum: [m.v.left + m.v.right, m.v.top + m.v.bottom],
            m,
            pb: box_edges(cs, base_w).pb,
            align: [normal(cs.justify_self, grid.grid().justify_items), normal(cs.align_self, grid.align_items)],
            size: [0.0; 2],
            area: [0.0; 2],
        }
    }
    /// A stand-in for the margin, border and padding at an edge of a
    /// subgrid in axis `a` (it gets them in `hand_over`).
    fn hollow(node: N, a: usize, span: (usize, usize)) -> GridItem<N> {
        let mut span2 = [(0, 1); 2];
        span2[a] = span;
        GridItem {
            node,
            lines: [(None, 1); 2],
            span: span2,
            m: Margins { v: Edges::all(0.0), auto: Edges::all(false) },
            msum: [0.0; 2],
            pb: Size { width: 0.0, height: 0.0 },
            align: [AlignItems::Stretch; 2],
            size: [0.0; 2],
            area: [0.0; 2],
            sub: HOLLOW,
        }
    }
    fn auto_margins(&self, a: usize) -> (bool, bool) {
        let m = &self.m.auto;
        if a == 0 { (m.left, m.right) } else { (m.top, m.bottom) }
    }
}

/// Definite start line (0-based, negative = before the explicit grid) and
/// span on one axis (CSS Grid 8.3).
/// `names`: the line names of the axis (name hash, line index), in line order.
fn resolve_lines(p: GridPlacement, explicit: usize, names: &[(u32, usize)]) -> (Option<i32>, u32) {
    let n = explicit as i32;
    // the nth line called `hash` (from the end when nth < 0)
    let find = |hash: u32, nth: i16| -> Option<i32> {
        let mut lines = names.iter().filter(|(h, _)| *h == hash).map(|(_, i)| *i as i32);
        if nth > 0 { lines.nth(nth as usize - 1) } else { lines.rev().nth((-nth) as usize - 1) }
    };
    let line = |l: GridLine, end: bool| match l {
        GridLine::Line(k) if k > 0 => Some(k.min(MAX_LINE) - 1),
        GridLine::Line(k) if k < 0 => Some(n + 1 + k.max(-MAX_LINE)),
        GridLine::Named { name, start, end: end_name, nth } => find(if end { end_name } else { start }, nth).or_else(|| find(name, nth)),
        _ => None,
    };
    let span = |l: GridLine| match l {
        GridLine::Span(s) => Some(s.clamp(1, MAX_LINE as u32)),
        _ => None,
    };
    match (line(p.start, false), line(p.end, true)) {
        (Some(a), Some(b)) if a == b => (Some(a), 1),
        (Some(a), Some(b)) => (Some(a.min(b)), a.abs_diff(b).min(MAX_LINE as u32)),
        (Some(a), None) => (Some(a), span(p.end).unwrap_or(1)),
        (None, Some(b)) => {
            let s = span(p.start).unwrap_or(1);
            (Some(b - s as i32), s)
        }
        (None, None) => (None, span(p.start).or(span(p.end)).unwrap_or(1)),
    }
}

/// Occupied grid cells, stored line by line along the flow axis ("major":
/// rows in row flow). Cells outside the stored area are free.
struct Cells {
    width: usize,
    used: Vec<bool>,
}

impl Cells {
    fn free(&self, maj: usize, maj_n: usize, min: usize, min_n: usize) -> bool {
        (maj..maj + maj_n).all(|r| {
            (min..(min + min_n).min(self.width)).all(|c| !self.used.get(r * self.width + c).copied().unwrap_or(false))
        })
    }
    fn mark(&mut self, maj: usize, maj_n: usize, min: usize, min_n: usize) {
        if min + min_n > self.width {
            // Widen (rare: only items locked to a row can need new columns).
            let w = min + min_n;
            let rows = self.used.len() / self.width;
            let mut used = vec![false; rows * w];
            for r in 0..rows {
                used[r * w..r * w + self.width].copy_from_slice(&self.used[r * self.width..(r + 1) * self.width]);
            }
            self.used = used;
            self.width = w;
        }
        let need = (maj + maj_n) * self.width;
        if self.used.len() < need {
            self.used.resize(need, false);
        }
        for r in maj..maj + maj_n {
            self.used[r * self.width + min..r * self.width + min + min_n].fill(true);
        }
    }
}

/// Grid item placement (CSS Grid 8.5). Fills in every item's `span` and
/// returns the number of tracks per axis and the number of implicit tracks
/// before the explicit grid per axis.
fn place_items<N>(items: &mut [GridItem<N>], explicit: [usize; 2], flow: GridAutoFlow) -> ([usize; 2], [usize; 2]) {
    let (major, dense) = match flow {
        GridAutoFlow::Row => (1, false),
        GridAutoFlow::RowDense => (1, true),
        GridAutoFlow::Column => (0, false),
        GridAutoFlow::ColumnDense => (0, true),
    };
    let minor = 1 - major;
    // Shift lines so that tracks before the explicit grid start at index 0.
    let mut off = [0usize; 2];
    for it in items.iter() {
        for (a, o) in off.iter_mut().enumerate() {
            if let Some(s) = it.lines[a].0 {
                *o = (*o).max((-s).max(0) as usize);
            }
        }
    }
    let start = |it: &GridItem<N>, a: usize| it.lines[a].0.map(|s| (s + off[a] as i32) as usize);
    let len = |it: &GridItem<N>, a: usize| it.lines[a].1 as usize;
    let mut width = explicit[minor] + off[minor];
    for it in items.iter() {
        width = width.max(start(it, minor).unwrap_or(0) + len(it, minor));
    }
    let mut cells = Cells { width: width.max(1), used: Vec::new() };
    let put = |it: &mut GridItem<N>, cells: &mut Cells, maj: usize, min: usize| {
        let (nmaj, nmin) = (len(it, major), len(it, minor));
        cells.mark(maj, nmaj, min, nmin);
        it.span[major] = (maj, maj + nmaj);
        it.span[minor] = (min, min + nmin);
    };
    // 1. Items with a definite position on both axes.
    for it in items.iter_mut() {
        if let (Some(r), Some(c)) = (start(it, major), start(it, minor)) {
            put(it, &mut cells, r, c);
        }
    }
    // 2. Items locked to a row (column in column flow): first free spot after
    //    the items this step already put in that row (sparse).
    let mut row_cursor: Vec<usize> = Vec::new();
    for it in items.iter_mut() {
        if let (Some(r), None) = (start(it, major), start(it, minor)) {
            let (nmaj, nmin) = (len(it, major), len(it, minor));
            let mut c = if dense { 0 } else { row_cursor.get(r).copied().unwrap_or(0) };
            while !cells.free(r, nmaj, c, nmin) {
                c += 1;
            }
            put(it, &mut cells, r, c);
            if !dense {
                if row_cursor.len() <= r {
                    row_cursor.resize(r + 1, 0);
                }
                row_cursor[r] = c + nmin;
            }
        }
    }
    // 3. The rest, in order, with a moving cursor.
    let width = cells.width;
    let (mut cr, mut cc) = (0usize, 0usize);
    for it in items.iter_mut() {
        if start(it, major).is_some() {
            continue;
        }
        let (nmaj, nmin) = (len(it, major), len(it, minor));
        if dense {
            (cr, cc) = (0, 0);
        }
        match start(it, minor) {
            Some(c) => {
                if c < cc {
                    cr += 1;
                }
                cc = c;
                while !cells.free(cr, nmaj, cc, nmin) {
                    cr += 1;
                }
                put(it, &mut cells, cr, cc);
            }
            None => {
                loop {
                    if cc + nmin > width {
                        cr += 1;
                        cc = 0;
                    } else if cells.free(cr, nmaj, cc, nmin) {
                        break;
                    } else {
                        cc += 1;
                    }
                }
                put(it, &mut cells, cr, cc);
                cc += nmin;
            }
        }
    }
    let mut count = [explicit[0] + off[0], explicit[1] + off[1]];
    for it in items.iter() {
        for (a, n) in count.iter_mut().enumerate() {
            *n = (*n).max(it.span[a].1);
        }
    }
    (count, off)
}

/// One axis of a grid with its automatic repeat worked out: the tracks,
/// the line names (in line order) and the repeated tracks (first index,
/// count, `auto-fit`).
struct Axis<'a> {
    tracks: std::borrow::Cow<'a, [TrackSize]>,
    names: Vec<(u32, usize)>,
    repeat: Option<(usize, usize, bool)>,
}

/// The tracks of axis `a` (0: columns) of `gt` for a content box of
/// `room` (`None`: not known; one repetition).
fn axis<'a>(gt: &'a crate::GridTemplate, a: usize, room: Option<f32>, gap: f32, base: Option<f32>) -> Axis<'a> {
    let tracks: &[TrackSize] = if a == 0 { &gt.columns } else { &gt.rows };
    let Some(extra) = gt.extra.as_deref() else { return Axis { tracks: tracks.into(), names: Vec::new(), repeat: None } };
    let mut names = extra.names[a].clone();
    let mut out: std::borrow::Cow<[TrackSize]> = tracks.into();
    let mut repeat = None;
    if let Some(r) = &extra.auto[a] {
        // CSS Grid 7.2.3.2: as many as fit, each track at its fixed size
        let fixed = |t: &TrackSize| -> f32 {
            let one = |t: &TrackSize| match Sz::of(t, base) {
                Sz::Fixed(v) => Some(v),
                _ => None,
            };
            match t {
                TrackSize::MinMax(lo, hi) => one(hi).or_else(|| one(lo)).unwrap_or(0.0),
                TrackSize::FitContent(l) => one(l).unwrap_or(0.0),
                t => one(t).unwrap_or(0.0),
            }
        };
        let each: f32 = r.tracks.iter().map(fixed).sum::<f32>() + gap * r.tracks.len() as f32;
        let others: f32 = tracks.iter().map(fixed).sum::<f32>() + gap * tracks.len() as f32;
        let count = match room {
            Some(room) if each > 0.0 => (((room + gap - others) / each).floor() as i64).max(1) as usize,
            _ => 1,
        };
        let count = count.min((crate::MAX_TRACKS.saturating_sub(tracks.len()) / r.tracks.len()).max(1));
        let mut list = tracks[..r.at.min(tracks.len())].to_vec();
        for _ in 0..count {
            list.extend(r.tracks.iter().cloned());
        }
        list.extend(tracks[r.at.min(tracks.len())..].iter().cloned());
        let added = count * r.tracks.len();
        for n in names.iter_mut().filter(|n| n.1 > r.at) {
            n.1 += added;
        }
        repeat = Some((r.at, added, r.fit));
        out = list.into();
    }
    // the edges of the areas are lines `name-start` and `name-end`
    for (hash, cols, rows) in &extra.areas.areas {
        let (s, e) = if a == 0 { *cols } else { *rows };
        names.push((hash[1], s));
        names.push((hash[2], e));
    }
    rf_util::sort::sort_by_key(&mut names, |n| n.1);
    Axis { tracks: out, names, repeat }
}

/// `auto-fit`: drop the repeated tracks no item is in, and move the items
/// after them. `repeat`: (first index after the offset, count).
fn collapse<N>(tracks: &mut Vec<Track>, items: &mut [GridItem<N>], a: usize, (first, count): (usize, usize)) {
    let used = |i: usize, items: &[GridItem<N>]| items.iter().any(|it| (it.span[a].0..it.span[a].1).contains(&i));
    let keep: Vec<bool> = (0..tracks.len()).map(|i| !(first..first + count).contains(&i) || used(i, items)).collect();
    if keep.iter().all(|k| *k) {
        return;
    }
    // new index of each old line
    let mut at = Vec::with_capacity(keep.len() + 1);
    let mut n = 0;
    for k in &keep {
        at.push(n);
        n += *k as usize;
    }
    at.push(n);
    for it in items.iter_mut() {
        it.span[a] = (at[it.span[a].0], at[it.span[a].1]);
    }
    let mut k = keep.iter();
    tracks.retain(|_| *k.next().unwrap_or(&true));
}

fn make_tracks(template: &[TrackSize], auto: &TrackSize, off: usize, count: usize, base: Option<f32>) -> Vec<Track> {
    (0..count).map(|i| Track::new(i.checked_sub(off).and_then(|j| template.get(j)).unwrap_or(auto), base)).collect()
}

/// Share `space` over the unfrozen tracks by `weight`, never letting a
/// track's `inc` pass `cap`. Tracks that hit their cap freeze. Returns the
/// space that could not be given out.
fn share(tracks: &mut [Track], mut space: f32, weight: impl Fn(&Track) -> f32, cap: impl Fn(&Track) -> f32) -> f32 {
    while space > EPS {
        let wsum: f32 = tracks.iter().filter(|t| !t.frozen).map(&weight).sum();
        if wsum <= 0.0 {
            break;
        }
        let mut used = 0.0;
        let mut capped = false;
        for t in tracks.iter_mut().filter(|t| !t.frozen) {
            let want = space * weight(t) / wsum;
            let room = (cap(t) - t.inc).max(0.0);
            if want >= room {
                t.frozen = true;
                capped = true;
            }
            let add = want.min(room);
            t.inc += add;
            used += add;
        }
        space -= used;
        if !capped {
            return 0.0;
        }
    }
    space.max(0.0)
}

/// Grow the base sizes of the tracks picked by `pick` equally by `space`,
/// each up to `cap` (CSS Grid 11.6 and 11.8).
fn grow_bases(tracks: &mut [Track], space: f32, pick: impl Fn(&Track) -> bool, cap: impl Fn(&Track) -> f32) {
    for t in tracks.iter_mut() {
        t.inc = 0.0;
        t.frozen = !pick(t);
    }
    share(tracks, space, |_| 1.0, cap);
    for t in tracks.iter_mut() {
        t.base += t.inc;
    }
}

/// CSS Grid 11.5.1 "Distribute extra space" for one item over the tracks it
/// spans. The increase is kept in `planned` (largest over the items) and
/// applied by [`commit`]. With `by_fr` the space is shared by flex factor.
fn spread(tracks: &mut [Track], need: f32, gaps: f32, to_limit: bool, pick: &impl Fn(&Track) -> bool, by_fr: bool) {
    let size = |t: &Track| if to_limit && t.limit.is_finite() { t.limit } else { t.base };
    let space = need - gaps - tracks.iter().map(size).sum::<f32>();
    if space <= EPS {
        return;
    }
    let fr_sum: f32 = tracks.iter().filter(|t| pick(t)).filter_map(Track::fr).sum();
    let weight = |t: &Track| if by_fr && fr_sum > 0.0 { t.fr().unwrap_or(0.0) } else { 1.0 };
    for t in tracks.iter_mut() {
        t.inc = 0.0;
        t.frozen = !pick(t);
    }
    // First up to each track's growth limit (no limit when growing limits).
    let cap = |t: &Track| if to_limit || !t.limit.is_finite() { f32::INFINITY } else { t.limit - t.base };
    let left = share(tracks, space, weight, cap);
    if left > EPS {
        // Then past the limits: tracks with an intrinsic max first, else all.
        let intrinsic = tracks.iter().any(|t| pick(t) && t.max.intrinsic());
        for t in tracks.iter_mut() {
            t.frozen = !(pick(t) && (!intrinsic || t.max.intrinsic()));
        }
        share(tracks, left, weight, |_| f32::INFINITY);
    }
    for t in tracks.iter_mut() {
        if pick(t) {
            t.planned = t.planned.max(t.inc);
        }
    }
}

/// Apply the planned increases of one sizing step.
fn commit(tracks: &mut [Track], to_limit: bool) {
    for t in tracks.iter_mut() {
        if t.planned > 0.0 {
            if to_limit {
                t.limit = if t.limit.is_finite() { t.limit } else { t.base } + t.planned;
            } else {
                t.base += t.planned;
            }
        }
        if t.limit < t.base {
            t.limit = t.base;
        }
        t.planned = 0.0;
    }
}

/// CSS Grid 11.7.1 "Find the size of an fr": the fr size that fills `space`
/// (gaps already removed), treating tracks whose base size is larger than
/// their share as inflexible.
fn find_fr(tracks: &mut [Track], space: f32) -> f32 {
    for t in tracks.iter_mut() {
        t.frozen = t.fr().is_none();
    }
    loop {
        let mut left = space;
        let mut sum = 0.0;
        for t in tracks.iter() {
            match t.fr() {
                Some(f) if !t.frozen => sum += f,
                _ => left -= t.base,
            }
        }
        let fr = left / sum.max(1.0);
        let mut again = false;
        for t in tracks.iter_mut().filter(|t| !t.frozen) {
            if fr * t.fr().unwrap_or(0.0) < t.base {
                t.frozen = true;
                again = true;
            }
        }
        if !again {
            return fr.max(0.0);
        }
    }
}

/// Lay tracks out along an axis: offsets from the content-box start after
/// distributing the free space.
fn position(tracks: &mut [Track], inner: f32, gap: f32, mode: JustifyContent) {
    let (mut off, between) = distribute(mode, inner - total(tracks, gap), tracks.len());
    for t in tracks.iter_mut() {
        t.pos = off;
        off += t.base + gap + between;
    }
}

/// Start offset and size of the area spanning `start..end`.
fn area(tracks: &[Track], (start, end): (usize, usize)) -> (f32, f32) {
    let s = tracks[start].pos;
    let last = &tracks[end - 1];
    (s, last.pos + last.base - s)
}

struct Grid<N> {
    items: Vec<GridItem<N>>,
    /// [columns, rows]
    tracks: [Vec<Track>; 2],
    gap: [f32; 2],
    /// The tracks of the axis are lent by the parent (this is a subgrid).
    lent: [bool; 2],
}

/// `subgrid` bits of a grid item's style (see `GridExtra::subgrid`).
fn subgrid_bits(cs: &Style) -> u8 {
    match cs.grid.as_deref().and_then(|g| g.extra.as_deref()) {
        Some(e) if cs.display == Display::Grid => e.subgrid & 3,
        _ => 0,
    }
}

/// `node` is a subgrid: a grid with `subgrid` in an axis that is an
/// in-flow item of a grid. Its parent lays it out.
pub(super) fn is_subgrid<T: LayoutTree>(tree: &T, node: T::NodeId) -> bool {
    let s = tree.style(node);
    if subgrid_bits(s) == 0 || s.position.out_of_flow() {
        return false;
    }
    // (a box with `display: contents` lends its children to its parent)
    let mut p = tree.parent(node);
    while let Some(n) = p
        && tree.style(n).display == Display::Contents
    {
        p = tree.parent(n);
    }
    p.is_some_and(|n| tree.style(n).display == Display::Grid)
}

/// What the grids that run lend their subgrids, and the items subgrids
/// hand up to the grid that sizes their tracks.
pub(super) struct Subs<N> {
    lent: Vec<Lent<N>>,
    items: Vec<GridItem<N>>,
    /// The subgrid that is asked for its items in this axis (`hand_over`).
    ask: Option<(N, usize)>,
}

impl<N> Default for Subs<N> {
    fn default() -> Self {
        Subs { lent: Vec::new(), items: Vec::new(), ask: None }
    }
}

impl<N: PartialEq> Subs<N> {
    pub(super) fn is_empty(&self) -> bool {
        self.lent.is_empty()
    }
    /// A grid lends `node` tracks now: its results depend on them.
    pub(super) fn lends(&self, node: N) -> bool {
        self.lent.iter().any(|l| l.node == node)
    }
}

/// What a grid lends one subgrid item, per axis (`None`: no subgrid there).
#[derive(Clone)]
struct Lent<N> {
    node: N,
    axes: [Option<LentAxis>; 2],
}

#[derive(Clone)]
struct LentAxis {
    /// The parent's first track in the subgrid's area, and the count.
    first: usize,
    count: usize,
    /// The subgrid runs the other way than its parent (`direction`).
    flip: bool,
    /// The parent's gap in this axis.
    gap: f32,
    /// The subgrid's margins at its start and end (in its own direction).
    margin: (f32, f32),
    /// The parent's line names in the area, as the subgrid's lines.
    names: Vec<(u32, usize)>,
    /// Start and end of each track, from the start of the area (in the
    /// subgrid's direction). Empty while the parent has not sized them.
    tracks: Vec<(f32, f32)>,
}

/// The axis of a subgrid: as many `auto` tracks as it spans (they are
/// sized only while the parent has not lent their sizes yet), the names
/// the parent lends, its own names and those of its areas.
fn lent_axis(gt: &crate::GridTemplate, a: usize, l: &LentAxis) -> Axis<'static> {
    let mut names = l.names.clone();
    if let Some(e) = gt.extra.as_deref() {
        names.extend(e.names[a].iter().filter(|n| n.1 <= l.count));
        for (hash, cols, rows) in &e.areas.areas {
            let (s, e) = if a == 0 { *cols } else { *rows };
            if e <= l.count {
                names.push((hash[1], s));
                names.push((hash[2], e));
            }
        }
    }
    rf_util::sort::sort_by_key(&mut names, |n| n.1);
    Axis { tracks: vec![TrackSize::Auto; l.count].into(), names, repeat: None }
}

/// Put lent tracks in place: from the middle of each gap of the parent,
/// the subgrid's own gap is taken on both sides. `start`: the subgrid's
/// margin, border and padding at its start; `inner`: its content size.
fn fit_tracks(tracks: &mut [Track], l: &LentAxis, start: f32, inner: f32, gap: f32) {
    let n = tracks.len().min(l.tracks.len());
    let mid = |j: usize| (l.tracks[j].1 + l.tracks[j + 1].0) / 2.0;
    for (j, t) in tracks.iter_mut().enumerate().take(n) {
        let a = if j == 0 { 0.0 } else { mid(j - 1) + gap / 2.0 - start };
        let b = if j + 1 == n { inner } else { mid(j) - gap / 2.0 - start };
        t.pos = a;
        t.base = (b - a).max(0.0);
        t.limit = t.base;
    }
}

impl<'t, T: LayoutTree> Ctx<'t, T> {
    pub(super) fn grid(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        // (what this grid lends its subgrids holds while it runs)
        let mark = self.sub.lent.len();
        let out = self.grid_in(node, style, inp, mark);
        self.sub.lent.truncate(mark);
        out
    }

    fn grid_in(&mut self, node: T::NodeId, style: &Style, inp: Inputs, mark: usize) -> Output {
        // a subgrid asked for its items by the grid that sizes its tracks
        let ask = match self.sub.ask {
            Some((n, a)) if n == node => {
                self.sub.ask = None;
                Some(a)
            }
            _ => None,
        };
        let f = self.frame(node, style, &inp);
        if ask.is_none()
            && let Some(out) = f.early(&inp)
        {
            return out;
        }
        let bx = &f.bx;
        let gt = style.grid();
        // a subgrid: what its parent lends it
        let mine = match gt.extra.as_deref() {
            Some(e) if e.subgrid != 0 => self.sub.lent.iter().rev().find(|l| l.node == node).cloned(),
            _ => None,
        };
        let lent = |a: usize| mine.as_ref().and_then(|m| m.axes[a].as_ref());
        let mut gap = [san(style.gap.width).max(0.0), san(style.gap.height).max(0.0)];
        let own_gap = gt.extra.as_deref().map_or(0, |e| e.own_gap);
        // automatic repeats, line names and areas (nearly no grid has them)
        let mut cols = axis(gt, 0, f.inner.width.or(f.max_inner.width), gap[0], f.pct.width);
        let mut rows = axis(gt, 1, f.inner.height.or(f.max_inner.height), gap[1], f.pct.height);
        let areas = gt.extra.as_deref().map_or((0, 0), |e| (e.areas.columns, e.areas.rows));
        let mut explicit = [cols.tracks.len().max(areas.0), rows.tracks.len().max(areas.1)];
        for (a, ax) in [&mut cols, &mut rows].into_iter().enumerate() {
            if let Some(l) = lent(a) {
                *ax = lent_axis(gt, a, l);
                explicit[a] = l.count;
                if own_gap & (1 << a) == 0 {
                    gap[a] = l.gap;
                }
            }
        }
        let names = [cols.names, rows.names];
        let mut items = Vec::with_capacity(self.tree.child_count(node));
        let mut ordered = false;
        let mut subs = 0;
        let tree = self.tree;
        let (abs, hidden) = self.split(node, |c, cs| {
            ordered |= cs.order != 0;
            let it = GridItem::new(c, cs, style, f.pct.width, explicit, &names, tree.is_replaced(c));
            subs |= it.sub;
            items.push(it);
        });
        if ordered {
            rf_util::sort::sort_by_key(&mut items, |it: &GridItem<T::NodeId>| tree.st(it.node).order); // (stable)
        }
        // a subgrid makes no implicit tracks in its lent axes: the items
        // stay within its lines
        for a in 0..2 {
            if let Some(l) = lent(a) {
                let n = l.count as i32;
                for it in items.iter_mut() {
                    let (start, span) = &mut it.lines[a];
                    *span = (*span).min(n as u32);
                    if let Some(s) = start {
                        *s = (*s).clamp(0, n - *span as i32);
                    }
                }
            }
        }
        let (mut count, off) = place_items(&mut items, explicit, gt.auto_flow);
        for (a, c) in count.iter_mut().enumerate() {
            if let Some(l) = lent(a) {
                let n = l.count;
                for it in items.iter_mut().filter(|it| it.span[a].1 > n) {
                    let len = (it.span[a].1 - it.span[a].0).min(n);
                    it.span[a] = (n - len, n);
                }
                *c = n;
            }
        }
        let mut tracks = [make_tracks(&cols.tracks, &gt.auto_columns, off[0], count[0], f.pct.width), make_tracks(&rows.tracks, &gt.auto_rows, off[1], count[1], f.pct.height)];
        for (a, r) in [cols.repeat, rows.repeat].into_iter().enumerate() {
            if let Some((first, n, true)) = r {
                collapse(&mut tracks[a], &mut items, a, (first + off[a], n));
            }
        }
        let mut g = Grid { tracks, items, gap, lent: [false; 2] };
        // the margin, border and padding of a subgrid at the start and end
        // of each lent axis (in its own direction)
        let mut edges = [(0.0, 0.0); 2];
        for (a, edge) in edges.iter_mut().enumerate() {
            if let Some(l) = lent(a) {
                let (s, e) = match (a, style.rtl) {
                    (0, false) => (bx.left(), bx.bor.right + bx.pad.right),
                    (0, true) => (bx.bor.right + bx.pad.right, bx.left()),
                    _ => (bx.top(), bx.bor.bottom + bx.pad.bottom),
                };
                *edge = (l.margin.0 + s, l.margin.1 + e);
                if !l.tracks.is_empty() {
                    let inner = ax(f.inner, a).unwrap_or_else(|| l.tracks.last().map_or(0.0, |t| t.1) - edge.0 - edge.1).max(0.0);
                    fit_tracks(&mut g.tracks[a], l, edge.0, inner, g.gap[a]);
                    g.lent[a] = true;
                }
            }
        }
        if subs != 0 {
            self.lend(&g, style, &names, off);
        }
        if ask == Some(0)
            && let Some(l) = lent(0)
        {
            self.hand_over(node, &g, 0, l, edges[0]);
            return Output::ZERO;
        }

        // --- Columns --------------------------------------------------------
        // (CSS `normal` and `stretch` stretch the auto columns, `start` does not)
        let stretch_cols = style.justify_content == JustifyContent::Normal;
        let lim_w = (f.min_inner.width, f.max_inner.width);
        // (the items of the subgrids in this axis size its tracks too)
        let more = (subs & 1 != 0 && !g.lent[0]).then(|| self.gather(&g, 0));
        let more = more.as_deref();
        let inner_w = match f.inner.width {
            _ if g.lent[0] => f.inner.width.unwrap_or_else(|| total(&g.tracks[0], g.gap[0])),
            Some(w) => {
                self.size_tracks(&mut g, more, 0, Definite(w), lim_w, stretch_cols);
                w
            }
            None => {
                // Auto width: fit-content in definite space, else intrinsic.
                let probe = if let Definite(_) = f.avail.width { MaxContent } else { f.avail.width };
                self.size_tracks(&mut g, more, 0, probe, lim_w, stretch_cols);
                if let Definite(a) = f.avail.width
                    && total(&g.tracks[0], g.gap[0]) > a
                {
                    self.size_tracks(&mut g, more, 0, Definite(a), lim_w, stretch_cols);
                }
                let sized = total(&g.tracks[0], g.gap[0]);
                let w = clamp(sized, lim_w.0, lim_w.1);
                if (w - sized).abs() > EPS {
                    self.size_tracks(&mut g, more, 0, Definite(w), lim_w, stretch_cols);
                }
                w
            }
        };
        if inp.mode == Mode::Measure
            && ask.is_none()
            && let Some(h) = f.s.size.height
        {
            return Output::sized(Size { width: f.s.size.width.unwrap_or(inner_w + bx.pb.width), height: h });
        }
        if !g.lent[0] {
            position(&mut g.tracks[0], inner_w, g.gap[0], style.justify_content);
        }
        if subs & 1 != 0 {
            self.lend_tracks(&g, 0, mark);
        }
        for i in 0..g.items.len() {
            g.items[i].area[0] = area(&g.tracks[0], g.items[i].span[0]).1;
            g.items[i].size[0] = self.item_size(&g.items[i], 0);
        }
        if ask == Some(1)
            && let Some(l) = lent(1)
        {
            self.hand_over(node, &g, 1, l, edges[1]);
            return Output::ZERO;
        }

        // --- Rows -----------------------------------------------------------
        let lim_h = (f.min_inner.height, f.max_inner.height);
        let avail_h = match f.inner.height {
            Some(h) => Definite(h),
            None if f.avail.height == MinContent => MinContent,
            None => MaxContent,
        };
        if !g.lent[1] {
            let more = (subs & 2 != 0).then(|| self.gather(&g, 1));
            self.size_tracks(&mut g, more.as_deref(), 1, avail_h, lim_h, style.align_content == AlignContent::Stretch);
        }
        let inner_h = f.inner.height.unwrap_or_else(|| clamp(total(&g.tracks[1], g.gap[1]), lim_h.0, lim_h.1));
        let size = f.outer(Size { width: inner_w, height: inner_h });
        if inp.mode == Mode::Measure {
            return Output::sized(size);
        }
        if !g.lent[1] {
            position(&mut g.tracks[1], inner_h, g.gap[1], content_distribution(style.align_content));
        }
        if subs & 2 != 0 {
            self.lend_tracks(&g, 1, mark);
        }

        // --- Items ------------------------------------------------------------
        let mut ext = Extent::new(bx);
        let (left, top) = (bx.left(), bx.top());
        for i in 0..g.items.len() {
            let (_, ah) = area(&g.tracks[1], g.items[i].span[1]);
            g.items[i].area[1] = ah;
            g.items[i].size[1] = self.item_size(&g.items[i], 1);
        }
        // `align-self: baseline` in a row: the items of one row that start
        // there and span it alone line up their first baselines (CSS Box
        // Alignment 9.3); an item with no line of text has its baseline at
        // the bottom of its box. (The row is not made taller for it.)
        let mut shift = vec![0.0f32; g.items.len()];
        if g.items.iter().any(|it| it.align[1] == AlignItems::Baseline) {
            let mut base: Vec<(usize, f32)> = Vec::new();
            for (i, it) in g.items.iter().enumerate() {
                let (auto_s, auto_e) = it.auto_margins(1);
                if it.align[1] != AlignItems::Baseline || it.span[1].1 - it.span[1].0 != 1 || auto_s || auto_e {
                    continue;
                }
                let known = Size { width: Some(it.size[0]), height: Some(it.size[1]) };
                let parent = Size { width: Some(it.area[0]), height: Some(it.area[1]) };
                let avail = Size { width: Definite(it.size[0]), height: Definite(it.size[1]) };
                let b = self.compute(it.node, Inputs { baseline: true, ..Inputs::measure(known, parent, avail) }).baseline;
                base.push((i, it.m.v.top + b));
            }
            for &(i, b) in &base {
                let row = g.items[i].span[1].0;
                let most = base.iter().filter(|(j, _)| g.items[*j].span[1].0 == row).map(|p| p.1).fold(0.0, f32::max);
                shift[i] = most - b;
            }
        }
        for (i, &shift) in shift.iter().enumerate() {
            let (y0, _) = area(&g.tracks[1], g.items[i].span[1]);
            let it = &g.items[i];
            let x0 = g.tracks[0][it.span[0].0].pos;
            let mut pos = [0.0; 2];
            let mut extra_end = [0.0; 2];
            // right to left: the columns, and an item in its area, start at the right
            let rtl = style.rtl;
            for a in 0..2 {
                let (mut auto_s, mut auto_e) = it.auto_margins(a);
                if a == 0 && rtl {
                    (auto_s, auto_e) = (auto_e, auto_s);
                }
                let (o, es, ee) = align_box(it.area[a] - it.size[a] - it.msum[a], it.align[a], auto_s, auto_e);
                pos[a] = o + es;
                extra_end[a] = ee;
            }
            let x = if rtl { left + inner_w - x0 - pos[0] - it.m.v.right - it.size[0] } else { left + x0 + pos[0] + it.m.v.left };
            let y = top + y0 + pos[1] + it.m.v.top + shift;
            let size = Size { width: it.size[0], height: it.size[1] };
            let known = Size { width: Some(size.width), height: Some(size.height) };
            let parent = Size { width: Some(it.area[0]), height: Some(it.area[1]) };
            let avail = Size { width: Definite(size.width), height: Definite(size.height) };
            let out = self.compute(it.node, Inputs { mode: Mode::Layout, ..Inputs::measure(known, parent, avail) });
            let margin_end = (it.m.v.right + extra_end[0], it.m.v.bottom + extra_end[1]);
            self.place(it.node, x, y, out, Some(margin_end), &mut ext);
        }
        // The tracks themselves count as content too (for scrolling).
        let end = |tracks: &[Track]| tracks.last().map_or(0.0, |t| t.pos + t.base);
        ext.add(left, top, Size { width: end(&g.tracks[0]), height: end(&g.tracks[1]) }, 0.0, 0.0);
        let content = self.finish(ext, abs, hidden, size, bx, StaticIn::Grid(style));
        Output { size, content, ..Output::ZERO }
    }

    /// The CSS Grid track sizing algorithm (section 11.3 - 11.8) for one axis
    /// (0 = columns, 1 = rows). `avail` is the content-box size of that axis,
    /// `lim` the container's min / max content-box size.
    /// `more`: the items to size them with, when they are not the grid's
    /// own items (with subgrids, see `gather`).
    fn size_tracks(
        &mut self,
        g: &mut Grid<T::NodeId>,
        more: Option<&[GridItem<T::NodeId>]>,
        a: usize,
        avail: AvailableSpace,
        lim: (Option<f32>, Option<f32>),
        stretch: bool,
    ) {
        let Grid { items, tracks, gap, .. } = g;
        let items: &[GridItem<T::NodeId>] = more.unwrap_or(items);
        let tracks = &mut tracks[a][..];
        let gap = gap[a];
        if tracks.is_empty() {
            return;
        }
        // 11.4 Initialize track sizes.
        for t in tracks.iter_mut() {
            t.base = if let Sz::Fixed(v) = t.min { v } else { 0.0 };
            t.limit = if let Sz::Fixed(v) = t.max { v.max(t.base) } else { f32::INFINITY };
            t.planned = 0.0;
        }

        // 11.5 step 2: items that span one track.
        let mut spanning = Vec::new(); // spanning items that cross no flexible track
        let mut flexed = Vec::new(); // items that cross a flexible track
        for (i, it) in items.iter().enumerate() {
            let (s, e) = it.span[a];
            let crosses_fr = tracks[s..e].iter().any(|t| t.fr().is_some());
            if crosses_fr {
                flexed.push(i);
            }
            if e - s > 1 {
                if !crosses_fr {
                    spanning.push(i);
                }
                continue;
            }
            let (min, max) = (tracks[s].min, tracks[s].max);
            if min.intrinsic() {
                let kind = match (min, avail) {
                    (Sz::MinContent, _) | (Sz::Auto, MinContent) => Kind::MinContent,
                    (Sz::MaxContent, _) | (Sz::Auto, MaxContent) => Kind::MaxContent,
                    _ => Kind::Minimum,
                };
                let c = self.contribution(it, a, kind, tracks);
                tracks[s].base = tracks[s].base.max(c);
            }
            if max.intrinsic() {
                let c = self.contribution(
                    it,
                    a,
                    if max == Sz::MinContent { Kind::MinContent } else { Kind::MaxContent },
                    tracks,
                );
                let t = &mut tracks[s];
                t.limit = if t.limit.is_finite() { t.limit.max(c) } else { c };
            }
        }
        for t in tracks.iter_mut() {
            if t.limit < t.base {
                t.limit = t.base;
            }
        }
        // 11.5 step 3: spanning items, smallest span first.
        rf_util::sort::sort_by_key(&mut spanning, |&i| items[i].span[a].1 - items[i].span[a].0);
        for group in spanning
            .chunk_by(|&x, &y| items[x].span[a].1 - items[x].span[a].0 == items[y].span[a].1 - items[y].span[a].0)
        {
            self.grow_for(items, tracks, gap, a, group, avail, false);
        }
        // 11.5 step 4: items crossing flexible tracks, all together.
        self.grow_for(items, tracks, gap, a, &flexed, avail, true);
        // 11.5 step 5: tracks that still have no limit get their base size.
        for t in tracks.iter_mut() {
            if !t.limit.is_finite() {
                t.limit = t.base;
            }
            // fit-content(): no wider than the limit, unless the minimum needs it
            if let Some(cap) = t.fit {
                t.limit = t.limit.min(cap).max(t.base);
            }
        }

        // 11.6 Maximize tracks.
        match avail {
            Definite(space) => {
                let free = space - total(tracks, gap);
                if free > EPS {
                    grow_bases(tracks, free, |_| true, |t| t.limit - t.base);
                }
            }
            MaxContent => tracks.iter_mut().for_each(|t| t.base = t.limit),
            MinContent => {}
        }

        // 11.7 Expand flexible tracks.
        if tracks.iter().any(|t| t.fr().is_some()) {
            let gaps = gap * (tracks.len() - 1) as f32;
            let fr = match avail {
                MinContent => 0.0,
                Definite(space) => find_fr(tracks, space - gaps),
                MaxContent => {
                    let mut fr = tracks
                        .iter()
                        .filter_map(|t| t.fr().map(|f| if f > 1.0 { t.base / f } else { t.base }))
                        .fold(0.0, f32::max);
                    for &i in &flexed {
                        let it = &items[i];
                        let (s, e) = it.span[a];
                        let c = self.contribution(it, a, Kind::MaxContent, tracks);
                        fr = fr.max(find_fr(&mut tracks[s..e], c - gap * (e - s - 1) as f32));
                    }
                    // Keep the grid within the container's min / max size.
                    let size_at = |tracks: &[Track], fr: f32| -> f32 {
                        tracks.iter().map(|t| t.fr().map_or(t.base, |f| t.base.max(fr * f))).sum::<f32>() + gaps
                    };
                    if let Some(m) = lim.0
                        && size_at(tracks, fr) < m
                    {
                        fr = find_fr(tracks, m - gaps);
                    } else if let Some(m) = lim.1
                        && size_at(tracks, fr) > m
                    {
                        fr = find_fr(tracks, m - gaps);
                    }
                    fr
                }
            };
            for t in tracks.iter_mut() {
                if let Some(f) = t.fr() {
                    t.base = t.base.max(fr * f);
                    t.limit = t.limit.max(t.base);
                }
            }
        }

        // 11.8 Stretch auto tracks.
        if stretch {
            let target = match avail {
                Definite(s) => Some(s),
                _ => lim.0,
            };
            if let Some(target) = target {
                let free = target - total(tracks, gap);
                if free > EPS && tracks.iter().any(|t| t.max == Sz::Auto) {
                    grow_bases(tracks, free, |t| t.max == Sz::Auto, |_| f32::INFINITY);
                }
            }
        }
    }

    /// CSS Grid 11.5 steps 3 and 4 for one group of items: grow base sizes
    /// and growth limits so the items' contributions fit. With `flex`, only
    /// flexible tracks grow (by flex factor) and only base sizes change.
    #[allow(clippy::too_many_arguments)]
    fn grow_for(
        &mut self,
        items: &[GridItem<T::NodeId>],
        tracks: &mut [Track],
        gap: f32,
        a: usize,
        group: &[usize],
        avail: AvailableSpace,
        flex: bool,
    ) {
        let constrained = !matches!(avail, Definite(_));
        for step in 0..if flex { 3 } else { 5 } {
            let to_limit = step >= 3;
            let kind = match step {
                0 if constrained => Kind::MinContent,
                0 => Kind::Minimum,
                1 | 3 => Kind::MinContent,
                _ => Kind::MaxContent,
            };
            let pick = move |t: &Track| {
                (!flex || t.fr().is_some())
                    && match step {
                        0 => t.min.intrinsic(),
                        1 => matches!(t.min, Sz::MinContent | Sz::MaxContent),
                        2 => t.min == Sz::MaxContent || (t.min == Sz::Auto && avail == MaxContent),
                        3 => t.max.intrinsic(),
                        _ => matches!(t.max, Sz::Auto | Sz::MaxContent),
                    }
            };
            let mut any = false;
            for &i in group {
                let it = &items[i];
                let (s, e) = it.span[a];
                // Single-span items were handled in step 2.
                if e - s < 2 || !tracks[s..e].iter().any(pick) {
                    continue;
                }
                let need = self.contribution(it, a, kind, tracks);
                spread(&mut tracks[s..e], need, gap * (e - s - 1) as f32, to_limit, &pick, flex);
                any = true;
            }
            if any {
                commit(tracks, to_limit);
            }
        }
    }

    /// Inputs to measure an item's height once its width is known.
    fn row_inputs(it: &GridItem<T::NodeId>) -> Inputs {
        Inputs::measure(
            Size { width: Some(it.size[0]), height: None },
            Size { width: Some(it.area[0]), height: None },
            Size { width: Definite(it.size[0]), height: MaxContent },
        )
    }

    /// Outer (margin-box) size contribution of an item along axis `a`
    /// (CSS Grid 11.5, "min-content / max-content / minimum contribution").
    fn contribution(&mut self, it: &GridItem<T::NodeId>, a: usize, kind: Kind, tracks: &[Track]) -> f32 {
        if it.sub == HOLLOW {
            return it.msum[a];
        }
        let outer = |v: f32| v.max(ax(it.pb, a)) + it.msum[a];
        let kind = if kind == Kind::Minimum {
            let cs = self.tree.st(it.node);
            let (s, e) = it.span[a];
            let spanned = &tracks[s..e];
            if resolve(ax(cs.size, a), None).is_some() {
                Kind::MinContent // a set size: the minimum is that size
            } else if ax(cs.min_size, a) == Dimension::MaxContent {
                Kind::MaxContent // a minimum that is a size of the content
            } else if ax(cs.min_size, a).is_intrinsic() {
                Kind::MinContent
            } else if let Some(m) = resolve(ax(cs.min_size, a), None) {
                return outer(m);
            } else if cs.overflow == Overflow::Visible
                && spanned.iter().any(|t| t.min == Sz::Auto)
                && (e - s == 1 || !spanned.iter().any(|t| t.fr().is_some()))
            {
                Kind::MinContent // automatic minimum size = content size
            } else {
                return outer(0.0);
            }
        } else {
            kind
        };
        let inp = if a == 0 {
            let mode = if kind == Kind::MinContent { MinContent } else { MaxContent };
            Inputs::measure(NONE, NONE, Size { width: mode, height: MaxContent })
        } else {
            Self::row_inputs(it)
        };
        ax(self.compute(it.node, inp).size, a) + it.msum[a]
    }

    /// Final border-box size of an item along axis `a`, inside its area:
    /// the set size, else stretched, else fit-content.
    fn item_size(&mut self, it: &GridItem<T::NodeId>, a: usize) -> f32 {
        // a subgrid fills its area in its lent axes, whatever its size and alignment
        if it.sub & (1 << a) != 0 {
            return (it.area[a] - it.msum[a]).max(ax(it.pb, a));
        }
        let cs = self.tree.st(it.node);
        let known = if a == 0 { NONE } else { Size { width: Some(it.size[0]), height: None } };
        let area = Size { width: Some(it.area[0]), height: (a == 1).then_some(it.area[1]) };
        let limits = self.content_limits(it.node, cs, known, area, Definite(it.area[0]), 0);
        let s = node_sizes(cs, known, area, it.pb, 0, limits.as_ref());
        if let Some(v) = ax(s.size, a) {
            return v;
        }
        let (auto_s, auto_e) = it.auto_margins(a);
        // (a size taken from the content is a size: no stretching)
        if it.align[a] == AlignItems::Stretch && !auto_s && !auto_e && !ax(cs.size, a).is_intrinsic() {
            return clamp(it.area[a] - it.msum[a], ax(s.min, a), ax(s.max, a)).max(ax(it.pb, a));
        }
        if a == 0 {
            let room = (it.area[0] - it.msum[0]).max(0.0);
            let parent = Size { width: area.width, height: None };
            let w = self.compute(it.node, Inputs::measure(NONE, parent, Size { width: Definite(room), height: MaxContent })).size.width;
            // (text that wraps in the room makes the item as wide as the room)
            return self.fit_width(it.node, w, room, None, parent, MaxContent).unwrap_or(w);
        }
        ax(self.compute(it.node, Self::row_inputs(it)).size, a)
    }

    /// Lend the subgrids among the items of `g` what they need of its
    /// axes (see [`Subs`]); `names` and `off` as in `grid`.
    fn lend(&mut self, g: &Grid<T::NodeId>, style: &Style, names: &[Vec<(u32, usize)>; 2], off: [usize; 2]) {
        for it in g.items.iter().filter(|it| it.sub != 0) {
            let cs = self.tree.style(it.node);
            let axes = [0, 1].map(|a| {
                if it.sub & (1 << a) == 0 {
                    return None;
                }
                let (first, end) = it.span[a];
                let count = end - first;
                let flip = a == 0 && cs.rtl != style.rtl;
                let names = names[a]
                    .iter()
                    .filter_map(|&(h, l)| {
                        let l = l + off[a];
                        (first..=end).contains(&l).then_some((h, if flip { end - l } else { l - first }))
                    })
                    .collect();
                let m = &it.m.v;
                let margin = match (a, cs.rtl) {
                    (0, false) => (m.left, m.right),
                    (0, true) => (m.right, m.left),
                    _ => (m.top, m.bottom),
                };
                Some(LentAxis { first, count, flip, gap: g.gap[a], margin, names, tracks: Vec::new() })
            });
            self.sub.lent.push(Lent { node: it.node, axes });
        }
    }

    /// Lend the sizes of the tracks of axis `a`, once they are placed, to
    /// the subgrids `g` lends to (the entries from `mark` on).
    fn lend_tracks(&mut self, g: &Grid<T::NodeId>, a: usize, mark: usize) {
        let t = &g.tracks[a];
        for l in self.sub.lent[mark..].iter_mut().filter_map(|l| l.axes[a].as_mut()) {
            let (s0, e0) = (l.first, l.first + l.count);
            let start = t[s0].pos;
            let end = t[e0 - 1].pos + t[e0 - 1].base;
            l.tracks = (0..l.count)
                .map(|j| {
                    if l.flip {
                        let k = e0 - 1 - j;
                        (end - (t[k].pos + t[k].base), end - t[k].pos)
                    } else {
                        let k = s0 + j;
                        (t[k].pos - start, t[k].pos + t[k].base - start)
                    }
                })
                .collect();
        }
    }

    /// The items that size the tracks of axis `a` of `g`: its own, but for
    /// a subgrid in that axis its items instead (and so on down).
    fn gather(&mut self, g: &Grid<T::NodeId>, a: usize) -> Vec<GridItem<T::NodeId>> {
        let from = self.sub.items.len();
        self.take_items(g, a);
        self.sub.items.split_off(from)
    }

    /// Push the items of `gather` to `self.sub.items`.
    fn take_items(&mut self, g: &Grid<T::NodeId>, a: usize) {
        for it in &g.items {
            if it.sub & (1 << a) == 0 {
                self.sub.items.push(it.clone());
                continue;
            }
            // (its width is known when rows are sized)
            let inp = if a == 0 { Inputs::measure(NONE, NONE, Size { width: MaxContent, height: MaxContent }) } else { Self::row_inputs(it) };
            self.sub.ask = Some((it.node, a));
            self.grid(it.node, self.tree.style(it.node), inp);
            self.sub.ask = None;
        }
    }

    /// A subgrid hands its items for axis `a` to its parent: as items of
    /// the parent, with its margin, border and padding (`edges`) as an
    /// extra margin at its edges, and half the difference of the gaps
    /// between them. An edge with no item gets a stand-in with no content.
    fn hand_over(&mut self, node: T::NodeId, g: &Grid<T::NodeId>, a: usize, l: &LentAxis, edges: (f32, f32)) {
        let from = self.sub.items.len();
        self.take_items(g, a);
        let n = l.count;
        let mine = &self.sub.items[from..];
        let (at_start, at_end) = (mine.iter().any(|it| it.span[a].0 == 0), mine.iter().any(|it| it.span[a].1 == n));
        if mine.is_empty() {
            self.sub.items.push(GridItem::hollow(node, a, (0, n)));
        } else {
            if !at_start {
                self.sub.items.push(GridItem::hollow(node, a, (0, 1)));
            }
            if !at_end {
                self.sub.items.push(GridItem::hollow(node, a, (n - 1, n)));
            }
        }
        let half = (g.gap[a] - l.gap) / 2.0;
        for it in &mut self.sub.items[from..] {
            let (b, e) = it.span[a];
            it.msum[a] += if b == 0 { edges.0 } else { half } + if e == n { edges.1 } else { half };
            it.span[a] = if l.flip { (l.first + n - e, l.first + n - b) } else { (l.first + b, l.first + e) };
        }
    }
}
