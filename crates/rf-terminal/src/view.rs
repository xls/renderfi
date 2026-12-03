//! Shows an rf-term [`Screen`] with renderfi nodes.
//!
//! The tree:
//!
//! ```text
//! terminal (or box.term)       padding, background (terminal.css)
//!   box.term-grid               the cells
//!     box.term-images           absolute: images under the cell backgrounds
//!     box.term-bgs              absolute
//!       box.term-bgrow  x rows  backgrounds of a row: one box per run of cells with a color
//!     box.term-images           images between the backgrounds and the text
//!     box.term-row  x rows      one per visible line, height = cell height
//!       text                    the characters: one span per run of one color and style;
//!                               a character the mono font lacks, a wide one or an
//!                               icon goes in an inline box exactly 1 or 2 cells wide
//!       canvas.term-layer       box drawing, blocks, Powerline, braille, and
//!                               underlines (all styles) and strikethrough (crate::boxdraw)
//!     box.term-images           images over the text
//!     box.term-cursor           absolute; a block shows the character under it
//!     box.term-preedit          absolute: the input method's text at the cursor
//!   box.term-scrollbar          absolute: the place of the view in the history
//!     box.term-thumb
//! ```
//!
//! [`TermView::sync`] compares each visible line (cells and selection) with
//! what its row shows and rebuilds only rows that differ. Text layouts are
//! cached by content in renderfi, so a line that only moved costs little,
//! and a color change is paint only.
//!
//! Colors: the palette comes from CSS variables (`--rf-term-fg`, `--rf-term-bg`,
//! `--rf-term-ansi-0` .. `--rf-term-ansi-15`, ...) read with `Ui::css_var`, with
//! the defaults of [`Palette::DEFAULT`]; 256-color and truecolor values are
//! computed. Images are in [`crate::images`]. Bold and italic text use
//! the font's bold and italic faces; faint mixes the color halfway to the
//! background.
//!
//! The font and the cell size come from [`crate::fonts`] (like ghostty: the
//! advance of 'M' and the font's line metrics, rounded to device pixels).
//! A letter spacing makes the font's advance exactly one cell.
//!
//! Icons (private use characters, as in Nerd Fonts) are drawn one cell
//! wide, or two when the next cell is a space, as kitty and wezterm do.

use crate::boxdraw::{self, LineKind, LineRun};
use crate::images::ImageView;
use crate::links::Hover;
use renderfi::{FontId, Length, NodeId, Ui, Value, atoms};
use rf_term::selection::Selection;
use rf_term::{Cell, Color, CursorShape, Row, Screen, UnderlineStyle, flags};
use std::collections::HashMap;

/// What is drawn over the screen's cells: the selection, the link under
/// the mouse and the input method's text.
#[derive(Clone, Copy)]
pub struct Overlay<'a> {
    pub selection: Option<&'a Selection>,
    pub hover: Option<&'a Hover>,
    pub preedit: &'a str,
    /// The window has the focus (the cursor is filled).
    pub focused: bool,
}

/// The default look of a terminal: the stylesheet [`crate::STYLE_SHEET`].
pub const THEME_CSS: &str = include_str!("rf-terminal.css");

/// The name of the look as an asset file. An app that has a file of this
/// name in its assets gets it in place of the bundled one, so the look can
/// be edited live (`RF_ASSETS_DIR`).
pub const THEME_ASSET: &str = "rf-terminal.css";

/// The look as an asset file, in the binary (path, 0 = stored as is, size,
/// bytes), for `renderfi::BundleAssets::new`.
pub static ASSETS: &[(&str, u8, u32, &[u8])] = &[(THEME_ASSET, 0, THEME_CSS.len() as u32, THEME_CSS.as_bytes())];

/// Colors of the terminal, straight 0xAARRGGBB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub fg: u32,
    pub bg: u32,
    pub selection_bg: u32,
    /// The text color of selected cells; `None`: the cell's own color.
    pub selection_fg: Option<u32>,
    pub cursor: u32,
    pub ansi: [u32; 16],
}

impl Palette {
    /// The colors when no CSS variable is set (a dark theme).
    pub const DEFAULT: Palette = Palette {
        fg: 0xFFD4_D7DD,
        bg: 0xFF16_181D,
        selection_bg: 0xFF34_466E,
        selection_fg: Some(0xFFFF_FFFF),
        cursor: 0xFFE8_C26E,
        ansi: [
            0xFF1D_2026, 0xFFE0_6C75, 0xFF98_C379, 0xFFE5_C07B, 0xFF61_AFEF, 0xFFC6_78DD, 0xFF56_B6C2, 0xFFC8_CCD4, 0xFF5C_6370, 0xFFFF_7A85, 0xFFB5_E890, 0xFFFF_D68A, 0xFF7C_C4FF, 0xFFDF_99F0, 0xFF74_D6E2, 0xFFFF_FFFF,
        ],
    };

