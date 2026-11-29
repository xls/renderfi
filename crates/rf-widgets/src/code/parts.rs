//! The parts of a code editor for tools (the inspector, `rf-inspect`,
//! tests): the gutter with its markers and fold arrows, the lines in view,
//! the carets and selections, the problems, the minimap, the completion
//! list and the scroll bar thumbs. Only what is in view is described, and
//! only when a tool asks.
//!
//! A line's id is its index in the text (from 0, as in the API); its
//! `number` property is what the gutter shows. Carets and selections are
//! numbered as the document keeps them (in text order).

use super::super::model::{EditKind, Metrics, Pos, Sel, TextEdit};
use super::super::services::InlineKind;
use super::{CodeEditor, MINIMAP_W, POPUP_ROWS};
use renderfi::native::{Rect, WidgetCx};
use renderfi::{InspectBuilder, RegionPath, Value};

const GUTTER_VARS: &[&str] = &["--code-gutter", "--code-line-number", "--code-line-number-active", "--code-marker-width", "--code-fold-width", "--code-change-width"];
const LINE_VARS: &[&str] = &["--code-bg", "--code-fg", "--code-current-line", "--code-indent-guide", "--code-folded"];
const FOLD_VARS: &[&str] = &["--code-fold", "--code-icon-fold-open", "--code-icon-fold-closed", "--icon-size"];
const SEL_VARS: &[&str] = &["--code-selection", "--code-selection-other"];
const MINIMAP_VARS: &[&str] = &["--code-minimap", "--code-minimap-slider"];
const POPUP_VARS: &[&str] = &["--code-popup", "--code-popup-fg", "--code-popup-border", "--code-popup-selected", "--code-popup-radius"];
const THUMB_VARS: &[&str] = &["--code-scrollbar", "--code-scrollbar-color", "--code-scrollbar-hover-color", "--code-scrollbar-active-color", "--code-scrollbar-track-color", "--code-scrollbar-size", "--code-scrollbar-hover-size", "--code-scrollbar-radius"];
const BARS: [&str; 2] = ["vertical", "horizontal"];

/// A word for a value's `Debug` name (`BreakpointDisabled`: "breakpointdisabled").
fn word(v: impl std::fmt::Debug) -> String {
    format!("{v:?}").to_ascii_lowercase()
}

