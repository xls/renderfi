//! The second widget pack: [`toolbar`](super::toolbar), [`tabs`](super::tabs),
//! [`accordion`](super::accordion), [`radio`](super::radio) groups and
//! `segmented`, [`progress`](super::progress) and `spinner`,
//! [`breadcrumbs`](super::breadcrumbs), [`search`](super::search) and
//! [`password`](super::password) fields.
//!
//! This file is the glue between those modules and [`Widgets`]: the type
//! ids, the action names, and one place each for parts, keys, actions and
//! the work after each layout (overflow, indicators, debounced changes).

use super::{Names, WidgetKind, Widgets, accordion, breadcrumbs, password, progress, radio, search, shared::Fit, shared::Placed, tabs, toolbar};
use crate::tree::{ancestors, inside, is, type_id};
use renderfi::{Action, Atom, Context, Error, Key, NodeId, TypeId, Ui};
use std::collections::HashMap;

/// Action names the pack puts on its nodes. All start with `widget:`.
pub(crate) mod action {
    /// A click in a toolbar that no item handled itself.
    pub const TOOLBAR: &str = "widget:toolbar";
    /// The overflow button of a toolbar.
    pub const TOOLBAR_MORE: &str = "widget:toolbar-more";
    pub const TAB: &str = "widget:tab";
    pub const TAB_CLOSE: &str = "widget:tab-close";
    pub const TAB_SCROLL: &str = "widget:tab-scroll";
    pub const ACCORDION: &str = "widget:accordion";
    /// A click on a radio or a segment.
    pub const CHOICE: &str = "widget:choice";
    /// Presses, drags and releases on a segmented control or a tab list:
    /// the lens (see `lens`).
    pub const LENS: &str = "widget:lens";
    pub const CRUMB_MORE: &str = "widget:crumb-more";
    /// A click on a search or password field outside its input.
    pub const FIELD: &str = "widget:field";
    pub const SEARCH_INPUT: &str = "widget:search-input";
    pub const SEARCH_SUBMIT: &str = "widget:search-submit";
    pub const SEARCH_CLEAR: &str = "widget:search-clear";
    pub const PASSWORD_INPUT: &str = "widget:password-input";
    pub const PASSWORD_SUBMIT: &str = "widget:password-submit";
    pub const PASSWORD_TOGGLE: &str = "widget:password-toggle";
    /// Every name above.
    pub const ALL: &[&str] = &[
        TOOLBAR, TOOLBAR_MORE, TAB, TAB_CLOSE, TAB_SCROLL, ACCORDION, CHOICE, LENS, CRUMB_MORE, FIELD, SEARCH_INPUT, SEARCH_SUBMIT, SEARCH_CLEAR, PASSWORD_INPUT,
        PASSWORD_SUBMIT, PASSWORD_TOGGLE,
    ];
}

/// The pack's widget types that take part in syncing and keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Toolbar,
    Tabs,
    Section,
    /// A radio-group or a segmented control.
    Choice,
    Radio,
    Progress,
    Spinner,
    Crumbs,
    Search,
    Password,
}

/// Register the pack's node types.
pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    toolbar::register(ctx)?;
    tabs::register(ctx)?;
    accordion::register(ctx)?;
    radio::register(ctx)?;
    progress::register(ctx)?;
    breadcrumbs::register(ctx)?;
    search::register(ctx)?;
    password::register(ctx)
}

/// Type ids and property atoms of the pack, looked up once.
#[derive(Clone, Copy)]
pub(crate) struct PackNames {
    pub input: TypeId,
    pub button: TypeId,
    pub text: TypeId,
    pub svg: TypeId,
    pub toolbar: TypeId,
    pub toolbar_separator: TypeId,
    pub toolbar_more: TypeId,
    pub tabs: TypeId,
    pub tab: TypeId,
    pub tab_strip: TypeId,
    pub accordion: TypeId,
    pub section: TypeId,
    pub section_header: TypeId,
    pub radio_group: TypeId,
    pub radio: TypeId,
    pub radio_circle: TypeId,
    pub segmented: TypeId,
    pub segment: TypeId,
    pub segmented_thumb: TypeId,
    pub progress: TypeId,
    pub progress_fill: TypeId,
    pub spinner: TypeId,
    pub breadcrumbs: TypeId,
    pub crumb: TypeId,
    pub crumb_separator: TypeId,
    pub crumb_more: TypeId,
    pub search: TypeId,
    pub search_icon: TypeId,
    pub search_input: TypeId,
    pub password: TypeId,
    pub password_input: TypeId,
    pub orientation: Atom,
    pub group: Atom,
    pub active: Atom,
    pub closable: Atom,
    pub icon: Atom,
    pub on_close: Atom,
    pub multiple: Atom,
    pub open: Atom,
    pub indeterminate: Atom,
    pub delay: Atom,
    pub revealed: Atom,
    pub yes: Atom,
    pub no: Atom,
}

