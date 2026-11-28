//! Grid layout: a subset of CSS Grid Layout Level 1.
//!
//! Supported:
//! - explicit tracks: px, %, fr, auto, min-content, max-content, minmax();
//! - implicit tracks sized by `grid_auto_rows` / `grid_auto_columns`, also
//!   before the explicit grid when negative lines reach past it;
//! - placement by line numbers (negative counts from the end) and spans;
//! - auto-placement (section 8.5) in row or column flow, sparse or dense;
//! - gaps, the track sizing algorithm (section 11), content distribution
//!   (`justify_content` / `align_content`) and self alignment
//!   (`justify_items` / `justify_self`, `align_items` / `align_self`).
//!
//! - named lines, `grid-template-areas` (an area names the lines at its
//!   edges `name-start` and `name-end`), `repeat(auto-fill | auto-fit)`
//!   and `fit-content()`.
//!
//! Not supported: subgrid, baseline alignment, `span name`.
//!
//! Notes:
//! - `JustifyContent::FlexStart` (the default) stands for CSS `normal`, which
//!   stretches `auto` columns to fill the grid. `AlignContent::Stretch` (the
//!   default) does the same for rows.
//! - Item margins in percent resolve against the grid's content width (like
//!   flex), not against the grid area.
//! - An absolutely positioned child is placed against the grid's padding box,
//!   ignoring its grid placement.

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

struct GridItem<N> {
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
}

