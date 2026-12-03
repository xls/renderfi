//! The `math` node: one native widget per formula.
//!
//! The source (`tex`, or MathML as the element's content) is parsed when it
//! changes, laid out when the source, the font, the font size or the style
//! changes, and painted into the engine's per-node display list. A frame
//! that only shows the formula again shares that list (`Cmd::List`): no
//! parsing, no layout, no new commands.
//!
//! With `editable` the widget is an equation editor ([`crate::edit`]): it
//! takes the focus and typed text, and keeps a caret and a selection of
//! its own. Each edit writes the formula back to its source property
//! (`text` as MathML, or `tex`), so a binding `{bind path}` follows.

use crate::edit::{Command, EditState, Editor, Geometry, Move};
use crate::layout::{Item, Layout, Metrics, layout, layout_edit};
use crate::tree::Node;
use crate::{mathml, speech, tex};
use renderfi::flags;
use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Selectable, Size};
use renderfi::{Atom, Clip, EditCommand, Error, FontId, Key, Kind, Modifiers, NodeId, PointerButton, PropDesc, Rect, Ui, Value, WidgetCx};
use std::sync::{Arc, Mutex};

/// What the formulas of one `Ui` share.
struct Shared {
    /// The math font used when CSS names no other.
    font: FontId,
    metrics: Mutex<Metrics>,
}

/// How often a formula was parsed and laid out (for tests and timings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MathStats {
    pub parses: u32,
    pub layouts: u32,
}

/// The beforeinput callback of an editable formula: it gets the inputType
/// (`insertText`, `insertFraction`, `deleteContentBackward` ...) and the
/// inserted text, and returns false to cancel the edit.
pub type MathBeforeInput = Box<dyn FnMut(&str, Option<&str>) -> bool + Send>;

/// The editor of an editable formula, and where its rows are drawn.
struct Live {
    ed: Editor,
    geo: Geometry,
    /// The source this widget wrote last: when the property comes back
    /// with it (a binding), the editor keeps its caret and history.
    written: Option<Arc<str>>,
    /// A press started a selection with the pointer.
    drag: bool,
    filter: Option<MathBeforeInput>,
}

/// The widget of a `math` node.
pub struct MathWidget {
    shared: Arc<Shared>,
    /// The source as written and whether it is TeX (else MathML).
    source: Arc<str>,
    is_tex: bool,
    tree: Node,
    /// The layout and what it was made for: font, font size, display
    /// style, and the edit it shows.
    layout: Option<((FontId, u32, bool, u32), Layout)>,
    /// The baseline below the top of the box.
    baseline: f32,
    stats: MathStats,
    /// `tex`, `text`, `alttext`, `editable`.
    watch: [Atom; 4],
    /// The `auto` keyword of `math-style`.
    auto: Atom,
    /// With `editable`: the editor.
    live: Option<Box<Live>>,
    /// Counts the edits and moves, so the layout follows them.
    rev: u32,
}

impl MathWidget {
    fn new(cx: &mut WidgetCx, shared: Arc<Shared>) -> MathWidget {
        let watch = ["tex", "text", "alttext", "editable"].map(|n| cx.atom(n));
        let mut w = MathWidget { shared, source: Arc::from(""), is_tex: false, tree: Node::Row(Vec::new()), layout: None, baseline: 0.0, stats: MathStats::default(), watch, auto: cx.atom("auto"), live: None, rev: 0 };
        w.read(cx);
        w
    }

    /// Parse the source from the node's properties, and name the node for
    /// screen readers.
    fn read(&mut self, cx: &mut WidgetCx) {
        let tex = cx.prop_string("tex");
        self.is_tex = !tex.is_empty();
        self.source = if self.is_tex { tex } else { cx.prop_string("text") };
        let editable = cx.prop_bool("editable");
        let ours = self.live.as_ref().is_some_and(|l| l.written.as_deref() == Some(&*self.source));
        if !editable {
            self.live = None;
            self.tree = self.parse();
            self.stats.parses += 1;
        } else if !ours {
            let tree = self.parse();
            match &mut self.live {
                // a new formula from outside: the history starts over
                Some(live) => live.ed.set_tree(tree),
                None => self.live = Some(Box::new(Live { ed: Editor::new(tree), geo: Geometry::default(), written: None, drag: false, filter: None })),
            }
            self.stats.parses += 1;
            if !cx.prop_bool("focusable") {
                cx.set("focusable", true);
            }
        }
        if let Some(live) = &self.live {
            self.tree = live.ed.tree().clone();
        }
        self.rev += 1;
        self.layout = None;
        self.name(cx);
    }

