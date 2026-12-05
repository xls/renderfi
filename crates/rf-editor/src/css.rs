//! Writing style edits into CSS text, and the line diff the editor shows
//! before it saves.
//!
//! A rule is found again in the text by its place among the file's rules
//! and its selector text. Only the declarations that changed are touched:
//! the rest of the file keeps its comments and layout.

use crate::source::{TextEdit, apply};
use rf_markup::{DeclSpan, ParseOptions, Rule, RuleSpan, Stylesheet};

/// What happens to one property of a rule.
#[derive(Clone, Debug, PartialEq)]
pub struct DeclChange {
    pub name: String,
    /// The new value and whether it is `!important`. `None`: the value stays.
    pub value: Option<(String, bool)>,
    /// The declaration is taken out.
    pub disabled: bool,
}

/// The changes of one rule of a file.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleChange {
    /// Which of the file's rules (0 = the first). `None`: a new rule at
    /// the end of the file.
    pub file_rule: Option<u32>,
    pub selectors: String,
    pub media: Option<String>,
    pub decls: Vec<DeclChange>,
}

fn selectors_of(rule: &Rule) -> String {
    rule.selectors.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", ")
}

fn is_blank(s: &str) -> bool {
    s.bytes().all(|b| b == b' ' || b == b'\t' || b == b'\r')
}

/// One declaration as CSS text.
fn decl_text(name: &str, value: &str, important: bool) -> String {
    format!("{name}: {value}{};", if important { " !important" } else { "" })
}

/// The edits of one rule that is in the text: `span` and `decls` say where.
fn rule_edits(text: &str, rule: &Rule, span: &RuleSpan, decls: &[DeclSpan], change: &RuleChange, out: &mut Vec<TextEdit>) {
    let line_start = |at: usize| text[..at].rfind('\n').map_or(0, |i| i + 1);
    // (the span of a last declaration with no `;` runs on to the `}`)
    let range_of = |k: usize| {
        let r = decls[k].decl.range();
        r.start..r.start + text[r.clone()].trim_end().len()
    };
    let mut added: Vec<String> = Vec::new();
    for c in &change.decls {
        let found: Vec<usize> = rule.declarations.iter().enumerate().filter(|(_, d)| d.name == c.name).map(|(k, _)| k).collect();
        if c.disabled {
            for &k in &found {
                // a declaration alone on its line takes the line with it
                let r = range_of(k);
                let (ls, rest) = (line_start(r.start), &text[r.end..]);
                let eol = rest.find('\n').map_or(rest.len(), |i| i + 1);
                let whole = is_blank(&text[ls..r.start]) && is_blank(rest[..eol].trim_end_matches('\n'));
                out.push(TextEdit { range: if whole { ls..r.end + eol } else { r }, text: String::new() });
            }
            continue;
        }
        let Some((value, important)) = &c.value else { continue };
        match found.last() {
            Some(&k) if rule.declarations[k].important == *important => {
                if rule.declarations[k].value != *value {
                    out.push(TextEdit { range: decls[k].value.range(), text: value.clone() });
                }
            }
            Some(&k) => {
                let r = range_of(k);
                let semicolon = text[r.clone()].ends_with(';');
                let new = decl_text(&c.name, value, *important);
                out.push(TextEdit { range: r, text: if semicolon { new } else { new.trim_end_matches(';').to_string() } });
            }
            None => added.push(decl_text(&c.name, value, *important)),
        }
    }
    if added.is_empty() {
        return;
    }
    let block = span.block.range();
    match decls.len().checked_sub(1) {
        Some(last) => {
            let r = range_of(last);
            let own_line = is_blank(&text[line_start(r.start)..r.start]);
            let ind = &text[line_start(r.start)..r.start];
            let mut new = if text[r.clone()].ends_with(';') { String::new() } else { ";".to_string() };
            for a in &added {
                new.push_str(&if own_line { format!("\n{ind}{a}") } else { format!(" {a}") });
            }
            out.push(TextEdit { range: r.end..r.end, text: new });
        }
        None => {
            // an empty block: the declarations get lines of their own
            let rule_ind = &text[line_start(span.rule.start as usize)..span.rule.start as usize];
            let rule_ind = if is_blank(rule_ind) { rule_ind } else { "" };
            let mut new = String::new();
            for a in &added {
                new.push_str(&format!("\n{rule_ind}  {a}"));
            }
            new.push_str(&format!("\n{rule_ind}"));
            // (a comment inside the block stays before the new lines)
            let kept = text[block.clone()].trim_end().len();
            out.push(TextEdit { range: block.start + kept..block.end, text: new });
        }
    }
}

