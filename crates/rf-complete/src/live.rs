//! Names that are not in the registry: the custom properties, classes,
//! ids and parts of the loaded stylesheets, and the classes, ids, parts,
//! action names and data paths of the running tree.

use crate::color;
use renderfi::{NodeId, Ui, atoms};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A CSS custom property of the loaded stylesheets.
#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    /// With its `--`.
    pub name: String,
    /// The value in effect at the root node, else as the last rule that
    /// sets it writes it.
    pub value: String,
    /// The value as a color, when it is one (through other `var()`s too).
    pub color: Option<u32>,
    /// The stylesheet that sets it (the last one that does).
    pub sheet: String,
}

/// What the stylesheets name.
#[derive(Default)]
pub(crate) struct SheetNames {
    /// By name.
    pub vars: Vec<Var>,
    pub names: Names,
}

/// Classes, ids, parts by element type, action names.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Names {
    pub classes: BTreeSet<String>,
    pub ids: BTreeSet<String>,
    pub parts: BTreeMap<String, BTreeSet<String>>,
    pub actions: BTreeSet<String>,
}

impl Names {
    /// The classes and ids a markup text uses (`class="a b"`, `id="x"`).
    pub fn from_markup(text: &str) -> Names {
        let mut n = Names::default();
        for (attr, value) in attributes(text) {
            match attr {
                "class" => n.classes.extend(value.split_whitespace().filter(|c| !c.contains('{')).map(str::to_string)),
                "id" if !value.is_empty() && !value.contains('{') => {
                    n.ids.insert(value.to_string());
                }
                _ => {}
            }
        }
        n
    }

    /// The classes, ids, parts and action names of the running tree.
    pub fn from_tree(ui: &Ui) -> Names {
        /// Nodes looked at, at most: a huge tree does not hold a request up.
        const MOST: usize = 50_000;
        let ctx = ui.context();
        let mut n = Names::default();
        let mut handler: HashMap<renderfi::Atom, bool> = HashMap::new();
        let mut stack: Vec<NodeId> = ctx.root().into_iter().collect();
        let mut seen = 0;
        while let Some(id) = stack.pop() {
            let Some(node) = ctx.node(id) else { continue };
            seen += 1;
            if seen > MOST {
                break;
            }
            stack.extend(node.children.iter().rev());
            for (atom, value) in &node.props {
                let Some(text) = value.as_str().filter(|t| !t.is_empty()) else { continue };
                if *atom == atoms::CLASS {
                    n.classes.extend(text.split_whitespace().map(str::to_string));
                } else if *atom == atoms::ID {
                    n.ids.insert(text.to_string());
                } else if *atom == atoms::PART {
                    // the part of a component: by the type of its host
                    let host = ctx.node(node.host).and_then(|h| ctx.registry().get(h.ty)).and_then(|t| ctx.atom_name(t.name));
                    if let Some(host) = host {
                        n.parts.entry(host.to_string()).or_default().extend(text.split_whitespace().map(str::to_string));
                    }
                } else if *handler.entry(*atom).or_insert_with(|| ctx.atom_name(*atom).is_some_and(|a| a.starts_with("on-"))) && !text.starts_with("widget:") {
                    n.actions.insert(text.to_string());
                }
            }
        }
        n
    }

    pub fn merge(&mut self, other: &Names) {
        self.classes.extend(other.classes.iter().cloned());
        self.ids.extend(other.ids.iter().cloned());
        self.actions.extend(other.actions.iter().cloned());
        for (k, v) in &other.parts {
            self.parts.entry(k.clone()).or_default().extend(v.iter().cloned());
        }
    }
}

/// The `name="value"` pairs of a markup text (a plain scan: no tree is built).
pub(crate) fn attributes(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let b = text.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() {
            let Some(eq) = text[i..].find('=').map(|k| i + k) else {
                i = b.len();
                break;
            };
            let quote = b.get(eq + 1).copied().filter(|q| matches!(q, b'"' | b'\''));
            let name_start = crate::name_start(text, eq);
            let Some(q) = quote.filter(|_| name_start < eq) else {
                i = eq + 1;
                continue;
            };
            let end = text[eq + 2..].find(q as char).map_or(b.len(), |k| eq + 2 + k);
            i = (end + 1).min(b.len());
            return Some((&text[name_start..eq], &text[eq + 2..end]));
        }
        None
    })
}

