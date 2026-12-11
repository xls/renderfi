//! The part report: page rules that reach the inner parts of built-in
//! widgets.
//!
//! renderfi has no wall around the parts of a widget, as a browser has
//! around the inside of a form control. A page rule such as `body * {
//! padding: 0 }` or `:focus-visible { box-shadow: ... }` also matches the
//! text field inside a `date-picker` or the thumb of a `slider`. When a
//! port of a web app looks wrong, such a rule is often the cause.
//!
//! With the report on ([`Ui::set_part_reach_report`] or `RF_PART_REPORT=1`)
//! every update that styled nodes checks the parts: a rule of a page or app
//! sheet that matches a node with a `part` attribute, whose widget is a
//! built-in type (not a markup component), is a note. Each note is written
//! once per (rule, part, widget) to the log (source `css`) and is kept for
//! [`Ui::rules_reaching_parts`].
//!
//! Built-in sheets are the ones that name node types only
//! ([`Ui::set_types_only_stylesheet`]): the widget skins, the HTML preset
//! and the sheets of the other widget crates. Their rules are never notes.
//!
//! With the report off this costs one check of an `Option` per update.
//! The report is a tool: without the `inspect` feature it stays off and its
//! code is not in the program.

use crate::frame::{El, ElEnv};
use crate::{NodeId, Ui, atoms};
use rf_core::Value;
use std::collections::HashSet;
use std::fmt;

/// A page rule that reaches an inner part of a built-in widget
/// ([`Ui::rules_reaching_parts`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PartReach {
    /// The selector of the rule that matched the part (one of its list).
    pub selector: String,
    /// The name of the stylesheet.
    pub sheet: String,
    /// The file the rule came from, when renderfi knows it.
    pub file: Option<String>,
    /// The line of the rule in its file or sheet (1 = the first).
    pub line: u32,
    /// The part's names (its `part` attribute): `widget::part(name)`
    /// styles it on purpose.
    pub part: String,
    /// The node type of the part (`date-input`).
    pub part_type: String,
    /// The type of the widget the part belongs to (`date-picker`).
    pub widget: String,
    /// The properties the rule sets, as (name, value). CSS variables are
    /// left out.
    pub properties: Vec<(String, String)>,
}

impl PartReach {
    /// The first name of the part, for `widget::part(name)`.
    fn first_part(&self) -> &str {
        self.part.split_ascii_whitespace().next().unwrap_or("")
    }
}

impl fmt::Display for PartReach {
    /// `page.css:12: \`body * { padding: 0 }\` reaches the part \`input\`
    /// (a date-input) of \`date-picker\`; add :not(\[part\]) to keep it out`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.file {
            Some(file) => write!(f, "{file}:{}: ", self.line)?,
            // (the sheet of the `<style>` elements of a markup root)
            None if self.sheet.starts_with("markup:") => write!(f, "<style> line {}: ", self.line)?,
            None => write!(f, "sheet `{}` line {}: ", self.sheet, self.line)?,
        }
        let mut decls = String::new();
        for (k, (name, value)) in self.properties.iter().enumerate() {
            if k == 3 {
                decls.push_str("; ...");
                break;
            }
            if k > 0 {
                decls.push_str("; ");
            }
            decls.push_str(name);
            decls.push_str(": ");
            decls.push_str(value);
        }
        write!(
            f,
            "`{} {{ {decls} }}` reaches the part `{}` (a {}) of `{}`; add :not([part]) to keep it out, or style it on purpose as {}::part({})",
            self.selector,
            self.part,
            self.part_type,
            self.widget,
            self.widget,
            self.first_part()
        )
    }
}

/// (sheet, line, selector, part, widget): what a note is about.
type Key = (String, u32, String, String, String);

/// What the report keeps.
#[derive(Default)]
pub(crate) struct PartReport {
    notes: Vec<PartReach>,
    seen: HashSet<Key>,
}

impl Ui {
    /// Turn the part report on or off (see the module docs of
    /// `part_report.rs` and the porting guide, "Page rules and widget
    /// parts"). `RF_PART_REPORT=1` turns it on for every `Ui`. Turning it
    /// off forgets the notes. With it off, normal apps pay nothing.
    /// Without the `inspect` feature the report stays off.
    pub fn set_part_reach_report(&mut self, on: bool) {
        match on && cfg!(feature = "inspect") {
            true if self.part_report.is_none() => {
                self.part_report = Some(Box::default());
                // (the parts styled before count too)
                self.part_report_due = true;
            }
            false => self.part_report = None,
            _ => {}
        }
    }