    fn parse(&self) -> Node {
        let parsed = if self.is_tex { tex::parse(&self.source) } else { mathml::parse(&self.source) };
        parsed.unwrap_or_else(|e| Node::error(e.to_string()))
    }

    /// The name for screen readers: `alttext`, else the spoken formula.
    fn name(&self, cx: &mut WidgetCx) {
        let alt = cx.prop_string("alttext");
        let label = if alt.is_empty() { speech::speak(&self.tree) } else { alt.to_string() };
        if *cx.prop_string("label") != *label {
            cx.set("label", label);
        }
    }

    /// Display style: `math-style` on the node, else the `--rf-math-style`
    /// variable of a stylesheet, else what `display` says (a block is in
    /// display style, as `<math display="block">` in HTML).
    fn display(&self, cx: &WidgetCx) -> bool {
        let style = match cx.prop("math-style") {
            Value::Atom(a) if a != self.auto => cx.context().atom_name(a),
            _ => cx.var("--rf-math-style").map(|v| Arc::from(v.trim())),
        };
        match style.as_deref() {
            Some("normal") => true,
            Some("compact") => false,
            _ => cx.style().is_some_and(|s| s.layout.display == rf_layout::Display::Block),
        }
    }

    /// The math font: `math-font`, else the `font-family` when it names a
    /// math font, else the one the type was registered with.
    fn font(&self, cx: &WidgetCx) -> FontId {
        let fonts = cx.fonts();
        let is_math = |id: &FontId| fonts.get(*id).is_some_and(|f| f.math().is_some());
        let named = cx.prop_string("math-font");
        let named = if named.is_empty() { cx.var("--rf-math-font").map(|v| v.trim().trim_matches(['"', '\''])) } else { Some(&*named) };
        let named = named.and_then(|name| fonts.match_family(name, 400, false));
        named.filter(is_math).or_else(|| cx.font(&cx.text_style()).filter(is_math)).unwrap_or(self.shared.font)
    }