impl PackNames {
    pub(crate) fn new(ui: &Ui) -> Result<PackNames, Error> {
        let ty = |name| type_id(ui, name);
        let a = |name| ui.context().intern(name);
        Ok(PackNames {
            input: ty("input")?,
            button: ty("button")?,
            text: ty("text")?,
            svg: ty("svg")?,
            toolbar: ty("toolbar")?,
            toolbar_separator: ty("toolbar-separator")?,
            toolbar_more: ty("toolbar-overflow")?,
            tabs: ty("tabs")?,
            tab: ty("tab")?,
            tab_strip: ty("tab-strip")?,
            accordion: ty("accordion")?,
            section: ty("accordion-section")?,
            section_header: ty("accordion-header")?,
            radio_group: ty("radio-group")?,
            radio: ty("radio")?,
            radio_circle: ty("radio-circle")?,
            segmented: ty("segmented")?,
            segment: ty("segment")?,
            segmented_thumb: ty("segmented-thumb")?,
            progress: ty("progress")?,
            progress_fill: ty("progress-fill")?,
            spinner: ty("spinner")?,
            breadcrumbs: ty("breadcrumbs")?,
            crumb: ty("crumb")?,
            crumb_separator: ty("crumb-separator")?,
            crumb_more: ty("crumb-more")?,
            search: ty("search-field")?,
            search_icon: ty("search-icon")?,
            search_input: ty("search-input")?,
            password: ty("password-field")?,
            password_input: ty("password-input")?,
            orientation: a("orientation"),
            group: a("group"),
            active: a("active"),
            closable: a("closable"),
            icon: a("icon"),
            on_close: a("on-close"),
            multiple: a("multiple"),
            open: a("open"),
            indeterminate: a("indeterminate"),
            delay: a("delay"),
            revealed: a("revealed"),
            yes: a("true"),
            no: a("false"),
        })
    }

    /// Which pack widget a node of type `ty` is.
    pub(crate) fn kind(&self, ty: TypeId) -> Option<Kind> {
        Some(match ty {
            t if t == self.toolbar => Kind::Toolbar,
            t if t == self.tabs => Kind::Tabs,
            t if t == self.section => Kind::Section,
            t if t == self.radio_group || t == self.segmented => Kind::Choice,
            t if t == self.radio => Kind::Radio,
            t if t == self.progress => Kind::Progress,
            t if t == self.spinner => Kind::Spinner,
            t if t == self.breadcrumbs => Kind::Crumbs,
            t if t == self.search => Kind::Search,
            t if t == self.password => Kind::Password,
            _ => return None,
        })
    }
}

/// Build the parts of a pack widget if it has none yet, then show its state.
pub(crate) fn sync(ui: &mut Ui, n: &Names, node: NodeId, kind: Kind) -> Result<(), Error> {
    match kind {
        Kind::Toolbar => toolbar::sync(ui, n, node),
        Kind::Tabs => tabs::sync(ui, n, node),
        Kind::Section => accordion::sync(ui, n, node),
        Kind::Choice => radio::sync_group(ui, n, node),
        Kind::Radio => radio::sync(ui, n, node),
        Kind::Progress => progress::sync(ui, n, node),
        Kind::Spinner => progress::sync_spinner(ui, node),
        Kind::Crumbs => breadcrumbs::sync(ui, n, node),
        Kind::Search => search::sync(ui, n, node),
        Kind::Password => password::sync(ui, n, node),
    }
}

