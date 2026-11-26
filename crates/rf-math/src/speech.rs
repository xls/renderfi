//! A formula as spoken text, for screen readers: "fraction a over b end
//! fraction", "x squared", "sum from i equals 1 to n of".
//!
//! The text is English. It names the structure (where a fraction or a root
//! starts and ends) so that a listener can follow nested formulas.

use crate::opdict;
use crate::symbols;
use crate::tree::{Form, Len, Node, Variant, notation};

/// Words for operators and signs. Others use their TeX name, or themselves.
const WORDS: &[(&str, &str)] = &[
    ("+", "plus"),
    ("−", "minus"),
    ("-", "minus"),
    ("±", "plus or minus"),
    ("∓", "minus or plus"),
    ("×", "times"),
    ("⋅", "times"),
    ("·", "times"),
    ("∗", "times"),
    ("*", "times"),
    ("÷", "divided by"),
    ("/", "over"),
    ("=", "equals"),
    ("≠", "is not equal to"),
    ("<", "is less than"),
    (">", "is greater than"),
    ("≤", "is less than or equal to"),
    ("≥", "is greater than or equal to"),
    ("≈", "is approximately"),
    ("≡", "is equivalent to"),
    ("∼", "is similar to"),
    ("∝", "is proportional to"),
    ("→", "to"),
    ("←", "from"),
    ("↦", "maps to"),
    ("⇒", "implies"),
    ("⟹", "implies"),
    ("⇔", "if and only if"),
    ("⟺", "if and only if"),
    ("∈", "in"),
    ("∉", "not in"),
    ("⊂", "subset of"),
    ("⊆", "subset of or equal to"),
    ("∪", "union"),
    ("∩", "intersection"),
    ("∑", "sum"),
    ("∏", "product"),
    ("∫", "integral"),
    ("∬", "double integral"),
    ("∭", "triple integral"),
    ("∮", "contour integral"),
    ("∞", "infinity"),
    ("∂", "partial"),
    ("∇", "del"),
    ("!", "factorial"),
    ("′", "prime"),
    ("″", "double prime"),
    ("‴", "triple prime"),
    ("(", "open paren"),
    (")", "close paren"),
    ("[", "open bracket"),
    ("]", "close bracket"),
    ("{", "open brace"),
    ("}", "close brace"),
    ("⟨", "open angle"),
    ("⟩", "close angle"),
    ("|", "bar"),
    ("‖", "double bar"),
    (",", "comma"),
    (".", "point"),
    (":", "colon"),
    (";", "semicolon"),
    ("∀", "for all"),
    ("∃", "there exists"),
    ("¬", "not"),
    ("∧", "and"),
    ("∨", "or"),
    ("…", "dots"),
    ("⋯", "dots"),
    ("∅", "empty set"),
    ("ℏ", "h bar"),
    ("°", "degrees"),
    ("%", "percent"),
    ("∘", "composed with"),
    ("sin", "sine"),
    ("cos", "cosine"),
    ("tan", "tangent"),
    ("ln", "natural log"),
    ("lim", "limit"),
    ("exp", "exponential"),
    ("max", "maximum"),
    ("min", "minimum"),
    ("det", "determinant"),
    // accents
    ("\u{302}", "hat"),
    ("^", "hat"),
    ("\u{303}", "tilde"),
    ("~", "tilde"),
    ("\u{304}", "bar"),
    ("‾", "bar"),
    ("¯", "bar"),
    ("_", "underlined"),
    ("\u{20D7}", "vector"),
    ("\u{307}", "dot"),
    ("\u{308}", "double dot"),
    ("\u{301}", "acute"),
    ("\u{300}", "grave"),
    ("\u{306}", "breve"),
    ("\u{30C}", "check"),
    ("\u{30A}", "ring"),
    ("⏞", "overbrace"),
    ("⏟", "underbrace"),
];

/// The word for a sign or a letter.
fn word(text: &str) -> String {
    if let Some(w) = WORDS.iter().find(|w| w.0 == text) {
        return w.1.to_string();
    }
    match symbols::name_of(text) {
        Some(name) => name.strip_prefix("var").unwrap_or(name).to_string(),
        None => text.to_string(),
    }
}

/// Is the spoken form of `node` one short thing (no "end" marker needed)?
fn simple(node: &Node) -> bool {
    match node {
        Node::Ident(_) | Node::Number(_) | Node::Op(_) | Node::Text(_) => true,
        Node::Style(_, body) => simple(body),
        Node::Row(list) => list.len() == 1 && simple(&list[0]),
        _ => false,
    }
}

