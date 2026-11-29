//! The `code-editor` native widget: painting, input and scrolling over a
//! [`Doc`].
//!
//! Painting walks the rows in view only: each row is one line (folded
//! lines take no row), laid out through the engine's text cache (an edit
//! lays out its own line again) and drawn with its token colors in one
//! glyph run per color. Rows are a fixed height, so the row at a height is
//! a division and scrolling costs the rows in view.

use super::inline::{self, Decos, colors as color_inlines};
use super::model::{Doc, EditKind, Metrics, Pos, Sel, Severity, TextEdit};
use super::wrap::{self, Wrap};
use super::services::{CompletionPopup, Completions, HoverPicture, Inline, InlineKind, SignatureHelp};
use super::keys::CodeCommand;
use super::{CodeEvent, MarkerKind};
use renderfi::native::{AccessBuilder, Children, Event, Handled, NativeWidget, Painter, Rect, Size, TextLayout, WidgetCx};
use renderfi::style::TextStyle;
use renderfi::scrollbar::{Axis, BarGeom, Scrollbar, ScrollbarStyle};
use renderfi::{Atom, EditCommand, EditKeys, Image, Key, Modifiers, PathVerb, PointerButton};
use rf_syntax::{Kind, Token};
use std::sync::Arc;

/// The parts for tools (`NativeWidget::inspect`).
#[path = "parts.rs"]
mod parts;

/// Lines longer than this (bytes) are laid out and drawn up to here only.
const MAX_LAYOUT: usize = 10_000;
/// Lines tokenized before a paint at most; the rest on idle frames.
const SYNC_BUDGET: usize = 20_000;
/// Seconds of tokenizing per idle frame.
const IDLE_BUDGET: f64 = 0.004;
/// Widths of the columns around the text. A skin sets them with the
/// variables `--code-marker-width`, `--code-fold-width` and
/// `--code-change-width`; the scroll bar's column follows from its look
/// (`--code-scrollbar-size` is the thumb's thickness).
#[derive(Clone, Copy, PartialEq)]
struct Columns {
    /// Breakpoints and other markers, left of the line numbers.
    marker: f32,
    /// The fold arrows.
    fold: f32,
    /// The strip that shows added, modified and deleted lines.
    change: f32,
    /// The scroll bar (and its overview of matches and problems).
    bar: f32,
}

/// The scroll bars at rest: the thumb's thickness and the room between it
/// and the edge. With the hover size (the size + 3) the bar's column is 12 px.
const BAR_SIZE: f32 = 6.0;
const BAR_GAP: f32 = 1.5;

/// The look of the scroll bars from `--code-scrollbar` (the color) and
/// the shared `--code-scrollbar-*` variables (see renderfi::scrollbar).
fn bar_style(cx: &WidgetCx, color: u32) -> ScrollbarStyle {
    cx.scrollbar_style("code-", ScrollbarStyle::from_color_size(color, BAR_SIZE, Some(3.0), BAR_GAP, 20.0))
}

impl Default for Columns {
    fn default() -> Columns {
        Columns { marker: 14.0, fold: 14.0, change: 4.0, bar: 12.0 }
    }
}
const MINIMAP_W: f32 = 96.0;
/// Pixels per minimap line.
const MINIMAP_LH: f32 = 3.0;
/// Rows per minimap tile.
const TILE_ROWS: usize = 64;
const POPUP_ROWS: usize = 10;
const HOVER_DELAY: f64 = 0.5;
const DOUBLE_CLICK: f64 = 0.4;

/// Where a drag started and what it does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    /// Selecting text; the unit of the click (1 char, 2 word, 3 line) and
    /// the range the click selected.
    Text { unit: u8, origin: (usize, usize) },
    /// Alt+drag: a column; the start (line, x).
    Column { line: usize, x: f32, moved: bool },
    /// A scroll bar holds the pointer (0 vertical, 1 horizontal).
    Bar(usize),
    Minimap,
    /// A press on a number: a sideways drag changes it. The line, the
    /// number's columns, where the press was and the number then.
    Scrub { line: usize, start: usize, len: usize, x0: f32, value: f64, decimals: usize, moved: bool },
}

/// What the pointer is over in the text (for the cursor).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Over {
    Text,
    /// A color square: a click opens the picker.
    Swatch,
    /// A number that a drag changes.
    Number,
}

/// The color value the color picker edits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorEdit {
    pub(crate) line: usize,
    pub(crate) start: usize,
    pub(crate) len: usize,
    /// The color now (0xAARRGGBB).
    pub color: u32,
    /// Where its square is, in the editor.
    pub rect: Rect,
}

/// Light and dark squares, behind a color or a picture that lets them
/// show through.
fn checker(p: &mut Painter, r: Rect, cell: f32) {
    p.rect(r, 0xFFFF_FFFF);
    p.push_clip(r, 0.0);
    let (nx, ny) = ((r.width / cell).ceil() as usize, (r.height / cell).ceil() as usize);
    for j in 0..ny {
        for i in (j % 2..nx).step_by(2) {
            p.rect(Rect::new(r.x + i as f32 * cell, r.y + j as f32 * cell, cell, cell), 0xFFC4_C4C4);
        }
    }
    p.pop_clip();
}

/// The square of a color value, in the room `slot` before the value.
fn swatch(p: &mut Painter, slot: Rect, color: u32, line: u32) {
    let s = (slot.height - 6.0).min(slot.width - 3.0).max(4.0).floor();
    let r = Rect::new((slot.x + (slot.width - s) / 2.0 - 1.0).round(), (slot.y + (slot.height - s) / 2.0).round(), s, s);
    if color >> 24 != 0xFF {
        checker(p, r, s / 2.0);
    }
    p.rect(r, color);
    p.border(r, 0.0, 1.0, (line & 0x00FF_FFFF) | 0xB000_0000);
}

/// The colors and sizes of the skin, from the CSS variables at the
/// editor. Read when the variables change, not at every paint.
struct Colors {
    m: Columns,
    /// By `Severity`: error, warning, info, hint.
    severity: [u32; 4],
    breakpoint: u32,
    /// Bookmarks and the arrow of the line a debugger stopped at.
    bookmark: u32,
    stop_arrow: u32,
    current_stop: u32,
    added: u32,
    modified: u32,
    deleted: u32,
    /// The scroll bars.
    scrollbar: ScrollbarStyle,
    /// Radius of the popups.
    popup_radius: f32,
    /// Icons of the fold arrows (names or inline SVG). None: the built-in arrows.
    fold_open: Option<std::sync::Arc<str>>,
    fold_closed: Option<std::sync::Arc<str>>,
    /// The largest box of a fold icon: `--icon-size` (the icon slots of
    /// the widgets), 12 when it is not set in px.
    icon_size: f32,
    bg: u32,
    fg: u32,
    gutter: u32,
    num: u32,
    num_active: u32,
    current: u32,
    sel: u32,
    sel_other: u32,
    caret: u32,
    matched: u32,
    matched_cur: u32,
    bracket: u32,
    guide: u32,
    fold: u32,
    folded: u32,
    popup: u32,
    popup_fg: u32,
    popup_border: u32,
    popup_sel: u32,
    slider: u32,
    tokens: [u32; Kind::ALL.len()],
}

fn colors(cx: &WidgetCx) -> Colors {
    let t = &rf_syntax::theme::DARK;
    let c = |v: &str| cx.color_var(v, t.get(v).unwrap_or(0xFFFF_00FF));
    let mut tokens = [0; Kind::ALL.len()];
    for k in Kind::ALL {
        tokens[k as usize] = c(k.css_var());
    }
    let d = Columns::default();
    let px = |name: &str, fallback: f32| crate::skin::px_or(cx, name, fallback).max(0.0);
    let scrollbar = bar_style(cx, c("--code-scrollbar"));
    Colors {
        m: Columns { marker: px("--code-marker-width", d.marker), fold: px("--code-fold-width", d.fold), change: px("--code-change-width", d.change), bar: scrollbar.strip().max(4.0) },
        scrollbar,
        severity: [Severity::Error, Severity::Warning, Severity::Info, Severity::Hint].map(|s| cx.color_var(s.css_var(), 0xFFF1_4C4C)),
        breakpoint: c("--code-breakpoint"),
        bookmark: c("--code-info"),
        stop_arrow: c("--code-warning"),
        current_stop: cx.color_var("--code-current-stop", 0x33E0_B341),
        added: c("--code-added"),
        modified: c("--code-modified"),
        deleted: c("--code-deleted"),
        popup_radius: px("--code-popup-radius", 4.0),
        fold_open: crate::skin::icon(cx, "--code-icon-fold-open"),
        fold_closed: crate::skin::icon(cx, "--code-icon-fold-closed"),
        icon_size: crate::skin::px_or(cx, "--icon-size", 12.0).clamp(4.0, 64.0),
        bg: c("--code-bg"),
        fg: c("--code-fg"),
        gutter: c("--code-gutter"),
        num: c("--code-line-number"),
        num_active: c("--code-line-number-active"),
        current: c("--code-current-line"),
        sel: c("--code-selection"),
        sel_other: c("--code-selection-other"),
        // CSS caret-color wins over the theme's (transparent hides the carets)
        caret: cx.text_style().rare().caret(c("--code-caret")),
        matched: c("--code-match"),
        matched_cur: c("--code-match-current"),
        bracket: c("--code-bracket"),
        guide: c("--code-indent-guide"),
        fold: c("--code-fold"),
        folded: c("--code-folded"),
        popup: c("--code-popup"),
        popup_fg: c("--code-popup-fg"),
        popup_border: c("--code-popup-border"),
        popup_sel: c("--code-popup-selected"),
        slider: c("--code-minimap-slider"),
        tokens,
    }
}

/// `text` cut to what is laid out (on a character boundary).
fn cut(text: &str) -> &str {
    if text.len() <= MAX_LAYOUT {
        return text;
    }
    let mut i = MAX_LAYOUT;
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    &text[..i]
}

/// Column x positions from the engine's text layout.
struct Measure<'a> {
    lay: &'a dyn Fn(&str) -> TextLayout,
    cw: f32,
    /// The color squares take room in their lines.
    deco: &'a Decos,
}

impl Metrics for Measure<'_> {
    fn x(&mut self, line: usize, text: &str, col: usize) -> f32 {
        self.raw_x(text, col) + self.deco.shift(line, text, col)
    }

    fn col(&mut self, line: usize, text: &str, x: f32) -> usize {
        let Some(ins) = self.deco.of(line, text) else { return self.raw_col(text, x) };
        let sw = self.deco.sw;
        let mut shift = 0.0;
        for i in color_inlines(&ins) {
            let xs = self.raw_x(text, i.start) + shift;
            if x < xs {
                break;
            }
            // on the square: the column of the value
            if x < xs + sw {
                return i.start;
            }
            shift += sw;
        }
        self.raw_col(text, x - shift)
    }
}

impl Measure<'_> {
    /// The x of a column in the laid-out text (no color squares).
    fn raw_x(&self, text: &str, col: usize) -> f32 {
        let c = cut(text);
        let l = (self.lay)(c);
        if col <= c.len() { l.caret(col).0 } else { l.width() + text[c.len()..text.floor_char_boundary(col).max(c.len())].chars().count() as f32 * self.cw }
    }

    fn raw_col(&self, text: &str, x: f32) -> usize {
        let c = cut(text);
        let l = (self.lay)(c);
        if x > l.width() && c.len() < text.len() {
            let n = ((x - l.width()) / self.cw).round() as usize;
            return text[c.len()..].char_indices().nth(n).map_or(text.len(), |(i, _)| c.len() + i);
        }
        l.hit_test(x, l.height() * 0.5).min(text.len())
    }
}

/// One piece of the minimap: `TILE_ROWS` rows as a small picture.
struct Tile {
    image: Arc<Image>,
    pixels: Vec<u32>,
    /// Rows that have their final colors.
    drawn: Vec<bool>,
}

/// The minimap: low-resolution pictures of the rows, a few pixels per
/// line, in tiles of whole rows. Scrolling shows other tiles; an edit
/// draws its own rows again (and the tiles after it when lines came or
/// went). Each tile is one image, so a change uploads one small picture.
#[derive(Default)]
struct Minimap {
    tiles: std::collections::HashMap<usize, Tile>,
    /// The first row shown (for clicks).
    first: usize,
}

impl Minimap {
    fn clear(&mut self) {
        self.tiles.clear();
    }
}

/// `c` with alpha `a`, premultiplied (as images want it).
fn premul(c: u32, a: u32) -> u32 {
    let m = |s: u32| ((c >> s & 0xFF) * a / 255) << s;
    (a << 24) | m(16) | m(8) | m(0)
}