/// What the pack keeps between frames.
#[derive(Default)]
pub(crate) struct State {
    /// Widgets with work after each layout: toolbars and breadcrumbs
    /// (overflow), tabs (indicator, scroll arrows), segmented (thumb, scrolling).
    laid_out: Vec<(NodeId, Kind)>,
    /// What does not fit, per toolbar and breadcrumbs.
    pub fits: HashMap<NodeId, Fit>,
    /// Search fields waiting to send their change: (field, when).
    pub debounce: Vec<(NodeId, f64)>,
    /// Per tabs: the active index last scrolled into view, and the width
    /// of the tab list then.
    pub tabs_seen: HashMap<NodeId, (usize, f32)>,
    /// Per segmented control that scrolls: the chosen index last scrolled
    /// into view, and the control's width then.
    pub seg_seen: HashMap<NodeId, (usize, f32)>,
    /// The tabs and segmented controls whose indicator has a place (see
    /// `shared::cover`).
    pub placed: Placed,
    /// Per segmented control and tabs: what the pointer does to its lens.
    pub lens: HashMap<NodeId, super::lens::Lens>,
    /// The focused node at the last frame.
    focus: Option<NodeId>,
    /// `Ui::paint_state` after the widgets of `laid_out` were last placed:
    /// while it is the same, nothing they follow changed.
    placed_at: Option<renderfi::PaintState>,
}

impl State {
    /// The widgets in the tree changed (from `Widgets::sync_all`).
    pub(crate) fn found(&mut self, widgets: &[(NodeId, WidgetKind)]) {
        self.laid_out = widgets
            .iter()
            .filter_map(|&(n, k)| match k {
                WidgetKind::Pack(k @ (Kind::Toolbar | Kind::Tabs | Kind::Crumbs | Kind::Choice)) => Some((n, k)),
                _ => None,
            })
            .collect();
        self.placed_at = None;
        let live: Vec<NodeId> = self.laid_out.iter().map(|w| w.0).collect();
        self.fits.retain(|n, _| live.contains(n));
        self.tabs_seen.retain(|n, _| live.contains(n));
        self.seg_seen.retain(|n, _| live.contains(n));
        self.placed.retain(|n| live.contains(&n));
        self.lens.retain(|n, _| live.contains(n));
    }

    /// When a debounced change is due.
    pub(crate) fn wake_at(&self) -> Option<f64> {
        self.debounce.iter().map(|d| d.1).reduce(f64::min)
    }
}