impl CodeEditor {
    /// Describe the parts (see the module docs).
    pub(super) fn regions(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        let (w, h) = (self.size.width, self.size.height);
        let (r0, r1) = self.rows_in_view();
        let gw = self.gutter_w();
        let ox = self.text_x() - self.scroll_x;
        let text_area = Rect::new(gw, 0.0, (w - self.right_w() - gw).max(0.0), h);
        let style = self.style;
        let lay = |t: &str| cx.text_layout(t, &style, None);
        let mut m = self.meas(&lay);
        let prim = self.doc.primary_sel();
        let prim_line = self.doc.pos(prim.head).line;
        let caret_lines: Vec<usize> = self.doc.sels.iter().map(|s| self.doc.pos(s.head).line).collect();
        // the lines in view, each with its first row and its rows in view
        // (more than one when word wrap breaks it)
        let mut shown: Vec<(usize, usize, usize)> = Vec::new();
        for r in r0..r1 {
            let line = self.row_line(r).0;
            match shown.last_mut() {
                Some(l) if l.0 == line => l.2 += 1,
                _ => shown.push((line, r, 1)),
            }
        }
        let lines: Vec<usize> = shown.iter().map(|l| l.0).collect();
        let row_of = |line: usize| shown.iter().find(|l| l.0 == line).map(|l| l.1);
        // the row of a place and its x from the start of the row
        let xy = |m: &mut dyn Metrics, line: usize, col: usize| -> (usize, f32) {
            let text = self.doc.line(line);
            let (row, a) = self.place(Pos::new(line, col));
            (row, m.x(line, text, col) - if a > 0 { m.x(line, text, a) } else { 0.0 })
        };
        // the box from (row, x) to (row, x) in the text: whole rows when
        // they are not the same row (a wrapped line)
        let span = |(ra, x0): (usize, f32), (rz, x1): (usize, f32), min_w: f32| {
            if ra == rz {
                Rect::new(ox + x0, self.row_y(ra), (x1 - x0).max(min_w), self.lh)
            } else {
                Rect::new(ox, self.row_y(ra), text_area.width, (rz - ra + 1) as f32 * self.lh)
            }
        };

        // ---- the gutter: markers and fold arrows
        b.begin("gutter", "", Rect::new(0.0, 0.0, gw, h));
        b.vars(GUTTER_VARS);
        for (i, mk) in self.doc.markers.iter().enumerate() {
            let Some(row) = row_of(mk.line) else { continue };
            b.begin("marker", i, Rect::new(0.0, self.row_y(row), self.m.marker.max(1.0), self.lh).intersect(&Rect::new(0.0, 0.0, gw, h)));
            b.label(&word(mk.kind));
            b.prop("line", mk.line as i64);
            b.prop("kind", word(mk.kind));
            b.end();
        }
        for (i, &line) in lines.iter().enumerate() {
            let folded = self.doc.folds.folded_end(line).is_some();
            // (no tokens here: a bracket in a string or comment counts too)
            if !folded && !self.doc.foldable(line, &[]) {
                continue;
            }
            let rect = Rect::new(gw - self.m.change - self.m.fold, self.row_y(shown[i].1), self.m.fold.max(1.0), self.lh).intersect(&Rect::new(0.0, 0.0, gw, h));
            if rect.is_empty() {
                continue;
            }
            b.begin("fold", line, rect);
            b.edit("folded", folded);
            b.vars(FOLD_VARS);
            b.end();
        }
        b.end();

        // ---- the lines in view
        for (i, &line) in lines.iter().enumerate() {
            let rect = Rect::new(gw, self.row_y(shown[i].1), text_area.width, self.lh * shown[i].2 as f32).intersect(&text_area);
            if rect.is_empty() {
                continue;
            }
            b.begin("line", line, rect);
            b.label(&format!("Line {}", line + 1));
            b.selected(line == prim_line);
            b.prop("number", (line + 1) as i64);
            if self.doc.read_only {
                b.prop("text", self.doc.line(line));
            } else {
                b.edit("text", self.doc.line(line));
            }
            b.prop("caret", caret_lines.contains(&line));
            b.prop("folded", self.doc.folds.folded_end(line).is_some());
            b.vars(LINE_VARS);
            b.end();
        }

        // ---- carets and selections, where they are in view
        let focused = cx.is_focused();
        for (si, s) in self.doc.sels.iter().enumerate() {
            let p = self.doc.pos(s.head);
            if row_of(p.line).is_some() {
                let (row, x) = xy(&mut m, p.line, p.col);
                let x = ox + x;
                let rect = Rect::new(x.round() - 0.5, self.row_y(row) + 1.0, 2.0, self.lh - 2.0).intersect(&text_area);
                if !rect.is_empty() {
                    b.begin("caret", si, rect);
                    b.focused(focused && si == self.doc.primary);
                    b.edit("offset", s.head as i64);
                    b.prop("line", p.line as i64);
                    b.prop("column", p.col as i64);
                    b.var("--code-caret");
                    b.end();
                }
            }
            if s.is_empty() {
                continue;
            }
            // one box around the pieces of the selection in view
            let (a, z) = (self.doc.pos(s.start()), self.doc.pos(s.end()));
            let mut bound: Option<Rect> = None;
            for &line in lines.iter().filter(|l| **l >= a.line && **l <= z.line) {
                let len = self.doc.line(line).len();
                let p0 = xy(&mut m, line, if line == a.line { a.col } else { 0 });
                let (r1, x1) = xy(&mut m, line, if line == z.line { z.col } else { len });
                let piece = span(p0, (r1, x1 + if line == z.line { 0.0 } else { self.cw * 0.5 }), 1.0);
                bound = Some(bound.map_or(piece, |r| union(r, piece)));
            }
            let Some(rect) = bound.map(|r| r.intersect(&text_area)).filter(|r| !r.is_empty()) else { continue };
            b.begin("selection", si, rect);
            b.selected(si == self.doc.primary);
            b.edit("anchor", s.anchor as i64);
            b.edit("head", s.head as i64);
            b.prop("text", self.doc.slice(s.start(), s.end()));
            b.vars(SEL_VARS);
            b.end();
        }

        // ---- problems on the lines in view
        for (di, d) in self.doc.diagnostics.iter().enumerate() {
            let mut bound: Option<Rect> = None;
            for &line in lines.iter().filter(|l| **l >= d.start.line && **l <= d.end.line) {
                let len = self.doc.line(line).len();
                let ca = if d.start.line == line { d.start.col } else { 0 };
                let cz = if d.end.line == line { d.end.col } else { len };
                let piece = span(xy(&mut m, line, ca.min(len)), xy(&mut m, line, cz.min(len)), self.cw);
                bound = Some(bound.map_or(piece, |r| union(r, piece)));
            }
            let Some(rect) = bound.map(|r| r.intersect(&text_area)).filter(|r| !r.is_empty()) else { continue };
            b.begin("diagnostic", di, rect);
            b.label(&d.message);
            b.prop("message", d.message.as_str());
            b.prop("severity", word(d.severity));
            b.prop("source", d.source.as_str());
            b.prop("line", d.start.line as i64);
            b.prop("column", d.start.col as i64);
            b.var(d.severity.css_var());
            b.end();
        }

        // ---- the color squares and the numbers a drag changes
        for &line in &lines {
            let text = self.doc.line(line);
            let Some(ins) = self.deco.of(line, text) else { continue };
            let (mut squares, sw) = (0.0, self.deco.sw);
            for (k, d) in ins.iter().enumerate() {
                // (a row of a wrapped line: moved left by the rows before it)
                let (row, a) = self.place(Pos::new(line, d.start));
                let ox = ox - if a > 0 { m.x(line, text, a) } else { 0.0 };
                let x = ox + m.raw_x(text, d.start) + squares;
                let (kind, rect) = match d.kind {
                    InlineKind::Color(_) => {
                        squares += sw;
                        ("swatch", Rect::new(x, self.row_y(row), sw, self.lh))
                    }
                    InlineKind::Number => ("number", Rect::new(x, self.row_y(row), m.raw_x(text, d.end) + squares - (x - ox), self.lh)),
                };
                let rect = rect.intersect(&text_area);
                if rect.is_empty() {
                    continue;
                }
                b.begin(kind, format!("{line}.{k}"), rect);
                b.label(&text[d.start..d.end]);
                b.prop("line", line as i64);
                b.prop("column", d.start as i64);
                if let InlineKind::Color(c) = d.kind {
                    b.prop("color", Value::Color(c));
                }
                b.end();
            }
        }

        // ---- the minimap
        if self.minimap_on {
            b.begin("minimap", "", Rect::new((w - self.m.bar - MINIMAP_W).max(0.0), 0.0, MINIMAP_W.min(w), h));
            b.prop("first-row", self.minimap.first as i64);
            b.vars(MINIMAP_VARS);
            b.end();
        }

        // ---- the completion list and its rows
        if let (Some(r), Some(c)) = (self.popup_rect(), &self.completion) {
            b.begin("completion", "", r);
            b.prop("items", c.shown.len() as i64);
            b.vars(POPUP_VARS);
            for (k, &idx) in c.shown.iter().enumerate().skip(c.top).take(POPUP_ROWS) {
                let item = &c.list.items[idx];
                let y = r.y + 2.0 + (k - c.top) as f32 * self.lh;
                b.begin("item", idx, Rect::new(r.x + 2.0, y, r.width - 4.0, self.lh).intersect(&r));
                b.label(&item.label);
                b.selected(k == c.selected);
                b.prop("kind", word(item.kind));
                b.prop("detail", item.detail.as_str());
                b.end();
            }
            b.end();
        }

        // ---- the scroll bar thumbs
        for (i, name) in BARS.into_iter().enumerate() {
            let Some(g) = self.bar_geom(i) else { continue };
            let Some((rect, _, _)) = self.bars[i].paint(&g, &self.bar_style).thumb else { continue };
            b.begin("thumb", name, rect);
            b.hover(self.bars[i].is_hovered());
            b.edit("scroll", self.bar_pos(i));
            b.prop("max", g.max);
            b.vars(THUMB_VARS);
            b.access(if i == 0 { super::ACCESS_VBAR } else { super::ACCESS_HBAR });
            b.end();
        }
    }