    /// The layout for the node's style now, made again only when the font,
    /// the size, the style or the source changed.
    fn ensure(&mut self, cx: &WidgetCx) -> &Layout {
        let key = (self.font(cx), cx.text_style().font_size.to_bits(), self.display(cx), self.rev);
        if self.layout.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut metrics = self.shared.metrics.lock().unwrap_or_else(|e| e.into_inner());
            let size = f32::from_bits(key.1);
            let l = match &mut self.live {
                Some(live) => {
                    // the editor's tree with the text being typed, and
                    // where each row went
                    let (tree, overlay) = live.ed.display_tree();
                    let l = layout_edit(&tree, cx.fonts(), key.0, size, key.2, &mut metrics);
                    live.geo = Geometry::build(&tree, &l, overlay.as_ref());
                    l
                }
                None => layout(&self.tree, cx.fonts(), key.0, size, key.2, &mut metrics),
            };
            // the baseline on a whole pixel, as text has it
            self.baseline = l.ascent.ceil();
            self.layout = Some((key, l));
            self.stats.layouts += 1;
        }
        &self.layout.as_ref().unwrap().1
    }

    /// The formula for the clipboard: the source as text, MathML as HTML.
    pub fn clip(&self) -> Clip {
        let display = self.layout.as_ref().is_some_and(|(k, _)| k.2);
        Clip { text: self.source.to_string(), html: Some(mathml::write(&self.tree, display)) }
    }

    /// The parsed formula.
    pub fn tree(&self) -> &Node {
        &self.tree
    }

    /// The layout of the last measure or paint.
    pub fn layout(&self) -> Option<&Layout> {
        self.layout.as_ref().map(|(_, l)| l)
    }

    pub fn stats(&self) -> MathStats {
        self.stats
    }

    /// How far the baseline of the formula is below the top of its box.
    pub fn baseline_offset(&self) -> f32 {
        self.baseline
    }

    /// The editor, with `editable`.
    pub fn editor(&self) -> Option<&Editor> {
        self.live.as_ref().map(|l| &l.ed)
    }

    /// Where the rows of the editor were drawn (layout units: see
    /// [`Geometry`]), with `editable`.
    pub fn geometry(&self) -> Option<&Geometry> {
        self.live.as_ref().map(|l| &l.geo)
    }

    /// Where the formula starts in the content box: x, and the baseline.
    pub fn origin(&self, cx: &WidgetCx) -> (f32, f32) {
        let width = self.layout.as_ref().map_or(0.0, |(_, l)| l.width);
        let x0 = if self.layout.as_ref().is_some_and(|(k, _)| k.2) { ((cx.size().width - width) / 2.0).max(0.0).round() } else { 0.0 };
        (x0, self.baseline)
    }

    // ---- editing ----------------------------------------------------------------

    /// Run an edit of the editor: ask the beforeinput callback, then write
    /// the formula back and send the actions. True when it changed
    /// anything (the formula or the selection).
    fn apply(&mut self, cx: &mut WidgetCx, input_type: &'static str, data: Option<&str>, f: impl FnOnce(&mut Editor) -> bool) -> bool {
        let Some(live) = self.live.as_mut() else { return false };
        if let Some(filter) = &mut live.filter
            && !filter(input_type, data)
        {
            return false;
        }
        let before = live.ed.tree().clone();
        let changed = f(&mut live.ed);
        if *live.ed.tree() != before {
            self.edited(cx, input_type);
        } else if changed {
            self.moved(cx);
        }
        changed
    }

    /// After an edit: the source property, the name, the layout, and the
    /// beforeinput and input actions.
    fn edited(&mut self, cx: &mut WidgetCx, input_type: &'static str) {
        let display = self.layout.as_ref().is_some_and(|(k, _)| k.2);
        let Some(live) = self.live.as_mut() else { return };
        let (prop, source) = if self.is_tex { ("tex", live.ed.tex()) } else { ("text", live.ed.mathml(display)) };
        let source: Arc<str> = Arc::from(source);
        live.written = Some(source.clone());
        self.source = source.clone();
        self.tree = live.ed.tree().clone();
        cx.set(prop, Value::String(source));
        self.name(cx);
        self.rev += 1;
        cx.request_layout();
        cx.request_repaint();
        cx.fire("beforeinput", input_type);
        cx.fire("input", input_type);
        cx.fire("selectionchange", Value::Null);
        cx.selection_changed();
    }

    /// After the caret or the selection moved.
    fn moved(&mut self, cx: &mut WidgetCx) {
        // (a typed `\` command or an input method's text is in the layout)
        self.rev += 1;
        cx.request_layout();
        cx.request_repaint();
        cx.fire("selectionchange", Value::Null);
        cx.selection_changed();
    }

    /// Run a command (the toolbar, the C API, the keys).
    pub fn command_edit(&mut self, cx: &mut WidgetCx, cmd: &Command) -> bool {
        let data = match cmd {
            Command::InsertText(t) | Command::InsertSymbol(t) | Command::InsertTex(t) | Command::SetMathml(t) => Some(t.clone()),
            _ => None,
        };
        self.apply(cx, cmd.input_type(), data.as_deref(), |ed| ed.run(cmd))
    }

    /// Copy the selection to the clipboard. False when nothing is selected.
    fn copy_selection(&self, cx: &mut WidgetCx) -> bool {
        match self.selection_clip() {
            Some(clip) => {
                cx.copy_clip(clip);
                true
            }
            None => false,
        }
    }

    /// The selection as the clipboard has it: the linear form (TeX) as
    /// text, MathML as HTML.
    fn selection_clip(&self) -> Option<Clip> {
        let (text, html) = self.live.as_ref()?.ed.copy()?;
        Some(Clip { text, html: Some(html) })
    }

    fn key(&mut self, cx: &mut WidgetCx, key: &Key, mods: Modifiers) -> Handled {
        let shortcut = mods.ctrl || mods.logo;
        let mv = match key {
            Key::Left => Some(Move::Left),
            Key::Right => Some(Move::Right),
            Key::Up => Some(Move::Up),
            Key::Down => Some(Move::Down),
            Key::Home => Some(Move::Home),
            Key::End => Some(Move::End),
            _ => None,
        };
        if let Some(m) = mv {
            let Some(live) = self.live.as_mut() else { return Handled::No };
            let moved = live.ed.move_caret(m, mods.shift, Some(&live.geo));
            if moved {
                self.moved(cx);
            }
            // (Up and Down that go nowhere scroll the page)
            return if moved || !matches!(m, Move::Up | Move::Down) { Handled::Yes } else { Handled::No };
        }
        let used = match key {
            Key::Backspace => {
                self.command_edit(cx, &Command::DeleteBackward);
                true
            }
            Key::Delete => {
                self.command_edit(cx, &Command::DeleteForward);
                true
            }
            Key::Escape => {
                let cancelled = self.live.as_mut().is_some_and(|l| l.ed.cancel_command());
                if cancelled {
                    self.moved(cx);
                }
                cancelled
            }
            Key::Enter if self.live.as_ref().is_some_and(|l| l.ed.command_text().is_some()) => {
                self.apply(cx, "insertText", None, |ed| {
                    ed.finish_command();
                    true
                });
                true
            }
            Key::Char('m' | 'M') if shortcut => {
                self.command_edit(cx, &Command::Matrix { rows: 2, cols: 2 });
                true
            }
            _ => false,
        };
        if used { Handled::Yes } else { Handled::No }
    }

    /// Paint the selection (behind the formula) or the caret (over it).
    fn paint_edit(&self, cx: &mut WidgetCx, p: &mut Painter, behind: bool) {
        let Some(live) = &self.live else { return };
        if !cx.is_focused() || cx.is_disabled() {
            return;
        }
        let (x0, baseline) = self.origin(cx);
        let color = cx.text_style().color;
        let scale = if p.pixel_scale() > 0.0 { p.pixel_scale() } else { 1.0 };
        match (live.ed.selection(), behind) {
            (Some((path, s, e)), true) => {
                if let Some((a, b, top, bottom)) = live.geo.range(&path, s, e) {
                    let fill = cx.color_var("--rf-selection", (color & 0x00FF_FFFF) | 0x4D00_0000);
                    p.rect(Rect::new(x0 + a, baseline + top, b - a, bottom - top), fill);
                }
            }
            (None, false) => {
                if let Some((x, top, bottom)) = live.geo.caret(live.ed.caret()) {
                    let w = (scale.round().max(1.0)) / scale;
                    let x = ((x0 + x) * scale).round() / scale;
                    p.rect(Rect::new(x - w / 2.0, baseline + top, w, bottom - top), color);
                    cx.set_ime_area(Rect::new(x, baseline + top, 1.0, bottom - top));
                }
            }
            _ => {}
        }
    }
}