/// A new rule as CSS text.
fn new_rule(change: &RuleChange) -> String {
    let decls: Vec<String> = change.decls.iter().filter(|c| !c.disabled).filter_map(|c| c.value.as_ref().map(|(v, i)| decl_text(&c.name, v, *i))).collect();
    if decls.is_empty() {
        return String::new();
    }
    let (open, ind, close) = match &change.media {
        Some(m) => (format!("@media {m} {{\n  "), "    ", "  }\n}\n"),
        None => (String::new(), "  ", "}\n"),
    };
    format!("{open}{} {{\n{}{close}", change.selectors, decls.iter().map(|d| format!("{ind}{d}\n")).collect::<String>())
}

/// Do `changes` in a text whose rules are `sheets` (parsed from it with
/// spans, in the order of the text). New rules go to the end of the text
/// when `new_rules` allows it.
fn bake(text: &str, sheets: &[&Stylesheet], changes: &[RuleChange], new_rules: bool) -> Result<String, String> {
    let rules: Vec<(&Rule, &RuleSpan, &[DeclSpan])> = sheets
        .iter()
        .filter_map(|s| Some((s, s.spans.as_deref()?)))
        .flat_map(|(s, sp)| s.rules.iter().enumerate().filter_map(move |(i, r)| Some((r, sp.rules.get(i)?, sp.decls_of(i)))))
        .collect();
    let mut edits = Vec::new();
    let mut tail = String::new();
    for c in changes {
        match c.file_rule {
            Some(k) => {
                let (rule, span, decls) = rules.get(k as usize).ok_or_else(|| format!("rule {k} ({}) is not in the file any more", c.selectors))?;
                if selectors_of(rule) != c.selectors {
                    return Err(format!("the file changed: its rule {k} is '{}', not '{}'", selectors_of(rule), c.selectors));
                }
                rule_edits(text, rule, span, decls, c, &mut edits);
            }
            None if new_rules => tail.push_str(&new_rule(c)),
            None => return Err(format!("the new rule '{}' needs a stylesheet file", c.selectors)),
        }
    }
    let mut out = apply(text, edits);
    if !tail.is_empty() {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&tail);
    }
    Ok(out)
}

/// The text of a CSS file with `changes` done.
pub fn bake_css(text: &str, changes: &[RuleChange]) -> Result<String, String> {
    let (sheet, _) = rf_markup::parse_stylesheet_with(text, ParseOptions { spans: true, html: false, bindings: false, values: None, defer_flow: false });
    bake(text, &[&sheet], changes, true)
}

/// The text of a markup file with `changes` done in its `<style>` blocks.
pub fn bake_markup(text: &str, changes: &[RuleChange]) -> Result<String, String> {
    let doc = rf_markup::parse_document_with(text, ParseOptions { spans: true, html: false, bindings: false, values: None, defer_flow: false }).map_err(|d| d.first().map(|d| d.to_string()).unwrap_or_default())?;
    // (a `<link>` is a sheet with one import and no rules)
    let sheets: Vec<&Stylesheet> = doc.stylesheets.iter().filter(|s| s.imports.is_empty()).collect();
    bake(text, &sheets, changes, false)
}

// ---- the diff ------------------------------------------------------------------------