impl Widgets {
    /// A widget action of the pack (from [`Widgets::handle`]).
    pub(crate) fn pack_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        use action::*;
        match (&*a.name, a.event) {
            (TOOLBAR_MORE | CRUMB_MORE, "click") if self.suppress.take() == Some(a.node) => Ok(()),
            (TOOLBAR, "click") => self.toolbar_click(ui, a),
            (TOOLBAR_MORE, "click") => self.toolbar_more(ui, a.node),
            (TAB, "click") => self.tab_click(ui, a.node),
            (TAB_CLOSE, "click") => self.tab_close(ui, a.node),
            (TAB_SCROLL, "click") => self.tab_scroll(ui, a.node),
            (ACCORDION, "click") => self.accordion_toggle(ui, a.node),
            (CHOICE, "click") => self.choose_item(ui, a.node),
            (LENS, _) => self.lens_action(ui, a),
            (CRUMB_MORE, "click") => self.crumbs_more(ui, a.node),
            (FIELD, "click") => self.field_focus(ui, a.node),
            (SEARCH_INPUT, "change") => self.search_typed(ui, a.node),
            (SEARCH_SUBMIT, "submit") => self.search_submit(ui, a.node),
            (SEARCH_CLEAR, "click") => self.search_clear(ui, a.node),
            (PASSWORD_INPUT, "change") => self.password_typed(ui, a.node),
            (PASSWORD_SUBMIT, "submit") => self.password_submit(ui, a.node),
            (PASSWORD_TOGGLE, "click") => self.password_toggle(ui, a.node),
            _ => Ok(()),
        }
    }

    /// A key for a pack widget. Returns true if it used it.
    pub(crate) fn pack_key(&mut self, ui: &mut Ui, node: NodeId, kind: Kind, key: &Key) -> Result<bool, Error> {
        match kind {
            Kind::Toolbar => self.toolbar_key(ui, node, key, true),
            Kind::Tabs => self.tabs_key(ui, node, key),
            Kind::Section => self.section_key(ui, node, key),
            Kind::Choice => self.choice_key(ui, node, key),
            Kind::Crumbs => self.crumbs_key(ui, node, key),
            Kind::Password => self.password_key(ui, node, key),
            Kind::Radio | Kind::Progress | Kind::Spinner | Kind::Search => Ok(false),
        }
    }

    /// A key the widget `node` did not use: arrows move on in a toolbar
    /// around it (a select in a toolbar keeps Up/Down, Left/Right move on).
    pub(crate) fn pack_key_around(&mut self, ui: &mut Ui, node: NodeId, key: &Key) -> bool {
        let Some(bar) = ancestors(ui, node).skip(1).find(|&a| is(ui, a, self.n.pack.toolbar)) else { return false };
        self.toolbar_key(ui, bar, key, false).unwrap_or(false)
    }

    /// The actions `Ui::input` made, before they are handled: a click on
    /// an item of a toolbar makes it the toolbar's Tab stop, and presses a
    /// button of a group.
    pub(crate) fn pack_seen(&mut self, ui: &mut Ui, actions: &[Action]) {
        for a in actions.iter().filter(|a| a.event == "click") {
            let r = self.toolbar_seen(ui, a);
            debug_assert!(r.is_ok(), "toolbar click: {r:?}");
        }
    }

    /// A row of a popup list opened by a pack widget was chosen. None when
    /// the list is not the pack's (the caller does the usual).
    pub(crate) fn pack_choose(&mut self, ui: &mut Ui, owner: NodeId, src: NodeId) -> Option<Result<(), Error>> {
        is(ui, owner, self.n.pack.toolbar_more).then(|| self.toolbar_choose(ui, owner, src))
    }

    /// After each layout: overflow, indicators, scroll arrows, debounced
    /// changes, and the Tab stop following the focus. True if something changed.
    pub(crate) fn pack_frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = self.search_due(ui);
        let focus = ui.focused();
        if focus != self.pack.focus {
            let old = std::mem::replace(&mut self.pack.focus, focus);
            let r = super::field::focus_moved(ui, &self.n, old, focus);
            debug_assert!(r.is_ok(), "field focus: {r:?}");
            if let Some(f) = focus {
                let r = self.toolbar_focus(ui, f);
                debug_assert!(r.is_ok(), "toolbar focus: {r:?}");
            }
            changed = true;
        }
        // (the layout, the properties and the scrolling are what they were)
        if self.pack.placed_at == Some(ui.paint_state()) {
            // nothing moved: the indicators are at rest (later changes glide)
            self.pack.placed.rest();
            return changed;
        }
        for i in 0..self.pack.laid_out.len() {
            let (node, kind) = self.pack.laid_out[i];
            if ui.context().node(node).is_none() {
                continue;
            }
            let r = match kind {
                Kind::Toolbar => self.toolbar_frame(ui, node),
                Kind::Tabs => self.tabs_frame(ui, node),
                Kind::Crumbs => self.crumbs_frame(ui, node),
                Kind::Choice => radio::segmented_frame(ui, &self.n, &mut self.pack.placed, &mut self.pack.seg_seen, &self.pack.lens, node),
                _ => Ok(false),
            };
            debug_assert!(r.is_ok(), "{kind:?} frame: {r:?}");
            changed |= r.unwrap_or(false);
        }
        if !changed {
            self.pack.placed.rest();
        }
        self.pack.placed_at = Some(ui.paint_state());
        changed
    }
}

/// The child of `parent` that holds `node` (or is it).
pub(crate) fn child_holding(ui: &Ui, parent: NodeId, node: NodeId) -> Option<NodeId> {
    if !inside(ui, node, parent) || node == parent {
        return None;
    }
    ancestors(ui, node).find(|&a| crate::tree::parent(ui, a) == Some(parent))
}