impl NativeWidget for MathWidget {
    fn measure(&mut self, cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        let l = self.ensure(cx);
        let (width, descent) = (l.width.ceil(), l.descent.ceil());
        Some(Size::new(width, self.baseline + descent))
    }

    fn baseline(&self) -> Option<f32> {
        Some(self.baseline)
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let size = cx.size();
        let color = cx.text_style().color;
        let display = self.display(cx);
        let before = self.stats.layouts;
        self.ensure(cx);
        if self.stats.layouts != before {
            // laid out for a style the node was not measured with (a CSS
            // variable changed): its size may be another now
            cx.request_layout();
        }
        self.paint_edit(cx, p, true);
        let baseline = self.baseline;
        let l = &self.layout.as_ref().unwrap().1;
        // a block is centred in its box
        let x0 = if display { ((size.width - l.width) / 2.0).max(0.0).round() } else { 0.0 };
        let scale = p.pixel_scale();
        // rules on whole device pixels, at least one thick
        let snap = |v: f32| (v * scale).round() / scale;
        let thick = |v: f32| (v * scale).round().max(1.0) / scale;
        let mut run: Vec<(FontId, renderfi::rf_text::GlyphId, f32, f32, f32)> = Vec::new();
        let mut run_color = color;
        for item in &l.items {
            match *item {
                Item::Glyph { font, glyph, x, y, size, color: c } => {
                    let c = c.unwrap_or(color);
                    if c != run_color {
                        p.glyphs(run_color, run.drain(..));
                        run_color = c;
                    }
                    run.push((font, glyph, x0 + x, baseline + y, size));
                }
                Item::Rule { x, y, width, height, color: c } => {
                    let (w, h) = if width < height { (thick(width), height) } else { (width, thick(height)) };
                    p.rect(Rect::new(snap(x0 + x), snap(baseline + y), w, h), c.unwrap_or(color));
                }
                Item::Line { x0: ax, y0: ay, x1: bx, y1: by, width, color: c } => p.line(x0 + ax, baseline + ay, x0 + bx, baseline + by, c.unwrap_or(color), width.max(1.0 / scale)),
                Item::Mark(_) => {}
            }
        }
        p.glyphs(run_color, run);
        self.paint_edit(cx, p, false);
        if self.live.is_some() {
            // the focus ring of an editor (the keyboard gave it the focus)
            cx.focus_ring(p, Rect::new(-3.0, -3.0, size.width + 6.0, size.height + 6.0), 4.0);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        if self.live.is_none() {
            return Handled::No;
        }
        let (x0, baseline) = self.origin(cx);
        match event {
            Event::PointerDown { x, y, button: PointerButton::Primary, mods } => {
                let live = self.live.as_mut().unwrap();
                if let Some(p) = live.geo.nearest(x - x0, y - baseline) {
                    let anchor = if mods.shift { live.ed.anchor().clone() } else { p.clone() };
                    live.ed.set_selection(anchor, p);
                    live.drag = true;
                    self.moved(cx);
                }
                Handled::Yes
            }
            Event::PointerMove { x, y, buttons, .. } if buttons & 1 != 0 && self.live.as_ref().is_some_and(|l| l.drag) => {
                let live = self.live.as_mut().unwrap();
                if let Some(p) = live.geo.nearest(x - x0, y - baseline)
                    && p != *live.ed.caret()
                {
                    let anchor = live.ed.anchor().clone();
                    live.ed.set_selection(anchor, p);
                    self.moved(cx);
                }
                Handled::Yes
            }
            Event::PointerUp { .. } => {
                let live = self.live.as_mut().unwrap();
                let was = std::mem::take(&mut live.drag);
                if was { Handled::Yes } else { Handled::No }
            }
            Event::Key { key, pressed: true, mods } => self.key(cx, key, *mods),
            Event::Text(text) => {
                // an input method's text commits: it is typed
                let composed = self.live.as_ref().is_some_and(|l| !l.ed.preedit().is_empty());
                if let Some(live) = self.live.as_mut() {
                    live.ed.set_preedit("");
                }
                // a template typed by its key says what it makes
                let kind = match text.as_str() {
                    _ if composed => "insertCompositionText",
                    "/" => "insertFraction",
                    "^" => "insertSuperscript",
                    "_" => "insertSubscript",
                    "(" | "[" | "{" => "insertParentheses",
                    _ => "insertText",
                };
                let text = text.clone();
                let changed = self.apply(cx, kind, Some(&text), |ed| ed.type_text(&text));
                if !changed && composed {
                    self.moved(cx);
                }
                Handled::Yes
            }
            Event::ImePreedit(text) => {
                if let Some(live) = self.live.as_mut() {
                    live.ed.set_preedit(text);
                }
                self.moved(cx);
                Handled::Yes
            }
            Event::FocusIn | Event::FocusOut => {
                if matches!(event, Event::FocusOut)
                    && let Some(live) = self.live.as_mut()
                {
                    live.ed.set_preedit("");
                    live.drag = false;
                    let had = live.ed.command_text().is_some();
                    if had {
                        self.apply(cx, "insertText", None, |ed| {
                            ed.finish_command();
                            true
                        });
                    }
                }
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        self.live.is_some().then_some("text")
    }

    fn takes_text(&self) -> bool {
        self.live.is_some()
    }

    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        if self.live.is_none() {
            return Handled::No;
        }
        match command {
            EditCommand::Copy => {
                self.copy_selection(cx);
            }
            EditCommand::Cut => {
                if self.copy_selection(cx) {
                    self.apply(cx, "deleteByCut", None, Editor::cut);
                }
            }
            EditCommand::Paste => cx.request_paste(),
            EditCommand::SelectAll => {
                self.command_edit(cx, &Command::SelectAll);
            }
            EditCommand::Undo => {
                self.command_edit(cx, &Command::Undo);
            }
            EditCommand::Redo => {
                self.command_edit(cx, &Command::Redo);
            }
        }
        Handled::Yes
    }

    fn paste(&mut self, cx: &mut WidgetCx, text: &str) -> Handled {
        if self.live.is_none() {
            return Handled::No;
        }
        self.apply(cx, "insertFromPaste", Some(text), |ed| ed.paste(text));
        Handled::Yes
    }

    /// An editable formula: a box for the screen reader that has the
    /// formula in its linear form as its value, and a status line that
    /// says where the caret is.
    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let Some(live) = &self.live else { return };
        let size = cx.size();
        b.begin(1, "textbox", "equation", Rect::new(0.0, 0.0, size.width, size.height));
        b.value(&live.ed.tex());
        b.focused(cx.is_focused());
        b.end();
        b.begin(2, "status", &live.ed.describe(), Rect::new(0.0, 0.0, size.width, size.height));
        b.end();
    }

    // region: select
    /// A formula is selected as a whole, like an image in text. The
    /// engine does it: `user-select` decides whether a press selects, the
    /// selection joins that of the text around the formula, and the
    /// engine paints it and copies it. An editable formula keeps a
    /// selection of its own.
    fn selectable(&self) -> Selectable<'_> {
        if self.live.is_some() { Selectable::Own } else { Selectable::Whole }
    }