/// The `code-editor` widget.
pub struct CodeEditor {
    pub doc: Doc,
    /// The column widths of the skin.
    m: Columns,
    skin: crate::skin::Kept<Colors>,
    pub(crate) events: Vec<CodeEvent>,
    size: Size,
    scroll_x: f32,
    scroll_y: f64,
    /// Line height and character width of the last paint.
    lh: f32,
    cw: f32,
    style: TextStyle,
    /// The widest line laid out so far (for the horizontal scroll range).
    max_w: f32,
    drag: Drag,
    /// The vertical and the horizontal scroll bar, and their look.
    bars: [Scrollbar; 2],
    bar_style: ScrollbarStyle,
    /// The last press: time, place, count (double and triple clicks).
    last_click: (f64, f32, f32, u8),
    /// The pointer (local) and since when it rests there.
    pointer: Option<(f32, f32)>,
    rest_since: f64,
    /// A tooltip: where (local), its text and its picture.
    tooltip: Option<(f32, f32, String, Option<HoverPicture>)>,
    /// What the app said about the place under the pointer.
    hover_text: Option<(usize, usize, String, Option<HoverPicture>)>,
    /// Color squares and numbers that a drag changes.
    pub(crate) deco: Decos,
    /// The color value the color picker edits.
    pub(crate) color_edit: Option<ColorEdit>,
    /// The picker's own edit runs (it does not end the picking).
    recoloring: bool,
    over: Over,
    /// Characters that are part of a word for the completion list.
    word_chars: String,
    hover_asked: Option<usize>,
    pub(crate) completion: Option<CompletionPopup>,
    pub(crate) signature: Option<SignatureHelp>,
    /// Scroll the primary caret into view at the next paint.
    reveal: bool,
    preedit: String,
    minimap_on: bool,
    minimap: Minimap,
    line_numbers: bool,
    /// The modifier that adds carets on click: Ctrl (default) or Alt.
    alt_carets: bool,
    /// Characters that ask for completions when typed.
    triggers: String,
    /// Idle tokenizing is running.
    working: bool,
    now: f64,
    /// Ctrl+F opens the built-in find bar (`find-bar` is not "none").
    pub(crate) find_bar: bool,
    /// The height of the find bar while it shows (a child node placed at
    /// the top right), else 0. The caret's line stays below it.
    bar_h: f32,
    /// Word wrap is on (`word-wrap`, Alt+Z).
    pub(crate) wrap: bool,
    /// The rows of each line when word wrap is on.
    wrapping: Wrap,
    /// Lines changed that the minimap has not drawn again yet.
    minimap_change: Option<renderfi::rf_text::Change>,
}

fn is_cmd(m: &Modifiers) -> bool {
    m.ctrl || m.logo
}

impl CodeEditor {
    pub(crate) fn new(cx: &WidgetCx) -> CodeEditor {
        let mut e = CodeEditor {
            doc: Doc::new(""),
            m: Columns::default(),
            skin: Default::default(),
            events: Vec::new(),
            size: Size::default(),
            scroll_x: 0.0,
            scroll_y: 0.0,
            lh: 18.0,
            cw: 8.0,
            style: cx.text_style(),
            max_w: 0.0,
            drag: Drag::None,
            bars: [Scrollbar::default(); 2],
            bar_style: bar_style(cx, rf_syntax::theme::DARK.get("--code-scrollbar").unwrap_or(0x80FF_FFFF)),
            last_click: (-1.0, 0.0, 0.0, 0),
            pointer: None,
            rest_since: 0.0,
            tooltip: None,
            hover_text: None,
            deco: Decos::default(),
            color_edit: None,
            recoloring: false,
            over: Over::Text,
            word_chars: String::new(),
            hover_asked: None,
            completion: None,
            signature: None,
            reveal: false,
            preedit: String::new(),
            minimap_on: false,
            minimap: Minimap::default(),
            line_numbers: true,
            alt_carets: false,
            triggers: ".".into(),
            working: false,
            now: 0.0,
            find_bar: true,
            bar_h: 0.0,
            wrap: false,
            wrapping: Wrap::default(),
            minimap_change: None,
        };
        let text = cx.prop_string("text");
        if !text.is_empty() {
            e.doc.set_text(&text);
            e.doc.changes.clear();
            e.doc.resync = false;
        }
        e.read_props(cx, None);
        e
    }

    fn read_props(&mut self, cx: &WidgetCx, changed: Option<&[Atom]>) {
        let has = |name: &str| changed.is_none_or(|c| c.contains(&cx.atom(name)));
        if has("language") {
            let lang = cx.prop_string("language");
            self.doc.set_grammar(rf_syntax::grammar(&lang));
            self.minimap.clear();
        }
        if has("text") && changed.is_some() {
            let text = cx.prop_string("text");
            self.set_text(&text);
        }
        self.line_numbers = cx.prop_bool("line-numbers");
        self.doc.read_only = cx.prop_bool("read-only");
        self.doc.tab_size = (cx.prop_f32("tab-size") as usize).clamp(1, 16);
        self.doc.use_tabs = cx.prop_bool("use-tabs");
        if has("word-wrap") {
            self.apply_wrap(cx.prop_bool("word-wrap"));
        }
        self.alt_carets = &*cx.prop_string("multi-cursor-modifier") == "alt";
        self.triggers = cx.prop_string("completion-triggers").to_string();
        self.word_chars = cx.prop_string("completion-word-chars").to_string();
        self.find_bar = &*cx.prop_string("find-bar") != "none";
        self.minimap_on = cx.prop_bool("minimap") || matches!(cx.var("--code-minimap").map(str::trim), Some("on" | "1" | "true"));
    }

    pub(crate) fn set_text(&mut self, text: &str) {
        self.doc.set_text(text);
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
        self.max_w = 0.0;
        self.completion = None;
        self.signature = None;
        self.minimap.clear();
    }

    /// The find bar shows (it is a child node at the top right).
    pub(crate) fn find_bar_open(&self) -> bool {
        self.bar_h > 0.0
    }

    // ---- geometry ----------------------------------------------------------

    fn gutter_w(&self) -> f32 {
        let digits = (self.doc.line_count().max(1) as f32).log10().floor() + 1.0;
        let nums = if self.line_numbers { digits.max(2.0) * self.cw + 12.0 } else { 0.0 };
        self.m.marker + nums + self.m.fold + self.m.change
    }

    fn text_x(&self) -> f32 {
        self.gutter_w() + 4.0
    }

    fn right_w(&self) -> f32 {
        self.m.bar + if self.minimap_on { MINIMAP_W } else { 0.0 }
    }

    fn text_w(&self) -> f32 {
        (self.size.width - self.text_x() - self.right_w()).max(0.0)
    }

    fn rows(&self) -> usize {
        self.wrapping.rows(&self.doc)
    }

    /// Turn word wrap on or off (Alt+Z), and set the `word-wrap`
    /// property so CSS and bindings see it.
    pub(crate) fn set_wrap(&mut self, cx: &mut WidgetCx, on: bool) {
        cx.set("word-wrap", on);
        self.apply_wrap(on);
        cx.request_repaint();
    }

    pub(crate) fn wrap_on(&self) -> bool {
        self.wrap
    }

    fn apply_wrap(&mut self, on: bool) {
        if self.wrap != on {
            self.wrap = on;
            self.wrapping.on = on;
            self.scroll_x = 0.0;
            self.minimap.clear();
            self.reveal = true;
            self.sync_rows();
        }
    }

    /// Bring the rows in line with the text, the width and the folds:
    /// call before the rows are used (input, paint, the API).
    pub(crate) fn sync_rows(&mut self) {
        let change = self.doc.take_line_changes();
        if let Some(c) = change {
            self.minimap_change = Some(match self.minimap_change.take() {
                Some(p) => p.then(c),
                None => c,
            });
        }
        let cols = if self.wrap && self.size.width > 0.0 { ((self.text_w() / self.cw).floor() as usize).max(1) } else { 0 };
        self.wrapping.sync(&self.doc, cols, change);
        if self.wrap {
            self.scroll_x = 0.0;
        }
    }

    /// The line on `row` and which of its rows it is (0 without wrap).
    fn row_line(&self, row: usize) -> (usize, usize) {
        self.wrapping.row_line(&self.doc, row)
    }

    /// The first row of `line`.
    fn line_row(&self, line: usize) -> usize {
        self.wrapping.line_row(&self.doc, line)
    }

    /// The row of a place, and the column its row starts at.
    fn place(&self, p: Pos) -> (usize, usize) {
        self.wrapping.place(&self.doc, p)
    }

    /// How far the text of a row moves left: the x of the column `a` the
    /// row starts at (0 for the first row of a line).
    fn row_shift(&self, cx: &WidgetCx, line: usize, a: usize) -> f32 {
        if a == 0 {
            return 0.0;
        }
        let style = self.style;
        let lay = |t: &str| cx.text_layout(t, &style, None);
        self.meas(&lay).x(line, self.doc.line(line), a)
    }

    fn content_h(&self) -> f64 {
        self.rows() as f64 * self.lh as f64
    }

    fn max_scroll_y(&self) -> f64 {
        // the last line can scroll up to the top, less a few rows
        (self.content_h() - self.lh as f64 * 3.0).max(0.0).min((self.content_h() - self.size.height as f64 + self.lh as f64 * 4.0).max(0.0).max(self.content_h() - self.size.height as f64))
    }

