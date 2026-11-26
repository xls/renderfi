//! renderfi: a retained, reflected, thread-safe UI engine.
//!
//! Milestone 1 surface: build a tree (from code, any thread via
//! [`Remote`]), style it with CSS-named properties, lay it out with
//! flexbox, and render it headlessly with the fatmap CPU backend.
//!
//! ```no_run
//! use renderfi::Ui;
//! let mut ui = Ui::new();
//! let root = ui.add(None, "box", "flex-direction: column; padding: 16; background-color: #1e1e22").unwrap();
//! let t = ui.add(Some(root), "text", "font-size: 24").unwrap();
//! ui.set(t, "text", "Hello, renderfi").unwrap();
//! ui.set_root(root).unwrap();
//! ui.render_to_png("hello.png".as_ref(), 640, 360, 1.0).unwrap();
//! ```

mod frame;

pub use frame::{FrameStats, NodeLayout};
pub use rf_core::{
    LengthUnit, Registry,
    Atom, Color, Context, Error, IntoAtom, Kind, Length, NodeId, Op, OpError, PropDesc, Remote, Transaction, TypeDesc,
    TypeId, Value, atoms, style,
};
pub use rf_render::{DisplayList, FatmapRenderer, Rect, Surface};
pub use rf_text::{Font, FontCollection, FontId};

/// Fonts used for the `font-family` / `font-weight` properties.
#[derive(Clone, Copy, Debug)]
pub struct FontSet {
    pub sans: FontId,
    pub sans_bold: FontId,
    pub mono: FontId,
}

/// A UI: context (tree + reflection), fonts, layout results and a renderer.
pub struct Ui {
    ctx: Context,
    fonts: FontCollection,
    font_set: Option<FontSet>,
    frame: frame::FrameState,
    renderer: Option<FatmapRenderer>,
    threads: u32,
}

impl Ui {
    /// A UI with the bundled fonts (feature `default-fonts`) and one render thread per core.
    pub fn new() -> Ui {
        Self::with_threads(0)
    }

    /// `threads`: render workers, 0 = one per core, 1 = render on the calling thread.
    pub fn with_threads(threads: u32) -> Ui {
        let mut ui = Ui {
            ctx: Context::new(),
            fonts: FontCollection::new(),
            font_set: None,
            frame: frame::FrameState::default(),
            renderer: None,
            threads,
        };
        #[cfg(feature = "default-fonts")]
        ui.load_default_fonts();
        ui
    }