    /// How many times the part report checked a part against the rules,
    /// since the `Ui` was made. It stays 0 while the report is off: the
    /// report does no work then.
    pub fn part_report_checks(&self) -> u64 {
        self.part_report_checks
    }

    /// True while the part report is on.
    pub fn part_reach_report(&self) -> bool {
        self.part_report.is_some()
    }

    /// The page rules that reached an inner part of a built-in widget
    /// since the report was turned on, once per (rule, part, widget), in
    /// the order they were found. Empty while the report is off.
    pub fn rules_reaching_parts(&self) -> Vec<PartReach> {
        self.part_report.as_ref().map_or_else(Vec::new, |r| r.notes.clone())
    }

    /// Check every part in the tree against the rules that match it (an
    /// update with the report on, after nodes were styled).
    pub(crate) fn part_report_pass(&mut self) {
        self.part_report_due = false;
        let Some(index) = self.style_index.as_ref().filter(|_| !self.styles_stale) else { return };
        let Some(root) = self.ctx.root() else { return };
        // the page sheets: the ones that do not name node types only
        let page: Vec<bool> = self.sheets.iter().map(|(n, _)| !self.type_sheets.contains(n)).collect();
        if !page.iter().any(|p| *p) {
            return;
        }
        let tables = self.frame.names(&self.ctx);
        let env = ElEnv { type_names: &tables.types, atom_names: &tables.atoms, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: NodeId::NULL, names: None };
        let type_name = |n: NodeId| self.ctx.type_info(n).and_then(|i| self.ctx.atom_name(i.name)).map(|s| s.to_string()).unwrap_or_default();
        let Some(seen) = self.part_report.as_ref().map(|r| &r.seen) else { return };
        let mut found: Vec<(Key, usize, usize, String)> = Vec::new();
        let mut checks = 0;
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(node) = self.ctx.node(id) else { continue };
            stack.extend(node.children.iter().rev().copied());
            let Some(part) = node.get_set(atoms::PART).and_then(Value::as_str).filter(|p| !p.is_empty()) else { continue };
            // a part of a built-in widget: its host is no markup component
            // and no container of a loaded document
            let host = node.host;
            let Some(host_ty) = self.ctx.node(host).map(|h| h.ty) else { continue };
            if self.components.is_defined(host_ty) || self.sandbox.doc(host).is_some() {
                continue;
            }
            let el = El { ctx: &self.ctx, id, env: &env };
            let part_type = type_name(id);
            checks += 1;
            for m in index.matched_rules(el, self.viewport) {
                let (s, r) = (m.sheet as usize, m.rule as usize);
                if !page.get(s).copied().unwrap_or(false) {
                    continue;
                }
                let Some(rule) = self.sheets[s].1.rules.get(r) else { continue };
                // (a rule that sets only CSS variables changes no look)
                if rule.declarations.iter().all(|d| d.name.starts_with("--")) {
                    continue;
                }
                // the selector of the list that matched (the first one,
                // when none does alone: an `@scope` rule)
                let selector = rule.selectors.iter().find(|sel| sel.matches(el)).or(rule.selectors.first());
                let Some(selector) = selector else { continue };
                // a rule that names the part on purpose: `::part(name)`, a
                // `[part]` attribute, or the part's own type
                let last = selector.parts.last();
                if last.is_some_and(|c| c.part.is_some() || c.attrs.iter().any(|a| a.name() == "part") || c.tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&part_type))) {
                    continue;
                }
                let key = (self.sheets[s].0.clone(), rule.pos.line, selector.to_string(), part.to_string(), type_name(host));
                if seen.contains(&key) || found.iter().any(|(k, ..)| *k == key) {
                    continue;
                }
                found.push((key, s, r, part_type.clone()));
            }
        }
        self.part_report_checks += checks;
        for (key, s, r, part_type) in found {
            let Some(info) = self.style_rule(s, r, &|_| false) else { continue };
            let properties = self.sheets[s].1.rules[r].declarations.iter().filter(|d| !d.name.starts_with("--")).map(|d| (d.name.clone(), d.value.clone())).collect();
            let Some(report) = self.part_report.as_mut() else { return };
            report.seen.insert(key.clone());
            let (_, _, selector, part, widget) = key;
            let note = PartReach { selector, sheet: info.sheet, file: info.file, line: info.line, part, part_type, widget, properties };
            rf_util::log_info!("css", "{note}");
            report.notes.push(note);
        }
    }
}