/// The line diff of two texts in the unified form (`@@` hunks with two
/// lines around each change). Empty when the texts are the same.
pub fn unified(name: &str, old: &str, new: &str) -> String {
    if old == new {
        return String::new();
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // the same lines at both ends are not looked at
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    // the longest common run of lines in the middle: a table of lengths
    let (n, m) = (ma.len(), mb.len());
    let mut ops: Vec<(char, usize, usize)> = Vec::new(); // (' ' | '-' | '+', line of old, line of new)
    if n.saturating_mul(m) <= 4_000_000 {
        let mut len = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                len[i * (m + 1) + j] = if ma[i] == mb[j] { len[(i + 1) * (m + 1) + j + 1] + 1 } else { len[(i + 1) * (m + 1) + j].max(len[i * (m + 1) + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && ma[i] == mb[j] {
                ops.push((' ', head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if j == m || (i < n && len[(i + 1) * (m + 1) + j] >= len[i * (m + 1) + j + 1]) {
                ops.push(('-', head + i, head + j));
                i += 1;
            } else {
                ops.push(('+', head + i, head + j));
                j += 1;
            }
        }
    } else {
        // very long texts: the whole middle as one change
        ops.extend((0..n).map(|i| ('-', head + i, head)));
        ops.extend((0..m).map(|j| ('+', head + n, head + j)));
    }
    const AROUND: usize = 2;
    let mut all: Vec<(char, usize, usize)> = (0..head).map(|k| (' ', k, k)).collect();
    all.extend(ops);
    all.extend((0..tail).map(|k| (' ', a.len() - tail + k, b.len() - tail + k)));
    let mut out = format!("--- {name}\n+++ {name}\n");
    let changed: Vec<usize> = all.iter().enumerate().filter(|(_, o)| o.0 != ' ').map(|(k, _)| k).collect();
    let mut k = 0;
    while k < changed.len() {
        // a hunk takes the changes that are close to each other
        let mut last = k;
        while last + 1 < changed.len() && changed[last + 1] - changed[last] <= 2 * AROUND + 1 {
            last += 1;
        }
        let (from, to) = (changed[k].saturating_sub(AROUND), (changed[last] + AROUND + 1).min(all.len()));
        let hunk = &all[from..to];
        let (olds, news) = (hunk.iter().filter(|o| o.0 != '+').count(), hunk.iter().filter(|o| o.0 != '-').count());
        out.push_str(&format!("@@ -{},{olds} +{},{news} @@\n", hunk[0].1 + 1, hunk[0].2 + 1));
        for (sign, i, j) in hunk {
            out.push(*sign);
            out.push_str(if *sign == '+' { b[*j] } else { a[*i] });
            out.push('\n');
        }
        k = last + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = "/* the look */\n.bar {\n  gap: 4;   /* small */\n  padding: 8\n}\n\n.one { color: red; }\n.empty {}\n";

    fn change(k: u32, selectors: &str, decls: &[(&str, Option<&str>, bool)]) -> RuleChange {
        RuleChange { file_rule: Some(k), selectors: selectors.into(), media: None, decls: decls.iter().map(|(n, v, off)| DeclChange { name: n.to_string(), value: v.map(|v| (v.to_string(), false)), disabled: *off }).collect() }
    }

    #[test]
    fn a_value_changes_in_place() {
        let out = bake_css(CSS, &[change(0, ".bar", &[("gap", Some("12"), false)])]).unwrap();
        assert_eq!(out, CSS.replace("gap: 4;", "gap: 12;"));
    }

    #[test]
    fn a_new_declaration_goes_after_the_last() {
        let out = bake_css(CSS, &[change(0, ".bar", &[("width", Some("100"), false)]), change(1, ".one", &[("width", Some("5"), false)]), change(2, ".empty", &[("gap", Some("1"), false)])]).unwrap();
        assert_eq!(out, CSS.replace("padding: 8\n", "padding: 8;\n  width: 100;\n").replace("color: red; }", "color: red; width: 5; }").replace(".empty {}", ".empty {\n  gap: 1;\n}"));
    }

    #[test]
    fn a_disabled_declaration_leaves_with_its_line() {
        let out = bake_css(CSS, &[change(0, ".bar", &[("padding", None, true)])]).unwrap();
        assert_eq!(out, CSS.replace("  padding: 8\n", ""));
    }

    #[test]
    fn a_new_rule_goes_to_the_end() {
        let new = RuleChange { file_rule: None, selectors: ".card".into(), media: None, decls: vec![DeclChange { name: "width".into(), value: Some(("120".into(), false)), disabled: false }] };
        assert_eq!(bake_css(CSS, &[new]).unwrap(), format!("{CSS}\n.card {{\n  width: 120;\n}}\n"));
    }

    #[test]
    fn a_rule_that_moved_is_an_error() {
        assert!(bake_css(CSS, &[change(0, ".other", &[("gap", Some("1"), false)])]).is_err());
    }

    #[test]
    fn rules_in_a_style_block() {
        let page = "<box>\n  <style>\n    .a { gap: 1 }\n  </style>\n</box>\n";
        assert_eq!(bake_markup(page, &[change(0, ".a", &[("gap", Some("2"), false)])]).unwrap(), page.replace("gap: 1", "gap: 2"));
    }

    #[test]
    fn the_diff_shows_only_what_changed() {
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        let new = "a\nb\nc\nD\ne\nf\ng\n";
        assert_eq!(unified("x.css", old, new), "--- x.css\n+++ x.css\n@@ -2,5 +2,5 @@\n b\n c\n-d\n+D\n e\n f\n");
        assert_eq!(unified("x", old, old), "");
    }
}