    fn clamp_scroll(&mut self) {
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y().max(0.0));
        if self.wrap {
            self.scroll_x = 0.0;
            return;
        }
        let max_x = (self.max_w + self.cw * 4.0 - self.text_w()).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_x);
    }

    /// The rows in view: first, end (exclusive).
    fn rows_in_view(&self) -> (usize, usize) {
        let first = (self.scroll_y / self.lh as f64).floor().max(0.0) as usize;
        let n = (self.size.height / self.lh).ceil() as usize + 1;
        (first, (first + n).min(self.rows()))
    }

    fn row_y(&self, row: usize) -> f32 {
        (row as f64 * self.lh as f64 - self.scroll_y) as f32
    }

    fn meas<'a>(&'a self, lay: &'a dyn Fn(&str) -> TextLayout) -> Measure<'a> {
        Measure { lay, cw: self.cw, deco: &self.deco }
    }

    /// The text place at a local point (row clamped to the text).
    fn hit(&self, cx: &WidgetCx, x: f32, y: f32) -> (usize, Pos) {
        let row = ((y as f64 + self.scroll_y) / self.lh as f64).floor().max(0.0) as usize;
        let row = row.min(self.rows() - 1);
        let (line, sub) = self.row_line(row);
        let style = self.style;
        let lay = |t: &str| cx.text_layout(t, &style, None);
        let mut m = self.meas(&lay);
        let col = self.wrapping.col_at(&self.doc, line, sub, x - self.text_x() + self.scroll_x, &mut m);
        let p = Pos::new(line, col);
        (self.doc.offset(p), p)
    }

    /// Scroll so the primary caret is in view.
    fn scroll_to_caret(&mut self, cx: &WidgetCx) {
        let s = self.doc.primary_sel();
        let p = self.doc.pos(s.head);
        let row = self.place(p).0;
        let (top, h) = (row as f64 * self.lh as f64, self.size.height as f64);
        let margin = self.lh as f64 * 2.0;
        // the line stays out from under the find bar
        let room = if self.bar_h > 0.0 && (self.bar_h as f64) < h / 2.0 { self.bar_h as f64 + self.lh as f64 * 0.5 } else { margin.min(h / 3.0) };
        if top < self.scroll_y + room {
            self.scroll_y = (top - room).max(0.0);
        } else if top + self.lh as f64 > self.scroll_y + h - margin.min(h / 3.0) - if self.max_w > self.text_w() { self.m.bar as f64 } else { 0.0 } {
            self.scroll_y = top + self.lh as f64 - h + margin.min(h / 3.0) + if self.max_w > self.text_w() { self.m.bar as f64 } else { 0.0 };
        }
        let style = self.style;
        let lay = |t: &str| cx.text_layout(t, &style, None);
        if self.wrap {
            self.clamp_scroll();
            return;
        }
        let x = self.meas(&lay).x(p.line, self.doc.line(p.line), p.col);
        let w = self.text_w();
        if x < self.scroll_x + self.cw * 2.0 {
            self.scroll_x = (x - self.cw * 4.0).max(0.0);
        } else if x > self.scroll_x + w - self.cw * 2.0 {
            self.scroll_x = x - w + self.cw * 4.0;
            self.max_w = self.max_w.max(x);
        }
        self.clamp_scroll();
    }

    // ---- events out ---------------------------------------------------------

    pub(crate) fn notify(&mut self, cx: &mut WidgetCx, event: CodeEvent) {
        let (prop, payload) = event.action();
        self.events.push(event);
        let name = cx.prop_string(prop);
        if !name.is_empty() {
            cx.emit(&name, payload);
        }
    }

    /// Turn what the document noted (changes, caret moves) into events.
    pub(crate) fn flush(&mut self, cx: &mut WidgetCx) {
        if self.doc.resync {
            self.doc.resync = false;
            self.doc.changes.clear();
            self.notify(cx, CodeEvent::Resync);
        }
        if !self.doc.changes.is_empty() {
            let changes = std::mem::take(&mut self.doc.changes);
            let n = changes.len();
            for (i, c) in changes.into_iter().enumerate() {
                if i + 1 == n {
                    self.notify(cx, CodeEvent::Change(c));
                } else {
                    self.events.push(CodeEvent::Change(c));
                }
            }
            self.after_edit(cx);
        }
        if std::mem::take(&mut self.doc.cursor_moved) {
            self.notify(cx, CodeEvent::Cursor);
            self.update_popups(cx);
            cx.selection_changed(); // (the primary selection on Linux)
        }
        cx.request_repaint();
    }

    /// Paste text at every caret (one line per caret when the counts
    /// match): a paste from the clipboard, `code::paste`.
    pub(crate) fn paste_text(&mut self, cx: &mut WidgetCx, text: &str) -> bool {
        if self.doc.read_only || text.is_empty() {
            return false;
        }
        self.preedit.clear();
        self.doc.paste(text);
        self.reveal_caret(cx);
        self.flush(cx);
        true
    }

    /// Copy, cut, paste, select all, undo and redo: from the keys of the
    /// platform (`WidgetCx::edit_command`) and from the edit menu.
    fn edit_command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        let d = &mut self.doc;
        let mut reveal = true;
        match command {
            EditCommand::Undo => {
                d.undo();
            }
            EditCommand::Redo => {
                d.redo();
            }
            EditCommand::SelectAll => {
                let n = d.len();
                d.select(0, n);
                reveal = false;
            }
            EditCommand::Copy | EditCommand::Cut => {
                // (with empty carets: their whole lines)
                let text = d.copy_text();
                let cut = command == EditCommand::Cut && !d.read_only;
                if cut {
                    if d.sels.iter().all(Sel::is_empty) {
                        d.delete_lines();
                    } else {
                        let edits = d.sels.iter().map(|s| TextEdit::new(s.start(), s.end(), "")).collect();
                        d.apply(edits, None, EditKind::Other);
                    }
                }
                cx.copy_to_clipboard(text.clone());
                let ev = if cut { CodeEvent::Cut(text) } else { CodeEvent::Copy(text) };
                self.notify(cx, ev);
                reveal = cut;
            }
            EditCommand::Paste => {
                if !d.read_only {
                    cx.request_paste();
                }
                self.notify(cx, CodeEvent::Paste);
                reveal = false;
            }
        }
        self.completion = None;
        self.reveal |= reveal;
        self.flush(cx);
        Handled::Yes
    }

    fn after_edit(&mut self, cx: &mut WidgetCx) {
        self.doc.find_refresh();
        self.hover_text = None;
        self.tooltip = None;
        if !self.recoloring {
            self.color_edit = None;
        }
        if !self.doc.hl.as_ref().is_none_or(|h| h.is_done()) && !self.working {
            self.working = true;
            cx.request_frame();
        }
    }

    /// Keep the completion list and signature help in line with the caret.
    fn update_popups(&mut self, _cx: &mut WidgetCx) {
        let s = self.doc.primary_sel();
        if let Some(c) = &mut self.completion {
            let start = c.list.start;
            if !s.is_empty() || s.head < start || self.doc.pos(s.head).line != self.doc.pos(start).line {
                self.completion = None;
            } else {
                let typed = self.doc.slice(start, s.head);
                if typed.chars().any(|ch| !(ch.is_alphanumeric() || ch == '_' || self.word_chars.contains(ch))) && !typed.is_empty() {
                    self.completion = None;
                } else {
                    c.filter(&typed);
                    if c.shown.is_empty() {
                        self.completion = None;
                    }
                }
            }
        }
        if self.signature.is_some() && !s.is_empty() {
            self.signature = None;
        }
    }

    // ---- commands -------------------------------------------------------------

    fn typed(&mut self, cx: &mut WidgetCx, text: &str) {
        if self.doc.read_only {
            return;
        }
        let multi = text.contains('\n') && text != "\n" || text.chars().count() > 1;
        if multi {
            self.doc.paste(text);
        } else {
            self.doc.type_text(text);
        }
        self.reveal = true;
        let s = self.doc.primary_sel();
        let c = text.chars().next_back();
        // ask for completions: a word starts, or a trigger character
        if !multi && let Some(c) = c {
            if self.completion.is_none() && (c.is_alphabetic() || c == '_') {
                let start = self.doc.word_left(s.head).max(self.doc.line_start(self.doc.pos(s.head).line));
                if s.head - start == c.len_utf8() {
                    self.notify(cx, CodeEvent::Completion { offset: s.head, trigger: None });
                }
            } else if self.triggers.contains(c) {
                self.completion = None;
                self.notify(cx, CodeEvent::Completion { offset: s.head, trigger: Some(c) });
            }
            if c == '(' || c == ',' {
                self.notify(cx, CodeEvent::Signature { offset: s.head, trigger: Some(c) });
            } else if c == ')' {
                self.signature = None;
            }
        }
        self.flush(cx);
    }

    pub(crate) fn accept_completion(&mut self, cx: &mut WidgetCx) -> bool {
        let Some(c) = self.completion.take() else { return false };
        let Some(item) = c.current() else { return false };
        let index = c.shown[c.selected];
        let s = self.doc.primary_sel();
        let line_end = self.doc.line_end(self.doc.pos(s.head).line);
        let end = c.list.end.unwrap_or(s.head).max((s.head + item.replace_after).min(line_end));
        let text = item.insert.clone().unwrap_or_else(|| item.label.clone());
        let start = self.doc.fit(item.replace_start.unwrap_or(c.list.start).min(s.head));
        let back = if text.is_char_boundary(text.len().saturating_sub(item.caret_back)) { item.caret_back.min(text.len()) } else { 0 };
        self.doc.apply(vec![TextEdit::new(start, end, text.clone())], Some(vec![Sel::caret(start + text.len() - back)]), EditKind::Other);
        self.reveal = true;
        self.flush(cx);
        self.notify(cx, CodeEvent::CompletionAccepted { index });
        true
    }

    fn page_rows(&self) -> isize {
        ((self.size.height / self.lh) as isize - 1).max(1)
    }

    fn key(&mut self, cx: &mut WidgetCx, key: &Key, m: Modifiers) -> Handled {
        // copy, paste, undo...: the same keys as every editable widget
        if let Some(command) = cx.edit_command(key, m) {
            return self.edit_command(cx, command);
        }
        // the key set of the platform: Cmd on a Mac, Ctrl on a PC
        let keys = cx.edit_keys();
        let mac = keys == EditKeys::Mac;
        let cmd = if mac { m.logo } else { is_cmd(&m) };
        // the key that moves and deletes by words: Alt on a Mac
        let word = if mac { m.alt && !m.logo } else { cmd };
        let style = self.style;
        let cw = self.cw;
        // the completion list takes the keys that move in it
        if let Some(c) = &mut self.completion {
            match key {
                Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                    let d = match key {
                        Key::Up => -1,
                        Key::Down => 1,
                        Key::PageUp => -(POPUP_ROWS as isize),
                        _ => POPUP_ROWS as isize,
                    };
                    c.step(d, POPUP_ROWS);
                    cx.request_repaint();
                    return Handled::Yes;
                }
                Key::Enter | Key::Tab if !m.shift && !cmd => {
                    self.accept_completion(cx);
                    return Handled::Yes;
                }
                Key::Escape => {
                    self.completion = None;
                    cx.request_repaint();
                    return Handled::Yes;
                }
                _ => {}
            }
        }
        // Ctrl+F, Ctrl+D, Alt+Up...: the commands (keys.rs)
        if let Some(command) = super::keys::command_of(keys, key, m) {
            return self.run(cx, command);
        }
        let lay = |t: &str| cx.text_layout(t, &style, None);
        let mut meas = Measure { lay: &lay, cw, deco: &self.deco };
        let page = self.page_rows();
        let bar_open = self.find_bar_open();
        let d = &mut self.doc;
        let mut reveal = true;
        match key {
            Key::Escape => {
                if self.signature.take().is_some() || self.tooltip.take().is_some() {
                } else if bar_open {
                    // the find bar closes (the widgets do it)
                    cx.emit(super::FIND_ACTION, "close");
                    reveal = false;
                } else if d.sels.len() > 1 {
                    let p = d.primary_sel();
                    d.select(p.anchor, p.head);
                } else if !d.primary_sel().is_empty() {
                    let h = d.primary_sel().head;
                    d.select(h, h);
                } else {
                    return Handled::No;
                }
            }
            // a Mac: Cmd+Up and Cmd+Down go to the start and the end
            Key::Up | Key::Down if cmd && mac => {
                let up = *key == Key::Up;
                d.move_carets(m.shift, |d, _| (if up { 0 } else { d.len() }, None));
            }
            Key::Up | Key::Down if cmd => {
                // scroll by a line without moving the caret
                self.scroll_y += if *key == Key::Up { -(self.lh as f64) } else { self.lh as f64 };
                self.clamp_scroll();
                cx.request_repaint();
                return Handled::Yes;
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if !m.alt => {
                let rows = match key {
                    Key::Up => -1,
                    Key::Down => 1,
                    Key::PageUp => -page,
                    _ => page,
                };
                if matches!(key, Key::PageUp | Key::PageDown) {
                    self.scroll_y += rows as f64 * self.lh as f64;
                }
                if self.wrap {
                    // by rows on the screen: a wrapped line has several
                    let wr = &self.wrapping;
                    d.move_carets(m.shift, |d, s| wrap::vertical(wr, d, s, rows, &mut meas));
                } else {
                    d.move_carets(m.shift, |d, s| d.vertical(s, rows, &mut meas));
                }
            }
            // a Mac: Cmd+Left and Cmd+Right go to the start and the end of the line
            Key::Left | Key::Right if cmd && mac => {
                let left = *key == Key::Left;
                d.move_carets(m.shift, |d, s| (if left { d.home_of(s.head) } else { d.line_end(d.pos(s.head).line) }, None));
            }
            Key::Left | Key::Right => {
                let left = *key == Key::Left;
                d.move_carets(m.shift, |d, s| {
                    let to = if !m.shift && !s.is_empty() && !word {
                        if left { s.start() } else { s.end() }
                    } else if word {
                        if left { d.word_left(s.head) } else { d.word_right(s.head) }
                    } else if left {
                        d.left_of(s.head)
                    } else {
                        d.right_of(s.head)
                    };
                    (to, None)
                });
                d.carets_out_of_folds();
            }
            Key::Home if cmd => d.move_carets(m.shift, |_, _| (0, None)),
            Key::End if cmd => d.move_carets(m.shift, |d, _| (d.len(), None)),
            Key::Home => d.move_carets(m.shift, |d, s| (d.home_of(s.head), None)),
            Key::End => d.move_carets(m.shift, |d, s| (d.line_end(d.pos(s.head).line), None)),
            Key::Enter if !cmd => d.type_text("\n"),
            Key::Tab if m.shift => d.indent_lines(true),
            Key::Tab if !cmd => d.tab(),
            Key::Backspace => d.backspace(word),
            Key::Delete => d.delete_forward(word),
            _ => return Handled::No,
        }
        if matches!(key, Key::Left | Key::Right | Key::Home | Key::End | Key::Escape) || matches!(key, Key::Up | Key::Down if !m.alt) {
            self.completion = self.completion.take().filter(|_| matches!(key, Key::Left | Key::Right) && !cmd && !word);
        }
        self.reveal |= reveal;
        self.flush(cx);
        Handled::Yes
    }

    /// Run a command of the editor (a key, the edit menu, [`super::run`]).
    pub(crate) fn run(&mut self, cx: &mut WidgetCx, command: CodeCommand) -> Handled {
        use CodeCommand as C;
        let style = self.style;
        let lay = |t: &str| cx.text_layout(t, &style, None);
        let mut meas = Measure { lay: &lay, cw: self.cw, deco: &self.deco };
        let d = &mut self.doc;
        let mut reveal = true;
        match command {
            C::Find | C::Replace | C::GoToLine => {
                let (event, payload) = match command {
                    C::Find => (CodeEvent::Find { replace: false }, "find"),
                    C::Replace => (CodeEvent::Find { replace: true }, "replace"),
                    _ => (CodeEvent::GoToLine, "goto"),
                };
                // the built-in find bar (the widgets make it), unless the app has its own
                if self.find_bar {
                    cx.emit(super::FIND_ACTION, payload);
                }
                self.notify(cx, event);
                reveal = false;
            }
            C::FindNext => {
                d.find_next(false);
            }
            C::FindPrevious => {
                d.find_next(true);
            }
            C::AddNextMatch => {
                d.select_next_match();
            }
            C::SelectAllMatches => {
                d.select_all_matches();
            }
            C::ToggleComment => d.toggle_comment(),
            C::Indent => d.indent_lines(false),
            C::Outdent => d.indent_lines(true),
            C::MoveLinesUp => d.move_lines(true),
            C::MoveLinesDown => d.move_lines(false),
            C::CopyLinesUp => d.duplicate_lines_up(),
            C::CopyLinesDown => d.duplicate_lines(),
            C::DeleteLines => d.delete_lines(),
            C::InsertLineBelow => {
                if !d.read_only {
                    // a new line below, whatever the caret's place
                    let ends: Vec<Sel> = d.sels.iter().map(|s| Sel::caret(d.line_end(d.pos(s.head).line))).collect();
                    let p = d.primary;
                    d.set_sels(ends, p);
                    d.type_text("\n");
                }
            }
            C::AddCaretAbove => d.add_caret_vertical(-1, &mut meas),
            C::AddCaretBelow => d.add_caret_vertical(1, &mut meas),
            C::Fold => {
                let l = d.pos(d.primary_sel().head).line;
                if d.folds.folded_end(l).is_none() {
                    d.toggle_fold(l);
                }
            }
            C::Unfold => {
                let l = d.pos(d.primary_sel().head).line;
                d.folds.unfold(l);
            }
            C::JumpToBracket => {
                let h = d.primary_sel().head;
                if let Some((_, other)) = d.matching_bracket(h) {
                    d.select(other, other);
                }
            }
            C::WordWrap => {
                self.set_wrap(cx, !self.wrap);
                reveal = false;
            }
            C::Complete => {
                let h = d.primary_sel().head;
                self.notify(cx, CodeEvent::Completion { offset: h, trigger: None });
                reveal = false;
            }
            C::GoToDefinition => {
                let h = d.primary_sel().head;
                self.notify(cx, CodeEvent::Definition { offset: h });
                reveal = false;
            }
            C::Save => {
                self.notify(cx, CodeEvent::Save);
                reveal = false;
            }
        }
        self.reveal |= reveal;
        self.flush(cx);
        Handled::Yes
    }

    fn pointer_down(&mut self, cx: &mut WidgetCx, x: f32, y: f32, button: PointerButton, m: Modifiers) -> Handled {
        cx.focus();
        self.tooltip = None;
        let (w, h) = (self.size.width, self.size.height);
        // the completion list
        if let Some(i) = self.popup_row_at(x, y) {
            if let Some(c) = &mut self.completion {
                c.selected = i;
            }
            self.accept_completion(cx);
            return Handled::Yes;
        }
        // the scroll bars (renderfi::scrollbar): drag the thumb, page on the track
        for i in 0..2 {
            let Some(g) = self.bar_geom(i).filter(|_| button == PointerButton::Primary) else { continue };
            // a click on an overview mark goes there, as Shift+click does
            let mods = if i == 0 && g.contains(x, y) && self.mark_at(y) { Modifiers { shift: !cx.scroll_config().jump_to_click, ..m } } else { m };
            if let Some(p) = self.bars[i].widget_press(cx, &g, &self.bar_style, x, y, mods, self.bar_pos(i)) {
                self.drag = Drag::Bar(i);
                self.set_bar_pos(i, p);
                return Handled::Yes;
            }
        }
        // the minimap, left of the scroll bar
        let bar_x = w - self.m.bar;
        if x >= bar_x {
            return Handled::Yes;
        }
        if self.minimap_on && x >= bar_x - MINIMAP_W {
            self.drag = Drag::Minimap;
            self.drag_minimap(y);
            cx.request_repaint();
            return Handled::Yes;
        }
        let gw = self.gutter_w();
        if x >= gw && button == PointerButton::Middle && cx.primary_selection() && !self.doc.read_only {
            // Linux: a middle click pastes the primary selection there
            let (offset, _) = self.hit(cx, x.max(self.text_x()), y.min(h));
            self.doc.select(offset, offset);
            cx.request_primary_paste();
            self.flush(cx);
            return Handled::Yes;
        }
        if x >= gw && button == PointerButton::Secondary {
            // a right click outside the selection puts the caret there (for the edit menu)
            let (offset, _) = self.hit(cx, x.max(self.text_x()), y.min(h));
            if !self.doc.sels.iter().any(|s| s.start() <= offset && offset <= s.end()) {
                self.doc.select(offset, offset);
                self.flush(cx);
            }
            return Handled::No;
        }
        if button != PointerButton::Primary {
            return Handled::No;
        }
        // a color square opens the picker; a number can be dragged
        let deco = if x >= gw && !m.shift && !m.alt && !is_cmd(&m) && !self.doc.read_only { self.inline_at(cx, x, y) } else { None };
        if let Some((line, i, rect)) = deco
            && let InlineKind::Color(color) = i.kind
        {
            self.pick_color(cx, ColorEdit { line, start: i.start, len: i.end - i.start, color, rect });
            return Handled::Yes;
        }
        let (offset, pos) = self.hit(cx, x.max(self.text_x()), y.min(h));
        if x < gw {
            let row = ((y as f64 + self.scroll_y) / self.lh as f64).floor().max(0.0) as usize;
            if row >= self.rows() {
                return Handled::Yes;
            }
            let line = self.row_line(row).0;
            if x < self.m.marker {
                self.notify(cx, CodeEvent::GutterClick { line });
            } else if x >= gw - self.m.fold - self.m.change {
                if self.doc.toggle_fold(line) {
                    self.doc.carets_out_of_folds();
                    self.minimap.clear();
                }
            } else {
                // a click on a line number selects the line
                let next = self.doc.line_start(line + 1).min(self.doc.len());
                let end = if line + 1 < self.doc.line_count() { next } else { self.doc.len() };
                self.doc.select(self.doc.line_start(line), end);
                self.drag = Drag::Text { unit: 3, origin: (self.doc.line_start(line), end) };
            }
            self.flush(cx);
            return Handled::Yes;
        }
        let now = self.now;
        let (t0, x0, y0, n0) = self.last_click;
        let count = if now - t0 < DOUBLE_CLICK && (x - x0).abs() < 4.0 && (y - y0).abs() < 4.0 { n0 % 3 + 1 } else { 1 };
        self.last_click = (now, x, y, count);
        let add = if self.alt_carets { m.alt } else { is_cmd(&m) };
        let def = if self.alt_carets { is_cmd(&m) } else { m.alt && !m.shift };
        if def && count == 1 && !add {
            // Alt+click (or Ctrl+click when Alt adds carets): a definition,
            // unless it turns into a column drag
            self.drag = Drag::Column { line: pos.line, x: x - self.text_x() + self.scroll_x, moved: false };
            return Handled::Yes;
        }
        if m.shift && m.alt {
            self.drag = Drag::Column { line: pos.line, x: x - self.text_x() + self.scroll_x, moved: true };
            return Handled::Yes;
        }
        let range = match count {
            2 => self.doc.word_at(offset),
            3 => (self.doc.line_start(pos.line), (self.doc.line_end(pos.line) + 1).min(self.doc.len())),
            _ => (offset, offset),
        };
        if add {
            self.doc.add_sel(Sel::new(range.0, range.1));
        } else if m.shift {
            let p = self.doc.primary_sel();
            self.doc.select(p.anchor, offset);
        } else {
            self.doc.select(range.0, range.1);
        }
        self.drag = Drag::Text { unit: count, origin: range };
        if count == 1
            && let Some((line, i, _)) = deco
            && i.kind == InlineKind::Number
            && let Some((value, decimals)) = self.doc.line(line).get(i.start..i.end).and_then(inline::parse_number)
        {
            self.drag = Drag::Scrub { line, start: i.start, len: i.end - i.start, x0: x, value, decimals, moved: false };
        }
        self.completion = None;
        self.flush(cx);
        Handled::Yes
    }

    /// The decoration under a local point: a color square or a number,
    /// its line and where it is (local).
    fn inline_at(&self, cx: &WidgetCx, x: f32, y: f32) -> Option<(usize, Inline, Rect)> {
        if self.deco.decorator.is_none() || x < self.text_x() || x > self.size.width - self.right_w() || y < 0.0 || y > self.size.height {
            return None;
        }
        let row = ((y as f64 + self.scroll_y) / self.lh as f64).floor().max(0.0) as usize;
        if row >= self.rows() {
            return None;
        }
        let (line, sub) = self.row_line(row);
        let text = self.doc.line(line);
        let ins = self.deco.of(line, text)?;
        let lay = cx.text_layout(cut(text), &self.style, None);
        let raw = |c: usize| if c <= lay.text_len() { lay.caret(c).0 } else { lay.width() };
        let shift = if sub == 0 { 0.0 } else { self.row_shift(cx, line, self.wrapping.segment(&self.doc, line, sub).0) };
        let (ox, top, sw) = (self.text_x() - self.scroll_x - shift, self.row_y(row), self.deco.sw);
        let mut shift = 0.0;
        for i in ins.iter() {
            let xs = ox + raw(i.start) + shift;
            if matches!(i.kind, InlineKind::Color(_)) {
                if x >= xs && x < xs + sw {
                    return Some((line, *i, Rect::new(xs, top, sw, self.lh)));
                }
                shift += sw;
            } else {
                let xe = ox + raw(i.end) + shift;
                if x >= xs && x <= xe {
                    return Some((line, *i, Rect::new(xs, top, xe - xs, self.lh)));
                }
            }
        }
        None
    }

    /// The color value at `offset` and where its square is (local).
    pub(crate) fn color_value_at(&self, cx: &WidgetCx, offset: usize) -> Option<ColorEdit> {
        let p = self.doc.pos(offset);
        let text = self.doc.line(p.line);
        let ins = self.deco.of(p.line, text)?;
        let (k, i, color) = color_inlines(&ins).enumerate().find_map(|(k, i)| match i.kind {
            InlineKind::Color(c) if i.start <= p.col && p.col <= i.end => Some((k, *i, c)),
            _ => None,
        })?;
        let lay = cx.text_layout(cut(text), &self.style, None);
        let (row, a) = self.place(Pos::new(p.line, i.start));
        let x = self.text_x() - self.scroll_x - self.row_shift(cx, p.line, a) + if i.start <= lay.text_len() { lay.caret(i.start).0 } else { lay.width() } + k as f32 * self.deco.sw;
        let rect = Rect::new(x, self.row_y(row), self.deco.sw, self.lh);
        Some(ColorEdit { line: p.line, start: i.start, len: i.end - i.start, color, rect })
    }

    /// Start to edit a color value with the color picker: the widgets
    /// open their picker at its square.
    pub(crate) fn pick_color(&mut self, cx: &mut WidgetCx, edit: ColorEdit) {
        self.color_edit = Some(edit);
        self.doc.seal();
        self.completion = None;
        self.tooltip = None;
        cx.emit(super::COLOR_ACTION, "color");
        cx.request_repaint();
    }

    /// The color picker picked `argb`: write it over the color value, in
    /// the value's notation. All picks of one picker are one undo step.
    /// False: no color value is being edited (any more).
    pub(crate) fn recolor(&mut self, cx: &mut WidgetCx, argb: u32) -> bool {
        let Some(e) = self.color_edit else { return false };
        let old = if self.doc.read_only || e.line >= self.doc.line_count() { None } else { self.doc.line(e.line).get(e.start..e.start + e.len) };
        let Some(old) = old else {
            self.color_edit = None;
            return false;
        };
        // the picker has no alpha: the value keeps its own
        let alpha = if e.color >> 24 == 0 { 0xFF00_0000 } else { e.color & 0xFF00_0000 };
        let argb = (argb & 0x00FF_FFFF) | alpha;
        let new = match &self.deco.decorator {
            Some(d) => d.recolor(old, argb),
            None => format!("#{:06x}", argb & 0x00FF_FFFF),
        };
        if new != old {
            let a = self.doc.line_start(e.line) + e.start;
            self.recoloring = true;
            self.doc.apply(vec![TextEdit::new(a, a + e.len, new.clone())], Some(vec![Sel::caret(a + new.len())]), EditKind::Live);
            self.color_edit = Some(ColorEdit { len: new.len(), color: argb, ..e });
            self.flush(cx);
            self.recoloring = false;
        }
        true
    }

    fn pointer_move(&mut self, cx: &mut WidgetCx, x: f32, y: f32, mods: Modifiers) {
        match self.drag {
            Drag::Scrub { line, start, len, x0, value, decimals, moved } => {
                if !moved && (x - x0).abs() < 3.0 {
                    return;
                }
                if !moved {
                    self.doc.seal();
                }
                // four pixels per step; Shift: ten steps
                let step = 10f64.powi(-(decimals as i32)) * if mods.shift { 10.0 } else { 1.0 };
                let text = inline::format_number(value + ((x - x0) / 4.0).round() as f64 * step, decimals);
                let a = self.doc.line_start(line) + start;
                let new_len = text.len();
                if self.doc.slice(a, a + len) != text {
                    self.doc.apply(vec![TextEdit::new(a, a + len, text)], Some(vec![Sel::new(a, a + new_len)]), EditKind::Live);
                }
                self.drag = Drag::Scrub { line, start, len: new_len, x0, value, decimals, moved: true };
                self.flush(cx);
            }
            Drag::Text { unit, origin } => {
                let (offset, _) = self.hit(cx, x, y);
                let (a, b) = match unit {
                    2 => self.doc.word_at(offset),
                    3 => {
                        let l = self.doc.pos(offset).line;
                        (self.doc.line_start(l), (self.doc.line_end(l) + 1).min(self.doc.len()))
                    }
                    _ => (offset, offset),
                };
                let (anchor, head) = if a < origin.0 { (origin.1, a) } else { (origin.0, b.max(origin.1)) };
                let mut v = self.doc.sels.clone();
                let p = self.doc.primary;
                v[p] = Sel::new(anchor, head);
                self.doc.set_sels(v, p);
                self.autoscroll(cx, y);
                self.reveal = y >= 0.0 && y <= self.size.height;
                self.flush(cx);
            }
            Drag::Column { line, x: x0, moved } => {
                let (_, pos) = self.hit(cx, x, y);
                let tx = x - self.text_x() + self.scroll_x;
                if !moved && (tx - x0).abs() < 3.0 && pos.line == line {
                    return;
                }
                self.drag = Drag::Column { line, x: x0, moved: true };
                let style = self.style;
                let lay = |t: &str| cx.text_layout(t, &style, None);
                let mut m = Measure { lay: &lay, cw: self.cw, deco: &self.deco };
                self.doc.column_select((line, x0), (pos.line, tx), &mut m);
                self.autoscroll(cx, y);
                self.flush(cx);
            }
            Drag::Bar(i) => {
                if let Some(g) = self.bar_geom(i)
                    && let Some(p) = self.bars[i].widget_drag(cx, &g, &self.bar_style, x, y, self.bar_pos(i))
                {
                    self.set_bar_pos(i, p);
                }
            }
            Drag::Minimap => {
                self.drag_minimap(y);
                cx.request_repaint();
            }
            Drag::None => {
                self.over = match self.inline_at(cx, x, y).map(|d| d.1.kind) {
                    Some(InlineKind::Color(_)) if !self.doc.read_only => Over::Swatch,
                    Some(InlineKind::Number) if !self.doc.read_only => Over::Number,
                    _ => Over::Text,
                };
                self.hover_bars(cx, Some((x, y)));
                self.pointer = Some((x, y));
                self.rest_since = self.now;
                if self.tooltip.take().is_some() {
                    cx.request_repaint();
                }
                cx.request_frame();
            }
        }
    }

    fn autoscroll(&mut self, cx: &mut WidgetCx, y: f32) {
        if y < 0.0 || y > self.size.height {
            self.pointer = Some((self.pointer.map_or(0.0, |p| p.0), y));
            cx.request_frame();
        }
    }

    fn pointer_up(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        if let Drag::Column { moved: false, .. } = self.drag {
            let (offset, _) = self.hit(cx, x, y);
            self.doc.select(offset, offset);
            self.notify(cx, CodeEvent::Definition { offset });
            self.flush(cx);
        }
        if let Drag::Bar(i) = self.drag {
            self.bars[i].release();
            cx.request_repaint();
        }
        if let Drag::Scrub { moved: true, .. } = self.drag {
            // the next drag is an undo step of its own
            self.doc.seal();
        }
        self.drag = Drag::None;
    }

    /// Scroll bar `i` (0 vertical, 1 horizontal) when there is something
    /// to scroll that way. The vertical one runs in its own column at the
    /// right; the horizontal one over the bottom of the text.
    fn bar_geom(&self, i: usize) -> Option<BarGeom> {
        let (w, h) = (self.size.width, self.size.height);
        if i == 0 {
            if self.content_h() <= h as f64 {
                return None;
            }
            BarGeom::new(Axis::Vertical, Rect::new(w - self.m.bar, 0.0, self.m.bar, h), false, h as f64, self.max_scroll_y(), self.scroll_y)
        } else {
            if self.wrap {
                return None;
            }
            let (tw, total) = (self.text_w(), self.max_w + self.cw * 4.0);
            let t = self.bar_style.strip();
            (total > tw && tw > 0.0).then(|| BarGeom::new(Axis::Horizontal, Rect::new(self.text_x(), h - t, tw, t), false, tw as f64, (total - tw) as f64, self.scroll_x as f64)).flatten()
        }
    }

    /// The scroll position bar `i` moves.
    fn bar_pos(&self, i: usize) -> f64 {
        if i == 0 { self.scroll_y } else { self.scroll_x as f64 }
    }

    fn set_bar_pos(&mut self, i: usize, p: f64) {
        if i == 0 {
            self.scroll_y = p;
        } else {
            self.scroll_x = p as f32;
        }
        self.clamp_scroll();
        self.tooltip = None;
    }

    /// The pointer moved to `at` (None: it left): the bar under it is drawn hovered.
    fn hover_bars(&mut self, cx: &mut WidgetCx, at: Option<(f32, f32)>) {
        for i in 0..2 {
            let g = self.bar_geom(i);
            self.bars[i].widget_hover(cx, g.as_ref(), &self.bar_style, at);
        }
    }

    /// The height of the overview mark of `line` in the scroll bar.
    fn mark_y(&self, line: usize) -> f32 {
        (self.line_row(line) as f32 / self.rows().max(1) as f32 * (self.size.height - 2.0)).floor()
    }

    /// Is an overview mark (a find match, a problem) at height `y` of the
    /// scroll bar? A click there goes to it.
    fn mark_at(&self, y: f32) -> bool {
        let near = |line: usize| (self.mark_y(line) + 1.0 - y).abs() <= 3.0;
        self.doc.find.as_ref().is_some_and(|f| f.matches.iter().any(|(m, _)| near(m.line))) || self.doc.diagnostics.iter().any(|d| near(d.start.line))
    }

    fn drag_minimap(&mut self, y: f32) {
        // (the minimap has a row per line: the rows of a wrapped line are one)
        let row = self.minimap.first + (y.max(0.0) / MINIMAP_LH) as usize;
        let row = self.line_row(self.doc.folds.line_of(row)) as f64;
        self.scroll_y = row * self.lh as f64 - self.size.height as f64 / 2.0;
        self.clamp_scroll();
    }

    // ---- idle work --------------------------------------------------------------

    fn frame(&mut self, cx: &mut WidgetCx, time: f64) {
        self.now = time;
        let mut again = false;
        // a page of a scroll bar glides, a held track pages on
        for i in 0..2 {
            let g = self.bar_geom(i);
            if let Some(p) = self.bars[i].widget_frame(cx, g.as_ref(), &self.bar_style, self.bar_pos(i)) {
                self.set_bar_pos(i, p);
            }
        }
        // tokenize on idle frames, a few milliseconds at a time
        if self.working {
            let start = renderfi::time::Instant::now();
            let (r0, r1) = self.rows_in_view();
            let last_visible = self.row_line(r1.max(r0 + 1) - 1).0;
            let before = self.doc.hl.as_ref().map_or(0, |h| h.valid_lines());
            let n = self.doc.line_count();
            if let Some(h) = &mut self.doc.hl {
                let buf = &self.doc.buf;
                while start.elapsed().as_secs_f64() < IDLE_BUDGET && !h.update(n, 2000, |i| buf.paragraphs_from(i).map(|(_, p)| p.text.as_str())) {}
                let after = h.valid_lines();
                if before <= last_visible || after >= n {
                    cx.request_repaint();
                }
                if !h.is_done() {
                    again = true;
                } else {
                    self.working = false;
                    cx.request_repaint();
                }
            } else {
                self.working = false;
            }
        }
        // a drag past the edge scrolls
        if matches!(self.drag, Drag::Text { .. } | Drag::Column { .. })
            && let Some((x, y)) = self.pointer
            && (y < 0.0 || y > self.size.height)
        {
            let d = if y < 0.0 { y } else { y - self.size.height };
            self.scroll_y += d as f64 * 0.3;
            self.clamp_scroll();
            self.pointer_move(cx, x, y, Modifiers::default());
            again = true;
        }
        // hover: after a rest, a tooltip and a request to the app
        if self.drag == Drag::None
            && self.tooltip.is_none()
            && let Some((x, y)) = self.pointer
        {
            if time - self.rest_since >= HOVER_DELAY {
                self.hover(cx, x, y);
            } else {
                again = true;
            }
        }
        if again {
            cx.request_frame();
        }
    }

    fn hover(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        if x < self.text_x() || x > self.size.width - self.right_w() || y > self.size.height {
            return;
        }
        let (offset, pos) = self.hit(cx, x, y);
        // past the end of the line: nothing there
        if pos.col >= self.doc.line(pos.line).len() && !self.doc.line(pos.line).is_empty() && {
            let style = self.style;
            let lay = |t: &str| cx.text_layout(t, &style, None);
            let mut m = self.meas(&lay);
            let text = self.doc.line(pos.line);
            let a = self.place(pos).1;
            let w = m.x(pos.line, text, pos.col) - if a > 0 { m.x(pos.line, text, a) } else { 0.0 };
            x - self.text_x() + self.scroll_x > w + self.cw
        } {
            return;
        }
        let mut lines: Vec<String> = self
            .doc
            .diagnostics
            .iter()
            .filter(|d| d.start <= pos && (pos < d.end || (d.start == d.end && pos == d.start)))
            .map(|d| if d.source.is_empty() { d.message.clone() } else { format!("{}: {}", d.source, d.message) })
            .collect();
        let mut picture = None;
        if let Some((a, b, t, pic)) = &self.hover_text
            && *a <= offset
            && offset <= *b
        {
            if !t.is_empty() {
                lines.push(t.clone());
            }
            picture = pic.clone();
        }
        if self.hover_asked != Some(offset) {
            self.hover_asked = Some(offset);
            self.notify(cx, CodeEvent::Hover { offset });
        }
        if !lines.is_empty() || picture.is_some() {
            self.tooltip = Some((x, y, lines.join("\n"), picture));
            cx.request_repaint();
        }
    }

    /// The text the app gave for the place under the pointer.
    pub(crate) fn hover_text(&self) -> Option<&str> {
        self.hover_text.as_ref().map(|h| h.2.as_str()).filter(|t| !t.is_empty())
    }

    /// The picture the app gave for the place under the pointer.
    pub(crate) fn hover_picture(&self) -> Option<&HoverPicture> {
        self.hover_text.as_ref().and_then(|h| h.3.as_ref())
    }

    /// The app answered a hover request.
    pub(crate) fn set_hover(&mut self, cx: &mut WidgetCx, range: (usize, usize), text: String, picture: Option<HoverPicture>) {
        self.hover_text = (!text.is_empty() || picture.is_some()).then_some((range.0, range.1, text, picture));
        self.tooltip = None;
        if let Some((x, y)) = self.pointer {
            self.hover(cx, x, y);
        }
        cx.request_repaint();
    }

    pub(crate) fn set_completions(&mut self, cx: &mut WidgetCx, list: Option<Completions>) {
        // (an answer can be for an older text: its offsets are fitted to this one)
        let list = list.map(|mut l| {
            l.start = self.doc.fit(l.start);
            l.end = l.end.map(|e| self.doc.fit(e));
            l
        });
        self.completion = list.map(CompletionPopup::new);
        let s = self.doc.primary_sel();
        if let Some(c) = &mut self.completion {
            let typed = if s.head >= c.list.start { self.doc.slice(c.list.start, s.head) } else { String::new() };
            c.filter(&typed);
            if c.shown.is_empty() {
                self.completion = None;
            }
        }
        cx.request_repaint();
    }

    // ---- painting ---------------------------------------------------------------

    /// The rectangle of the completion list (local), if open.
    fn popup_rect(&self) -> Option<Rect> {
        let c = self.completion.as_ref()?;
        let rows = c.shown.len().min(POPUP_ROWS) as f32;
        let p = self.doc.pos(c.list.start.min(self.doc.len()));
        let row = self.place(p).0;
        let w = 320.0f32.min(self.size.width - 8.0);
        let h = rows * self.lh + 4.0;
        let below = self.row_y(row) + self.lh;
        let y = if below + h > self.size.height && self.row_y(row) - h > 0.0 { self.row_y(row) - h } else { below };
        let x = (self.text_x() + self.col_x_estimate(p) - self.scroll_x - 20.0).clamp(0.0, (self.size.width - w).max(0.0));
        Some(Rect::new(x, y, w, h))
    }

    /// About the x of a place in its row (cells times the width of a character).
    fn col_x_estimate(&self, p: Pos) -> f32 {
        let t = self.doc.line(p.line);
        let a = self.place(p).1;
        t[a.min(p.col)..t.floor_char_boundary(p.col)].chars().map(|c| if c == '\t' { 4.0 } else { 1.0 }).sum::<f32>() * self.cw
    }

    fn popup_row_at(&self, x: f32, y: f32) -> Option<usize> {
        let r = self.popup_rect()?;
        let c = self.completion.as_ref()?;
        if x < r.x || x > r.x + r.width || y < r.y + 2.0 || y > r.y + r.height - 2.0 {
            return None;
        }
        let i = c.top + ((y - r.y - 2.0) / self.lh) as usize;
        (i < c.shown.len()).then_some(i)
    }

    fn paint_impl(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let mut style = cx.text_style();
        style.nowrap = true;
        self.style = style;
        let m = p.text_layout("M", &style, None);
        self.lh = m.height().ceil().max(4.0);
        self.cw = m.width().max(1.0);
        self.deco.sw = (self.lh - 2.0).max(8.0);
        self.size = cx.size();
        self.now = cx.time();
        self.skin.refresh(cx, colors);
        // (taken out while painting: the code below borrows `self`)
        let Some(col) = self.skin.take() else { return };
        (self.m, self.bar_style) = (col.m, col.scrollbar);
        let (w, h) = (self.size.width, self.size.height);
        self.sync_rows();
        if self.reveal {
            self.reveal = false;
            self.scroll_to_caret(cx);
        }
        self.clamp_scroll();
        let focused = cx.is_focused();
        let (r0, r1) = self.rows_in_view();
        // each row in view: its line, the columns it shows, and if it is
        // the line's last row (a line is one row unless word wrap breaks it)
        let mut vrows: Vec<(usize, usize, usize, bool)> = Vec::with_capacity(r1 - r0);
        let mut br: Vec<usize> = Vec::new();
        let mut br_line = usize::MAX;
        for r in r0..r1 {
            let (line, sub) = self.row_line(r);
            if line != br_line {
                br_line = line;
                self.wrapping.segments(&self.doc, self.doc.line(line), &mut br);
            }
            let sub = sub.min(br.len());
            let a = if sub == 0 { 0 } else { br[sub - 1] };
            let (b, last) = br.get(sub).map_or((self.doc.line(line).len(), true), |&b| (b, false));
            vrows.push((line, a, b, last));
        }
        let lines: Vec<usize> = vrows.iter().map(|r| r.0).collect();
        // tokenize up to the last line in view (within a budget)
        let n = self.doc.line_count();
        if let (Some(h), Some(&last)) = (&mut self.doc.hl, lines.last()) {
            let buf = &self.doc.buf;
            h.update(last + 1, SYNC_BUDGET, |i| buf.paragraphs_from(i).map(|(_, p)| p.text.as_str()));
            if !h.is_done() && !self.working {
                self.working = true;
                cx.request_frame();
            }
        }
        let changes = self.minimap_change.take();
        let gw = self.gutter_w();
        let tx = self.text_x();
        let text_right = w - self.right_w();
        p.rect(Rect::new(0.0, 0.0, w, h), col.bg);
        p.rect(Rect::new(0.0, 0.0, gw, h), col.gutter);

        let prim = self.doc.primary_sel();
        let caret_lines: Vec<usize> = self.doc.sels.iter().map(|s| self.doc.pos(s.head).line).collect();
        let prim_line = self.doc.pos(prim.head).line;
        let bracket = if self.doc.sels.len() == 1 && prim.is_empty() { self.doc.matching_bracket(prim.head) } else { None };
        let mut toks: Vec<Token> = Vec::new();
        let mut line_toks: Vec<Vec<Token>> = Vec::with_capacity(lines.len());
        let mut runs: Vec<(usize, u32)> = Vec::new();

        // ---- gutter
        for (i, &line) in lines.iter().enumerate() {
            let y = self.row_y(r0 + i);
            // (a number on the first row of a line only)
            if self.line_numbers && vrows[i].1 == 0 {
                let num = (line + 1).to_string();
                let lay = p.text_layout(&num, &style, None);
                let color = if caret_lines.contains(&line) { col.num_active } else { col.num };
                p.draw_text(&lay, self.m.marker + (gw - self.m.marker - self.m.fold - self.m.change - 8.0) - lay.width(), y, color);
            }
        }
        for mk in &self.doc.markers {
            let row = self.line_row(mk.line);
            if row < r0 || row >= r1 || (self.doc.folds.is_hidden(mk.line)) {
                continue;
            }
            let y = self.row_y(row);
            match mk.kind {
                MarkerKind::Breakpoint => p.rounded_rect(Rect::new(3.0, y + self.lh / 2.0 - 4.5, 9.0, 9.0), 4.5, col.breakpoint),
                MarkerKind::BreakpointDisabled => p.border(Rect::new(3.0, y + self.lh / 2.0 - 4.5, 9.0, 9.0), 4.5, 1.5, col.breakpoint),
                MarkerKind::Bookmark => p.rect(Rect::new(4.0, y + 3.0, 6.0, self.lh - 6.0), col.bookmark),
                MarkerKind::Current => {
                    p.rect(Rect::new(tx - 4.0, y, text_right - tx + 4.0, self.lh), col.current_stop);
                    let mid = y + self.lh / 2.0;
                    p.fill(vec![PathVerb::MoveTo(2.0, mid - 4.0), PathVerb::LineTo(8.0, mid - 4.0), PathVerb::LineTo(12.0, mid), PathVerb::LineTo(8.0, mid + 4.0), PathVerb::LineTo(2.0, mid + 4.0), PathVerb::Close], col.stop_arrow);
                }
                MarkerKind::Added => p.rect(Rect::new(gw - self.m.change, y, self.m.change - 1.0, self.lh), col.added),
                MarkerKind::Modified => p.rect(Rect::new(gw - self.m.change, y, self.m.change - 1.0, self.lh), col.modified),
                MarkerKind::Deleted => p.fill(vec![PathVerb::MoveTo(gw - self.m.change, y + self.lh - 4.0), PathVerb::LineTo(gw, y + self.lh), PathVerb::LineTo(gw - self.m.change, y + self.lh + 4.0), PathVerb::Close], col.deleted),
            }
        }
        // diagnostics with no breakpoint: a small mark in the marker column
        for d in &self.doc.diagnostics {
            let row = self.line_row(d.start.line);
            if row < r0 || row >= r1 || d.severity > Severity::Warning || self.doc.markers.iter().any(|m| m.line == d.start.line && matches!(m.kind, MarkerKind::Breakpoint | MarkerKind::BreakpointDisabled)) {
                continue;
            }
            let y = self.row_y(row);
            p.rounded_rect(Rect::new(5.0, y + self.lh / 2.0 - 2.5, 5.0, 5.0), 2.5, col.severity[d.severity as usize]);
        }

        // ---- text
        p.push_clip(Rect::new(gw, 0.0, text_right - gw, h), 0.0);
        let ox = tx - self.scroll_x;
        let lay_line = |p: &Painter, t: &str| p.text_layout(cut(t), &style, None);
        // the matches on the lines in view (index in all matches, range)
        let cur_match = self.doc.find_position().map(|x| x.0);
        let vis_matches: Vec<(usize, Pos, Pos)> = match (&self.doc.find, lines.first(), lines.last()) {
            (Some(f), Some(&a), Some(&b)) => {
                let k = f.matches.partition_point(|m| m.0.line < a);
                f.matches[k..].iter().take_while(|m| m.0.line <= b).enumerate().map(|(i, m)| (k + i, m.0, m.1)).collect()
            }
            _ => Vec::new(),
        };
        for (i, &(line, seg_a, seg_b, last)) in vrows.iter().enumerate() {
            let y = self.row_y(r0 + i);
            toks.clear();
            self.doc.tokens_of(line, &mut toks);
            // (kept for the fold markers)
            line_toks.push(toks.clone());
            let text = self.doc.line(line);
            let lay = lay_line(p, text);
            // the color squares of the line take room before their values
            let ins = self.deco.of(line, text);
            let sw = self.deco.sw;
            let squares = ins.as_ref().map_or(0, |v| color_inlines(v).count()) as f32 * sw;
            self.max_w = self.max_w.max(lay.width() + squares);
            let start = self.doc.line_start(line);
            let raw_x = |c: usize| if c <= lay.text_len() { lay.caret(c).0 } else { lay.width() };
            let x_of = |c: usize| raw_x(c) + ins.as_ref().map_or(0.0, |v| sw * color_inlines(v).take_while(|i| i.start <= c).count() as f32);
            // a row of a wrapped line: its text moves left by the rows before it
            let shift = if seg_a == 0 { 0.0 } else { x_of(seg_a) };
            let ox = ox - shift;
            let selected_here = self.doc.sels.iter().any(|s| !s.is_empty() && s.start() <= start + text.len() && s.end() >= start);
            if line == prim_line && !selected_here && focused {
                p.rect(Rect::new(gw, y, text_right - gw, self.lh), col.current);
            }
            // indent guides
            let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
            let unit = self.doc.tab_size.max(1);
            if seg_a == 0 && !text.trim().is_empty() && !text.starts_with('\t') {
                let mut k = unit;
                while k < indent + 1 && k <= indent {
                    let gx = ox + (k - unit) as f32 * self.cw;
                    if k - unit > 0 || unit <= indent {
                        p.rect(Rect::new(gx.round(), y, 1.0, self.lh), col.guide);
                    }
                    k += unit;
                }
            }
            // a row of a wrapped line shows its own columns only
            let clipped = !(seg_a == 0 && last);
            if clipped {
                let right = if last { text_right } else { ox + x_of(seg_b) };
                p.push_clip(Rect::new(ox + shift, y, (right - ox - shift).max(0.0), self.lh), 0.0);
            }
            // selections
            for (si, s) in self.doc.sels.iter().enumerate() {
                if s.is_empty() || s.end() < start || s.start() > start + text.len() {
                    continue;
                }
                let a = s.start().max(start) - start;
                let b = s.end().min(start + text.len()) - start;
                let x0 = x_of(a);
                let mut x1 = x_of(b);
                if s.end() > start + text.len() {
                    x1 += self.cw * 0.5;
                }
                let c = if si == self.doc.primary || focused { col.sel } else { col.sel_other };
                if x1 > x0 {
                    p.rect(Rect::new(ox + x0, y, x1 - x0, self.lh), c);
                }
            }
            // find matches
            for &(mi, ms, me) in vis_matches.iter().filter(|m| m.1.line == line) {
                let x0 = x_of(ms.col);
                let x1 = x_of(me.col);
                let c = if Some(mi) == cur_match { col.matched_cur } else { col.matched };
                p.rect(Rect::new(ox + x0, y, (x1 - x0).max(2.0), self.lh), c);
            }
            // the matching brackets
            if let Some((ba, bb)) = bracket {
                for o in [ba, bb] {
                    if o >= start && o < start + text.len() {
                        let c = o - start;
                        let x0 = x_of(c);
                        let x1 = x_of(renderfi::rf_text::words::next(text, c));
                        p.border(Rect::new(ox + x0, y, (x1 - x0).max(2.0), self.lh), 1.0, 1.0, col.bracket);
                    }
                }
            }
            // the glyphs in their token colors
            runs.clear();
            let mut at = 0usize;
            let sem = &self.doc.semantic;
            let sk = sem.partition_point(|t| t.end.line < line);
            let sem_here: Vec<_> = sem[sk..].iter().take_while(|t| t.start.line <= line).collect();
            for t in &toks {
                let end = t.end as usize;
                if sem_here.is_empty() {
                    runs.push((end, col.tokens[t.kind as usize]));
                } else {
                    // semantic tokens win over the tokenizer's colors
                    let mut x = at;
                    while x < end {
                        let st = sem_here.iter().find(|s| (s.start.line < line || s.start.col <= x) && (s.end.line > line || s.end.col > x));
                        let (stop, kind) = match st {
                            Some(s) => ((if s.end.line > line { end } else { s.end.col }).min(end), s.kind),
                            None => {
                                let next = sem_here.iter().filter(|s| s.start.line == line && s.start.col > x).map(|s| s.start.col).min().unwrap_or(end);
                                (next.min(end), t.kind)
                            }
                        };
                        runs.push((stop.max(x + 1), col.tokens[kind as usize]));
                        x = stop.max(x + 1);
                    }
                }
                at = end;
            }
            if runs.is_empty() {
                runs.push((text.len(), col.fg));
            }
            match &ins {
                Some(v) if squares > 0.0 => {
                    // the text in pieces, each moved right by the squares
                    // before it (a piece is laid out on its own and kept
                    // in the text cache, like a line)
                    let shown = cut(text);
                    let (mut from, mut k) = (0usize, 0.0f32);
                    let mut piece_runs: Vec<(usize, u32)> = Vec::new();
                    for next in color_inlines(v).map(|i| Some(i.start.min(shown.len()))).chain(std::iter::once(None)) {
                        let to = next.unwrap_or(shown.len());
                        if to > from {
                            piece_runs.clear();
                            piece_runs.extend(runs.iter().filter(|r| r.0 > from).map(|r| (r.0.min(to) - from, r.1)));
                            piece_runs.dedup_by_key(|r| r.0);
                            let piece = p.text_layout(&shown[from..to], &style, None);
                            p.draw_text_runs(&piece, ox + raw_x(from) + k * sw, y, &piece_runs);
                        }
                        let Some(next) = next else { break };
                        if let Some(InlineKind::Color(c)) = color_inlines(v).nth(k as usize).map(|i| i.kind) {
                            swatch(p, Rect::new(ox + raw_x(next) + k * sw, y, sw, self.lh), c, col.fg);
                        }
                        (from, k) = (next, k + 1.0);
                    }
                }
                _ => p.draw_text_runs(&lay, ox, y, &runs),
            }
            // a folded line shows a box after its text
            if self.doc.folds.folded_end(line).is_some() {
                let fx = ox + lay.width() + squares + self.cw;
                p.rounded_rect(Rect::new(fx, y + 2.0, self.cw * 3.0, self.lh - 4.0), 3.0, col.folded);
                let dots = p.text_layout("...", &style, None);
                p.draw_text(&dots, fx + (self.cw * 3.0 - dots.width()) / 2.0, y - 1.0, col.fold);
            }
            // squiggles under diagnostics
            for d in self.doc.diagnostics.iter().filter(|d| d.start.line <= line && d.end.line >= line) {
                let a = if d.start.line == line { d.start.col } else { 0 };
                let b = if d.end.line == line { d.end.col } else { text.len() };
                let (x0, mut x1) = (x_of(a.min(text.len())), x_of(b.min(text.len())));
                if x1 - x0 < self.cw {
                    x1 = x0 + self.cw;
                }
                let c = col.severity[d.severity as usize];
                let base = y + self.lh - 2.5;
                if d.severity == Severity::Hint {
                    p.rect(Rect::new(ox + x0, base + 1.0, x1 - x0, 1.0), c & 0x88FF_FFFF);
                    continue;
                }
                // a zigzag: two pixels up and down
                let mut verbs = vec![PathVerb::MoveTo(ox + x0, base)];
                let mut x = x0;
                let mut up = true;
                while x < x1 {
                    x = (x + 2.0).min(x1);
                    verbs.push(PathVerb::LineTo(ox + x, if up { base - 1.5 } else { base + 0.5 }));
                    up = !up;
                }
                p.stroke(verbs, c, 1.0);
            }
            if clipped {
                p.pop_clip();
            }
            // carets (a caret at the end of a row shows at the start of the next)
            let on_row = |at: usize| at >= start + seg_a && (at < start + seg_b || (last && at <= start + text.len()));
            if focused || self.doc.sels.len() > 1 {
                for s in &self.doc.sels {
                    if on_row(s.head) {
                        let cx0 = ox + x_of(s.head - start);
                        p.rect(Rect::new(cx0.round() - 0.5, y + 1.0, 2.0, self.lh - 2.0), col.caret);
                    }
                }
            }
            // the input method's text at the caret
            if !self.preedit.is_empty() && line == prim_line && on_row(prim.head) {
                let cx0 = ox + x_of(prim.head - start);
                let pl = p.text_layout(&self.preedit, &style, None);
                p.rect(Rect::new(cx0, y, pl.width(), self.lh), col.bg);
                p.draw_text(&pl, cx0, y, col.fg);
                p.rect(Rect::new(cx0, y + self.lh - 2.0, pl.width(), 1.0), col.fg);
            }
        }
        p.pop_clip();

        // ---- fold markers
        for (i, &line) in lines.iter().enumerate() {
            if vrows[i].1 != 0 {
                continue;
            }
            let folded = self.doc.folds.folded_end(line).is_some();
            if !folded && !self.doc.foldable(line, &line_toks[i]) {
                continue;
            }
            let y = self.row_y(r0 + i);
            let (fx, my) = (gw - self.m.change - self.m.fold / 2.0 - 1.0, y + self.lh / 2.0);
            let verbs = if folded {
                vec![PathVerb::MoveTo(fx - 2.0, my - 4.0), PathVerb::LineTo(fx + 2.5, my), PathVerb::LineTo(fx - 2.0, my + 4.0)]
            } else {
                vec![PathVerb::MoveTo(fx - 4.0, my - 2.0), PathVerb::LineTo(fx, my + 2.5), PathVerb::LineTo(fx + 4.0, my - 2.0)]
            };
            // the skin's icon, else the built-in arrow
            let icon = if folded { &col.fold_closed } else { &col.fold_open };
            let side = self.m.fold.min(self.lh).min(col.icon_size);
            if !icon.as_ref().is_some_and(|src| p.svg(src, Rect::new((fx - side / 2.0).round(), (my - side / 2.0).round(), side, side), col.fold)) {
                p.stroke(verbs, col.fold, 1.3);
            }
        }

        // ---- the minimap
        if self.minimap_on {
            self.paint_minimap(p, &col, changes, w - self.m.bar - MINIMAP_W, h);
        }

        // ---- the scroll bar with its overview of matches, problems and carets
        let bx = w - self.m.bar;
        let mark = |p: &mut Painter, line: usize, color: u32, x: f32, wd: f32, last: &mut i32| {
            let y = self.mark_y(line);
            if y as i32 != *last {
                *last = y as i32;
                p.rect(Rect::new(bx + x, y, wd, 2.0), color);
            }
        };
        let mut last = -1;
        for (ms, _) in self.doc.find.as_ref().map_or(&[][..], |f| &f.matches[..]) {
            mark(p, ms.line, col.matched_cur, 1.0, 5.0, &mut last);
        }
        for d in &self.doc.diagnostics {
            let mut last = -1;
            mark(p, d.start.line, col.severity[d.severity as usize], self.m.bar - 5.0, 4.0, &mut last);
        }
        let mut last = -1;
        for s in &self.doc.sels {
            mark(p, self.doc.pos(s.head).line, col.caret, 3.0, self.m.bar - 6.0, &mut last);
        }
        for i in 0..2 {
            if let Some(g) = self.bar_geom(i) {
                for (r, radius, color) in self.bars[i].paint(&g, &col.scrollbar).rects() {
                    p.rounded_rect(r, radius, color);
                }
            }
        }

        // ---- popups: signature help, completions, the tooltip
        let (prim_row, prim_a) = self.place(self.doc.pos(prim.head));
        // (the text of the popups wraps; the lines of the editor do not)
        let wrapped = TextStyle { nowrap: false, ..style };
        if let Some(sig) = &self.signature {
            let lay = p.text_layout(&sig.label, &style, None);
            let pw = (lay.width() + 16.0).min(w - 8.0);
            let doc_lay = (!sig.doc.is_empty()).then(|| p.text_layout(&sig.doc, &style, Some(pw - 16.0)));
            let ph = self.lh + 8.0 + doc_lay.as_ref().map_or(0.0, |d| d.height() + 4.0);
            let x = (ox + self.col_x_estimate(self.doc.pos(prim.head))).clamp(0.0, (w - pw).max(0.0));
            let y = (self.row_y(prim_row) - ph - 2.0).max(0.0);
            p.shadow(Rect::new(x, y, pw, ph), 4.0, 8.0, 0x6000_0000);
            p.rounded_rect(Rect::new(x, y, pw, ph), 4.0, col.popup);
            p.border(Rect::new(x, y, pw, ph), 4.0, 1.0, col.popup_border);
            let mut runs = vec![(sig.label.len(), col.popup_fg)];
            if let Some(&(a, b)) = sig.params.get(sig.active) {
                runs = vec![(a, col.popup_fg), (b, col.tokens[Kind::Function as usize]), (sig.label.len(), col.popup_fg)];
            }
            p.draw_text_runs(&lay, x + 8.0, y + 4.0, &runs);
            if let Some(d) = doc_lay {
                p.draw_text(&d, x + 8.0, y + 8.0 + self.lh, col.num);
            }
        }
        if let (Some(r), Some(c)) = (self.popup_rect(), &self.completion) {
            p.shadow(r, 4.0, 10.0, 0x7000_0000);
            p.rounded_rect(r, col.popup_radius, col.popup);
            p.border(r, col.popup_radius, 1.0, col.popup_border);
            p.push_clip(r, col.popup_radius);
            for (k, &idx) in c.shown.iter().enumerate().skip(c.top).take(POPUP_ROWS) {
                let item = &c.list.items[idx];
                let y = r.y + 2.0 + (k - c.top) as f32 * self.lh;
                if k == c.selected {
                    p.rect(Rect::new(r.x + 2.0, y, r.width - 4.0, self.lh), col.popup_sel);
                }
                let (letter, var) = item.kind.icon();
                // the kind's color is the color of a token
                let ic = Kind::ALL.iter().find(|k| k.css_var() == var).map_or(col.fg, |k| col.tokens[*k as usize]);
                if let Some(color) = item.color {
                    // a color item: the color itself
                    swatch(p, Rect::new(r.x + 5.0, y, self.lh, self.lh), color, col.popup_fg);
                } else {
                    p.rounded_rect(Rect::new(r.x + 6.0, y + 3.0, self.lh - 6.0, self.lh - 6.0), 2.0, (ic & 0x00FF_FFFF) | 0x3300_0000);
                    let il = p.text_layout(&letter.to_string(), &style, None);
                    p.draw_text(&il, r.x + 6.0 + (self.lh - 6.0 - il.width()) / 2.0, y, ic);
                }
                let lay = p.text_layout(&item.label, &style, None);
                p.draw_text(&lay, r.x + self.lh + 4.0, y, col.popup_fg);
                if !item.detail.is_empty() {
                    let dl = p.text_layout(&item.detail, &style, None);
                    let dx = (r.x + r.width - dl.width() - 8.0).max(r.x + self.lh + 12.0 + lay.width());
                    p.draw_text(&dl, dx, y, col.num);
                }
            }
            p.pop_clip();
            // what the selected item is, beside the list (under it when there is no room)
            if let Some(item) = c.current().filter(|i| !i.doc.is_empty()) {
                let dw = 300.0f32.min(w - 8.0);
                let dl = p.text_layout(&item.doc, &wrapped, Some(dw - 16.0));
                let dh = dl.height() + 10.0;
                let (dx, dy) = if r.x + r.width + 2.0 + dw <= w {
                    (r.x + r.width + 2.0, r.y)
                } else if r.x - dw - 2.0 >= 0.0 {
                    (r.x - dw - 2.0, r.y)
                } else {
                    (r.x, r.y + r.height + 2.0)
                };
                let dr = Rect::new(dx, dy, dw, dh);
                p.shadow(dr, 4.0, 10.0, 0x7000_0000);
                p.rounded_rect(dr, col.popup_radius, col.popup);
                p.border(dr, col.popup_radius, 1.0, col.popup_border);
                p.draw_text(&dl, dx + 8.0, dy + 5.0, col.popup_fg);
            }
        }
        if let Some((x, y, text, picture)) = &self.tooltip {
            let lay = p.text_layout(text, &wrapped, Some(420.0));
            let (pw, ph) = picture.as_ref().map_or((0.0, 0.0), |q| (q.width, q.height + 6.0));
            let (tw, th) = (lay.width().max(pw) + 16.0, if text.is_empty() { ph + 4.0 } else { lay.height() + ph + 10.0 });
            let tx0 = x.min(w - tw - 4.0).max(0.0);
            let row_top = self.row_y(((*y as f64 + self.scroll_y) / self.lh as f64) as usize);
            let ty = if row_top - th - 2.0 > 0.0 { row_top - th - 2.0 } else { row_top + self.lh + 2.0 };
            p.shadow(Rect::new(tx0, ty, tw, th), 4.0, 8.0, 0x6000_0000);
            p.rounded_rect(Rect::new(tx0, ty, tw, th), 4.0, col.popup);
            p.border(Rect::new(tx0, ty, tw, th), 4.0, 1.0, col.popup_border);
            if let Some(q) = picture {
                // (squares behind it: a picture with clear parts shows what is clear)
                let r = Rect::new(tx0 + 8.0, ty + 5.0, q.width, q.height);
                checker(p, r, 8.0);
                if q.vector {
                    p.svg(&q.src, r, 0xFF20_2020);
                } else {
                    p.image(&q.src, r);
                }
            }
            if !text.is_empty() {
                p.draw_text(&lay, tx0 + 8.0, ty + 5.0 + ph, col.popup_fg);
            }
        }

        // the input method's box follows the primary caret
        if focused {
            let pl = self.doc.pos(prim.head);
            let lay = p.text_layout(cut(self.doc.line(pl.line)), &style, None);
            let x = ox + if pl.col <= lay.text_len() { lay.caret(pl.col).0 } else { lay.width() } + self.deco.shift(pl.line, self.doc.line(pl.line), pl.col) - self.row_shift(cx, pl.line, prim_a);
            cx.set_ime_area(Rect::new(x, self.row_y(prim_row), 2.0, self.lh));
        }
        let _ = n;
        self.skin.put(col);
    }

    fn paint_minimap(&mut self, p: &mut Painter, col: &Colors, changes: Option<renderfi::rf_text::Change>, x: f32, h: f32) {
        let rows_fit = (h / MINIMAP_LH).ceil().max(1.0) as usize;
        let total = self.doc.folds.row_count(self.doc.line_count());
        // the rows shown follow the scroll: the view's place in the text
        // is the same fraction of the minimap
        let max_first = total.saturating_sub(rows_fit);
        let frac = if self.max_scroll_y() > 0.0 { self.scroll_y / self.max_scroll_y() } else { 0.0 };
        let first = ((frac * max_first as f64).round() as usize).min(max_first);
        self.minimap.first = first;
        // lines the highlighter colored again: their rows again
        if let Some((a, b)) = self.doc.hl.as_mut().and_then(|h| h.take_restyled()) {
            let (ra, rb) = (self.doc.folds.row_of(a), self.doc.folds.row_of(b));
            for t in ra / TILE_ROWS..=rb / TILE_ROWS {
                if let Some(tile) = self.minimap.tiles.get_mut(&t) {
                    for k in 0..TILE_ROWS {
                        let r = t * TILE_ROWS + k;
                        if r >= ra && r <= rb {
                            tile.drawn[k] = false;
                        }
                    }
                }
            }
        }
        // changed lines: their rows again; when lines came or went, every tile after
        if let Some(c) = changes {
            let r0 = self.doc.folds.row_of(c.first);
            if c.removed != c.inserted {
                self.minimap.tiles.retain(|&t, _| (t + 1) * TILE_ROWS <= r0);
            } else {
                for r in r0..r0 + c.inserted.max(1) {
                    if let Some(t) = self.minimap.tiles.get_mut(&(r / TILE_ROWS)) {
                        t.drawn[r % TILE_ROWS] = false;
                    }
                }
            }
        }
        let wpx = MINIMAP_W as u32;
        let tile_h = (TILE_ROWS as f32 * MINIMAP_LH) as u32;
        let row_px = (wpx as f32 * MINIMAP_LH) as usize;
        let (t0, t1) = (first / TILE_ROWS, (first + rows_fit) / TILE_ROWS);
        // tiles far from the view go
        if self.minimap.tiles.len() > 2 * (t1 - t0 + 1) + 8 {
            self.minimap.tiles.retain(|&t, _| t + 4 >= t0 && t <= t1 + 4);
        }
        let valid = self.doc.hl.as_ref().map_or(usize::MAX, |h| h.valid_lines());
        let mut toks = Vec::new();
        p.rect(Rect::new(x, 0.0, MINIMAP_W, h), col.bg);
        for t in t0..=t1 {
            let tile = self.minimap.tiles.remove(&t);
            let mut tile = tile.unwrap_or_else(|| Tile { image: Arc::new(Image::new(wpx, tile_h, Vec::new())), pixels: vec![0; (wpx * tile_h) as usize], drawn: vec![false; TILE_ROWS] });
            let mut changed = false;
            for k in 0..TILE_ROWS {
                if tile.drawn[k] {
                    continue;
                }
                changed = true;
                let row = t * TILE_ROWS + k;
                let base = k * row_px;
                tile.pixels[base..base + row_px].fill(0);
                if row >= total {
                    tile.drawn[k] = true;
                    continue;
                }
                let line = self.doc.folds.line_of(row);
                let exact = self.doc.tokens_of(line, &mut toks) && line < valid;
                let text = self.doc.line(line);
                let mut at = 0usize;
                let mut colx = 0u32;
                let mut put = |colx: u32, c: u32| {
                    // two pixel rows per line, then a gap
                    tile.pixels[base + colx as usize] = c;
                    tile.pixels[base + (wpx + colx) as usize] = c;
                };
                let plain = [Token { end: text.len() as u32, kind: Kind::Plain }];
                for tk in if toks.is_empty() { &plain[..] } else { &toks[..] } {
                    let c = premul(col.tokens[tk.kind as usize], 0xC0);
                    for ch in text[at.min(text.len())..(tk.end as usize).min(text.len())].chars() {
                        if !ch.is_whitespace() && colx < wpx {
                            put(colx, c);
                        }
                        colx += if ch == '\t' { 4 } else { 1 };
                    }
                    at = tk.end as usize;
                }
                tile.drawn[k] = exact;
            }
            if changed {
                tile.image = Arc::new(tile.image.next(wpx, tile_h, tile.pixels.clone()));
            }
            let y = (t * TILE_ROWS) as f32 * MINIMAP_LH - first as f32 * MINIMAP_LH;
            p.draw_image(&tile.image, Rect::new(x, y, wpx as f32, tile_h as f32));
            self.minimap.tiles.insert(t, tile);
        }
        // the part in view
        // (with word wrap the minimap has a row per line: the line at the top of the view)
        let view_row = if self.wrap { self.doc.folds.row_of(self.row_line((self.scroll_y / self.lh as f64) as usize).0) as f64 } else { self.scroll_y / self.lh as f64 };
        let top = (view_row - first as f64) as f32 * MINIMAP_LH;
        let len = (self.size.height / self.lh) * MINIMAP_LH;
        p.rect(Rect::new(x, top, MINIMAP_W, len), col.slider);
    }
}

