//! The CSS functions that read the node a value is for: `attr()` with a
//! type in any property (`width: attr(data-w px)`), `sibling-index()` and
//! `sibling-count()` (CSS Values 5).
//!
//! They are put in when a declaration is made a value for one node
//! (`FrameState::convert_decl`), after `var()`. A node whose values use
//! them has a sheet of its own (not shared with alike nodes), and is
//! styled again when one of its attributes or its parent's child list
//! changes (`FrameState::mark_changes`).

use rf_core::{Context, NodeId, Value};

/// The value has one of the functions (a quick test before the work).
pub(crate) fn uses_tree(value: &str) -> bool {
    let b = value.as_bytes();
    if !b.contains(&b'(') {
        return false;
    }
    // (the names are lowercase in most sheets; a check of any case follows)
    b.windows(5).any(|w| w.eq_ignore_ascii_case(b"attr(")) || b.windows(8).any(|w| w.eq_ignore_ascii_case(b"sibling-"))
}

/// The value must go through the cascade to be read: it has one of the
/// functions, or an `if()` (rf-markup chooses its branch with the node's
/// variables).
pub(crate) fn needs_cascade(value: &str) -> bool {
    let b = value.as_bytes();
    uses_tree(value) || b.windows(3).enumerate().any(|(i, w)| w.eq_ignore_ascii_case(b"if(") && (i == 0 || !matches!(b[i - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_')))
}

/// `value` with `attr()`, `sibling-index()` and `sibling-count()` put in
/// for `node`. `None`: an `attr()` names an attribute the node does not
/// have and gives no fallback, or its value does not fit its type (the
/// declaration is not valid, as on the web).
pub(crate) fn substitute(ctx: &Context, node: NodeId, value: &str, counted: &dyn Fn(NodeId) -> bool) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let lower = rest.to_ascii_lowercase();
        let at = [lower.find("attr("), lower.find("sibling-index("), lower.find("sibling-count(")].into_iter().flatten().filter(|&i| starts_word(&lower, i)).min();
        let Some(at) = at else { break };
        out.push_str(&rest[..at]);
        let open = at + lower[at..].find('(')? + 1;
        let close = open + close_of(&rest[open..])?;
        let inner = rest[open..close].trim();
        let name = &lower[at..open - 1];
        match name {
            "sibling-index" | "sibling-count" => {
                let parent = ctx.node(node)?.parent.and_then(|p| ctx.node(p));
                let siblings: Vec<NodeId> = parent.map_or_else(|| vec![node], |p| p.children.iter().copied().filter(|&c| counted(c)).collect());
                let n = if name == "sibling-count" { siblings.len() } else { siblings.iter().position(|&c| c == node).map_or(1, |i| i + 1) };
                out.push_str(&n.to_string());
            }
            _ => out.push_str(&attr(ctx, node, inner)?),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// `i` starts a name (it is not inside a longer one like `myattr(`).
fn starts_word(s: &str, i: usize) -> bool {
    i == 0 || !matches!(s.as_bytes()[i - 1], b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_')
}

/// The offset of the `)` that closes the text `s` starts in.
fn close_of(s: &str) -> Option<usize> {
    let mut depth = 0u32;
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') if depth == 0 => return Some(i),
            (None, ')') => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The CSS units a type of `attr()` may be (`attr(data-w px)`).
const UNITS: &[&str] = &["px", "em", "rem", "%", "vw", "vh", "vmin", "vmax", "ch", "ex", "lh", "rlh", "deg", "rad", "turn", "grad", "s", "ms", "fr", "cqw", "cqh", "cqi", "cqb", "dvh", "dvw", "svh", "svw", "lvh", "lvw", "x", "dppx"];

/// `attr(name [type], [fallback])`, inside the parentheses, for `node`.
/// The type is `raw-string` (or none: the value as a CSS string),
/// `type(<length>)` and the other `type()` forms (the value as it is: the
/// property checks it), a number with a unit (`px`, `%` ...: a number that
/// gets the unit) or `number`.
fn attr(ctx: &Context, node: NodeId, inner: &str) -> Option<String> {
    let (head, fallback) = match top_comma(inner) {
        Some(i) => (inner[..i].trim(), Some(inner[i + 1..].trim())),
        None => (inner, None),
    };
    let mut words = head.splitn(2, char::is_whitespace);
    let name = words.next()?.trim();
    let ty = words.next().map(str::trim).unwrap_or("");
    let found = ctx.lookup_atom(name).and_then(|a| ctx.get_set(node, a)).and_then(text_of);
    let typed = found.and_then(|v| typed(&v, ty));
    match typed {
        Some(v) => Some(v),
        None => fallback.map(str::to_string),
    }
}

/// The attribute's text as the type wants it; `None` when it does not fit.
fn typed(v: &str, ty: &str) -> Option<String> {
    let lower = ty.to_ascii_lowercase();
    let number = |v: &str| v.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    match lower.as_str() {
        "" | "raw-string" | "string" => Some(format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))),
        "number" | "integer" => number(v).map(|n| n.to_string()),
        u if UNITS.contains(&u) => number(v).map(|n| format!("{n}{u}")),
        t if t.starts_with("type(") => Some(v.trim().to_string()),
        _ => None,
    }
}

/// The first comma of `s` outside parentheses and quotes.
fn top_comma(s: &str) -> Option<usize> {
    let mut depth = 0u32;
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// A property value of a node as the text of an attribute.
fn text_of(v: &Value) -> Option<String> {
    Some(match v {
        Value::String(s) => s.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Length(l) => l.to_string(),
        _ => return None,
    })
}
