//! Shows an rf-term [`Screen`] with renderfi nodes.
//!
//! The tree:
//!
//! ```text
//! box.term                      padding, background (theme.css)
//!   box.grid                    the cells
//!     box.row  x rows           one per visible line, height = cell height
//!       box.layer               backgrounds: one box per run of cells with a color
//!       text                    the characters: one span per run of one color and
//!                               face (bold, italic); a character the mono font
//!                               lacks, a wide one or a grapheme cluster (an emoji
//!                               sequence, a letter with marks) goes in an inline
//!                               box exactly 1 or 2 cells wide
//!       box.layer               underline and strikethrough lines
//!     box.cursor                absolute; a block shows the character under it
//!     text.probe                invisible "MMMMMMMMMM": the cell size comes from its layout
//! ```
//!
//! [`TermView::sync`] compares each visible line (cells and selection) with
//! what its row shows and rebuilds only rows that differ. Text layouts are
//! cached by content in renderfi, so a line that only moved costs little,
//! and a color change is paint only.
//!
//! Colors: the palette comes from CSS variables (`--term-fg`, `--ansi-0` ..
//! `--ansi-15`, ...) read with `Ui::css_var`; 256-color and truecolor values
//! are computed. Bold text is drawn bold and makes the 8 basic colors
//! bright; italic text is slanted (real faces of the mono font when the
//! system has them, else made from the regular one); faint mixes the color
//! halfway to the background. Emoji are drawn in colour by the emoji font
//! of the system (`Ui::enable_system_fonts`), which also has the glyphs of
//! other scripts.

use renderfi::{Length, NodeId, Ui, Value, atoms};
use rf_term::selection::Selection;
use rf_term::{Cell, Color, CursorShape, Row, Screen, flags};
use std::collections::HashMap;

/// The theme stylesheet.
pub const THEME_CSS: &str = include_str!("../theme.css");

/// Colors of the terminal, straight 0xAARRGGBB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub fg: u32,
    pub bg: u32,
    pub selection_bg: u32,
    pub selection_fg: Option<u32>,
    pub ansi: [u32; 16],
}

impl Palette {
    /// Read the palette from the CSS variables at `node` (after an update).
    pub fn from_css(ui: &Ui, node: NodeId) -> Palette {
        let color = |name: &str, fallback: u32| {
            ui.css_var(node, name)
                .and_then(|v| ui.context().convert(node, atoms::COLOR, &Value::from(v)).ok())
                .and_then(|v| if let Value::Color(c) = v { Some(c) } else { None })
                .unwrap_or(fallback)
        };
        let mut ansi = [0; 16];
        for (i, c) in ansi.iter_mut().enumerate() {
            *c = color(&format!("--ansi-{i}"), DEFAULT_ANSI[i]);
        }
        let selection_fg = ui.css_var(node, "--selection-fg").map(|_| color("--selection-fg", 0xFFFF_FFFF));
        Palette { fg: color("--term-fg", 0xFFD0_D0D0), bg: color("--term-bg", 0xFF00_0000), selection_bg: color("--selection-bg", 0xFF44_4444), selection_fg, ansi }
    }

    fn color(&self, c: Color, default: u32, bright: bool) -> u32 {
        match c {
            Color::Default => default,
            Color::Indexed(i @ 0..=7) if bright => self.ansi[i as usize + 8],
            Color::Indexed(i @ 0..=15) => self.ansi[i as usize],
            Color::Indexed(i) => {
                let (r, g, b) = rf_term::cell::indexed_rgb(i).unwrap_or((0, 0, 0));
                rgb(r, g, b)
            }
            Color::Rgb(r, g, b) => rgb(r, g, b),
        }
    }

