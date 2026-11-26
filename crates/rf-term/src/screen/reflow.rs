//! Reflow: soft-wrapped lines are wrapped again at a new width, as kitty,
//! wezterm and ghostty do.
//!
//! Rows marked [`Row::wrapped`] continue on the next row: together they are
//! one logical line. A logical line is cut into rows of the new width; hard
//! line ends stay. Trailing empty default cells of a line are dropped
//! first (a coloured background to the edge stays). A wide character that
//! does not fit at the end of a row goes to the next one and leaves a
//! [`flags::WRAP_PAD`] cell.
//!
//! Points (the cursor, image anchors) are given as (row, column) in the old
//! rows and come back as (row, column) in the new ones. A point past the
//! end of its line keeps its distance from the end; its column may then be
//! `cols` or more (the caller clamps it).

use crate::cell::{Cell, Row, flags};

/// A place in the text, as (row, column).
pub(super) type Point = (usize, usize);

/// Wrap `rows` again to `cols` columns. `points` are moved along.
pub(super) fn reflow(rows: Vec<Row>, cols: usize, points: &mut [Point]) -> Vec<Row> {
    let cols = cols.max(1);
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    // the points sorted by row, so each line finds its own quickly
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by_key(|&i| points[i]);
    let mut next_point = 0;
    let mut line: Vec<Cell> = Vec::new();
    // The cluster texts of the line: a cluster cell of `line` holds its
    // index here in `ch` (as a number) until it lands in a new row.
    let mut texts: Vec<Box<str>> = Vec::new();
    // points of the current line: (index in `points`, offset in the line)
    let mut line_points: Vec<(usize, usize)> = Vec::new();
    let mut rows = rows.into_iter().enumerate().peekable();
    while let Some((i, row)) = rows.next() {
        let offset = line.len();
        while next_point < order.len() && points[order[next_point]].0 == i {
            let p = order[next_point];
            line_points.push((p, offset + points[p].1));
            next_point += 1;
        }
        if row.wrapped && rows.peek().is_some() {
            let mut cells = row.cells;
            if cells.last().is_some_and(|c| c.attr.has(flags::WRAP_PAD)) {
                cells.pop();
            }
            take_cells(&mut line, &mut texts, &cells, &row.clusters);
            continue;
        }
        // the text, and the blank cells up to a point (the cursor after a space stays there)
        let reach = line_points.iter().map(|&(_, off)| off.saturating_sub(offset)).max().unwrap_or(0);
        let end = content_end(&row.cells).max(reach.min(row.cells.len()));
        if line.is_empty() && end <= cols {
            // one row that fits: keep it (no copy)
            let mut row = row;
            row.cells.resize(cols, Cell::default());
            row.wrapped = false;
            for &(p, off) in &line_points {
                points[p] = (out.len(), off);
            }
            out.push(row);
        } else {
            take_cells(&mut line, &mut texts, &row.cells[..end], &row.clusters);
            wrap_line(&line, &texts, cols, &mut out, &line_points, points);
        }
        line.clear();
        texts.clear();
        line_points.clear();
    }
    // points below the last row go to the last row
    for &i in &order[next_point..] {
        points[i] = (out.len().saturating_sub(1), points[i].1);
    }
    out
}

/// The cells up to the last one that is not an empty default cell.
fn content_end(cells: &[Cell]) -> usize {
    let blank = Cell::default();
    cells.iter().rposition(|c| *c != blank).map_or(0, |i| i + 1)
}

/// Add the cells of a row to `line`. A cell that holds a grapheme cluster
/// gets its text out of the row's table (`clusters`) into `texts`.
fn take_cells(line: &mut Vec<Cell>, texts: &mut Vec<Box<str>>, cells: &[Cell], clusters: &[Box<str>]) {
    if clusters.is_empty() {
        line.extend_from_slice(cells);
        return;
    }
    let row = Row { cells: Vec::new(), wrapped: false, clusters: clusters.to_vec() };
    for cell in cells {
        let mut cell = *cell;
        if let Some(text) = row.cluster(&cell) {
            texts.push(text.into());
            cell.ch = char::from_u32(texts.len() as u32 - 1).unwrap_or(' ');
        }
        line.push(cell);
    }
}

