//! `accordion`: sections that open and shut.
//!
//! ```text
//! <accordion multiple on-change="section">
//!   <accordion-section title="Transform" title-key="panel.transform" open>...</accordion-section>
//!   <accordion-section title="Material">...</accordion-section>
//! </accordion>
//! ```
//!
//! A click on a section's header, or Enter or Space on the focused header,
//! opens or shuts it and sends the accordion's `on-change` (target: the
//! section). Up/Down move between the headers, Home/End go to the first
//! and last. Without `multiple`, opening a section shuts the others.
//!
//! The body slides: the widget sets its `height` to 0 when shut, and back
//! to `auto` when open, so a `transition` on `height` animates both ways
//! (the default look has one, as in the modeler's panels).
//!
//! Parts: `accordion-header` (role button, `expanded`) with an
//! `accordion-arrow` and an `accordion-title`, and `accordion-body` (role
//! region), which holds the section's content. A shut section has the
//! class `closed`. Content added to the section later moves into the body.

use super::pack::action;
use super::shared::{Step, arrow_step, class_if, step_to};
use super::{Names, Widgets, action as core_action, parts};
use crate::tree::{add_type, children, copy_props, flag, is, parent, prop};
use renderfi::{Context, Error, Key, Kind, NodeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "accordion", "box", "Sections that open and shut, one at a time or many (multiple).", &[("flex-direction", "column")],
        vec![prop("multiple", Kind::Bool, false, "More than one section may be open."), s("on-change", "Action name sent when the user opens or shuts a section (target: the section).")])?;
    add_type(ctx, "accordion-section", "box", "A section of an accordion: a header and a body that slides open.", &[("flex-direction", "column"), ("flex-shrink", "0")],
        vec![s("title", "Text of the header."), s("title-key", "Language key of the title."), prop("open", Kind::Bool, false, "The body shows.")])?;
    add_type(ctx, "accordion-header", "box", "The header of a section: a click opens or shuts it. Made by the widget.",
        &[("role", "button"), ("on-click", action::ACCORDION), ("on-key", core_action::KEY), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "accordion-arrow", "svg", "The arrow of a header; it turns while the section is shut. Made by the widget.", &[("flex-shrink", "0")], vec![])?;
    add_type(ctx, "accordion-title", "text", "The title of a header. Made by the widget.", &[("pointer-events", "none")], vec![])?;
    add_type(ctx, "accordion-body", "box", "The content of a section. Made by the widget.", &[("role", "region"), ("flex-direction", "column"), ("overflow", "hidden"), ("flex-shrink", "0")], vec![])?;
    Ok(())
}

/// Is the section open?
pub fn is_open(ui: &Ui, section: NodeId) -> bool {
    flag(ui, section, ui.context().intern("open"))
}

/// Open or shut a section (it slides). Sends no action and leaves the other sections alone.
pub fn set_open(ui: &mut Ui, section: NodeId, open: bool) -> Result<(), Error> {
    ui.set(section, "open", open)?;
    sync(ui, &Names::new(ui)?, section)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, section: NodeId) -> Result<(), Error> {
    if !parts::built(ui, section, n.pack.section_header) {
        let header = parts::add(ui, section, 0, "accordion-header", "")?;
        let arrow = parts::add(ui, header, 0, "accordion-arrow", "")?;
        ui.set(arrow, atoms::SRC, "rf-down")?;
        parts::add(ui, header, 1, "accordion-title", "")?;
        parts::add(ui, section, 1, "accordion-body", "")?;
    }
    let header = parts::part(ui, section, 0)?;
    let body = parts::part(ui, section, 1)?;
    // the content lives in the body
    while let Some(&c) = children(ui, section).get(2) {
        let at = children(ui, body).len();
        ui.insert_child(body, at, c)?;
    }
    copy_props(ui, section, parts::part(ui, header, 1)?, &[(n.title, atoms::TEXT), (n.title_key, atoms::TEXT_KEY)])?;
    copy_props(ui, section, body, &[(n.title, atoms::LABEL), (n.title_key, atoms::LABEL_KEY)])?;
    let open = flag(ui, section, n.pack.open);
    ui.set(header, atoms::EXPANDED, Value::Atom(if open { n.pack.yes } else { n.pack.no }))?;
    class_if(ui, section, "closed", !open)?;
    // height 0 when shut; auto (unset) when open: a transition slides both ways
    let height = if open { Value::Null } else { Value::Float(0.0) };
    if ui.context().get_set(body, atoms::HEIGHT).cloned().unwrap_or(Value::Null) != height {
        ui.set(body, atoms::HEIGHT, height)?;
    }
    Ok(())
}

impl Widgets {
    /// The sections of the accordion around `section` (just it, when alone).
    fn sections(&self, ui: &Ui, section: NodeId) -> (Option<NodeId>, Vec<NodeId>) {
        match parent(ui, section).filter(|&p| is(ui, p, self.n.pack.accordion)) {
            Some(acc) => (Some(acc), children(ui, acc).iter().copied().filter(|&c| is(ui, c, self.n.pack.section)).collect()),
            None => (None, vec![section]),
        }
    }

    /// A header was clicked: open or shut its section.
    pub(crate) fn accordion_toggle(&mut self, ui: &mut Ui, header: NodeId) -> Result<(), Error> {
        let Some(section) = parent(ui, header) else { return Ok(()) };
        let open = !flag(ui, section, self.n.pack.open);
        ui.set(section, self.n.pack.open, open)?;
        sync(ui, &self.n, section)?;
        let (acc, all) = self.sections(ui, section);
        let Some(acc) = acc else { return Ok(()) };
        if open && !flag(ui, acc, self.n.pack.multiple) {
            let others: Vec<NodeId> = all.into_iter().filter(|&s| s != section && flag(ui, s, self.n.pack.open)).collect();
            for s in others {
                ui.set(s, self.n.pack.open, false)?;
                sync(ui, &self.n, s)?;
            }
        }
        if let Some(mut a) = super::action_for(ui, acc, atoms::ON_CHANGE, "change") {
            a.target = section;
            self.out.push(a);
        }
        Ok(())
    }

    /// Keys on a focused header.
    pub(crate) fn section_key(&mut self, ui: &mut Ui, section: NodeId, key: &Key) -> Result<bool, Error> {
        let header = parts::part(ui, section, 0)?;
        if matches!(key, Key::Enter | Key::Char(' ')) {
            self.accordion_toggle(ui, header)?;
            return Ok(true);
        }
        let Some(step) = arrow_step(key, Some(true)) else { return Ok(false) };
        let (_, all) = self.sections(ui, section);
        let headers: Vec<NodeId> = all.iter().filter_map(|&s| parts::part(ui, s, 0).ok()).collect();
        let at = headers.iter().position(|&h| h == header);
        let step = if at.is_none() { Step::First } else { step };
        if let Some(i) = step_to(ui, &headers, at, step) {
            ui.focus(Some(headers[i]));
        }
        Ok(true)
    }
}