    /// Text and background color of a cell.
    pub fn resolve(&self, cell: &Cell, selected: bool) -> (u32, u32) {
        let a = cell.attr;
        let mut fg = self.color(a.fg, self.fg, a.has(flags::BOLD));
        let mut bg = self.color(a.bg, self.bg, false);
        if a.has(flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if a.has(flags::FAINT) {
            fg = mix(fg, bg);
        }
        if selected {
            bg = self.selection_bg;
            fg = self.selection_fg.unwrap_or(fg);
        }
        (fg, bg)
    }
}

const DEFAULT_ANSI: [u32; 16] = [
    0xFF00_0000, 0xFFCD_0000, 0xFF00_CD00, 0xFFCD_CD00, 0xFF00_00EE, 0xFFCD_00CD, 0xFF00_CDCD, 0xFFE5_E5E5, 0xFF7F_7F7F, 0xFFFF_0000, 0xFF00_FF00, 0xFFFF_FF00, 0xFF5C_5CFF, 0xFFFF_00FF, 0xFF00_FFFF, 0xFFFF_FFFF,
];

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Halfway between two colors.
fn mix(a: u32, b: u32) -> u32 {
    let ch = |s: u32| (((a >> s) & 0xFF) + ((b >> s) & 0xFF)) / 2;
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// Cell size in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub cell_w: f32,
    pub cell_h: f32,
    pub font_size: f32,
}

/// One piece of a row's text, with the face its text node shows now.
#[derive(Clone, Copy, PartialEq)]
enum Piece {
    Span(NodeId, Face),
    /// An inline box with a text node inside, for one odd character.
    Boxed(NodeId, NodeId, Face),
}

/// What a row wants to show (built from the cells).
#[derive(Default)]
struct RowPlan {
    /// Text runs, and boxed characters.
    pieces: Vec<PlanPiece>,
    /// Background runs: first cell, cells, color.
    bgs: Vec<(usize, usize, u32)>,
    /// Lines: first cell, cells, color, strike (else underline).
    lines: Vec<(usize, usize, u32, bool)>,
}

/// The face of a run: the `BOLD` and `ITALIC` flags of its cells.
type Face = u16;
const BOLD: Face = flags::BOLD;
const ITALIC: Face = flags::ITALIC;

enum PlanPiece {
    /// Text, color, face.
    Run(String, u32, Face),
    /// One character (or cluster), color, face, cells wide.
    Boxed(String, u32, Face, usize),
}

struct RowView {
    row: NodeId,
    bg_layer: NodeId,
    text: NodeId,
    line_layer: NodeId,
    pieces: Vec<Piece>,
    bgs: Vec<NodeId>,
    lines: Vec<NodeId>,
    /// What the row shows now: the cells and the selected columns.
    cells: Vec<Cell>,
    /// The cluster texts the cells point to.
    clusters: Vec<Box<str>>,
    sel: Option<(usize, usize)>,
    valid: bool,
}

/// Counters of the last [`TermView::sync`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SyncStats {
    pub rows_changed: usize,
}

/// The terminal's nodes in a renderfi tree.
pub struct TermView {
    pub root: NodeId,
    grid: NodeId,
    cursor: NodeId,
    cursor_text: NodeId,
    probe: NodeId,
    rows: Vec<RowView>,
    palette: Option<Palette>,
    metrics: Option<Metrics>,
    /// Whether the mono font has a glyph, for non-ASCII characters seen so far.
    in_mono: HashMap<char, bool>,
    plan: RowPlan,
    /// The cursor as last shown (`Some(None)`: hidden; `None`: unknown).
    cursor_shown: Option<Option<CursorKey>>,
    blink_on: bool,
}

/// What the cursor shows: column, row, cells wide, shape, focused, character.
type CursorKey = (usize, usize, usize, CursorShape, bool, String);

/// Characters of the probe; its width / this is the cell width.
const PROBE: &str = "MMMMMMMMMMMMMMMMMMMM";

impl TermView {
    /// Load the theme and make the nodes. The view becomes the root.
    pub fn new(ui: &mut Ui) -> TermView {
        ui.set_stylesheet("vterm-theme", THEME_CSS).expect("theme.css parses");
        let add = |ui: &mut Ui, parent: Option<NodeId>, ty: &str, class: &str| {
            let n = ui.add(parent, ty, "").expect("node");
            if !class.is_empty() {
                ui.set(n, atoms::CLASS, class).expect("class");
            }
            n
        };
        let root = add(ui, None, "box", "term");
        let grid = add(ui, Some(root), "box", "grid");
        let probe = add(ui, Some(grid), "text", "probe");
        ui.set(probe, atoms::TEXT, PROBE).expect("text");
        let cursor = add(ui, Some(grid), "box", "cursor");
        let cursor_text = add(ui, Some(cursor), "text", "");
        ui.set(cursor, atoms::OPACITY, 0.0f32).expect("opacity");
        ui.set_root(root).expect("root");
        TermView { root, grid, cursor, cursor_text, probe, rows: Vec::new(), palette: None, metrics: None, in_mono: HashMap::new(), plan: RowPlan::default(), cursor_shown: None, blink_on: true }
    }

