//! Carets, hit testing and selections in mixed-direction text: layouts
//! that have [`BidiRun`]s. Text that is all left to right never gets here
//! (but for `hit` and `line_range`, which serve both kinds).
//!
//! A run is a piece of a line with one direction. Its glyphs go from left
//! to right; in a right-to-left run the clusters go down. A caret unit is
//! a group of glyphs with one cluster, and the first glyph of a unit is at
//! the unit's left edge.

use crate::{BidiRun, LineInfo, PositionedGlyph, TextLayout};

pub(crate) fn line_runs(l: &TextLayout, line: usize) -> &[BidiRun] {
    let a = l.runs.partition_point(|r| r.line < line);
    let b = a + l.runs[a..].partition_point(|r| r.line == line);
    &l.runs[a..b]
}

fn glyphs<'a>(l: &'a TextLayout, r: &BidiRun) -> &'a [PositionedGlyph] {
    l.glyphs.get(r.glyph_start..r.glyph_end).unwrap_or(&[])
}

/// The x where a run ends in text order: its right edge, or its left edge
/// when it runs right to left.
fn run_end_x(r: &BidiRun) -> f32 {
    if r.is_rtl() { r.x } else { r.x + r.width }
}

/// The x in run `r` of the edge before the caret unit that holds byte
/// `offset` (the unit's left edge, or its right edge in a right-to-left
/// run). An offset at or past the run's end gives the end of the run.
fn run_edge(l: &TextLayout, r: &BidiRun, offset: usize) -> f32 {
    let gl = glyphs(l, r);
    if offset >= r.end || gl.is_empty() {
        return run_end_x(r);
    }
    if r.is_rtl() {
        // the first glyph of the unit, then the first glyph after the unit
        let k = gl.partition_point(|g| g.cluster > offset);
        let Some(first) = gl.get(k) else { return run_end_x(r) };
        let after = k + gl[k..].partition_point(|g| g.cluster == first.cluster);
        gl.get(after).map_or(r.x + r.width, |g| g.x)
    } else {
        let k = gl.partition_point(|g| g.cluster <= offset);
        if k == 0 {
            return r.x;
        }
        let c = gl[k - 1].cluster;
        gl[gl.partition_point(|g| g.cluster < c)].x
    }
}

pub(crate) fn caret(l: &TextLayout, offset: usize) -> (f32, f32, f32) {
    if l.lines.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let offset = offset.min(l.text_len);
    let li = l.lines.partition_point(|ln| ln.start <= offset).saturating_sub(1);
    let line = &l.lines[li];
    (caret_on(l, li, offset), line.top, line.height)
}

/// The caret x of `offset` on line `li`.
fn caret_on(l: &TextLayout, li: usize, offset: usize) -> f32 {
    let line = &l.lines[li];
    let runs = line_runs(l, li);
    match runs.iter().find(|r| r.start <= offset && offset < r.end) {
        None if offset >= line.end => line.end_x(),
        None => line.start_x(),
        Some(r) => {
            // Between two runs the caret has two places. The run with the
            // lower level wins.
            let before = if offset == r.start { runs.iter().find(|p| p.end == offset) } else { None };
            match before {
                Some(p) if p.level < r.level => run_end_x(p),
                _ => run_edge(l, r, offset),
            }
        }
    }
}

fn soft(l: &TextLayout, li: usize) -> bool {
    l.lines.get(li + 1).is_some_and(|n| n.start == l.lines[li].end)
}

/// The line at height `y` (clamped to the first and last).
fn line_at(l: &TextLayout, y: f32) -> usize {
    l.lines.partition_point(|ln| ln.top + ln.height <= y).min(l.lines.len() - 1)
}

/// See [`TextLayout::hit`].
pub(crate) fn hit(l: &TextLayout, x: f32, y: f32) -> (usize, bool) {
    if l.lines.is_empty() {
        return (0, false);
    }
    let li = line_at(l, y);
    let line = &l.lines[li];
    let wraps = soft(l, li);
    if l.runs.is_empty() {
        if wraps && x >= line.end_x() {
            return (line.end, true);
        }
        return (crate::layout::hit_test(l, x, y), false);
    }
    let at = hit_line(l, li, x).min(line.end);
    (at, wraps && at == line.end)
}

