//! `breadcrumbs`: the path to where the user is, as clickable segments.
//!
//! ```text
//! <breadcrumbs>
//!   <crumb on-click="go" value="/">Home</crumb>
//!   <crumb on-click="go" value="/docs">Docs</crumb>
//!   <crumb>Guide</crumb>
//! </breadcrumbs>
//! ```
//!
//! Every `crumb` is a link: give it an `on-click` (and a `value` or an
//! `id` to tell them apart). The last one is where the user is: it has
//! the class `current` and is `selected`. Enter or Space on a focused
//! crumb clicks it; Left/Right move the focus along the path.
//!
//! When the path does not fit, the crumbs after the first collapse into a
//! `crumb-more` button (…) that opens a menu of them (the popup list of
//! menus); choosing one sends its `on-click`. The first and the last
//! crumb always show.
//!
//! The crumbs must be children of the breadcrumbs. Parts: a
//! `crumb-separator` before every crumb but the first, and the
//! `crumb-more` button with its own separator (class `more`).

use super::pack::action;
use super::shared::{Step, arrow_step, class_if, shown, step_to};
use super::{Anchor, Names, Widgets, action as core_action, list::ListSpec, parts};
use crate::tree::{add_type, children, flag, inside, is, parent, prop, put, screen_rect};
use renderfi::{Context, Error, Key, Kind, NodeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    add_type(ctx, "breadcrumbs", "box", "The path to where the user is: clickable crumbs that collapse into a menu when they do not fit.",
        &[("role", "navigation"), ("on-key", core_action::KEY), ("focusable", "false"), ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden"), ("min-width", "0")], vec![])?;
    add_type(ctx, "crumb", "text", "One segment of breadcrumbs: a link. Give it an on-click.",
        &[("role", "link"), ("cursor", "pointer"), ("flex-shrink", "0"), ("white-space", "nowrap")],
        vec![prop("value", Kind::String, "", "What the crumb stands for (a path, an id), for the app.")])?;
    add_type(ctx, "crumb-separator", "svg", "The arrow between two crumbs. Made by the widget.", &[("role", "none"), ("pointer-events", "none"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "crumb-more", "box", "The … button that lists the crumbs that do not fit. Made by the widget.",
        &[("role", "button"), ("label", "More"), ("label-key", "rf.more"), ("on-click", action::CRUMB_MORE), ("cursor", "pointer"), ("display", "none"), ("flex-shrink", "0"),
          ("justify-content", "center"), ("align-items", "center")], vec![])?;
    Ok(())
}

/// The crumbs of breadcrumbs, in order.
pub fn crumbs(ui: &Ui, bar: NodeId) -> Vec<NodeId> {
    Names::new(ui).map(|n| crumbs_of(ui, &n, bar)).unwrap_or_default()
}

fn crumbs_of(ui: &Ui, n: &Names, bar: NodeId) -> Vec<NodeId> {
    children(ui, bar).iter().copied().filter(|&c| is(ui, c, n.pack.crumb)).collect()
}

fn separator(ui: &mut Ui, bar: NodeId, class: &str) -> Result<NodeId, Error> {
    let at = children(ui, bar).len();
    let s = parts::add(ui, bar, at, "crumb-separator", class)?;
    ui.set(s, atoms::SRC, "rf-right")?;
    Ok(s)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, bar: NodeId) -> Result<(), Error> {
    let kids = children(ui, bar).to_vec();
    let crumbs = crumbs_of(ui, n, bar);
    let is_sep = |c: NodeId| is(ui, c, n.pack.crumb_separator);
    let mut seps: Vec<NodeId> = kids.iter().copied().filter(|&c| is_sep(c) && !ui.has_class(c, "more")).collect();
    let more_sep = match kids.iter().copied().find(|&c| is_sep(c) && ui.has_class(c, "more")) {
        Some(s) => s,
        None => {
            let s = separator(ui, bar, "more")?;
            ui.set(s, atoms::DISPLAY, atoms::NONE)?;
            s
        }
    };
    let more = match kids.iter().copied().find(|&c| is(ui, c, n.pack.crumb_more)) {
        Some(m) => m,
        None => {
            let m = parts::add(ui, bar, children(ui, bar).len(), "crumb-more", "")?;
            let dots = parts::add(ui, m, 0, "text", "")?;
            ui.set(dots, atoms::TEXT, "\u{2026}")?;
            m
        }
    };
    while seps.len() < crumbs.len().saturating_sub(1) {
        seps.push(separator(ui, bar, "")?);
    }
    for s in seps.drain(crumbs.len().saturating_sub(1)..) {
        ui.destroy(s)?;
    }
    // first crumb, the more button, then every crumb after its separator
    let mut want = Vec::with_capacity(2 * crumbs.len() + 2);
    want.extend(crumbs.first());
    want.extend([more_sep, more]);
    for (s, c) in seps.iter().zip(crumbs.iter().skip(1)) {
        want.extend([*s, *c]);
    }
    if children(ui, bar) != want.as_slice() {
        for (i, &c) in want.iter().enumerate() {
            put(ui, bar, i, c)?;
        }
    }
    for (i, &c) in crumbs.iter().enumerate() {
        let last = i + 1 == crumbs.len();
        class_if(ui, c, "current", last)?;
        if flag(ui, c, atoms::SELECTED) != last {
            ui.set(c, atoms::SELECTED, last)?;
        }
    }
    Ok(())
}

impl Widgets {
    /// After a layout: collapse the crumbs that do not fit.
    pub(crate) fn crumbs_frame(&mut self, ui: &mut Ui, bar: NodeId) -> Result<bool, Error> {
        let kids = children(ui, bar).to_vec();
        let crumbs = crumbs_of(ui, &self.n, bar);
        if crumbs.is_empty() || kids.len() < 3 {
            return Ok(false);
        }
        // [c0] [s1 c1] [s2 c2] ...: the middle ones go first, the left one first
        let mut units = vec![vec![crumbs[0]]];
        units.extend(kids[3..].chunks(2).map(|p| p.to_vec()));
        let order: Vec<usize> = (1..units.len().saturating_sub(1)).collect();
        let more = [kids[1], kids[2]];
        self.pack.fits.entry(bar).or_default().run(ui, bar, &units, &order, &more, false)
    }

    /// The … button: a menu of the hidden crumbs.
    pub(crate) fn crumbs_more(&mut self, ui: &mut Ui, more: NodeId) -> Result<(), Error> {
        let Some(bar) = parent(ui, more) else { return Ok(()) };
        let hidden = self.pack.fits.get(&bar).map(|f| f.hidden.clone()).unwrap_or_default();
        let sources: Vec<NodeId> = hidden.into_iter().filter(|&h| is(ui, h, self.n.pack.crumb)).collect();
        let anchor = Anchor::Below(screen_rect(ui, more).ok_or(Error::InvalidHandle { node: more })?);
        self.open_list(ui, more, anchor, ListSpec { sources: &sources, class: "crumbs-popup", role: "menu", item_role: "menuitem", current: None, keep_focus: false })?;
        if let Some(p) = self.popup_node() {
            ui.set(p, atoms::MIN_WIDTH, Value::Null)?;
        }
        Ok(())
    }

    /// Keys on a focused crumb.
    pub(crate) fn crumbs_key(&mut self, ui: &mut Ui, bar: NodeId, key: &Key) -> Result<bool, Error> {
        let links: Vec<NodeId> = children(ui, bar)
            .iter()
            .copied()
            .filter(|&c| shown(ui, c) && (is(ui, c, self.n.pack.crumb_more) || (is(ui, c, self.n.pack.crumb) && ui.get(c, atoms::ON_CLICK).is_ok_and(|v| v.as_str().is_some_and(|s| !s.is_empty())))))
            .collect();
        let Some(at) = ui.focused().and_then(|f| links.iter().position(|&l| inside(ui, f, l))) else { return Ok(false) };
        match key {
            Key::Enter | Key::Char(' ') if is(ui, links[at], self.n.pack.crumb_more) => self.crumbs_more(ui, links[at])?,
            Key::Enter | Key::Char(' ') => self.emit(ui, links[at], atoms::ON_CLICK, "click"),
            _ => {
                let Some(step) = arrow_step(key, Some(false)) else { return Ok(false) };
                // no wrapping around: a path has two ends
                let to = match step {
                    Step::Prev if at == 0 => None,
                    Step::Next if at + 1 == links.len() => None,
                    s => step_to(ui, &links, Some(at), s),
                };
                if let Some(i) = to {
                    ui.focus(Some(links[i]));
                }
            }
        }
        Ok(true)
    }
}
