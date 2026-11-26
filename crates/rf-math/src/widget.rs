//! The `math` node: one native widget per formula.
//!
//! The source (`tex`, or MathML as the element's content) is parsed when it
//! changes, laid out when the source, the font, the font size or the style
//! changes, and painted into the engine's per-node display list. A frame
//! that only shows the formula again shares that list (`Cmd::List`): no
//! parsing, no layout, no new commands.

use crate::layout::{Item, Layout, Metrics, layout};
use crate::tree::Node;
use crate::{mathml, speech, tex};
use renderfi::native::{Event, Handled, NativeWidget, Painter, Size};
use renderfi::flags;
use renderfi::{Atom, Clip, Error, FontId, Key, Kind, NodeId, PointerButton, PropDesc, Rect, Ui, Value, WidgetCx};
use std::sync::{Arc, Mutex};

/// The action a focused formula sends on Ctrl+C: the payload is its source.
pub const COPY: &str = "math.copy";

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

/// The widget of a `math` node.
pub struct MathWidget {
    shared: Arc<Shared>,
    /// The source as written and whether it is TeX (else MathML).
    source: Arc<str>,
    is_tex: bool,
    tree: Node,
    /// The layout and what it was made for: font, font size, display style.
    layout: Option<((FontId, u32, bool), Layout)>,
    /// The baseline below the top of the box.
    baseline: f32,
    stats: MathStats,
    /// `tex`, `text`, `alttext`.
    watch: [Atom; 3],
    /// The `auto` keyword of `math-style`.
    auto: Atom,
}

impl MathWidget {
    fn new(cx: &mut WidgetCx, shared: Arc<Shared>) -> MathWidget {
        let watch = ["tex", "text", "alttext"].map(|n| cx.atom(n));
        let mut w = MathWidget { shared, source: Arc::from(""), is_tex: false, tree: Node::Row(Vec::new()), layout: None, baseline: 0.0, stats: MathStats::default(), watch, auto: cx.atom("auto") };
        w.read(cx);
        w
    }

    /// Parse the source from the node's properties, and name the node for
    /// screen readers.
    fn read(&mut self, cx: &mut WidgetCx) {
        let tex = cx.prop_string("tex");
        self.is_tex = !tex.is_empty();
        self.source = if self.is_tex { tex } else { cx.prop_string("text") };
        let parsed = if self.is_tex { tex::parse(&self.source) } else { mathml::parse(&self.source) };
        self.tree = parsed.unwrap_or_else(|e| Node::error(e.to_string()));
        self.layout = None;
        self.stats.parses += 1;
        let alt = cx.prop_string("alttext");
        let label = if alt.is_empty() { speech::speak(&self.tree) } else { alt.to_string() };
        if *cx.prop_string("label") != *label {
            cx.set("label", label);
        }
    }

    /// Display style: `math-style` on the node, else the `--math-style`
    /// variable of a stylesheet, else what `display` says (a block is in
    /// display style, as `<math display="block">` in HTML).
    fn display(&self, cx: &WidgetCx) -> bool {
        let style = match cx.prop("math-style") {
            Value::Atom(a) if a != self.auto => cx.context().atom_name(a),
            _ => cx.var("--math-style").map(|v| Arc::from(v.trim())),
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
        let named = if named.is_empty() { cx.var("--math-font").map(|v| v.trim().trim_matches(['"', '\''])) } else { Some(&*named) };
        let named = named.and_then(|name| fonts.match_family(name, 400, false));
        named.filter(is_math).or_else(|| cx.font(&cx.text_style()).filter(is_math)).unwrap_or(self.shared.font)
    }

    /// The layout for the node's style now, made again only when the font,
    /// the size, the style or the source changed.
    fn ensure(&mut self, cx: &WidgetCx) -> &Layout {
        let key = (self.font(cx), cx.text_style().font_size.to_bits(), self.display(cx));
        if self.layout.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut metrics = self.shared.metrics.lock().unwrap_or_else(|e| e.into_inner());
            let l = layout(&self.tree, cx.fonts(), key.0, f32::from_bits(key.1), key.2, &mut metrics);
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
        if cx.is_focused() {
            // selected as a whole
            p.rounded_rect(Rect::new(0.0, 0.0, size.width, size.height), 2.0, cx.color_var("--selection", 0x664A_8CFF));
        }
        let display = self.display(cx);
        let before = self.stats.layouts;
        self.ensure(cx);
        if self.stats.layouts != before {
            // laid out for a style the node was not measured with (a CSS
            // variable changed): its size may be another now
            cx.request_layout();
        }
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
            }
        }
        p.glyphs(run_color, run);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match event {
            // a press selects the formula as a whole
            Event::PointerDown { button: PointerButton::Primary, .. } => {
                cx.focus();
                Handled::Yes
            }
            Event::Key { key: Key::Char('c' | 'C'), pressed: true, mods } if mods.ctrl || mods.logo => {
                cx.emit(COPY, self.source.to_string());
                Handled::Yes
            }
            Event::Key { key: Key::Escape, pressed: true, .. } => {
                cx.blur();
                Handled::Yes
            }
            Event::FocusIn | Event::FocusOut => {
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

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
        layout("math-style", styles, auto.into(), "normal: display style (big operators, limits above and below). compact: inline style. auto: the --math-style variable of a stylesheet, else normal for a node with display: block and compact for others."),
        layout("math-font", Kind::String, "".into(), "The family name of a font with a MATH table. Empty: the --math-font variable of a stylesheet, else the font-family when it is a math font, else the registered math font."),
        PropDesc::new("alttext", Kind::String, "").with_doc("The text for screen readers. Empty: a spoken form made from the formula."),
    ];
    let defaults = [("role", Value::from("math")), ("cursor", Value::from("default"))];
    let shared = Arc::new(Shared { font, metrics: Mutex::new(Metrics::default()) });
    ui.register_native("math", "box", props, &defaults, move |cx| Box::new(MathWidget::new(cx, shared.clone())))?;
    Ok(())
}

/// The formula that has the focus (the user pressed on it), for the
/// clipboard: its source as text and MathML as HTML. The app owns the
/// clipboard: call this on Ctrl+C before `Ui::copy_selection`.
pub fn copy_selection(ui: &mut Ui) -> Option<Clip> {
    let node = ui.focused()?;
    ui.with_native::<MathWidget, _>(node, |w, _| w.clip())
}

/// How often the formula of `node` was parsed and laid out.
pub fn stats(ui: &mut Ui, node: NodeId) -> Option<MathStats> {
    ui.with_native::<MathWidget, _>(node, |w, _| w.stats())
}