    /// For the clipboard: the source as text, MathML as HTML (with
    /// `editable`: the selection, its linear form as text).
    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        if self.live.is_some() { self.selection_clip() } else { Some(self.clip()) }
    }
    // endregion

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.iter().any(|a| self.watch.contains(a)) {
            self.read(cx);
            cx.request_layout();
        }
    }
}

/// The font built into the crate: Latin Modern Math (GUST Font License,
/// see `fonts/README.md`). The bytes are not copied; only what is read of
/// them is loaded.
#[cfg(feature = "bundled-font")]
pub fn bundled_font() -> renderfi::Font {
    static BYTES: &[u8] = include_bytes!("../fonts/latinmodern-math.otf");
    renderfi::Font::from_font_bytes(renderfi::rf_text::FontBytes::from_static(BYTES), 0).expect("the bundled math font parses")
}

/// Register the `math` node type with the bundled font. Call it once per
/// `Ui` (calling it again does nothing). An app that never calls it has no
/// math font in memory.
#[cfg(feature = "bundled-font")]
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    if ui.context().remote().find_type("math").is_some() {
        return Ok(());
    }
    let font = ui.fonts_mut().add(bundled_font());
    register_with_font(ui, font)
}

/// Register the `math` node type with a math font of the app (a font of
/// `ui.fonts()` with a `MATH` table). A node can still choose another one
/// with `math-font` or `font-family`.
pub fn register_with_font(ui: &mut Ui, font: FontId) -> Result<(), Error> {
    if ui.context().remote().find_type("math").is_some() {
        return Ok(());
    }
    let ctx = ui.context();
    let auto = ctx.intern("auto");
    let styles = Kind::Enum(vec![auto, ctx.intern("normal"), ctx.intern("compact")]);
    let layout = |name: &str, kind: Kind, default: Value, doc: &str| PropDesc::new(name, kind, default).with_flags(flags::LAYOUT | flags::PAINT).with_doc(doc);
    let props = vec![
        layout("tex", Kind::String, "".into(), "The formula as TeX math. When set, it is used instead of the MathML content."),
        layout("text", Kind::String, "".into(), "The formula as MathML: the content of the element."),
        layout("math-style", styles, auto.into(), "normal: display style (big operators, limits above and below). compact: inline style. auto: the --rf-math-style variable of a stylesheet, else normal for a node with display: block and compact for others."),
        layout("math-font", Kind::String, "".into(), "The family name of a font with a MATH table. Empty: the --rf-math-font variable of a stylesheet, else the font-family when it is a math font, else the registered math font."),
        layout("editable", Kind::Bool, false.into(), "An equation editor: a caret that moves through the parts of the formula, typing with templates (/ ^ _ sqrt), undo, the clipboard. Each edit writes the formula back to tex (when it is set) or text (as MathML)."),
        PropDesc::new("alttext", Kind::String, "").with_doc("The text for screen readers. Empty: a spoken form made from the formula."),
    ];
    let defaults = [("role", Value::from("math")), ("cursor", Value::from("default"))];
    let shared = Arc::new(Shared { font, metrics: Mutex::new(Metrics::default()) });
    ui.register_native("math", "box", props, &defaults, move |cx| Box::new(MathWidget::new(cx, shared.clone())))?;
    Ok(())
}

