//! `tabs`: pages with a strip of tabs above them.
//!
//! ```text
//! <tabs active="0" closable on-change="page" on-close="page.close">
//!   <tab title="General" title-key="tab.general">...</tab>
//!   <tab title="Advanced">...</tab>
//! </tabs>
//! ```
//!
//! A click on a tab shows its page and sends `on-change`. Keys on the
//! focused tab: Left/Right show the tab before or after, Home/End the
//! first and last; Delete closes a closable tab. Tab stops at the active
//! tab only. When the tabs do not fit, arrows at the ends scroll them;
//! the active tab always scrolls into view.
//!
//! A closable tab (`closable` on the tabs or on one tab) has a close
//! button. It sends `on-close` (node: the tabs, target: the `tab` page);
//! the app removes the page with `ui.destroy` (or keeps it).
//!
//! An indicator line slides to the active tab: give `tab-indicator` a
//! `transition` on `left` and `right` (the default look does). A press
//! lifts it and a drag along the strip moves it (the lens: see `lens.rs`).
//! A page with an `icon` shows it before its title (`tab-icon`).
//!
//! Parts: `tab-strip` with `tab-scroll` (classes `left`, `right`),
//! `tab-list` (role tablist) with one `tab-button` (role tab; class
//! `active`) per page holding a `tab-title` and a `tab-close`, and the
//! `tab-indicator`. The pages are the `tab` nodes (role tabpanel).

use super::pack::action;
use super::shared::{arrow_step, class_if, rove, rove_to, show_if, shown, step_to};
use super::{Names, Widgets, action as core_action, parts};
use crate::tree::{add_type, children, copy_props, flag, number, parent, prop};
use renderfi::{Context, Error, Key, Kind, NodeId, Ui, atoms};