pub(crate) fn hit_test(l: &TextLayout, x: f32, y: f32) -> usize {
    if l.lines.is_empty() {
        return 0;
    }
    let li = line_at(l, y);
    let line = &l.lines[li];
    let at = hit_line(l, li, x).min(line.end);
    if at == line.end && soft(l, li) {
        // the end of a wrapped line belongs to the next line
        return last_unit(l, li, line);
    }
    at
}

/// The start of the last caret unit of a line, in text order.
fn last_unit(l: &TextLayout, li: usize, line: &LineInfo) -> usize {
    line_runs(l, li)
        .iter()
        .filter_map(|r| {
            let gl = glyphs(l, r);
            if r.is_rtl() { gl.first() } else { gl.last() }
        })
        .map(|g| g.cluster)
        .max()
        .unwrap_or(line.start)
}

/// The byte offset of the caret place of line `li` closest to `x`. It can
/// be past the line's end (`usize::MAX` after the end of the paragraph).
fn hit_line(l: &TextLayout, li: usize, x: f32) -> usize {
    let runs = line_runs(l, li);
    let (at, edge) = hit_edge(l, li, x);
    // Where two runs meet, two offsets share one edge and the caret of
    // only one of them is drawn there. Take that one, so the caret shows
    // where the user pointed.
    let shown = |o: usize| (caret_on(l, li, o.min(l.lines[li].end)) - edge).abs() < 0.01;
    if shown(at) {
        return at;
    }
    runs.iter().flat_map(|r| [r.start, r.end]).find(|&o| shown(o)).unwrap_or(at)
}

/// The offset of the unit edge of line `li` closest to `x`, and the x of
/// that edge.
fn hit_edge(l: &TextLayout, li: usize, x: f32) -> (usize, f32) {
    let runs = line_runs(l, li);
    let Some(r) = runs.iter().find(|r| x < r.x + r.width).or(runs.last()) else { return (l.lines[li].start, 0.0) };
    let gl = glyphs(l, r);
    // walk the units from the left: [k, next) are the glyphs of one unit
    let mut k = 0;
    // the cluster of the unit to the left of the one at `k`
    let mut left = None;
    while k < gl.len() {
        let c = gl[k].cluster;
        let next = k + gl[k..].iter().take_while(|g| g.cluster == c).count();
        let right = gl.get(next).map_or(r.x + r.width, |g| g.x);
        if x < right || next == gl.len() {
            let left_half = x < (gl[k].x + right) * 0.5;
            let edge = if left_half { gl[k].x } else { right };
            let at = if r.is_rtl() {
                // the text goes on to the left
                if left_half { left.unwrap_or(r.end) } else { c }
            } else if left_half {
                c
            } else {
                gl.get(next).map_or(r.end, |g| g.cluster)
            };
            return (at, edge);
        }
        left = Some(c);
        k = next;
    }
    (r.start, r.x)
}

/// See [`TextLayout::line_range`].
pub(crate) fn line_range(l: &TextLayout, li: usize, from: usize, to: usize, emit: &mut dyn FnMut(f32, f32)) {
    let Some(line) = l.lines.get(li) else { return };
    let (from, to) = (from.max(line.start), to.min(line.end));
    if from >= to {
        return;
    }
    if l.runs.is_empty() {
        let x0 = crate::layout::caret(l, from).0;
        // a wrapped line selected to its end: up to its last letter
        let x1 = if to >= line.end && soft(l, li) { line.end_x().max(x0) } else { crate::layout::caret_on(l, li, to) };
        if x1 > x0 {
            emit(x0, x1);
        }
        return;
    }
    for r in line_runs(l, li) {
        let (a, b) = (from.max(r.start), to.min(r.end));
        if a >= b {
            continue;
        }
        let (e0, e1) = (run_edge(l, r, a), run_edge(l, r, b));
        if e0 != e1 {
            emit(e0.min(e1), e0.max(e1));
        }
    }
}