/// How often the formula of `node` was parsed and laid out.
pub fn stats(ui: &mut Ui, node: NodeId) -> Option<MathStats> {
    ui.with_native::<MathWidget, _>(node, |w, _| w.stats())
}

/// Run an edit command on an editable formula (`<math editable>`), like
/// a button of a toolbar: one undo step, with the beforeinput and input
/// actions of an edit by the user (take them with `Ui::take_actions`).
/// `Some(changed)`: the node is an editable formula; `None`: it is not.
pub fn edit(ui: &mut Ui, node: NodeId, command: &Command) -> Option<bool> {
    ui.with_native::<MathWidget, _>(node, |w, cx| if w.live.is_some() { Some(w.command_edit(cx, command)) } else { None }).flatten()
}

/// Copy, cut or paste on an editable formula, as the edit keys do. Paste
/// asks the host for the clipboard (the text comes back to the widget).
pub fn clipboard(ui: &mut Ui, node: NodeId, command: EditCommand) -> Option<bool> {
    ui.with_native::<MathWidget, _>(node, |w, cx| if w.live.is_some() { Some(w.command(cx, command) == Handled::Yes) } else { None }).flatten()
}

/// The state of an editable formula for a toolbar: undo, redo, the
/// selection, the part the caret is in.
pub fn edit_state(ui: &mut Ui, node: NodeId) -> Option<EditState> {
    ui.with_native::<MathWidget, _>(node, |w, _| w.editor().map(Editor::state)).flatten()
}