    /// Read the palette from the CSS variables at `node` (after an update):
    /// `--rf-term-fg`, `--rf-term-bg`, `--rf-term-cursor`, `--rf-term-selection-bg`,
    /// `--rf-term-selection-fg` (`none`: selected text keeps its color) and
    /// `--rf-term-ansi-0` .. `--rf-term-ansi-15`. A variable that is not set
    /// keeps the color of [`Palette::DEFAULT`].
    pub fn from_css(ui: &Ui, node: NodeId) -> Palette {
        let d = Palette::DEFAULT;
        let color = |name: &str, fallback: u32| {
            ui.css_var(node, name)
                .and_then(|v| ui.context().convert(node, atoms::COLOR, &Value::from(v)).ok())
                .and_then(|v| if let Value::Color(c) = v { Some(c) } else { None })
                .unwrap_or(fallback)
        };
        let mut ansi = [0; 16];
        for (i, c) in ansi.iter_mut().enumerate() {
            *c = color(&format!("--rf-term-ansi-{i}"), d.ansi[i]);
        }
        let selection_fg = match ui.css_var(node, "--rf-term-selection-fg").map(str::trim) {
            Some("none") => None,
            Some(_) => Some(color("--rf-term-selection-fg", 0xFFFF_FFFF)),
            None => d.selection_fg,
        };
        let fg = color("--rf-term-fg", d.fg);
        Palette { fg, bg: color("--rf-term-bg", d.bg), selection_bg: color("--rf-term-selection-bg", d.selection_bg), selection_fg, cursor: color("--rf-term-cursor", d.cursor), ansi }
    }