impl SheetNames {
    pub fn read(ui: &Ui) -> SheetNames {
        let mut vars: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut names = Names::default();
        for (sheet_name, sheet) in ui.stylesheets() {
            for p in &sheet.properties {
                vars.entry(p.name.clone()).or_insert_with(|| (p.initial.clone().unwrap_or_default(), sheet_name.to_string()));
            }
            for rule in &sheet.rules {
                // (a later sheet wins in the cascade: its value is the one kept)
                for d in rule.declarations.iter().filter(|d| d.name.starts_with("--")) {
                    vars.insert(d.name.clone(), (d.value.clone(), sheet_name.to_string()));
                }
                for s in &rule.selectors {
                    s.visit(&mut |c| {
                        names.classes.extend(c.classes.iter().cloned());
                        names.ids.extend(c.id.iter().cloned());
                        if let (Some(tag), Some(part)) = (&c.tag, &c.part) {
                            names.parts.entry(tag.clone()).or_default().insert(part.clone());
                        }
                    });
                }
            }
        }
        // the value in effect at the root is what the app shows
        let root = ui.context().root();
        for (name, slot) in vars.iter_mut() {
            if let Some(v) = root.and_then(|r| ui.css_var(r, name)) {
                slot.0 = v.trim().to_string();
            }
        }
        let texts: HashMap<&str, &str> = vars.iter().map(|(k, v)| (k.as_str(), v.0.as_str())).collect();
        let colors: Vec<Option<u32>> = vars.values().map(|v| resolve_color(&v.0, &texts, 0)).collect();
        let vars = vars.iter().zip(colors).map(|((name, (value, sheet)), color)| Var { name: name.clone(), value: value.clone(), color, sheet: sheet.clone() }).collect();
        SheetNames { vars, names }
    }
}

/// `value` as a color, following `var(--other)` (and its fallback).
fn resolve_color(value: &str, vars: &HashMap<&str, &str>, depth: usize) -> Option<u32> {
    let v = value.trim();
    if let Some(c) = color::parse(v) {
        return Some(c);
    }
    if depth > 8 {
        return None;
    }
    let inner = v.strip_prefix("var(")?.strip_suffix(')')?;
    let (name, fallback) = match inner.split_once(',') {
        Some((n, f)) => (n.trim(), Some(f)),
        None => (inner.trim(), None),
    };
    vars.get(name).and_then(|v| resolve_color(v, vars, depth + 1)).or_else(|| fallback.and_then(|f| resolve_color(f, vars, depth + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_names() {
        let n = Names::from_markup("<box class=\"card big\" id='main'><text class=\"{x}\" data=\"a=b\"/></box>");
        assert_eq!(n.classes.iter().map(String::as_str).collect::<Vec<_>>(), ["big", "card"]);
        assert_eq!(n.ids.iter().map(String::as_str).collect::<Vec<_>>(), ["main"]);
        assert_eq!(attributes("a=\"1\" b = 2 c='x y'").collect::<Vec<_>>(), [("a", "1"), ("c", "x y")]);
    }

    #[test]
    fn colors_through_variables() {
        let vars: HashMap<&str, &str> = [("--a", "#ff0000"), ("--b", "var(--a)"), ("--c", "var(--nope, blue)"), ("--d", "12px"), ("--loop", "var(--loop)")].into();
        assert_eq!(resolve_color("var(--b)", &vars, 0), Some(0xFFFF_0000));
        assert_eq!(resolve_color("var(--c)", &vars, 0), Some(0xFF00_00FF));
        assert_eq!(resolve_color("var(--d)", &vars, 0), None);
        assert_eq!(resolve_color("var(--loop)", &vars, 0), None);
    }
}
