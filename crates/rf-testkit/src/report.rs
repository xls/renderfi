//! Short tree texts for failure messages: one line per node, with the
//! element the message is about marked.

use crate::locator::{ancestors, tree_order};
use renderfi::{NodeId, Ui, Value, atoms};
use std::fmt::Write;

/// Lines of context above the element in an excerpt.
const PARENTS: usize = 6;
/// Children of the element listed in an excerpt.
const CHILDREN: usize = 8;

/// One line: `menu-item #save .row [10 40 120x22] "Save" disabled`.
pub fn describe(ui: &Ui, node: NodeId) -> String {
    let ctx = ui.context();
    let Some(n) = ctx.node(node) else { return format!("(dead node {node:?})") };
    let mut out = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
    if let Some(Value::String(s)) = n.get_set(atoms::ID) {
        let _ = write!(out, " #{s}");
    }
    if let Some(Value::String(s)) = n.get_set(atoms::CLASS) {
        for c in s.split_whitespace() {
            let _ = write!(out, " .{c}");
        }
    }
    match ui.layout(node) {
        Some(l) => {
            let r = l.rect;
            let _ = write!(out, " [{} {} {}x{}]", r.x, r.y, r.width, r.height);
            if l.style.layout.display == rf_layout::Display::None {
                out.push_str(" display:none");
            }
        }
        None => out.push_str(" (not laid out)"),
    }
    // (a password field's text: dots)
    let text = n.get_set(atoms::TEXT).map(|v| ui.shown_value(node, atoms::TEXT, v));
    let text = text.as_deref().and_then(Value::as_str).unwrap_or("");
    if !text.is_empty() {
        let short: String = text.chars().take(40).collect();
        let _ = write!(out, " {short:?}{}", if short.len() < text.len() { "..." } else { "" });
    }
    if n.get_set(atoms::DISABLED) == Some(&Value::Bool(true)) {
        out.push_str(" disabled");
    }
    out
}

/// The element with a few parents above it and its first children below,
/// the element marked with `>`.
pub fn excerpt(ui: &Ui, node: NodeId) -> String {
    let chain = ancestors(ui, node);
    let depth = chain.len() - 1;
    let mut out = String::new();
    let shown = chain.iter().rev().enumerate().skip(depth.saturating_sub(PARENTS));
    if depth > PARENTS {
        out.push_str("  ...\n");
    }
    for (d, &n) in shown {
        let mark = if n == node { "> " } else { "  " };
        let _ = writeln!(out, "{mark}{}{}", "  ".repeat(d), describe(ui, n));
    }
    let kids = ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default();
    for &k in kids.iter().take(CHILDREN) {
        let _ = writeln!(out, "  {}{}", "  ".repeat(depth + 1), describe(ui, k));
    }
    if kids.len() > CHILDREN {
        let _ = writeln!(out, "  {}... {} more", "  ".repeat(depth + 1), kids.len() - CHILDREN);
    }
    out
}

/// The first `max` nodes of the tree, indented.
pub fn overview(ui: &Ui, max: usize) -> String {
    let all = tree_order(ui);
    let mut out = String::new();
    for &n in all.iter().take(max) {
        let _ = writeln!(out, "  {}{}", "  ".repeat(ancestors(ui, n).len() - 1), describe(ui, n));
    }
    if all.len() > max {
        let _ = writeln!(out, "  ... {} more nodes (Ui::dump_tree shows all)", all.len() - max);
    }
    out
}