    /// A tool changes a property, as the user would: the document's undo
    /// keeps text changes, and the same events follow.
    pub(super) fn set_part_value(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let int = || match value {
            Value::Int(i) => usize::try_from(*i).map_err(|_| format!("{name}: give a place in the text")),
            Value::Float(f) if *f >= 0.0 => Ok(*f as usize),
            _ => Err(format!("{name}: give a number")),
        };
        match (part.kind(), name) {
            ("line", "text") => {
                let line = part.index("line").filter(|&l| l < self.doc.line_count()).ok_or("no such line")?;
                let text = value.as_str().ok_or("text: give a text")?;
                if self.doc.read_only {
                    return Err("the editor is read-only".into());
                }
                self.doc.seal();
                self.doc.apply(vec![TextEdit::new(self.doc.line_start(line), self.doc.line_end(line), text)], None, EditKind::Other);
            }
            ("fold", "folded") => {
                let line = part.index("fold").filter(|&l| l < self.doc.line_count()).ok_or("no such line")?;
                let Value::Bool(on) = value else { return Err("folded: give true or false".into()) };
                if self.doc.folds.folded_end(line).is_some() != *on {
                    if !self.doc.toggle_fold(line) {
                        return Err("the line does not fold".into());
                    }
                    self.doc.carets_out_of_folds();
                    self.minimap.clear();
                }
            }
            ("caret" | "selection", "offset" | "anchor" | "head") => {
                let i = part.index(part.kind()).filter(|&i| i < self.doc.sels.len()).ok_or("no such caret")?;
                let at = self.doc.snap(int()?.min(self.doc.len()));
                let mut sels = self.doc.sels.clone();
                let s = &mut sels[i];
                *s = match name {
                    "offset" => Sel::caret(at),
                    "anchor" => Sel::new(at, s.head),
                    _ => Sel::new(s.anchor, at),
                };
                self.doc.seal();
                let primary = self.doc.primary;
                self.doc.set_sels(sels, primary);
                self.reveal = true;
            }
            ("thumb", "scroll") => {
                let i = BARS.iter().position(|n| Some(*n) == part.id("thumb")).ok_or("no such scroll bar")?;
                let to = match value {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f64,
                    _ => return Err("scroll: give a number".into()),
                };
                self.bars[i].stop();
                self.set_bar_pos(i, to);
            }
            _ => return Err(format!("the code editor does not change '{name}' of '{part}'")),
        }
        self.flush(cx);
        Ok(())
    }
}

/// The smallest rectangle around both.
fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.width).max(b.x + b.width), (a.y + a.height).max(b.y + b.height));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}