    #[cfg(feature = "default-fonts")]
    pub fn load_default_fonts(&mut self) {
        let load = |b: &[u8]| Font::from_bytes(b.to_vec()).expect("bundled font parses");
        let sans = self.fonts.add(load(include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf")));
        let sans_bold = self.fonts.add(load(include_bytes!("../../../assets/fonts/NotoSans-Bold.ttf")));
        let mono = self.fonts.add(load(include_bytes!("../../../assets/fonts/NotoSansMono-Regular.ttf")));
        self.fonts.set_fallbacks(vec![sans, mono]);
        self.set_font_set(FontSet { sans, sans_bold, mono });
    }

    pub fn fonts(&self) -> &FontCollection {
        &self.fonts
    }

    pub fn fonts_mut(&mut self) -> &mut FontCollection {
        self.frame.invalidate();
        &mut self.fonts
    }

    pub fn set_font_set(&mut self, set: FontSet) {
        self.font_set = Some(set);
        self.frame.invalidate();
    }

    /// The context: tree, reflection, transactions.
    pub fn context(&self) -> &Context {
        &self.ctx
    }

    pub fn context_mut(&mut self) -> &mut Context {
        &mut self.ctx
    }

    /// Submit changes from other threads.
    pub fn remote(&self) -> Remote {
        self.ctx.remote()
    }

    // ---- building ---------------------------------------------------------

    /// Create a node of type `ty`, apply CSS-style declarations, and append it to `parent`.
    pub fn add(&mut self, parent: Option<NodeId>, ty: &str, style: &str) -> Result<NodeId, Error> {
        let n = self.ctx.create(ty)?;
        self.set_style(n, style)?;
        if let Some(p) = parent {
            self.ctx.append_child(p, n)?;
        }
        Ok(n)
    }

    /// Create a text node with content.
    pub fn add_text(&mut self, parent: NodeId, text: &str, style: &str) -> Result<NodeId, Error> {
        let n = self.add(Some(parent), "text", style)?;
        self.ctx.set(n, atoms::TEXT, text)?;
        Ok(n)
    }

    pub fn set(&mut self, node: NodeId, prop: impl IntoAtom, value: impl Into<Value>) -> Result<(), Error> {
        self.ctx.set(node, prop, value)
    }

    pub fn get(&self, node: NodeId, prop: impl IntoAtom) -> Result<Value, Error> {
        self.ctx.get(node, prop)
    }

    /// Apply CSS declarations: `"width: 200; flex-direction: column; background-color: #222"`.
    pub fn set_style(&mut self, node: NodeId, decls: &str) -> Result<(), Error> {
        for decl in decls.split(';') {
            let decl = decl.trim();
            if decl.is_empty() {
                continue;
            }
            let (k, v) = decl.split_once(':').ok_or(Error::InvalidArgument("expected `name: value`"))?;
            self.ctx.set(node, k.trim(), v.trim())?;
        }
        Ok(())
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), Error> {
        self.ctx.append_child(parent, child)
    }

    pub fn destroy(&mut self, node: NodeId) -> Result<(), Error> {
        self.ctx.destroy(node)
    }

    pub fn set_root(&mut self, node: NodeId) -> Result<(), Error> {
        self.ctx.set_root(node)
    }

    pub fn find(&self, id: &str) -> Option<NodeId> {
        self.ctx.find_by_id(id)
    }

    // ---- frames -----------------------------------------------------------

    /// Frame boundary: apply queued changes, resolve styles, lay out.
    pub fn update(&mut self, width: f32, height: f32) -> FrameStats {
        self.ctx.apply_pending();
        let fs = self.font_set;
        self.frame.update(&mut self.ctx, &self.fonts, fs, width, height)
    }

    /// Layout of a node from the last update (absolute border box).
    pub fn layout(&self, node: NodeId) -> Option<&NodeLayout> {
        self.frame.layout(node)
    }

    /// Display list of the last update.
    pub fn display_list(&mut self) -> &DisplayList {
        self.frame.display_list(&self.ctx)
    }

    /// Update, then render to a new surface with the CPU backend.
    pub fn render(&mut self, width: u32, height: u32, scale: f32) -> Surface {
        self.update(width as f32, height as f32);
        let dl = self.frame.display_list(&self.ctx).clone();
        let threads = self.threads;
        let renderer = self.renderer.get_or_insert_with(|| FatmapRenderer::new(threads));
        let mut s = Surface::new(((width as f32 * scale).round() as u32).max(1), ((height as f32 * scale).round() as u32).max(1));
        renderer.render(&dl, &self.fonts, &mut s, scale, 0xFF00_0000);
        self.frame.stats.render_micros = renderer.stats().micros;
        self.frame.stats.glyphs = renderer.stats().glyphs;
        s
    }

    pub fn render_to_png(&mut self, path: &std::path::Path, width: u32, height: u32, scale: f32) -> std::io::Result<FrameStats> {
        let s = self.render(width, height, scale);
        s.write_png(path)?;
        Ok(self.frame.stats)
    }

    pub fn stats(&self) -> FrameStats {
        self.frame.stats
    }

    /// Queued changes that failed when applied.
    pub fn take_errors(&mut self) -> Vec<OpError> {
        self.ctx.take_errors()
    }

    /// Text dump of the laid-out tree: one line per node with type, id,
    /// rect and the explicitly set properties. Made for tests, diffs and AI
    /// agents checking their own UI without looking at pixels.
    pub fn dump_tree(&self) -> String {
        self.frame.dump(&self.ctx)
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