impl NativeWidget for CodeEditor {
    /// The find bar (made by the widgets) is a child node: the editor puts
    /// it at the top right, over the text.
    fn places_children(&self) -> bool {
        true
    }

    fn layout(&mut self, _cx: &mut WidgetCx, size: Size, children: &mut Children) {
        // (the column of the scroll bar and the minimap stays free)
        let right = self.m.bar + if self.minimap_on { MINIMAP_W } else { 0.0 } + 4.0;
        let room = (size.width - right - 8.0).max(0.0);
        self.bar_h = 0.0;
        for i in 0..children.len() {
            let want = children.measure(i, Size::new(room, f32::INFINITY));
            if want.height <= 0.0 {
                continue;
            }
            let w = want.width.min(room);
            children.place(i, Rect::new((size.width - right - w).max(0.0), 0.0, w, want.height));
            self.bar_h = self.bar_h.max(want.height);
        }
    }

    fn heap_bytes(&self) -> usize {
        self.doc.heap_bytes() + renderfi::mem::vec_bytes(&self.events)
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        rf_trace::zone!("code-editor.paint");
        self.paint_impl(cx, p);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        self.now = cx.time();
        if self.size.width == 0.0 {
            self.size = cx.size();
        }
        self.sync_rows();
        match event {
            Event::PointerDown { x, y, button, mods } => self.pointer_down(cx, *x, *y, *button, *mods),
            Event::PointerMove { x, y, mods, .. } => {
                self.pointer_move(cx, *x, *y, *mods);
                if self.drag != Drag::None { Handled::Yes } else { Handled::No }
            }
            Event::PointerUp { x, y, .. } => {
                self.pointer_up(cx, *x, *y);
                Handled::Yes
            }
            Event::PointerLeave => {
                self.hover_bars(cx, None);
                self.pointer = None;
                self.over = Over::Text;
                if self.tooltip.take().is_some() {
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::Wheel { dx, dy, mods, .. } => {
                let before = (self.scroll_x, self.scroll_y);
                self.bars.iter_mut().for_each(Scrollbar::stop);
                let (dx, dy) = if mods.shift && *dx == 0.0 { (*dy, 0.0) } else { (*dx, *dy) };
                self.scroll_x += dx;
                self.scroll_y += dy as f64;
                self.clamp_scroll();
                self.tooltip = None;
                if before == (self.scroll_x, self.scroll_y) {
                    return Handled::No;
                }
                cx.request_repaint();
                Handled::Yes
            }
            Event::Key { key, pressed: true, mods } => self.key(cx, key, *mods),
            Event::Key { .. } => Handled::No,
            Event::Text(t) => {
                if t.is_empty() || t.chars().all(|c| c.is_control() && c != '\n' && c != '\t') {
                    return Handled::No;
                }
                self.preedit.clear();
                self.typed(cx, t);
                Handled::Yes
            }
            Event::ImePreedit(t) => {
                self.preedit = t.clone();
                cx.request_repaint();
                Handled::Yes
            }
            Event::FocusIn | Event::FocusOut => {
                if matches!(event, Event::FocusOut) {
                    self.completion = None;
                    self.signature = None;
                }
                cx.request_repaint();
                Handled::No
            }
            Event::Frame { time } => {
                self.frame(cx, *time);
                Handled::Yes
            }
            Event::AccessSetValue { id, value } if matches!(*id, ACCESS_VBAR | ACCESS_HBAR) => {
                let i = (*id == ACCESS_HBAR) as usize;
                self.bars[i].stop();
                self.set_bar_pos(i, *value);
                cx.request_repaint();
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        self.edit_command(cx, command)
    }

    fn paste(&mut self, cx: &mut WidgetCx, text: &str) -> Handled {
        if self.paste_text(cx, text) { Handled::Yes } else { Handled::No }
    }

    fn selected_text(&self) -> Option<String> {
        (!self.doc.sels.iter().all(Sel::is_empty)).then(|| self.doc.copy_text())
    }

    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        let on_bar = matches!(self.drag, Drag::Bar(_)) || self.bar_geom(1).is_some_and(|g| g.contains(x, y));
        if matches!(self.drag, Drag::Scrub { moved: true, .. }) {
            return Some("ew-resize");
        }
        if on_bar || x < self.text_x() || x >= self.size.width - self.right_w() {
            return Some("default");
        }
        Some(match self.over {
            Over::Swatch if self.drag == Drag::None => "pointer",
            Over::Number if self.drag == Drag::None => "ew-resize",
            _ => "text",
        })
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        self.read_props(cx, Some(changed));
        self.sync_rows();
        self.flush(cx);
    }

    fn inspect(&self, cx: &WidgetCx, b: &mut renderfi::InspectBuilder) {
        self.regions(cx, b);
    }

    fn set_region(&mut self, cx: &mut WidgetCx, part: &renderfi::RegionPath, name: &str, value: &renderfi::Value) -> Result<(), String> {
        self.now = cx.time();
        self.set_part_value(cx, part, name, value)
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "textbox", &cx.prop_string("label"), Rect::new(0.0, 0.0, s.width, s.height));
        let p = self.doc.pos(self.doc.primary_sel().head);
        b.value(self.doc.line(p.line));
        b.focused(cx.is_focused());
        b.end();
        // the scroll bars: a screen reader can set where they are
        for (i, id) in [ACCESS_VBAR, ACCESS_HBAR].into_iter().enumerate() {
            if let Some(g) = self.bar_geom(i) {
                g.describe(b, id);
            }
        }
    }
}

/// Accessibility ids of the scroll bars (the text box is 1).
const ACCESS_VBAR: u64 = 2;
const ACCESS_HBAR: u64 = 3;

impl CodeEditor {
    pub(crate) fn reveal_next(&mut self) {
        self.reveal = true;
    }
}