/// Part of the visible width one click on a scroll arrow scrolls.
const SCROLL_STEP: f32 = 0.75;

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    let closable = |doc: &str| prop("closable", Kind::Bool, false, doc);
    add_type(ctx, "tabs", "box", "Pages with a strip of tabs: a click or the arrow keys show a page.", &[("flex-direction", "column"), ("min-height", "0")],
        vec![
            prop("active", Kind::Int, 0, "Index of the page that shows."),
            closable("Every tab has a close button."),
            s("on-change", "Action name sent when the user shows another page."),
            s("on-close", "Action name sent when the user closes a tab (target: the tab page)."),
        ])?;
    add_type(ctx, "tab", "box", "A page of tabs. Its title is shown in the tab strip.", &[("role", "tabpanel"), ("display", "none"), ("flex-direction", "column"), ("flex-grow", "1"), ("min-height", "0")],
        vec![
            s("title", "Text of the tab."),
            s("title-key", "Language key of the title."),
            s("icon", "An icon before the title: the name of an svg of the app or an svg file, as the src of an svg node."),
            closable("This tab has a close button."),
        ])?;
    add_type(ctx, "tab-strip", "box", "The row above the pages: scroll arrows and the tab list. Made by the widget.", &[("flex-direction", "row"), ("flex-shrink", "0")], vec![])?;
    // (presses and sideways drags lift and move the indicator: lens.rs)
    add_type(ctx, "tab-list", "box", "The tabs. It scrolls when they do not fit. Made by the widget.",
        &[("role", "tablist"), ("flex-direction", "row"), ("overflow", "scroll"), ("flex-grow", "1"), ("min-width", "0"),
          ("on-press", action::LENS), ("on-release", action::LENS), ("on-pan", action::LENS), ("gesture-axis", "x")], vec![])?;
    add_type(ctx, "tab-button", "box", "One tab. Made by the widget.",
        &[("role", "tab"), ("on-click", action::TAB), ("on-key", core_action::KEY), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "tab-title", "text", "The text of a tab. Made by the widget.", &[("pointer-events", "none"), ("white-space", "nowrap")], vec![])?;
    add_type(ctx, "tab-icon", "svg", "The icon of a tab (its page's icon), before the title. Made by the widget.",
        &[("pointer-events", "none"), ("flex-shrink", "0"), ("order", "-1"), ("display", "none")], vec![])?;
    add_type(ctx, "tab-close", "svg", "The close button of a tab. Made by the widget.",
        &[("on-click", action::TAB_CLOSE), ("role", "button"), ("label", "Close"), ("label-key", "rf.close"), ("focusable", "false"), ("cursor", "pointer"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "tab-scroll", "box", "An arrow that scrolls the tabs (classes left, right). Made by the widget.",
        &[("on-click", action::TAB_SCROLL), ("role", "none"), ("focusable", "false"), ("cursor", "pointer"), ("display", "none"), ("flex-shrink", "0"),
          ("justify-content", "center"), ("align-items", "center")], vec![])?;
    add_type(ctx, "tab-indicator", "box", "The line under the active tab. Made by the widget: its left and right follow the tab.",
        &[("position", "absolute"), ("bottom", "0"), ("left", "0"), ("pointer-events", "none"), ("role", "none")], vec![])?;
    Ok(())
}

/// Index of the page that shows.
pub fn active(ui: &Ui, tabs: NodeId) -> usize {
    number(ui, tabs, ui.context().intern("active")).max(0.0) as usize
}

/// Show page `index`. Sends no action.
pub fn set_active(ui: &mut Ui, tabs: NodeId, index: usize) -> Result<(), Error> {
    ui.set(tabs, "active", index as i64)?;
    sync(ui, &Names::new(ui)?, tabs)
}

/// The `tab` pages, in order.
pub fn pages(ui: &Ui, tabs: NodeId) -> Vec<NodeId> {
    Names::new(ui).map(|n| pages_of(ui, &n, tabs)).unwrap_or_default()
}

fn pages_of(ui: &Ui, n: &Names, tabs: NodeId) -> Vec<NodeId> {
    children(ui, tabs).iter().copied().filter(|&c| crate::tree::is(ui, c, n.pack.tab)).collect()
}

/// (strip, list, the tab buttons, the indicator) of built tabs.
fn strip_parts(ui: &Ui, tabs: NodeId) -> Result<(NodeId, NodeId, Vec<NodeId>, NodeId), Error> {
    let strip = parts::part(ui, tabs, 0)?;
    let list = parts::part(ui, strip, 1)?;
    let kids = children(ui, list);
    let (&ind, buttons) = kids.split_last().ok_or(Error::NO_NODE)?;
    Ok((strip, list, buttons.to_vec(), ind))
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, tabs: NodeId) -> Result<(), Error> {
    if !parts::built(ui, tabs, n.pack.tab_strip) {
        let strip = parts::add(ui, tabs, 0, "tab-strip", "")?;
        let left = parts::add(ui, strip, 0, "tab-scroll", "left")?;
        parts::icon(ui, left, 0, "rf-left", "")?;
        let list = parts::add(ui, strip, 1, "tab-list", "")?;
        let right = parts::add(ui, strip, 2, "tab-scroll", "right")?;
        parts::icon(ui, right, 0, "rf-right", "")?;
        parts::add(ui, list, 0, "tab-indicator", "")?;
    }
    let pages = pages_of(ui, n, tabs);
    let (_, list, mut buttons, _) = strip_parts(ui, tabs)?;
    while buttons.len() < pages.len() {
        let b = parts::add(ui, list, buttons.len(), "tab-button", "")?;
        parts::add(ui, b, 0, "tab-title", "")?;
        let close = parts::add(ui, b, 1, "tab-close", "")?;
        ui.set(close, atoms::SRC, "rf-close")?;
        parts::add(ui, b, 2, "tab-icon", "")?;
        buttons.push(b);
    }
    for b in buttons.drain(pages.len()..) {
        ui.destroy(b)?;
    }
    let active = active(ui, tabs).min(pages.len().saturating_sub(1));
    let all_close = flag(ui, tabs, n.pack.closable);
    for (i, (&b, &page)) in buttons.iter().zip(&pages).enumerate() {
        let on = i == active;
        copy_props(ui, page, parts::part(ui, b, 0)?, &[(n.title, atoms::TEXT), (n.title_key, atoms::TEXT_KEY)])?;
        show_if(ui, parts::part(ui, b, 1)?, all_close || flag(ui, page, n.pack.closable))?;
        let icon = parts::part(ui, b, 2)?;
        let src = crate::tree::string(ui, page, n.pack.icon);
        if crate::tree::string(ui, icon, atoms::SRC) != src {
            ui.set(icon, atoms::SRC, src.as_str())?;
        }
        show_if(ui, icon, !src.is_empty())?;
        class_if(ui, b, "active", on)?;
        if flag(ui, b, atoms::SELECTED) != on {
            ui.set(b, atoms::SELECTED, on)?;
        }
        show_if(ui, page, on)?;
    }
    let stop = buttons.get(active).copied();
    rove(ui, &buttons, stop)
}

impl Widgets {
    /// The tabs and the index of a tab button.
    fn tab_of(&self, ui: &Ui, button: NodeId) -> Option<(NodeId, usize)> {
        let list = parent(ui, button)?;
        let tabs = parent(ui, parent(ui, list)?)?;
        let i = children(ui, list).iter().position(|&b| b == button)?;
        Some((tabs, i))
    }

    /// Show page `i` because the user asked: sync, send `on-change`.
    pub(crate) fn show_tab(&mut self, ui: &mut Ui, tabs: NodeId, i: usize) -> Result<(), Error> {
        if active(ui, tabs) == i {
            return Ok(());
        }
        ui.set(tabs, self.n.pack.active, i as i64)?;
        sync(ui, &self.n, tabs)?;
        self.emit_change(ui, tabs);
        Ok(())
    }

    pub(crate) fn tab_click(&mut self, ui: &mut Ui, button: NodeId) -> Result<(), Error> {
        let Some((tabs, i)) = self.tab_of(ui, button) else { return Ok(()) };
        self.show_tab(ui, tabs, i)?;
        ui.focus(Some(button));
        Ok(())
    }

    /// The close button of a tab: send `on-close` with the page.
    pub(crate) fn tab_close(&mut self, ui: &mut Ui, close: NodeId) -> Result<(), Error> {
        let Some((tabs, i)) = parent(ui, close).and_then(|b| self.tab_of(ui, b)) else { return Ok(()) };
        self.close_tab(ui, tabs, i);
        Ok(())
    }

    fn close_tab(&mut self, ui: &mut Ui, tabs: NodeId, i: usize) {
        let Some(&page) = pages_of(ui, &self.n, tabs).get(i) else { return };
        if let Some(mut a) = super::action_for(ui, tabs, self.n.pack.on_close, "close") {
            a.target = page;
            self.out.push(a);
        }
    }

    /// A scroll arrow: scroll the tab list by most of its width.
    pub(crate) fn tab_scroll(&mut self, ui: &mut Ui, arrow: NodeId) -> Result<(), Error> {
        let Some(strip) = parent(ui, arrow) else { return Ok(()) };
        let list = parts::part(ui, strip, 1)?;
        let Some(w) = ui.layout(list).map(|l| l.rect.width) else { return Ok(()) };
        let dir = if ui.has_class(arrow, "left") { -1.0 } else { 1.0 };
        let (sx, sy) = ui.scroll_offset(list);
        ui.set_scroll_offset(list, sx + dir * w * SCROLL_STEP, sy);
        Ok(())
    }

    pub(crate) fn tabs_key(&mut self, ui: &mut Ui, tabs: NodeId, key: &Key) -> Result<bool, Error> {
        let (_, _, buttons, _) = strip_parts(ui, tabs)?;
        let Some(at) = ui.focused().and_then(|f| buttons.iter().position(|&b| b == f)) else { return Ok(false) };
        if let Some(step) = arrow_step(key, Some(false)) {
            if let Some(i) = step_to(ui, &buttons, Some(at), step) {
                self.show_tab(ui, tabs, i)?;
                rove_to(ui, &buttons, i)?;
            }
            return Ok(true);
        }
        let closable = flag(ui, tabs, self.n.pack.closable) || pages_of(ui, &self.n, tabs).get(at).is_some_and(|&p| flag(ui, p, self.n.pack.closable));
        if *key == Key::Delete && closable {
            self.close_tab(ui, tabs, at);
            return Ok(true);
        }
        Ok(false)
    }

    /// After a layout: move the indicator, show the scroll arrows when the
    /// tabs do not fit, and scroll a newly active tab into view.
    pub(crate) fn tabs_frame(&mut self, ui: &mut Ui, tabs: NodeId) -> Result<bool, Error> {
        let Ok((strip, list, buttons, _)) = strip_parts(ui, tabs) else { return Ok(false) };
        let i = active(ui, tabs).min(buttons.len().saturating_sub(1));
        let Some(&button) = buttons.get(i) else { return Ok(false) };
        let mut changed = match super::lens::lens_parts(ui, &self.n, list) {
            Some(p) => super::lens::place(ui, &mut self.pack.placed, &p, self.pack.lens.get(&tabs))?,
            None => false,
        };
        let (Some(l), Some(b)) = (ui.layout(list), ui.layout(button)) else { return Ok(changed) };
        let (width, content) = (l.rect.width, l.content_size.0);
        let (bx, bw) = (b.rect.x - l.rect.x, b.rect.width);
        // The room the tabs have without the arrows: the list, plus what
        // the arrows take while they show. (With the list's width alone,
        // arrows that showed once would stay after the window grew back.)
        let mut room = width;
        for k in [0, 2] {
            let arrow = parts::part(ui, strip, k)?;
            if shown(ui, arrow) {
                room += ui.layout(arrow).map_or(0.0, |a| a.rect.width);
            }
        }
        let over = content > room + 0.5;
        // a list that scrolls takes its sideways drags as scrolls: no lens drag
        let pans = crate::tree::string(ui, list, ui.context().intern("on-pan")) == action::LENS;
        if pans == over {
            ui.set(list, "on-pan", if over { "" } else { action::LENS })?;
        }
        let (sx, sy) = ui.scroll_offset(list);
        let max = (content - width).max(0.0);
        for (k, off) in [(0, sx <= 0.5), (2, sx >= max - 0.5)] {
            let arrow = parts::part(ui, strip, k)?;
            if shown(ui, arrow) != over {
                show_if(ui, arrow, over)?;
                changed = true;
            }
            class_if(ui, arrow, "off", off)?;
        }
        // a newly active tab (or a new width) scrolls the tab into view
        if self.pack.tabs_seen.get(&tabs) != Some(&(i, width)) {
            self.pack.tabs_seen.insert(tabs, (i, width));
            // (a tab wider than the list shows its start, whatever the way it came from)
            let to = if bx < sx || bw > width { bx } else if bx + bw > sx + width { bx + bw - width } else { sx };
            if to != sx {
                ui.set_scroll_offset(list, to, sy);
                changed = true;
            }
        }
        Ok(changed)
    }
}
