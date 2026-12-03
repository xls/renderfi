//! A Markdown viewer for renderfi.
//!
//! - [`parse`] reads a CommonMark subset, written from scratch: headings
//!   (ATX and setext), paragraphs, emphasis, strong, inline code, fenced
//!   and indented code, block quotes, ordered and unordered lists (nested,
//!   GFM task items), links, images, autolinks, GFM tables and
//!   strikethrough, thematic breaks, hard breaks, escapes and entities.
//!   Raw HTML and reference links are not supported. [`to_html`] writes
//!   the spec's HTML (the tests check the parser against spec examples).
//! - `<markdown text="...">` (or `src="file.md"`) shows a document as
//!   renderfi nodes: a text node with `md-span` children per inline style,
//!   boxes for blocks, `md-image` boxes inside the text for images. The
//!   look is [`STYLE`], with theme variables.
//! - [`Markdown`] keeps the nodes in step with the `text`. After an edit
//!   only the changed top-level blocks are made again (a block diff), so a
//!   live preview of a long document stays fast.
//! - A click on a link sends the app an action: the markdown node's
//!   `on-link` name (default `markdown.link`), event `link`, the URL as
//!   payload.
//! - Code blocks are colored by a [`Highlighter`] ([`Simple`] by default).
//!
//! ```no_run
//! use renderfi::{Input, Ui};
//! let mut ui = Ui::new();
//! let mut md = rf_markdown::Markdown::register(&mut ui).unwrap();
//! ui.set_stylesheet("markdown", rf_markdown::STYLE).unwrap();
//! let root = ui.load_markup(r#"<box style="overflow: scroll"><markdown id="doc" src="README.md"/></box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! // or from code (a live preview): only the changed blocks are made again
//! let doc = ui.find("doc").unwrap();
//! md.set_text(&mut ui, doc, "# Hello\n\nSome *text* and a [link](https://example.org).").unwrap();
//! // each frame:
//! ui.update(800.0, 600.0);
//! if md.frame(&mut ui) {
//!     ui.update(800.0, 600.0); // new nodes
//! }
//! // input: md.input instead of ui.input
//! # let event = Input::PointerLeave;
//! for action in md.input(&mut ui, event) {
//!     if &*action.name == "markdown.link" {
//!         println!("open {}", action.payload.as_str().unwrap_or(""));
//!     }
//! }
//! ```

pub mod block;
pub mod highlight;
pub mod html;
pub mod inline;
mod render;

pub use block::{Align, Block, Item, TopBlock, parse};
pub use highlight::{Highlighter, Plain, Simple};
pub use html::to_html;
pub use inline::Inline;
pub use render::LINK_ACTION;

use renderfi::native::{NativeWidget, Painter, prop};
use renderfi::{Action, Atom, Error, Input, Kind, NodeId, Ui, Value, WidgetCx, is_url, normalize_path};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

/// The default look. Colors are theme variables with fallbacks:
/// `--rf-md-fg`, `--rf-md-heading`, `--rf-md-muted`, `--rf-md-link`, `--rf-md-code-fg`,
/// `--rf-md-code-bg`, `--rf-md-line`, `--rf-md-quote`, `--rf-md-table-head`,
/// `--rf-md-table-odd`, `--rf-md-accent`, and for code the code editor's
/// variables (`--rf-code-keyword`, `--rf-code-string`, ... see
/// `rf_syntax::theme`).
pub const STYLE: &str = include_str!("markdown.css");

/// The default `on-link` action name.
pub const LINK: &str = "markdown.link";

const CHECK_ICON: &str = r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 8.5 L6.5 11.5 L12.5 4.5"/></svg>"#;

/// What the `markdown` node widgets tell the [`Markdown`] controller.
#[derive(Default)]
struct Inbox {
    /// Nodes whose `text`, `src` or `base` changed (or that are new).
    dirty: Vec<NodeId>,
    /// Nodes that were destroyed.
    gone: Vec<NodeId>,
}

/// The widget of a `markdown` node. It draws nothing (its children are
/// the document); it only reports changes of its properties.
struct MarkdownNode {
    node: NodeId,
    watch: [Atom; 3],
    inbox: Arc<Mutex<Inbox>>,
}

impl NativeWidget for MarkdownNode {
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}

    fn props_changed(&mut self, _cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.iter().any(|a| self.watch.contains(a)) {
            lock(&self.inbox).dirty.push(self.node);
        }
    }
}

