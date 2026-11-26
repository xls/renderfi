//! Per-frame work on the owner thread: styles -> layout -> text -> display list.

use crate::FontSet;
use rf_core::style::{self, ComputedStyle, FontFamily, TextAlign, TextStyle};
use rf_core::{Context, NodeId, TypeId, Value, atoms};
use rf_layout as L;
use rf_render::{DisplayList, Fill, GlyphInstance, Rect, with_opacity};
use rf_text::{FontCollection, FontId, LayoutOptions, Span, TextLayout};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    pub nodes: usize,
    pub layout_micros: u128,
    pub display_list_micros: u128,
    pub render_micros: u128,
    pub commands: usize,
    pub glyphs: usize,
    /// False when nothing changed and the previous frame was reused.
    pub relayout: bool,
}

/// Result of layout for one node.
#[derive(Clone, Debug)]
pub struct NodeLayout {
    pub id: NodeId,
    /// Border box in viewport coordinates.
    pub rect: Rect,
    /// Content box (inside border and padding) in viewport coordinates.
    pub content: Rect,
    /// Scrollable content extent.
    pub content_size: (f32, f32),
    pub style: ComputedStyle,
    /// Laid-out text of text nodes, positions relative to `content`.
    pub text: Option<TextLayout>,
}

#[derive(Default)]
pub(crate) struct FrameState {
    layouts: Vec<Option<NodeLayout>>,
    order: Vec<NodeId>,
    layout_key: (u64, u32, u32),
    paint_key: (u64, u64),
    display_list: DisplayList,
    pub(crate) stats: FrameStats,
    force: bool,
}

fn font_for(set: &FontSet, t: &TextStyle) -> FontId {
    match (t.family, t.bold) {
        (FontFamily::Mono, _) => set.mono,
        (_, true) => set.sans_bold,
        _ => set.sans,
    }
}

fn text_layout(fonts: &FontCollection, set: &FontSet, text: &str, t: &TextStyle, max_width: Option<f32>) -> TextLayout {
    let style = rf_text::TextStyle {
        font: font_for(set, t),
        size: t.font_size,
        line_height: t.line_height,
        letter_spacing: 0.0,
        color: t.color,
    };
    let align = match t.align {
        TextAlign::Start => rf_text::TextAlign::Start,
        TextAlign::Center => rf_text::TextAlign::Center,
        TextAlign::End => rf_text::TextAlign::End,
    };
    rf_text::layout(fonts, &[Span { text, style }], &LayoutOptions { max_width, align })
}

struct Adapter<'a> {
    ctx: &'a Context,
    styles: &'a [Option<ComputedStyle>],
    fonts: &'a FontCollection,
    font_set: Option<FontSet>,
    text_type: Option<TypeId>,
    out: Vec<Option<L::Layout>>,
    memo: RefCell<HashMap<(NodeId, u32), (f32, f32)>>,
}

impl Adapter<'_> {
    fn text_of(&self, node: NodeId) -> Option<&str> {
        let n = self.ctx.node(node)?;
        let tt = self.text_type?;
        if !self.ctx.registry().is_a(n.ty, tt) {
            return None;
        }
        Some(n.get_set(atoms::TEXT).and_then(Value::as_str).unwrap_or(""))
    }
}

impl L::LayoutTree for Adapter<'_> {
    type NodeId = NodeId;

    fn child_count(&self, node: NodeId) -> usize {
        self.ctx.node(node).map_or(0, |n| n.children.len())
    }
    fn child(&self, node: NodeId, index: usize) -> NodeId {
        self.ctx.node(node).unwrap().children[index]
    }
    fn style(&self, node: NodeId) -> &L::Style {
        &self.styles[node.index().unwrap()].as_ref().unwrap().layout
    }
    fn measure(&self, node: NodeId, known: L::Size<Option<f32>>, available: L::Size<L::AvailableSpace>) -> Option<L::Size<f32>> {
        let text = self.text_of(node)?;
        let set = self.font_set?;
        let ts = &self.styles[node.index().unwrap()].as_ref().unwrap().text;
        let max_width = match (known.width, available.width) {
            (Some(w), _) => Some(w),
            (None, L::AvailableSpace::Definite(w)) => Some(w),
            (None, L::AvailableSpace::MaxContent) => None,
            (None, L::AvailableSpace::MinContent) => {
                // min-content: the widest unbreakable word
                let w = text
                    .split_whitespace()
                    .map(|word| text_layout(self.fonts, &set, word, ts, None).width)
                    .fold(0.0f32, f32::max);
                let h = text_layout(self.fonts, &set, text, ts, Some(w.max(1.0))).height;
                return Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) });
            }
        };
        let key = (node, max_width.map_or(u32::MAX, |w| w.to_bits()));
        if let Some(&(w, h)) = self.memo.borrow().get(&key) {
            return Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) });
        }
        let tl = text_layout(self.fonts, &set, text, ts, max_width);
        // ceil so rounding never forces an extra wrap
        let (w, h) = (tl.width.ceil(), tl.height.ceil());
        self.memo.borrow_mut().insert(key, (w, h));
        Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) })
    }
    fn set_layout(&mut self, node: NodeId, layout: L::Layout) {
        let i = node.index().unwrap();
        if self.out.len() <= i {
            self.out.resize(i + 1, None);
        }
        self.out[i] = Some(layout);
    }
}