impl<N> GridItem<N> {
    fn new(node: N, cs: &Style, grid: &Style, base_w: Option<f32>, explicit: [usize; 2], names: &[Vec<(u32, usize)>; 2]) -> GridItem<N> {
        let m = margins(cs, base_w);
        GridItem {
            node,
            lines: [resolve_lines(cs.grid_column, explicit[0], &names[0]), resolve_lines(cs.grid_row, explicit[1], &names[1])],
            span: [(0, 1); 2],
            msum: [m.v.left + m.v.right, m.v.top + m.v.bottom],
            m,
            pb: box_edges(cs, base_w).pb,
            align: [self_align(cs.justify_self, grid.grid().justify_items), self_align(cs.align_self, grid.align_items)],
            size: [0.0; 2],
            area: [0.0; 2],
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
    names.sort_by_key(|n| n.1);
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
}

impl<'t, T: LayoutTree> Ctx<'t, T> {
    pub(super) fn grid(&mut self, node: T::NodeId, style: &Style, inp: Inputs) -> Output {
        let f = self.frame(node, style, &inp);
        if let Some(out) = f.early(&inp) {
            return out;
        }
        let bx = &f.bx;
        let gt = style.grid();
        let gap = [san(style.gap.width).max(0.0), san(style.gap.height).max(0.0)];
        // automatic repeats, line names and areas (nearly no grid has them)
        let cols = axis(gt, 0, f.inner.width.or(f.max_inner.width), gap[0], f.pct.width);
        let rows = axis(gt, 1, f.inner.height.or(f.max_inner.height), gap[1], f.pct.height);
        let areas = gt.extra.as_deref().map_or((0, 0), |e| (e.areas.columns, e.areas.rows));
        let explicit = [cols.tracks.len().max(areas.0), rows.tracks.len().max(areas.1)];
        let names = [cols.names, rows.names];
        let mut items = Vec::with_capacity(self.tree.child_count(node));
        let mut ordered = false;
        let (abs, hidden) = self.split(node, |c, cs| {
            ordered |= cs.order != 0;
            items.push(GridItem::new(c, cs, style, f.pct.width, explicit, &names));
        });
        if ordered {
            let tree = self.tree;
            items.sort_by_key(|it: &GridItem<T::NodeId>| tree.style(it.node).order); // (stable)
        }
        let (count, off) = place_items(&mut items, explicit, gt.auto_flow);
        let mut tracks = [make_tracks(&cols.tracks, &gt.auto_columns, off[0], count[0], f.pct.width), make_tracks(&rows.tracks, &gt.auto_rows, off[1], count[1], f.pct.height)];
        for (a, r) in [cols.repeat, rows.repeat].into_iter().enumerate() {
            if let Some((first, n, true)) = r {
                collapse(&mut tracks[a], &mut items, a, (first + off[a], n));
            }
        }
        let mut g = Grid { tracks, items, gap };

        // --- Columns --------------------------------------------------------
        // `FlexStart` is the default and stands for CSS `normal` (= stretch).
        let stretch_cols = style.justify_content == JustifyContent::FlexStart;
        let lim_w = (f.min_inner.width, f.max_inner.width);
        let inner_w = match f.inner.width {
            Some(w) => {
                self.size_tracks(&mut g, 0, Definite(w), lim_w, stretch_cols);
                w
            }
            None => {
                // Auto width: fit-content in definite space, else intrinsic.
                let probe = if let Definite(_) = f.avail.width { MaxContent } else { f.avail.width };
                self.size_tracks(&mut g, 0, probe, lim_w, stretch_cols);
                if let Definite(a) = f.avail.width
                    && total(&g.tracks[0], g.gap[0]) > a
                {
                    self.size_tracks(&mut g, 0, Definite(a), lim_w, stretch_cols);
                }
                let sized = total(&g.tracks[0], g.gap[0]);
                let w = clamp(sized, lim_w.0, lim_w.1);
                if (w - sized).abs() > EPS {
                    self.size_tracks(&mut g, 0, Definite(w), lim_w, stretch_cols);
                }
                w
            }
        };
        if inp.mode == Mode::Measure
            && let Some(h) = f.s.size.height
        {
            return Output::sized(Size { width: f.s.size.width.unwrap_or(inner_w + bx.pb.width), height: h });
        }
        position(&mut g.tracks[0], inner_w, g.gap[0], style.justify_content);
        for i in 0..g.items.len() {
            g.items[i].area[0] = area(&g.tracks[0], g.items[i].span[0]).1;
            g.items[i].size[0] = self.item_size(&g.items[i], 0);
        }

        // --- Rows -----------------------------------------------------------
        let lim_h = (f.min_inner.height, f.max_inner.height);
        let avail_h = match f.inner.height {
            Some(h) => Definite(h),
            None if f.avail.height == MinContent => MinContent,
            None => MaxContent,
        };
        self.size_tracks(&mut g, 1, avail_h, lim_h, style.align_content == AlignContent::Stretch);
        let inner_h = f.inner.height.unwrap_or_else(|| clamp(total(&g.tracks[1], g.gap[1]), lim_h.0, lim_h.1));
        let size = f.outer(Size { width: inner_w, height: inner_h });
        if inp.mode == Mode::Measure {
            return Output::sized(size);
        }
        position(&mut g.tracks[1], inner_h, g.gap[1], content_distribution(style.align_content));

        // --- Items ------------------------------------------------------------
        let mut ext = Extent::new(bx);
        let (left, top) = (bx.left(), bx.top());
        for i in 0..g.items.len() {
            let (y0, ah) = area(&g.tracks[1], g.items[i].span[1]);
            g.items[i].area[1] = ah;
            g.items[i].size[1] = self.item_size(&g.items[i], 1);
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
            let y = top + y0 + pos[1] + it.m.v.top;
            let size = Size { width: it.size[0], height: it.size[1] };
            let known = Size { width: Some(size.width), height: Some(size.height) };
            let parent = Size { width: Some(it.area[0]), height: Some(it.area[1]) };
            let avail = Size { width: Definite(size.width), height: Definite(size.height) };
            let out = self.compute(it.node, Inputs { mode: Mode::Layout, ..Inputs::measure(known, parent, avail) });
            let margin_end = (it.m.v.right + extra_end[0], it.m.v.bottom + extra_end[1]);
            self.place(it.node, x, y, out, margin_end, &mut ext);
        }
        // The tracks themselves count as content too (for scrolling).
        let end = |tracks: &[Track]| tracks.last().map_or(0.0, |t| t.pos + t.base);
        ext.add(left, top, Size { width: end(&g.tracks[0]), height: end(&g.tracks[1]) }, 0.0, 0.0);
        let content = self.finish(ext, abs, hidden, size, bx, None);
        Output { size, content, ..Output::ZERO }
    }

    /// The CSS Grid track sizing algorithm (section 11.3 - 11.8) for one axis
    /// (0 = columns, 1 = rows). `avail` is the content-box size of that axis,
    /// `lim` the container's min / max content-box size.
    fn size_tracks(
        &mut self,
        g: &mut Grid<T::NodeId>,
        a: usize,
        avail: AvailableSpace,
        lim: (Option<f32>, Option<f32>),
        stretch: bool,
    ) {
        let Grid { items, tracks, gap } = g;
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
        spanning.sort_by_key(|&i| items[i].span[a].1 - items[i].span[a].0);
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
        let outer = |v: f32| v.max(ax(it.pb, a)) + it.msum[a];
        let kind = if kind == Kind::Minimum {
            let cs = self.tree.style(it.node);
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
        let cs = self.tree.style(it.node);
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
        let inp = if a == 0 {
            let room = (it.area[0] - it.msum[0]).max(0.0);
            Inputs::measure(
                NONE,
                Size { width: area.width, height: None },
                Size { width: Definite(room), height: MaxContent },
            )
        } else {
            Self::row_inputs(it)
        };
        ax(self.compute(it.node, inp).size, a)
    }
}
