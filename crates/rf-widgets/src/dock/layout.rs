//! Saving and restoring the dock layout as a short text.
//!
//! ```text
//! col(row(46:[tools] [viewport] 320:col(190:[outliner] [properties,history]@1)) 190:[timeline])
//! ```
//!
//! - `row(...)` and `col(...)` are splits; `[a,b]` is an area with the
//!   panels `a` and `b` (see [`Dock::panel_key`]); `@1` shows the second tab.
//! - `320:` in front is a fixed size in pixels, `*2:` a share of the free
//!   space (the default is `*1`).
//! - `float(40,60,320,240 [console])` after the docked part is a floating
//!   group at x 40, y 60 with a size of 320 x 240 pixels, and what it holds.

use super::{Dock, FLEXIBLE, Flex, set_flex};
use crate::tree::{children, is};
use renderfi::{Error, NodeId, Rect, Ui};
use std::fmt::Write;

/// A parsed layout: the docked part and the floating groups.
struct Layout {
    main: Spec,
    floats: Vec<(Rect, Spec)>,
}

/// A parsed layout.
enum Spec {
    Split { column: bool, items: Vec<(Flex, Spec)> },
    Area { panels: Vec<String>, active: usize },
}

impl Dock {
    /// The layout as text, for [`Dock::restore`]. Panels are named by
    /// [`Dock::panel_key`], so give every panel an `id`.
    pub fn save(&self, ui: &Ui) -> String {
        let mut out = String::new();
        if let Some(item) = self.main_item(ui) {
            self.write(ui, item, &mut out);
        }
        for float in self.floats(ui) {
            let Some(&item) = children(ui, float).first() else { continue };
            let r = self.float_rect(ui, float);
            let _ = write!(out, " float({},{},{},{} ", r.x.round(), r.y.round(), r.width.round(), r.height.round());
            self.write(ui, item, &mut out);
            out.push(')');
        }
        out
    }

    fn write(&self, ui: &Ui, item: NodeId, out: &mut String) {
        // writing to a String cannot fail
        let (grow, basis) = self.final_flex(ui, item);
        if grow == 0.0 {
            let _ = write!(out, "{}:", basis.round());
        } else if grow != 1.0 {
            let _ = write!(out, "*{grow}:");
        }
        if is(ui, item, self.n.split) {
            out.push_str(if self.is_column(ui, item) { "col(" } else { "row(" });
            for (i, child) in self.items(ui, item).enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                self.write(ui, child, out);
            }
            out.push(')');
        } else {
            let keys: Vec<String> = self.panels(ui, item).iter().map(|&p| self.panel_key(ui, p)).collect();
            let _ = write!(out, "[{}]", keys.join(","));
            match self.active_index(ui, item) {
                0 => {}
                active => {
                    let _ = write!(out, "@{active}");
                }
            }
        }
    }

    /// Rebuild the splits and areas from text made by [`Dock::save`]. The
    /// panel nodes are moved, not rebuilt. Panels the text does not name go
    /// to the first area; names without a panel are skipped. On a syntax
    /// error nothing changes.
    pub fn restore(&mut self, ui: &mut Ui, layout: &str) -> Result<(), String> {
        let layout = parse_layout(layout)?;
        self.rebuild(ui, &layout).map_err(|e| e.to_string())
    }

    fn rebuild(&mut self, ui: &mut Ui, layout: &Layout) -> Result<(), Error> {
        let spec = &layout.main;
        self.cancel_drag(ui)?;
        self.moving = None;
        self.resize = None;
        self.entering.clear();
        self.maximized = None;
        // take every panel out, then drop the old splits and areas
        let mut panels: Vec<(String, NodeId)> = Vec::new();
        for area in self.areas(ui) {
            for &panel in self.panels(ui, area) {
                panels.push((self.panel_key(ui, panel), panel));
            }
        }
        for &(_, panel) in &panels {
            ui.context_mut().detach(panel)?;
        }
        for old in children(ui, self.root).to_vec() {
            ui.destroy(old)?;
        }
        let item = match self.build(ui, spec, &mut panels)? {
            Some(item) => item,
            None => self.new_area(ui)?,
        };
        ui.append_child(self.root, item)?;
        for (rect, spec) in &layout.floats {
            if let Some(item) = self.build(ui, spec, &mut panels)? {
                let float = self.new_float(ui, *rect)?;
                ui.append_child(float, item)?;
            }
        }
        if let Some(&first) = self.areas(ui).first().filter(|_| !panels.is_empty()) {
            for (_, panel) in panels {
                ui.append_child(first, panel)?;
            }
            self.sync_tabs(ui, first)?;
        }
        Ok(())
    }

    /// Build `spec` from the panels in `left` (found ones are taken out).
    /// None: no panel of `spec` exists, so there is nothing to show.
    fn build(&mut self, ui: &mut Ui, spec: &Spec, left: &mut Vec<(String, NodeId)>) -> Result<Option<NodeId>, Error> {
        match spec {
            Spec::Area { panels, active } => {
                let found: Vec<NodeId> = panels.iter().filter_map(|key| Some(left.remove(left.iter().position(|(k, _)| k == key)?).1)).collect();
                if found.is_empty() {
                    return Ok(None);
                }
                let area = self.new_area(ui)?;
                for panel in found {
                    ui.append_child(area, panel)?;
                }
                ui.set(area, self.n.active, *active as i64)?;
                self.sync_tabs(ui, area)?;
                Ok(Some(area))
            }
            Spec::Split { column, items } => {
                let mut kids = Vec::new();
                for (size, child) in items {
                    if let Some(node) = self.build(ui, child, left)? {
                        set_flex(ui, node, *size)?;
                        kids.push(node);
                    }
                }
                match kids[..] {
                    [] => Ok(None),
                    // a split with one child is not needed
                    [only] => Ok(Some(only)),
                    _ => {
                        let split = self.new_split(ui, *column)?;
                        self.link_split(ui, split, &kids)?;
                        self.keep_filled(ui, split)?;
                        Ok(Some(split))
                    }
                }
            }
        }
    }
}