/// Cut one logical line into rows of `cols` and move its points. `texts`:
/// the cluster texts of the line (see `take_cells`).
fn wrap_line(line: &[Cell], texts: &[Box<str>], cols: usize, out: &mut Vec<Row>, line_points: &[(usize, usize)], points: &mut [Point]) {
    let mut row = Row::default();
    row.cells.reserve(cols);
    // where each cell of the line went, only when a point needs it
    let mut place: Vec<Point> = if line_points.is_empty() { Vec::new() } else { Vec::with_capacity(line.len()) };
    let track = !line_points.is_empty();
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        let wide = c.attr.has(flags::WIDE) && line.get(i + 1).is_some_and(|n| n.attr.has(flags::SPACER));
        let w = if wide { 2 } else { 1 };
        if row.cells.len() + w > cols {
            if w == 2 && cols < 2 {
                // a wide character can never fit: drop it
                if track {
                    place.push((out.len(), row.cells.len()));
                    place.push((out.len(), row.cells.len()));
                }
                i += 2;
                continue;
            }
            // pad the row and go on in the next one
            while row.cells.len() < cols {
                let mut pad = Cell::default();
                pad.attr.flags = flags::WRAP_PAD;
                row.cells.push(pad);
            }
            row.wrapped = true;
            out.push(std::mem::take(&mut row));
            row.cells.reserve(cols);
        }
        for k in 0..w {
            if track {
                place.push((out.len(), row.cells.len()));
            }
            let cell = line[i + k];
            row.cells.push(cell);
            if cell.attr.has(flags::CLUSTER) {
                // back into a row: its text goes into that row's table
                let x = row.cells.len() - 1;
                let text = texts.get(cell.ch as usize).map_or("", |t| &**t);
                row.cells[x].attr.flags &= !flags::CLUSTER;
                if !row.set_cluster(x, text) {
                    row.cells[x].ch = text.chars().next().unwrap_or(' ');
                }
            }
        }
        i += w;
    }
    let end = (out.len(), row.cells.len());
    row.cells.resize(cols, Cell::default());
    out.push(row);
    for &(p, off) in line_points {
        points[p] = match place.get(off) {
            Some(&at) => at,
            None => (end.0, end.1 + (off - line.len())),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[(&str, bool)], cols: usize) -> Vec<Row> {
        lines
            .iter()
            .map(|(t, w)| {
                let mut r = Row::new(cols, Cell::default());
                for (i, ch) in t.chars().enumerate() {
                    r.cells[i].ch = ch;
                }
                r.wrapped = *w;
                r
            })
            .collect()
    }

    fn text(rows: &[Row]) -> Vec<(String, bool)> {
        rows.iter().map(|r| (r.text(0, r.cells.len(), true), r.wrapped)).collect()
    }

    #[test]
    fn wraps_and_unwraps() {
        let r = rows(&[("abcde", true), ("fg", false), ("hi", false)], 5);
        let mut pts = [(1, 2), (2, 1)];
        let out = reflow(r, 3, &mut pts);
        assert_eq!(text(&out), [("abc".into(), true), ("def".into(), true), ("g".into(), false), ("hi".into(), false)]);
        // the point after "fg" (offset 7) and the 'i'
        assert_eq!(pts, [(2, 1), (3, 1)]);
        let mut pts = [(2, 1)];
        let out = reflow(out, 10, &mut pts);
        assert_eq!(text(&out), [("abcdefg".into(), false), ("hi".into(), false)]);
        assert_eq!(pts, [(0, 7)]);
    }

    #[test]
    fn blank_cells_up_to_a_point_are_kept() {
        let r = rows(&[("ab", false)], 10);
        let mut pts = [(0, 6)];
        let out = reflow(r, 4, &mut pts);
        assert_eq!(text(&out), [("ab".into(), true), ("".into(), false)]);
        assert_eq!(pts, [(1, 2)]);
    }
}