    pub fn color(&self, c: Color, default: u32) -> u32 {
        match c {
            Color::Default => default,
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
        let mut fg = self.color(a.fg, self.fg);
        let mut bg = self.color(a.bg, self.bg);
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

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Halfway between two colors.
fn mix(a: u32, b: u32) -> u32 {
    let ch = |s: u32| (((a >> s) & 0xFF) + ((b >> s) & 0xFF)) / 2;
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// Cell size in logical pixels (whole device pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub cell_w: f32,
    pub cell_h: f32,
    /// The font size in logical pixels.
    pub font_size: f32,
    /// The baseline from the top of the cell.
    pub baseline: f32,
}

/// One piece of a row's text.
#[derive(Clone, Copy, PartialEq)]
enum Piece {
    Span(NodeId),
    /// An inline box with a text node inside, for one odd character.
    Boxed(NodeId, NodeId),
}

/// What a row wants to show (built from the cells).
#[derive(Default)]
struct RowPlan {
    /// Text runs: (text, color, style) or a boxed character (char, color, style, cells).
    pieces: Vec<PlanPiece>,
    /// Characters drawn as shapes: column, character, color.
    shapes: Vec<(usize, char, u32)>,
    /// Background runs: first cell, cells, color.
    bgs: Vec<(usize, usize, u32)>,
    /// Lines: first cell, cells, color, strike (else underline).
    lines: Vec<LineRun>,
    /// Cells of the row under the hovered link (only filled while one is hovered).
    hovered: Vec<bool>,
}

/// Text style bits.
const BOLD: u8 = 1;
const ITALIC: u8 = 2;

enum PlanPiece {
    Run(String, u32, u8),
    /// One character or grapheme cluster (an emoji sequence, a letter with
    /// marks) in a box of whole cells: text, color, style, cells.
    Boxed(String, u32, u8, usize),
}

struct RowView {
    row: NodeId,
    bg_layer: NodeId,
    text: NodeId,
    /// The name of the drawing of the row's canvas (box drawing).
    drawing: String,
    /// The drawing is not empty.
    drawn: bool,
    pieces: Vec<Piece>,
    bgs: Vec<NodeId>,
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
    /// Synchronized output holds the picture: nothing was changed.
    pub held: bool,
}

/// The terminal's nodes in a renderfi tree.
pub struct TermView {
    pub root: NodeId,
    grid: NodeId,
    cursor: NodeId,
    cursor_text: NodeId,
    preedit: NodeId,
    preedit_text: NodeId,
    preedit_line: NodeId,
    /// The input method text and cell shown now.
    preedit_shown: (String, Option<(usize, usize)>),
    /// The link underlined now.
    hover_shown: Option<Hover>,
    /// Holds the background rows.
    bgs: NodeId,
    /// The place of the view in the history, and its thumb.
    scrollbar: NodeId,
    thumb: NodeId,
    /// The thumb as shown: top and height as parts of the track (None: hidden).
    thumb_shown: Option<Option<(f32, f32)>>,
    pub images: ImageView,
    rows: Vec<RowView>,
    palette: Option<Palette>,
    metrics: Option<Metrics>,
    /// The font of the cells (the grid's `font-family`).
    font: Option<FontId>,
    /// Whether the font has a glyph, for non-ASCII characters seen so far.
    in_mono: HashMap<char, bool>,
    plan: RowPlan,
    /// The cursor as last shown (`Some(None)`: hidden; `None`: unknown).
    cursor_shown: Option<Option<CursorKey>>,
    /// The cursor shape when the program has not set one (`--rf-term-cursor-style`).
    pub default_cursor: CursorShape,
    blink_on: bool,
    /// The font family set on the grid (`--rf-term-font-family`).
    family: Option<String>,
    /// A light box drawing line, device pixels.
    line_px: f32,
    /// The grid's shift to a whole device pixel.
    nudge: (f32, f32),
    /// The top left corner of the content box of the root and of the
    /// grid, in the layout's coordinates (from the last layout or sync).
    root_at: (f32, f32),
    grid_at: (f32, f32),
}

/// What the cursor shows: column, row, cells wide, shape, focused, character.
type CursorKey = (usize, usize, usize, CursorShape, bool, String);

/// Index of the first row among the grid's children (after the layers under them).
const ROWS_AT: usize = 3;

/// Load the look (the stylesheet [`crate::STYLE_SHEET`]) and the decoder of
/// the terminal's raw image data, once per UI.
pub(crate) fn prepare(ui: &mut Ui) {
    if ui.stylesheet_names().any(|n| n == crate::STYLE_SHEET) {
        return;
    }
    // from the assets when the app has the file (RF_ASSETS_DIR edits it live)
    // (a built-in sheet: its rules are not page rules for the part report)
    ui.set_types_only_stylesheet(crate::STYLE_SHEET);
    if ui.read_asset(THEME_ASSET).is_some() {
        ui.set_stylesheet_file(crate::STYLE_SHEET, THEME_ASSET).expect("rf-terminal.css");
    } else {
        ui.set_stylesheet(crate::STYLE_SHEET, THEME_CSS).expect("rf-terminal.css parses");
    }
    // decoders for the terminal's raw image data (kitty RGB, RGBA, zlib)
    ui.image_codecs_mut().add_decoder_first(std::sync::Arc::new(rf_term::graphics::RawDecoder));
}

impl TermView {
    /// Load the look and make the nodes in a new root (`box.term`), for an
    /// app that is only a terminal. The view becomes the UI's root and gets
    /// the focus.
    pub fn new(ui: &mut Ui) -> TermView {
        prepare(ui);
        let root = ui.add(None, "box", "").expect("node");
        ui.set(root, atoms::CLASS, "term").expect("class");
        ui.set_root(root).expect("root");
        // screen readers: a terminal whose text is the screen (see `Session::update_access`);
        // it has the focus, as the keys go to it
        ui.set(root, atoms::ROLE, "terminal").expect("role");
        ui.set(root, atoms::LABEL, "Terminal").expect("label");
        ui.set(root, atoms::FOCUSABLE, true).expect("focusable");
        ui.focus(Some(root));
        // plain glyph coverage, as other terminals draw text (the whole UI is the terminal)
        ui.set_text_contrast(0.0);
        TermView::new_in(ui, root)
    }

    /// Make the nodes inside `root` (a `terminal` node, or any box). The
    /// root's own look (padding, background, font) comes from CSS.
    pub fn new_in(ui: &mut Ui, root: NodeId) -> TermView {
        prepare(ui);
        let add = |ui: &mut Ui, parent: NodeId, ty: &str, class: &str| {
            let n = ui.add(Some(parent), ty, "").expect("node");
            if !class.is_empty() {
                ui.set(n, atoms::CLASS, class).expect("class");
            }
            n
        };
        let grid = add(ui, root, "box", "term-grid");
        // first the layers under the rows (see ROWS_AT), then the rows go between
        let under_bg = add(ui, grid, "box", "term-images");
        let bgs = add(ui, grid, "box", "term-bgs");
        let under_text = add(ui, grid, "box", "term-images");
        let over_text = add(ui, grid, "box", "term-images");
        let cursor = add(ui, grid, "box", "term-cursor");
        let cursor_text = add(ui, cursor, "text", "");
        let preedit = add(ui, grid, "box", "term-preedit");
        let preedit_text = add(ui, preedit, "text", "");
        let preedit_line = add(ui, preedit, "box", "term-preedit-line");
        let scrollbar = add(ui, root, "box", "term-scrollbar");
        let thumb = add(ui, scrollbar, "box", "term-thumb");
        ui.set(preedit, atoms::OPACITY, 0.0f32).expect("opacity");
        ui.set(cursor, atoms::OPACITY, 0.0f32).expect("opacity");
        ui.set(scrollbar, atoms::OPACITY, 0.0f32).expect("opacity");
        let images = ImageView::new([under_bg, under_text, over_text]);
        TermView {
            root,
            grid,
            cursor,
            cursor_text,
            preedit,
            preedit_text,
            preedit_line,
            preedit_shown: (String::new(), None),
            hover_shown: None,
            bgs,
            scrollbar,
            thumb,
            thumb_shown: None,
            images,
            rows: Vec::new(),
            palette: None,
            metrics: None,
            font: None,
            in_mono: HashMap::new(),
            plan: RowPlan::default(),
            cursor_shown: None,
            default_cursor: CursorShape::Block,
            blink_on: true,
            family: None,
            line_px: 1.0,
            nudge: (0.0, 0.0),
            root_at: (0.0, 0.0),
            grid_at: (0.0, 0.0),
        }
    }

    /// Lay out for a window of `width x height` logical pixels and return
    /// how many cells fit: (columns, rows). For an app that is only a
    /// terminal; a `terminal` node is laid out with the rest of its UI
    /// ([`TermView::fit`]).
    pub fn layout(&mut self, ui: &mut Ui, width: f32, height: f32) -> (usize, usize) {
        ui.update(width, height);
        if self.metrics.is_none() {
            self.read_theme(ui);
            ui.update(width, height);
        }
        if self.fit(ui).1 {
            ui.update(width, height);
        }
        self.fit(ui).0
    }

    /// The cells that fit in the grid as it was laid out last: (columns,
    /// rows). The second value is true when the grid had to be moved to a
    /// whole device pixel: lay out again before you trust the size.
    pub fn fit(&mut self, ui: &mut Ui) -> ((usize, usize), bool) {
        let Some(m) = self.metrics else { return ((1, 1), false) };
        let content = ui.layout(self.grid).map(|l| l.content).unwrap_or(renderfi::Rect::new(0.0, 0.0, 0.0, 0.0));
        self.take_origins(ui);
        // move the grid so its corner is on a device pixel (the padding may
        // not be at a fractional scale): cells then fill whole device pixels
        let s = self.images.scale;
        let base = (content.x - self.nudge.0, content.y - self.nudge.1);
        let nudge = (((base.0 * s).round() / s - base.0), ((base.1 * s).round() / s - base.1));
        let moved = nudge != self.nudge;
        if moved {
            self.nudge = nudge;
            ui.set(self.grid, atoms::MARGIN, format!("{} 0 0 {}", nudge.1, nudge.0)).expect("margin");
        }
        ((((content.width / m.cell_w).floor() as usize).max(1), ((content.height / m.cell_h).floor() as usize).max(1)), moved)
    }

    /// Remember where the root and the grid are (for [`TermView::cell_at`]).
    fn take_origins(&mut self, ui: &Ui) {
        if let Some(l) = ui.layout(self.root) {
            self.root_at = (l.content.x, l.content.y);
        }
        if let Some(l) = ui.layout(self.grid) {
            self.grid_at = (l.content.x, l.content.y);
        }
    }

    /// The top left corner of the root's content box in the layout's
    /// coordinates: add it to a position local to the root (a native
    /// widget's event) to get the positions [`TermView::cell_at`] takes.
    pub fn root_origin(&self) -> (f32, f32) {
        self.root_at
    }

    /// Device pixels per logical pixel: the cell size is recomputed in
    /// device pixels.
    pub fn set_scale(&mut self, ui: &mut Ui, scale: f32) {
        if scale > 0.0 && scale != self.images.scale {
            self.images.scale = scale;
            if self.metrics.is_some() {
                self.read_theme(ui);
            }
        }
    }

    /// Read the palette, the font, the cell size and the cursor style again
    /// (after an update; after a theme change).
    ///
    /// - the font: `--rf-term-font-family` when it is set, else the root's
    ///   `font-family`;
    /// - the size: `--rf-term-font-size` in points when it is set (px = pt *
    ///   96 / 72, as in ghostty), else the root's `font-size`;
    /// - `--rf-term-cursor-style`: `block`, `bar` or `underline`, the shape
    ///   until the program asks for one.
    pub fn read_theme(&mut self, ui: &mut Ui) {
        self.palette = Some(Palette::from_css(ui, self.root));
        let var = |ui: &Ui, name: &str| ui.css_var(self.root, name).map(|v| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty());
        let family = var(ui, "--rf-term-font-family");
        if self.family != family {
            // a generic name is the UI's mono fonts
            let name = family.as_deref().map(|f| if crate::fonts::is_generic(f) { "mono" } else { f }).unwrap_or("mono");
            ui.set(self.grid, atoms::FONT_FAMILY, name).expect("font-family");
            self.family = family.clone();
        }
        let named = family.as_deref().filter(|f| !crate::fonts::is_generic(f)).and_then(|f| ui.fonts().match_family(f, 400, false));
        self.font = named.or_else(|| ui.text_font(self.root)).or_else(|| ui.font_set().map(|s| s.mono));
        let css_px = ui.layout(self.root).map(|l| l.style.text.font_size).filter(|v| *v > 0.0).unwrap_or(12.0);
        let points = var(ui, "--rf-term-font-size").and_then(|v| v.parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(css_px * 72.0 / 96.0);
        self.default_cursor = match var(ui, "--rf-term-cursor-style").as_deref() {
            Some("bar" | "beam") => CursorShape::Bar,
            Some("underline") => CursorShape::Underline,
            _ => CursorShape::Block,
        };
        let scale = self.images.scale;
        let cell = self.font.and_then(|f| crate::fonts::cell_metrics(ui, f, points, scale));
        let font_px = crate::fonts::points_to_px(points);
        let (cell_w, cell_h, baseline, advance) = match cell {
            Some(c) => (c.width as f32 / scale, c.height as f32 / scale, c.baseline as f32 / scale, c.advance),
            None => ((font_px * 0.6 * scale).round() / scale, (font_px * 1.3 * scale).round() / scale, font_px, font_px * 0.6),
        };
        self.line_px = (cell_h * scale / 16.0).round().max(1.0);
        let m = Metrics { cell_w, cell_h, font_size: font_px, baseline };
        // one text line is exactly one cell high; one advance is exactly one cell wide
        ui.set(self.grid, atoms::FONT_SIZE, font_px).expect("font-size");
        ui.set(self.grid, atoms::LINE_HEIGHT, cell_h / font_px).expect("line-height");
        ui.set(self.grid, atoms::LETTER_SPACING, cell_w - advance).expect("letter-spacing");
        self.metrics = Some(m);
        self.in_mono.clear();
        for (y, r) in self.rows.iter_mut().enumerate() {
            r.valid = false;
            let _ = ui.set(r.row, atoms::HEIGHT, Length::px(cell_h));
            let _ = ui.set(r.bg_layer, atoms::TOP, Length::px(y as f32 * cell_h));
            let _ = ui.set(r.bg_layer, atoms::HEIGHT, Length::px(cell_h));
        }
        self.cursor_shown = None;
    }

    pub fn metrics(&self) -> Option<Metrics> {
        self.metrics
    }

    pub fn palette(&self) -> Option<Palette> {
        self.palette
    }

    /// Where cell (`col`, `row`) is: x, y, width, height in the layout's
    /// logical pixels (as of the last layout or sync).
    pub fn cell_rect(&self, col: usize, row: usize) -> Option<(f32, f32, f32, f32)> {
        let m = self.metrics?;
        Some((self.grid_at.0 + col as f32 * m.cell_w, self.grid_at.1 + row as f32 * m.cell_h, m.cell_w, m.cell_h))
    }

    /// The cell under a point (the layout's logical pixels), clamped to
    /// the grid. `round`: the nearest cell boundary instead (for selections).
    pub fn cell_at(&self, x: f32, y: f32, cols: usize, rows: usize, round: bool) -> (usize, usize) {
        let Some(m) = self.metrics else { return (0, 0) };
        let fx = (x - self.grid_at.0) / m.cell_w;
        let fy = (y - self.grid_at.1) / m.cell_h;
        let cx = if round { fx.round() } else { fx.floor() };
        let max_x = if round { cols } else { cols.saturating_sub(1) };
        (cx.clamp(0.0, max_x as f32) as usize, (fy.floor().clamp(0.0, rows.saturating_sub(1) as f32)) as usize)
    }

    /// The scroll bar's track in the root's local coordinates: x, y,
    /// width, height (as of the last sync). `None` while it is hidden.
    pub fn scrollbar_rect(&self, ui: &Ui) -> Option<(f32, f32, f32, f32)> {
        self.thumb_shown.flatten()?;
        let l = ui.layout(self.scrollbar)?;
        Some((l.rect.x - self.root_at.0, l.rect.y - self.root_at.1, l.rect.width, l.rect.height))
    }

    /// Show or hide the cursor for blinking (paint only).
    pub fn set_blink(&mut self, on: bool) {
        self.blink_on = on;
    }

    /// Make the nodes show `screen` and what is over it. Only rows whose
    /// cells or selection changed are touched (all rows when the link
    /// under the mouse changes).
    pub fn sync(&mut self, ui: &mut Ui, screen: &Screen, over: &Overlay) -> SyncStats {
        let (Some(m), Some(pal)) = (self.metrics, self.palette) else { return SyncStats::default() };
        let (cols, nrows) = (screen.cols(), screen.rows());
        self.resize_rows(ui, nrows, m);
        if self.hover_shown.as_ref() != over.hover {
            self.hover_shown = over.hover.cloned();
            for r in &mut self.rows {
                r.valid = false;
            }
        }
        let mono = self.font;
        self.take_origins(ui);
        let origin = self.grid_at;
        let mut stats = SyncStats::default();
        for y in 0..nrows {
            let line = screen.view_line(y);
            let number = screen.line_number(y);
            let sel = over.selection.and_then(|s| s.cols_on(number, cols));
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
            self.plan.hovered.clear();
            if let Some(h) = over.hover {
                self.plan.hovered.extend(cells.iter().enumerate().map(|(x, c)| h.covers(number, x, screen.extra(&c.attr).link)));
            }
            plan_row(&mut self.plan, screen, line, cols, sel, &pal, has_glyph);
            let geometry = boxdraw::RowGeometry { origin: (origin.0, origin.1 + y as f32 * m.cell_h), cell_w: m.cell_w, cell_h: m.cell_h, scale: self.images.scale, light: self.line_px, baseline: m.baseline };
            apply_row(ui, &mut self.rows[y], &self.plan, m, &geometry);
            let rv = &mut self.rows[y];
            rv.cells.clear();
            rv.cells.extend_from_slice(cells);
            rv.cells.resize(cols, Cell::default());
            rv.clusters.clear();
            rv.clusters.extend_from_slice(line.clusters());
            rv.sel = sel;
            rv.valid = true;
        }
        self.sync_cursor(ui, screen, over.focused, m);
        self.sync_preedit(ui, screen, over.preedit, m);
        self.images.sync(ui, screen, m);
        self.sync_scrollbar(ui, screen);
        stats
    }

    /// The scroll bar: shown while the view is scrolled into the history.
    /// The thumb's top and height are parts of the track.
    fn sync_scrollbar(&mut self, ui: &mut Ui, screen: &Screen) {
        let history = if screen.is_alt_screen() { 0 } else { screen.scrollback_len() };
        let offset = screen.view_offset();
        let thumb = (history > 0 && offset > 0).then(|| {
            let total = (history + screen.rows()) as f32;
            let height = (screen.rows() as f32 / total).max(0.05);
            let top = (history - offset.min(history)) as f32 / total;
            (top.min(1.0 - height), height)
        });
        if self.thumb_shown == Some(thumb) {
            return;
        }
        self.thumb_shown = Some(thumb);
        match thumb {
            Some((top, height)) => {
                let _ = ui.set(self.thumb, atoms::TOP, Length::percent(top * 100.0));
                let _ = ui.set(self.thumb, atoms::HEIGHT, Length::percent(height * 100.0));
                let _ = ui.set(self.scrollbar, atoms::OPACITY, 1.0f32);
            }
            None => {
                let _ = ui.set(self.scrollbar, atoms::OPACITY, 0.0f32);
            }
        }
    }

    /// The input method's text at the cursor: a box over the cells with
    /// the text underlined.
    fn sync_preedit(&mut self, ui: &mut Ui, screen: &Screen, text: &str, m: Metrics) {
        let at = if text.is_empty() { None } else { screen.view_cursor().or(Some(screen.cursor())) };
        if self.preedit_shown.0 == text && self.preedit_shown.1 == at {
            return;
        }
        self.preedit_shown = (text.to_string(), at);
        let Some((x, y)) = at else {
            let _ = ui.set(self.preedit, atoms::OPACITY, 0.0f32);
            return;
        };
        let cells: usize = text.chars().map(rf_term::char_width).sum::<usize>().max(1);
        let _ = ui.set(self.preedit, atoms::LEFT, Length::px(x as f32 * m.cell_w));
        let _ = ui.set(self.preedit, atoms::TOP, Length::px(y as f32 * m.cell_h));
        let _ = ui.set(self.preedit, atoms::WIDTH, Length::px(cells as f32 * m.cell_w));
        let _ = ui.set(self.preedit, atoms::HEIGHT, Length::px(m.cell_h));
        let thin = (self.line_px / self.images.scale).max(1.0 / self.images.scale);
        let _ = ui.set(self.preedit_line, atoms::TOP, Length::px((m.baseline + thin * 1.5).min(m.cell_h - thin)));
        let _ = ui.set(self.preedit_line, atoms::HEIGHT, Length::px(thin));
        let _ = ui.set(self.preedit_text, atoms::TEXT, text);
        let _ = ui.set(self.preedit, atoms::OPACITY, 1.0f32);
    }

    /// The input method's text shown now (for tests).
    pub fn preedit_shown(&self) -> Option<(&str, (usize, usize))> {
        self.preedit_shown.1.map(|at| (self.preedit_shown.0.as_str(), at))
    }

    fn resize_rows(&mut self, ui: &mut Ui, n: usize, m: Metrics) {
        while self.rows.len() > n {
            let r = self.rows.pop().unwrap();
            let _ = ui.destroy(r.row);
            let _ = ui.destroy(r.bg_layer);
            ui.remove_drawing(&r.drawing);
        }
        while self.rows.len() < n {
            let row = ui.add(None, "box", "").expect("row");
            let _ = ui.set(row, atoms::CLASS, "term-row");
            let _ = ui.set(row, atoms::HEIGHT, Length::px(m.cell_h));
            // rows go after the layers under them, before the images over them
            let _ = ui.insert_child(self.grid, ROWS_AT + self.rows.len(), row);
            // the row's backgrounds are in a layer of their own, under images with z < 0
            let bg_layer = ui.add(Some(self.bgs), "box", "").expect("bgrow");
            let _ = ui.set(bg_layer, atoms::CLASS, "term-bgrow");
            let _ = ui.set(bg_layer, atoms::TOP, Length::px(self.rows.len() as f32 * m.cell_h));
            let _ = ui.set(bg_layer, atoms::HEIGHT, Length::px(m.cell_h));
            let text = ui.add(Some(row), "text", "").expect("text");
            let canvas = ui.add(Some(row), "canvas", "").expect("canvas");
            let _ = ui.set(canvas, atoms::CLASS, "term-layer");
            let drawing = format!("rf-terminal-row-{}", next_id());
            let _ = ui.set(canvas, atoms::SRC, drawing.as_str());
            self.rows.push(RowView { row, bg_layer, text, drawing, drawn: false, pieces: Vec::new(), bgs: Vec::new(), cells: Vec::new(), clusters: Vec::new(), sel: None, valid: false });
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
        let _ = ui.set_class(self.cursor, "term-hollow", !focused);
        // a focused block shows the character under it in the cursor's text color
        let text = if block && focused { text } else { String::new() };
        let _ = ui.set(self.cursor_text, atoms::TEXT, text);
        let _ = ui.set(self.cursor, atoms::OPACITY, 1.0f32);
    }
}

/// A unique number: names of drawings and images of a view.
pub(crate) fn next_id() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Private use characters: icons (Nerd Fonts, Powerline extras).
fn is_icon(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF)
}

/// Add a line run, joining it to the last one of its kind when they touch.
fn push_line(lines: &mut Vec<LineRun>, l: LineRun) {
    match lines.iter_mut().rev().find(|r| r.kind == l.kind) {
        Some(r) if r.color == l.color && r.col + r.cells == l.col => r.cells += l.cells,
        _ => lines.push(l),
    }
}

/// Turn a line's cells into runs of text, backgrounds, lines and shapes.
fn plan_row(plan: &mut RowPlan, screen: &Screen, line: &Row, cols: usize, sel: Option<(usize, usize)>, pal: &Palette, mut has_glyph: impl FnMut(char) -> bool) {
    let cells = &line.cells[..line.cells.len().min(cols)];
    plan.pieces.clear();
    plan.bgs.clear();
    plan.lines.clear();
    plan.shapes.clear();
    // the current text run: its text, color and style (color None while it holds only spaces)
    let mut run = String::new();
    let mut run_color: Option<u32> = None;
    let mut run_style = 0u8;
    let flush = |plan: &mut RowPlan, run: &mut String, color: &mut Option<u32>, style: u8| {
        if !run.is_empty() {
            plan.pieces.push(PlanPiece::Run(std::mem::take(run), color.unwrap_or(pal.fg), style));
        }
        *color = None;
    };
    let blank = Cell::default();
    // text of cells before this column is already placed (an icon took two cells)
    let mut text_done_to = 0;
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
        // underlines (the link under the mouse too) and strikethrough
        let hovered = plan.hovered.get(x).copied().unwrap_or(false);
        let underline = a.underline().or(hovered.then_some(UnderlineStyle::Single));
        if let Some(style) = underline {
            let color = match screen.extra(&a).underline {
                Color::Default => fg,
                c => pal.color(c, fg),
            };
            push_line(&mut plan.lines, LineRun { col: x, cells: w, color, kind: LineKind::Underline(style) });
        }
        if a.has(flags::STRIKE) {
            push_line(&mut plan.lines, LineRun { col: x, cells: w, color: fg, kind: LineKind::Strike });
        }
        let style = if a.has(flags::BOLD) { BOLD } else { 0 } | if a.has(flags::ITALIC) { ITALIC } else { 0 };
        // hidden text, and kitty image placeholders (the image is drawn instead)
        // (a cell with a grapheme cluster: its first character decides)
        let ch = if a.has(flags::HIDDEN) || cell.ch == rf_term::PLACEHOLDER { ' ' } else if a.has(flags::CLUSTER) { line.first_char(cell) } else { cell.ch };
        if x < text_done_to {
            x += w;
            continue;
        }
        if boxdraw::is_drawn(ch) {
            // drawn as shapes on the row's canvas: a space in the text
            plan.shapes.push((x, ch, fg));
            run.push(' ');
        } else if ch == ' ' {
            // spaces join any run: their color does not show
            run.push(' ');
        } else if w == 2 || a.has(flags::CLUSTER) || is_icon(ch) || (!ch.is_ascii() && !has_glyph(ch)) {
            // a wide character, a grapheme cluster, an icon, or a character
            // from a fallback font with another advance: an inline box
            // keeps the grid
            let cells_wide = if is_icon(ch) && cells.get(x + 1).is_some_and(|n| n.ch == ' ' && n.attr.flags & (flags::WIDE | flags::SPACER) == 0) { 2 } else { w };
            flush(plan, &mut run, &mut run_color, run_style);
            let mut text = String::new();
            line.push_text(cell, &mut text);
            plan.pieces.push(PlanPiece::Boxed(text, fg, style, cells_wide));
            text_done_to = x + cells_wide;
        } else {
            if run_color.is_some_and(|c| c != fg) || (run_color.is_some() && run_style != style) {
                flush(plan, &mut run, &mut run_color, run_style);
            }
            run_color = Some(fg);
            run_style = style;
            run.push(ch);
        }
        x += w;
    }
    run.truncate(run.trim_end_matches(' ').len());
    flush(plan, &mut run, &mut run_color, run_style);
}

/// Set a text node's weight and slant.
fn set_style(ui: &mut Ui, n: NodeId, style: u8) {
    let _ = ui.set(n, atoms::FONT_WEIGHT, if style & BOLD != 0 { "bold" } else { "normal" });
    let _ = ui.set(n, atoms::FONT_STYLE, if style & ITALIC != 0 { "italic" } else { "normal" });
}

/// Make a row's nodes match its plan, reusing nodes by position.
fn apply_row(ui: &mut Ui, rv: &mut RowView, plan: &RowPlan, m: Metrics, geometry: &boxdraw::RowGeometry) {
    // text pieces
    for (i, p) in plan.pieces.iter().enumerate() {
        let want_box = matches!(p, PlanPiece::Boxed(..));
        let fits = match rv.pieces.get(i) {
            Some(Piece::Span(_)) => !want_box,
            Some(Piece::Boxed(..)) => want_box,
            None => false,
        };
        if !fits {
            if i < rv.pieces.len() {
                let old = rv.pieces.remove(i);
                let _ = ui.destroy(match old {
                    Piece::Span(n) | Piece::Boxed(n, _) => n,
                });
            }
            let piece = if want_box {
                let b = ui.add(None, "box", "").expect("box");
                let t = ui.add(Some(b), "text", "").expect("text");
                let _ = ui.set(b, atoms::HEIGHT, Length::px(m.cell_h));
                Piece::Boxed(b, t)
            } else {
                Piece::Span(ui.add(None, "span", "").expect("span"))
            };
            let node = match piece {
                Piece::Span(n) | Piece::Boxed(n, _) => n,
            };
            let _ = ui.insert_child(rv.text, i, node);
            rv.pieces.insert(i, piece);
        }
        match (p, rv.pieces[i]) {
            (PlanPiece::Run(text, color, style), Piece::Span(n)) => {
                let _ = ui.set(n, atoms::TEXT, text.as_str());
                let _ = ui.set(n, atoms::COLOR, Value::Color(*color));
                set_style(ui, n, *style);
            }
            (PlanPiece::Boxed(text, color, style, cells), Piece::Boxed(b, t)) => {
                let _ = ui.set(b, atoms::WIDTH, Length::px(*cells as f32 * m.cell_w));
                let _ = ui.set(t, atoms::TEXT, text.as_str());
                let _ = ui.set(t, atoms::COLOR, Value::Color(*color));
                set_style(ui, t, *style);
            }
            _ => unreachable!(),
        }
    }
    for p in rv.pieces.drain(plan.pieces.len()..) {
        let _ = ui.destroy(match p {
            Piece::Span(n) | Piece::Boxed(n, _) => n,
        });
    }
    // box drawing, underlines and friends: one drawing per row, only when it has some
    let has = !plan.shapes.is_empty() || !plan.lines.is_empty();
    if has || rv.drawn {
        let mut d = renderfi::canvas::Drawing::new();
        boxdraw::draw_row(&mut d, &plan.shapes, &plan.lines, geometry);
        ui.set_drawing(&rv.drawing, &d);
        rv.drawn = has;
    }
    // backgrounds
    let bgs = plan.bgs.iter().map(|&(x, n, c)| (x as f32 * m.cell_w, n as f32 * m.cell_w, 0.0, m.cell_h, c));
    sync_boxes(ui, rv.bg_layer, &mut rv.bgs, bgs);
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