    /// Lay out for a window of `width x height` logical pixels and return
    /// how many cells fit: (columns, rows).
    pub fn layout(&mut self, ui: &mut Ui, width: f32, height: f32) -> (usize, usize) {
        ui.update(width, height);
        if self.metrics.is_none() {
            self.read_theme(ui);
            ui.update(width, height);
        }
        let m = self.metrics.unwrap();
        let content = ui.layout(self.grid).map(|l| l.content).unwrap_or(renderfi::Rect::new(0.0, 0.0, 0.0, 0.0));
        (((content.width / m.cell_w).floor() as usize).max(1), ((content.height / m.cell_h).floor() as usize).max(1))
    }

    /// Read the palette and the cell size again (after a theme change).
    pub fn read_theme(&mut self, ui: &mut Ui) {
        self.palette = Some(Palette::from_css(ui, self.root));
        let font_size = ui.css_var(self.root, "--term-font-size").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(14.0);
        let line_height = ui.css_var(self.root, "--term-line-height").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.25);
        let probe = ui.layout(self.probe).and_then(|l| l.text.clone());
        let cell_w = probe.as_ref().map_or(font_size * 0.6, |t| t.width / PROBE.len() as f32);
        let cell_h = (font_size * line_height).round();
        let m = Metrics { cell_w, cell_h, font_size };
        // one text line is exactly one cell high
        ui.set(self.grid, atoms::LINE_HEIGHT, cell_h / font_size).expect("line-height");
        self.metrics = Some(m);
        self.in_mono.clear();
        for r in &mut self.rows {
            r.valid = false;
            let _ = ui.set(r.row, atoms::HEIGHT, Length::px(cell_h));
        }
        self.cursor_shown = None;
    }

    pub fn metrics(&self) -> Option<Metrics> {
        self.metrics
    }

    pub fn palette(&self) -> Option<Palette> {
        self.palette
    }

    /// Where cell (`col`, `row`) is: x, y, width, height in logical pixels.
    pub fn cell_rect(&self, ui: &Ui, col: usize, row: usize) -> Option<(f32, f32, f32, f32)> {
        let (m, l) = (self.metrics?, ui.layout(self.grid)?);
        Some((l.content.x + col as f32 * m.cell_w, l.content.y + row as f32 * m.cell_h, m.cell_w, m.cell_h))
    }

    /// The cell under a point (logical pixels), clamped to the grid.
    /// `round`: the nearest cell boundary instead (for selections).
    pub fn cell_at(&self, ui: &Ui, x: f32, y: f32, cols: usize, rows: usize, round: bool) -> (usize, usize) {
        let (Some(m), Some(l)) = (self.metrics, ui.layout(self.grid)) else { return (0, 0) };
        let fx = (x - l.content.x) / m.cell_w;
        let fy = (y - l.content.y) / m.cell_h;
        let cx = if round { fx.round() } else { fx.floor() };
        let max_x = if round { cols } else { cols - 1 };
        (cx.clamp(0.0, max_x as f32) as usize, (fy.floor().clamp(0.0, (rows - 1) as f32)) as usize)
    }

    /// Show or hide the cursor for blinking (paint only).
    pub fn set_blink(&mut self, on: bool) {
        self.blink_on = on;
    }

    /// Make the nodes show `screen` (and the selection). Only rows whose
    /// cells or selection changed are touched.
    pub fn sync(&mut self, ui: &mut Ui, screen: &Screen, selection: Option<&Selection>, focused: bool) -> SyncStats {
        let (Some(m), Some(pal)) = (self.metrics, self.palette) else { return SyncStats::default() };
        let (cols, nrows) = (screen.cols(), screen.rows());
        self.resize_rows(ui, nrows, m);
        let mono = ui.layout(self.probe).and_then(|l| l.text.as_ref().and_then(|t| t.glyphs.first().map(|g| g.font)));
        let mut stats = SyncStats::default();
        for y in 0..nrows {
            let line = screen.view_line(y);
            let sel = selection.and_then(|s| s.cols_on(screen.line_number(y), cols));
            let cells = &line.cells[..line.cells.len().min(cols)];
            let rv = &self.rows[y];
            let same = rv.valid
                && rv.sel == sel
                && rv.cells.len() == cols
                && rv.cells[..cells.len()] == *cells
                && rv.cells[cells.len()..].iter().all(|c| *c == Cell::default())
                && rv.clusters == line.clusters();
            if same {
                continue;
            }
            stats.rows_changed += 1;
            let in_mono = &mut self.in_mono;
            let has_glyph = |c: char| -> bool {
                *in_mono.entry(c).or_insert_with(|| match mono {
                    Some(f) => ui.fonts().get(f).is_some_and(|font| font.glyph_id(c).is_some()),
                    None => true,
                })
            };
            plan_row(&mut self.plan, line, cols, sel, &pal, has_glyph);
            apply_row(ui, &mut self.rows[y], &self.plan, m);
            let rv = &mut self.rows[y];
            rv.cells.clear();
            rv.cells.extend_from_slice(cells);
            rv.cells.resize(cols, Cell::default());
            rv.clusters.clear();
            rv.clusters.extend_from_slice(line.clusters());
            rv.sel = sel;
            rv.valid = true;
        }
        self.sync_cursor(ui, screen, focused, m);
        stats
    }

    fn resize_rows(&mut self, ui: &mut Ui, n: usize, m: Metrics) {
        while self.rows.len() > n {
            let r = self.rows.pop().unwrap();
            let _ = ui.destroy(r.row);
        }
        while self.rows.len() < n {
            let row = ui.add(None, "box", "").expect("row");
            let _ = ui.set(row, atoms::CLASS, "row");
            let _ = ui.set(row, atoms::HEIGHT, Length::px(m.cell_h));
            // rows go before the cursor and the probe
            let _ = ui.insert_child(self.grid, self.rows.len(), row);
            let layer = |ui: &mut Ui| {
                let l = ui.add(Some(row), "box", "").expect("layer");
                let _ = ui.set(l, atoms::CLASS, "layer");
                l
            };
            let bg_layer = layer(ui);
            let text = ui.add(Some(row), "text", "").expect("text");
            let line_layer = layer(ui);
            self.rows.push(RowView {
                row,
                bg_layer,
                text,
                line_layer,
                pieces: Vec::new(),
                bgs: Vec::new(),
                lines: Vec::new(),
                cells: Vec::new(),
                clusters: Vec::new(),
                sel: None,
                valid: false,
            });
        }
    }

    fn sync_cursor(&mut self, ui: &mut Ui, screen: &Screen, focused: bool, m: Metrics) {
        let shown = screen.view_cursor().map(|(x, y)| {
            let line = screen.view_line(y);
            let cell = line.cells.get(x).copied().unwrap_or_default();
            let wide = if cell.attr.has(flags::WIDE) { 2 } else { 1 };
            let mut text = String::new();
            if !cell.attr.has(flags::HIDDEN) && cell.ch != ' ' {
                line.push_text(&cell, &mut text);
            }
            (x, y, wide, screen.modes.cursor_shape, focused, text)
        });
        let key = shown.filter(|_| self.blink_on || !focused);
        if self.cursor_shown.as_ref() == Some(&key) {
            return;
        }
        self.cursor_shown = Some(key.clone());
        let Some((x, y, wide, shape, focused, text)) = key else {
            let _ = ui.set(self.cursor, atoms::OPACITY, 0.0f32);
            return;
        };
        let (left, top) = (x as f32 * m.cell_w, y as f32 * m.cell_h);
        let w = wide as f32 * m.cell_w;
        let block = shape == CursorShape::Block || !focused;
        let (cw, ch_h, ct) = match (block, shape) {
            (true, _) => (w, m.cell_h, top),
            (false, CursorShape::Bar) => (2.0, m.cell_h, top),
            (false, _) => (w, 2.0, top + m.cell_h - 2.0),
        };
        let _ = ui.set(self.cursor, atoms::LEFT, Length::px(left));
        let _ = ui.set(self.cursor, atoms::TOP, Length::px(ct));
        let _ = ui.set(self.cursor, atoms::WIDTH, Length::px(cw));
        let _ = ui.set(self.cursor, atoms::HEIGHT, Length::px(ch_h));
        let _ = ui.set_class(self.cursor, "hollow", !focused);
        // a focused block shows the character under it in the cursor's text color
        let text = if block && focused { text } else { String::new() };
        let _ = ui.set(self.cursor_text, atoms::TEXT, text);
        let _ = ui.set(self.cursor, atoms::OPACITY, 1.0f32);
    }
}