impl Drop for MarkdownNode {
    fn drop(&mut self) {
        lock(&self.inbox).gone.push(self.node);
    }
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How much the last render of a node did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// Top-level blocks of the document.
    pub blocks: usize,
    /// Blocks kept from before (same source).
    pub kept: usize,
    /// Blocks made again.
    pub built: usize,
    /// Blocks removed.
    pub removed: usize,
    /// Nodes made.
    pub nodes: usize,
}

/// What a `markdown` node shows now.
#[derive(Default)]
struct View {
    /// The text rendered last.
    text: Arc<str>,
    /// The `src` file loaded (or loading) last.
    src: String,
    /// Folder for relative image paths: an asset folder when the `Ui`
    /// has an asset source, else a folder on disk.
    base: String,
    /// One entry per top-level block: its source hash and its node.
    blocks: Vec<(u64, NodeId)>,
    /// The blocks sit in `md-chunk` boxes of up to [`CHUNK`] * 2 blocks, so
    /// a change restyles one chunk, not the whole document: (box, blocks).
    chunks: Vec<(NodeId, usize)>,
    stats: RenderStats,
}

/// Blocks per chunk after a split.
const CHUNK: usize = 32;

impl View {
    /// Destroy `count` blocks from block `at`, and chunks left empty.
    fn remove(&mut self, ui: &mut Ui, at: usize, count: usize) {
        let mut start = 0;
        for chunk in &mut self.chunks {
            let (lo, hi) = (at.max(start), (at + count).min(start + chunk.1));
            let end = start + chunk.1;
            if lo < hi {
                for &(_, n) in &self.blocks[lo..hi] {
                    let _ = ui.destroy(n);
                }
                chunk.1 -= hi - lo;
            }
            start = end;
        }
        self.blocks.drain(at..at + count);
        self.chunks.retain(|&(n, len)| {
            if len == 0 {
                let _ = ui.destroy(n);
            }
            len > 0
        });
    }

    /// Put new blocks at block `at` into the chunk there, and split it when
    /// it got too big.
    fn insert(&mut self, ui: &mut Ui, root: NodeId, at: usize, made: Vec<(u64, NodeId)>) {
        if made.is_empty() {
            return;
        }
        if self.chunks.is_empty()
            && let Ok(c) = ui.add(Some(root), "md-chunk", "")
        {
            self.chunks.push((c, 0));
        }
        // the chunk that holds block `at` (or ends right before it)
        let (mut c, mut start) = (0, 0);
        while c + 1 < self.chunks.len() && start + self.chunks[c].1 < at {
            start += self.chunks[c].1;
            c += 1;
        }
        let chunk = self.chunks[c].0;
        for (k, &(_, n)) in made.iter().enumerate() {
            let _ = ui.insert_child(chunk, at - start + k, n);
        }
        self.chunks[c].1 += made.len();
        self.blocks.splice(at..at, made);
        // split a big chunk into chunks of CHUNK blocks
        let len = self.chunks[c].1;
        if len > 2 * CHUNK {
            self.chunks[c].1 = CHUNK;
            for (place, piece) in (c + 1..).zip((start + CHUNK..start + len).step_by(CHUNK)) {
                let end = (piece + CHUNK).min(start + len);
                let Ok(fresh) = ui.add(None, "md-chunk", "") else { return };
                let _ = ui.insert_child(root, place, fresh);
                for &(_, n) in &self.blocks[piece..end] {
                    let _ = ui.append_child(fresh, n);
                }
                self.chunks.insert(place, (fresh, end - piece));
            }
        }
    }
}

/// A file being read: the node, the path, and where the text (or the error) arrives.
type Load = (NodeId, String, Receiver<Result<String, String>>);