fn join(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Is `node` the one token `text`?
fn is_token(node: &Node, text: &str) -> bool {
    match node {
        Node::Ident(t) | Node::Number(t) => t == text,
        Node::Op(op) => op.text == text,
        Node::Style(_, body) => is_token(body, text),
        Node::Row(list) => list.len() == 1 && is_token(&list[0], text),
        _ => false,
    }
}

/// The spoken text of a formula.
pub fn speak(node: &Node) -> String {
    match node {
        Node::Row(list) => join(list.iter().map(speak)),
        Node::Ident(t) | Node::Number(t) => word(t),
        Node::Text(t) => t.trim().to_string(),
        Node::Op(op) if op.text.chars().all(|c| ('\u{2061}'..='\u{2064}').contains(&c)) => String::new(),
        Node::Op(op) => word(&op.text),
        Node::Space { .. } | Node::Phantom(_) => String::new(),
        Node::Frac { num, den, thickness } if *thickness == Some(Len::default()) => format!("{} choose {}", speak(num), speak(den)),
        Node::Frac { num, den, .. } => format!("fraction {} over {} end fraction", speak(num), speak(den)),
        Node::Sqrt(body) => format!("square root of {} end root", speak(body)),
        Node::Root { base, index } if is_token(index, "3") => format!("cube root of {} end root", speak(base)),
        Node::Root { base, index } => format!("root with index {} of {} end root", speak(index), speak(base)),
        Node::Scripts { base, sub, sup } => {
            if let Some(range) = range(base, sub, sup) {
                return range;
            }
            let sub = sub.as_deref().map(|s| format!("sub {}{}", speak(s), if simple(s) { "" } else { " end sub" }));
            let sup = sup.as_deref().map(|s| match s {
                s if is_token(s, "2") => "squared".to_string(),
                s if is_token(s, "3") => "cubed".to_string(),
                s if ["′", "″", "‴"].iter().any(|p| is_token(s, p)) => speak(s),
                s => format!("to the power {}{}", speak(s), if simple(s) { "" } else { " end power" }),
            });
            join([speak(base), sub.unwrap_or_default(), sup.unwrap_or_default()])
        }
        Node::UnderOver { base, under, over, accent } => {
            if let Some(range) = range(base, under, over) {
                return range;
            }
            let accent_word = |script: &Option<Box<Node>>| {
                let op = script.as_deref()?.core_op()?;
                (accent.unwrap_or(false) || opdict::lookup(&op.text, Form::Postfix).accent).then(|| word(&op.text))
            };
            match (accent_word(over), accent_word(under)) {
                (Some(a), _) if under.is_none() => format!("{} {a}", speak(base)),
                (_, Some(a)) if over.is_none() => format!("{} {a}", speak(base)),
                _ => join([speak(base), under.as_deref().map(|u| format!("with {} below", speak(u))).unwrap_or_default(), over.as_deref().map(|o| format!("with {} above", speak(o))).unwrap_or_default()]),
            }
        }
        Node::Multiscripts { base, post, pre } => {
            let pairs = |list: &[(Option<Node>, Option<Node>)], side: &str| join(list.iter().flat_map(|(sub, sup)| [sub.as_ref().map(|s| format!("{side}sub {}", speak(s))).unwrap_or_default(), sup.as_ref().map(|s| format!("{side}super {}", speak(s))).unwrap_or_default()]));
            join([pairs(pre, "pre "), speak(base), pairs(post, "")])
        }
        Node::Table(t) => {
            let columns = t.rows.iter().map(Vec::len).max().unwrap_or(0);
            let rows = t.rows.iter().enumerate().map(|(i, row)| format!("row {}: {}", i + 1, row.iter().map(speak).collect::<Vec<_>>().join(", ")));
            if t.display {
                // lines of an aligned formula
                return t.rows.iter().map(|row| join(row.iter().map(speak))).collect::<Vec<_>>().join("; ");
            }
            format!("matrix with {} rows and {columns} columns, {} end matrix", t.rows.len(), rows.collect::<Vec<_>>().join("; "))
        }
        // "bold v", "double-struck R": the alphabet is part of the name
        Node::Style(s, body) if s.variant.is_some_and(|v| !matches!(v, Variant::Normal | Variant::Italic)) && simple(body) => format!("{} {}", s.variant.map_or("", Variant::name), speak(body)),
        Node::Padded { body, .. } | Node::Style(_, body) => speak(body),
        Node::Enclose(bits, body) if bits & (notation::UP_STRIKE | notation::DOWN_STRIKE | notation::H_STRIKE | notation::V_STRIKE) != 0 => format!("crossed out {} end crossed out", speak(body)),
        Node::Enclose(_, body) => format!("boxed {} end box", speak(body)),
        Node::Error(body) => format!("error: {}", speak(body)),
    }
}

/// A big operator or a limit with its range: "sum from i equals 1 to n
/// of", "limit as x to 0 of".
fn range(base: &Node, low: &Option<Box<Node>>, high: &Option<Box<Node>>) -> Option<String> {
    let op = base.core_op()?;
    let info = opdict::resolve(op, Form::Prefix);
    if !(info.largeop || info.movablelimits) {
        return None;
    }
    let (low, high) = (low.as_deref().map(speak), high.as_deref().map(speak));
    Some(match (low, high) {
        (Some(l), Some(h)) => format!("{} from {l} to {h} of", speak(base)),
        (Some(l), None) if info.largeop => format!("{} over {l} of", speak(base)),
        (Some(l), None) => format!("{} as {l} of", speak(base)),
        (None, Some(h)) => format!("{} to {h} of", speak(base)),
        (None, None) => speak(base),
    })
}