/// The formula of an editable formula as MathML.
pub fn edit_mathml(ui: &mut Ui, node: NodeId) -> Option<String> {
    ui.with_native::<MathWidget, _>(node, |w, cx| {
        let display = w.display(cx);
        w.editor().map(|e| e.mathml(display))
    })
    .flatten()
}

/// Set the beforeinput callback of an editable formula: it sees each edit
/// before it happens and can cancel it (`preventDefault`). None removes
/// it. False when the node is not an editable formula.
pub fn set_before_input(ui: &mut Ui, node: NodeId, callback: Option<MathBeforeInput>) -> bool {
    ui.with_native::<MathWidget, _>(node, |w, _| match &mut w.live {
        Some(live) => {
            live.filter = callback;
            true
        }
        None => false,
    })
    .unwrap_or(false)
}

/// Read the editor of an editable formula (the caret, the selection, the
/// tree) and where its rows are drawn.
pub fn with_editor<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&Editor, &Geometry) -> R) -> Option<R> {
    ui.with_native::<MathWidget, _>(node, |w, _| w.live.as_ref().map(|l| f(&l.ed, &l.geo))).flatten()
}

/// Move the caret of an editable formula, as the arrow keys do. `extend`:
/// Shift is held.
pub fn move_caret(ui: &mut Ui, node: NodeId, m: Move, extend: bool) -> bool {
    ui.with_native::<MathWidget, _>(node, |w, cx| {
        let Some(live) = w.live.as_mut() else { return false };
        let moved = live.ed.move_caret(m, extend, Some(&live.geo));
        if moved {
            w.moved(cx);
        }
        moved
    })
    .unwrap_or(false)
}