/// How deep splits can be inside each other in a layout text. The parser
/// and the builder call themselves once per level, and so does every walk
/// of the nodes, so a damaged settings file must not choose the depth.
pub const MAX_SPLIT_DEPTH: usize = 64;

/// Parse a whole layout: the docked part, then the floating groups.
fn parse_layout(text: &str) -> Result<Layout, String> {
    let mut rest = text;
    let (_, main) = parse_item(&mut rest, 0)?;
    let mut floats = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Ok(Layout { main, floats });
        }
        let Some(inner) = rest.strip_prefix("float(") else {
            return Err(format!("dock layout: unexpected '{}'", rest.chars().take(16).collect::<String>()));
        };
        let end = inner.find(|c: char| c.is_whitespace()).ok_or("dock layout: a float has no content")?;
        let numbers: Vec<f32> = inner[..end].split(',').map(|n| n.parse::<f32>().ok().filter(|v| v.is_finite())).collect::<Option<_>>().ok_or("dock layout: a float needs x,y,width,height")?;
        let &[x, y, w, h] = &numbers[..] else { return Err("dock layout: a float needs x,y,width,height".into()) };
        rest = &inner[end..];
        let (_, spec) = parse_item(&mut rest, 1)?;
        rest = rest.trim_start().strip_prefix(')').ok_or("dock layout: expected ')' after a float")?;
        floats.push((Rect::new(x, y, w, h), spec));
    }
}

/// Parse one split or area with its optional size from the front of `s`.
/// `depth`: how many splits are around it.
fn parse_item(s: &mut &str, depth: usize) -> Result<(Flex, Spec), String> {
    let bad = |what: &str, at: &str| format!("dock layout: expected {what} at '{}'", at.chars().take(16).collect::<String>());
    *s = s.trim_start();
    // size: "320:" or "*2:"
    let mut size = FLEXIBLE;
    let digits = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '*')).unwrap_or(s.len());
    if digits > 0 {
        let (text, rest) = s.split_at(digits);
        let number = |t: &str| t.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| bad("a size", s));
        size = match text.strip_prefix('*') {
            Some(weight) => (number(weight)?, 0.0),
            None => (0.0, number(text)?),
        };
        *s = rest.strip_prefix(':').ok_or_else(|| bad("':' after the size", rest))?;
    }
    let split = [("row(", false), ("col(", true)].into_iter().find_map(|(word, column)| Some((s.strip_prefix(word)?, column)));
    if let Some((rest, column)) = split {
        if depth >= MAX_SPLIT_DEPTH {
            return Err(format!("dock layout: splits are nested more than {MAX_SPLIT_DEPTH} deep"));
        }
        *s = rest;
        let mut items = Vec::new();
        loop {
            *s = s.trim_start();
            if let Some(rest) = s.strip_prefix(')') {
                *s = rest;
                return Ok((size, Spec::Split { column, items }));
            }
            if s.is_empty() {
                return Err(bad("')'", s));
            }
            items.push(parse_item(s, depth + 1)?);
        }
    }
    let inner = s.strip_prefix('[').ok_or_else(|| bad("row(, col( or [", s))?;
    let (names, rest) = inner.split_once(']').ok_or_else(|| bad("']'", inner))?;
    let panels = names.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect();
    *s = rest;
    let mut active = 0;
    if let Some(rest) = s.strip_prefix('@') {
        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        active = rest[..end].parse().map_err(|_| bad("a tab number after '@'", rest))?;
        *s = &rest[end..];
    }
    Ok((size, Spec::Area { panels, active }))
}