/// Turn a line's cells into runs of text, backgrounds and lines.
fn plan_row(plan: &mut RowPlan, line: &Row, cols: usize, sel: Option<(usize, usize)>, pal: &Palette, mut has_glyph: impl FnMut(char) -> bool) {
    let cells = &line.cells[..line.cells.len().min(cols)];
    plan.pieces.clear();
    plan.bgs.clear();
    plan.lines.clear();
    // the current text run: its text, and its color and face (None while it holds only spaces)
    let mut run = String::new();
    let mut run_look: Option<(u32, Face)> = None;
    let flush = |plan: &mut RowPlan, run: &mut String, look: &mut Option<(u32, Face)>| {
        if !run.is_empty() {
            let (color, face) = look.unwrap_or((pal.fg, 0));
            plan.pieces.push(PlanPiece::Run(std::mem::take(run), color, face));
        }
        *look = None;
    };
    let blank = Cell::default();
    let mut x = 0;
    while x < cols {
        let cell = cells.get(x).unwrap_or(&blank);
        let a = cell.attr;
        if a.has(flags::SPACER) {
            // the second half of a wide character: drawn with the first half
            x += 1;
            continue;
        }
        let w = if a.has(flags::WIDE) { 2 } else { 1 };
        let selected = sel.is_some_and(|(s, e)| x >= s && x < e);
        let (fg, bg) = pal.resolve(cell, selected);
        if bg != pal.bg {
            match plan.bgs.last_mut() {
                Some((start, n, c)) if *c == bg && *start + *n == x => *n += w,
                _ => plan.bgs.push((x, w, bg)),
            }
        }
        for (flag, strike) in [(flags::UNDERLINE, false), (flags::STRIKE, true)] {
            if a.has(flag) {
                match plan.lines.iter_mut().rev().find(|l| l.3 == strike) {
                    Some((start, n, c, _)) if *c == fg && *start + *n == x => *n += w,
                    _ => plan.lines.push((x, w, fg, strike)),
                }
            }
        }
        let ch = if a.has(flags::HIDDEN) { ' ' } else { cell.ch };
        let look = (fg, a.flags & (BOLD | ITALIC));
        if ch == ' ' {
            // spaces join any run: their color does not show
            run.push(' ');
        } else if w == 2 || cell.cluster != 0 || (!ch.is_ascii() && !has_glyph(ch)) {
            // a wide character, a cluster, or a character from a fallback
            // font with another advance: an inline box keeps the grid
            flush(plan, &mut run, &mut run_look);
            let mut text = String::new();
            line.push_text(cell, &mut text);
            plan.pieces.push(PlanPiece::Boxed(text, look.0, look.1, w));
        } else {
            if run_look.is_some_and(|l| l != look) {
                flush(plan, &mut run, &mut run_look);
            }
            run_look = Some(look);
            run.push(ch);
        }
        x += w;
    }
    run.truncate(run.trim_end_matches(' ').len());
    flush(plan, &mut run, &mut run_look);
}