/// Keeps `markdown` nodes in step with their `text` or `src`, and turns
/// link clicks into actions. One per `Ui`, like `rf_widgets::Widgets`.
pub struct Markdown {
    inbox: Arc<Mutex<Inbox>>,
    views: HashMap<NodeId, View>,
    highlighter: Box<dyn Highlighter>,
    /// Files being read: the node and where the text arrives.
    loads: Vec<Load>,
    /// Image names asked for already.
    images: std::collections::HashSet<String>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Markdown {
    /// Register the `markdown` and `md-*` node types, and make the
    /// controller. Call it before loading markup with `<markdown>`.
    pub fn register(ui: &mut Ui) -> Result<Markdown, Error> {
        ui.add_svg("md-check", CHECK_ICON).map_err(|_| Error::InvalidArgument("markdown icon does not parse"))?;
        let s = |name: &str, default: &str| prop(name, Kind::String, default);
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let i2 = inbox.clone();
        ui.register_native(
            "markdown",
            "box",
            vec![s("text", ""), s("src", ""), s("base", ""), s("on-link", LINK)],
            &[("flex-direction", Value::from("column")), ("role", Value::from("group"))],
            move |cx| {
                let node = cx.node();
                lock(&i2).dirty.push(node);
                Box::new(MarkdownNode { node, watch: [cx.atom("text"), cx.atom("src"), cx.atom("base")], inbox: i2.clone() })
            },
        )?;
        let ctx = ui.context_mut();
        let ty = |ctx: &mut renderfi::Context, name: &str, base: &str, doc: &str, defaults: &[(&str, &str)], props| {
            let defaults: Vec<(&str, Value)> = defaults.iter().map(|&(p, v)| (p, Value::from(v))).collect();
            ctx.add_type(name, base, doc, &defaults, props).map(|_| ())
        };
        let column = [("flex-direction", "column")];
        ty(ctx, "md-chunk", "box", "A group of top-level blocks (a change restyles one group).", &column, vec![])?;
        ty(ctx, "md-heading", "text", "A heading; class h1 to h6.", &[("role", "heading")], vec![])?;
        ty(ctx, "md-p", "text", "A paragraph.", &[], vec![])?;
        ty(ctx, "md-span", "span", "A run of inline text; classes b, i, code, del, link and tok-<kind> in code.", &[], vec![s("href", "")])?;
        ty(ctx, "md-code", "box", "A code block.", &column, vec![])?;
        ty(ctx, "md-code-text", "text", "The text of a code block.", &[], vec![])?;
        ty(ctx, "md-quote", "box", "A block quote: a bar and a body.", &[("flex-direction", "row")], vec![])?;
        ty(ctx, "md-quote-bar", "box", "The bar at the left of a block quote.", &[], vec![])?;
        ty(ctx, "md-quote-body", "box", "The content of a block quote.", &column, vec![])?;
        ty(ctx, "md-list", "box", "A list; class loose when its items are apart.", &[("flex-direction", "column"), ("role", "list")], vec![])?;
        ty(ctx, "md-item", "box", "A list item: marker and body.", &[("flex-direction", "row"), ("role", "listitem")], vec![])?;
        ty(ctx, "md-marker", "text", "The bullet or number of a list item.", &[("role", "none")], vec![])?;
        ty(ctx, "md-task", "box", "The check box of a task item; class done.", &[("role", "checkbox")], vec![])?;
        ty(ctx, "md-item-body", "box", "The content of a list item.", &column, vec![])?;
        ty(ctx, "md-table", "box", "A table (a grid of md-cell).", &[("display", "grid")], vec![])?;
        ty(ctx, "md-cell", "text", "A table cell; class th in the head, odd on every other body row.", &[], vec![])?;
        ty(ctx, "md-hr", "box", "A thematic break.", &[], vec![])?;
        ty(ctx, "md-image", "image", "An image in the text.", &[("role", "image")], vec![])?;
        Ok(Markdown { inbox, views: HashMap::new(), highlighter: Box::new(Simple), loads: Vec::new(), images: Default::default(), wake: None })
    }

    /// Use another highlighter for code blocks. Documents shown already keep their colors until they change.
    pub fn set_highlighter(&mut self, h: impl Highlighter + 'static) {
        self.highlighter = Box::new(h);
    }

    /// `f` runs on a worker when a `src` file was read: wake the event loop.
    pub fn set_loaded_callback(&mut self, f: impl Fn() + Send + Sync + 'static) {
        self.wake = Some(Arc::new(f));
    }

    /// Files still being read.
    pub fn loading(&self) -> usize {
        self.loads.len()
    }

    /// What the last render of `node` did.
    pub fn stats(&self, node: NodeId) -> Option<RenderStats> {
        self.views.get(&node).map(|v| v.stats)
    }

    /// Bring every changed `markdown` node up to date. Call it after each
    /// `ui.update`; true: nodes changed, update again before drawing.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        let (dirty, gone) = {
            let mut inbox = lock(&self.inbox);
            (std::mem::take(&mut inbox.dirty), std::mem::take(&mut inbox.gone))
        };
        for n in gone {
            self.views.remove(&n);
        }
        let mut changed = false;
        // files that arrived
        let mut k = 0;
        while k < self.loads.len() {
            match self.loads[k].2.try_recv() {
                Ok(result) => {
                    let (node, path, _) = self.loads.swap_remove(k);
                    match result {
                        Ok(text) => changed |= self.show(ui, node, &text),
                        Err(e) => {
                            let text = format!("**Cannot read** `{path}`: {e}");
                            changed |= self.show(ui, node, &text);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => k += 1,
                Err(_) => {
                    self.loads.swap_remove(k);
                }
            }
        }
        let mut seen = Vec::new();
        for node in dirty {
            if seen.contains(&node) || ui.context().node(node).is_none() {
                continue;
            }
            seen.push(node);
            let get = |p: &str| ui.get(node, p).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            let (text, src, base) = (get("text"), get("src"), get("base"));
            let assets = ui.has_assets();
            let view = self.views.entry(node).or_default();
            view.base = base.clone();
            if !src.is_empty() {
                if src != view.src {
                    view.src = src.clone();
                    let path = join(&base, &src, assets);
                    if base.is_empty() {
                        view.base = parent(&path, assets);
                    }
                    if assets {
                        // asset files (a bundle, a folder) are read at once, like markup
                        let text = match ui.read_asset(&path) {
                            Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                            None => format!("**Cannot read** `{path}`: not in the assets"),
                        };
                        changed |= self.show(ui, node, &text);
                    } else {
                        self.read(node, PathBuf::from(path));
                    }
                }
            } else {
                view.src.clear();
                changed |= self.show(ui, node, &text);
            }
        }
        changed
    }

    /// Read a file on a worker thread; `frame` shows it when it is there.
    fn read(&mut self, node: NodeId, path: PathBuf) {
        let (tx, rx) = channel();
        let wake = self.wake.clone();
        let shown = path.display().to_string();
        std::thread::spawn(move || {
            let _ = tx.send(std::fs::read_to_string(&path).map_err(|e| e.to_string()));
            if let Some(w) = wake {
                w();
            }
        });
        self.loads.push((node, shown, rx));
    }

    /// Show `text` in the markdown node `node` now, without waiting for
    /// `frame` (for a live preview). Only changed blocks are made again.
    pub fn set_text(&mut self, ui: &mut Ui, node: NodeId, text: &str) -> Result<RenderStats, Error> {
        ui.set(node, "text", text)?;
        self.show(ui, node, text);
        Ok(self.views.get(&node).map(|v| v.stats).unwrap_or_default())
    }

    /// Render `text` into `node` with a block diff. True: nodes changed.
    fn show(&mut self, ui: &mut Ui, node: NodeId, text: &str) -> bool {
        let view = self.views.entry(node).or_default();
        if *view.text == *text && !view.blocks.is_empty() {
            return false;
        }
        view.text = text.into();
        let blocks = parse(text);
        let old = &view.blocks;
        // the same blocks at the start and at the end stay
        let prefix = old.iter().zip(&blocks).take_while(|(o, n)| o.0 == n.hash).count();
        let max_suffix = old.len().min(blocks.len()) - prefix;
        let suffix = old.iter().rev().zip(blocks.iter().rev()).take(max_suffix).take_while(|(o, n)| o.0 == n.hash).count();
        let removed = old.len() - prefix - suffix;
        view.remove(ui, prefix, removed);
        let base = view.base.clone();
        let assets = ui.has_assets();
        let name = move |src: &str| if is_url(src) { src.to_string() } else { join(&base, src, assets) };
        let mut build = render::Build::new(&*self.highlighter, &name);
        let made: Vec<(u64, NodeId)> = blocks[prefix..blocks.len() - suffix].iter().filter_map(|b| Some((b.hash, build.block(ui, None, &b.block, 0).ok()?))).collect();
        let (images, nodes) = (std::mem::take(&mut build.images), build.nodes);
        let view = self.views.get_mut(&node).expect("made above");
        view.insert(ui, node, prefix, made);
        view.stats = RenderStats { blocks: blocks.len(), kept: prefix + suffix, built: blocks.len() - prefix - suffix, removed, nodes };
        for name in images {
            self.load_image(ui, name);
        }
        true
    }

    /// Give an image name pixels. With an asset source (or for a URL) the
    /// `image` node loads the file itself, on a worker. Without one: a
    /// placeholder now, the file from disk decoded on a worker.
    fn load_image(&mut self, ui: &mut Ui, name: String) {
        if ui.has_assets() || is_url(&name) || ui.image_size(&name).is_some() || !self.images.insert(name.clone()) {
            return;
        }
        ui.set_image(&name, 1, 1, vec![0]);
        let path = PathBuf::from(&name);
        if path.is_file() {
            ui.load_image_file_async(&name, path);
        }
    }

    /// The URL of the link at window point (x, y) in the text node
    /// `text` (made by a markdown node), if there is one.
    pub fn link_at(ui: &Ui, text: NodeId, x: f32, y: f32) -> Option<String> {
        let l = ui.layout(text)?;
        let t = l.text.as_ref()?;
        // layout boxes do not include scrolling: add the scroll offsets above
        let (mut sx, mut sy) = (0.0, 0.0);
        let mut p = ui.context().node(text)?.parent;
        while let Some(n) = p {
            let (ox, oy) = ui.scroll_offset(n);
            (sx, sy) = (sx + ox, sy + oy);
            p = ui.context().node(n)?.parent;
        }
        let (lx, ly) = (x + sx - l.content.x, y + sy - l.content.y);
        if lx < 0.0 || ly < 0.0 || lx > t.width + 2.0 || ly > t.height {
            return None;
        }
        let at = t.hit_test(lx, ly);
        // the character under the point: the one before the nearest boundary when the point is left of it
        let (cx, _, _) = t.caret(at);
        let at = if lx < cx && at > 0 { at - 1 } else { at };
        let span = l.spans().iter().find(|(end, _)| *end > at)?.1;
        let href = ui.get(span, "href").ok()?;
        href.as_str().filter(|h| !h.is_empty()).map(str::to_string)
    }

    /// For one action from `ui.input`: a link click becomes the app's
    /// link action (`Some`), other markdown actions are used up (`None`
    /// with true), the rest are not ours (`None` with false).
    pub fn handle(&mut self, ui: &Ui, a: &Action) -> (Option<Action>, bool) {
        if &*a.name != LINK_ACTION {
            return (None, false);
        }
        if a.event != "click" {
            return (None, true);
        }
        let Some(href) = Markdown::link_at(ui, a.node, a.x, a.y) else { return (None, true) };
        // the markdown node above the text gives the action name
        let mut p = Some(a.node);
        let mut name: Arc<str> = LINK.into();
        while let Some(n) = p {
            if self.views.contains_key(&n) {
                if let Ok(Value::String(s)) = ui.get(n, "on-link")
                    && !s.is_empty()
                {
                    name = s;
                }
                break;
            }
            p = ui.context().node(n).and_then(|x| x.parent);
        }
        let mut out = a.clone();
        out.name = name;
        out.event = "link";
        out.payload = Value::from(href.as_str());
        (Some(out), true)
    }

    /// `ui.input` plus link clicks: returns the app's actions, with link
    /// clicks as `on-link` actions (payload: the URL).
    pub fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let actions = ui.input(event);
        let mut out = Vec::with_capacity(actions.len());
        for a in actions {
            match self.handle(ui, &a) {
                (Some(link), _) => out.push(link),
                (None, true) => {}
                (None, false) => out.push(a),
            }
        }
        out
    }
}

/// `rel` from the folder `base`: an asset path (from the asset root,
/// `/` separators) or a path on disk.
fn join(base: &str, rel: &str, assets: bool) -> String {
    if assets {
        let full = if rel.starts_with('/') || base.is_empty() { rel.to_string() } else { format!("{base}/{rel}") };
        normalize_path(&full).unwrap_or_else(|| rel.to_string())
    } else if base.is_empty() || Path::new(rel).is_absolute() {
        rel.to_string()
    } else {
        Path::new(base).join(rel).display().to_string()
    }
}

/// The folder of a path (asset path or path on disk).
fn parent(path: &str, assets: bool) -> String {
    if assets {
        path.rsplit_once('/').map(|(dir, _)| dir.to_string()).unwrap_or_default()
    } else {
        Path::new(path).parent().map(|p| p.display().to_string()).unwrap_or_default()
    }
}