impl FrameState {
    pub fn invalidate(&mut self) {
        self.force = true;
    }

    pub fn layout(&self, node: NodeId) -> Option<&NodeLayout> {
        self.layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node)
    }

    pub fn update(&mut self, ctx: &mut Context, fonts: &FontCollection, font_set: Option<FontSet>, width: f32, height: f32) -> FrameStats {
        let key = (ctx.layout_version(), width.to_bits(), height.to_bits());
        if key == self.layout_key && !self.force {
            self.stats.relayout = false;
            return self.stats;
        }
        let t0 = Instant::now();
        self.force = false;
        self.layout_key = key;
        self.paint_key = (0, 0);
        self.layouts.clear();
        self.order.clear();
        let Some(root) = ctx.root() else {
            self.stats = FrameStats { relayout: true, ..Default::default() };
            return self.stats;
        };

        // 1. styles, top down (inherited text properties flow from the parent)
        let cap = ctx.tree().capacity();
        let mut styles: Vec<Option<ComputedStyle>> = vec![None; cap];
        let mut stack = vec![(root, TextStyle::ROOT)];
        while let Some((id, parent_text)) = stack.pop() {
            let mut cs = style::compute(ctx, id, &parent_text);
            if id == root {
                // the root fills the viewport unless sized explicitly (like html, body { height: 100% })
                if cs.layout.size.width == L::Dimension::Auto {
                    cs.layout.size.width = L::Dimension::Px(width);
                }
                if cs.layout.size.height == L::Dimension::Auto {
                    cs.layout.size.height = L::Dimension::Px(height);
                }
            }
            let text = cs.text;
            styles[id.index().unwrap()] = Some(cs);
            self.order.push(id);
            if let Some(n) = ctx.node(id) {
                for &c in n.children.iter().rev() {
                    stack.push((c, text));
                }
            }
        }

        // 2. flexbox
        let text_type = ctx.registry().find(atoms::TEXT);
        let mut adapter = Adapter {
            ctx,
            styles: &styles,
            fonts,
            font_set,
            text_type,
            out: vec![None; cap],
            memo: RefCell::new(HashMap::new()),
        };
        L::compute_layout(
            &mut adapter,
            root,
            L::Size { width: L::AvailableSpace::Definite(width), height: L::AvailableSpace::Definite(height) },
        );
        let local = adapter.out;

        // 3. absolute positions + final text layout
        self.layouts = vec![None; cap];
        let mut stack = vec![(root, 0.0f32, 0.0f32)];
        while let Some((id, px, py)) = stack.pop() {
            let i = id.index().unwrap();
            let (Some(l), Some(cs)) = (local[i], styles[i].take()) else { continue };
            let rect = Rect::new(px + l.rect.x, py + l.rect.y, l.rect.width, l.rect.height);
            let pad = |d: L::Dimension| if let L::Dimension::Px(v) = d { v } else { 0.0 };
            let b = cs.layout.border;
            let p = cs.layout.padding;
            let content = Rect::new(
                rect.x + b.left + pad(p.left),
                rect.y + b.top + pad(p.top),
                (rect.width - b.left - b.right - pad(p.left) - pad(p.right)).max(0.0),
                (rect.height - b.top - b.bottom - pad(p.top) - pad(p.bottom)).max(0.0),
            );
            let text = match (text_type, font_set, ctx.node(id)) {
                (Some(tt), Some(set), Some(n)) if ctx.registry().is_a(n.ty, tt) => {
                    let s = n.get_set(atoms::TEXT).and_then(Value::as_str).unwrap_or("");
                    Some(text_layout(fonts, &set, s, &cs.text, Some(content.width + 0.5)))
                }
                _ => None,
            };
            if let Some(n) = ctx.node(id) {
                for &c in n.children.iter().rev() {
                    stack.push((c, rect.x, rect.y));
                }
            }
            self.layouts[i] = Some(NodeLayout {
                id,
                rect,
                content,
                content_size: (l.content_size.width, l.content_size.height),
                style: cs,
                text,
            });
        }
        ctx.clear_dirty();
        self.stats = FrameStats {
            nodes: self.order.len(),
            layout_micros: t0.elapsed().as_micros(),
            relayout: true,
            ..Default::default()
        };
        self.stats
    }

    pub fn display_list(&mut self, ctx: &Context) -> &DisplayList {
        let key = (ctx.paint_version(), self.layout_key.0);
        if key == self.paint_key && !self.display_list.is_empty() {
            return &self.display_list;
        }
        let t0 = Instant::now();
        self.paint_key = key;
        let dl = &mut self.display_list;
        dl.clear();
        if let Some(root) = ctx.root() {
            // (node, opacity, entering?)
            let mut stack = vec![(root, 1.0f32, true)];
            while let Some((id, parent_opacity, enter)) = stack.pop() {
                let Some(l) = self.layouts.get(id.index().unwrap()).and_then(|l| l.as_ref()) else { continue };
                if !enter {
                    dl.pop_clip();
                    continue;
                }
                if l.style.layout.display == L::Display::None {
                    continue;
                }
                let ps = &l.style.paint;
                let op = parent_opacity * ps.opacity;
                if op <= 0.0 {
                    continue;
                }
                let fill = if ps.gradient_to >> 24 != 0 {
                    Fill::VerticalGradient(with_opacity(ps.background, op), with_opacity(ps.gradient_to, op))
                } else {
                    Fill::Solid(with_opacity(ps.background, op))
                };
                dl.rect(l.rect, ps.border_radius, fill);
                dl.border(l.rect, ps.border_radius, ps.border_width, with_opacity(ps.border_color, op));
                if let Some(t) = &l.text {
                    let mut run: Vec<GlyphInstance> = Vec::with_capacity(t.glyphs.len());
                    let mut color = None;
                    for g in &t.glyphs {
                        if color.is_some_and(|c| c != g.color) {
                            dl.glyphs(with_opacity(color.unwrap(), op), std::mem::take(&mut run));
                        }
                        color = Some(g.color);
                        run.push(GlyphInstance { font: g.font, glyph: g.glyph, x: l.content.x + g.x, y: l.content.y + g.y, size: g.size });
                    }
                    if let Some(c) = color {
                        dl.glyphs(with_opacity(c, op), run);
                    }
                }
                let Some(n) = ctx.node(id) else { continue };
                if ps.clip {
                    dl.push_clip(l.rect, ps.border_radius);
                    stack.push((id, op, false));
                }
                for &c in n.children.iter().rev() {
                    stack.push((c, op, true));
                }
            }
        }
        self.stats.commands = dl.len();
        self.stats.display_list_micros = t0.elapsed().as_micros();
        &self.display_list
    }

    pub fn dump(&self, ctx: &Context) -> String {
        let mut out = String::new();
        let Some(root) = ctx.root() else { return "(no root)\n".into() };
        let mut stack = vec![(root, 0usize)];
        while let Some((id, depth)) = stack.pop() {
            let Some(n) = ctx.node(id) else { continue };
            let ty = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
            let _ = write!(out, "{}{}", "  ".repeat(depth), ty);
            if let Some(Value::String(s)) = n.get_set(atoms::ID) {
                let _ = write!(out, " #{s}");
            }
            if let Some(l) = self.layout(id) {
                let r = l.rect;
                let _ = write!(out, " [{} {} {}x{}]", r.x, r.y, r.width, r.height);
            }
            for (a, v) in &n.props {
                if *a == atoms::ID {
                    continue;
                }
                let name = ctx.atom_name(*a).unwrap_or_default();
                let _ = write!(out, " {name}={}", fmt_value(ctx, v));
            }
            out.push('\n');
            for &c in n.children.iter().rev() {
                stack.push((c, depth + 1));
            }
        }
        out
    }
}

fn fmt_value(ctx: &Context, v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::String(s) => format!("{:?}", &**s),
        Value::Color(c) => format!("#{:06x}{:02x}", c & 0xFF_FFFF, c >> 24),
        Value::Length(l) => l.to_string(),
        Value::Edges(e) => format!("{} {} {} {}", e[0], e[1], e[2], e[3]),
        Value::Atom(a) => ctx.atom_name(*a).map(|s| s.to_string()).unwrap_or_default(),
        Value::Node(n) => format!("node:{:x}", n.0),
    }
}