/// Make a row's nodes match its plan, reusing nodes by position.
fn apply_row(ui: &mut Ui, rv: &mut RowView, plan: &RowPlan, m: Metrics) {
    // text pieces
    for (i, p) in plan.pieces.iter().enumerate() {
        let want_box = matches!(p, PlanPiece::Boxed(..));
        let fits = match rv.pieces.get(i) {
            Some(Piece::Span(..)) => !want_box,
            Some(Piece::Boxed(..)) => want_box,
            None => false,
        };
        if !fits {
            if i < rv.pieces.len() {
                let old = rv.pieces.remove(i);
                let _ = ui.destroy(match old {
                    Piece::Span(n, _) | Piece::Boxed(n, _, _) => n,
                });
            }
            let piece = if want_box {
                let b = ui.add(None, "box", "").expect("box");
                let t = ui.add(Some(b), "text", "").expect("text");
                let _ = ui.set(b, atoms::HEIGHT, Length::px(m.cell_h));
                Piece::Boxed(b, t, 0)
            } else {
                Piece::Span(ui.add(None, "span", "").expect("span"), 0)
            };
            let node = match piece {
                Piece::Span(n, _) | Piece::Boxed(n, _, _) => n,
            };
            let _ = ui.insert_child(rv.text, i, node);
            rv.pieces.insert(i, piece);
        }
        // text and color, and the face when it is not the one the node has
        let look = |ui: &mut Ui, n: NodeId, text: &str, color: u32, face: Face, shown: &mut Face| {
            let _ = ui.set(n, atoms::TEXT, text);
            let _ = ui.set(n, atoms::COLOR, Value::Color(color));
            if face != *shown {
                let _ = ui.set(n, atoms::FONT_WEIGHT, if face & BOLD != 0 { "bold" } else { "normal" });
                let _ = ui.set(n, atoms::FONT_STYLE, if face & ITALIC != 0 { "italic" } else { "normal" });
                *shown = face;
            }
        };
        match (p, &mut rv.pieces[i]) {
            (PlanPiece::Run(text, color, face), Piece::Span(n, shown)) => look(ui, *n, text, *color, *face, shown),
            (PlanPiece::Boxed(text, color, face, cells), Piece::Boxed(b, t, shown)) => {
                let _ = ui.set(*b, atoms::WIDTH, Length::px(*cells as f32 * m.cell_w));
                look(ui, *t, text, *color, *face, shown);
            }
            _ => unreachable!(),
        }
    }
    for p in rv.pieces.drain(plan.pieces.len()..) {
        let _ = ui.destroy(match p {
            Piece::Span(n, _) | Piece::Boxed(n, _, _) => n,
        });
    }
    // backgrounds and lines
    let bgs = plan.bgs.iter().map(|&(x, n, c)| (x as f32 * m.cell_w, n as f32 * m.cell_w, 0.0, m.cell_h, c));
    sync_boxes(ui, rv.bg_layer, &mut rv.bgs, bgs);
    let underline_y = (m.cell_h - (m.cell_h - m.font_size) * 0.5 - m.font_size * 0.12).round();
    let strike_y = (m.cell_h * 0.5).round();
    let lines = plan.lines.iter().map(|&(x, n, c, strike)| (x as f32 * m.cell_w, n as f32 * m.cell_w, if strike { strike_y } else { underline_y }, 1.0, c));
    sync_boxes(ui, rv.line_layer, &mut rv.lines, lines);
}

/// Absolute boxes in `layer`: (left, width, top, height, color) each.
fn sync_boxes(ui: &mut Ui, layer: NodeId, nodes: &mut Vec<NodeId>, rects: impl Iterator<Item = (f32, f32, f32, f32, u32)>) {
    let mut n = 0;
    for (left, width, top, height, color) in rects {
        if n == nodes.len() {
            nodes.push(ui.add(Some(layer), "box", "").expect("box"));
        }
        let b = nodes[n];
        let _ = ui.set(b, atoms::LEFT, Length::px(left));
        let _ = ui.set(b, atoms::WIDTH, Length::px(width));
        let _ = ui.set(b, atoms::TOP, Length::px(top));
        let _ = ui.set(b, atoms::HEIGHT, Length::px(height));
        let _ = ui.set(b, atoms::BACKGROUND_COLOR, Value::Color(color));
        n += 1;
    }
    for b in nodes.drain(n..) {
        let _ = ui.destroy(b);
    }
}
