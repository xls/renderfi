//! The nodes of editable content: what the model of a host looks like as
//! markup nodes, and how an edit changes only the nodes of the blocks it
//! changed.
//!
//! Each block is a text node: a `p` or `h1`..`h6` straight in the host, the
//! text node inside a `blockquote`, or the text node inside an `li`. A run
//! of list items is one `ul` or `ol` (with lists inside items for deeper
//! levels). The host's children are kept as `tops`: one per paragraph,
//! heading or quote, one per list.
//!
//! Without the HTML preset the core types stand in, with a class: `text`
//! for p (`rf-h1` for a heading), `box` with `rf-quote`, `rf-ul`, `rf-ol`,
//! `rf-li`, and `b`, `i`, `code`, `span` with `rf-u`, `rf-s`, `rf-a`. A
//! small stylesheet in a layer styles them; any rule of the app wins.

use super::doc::{Align, Block, BlockKind, Splice, list_run_end};
use crate::{NodeId, Ui, atoms};
use rf_core::Value;
use rf_text::Attrs;
use std::sync::Arc;

/// The name of the stylesheet for content without the HTML preset.
const SHEET: &str = "preset:editable";

const STYLES: &str = "
@layer preset-editable {
  .rf-h1 { font-size: 2em; font-weight: bold; margin: 0.67em 0 }
  .rf-h2 { font-size: 1.5em; font-weight: bold; margin: 0.83em 0 }
  .rf-h3 { font-size: 1.17em; font-weight: bold; margin: 1em 0 }
  .rf-h4 { font-weight: bold; margin: 1.33em 0 }
  .rf-h5 { font-size: 0.83em; font-weight: bold; margin: 1.67em 0 }
  .rf-h6 { font-size: 0.67em; font-weight: bold; margin: 2.33em 0 }
  .rf-quote { display: block; margin: 0.5em 0 0.5em 16px; padding-left: 12px; border-left-width: 3px; border-color: #8080808c }
  .rf-ul, .rf-ol { display: block; padding-left: 24px; margin: 0.25em 0 }
  .rf-li { display: block; position: relative }
  .rf-ul > .rf-li::before { content: \"\\2022\"; position: absolute; left: -14px; top: 0 }
  .rf-ol > .rf-li::before { content: \"-\"; position: absolute; left: -14px; top: 0 }
  .rf-u { text-decoration: underline }
  .rf-s { text-decoration: line-through }
  .rf-a { text-decoration: underline; color: #2563eb }
}
";

impl Ui {
    /// Add the stylesheet for content without the HTML preset (once).
    pub(crate) fn rich_add_sheet(&mut self) {
        let (sheet, _) = rf_markup::parse_stylesheet_partial(STYLES);
        self.sheets.insert(0, (SHEET.to_string(), Arc::new(sheet)));
        self.rebuild_style_index();
    }

    /// A new node for `tag` (an HTML element name): the element with the
    /// HTML preset, else the core type with a class.
    fn rich_node(&mut self, tag: &str) -> NodeId {
        let (ty, class): (&str, Option<String>) = if self.html_preset() {
            (tag, None)
        } else {
            match tag {
                "p" => ("text", None),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => ("text", Some(format!("rf-{tag}"))),
                "blockquote" => ("box", Some("rf-quote".into())),
                "ul" | "ol" | "li" => ("box", Some(format!("rf-{tag}"))),
                "strong" => ("b", None),
                "em" => ("i", None),
                "code" | "span" | "text" => (tag, None),
                other => ("span", Some(format!("rf-{other}"))),
            }
        };
        let n = self.ctx.create(ty).or_else(|_| self.ctx.create(atoms::SPAN)).expect("the span type is built in");
        if let Some(c) = class {
            let _ = self.ctx.set(n, atoms::CLASS, c);
        }
        n
    }

    /// Put the text of `block` into its text node `node`: the node's own
    /// text when it is plain, else one span (chain) per styled run. The IME
    /// composition `pre` shows at its offset, underlined.
    fn rich_fill(&mut self, node: NodeId, block: &Block, pre: Option<(usize, &str)>) {
        let kids: Vec<NodeId> = self.ctx.node(node).map(|n| n.children.clone()).unwrap_or_default();
        for k in kids {
            let _ = self.ctx.destroy(k);
        }
        let t = &block.text;
        if pre.is_none() && t.runs.is_empty() {
            let _ = self.ctx.set(node, atoms::TEXT, t.text.clone());
            return;
        }
        let _ = self.ctx.set(node, atoms::TEXT, "");
        let plain = Attrs::default();
        let spans: Vec<(std::ops::Range<usize>, &Attrs)> = if t.runs.is_empty() { vec![(0..t.len(), &plain)] } else { t.spans().collect() };
        let mut pre = pre;
        for (r, a) in spans {
            if let Some((at, p)) = pre.filter(|&(at, _)| at >= r.start && at < r.end) {
                self.rich_run(node, &t.text[r.start..at], a);
                self.rich_preedit_span(node, p);
                self.rich_run(node, &t.text[at..r.end], a);
                pre = None;
            } else {
                self.rich_run(node, &t.text[r], a);
            }
        }
        if let Some((_, p)) = pre {
            self.rich_preedit_span(node, p);
        }
    }

    /// The span of an IME composition.
    fn rich_preedit_span(&mut self, parent: NodeId, text: &str) {
        let n = self.rich_node("span");
        let _ = self.ctx.set(n, atoms::TEXT, text);
        let _ = self.set_style(n, "text-decoration: underline");
        let _ = self.ctx.append_child(parent, n);
    }

    /// One styled run: a chain of span nodes, the text in the innermost.
    fn rich_run(&mut self, parent: NodeId, s: &str, a: &Attrs) {
        if s.is_empty() {
            return;
        }
        let mut at = parent;
        let mut made = false;
        if let Some(href) = &a.link {
            let n = self.rich_node("a");
            let href: &str = href;
            if self.html_preset() {
                let prop = self.ctx.intern("href");
                let _ = self.ctx.set(n, prop, href);
            } else {
                let prop = self.ctx.intern("data-href");
                let _ = self.ctx.set(n, prop, href);
            }
            let _ = self.ctx.append_child(at, n);
            at = n;
            made = true;
        }
        // the value styles (color, highlight, font size, font) on a span
        let style = super::doc::span_style(a);
        if !style.is_empty() {
            let n = self.rich_node("span");
            let _ = self.set_style(n, &style);
            let _ = self.ctx.append_child(at, n);
            at = n;
            made = true;
        }
        for (on, tag) in [(a.bold, "strong"), (a.italic, "em"), (a.underline, "u"), (a.strike, "s"), (a.code, "code")] {
            if on {
                let n = self.rich_node(tag);
                let _ = self.ctx.append_child(at, n);
                at = n;
                made = true;
            }
        }
        if !made {
            let n = self.rich_node("span");
            let _ = self.ctx.append_child(at, n);
            at = n;
        }
        let _ = self.ctx.set(at, atoms::TEXT, s);
    }

    /// The styles of a block on its nodes: `outer` takes the indent,
    /// `text` the alignment.
    fn rich_block_style(&mut self, outer: NodeId, text: NodeId, b: &Block, indent: bool) {
        if b.align != Align::Start {
            let _ = self.set_style(text, &format!("text-align: {}", b.align.css()));
        }
        if indent && b.indent > 0 {
            let _ = self.set_style(outer, &format!("padding-inline-start: {}px", 40 * b.indent as u32));
        }
    }

    /// Make the nodes of `blocks`: (the host children with their block
    /// counts, the text node of each block).
    fn rich_make(&mut self, blocks: &[Block], plain: bool) -> (Vec<(NodeId, usize)>, Vec<NodeId>) {
        let mut tops = Vec::new();
        let mut texts = Vec::with_capacity(blocks.len());
        let mut i = 0;
        while i < blocks.len() {
            let b = &blocks[i];
            if b.kind.is_list() && !plain {
                let end = list_run_end(blocks, i);
                let top = self.rich_make_list(&blocks[i..end], &mut texts);
                tops.push((top, end - i));
                i = end;
                continue;
            }
            let (outer, text) = match b.kind {
                BlockKind::Heading(n) if !plain => {
                    let t = self.rich_node(&format!("h{}", n.clamp(1, 6)));
                    (t, t)
                }
                BlockKind::Quote if !plain => {
                    let q = self.rich_node("blockquote");
                    let t = self.rich_node("text");
                    let _ = self.ctx.append_child(q, t);
                    (q, t)
                }
                _ => {
                    let t = self.rich_node("p");
                    (t, t)
                }
            };
            self.rich_block_style(outer, text, b, true);
            self.rich_fill(text, b, None);
            tops.push((outer, 1));
            texts.push(text);
            i += 1;
        }
        (tops, texts)
    }

    /// A run of list items as nested lists. Returns the outer list.
    fn rich_make_list(&mut self, items: &[Block], texts: &mut Vec<NodeId>) -> NodeId {
        let tag = |k: BlockKind| if k == BlockKind::Numbered { "ol" } else { "ul" };
        let root = self.rich_node(tag(items[0].kind));
        // the open lists: (list node, kind, its last item)
        let mut open: Vec<(NodeId, BlockKind, Option<NodeId>)> = vec![(root, items[0].kind, None)];
        for b in items {
            let depth = (b.indent as usize).min(open.len());
            while open.len() > depth + 1 {
                open.pop();
            }
            if open.len() == depth + 1 && open[depth].1 != b.kind && depth > 0 {
                open.pop();
            }
            if open.len() < depth + 1 {
                // a list inside the last item (an item without text when there is none)
                let parent = match open.last().and_then(|o| o.2) {
                    Some(li) => li,
                    None => {
                        let li = self.rich_node("li");
                        let top = open.last().unwrap().0;
                        let _ = self.ctx.append_child(top, li);
                        li
                    }
                };
                let l = self.rich_node(tag(b.kind));
                let _ = self.ctx.append_child(parent, l);
                open.push((l, b.kind, None));
            }
            let li = self.rich_node("li");
            let t = self.rich_node("text");
            let _ = self.ctx.append_child(li, t);
            let list = open.last().unwrap().0;
            let _ = self.ctx.append_child(list, li);
            self.rich_block_style(li, t, b, false);
            self.rich_fill(t, b, None);
            open.last_mut().unwrap().2 = Some(li);
            texts.push(t);
        }
        root
    }

    /// Make all the nodes of `host` from its model (the old children go;
    /// `::before` and `::after` stay).
    pub(crate) fn rich_build_all(&mut self, host: NodeId) {
        let Some(e) = self.rich.hosts.get(&host) else { return };
        let (blocks, plain) = (e.doc.blocks.clone(), e.plain);
        let kids: Vec<NodeId> = self.ctx.node(host).map(|n| n.children.clone()).unwrap_or_default();
        for k in kids {
            if !self.is_generated(k) {
                let _ = self.ctx.destroy(k);
            }
        }
        let (tops, nodes) = self.rich_make(&blocks, plain);
        for &(t, _) in &tops {
            let _ = self.ctx.append_child(host, t);
        }
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.tops = tops;
            e.nodes = nodes;
        }
    }

    /// The model of `host` changed by `sp`: make the nodes of what changed.
    /// Blocks that keep their kind, indent and alignment keep their text
    /// node, which gets the new text; else the host children around them
    /// are made again.
    pub(crate) fn rich_render(&mut self, host: NodeId, sp: &Splice) {
        let Some(e) = self.rich.hosts.get(&host) else { return };
        let same = sp.removed.len() == sp.inserted && sp.removed.iter().zip(&e.doc.blocks[sp.at..sp.at + sp.inserted]).all(|(a, b)| a.shape() == b.shape());
        if same {
            let changed: Vec<usize> = sp.removed.iter().enumerate().filter(|(k, old)| e.doc.blocks[sp.at + k].text != old.text).map(|(k, _)| sp.at + k).collect();
            for i in changed {
                self.rich_refill(host, i);
            }
            return;
        }
        // the host children that held the removed blocks, and one more on each side
        let total_old: usize = e.tops.iter().map(|t| t.1).sum();
        let group_of = |block: usize| {
            let mut start = 0;
            for (g, t) in e.tops.iter().enumerate() {
                if block < start + t.1 {
                    return g;
                }
                start += t.1;
            }
            e.tops.len().saturating_sub(1)
        };
        let first = sp.at.min(total_old.saturating_sub(1));
        let last = (sp.at + sp.removed.len()).saturating_sub(1).max(first).min(total_old.saturating_sub(1));
        let (mut g0, mut g1) = (group_of(first), group_of(last));
        g0 = g0.saturating_sub(1);
        g1 = (g1 + 1).min(e.tops.len().saturating_sub(1));
        let old_start: usize = e.tops[..g0].iter().map(|t| t.1).sum();
        let old_end: usize = old_start + e.tops[g0..=g1].iter().map(|t| t.1).sum::<usize>();
        let new_end = old_end + sp.inserted - sp.removed.len();
        let blocks = e.doc.blocks[old_start..new_end].to_vec();
        let plain = e.plain;
        let index = self.ctx.node(host).and_then(|h| h.children.iter().position(|&c| c == e.tops[g0].0)).unwrap_or(0);
        let old_tops: Vec<NodeId> = e.tops[g0..=g1].iter().map(|t| t.0).collect();
        for t in old_tops {
            let _ = self.ctx.destroy(t);
        }
        let (tops, nodes) = self.rich_make(&blocks, plain);
        for (k, &(t, _)) in tops.iter().enumerate() {
            let _ = self.ctx.insert_child(host, index + k, t);
        }
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.tops.splice(g0..=g1, tops);
            e.nodes.splice(old_start..old_end, nodes);
        }
    }

    /// Put the text of block `i` of `host` into its node again (with the
    /// IME composition when the caret is there).
    pub(crate) fn rich_refill(&mut self, host: NodeId, i: usize) {
        let Some(e) = self.rich.hosts.get(&host) else { return };
        let (Some(&node), Some(b)) = (e.nodes.get(i), e.doc.blocks.get(i)) else { return };
        let b = b.clone();
        let pre = (!e.preedit.is_empty() && e.sel.focus.block == i).then(|| (e.sel.focus.offset, e.preedit.clone()));
        self.rich_fill(node, &b, pre.as_ref().map(|(at, p)| (*at, p.as_str())));
    }

    /// Show the caret and the selection of the focused editable node (and
    /// hide those of the others).
    pub(crate) fn rich_show(&mut self) {
        // the nodes whose picture changes: those that had the caret or a
        // selected part, and those that get one
        let mut touched: Vec<NodeId> = Vec::new();
        self.rich.shown = None;
        for n in std::mem::take(&mut self.rich.marked) {
            if self.frame.selected.remove(&n).is_some() {
                touched.push(n);
            }
        }
        touched.extend(self.frame.rich_caret.take().map(|c| c.0));
        if let Some(host) = self.rich_focused() {
            let e = &self.rich.hosts[&host];
            let (a, b) = e.sel.ordered();
            if a == b {
                if let Some(&n) = e.nodes.get(a.block) {
                    self.frame.rich_caret = Some((n, a.offset + e.preedit.len(), e.upstream && e.preedit.is_empty()));
                    touched.push(n);
                }
            } else {
                for i in a.block..=b.block.min(e.nodes.len().saturating_sub(1)) {
                    let from = if i == a.block { a.offset } else { 0 };
                    let to = if i == b.block { b.offset } else { e.doc.blocks[i].len() };
                    if from < to {
                        self.frame.selected.insert(e.nodes[i], (from, to));
                        self.rich.marked.push(e.nodes[i]);
                        touched.push(e.nodes[i]);
                    }
                }
            }
            self.rich.shown = Some(host);
        }
        for n in touched {
            if self.ctx.node(n).is_some() {
                self.frame.repaint_node(n);
            }
        }
    }

    /// The content of the nodes inside `host` as markup, to read it into
    /// the model when it becomes editable.
    pub(crate) fn rich_nodes_markup(&self, host: NodeId) -> String {
        let mut out = String::new();
        let kids = self.ctx.node(host).map(|n| n.children.clone()).unwrap_or_default();
        for k in kids {
            self.rich_node_markup(k, &mut out);
        }
        out
    }

    fn rich_node_markup(&self, node: NodeId, out: &mut String) {
        if self.is_generated(node) {
            return;
        }
        let Some(name) = self.ctx.type_info(node).and_then(|t| self.ctx.atom_name(t.name)) else { return };
        let tag: &str = match &*name {
            "text" => "p",
            "b" => "strong",
            "i" => "em",
            "box" => "div",
            "li-marker" => return,
            n => n,
        };
        let mut open = format!("<{tag}");
        let class = match self.ctx.get_set(node, atoms::CLASS) {
            Some(Value::String(s)) => s.to_string(),
            _ => String::new(),
        };
        // the classes the view gives nodes without the HTML preset
        let mapped = class.split_whitespace().find_map(|c| c.strip_prefix("rf-")).map(|c| match c {
            "quote" => "blockquote",
            other => other,
        });
        if let Some(m) = mapped
            && matches!(m, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "ul" | "ol" | "li")
        {
            open = format!("<{m}");
        } else if !class.is_empty() {
            open.push_str(&format!(" class=\"{class}\""));
        }
        let close_tag = open[1..].to_string();
        for prop in ["href", "data-href"] {
            if let Some(a) = self.ctx.lookup_atom(prop)
                && let Some(Value::String(v)) = self.ctx.get_set(node, a)
            {
                open.push_str(&format!(" {prop}=\"{}\"", v.replace('"', "&quot;")));
            }
        }
        let style = self.rich_inline_style(node);
        if !style.is_empty() {
            open.push_str(&format!(" style=\"{}\"", style.replace('"', "&quot;")));
        }
        open.push('>');
        out.push_str(&open);
        if let Some(Value::String(t)) = self.ctx.get_set(node, atoms::TEXT) {
            for (i, line) in t.split('\n').enumerate() {
                if i > 0 {
                    out.push_str("<br>");
                }
                super::doc::escape_text(line, out);
            }
        }
        let kids = self.ctx.node(node).map(|n| n.children.clone()).unwrap_or_default();
        for k in kids {
            self.rich_node_markup(k, out);
        }
        out.push_str(&format!("</{close_tag}>"));
    }

    /// The value styles set on a node itself (color, background-color,
    /// font-size, font-family), as CSS for the markup.
    fn rich_inline_style(&self, node: NodeId) -> String {
        let mut a = Attrs::default();
        if let Some(Value::Color(c)) = self.ctx.get_set(node, atoms::COLOR) {
            a.color = Some(*c);
        }
        if let Some(Value::Color(c)) = self.ctx.get_set(node, atoms::BACKGROUND_COLOR) {
            a.background = (c >> 24 != 0).then_some(*c);
        }
        match self.ctx.get_set(node, atoms::FONT_SIZE) {
            Some(Value::Float(px)) if *px > 0.0 => a.font_size = Some((px * 100.0).round() as u32),
            Some(Value::Length(l)) if l.unit == rf_core::LengthUnit::Px && l.value > 0.0 => a.font_size = Some((l.value * 100.0).round() as u32),
            _ => {}
        }
        if let Some(Value::String(f)) = self.ctx.get_set(node, atoms::FONT_FAMILY) {
            a.font_family = super::doc::parse_font_family(f);
        }
        super::doc::span_style(&a)
    }

    /// The length of the text in block node `block` before the span `span`
    /// (for offsets given in a span).
    pub(crate) fn rich_text_before(&self, block: NodeId, span: NodeId) -> usize {
        fn walk(ui: &Ui, n: NodeId, stop: NodeId, acc: &mut usize) -> bool {
            if n == stop {
                return true;
            }
            if let Some(Value::String(t)) = ui.ctx.get_set(n, atoms::TEXT) {
                *acc += t.len();
            }
            let kids = ui.ctx.node(n).map(|x| x.children.clone()).unwrap_or_default();
            kids.into_iter().any(|k| walk(ui, k, stop, acc))
        }
        let mut acc = 0;
        let kids = self.ctx.node(block).map(|x| x.children.clone()).unwrap_or_default();
        for k in kids {
            if walk(self, k, span, &mut acc) {
                break;
            }
        }
        acc
    }
}
