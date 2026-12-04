//! Toasts: short messages that slide in at a corner of the window and go
//! away by themselves.
//!
//! ```no_run
//! # use rf_widgets::{Widgets, toast::{ToastKind, ToastSpec}};
//! # fn f(ui: &mut renderfi::Ui, widgets: &mut Widgets) -> Result<(), renderfi::Error> {
//! let t = widgets.toast(ui, "Saved scene.blend", ToastKind::Success, 4.0)?;
//! widgets.toast_action(ui, t, "Undo", "edit.undo")?; // a button that sends edit.undo
//! // a toast with a title, in the pile of the mail toasts
//! widgets.show_toast(ui, &ToastSpec { title: "Mail", text: "3 new messages", group: "mail", on_event: "mail.toast", ..Default::default() })?;
//! # Ok(()) }
//! ```
//!
//! Toasts lie in a `toast-stack` (the toaster) at a corner of the window.
//! Its `placement` (`top-left`, `top-center`, `top-right`, `bottom-left`,
//! `bottom-center`, `bottom-right`) says which corner; without it the
//! CSS variable `--rf-toast-placement` says it, so a skin (or a media
//! query) picks the default; without both it is `bottom-right`. The
//! newest toast is nearest to the edge. The stack is made at the root on
//! the first toast, or the app puts a `<toast-stack>` in its markup.
//!
//! Toasts with the same group key (`ToastSpec::group`, else the title)
//! lie in one `toast-group`: a pile. The newest lies on top and the
//! others peek out below it as thin edges, with a count. A click on the
//! pile opens it into a list with a header (`Show less`, `Clear all`).
//! The close button of a closed pile clears the whole pile.
//!
//! The pointer over a toast, an open pile and a drag pause the timers.
//! The close button, Escape on a focused toast, a swipe towards the edge
//! (a pan recognizer: `on-pan` with `gesture-axis`; the toast follows
//! with motion values) and the action button close a toast. Info and
//! success toasts have the role `status` (read when the reader is idle),
//! warnings and errors `alert` (read at once). The time comes from
//! `Ui::now`, so tests use `Ui::set_time`; apps wake up at
//! [`Widgets::wake_at`].
//!
//! A toast with `on_event` sends that action with the event `click` when
//! it is clicked (or Enter is pressed on it) and `close` when it closes;
//! the payload of `close` says why: `close` (its close button), `escape`,
//! `swipe`, `timeout`, `clear` (Clear all, or the close button of a
//! pile), `action` (its action button), `limit` (too many toasts) or
//! `app` ([`Widgets::dismiss_toast`]).

use super::{Widgets, action};
use crate::tree::{add_type, children, mark_part, prop, root_rect, var_number};
use renderfi::{Action, Context, Error, Key, Kind, MotionChannel, MotionInfo, MotionKind, NodeId, Ui, Value, atoms};
use std::sync::Arc;

/// Seconds the closing animation of a toast runs before it goes.
pub const TOAST_CLOSE_TIME: f64 = 0.16;
/// At most this many toasts and piles show; a new one closes the oldest.
pub const MAX_TOASTS: usize = 5;
/// At most this many toasts lie in one pile; a new one closes its oldest.
pub const MAX_PILE: usize = 20;
/// A fling faster than this (pixels per second, towards the edge) closes
/// a toast however far it moved. A skin changes it with
/// `--rf-toast-fling-speed`.
pub const FLING_SPEED: f64 = 500.0;
/// The spring that moves toasts to new places: stiffness and damping
/// (just no swing past the goal). A skin changes them with
/// `--rf-toast-spring-stiffness` and `--rf-toast-spring-damping`.
pub const SPRING: (f64, f64) = (260.0, 33.0);
/// Seconds between the toasts of a pile that is cleared: they leave one
/// after the other, the newest first.
pub const CLEAR_STAGGER: f64 = 0.04;

/// What a toast tells: its look, icon and role.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastKind {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    /// The class of the toast node.
    pub fn class(self) -> &'static str {
        match self {
            ToastKind::Info => "info",
            ToastKind::Success => "success",
            ToastKind::Warning => "warning",
            ToastKind::Error => "error",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            ToastKind::Info => "rf-info",
            ToastKind::Success => "rf-ok",
            ToastKind::Warning => "rf-warn",
            ToastKind::Error => "rf-error",
        }
    }
}

/// The corner or edge of the window where the toasts show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastPlacement {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    #[default]
    BottomRight,
}

impl ToastPlacement {
    pub const ALL: [ToastPlacement; 6] =
        [ToastPlacement::TopLeft, ToastPlacement::TopCenter, ToastPlacement::TopRight, ToastPlacement::BottomLeft, ToastPlacement::BottomCenter, ToastPlacement::BottomRight];

    /// Its name in markup and CSS: `top-left`, `top-center`...
    pub fn name(self) -> &'static str {
        match self {
            ToastPlacement::TopLeft => "top-left",
            ToastPlacement::TopCenter => "top-center",
            ToastPlacement::TopRight => "top-right",
            ToastPlacement::BottomLeft => "bottom-left",
            ToastPlacement::BottomCenter => "bottom-center",
            ToastPlacement::BottomRight => "bottom-right",
        }
    }

    /// The placement of this name.
    pub fn parse(name: &str) -> Option<ToastPlacement> {
        ToastPlacement::ALL.into_iter().find(|p| p.name() == name.trim())
    }

    /// The class of the stack. The stack's own rules are bottom-right, so
    /// that one has none.
    fn class(self) -> Option<&'static str> {
        (self != ToastPlacement::BottomRight).then(|| self.name())
    }

    /// The way a swipe closes a toast: along x (else y), and towards
    /// smaller (-1) or larger (1) values.
    fn swipe(self) -> (bool, f32) {
        match self {
            ToastPlacement::TopLeft | ToastPlacement::BottomLeft => (true, -1.0),
            ToastPlacement::TopRight | ToastPlacement::BottomRight => (true, 1.0),
            ToastPlacement::TopCenter => (false, -1.0),
            ToastPlacement::BottomCenter => (false, 1.0),
        }
    }
}

/// What [`Widgets::show_toast`] shows. Only `text` is needed; the rest
/// has defaults (`..Default::default()`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ToastSpec<'a> {
    /// The message.
    pub text: &'a str,
    /// A bold title above the message, with a time stamp ("now", "2m
    /// ago") at its right. Empty: no title and no time stamp.
    pub title: &'a str,
    pub kind: ToastKind,
    /// Seconds until it closes by itself. 0: it stays until closed.
    pub timeout: f64,
    /// It stays until closed, whatever `timeout` says.
    pub sticky: bool,
    /// The key of its pile: toasts with the same key lie in one pile.
    /// Empty: the title is the key; no title: it lies alone.
    pub group: &'a str,
    /// The icon at the left: a registered svg (`rf-info`, an icon of the
    /// app) or a picture file (a path with a dot or a slash: the app's
    /// icon). Empty: the icon of `kind`.
    pub icon: &'a str,
    /// The text of an action button. Empty: none.
    pub action_label: &'a str,
    /// The action its action button sends (event "click").
    pub action: &'a str,
    /// The action sent with the event "click" when the toast is clicked,
    /// and "close" (the payload says why) when it closes. Empty: none.
    pub on_event: &'a str,
}

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    add_type(ctx, "toast-stack", "box", "The toaster: holds the toasts at a corner of the window. Made by the first toast, or put one in the markup.",
        &[("position", "absolute"), ("right", "0"), ("bottom", "0"), ("flex-direction", "column"), ("align-items", "flex-end"), ("role", "none")],
        vec![prop("placement", Kind::String, "", "Where the toasts show: top-left, top-center, top-right, bottom-left, bottom-center or bottom-right. Empty: the CSS variable --rf-toast-placement, else bottom-right.")])?;
    add_type(ctx, "toast-group", "box", "A pile of toasts with the same group key. Made by the widget.",
        &[("flex-direction", "column-reverse"), ("role", "group")],
        vec![prop("group", Kind::String, "", "The group key of its toasts."), prop("expanded", Kind::Bool, false, "The pile is open as a list.")])?;
    add_type(ctx, "toast-group-head", "box", "The header of an open pile: its title, Show less and Clear all. Made by the widget.",
        &[("flex-direction", "row"), ("align-items", "center"), ("role", "none")], vec![])?;
    add_type(ctx, "toast-group-title", "text", "The title of an open pile. Made by the widget.", &[("flex-grow", "1"), ("flex-shrink", "1")], vec![])?;
    add_type(ctx, "toast-less", "text", "The button that closes an open pile into a pile again. Made by the widget.",
        &[("on-click", action::TOAST_LESS), ("role", "button"), ("cursor", "pointer"), ("white-space", "nowrap"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "toast-clear", "text", "The button that closes every toast of a pile. Made by the widget.",
        &[("on-click", action::TOAST_CLEAR), ("role", "button"), ("cursor", "pointer"), ("white-space", "nowrap"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "toast-count", "text", "How many toasts a closed pile holds. Made by the widget.", &[("role", "none")], vec![])?;
    add_type(ctx, "toast", "box", "A short message made by Widgets::toast; class info, success, warning or error.",
        &[("on-hover", action::TOAST), ("on-click", action::TOAST), ("on-key", action::TOAST), ("on-pan", action::TOAST), ("gesture-axis", "x"),
          ("focusable", "true"), ("flex-direction", "row"), ("align-items", "center"), ("role", "status")], vec![])?;
    add_type(ctx, "toast-body", "box", "The title row and the message of a toast with a title. Made by the widget.",
        &[("flex-direction", "column"), ("flex-grow", "1"), ("flex-shrink", "1"), ("min-width", "0")], vec![])?;
    add_type(ctx, "toast-head", "box", "The row of the title and the time stamp. Made by the widget.", &[("flex-direction", "row"), ("align-items", "baseline")], vec![])?;
    add_type(ctx, "toast-title", "text", "The title of a toast. Made by the widget.", &[("flex-grow", "1"), ("flex-shrink", "1")], vec![])?;
    add_type(ctx, "toast-time", "text", "When a toast came: now, 2m ago. Made by the widget.", &[("flex-shrink", "0"), ("white-space", "nowrap")], vec![])?;
    add_type(ctx, "toast-text", "text", "The message of a toast. Made by the widget.", &[("flex-grow", "1"), ("flex-shrink", "1")], vec![])?;
    add_type(ctx, "toast-action", "text", "The action button of a toast (Widgets::toast_action).",
        &[("on-click", action::TOAST_ACTION), ("role", "button"), ("cursor", "pointer"), ("white-space", "nowrap"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "toast-close", "svg", "The close button of a toast. Made by the widget.",
        &[("on-click", action::TOAST_CLOSE), ("focusable", "false"), ("role", "button"), ("cursor", "pointer"), ("label-key", "rf.close"), ("label", "Close"), ("flex-shrink", "0")],
        vec![])?;
    Ok(())
}

/// One shown toast.
pub(crate) struct Toast {
    node: NodeId,
    /// Its pile.
    pile: Option<NodeId>,
    /// When it closes; None: it stays, or its timer is paused.
    until: Option<f64>,
    /// Seconds left while its timer is paused.
    left: Option<f64>,
    /// The action of its action button.
    action: Option<Arc<str>>,
    /// Its own action (events click and close).
    on_event: Option<Arc<str>>,
    /// When the closing animation ends.
    closing: Option<f64>,
    /// When it came, for its time stamp.
    born: f64,
    /// Its time stamp, and the minutes it shows.
    time: Option<(NodeId, u64)>,
}

/// A pile of toasts with the same group key.
pub(crate) struct Pile {
    node: NodeId,
    key: Arc<str>,
    expanded: bool,
}

#[derive(Default)]
pub(crate) struct Toasts {
    stack: Option<NodeId>,
    list: Vec<Toast>,
    piles: Vec<Pile>,
    /// The toast under the pointer, or dragged: the timers are paused.
    hovered: Option<NodeId>,
    dragged: Option<NodeId>,
    /// The placement the stack has now.
    placement: ToastPlacement,
    /// Where the toasts and piles were drawn before a change (a toast came
    /// or went, a pile opened or closed): the next frame moves them from
    /// there to their new places.
    flip: Option<Vec<Drawn>>,
}

/// The minutes a time stamp shows for a toast `age` seconds old.
fn minutes(age: f64) -> u64 {
    (age.max(0.0) / 60.0) as u64
}

/// Show `minutes` in a time stamp: `now`, `2m ago`, `3h ago`.
fn set_time_text(ui: &mut Ui, node: NodeId, minutes: u64) -> Result<(), Error> {
    if minutes == 0 {
        ui.set(node, atoms::TEXT_ARGS, Value::Null)?;
        return super::lang::set_text(ui, node, "rf.toast.now");
    }
    let (key, n) = if minutes < 60 { ("rf.toast.minutes", minutes) } else { ("rf.toast.hours", minutes / 60) };
    ui.set(node, atoms::TEXT_KEY, key)?;
    ui.set(node, atoms::TEXT, super::lang::english(key).replace("{n}", &n.to_string()))?;
    ui.set(node, atoms::TEXT_ARGS, format!("n={n}"))
}

/// Add or take away `class` on `node`, only when that changes it.
fn class(ui: &mut Ui, node: NodeId, class: &str, on: bool) -> Result<(), Error> {
    match (ui.has_class(node, class), on) {
        (false, true) => ui.add_class(node, class),
        (true, false) => ui.remove_class(node, class),
        _ => Ok(()),
    }
}

/// Where a toast or a pile was drawn before a change.
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    node: NodeId,
    /// Its pile, for a toast in one (it moves with the pile).
    pile: Option<NodeId>,
    /// Its top in the layout, and its motion value then (it may still be
    /// on its way from an earlier change).
    y: f32,
}

/// The top where `n` is drawn: its layout plus its own motion value.
fn drawn_top(ui: &Ui, n: NodeId) -> Option<f32> {
    Some(ui.layout(n)?.rect.y + ui.motion_value(n, MotionChannel::TranslateY).0)
}

/// After a change: each toast and pile that got a new place is drawn at
/// its old place and springs to the new one (FLIP with a motion value: no
/// style or layout work per frame). A toast that is leaving stays where it
/// was while it fades. A toast in a pile moves by what the pile does not.
/// With less motion all are at their places at once. True if one moves.
fn flip(ui: &mut Ui, before: &[Drawn], leaving: &[NodeId], stiffness: f32, damping: f32) -> bool {
    let off_of = |ui: &Ui, d: &Drawn| -> Option<f32> {
        let l = ui.layout(d.node)?;
        Some(d.y - l.rect.y)
    };
    let mut moved = false;
    for d in before {
        if ui.context().node(d.node).is_none() {
            continue;
        }
        let Some(mut off) = off_of(ui, d) else { continue };
        if let Some(p) = d.pile {
            // (the pile carries it)
            let pile_off = before.iter().find(|x| x.node == p).and_then(|x| off_of(ui, x)).unwrap_or(0.0);
            off -= pile_off;
        }
        let now = ui.motion_value(d.node, MotionChannel::TranslateY).0;
        if (off - now).abs() < 0.5 {
            continue;
        }
        let kind = if leaving.contains(&d.node) { MotionKind::Set } else { MotionKind::Spring };
        let info = MotionInfo { node: d.node, channel: MotionChannel::TranslateY, kind, to: if kind == MotionKind::Set { off } else { 0.0 }, from: Some(off), stiffness, damping, ..Default::default() };
        moved |= ui.set_motion(&info).is_ok();
    }
    moved
}

/// An icon is a picture file when its name has a dot or a slash.
fn is_file(icon: &str) -> bool {
    icon.contains(['.', '/', '\\'])
}

impl Widgets {
    /// Show a toast with `text`. It closes after `timeout` seconds (0:
    /// it stays until dismissed). Returns its node. See [`Widgets::show_toast`].
    pub fn toast(&mut self, ui: &mut Ui, text: &str, kind: ToastKind, timeout: f64) -> Result<NodeId, Error> {
        self.show_toast(ui, &ToastSpec { text, kind, timeout, ..Default::default() })
    }

    /// Show a toast. Returns its node.
    pub fn show_toast(&mut self, ui: &mut Ui, spec: &ToastSpec) -> Result<NodeId, Error> {
        let stack = self.toast_stack(ui)?;
        self.place_toasts(ui, stack)?;
        self.remember_places(ui);
        let key = if !spec.group.is_empty() { spec.group } else { spec.title };
        let pile = self.toasts.piles.iter().find(|p| !key.is_empty() && *p.key == *key && self.pile_open(p.node) > 0).map(|p| p.node);
        // room: at most MAX_TOASTS toasts and piles, MAX_PILE in a pile
        if let Some(p) = pile {
            let open: Vec<NodeId> = self.open_in(p);
            if open.len() >= MAX_PILE {
                self.close_toast(ui, open[0], "limit");
            }
        } else {
            let mut entries: Vec<(NodeId, Option<NodeId>)> = Vec::new();
            for t in self.toasts.list.iter().filter(|t| t.closing.is_none()) {
                if t.pile.is_none() || !entries.iter().any(|e| e.1 == t.pile) {
                    entries.push((t.node, t.pile));
                }
            }
            if entries.len() >= MAX_TOASTS {
                match entries[0] {
                    (_, Some(p)) => self.clear_pile(ui, p, "limit"),
                    (t, None) => {
                        self.close_toast(ui, t, "limit");
                    }
                }
            }
        }
        let pile = match pile {
            Some(p) => Some(p),
            None if !key.is_empty() => Some(self.add_pile(ui, stack, key, spec.title)?),
            None => None,
        };
        let parent = pile.unwrap_or(stack);
        let node = ui.add(None, "toast", "")?;
        // in a pile: before its header (the last child)
        let at = if pile.is_some() { children(ui, parent).len().saturating_sub(1) } else { children(ui, parent).len() };
        ui.insert_child(parent, at, node)?;
        ui.set(node, atoms::CLASS, spec.kind.class())?;
        if matches!(spec.kind, ToastKind::Warning | ToastKind::Error) {
            ui.set(node, atoms::ROLE, "alert")?;
        }
        let (axis, _) = self.toasts.placement.swipe();
        if !axis {
            ui.set(node, atoms::GESTURE_AXIS, Value::Atom(atoms::Y))?;
        }
        let icon = match spec.icon {
            "" => spec.kind.icon(),
            i => i,
        };
        let pic = ui.add(Some(node), if is_file(icon) { "image" } else { "svg" }, "")?;
        ui.set(pic, atoms::SRC, icon)?;
        ui.set(pic, atoms::CLASS, if spec.icon.is_empty() { "toast-icon" } else { "toast-icon app" })?;
        let mut time = None;
        let text_parent = if spec.title.is_empty() {
            node
        } else {
            let body = ui.add(Some(node), "toast-body", "")?;
            let head = ui.add(Some(body), "toast-head", "")?;
            let title = ui.add(Some(head), "toast-title", "")?;
            ui.set(title, atoms::TEXT, spec.title)?;
            let stamp = ui.add(Some(head), "toast-time", "")?;
            set_time_text(ui, stamp, 0)?;
            time = Some((stamp, 0));
            body
        };
        let t = ui.add(Some(text_parent), "toast-text", "")?;
        ui.set(t, atoms::TEXT, spec.text)?;
        let close = ui.add(Some(node), "toast-close", "")?;
        ui.set(close, atoms::SRC, "rf-close")?;
        crate::tree::adopt_parts(ui, node, node, &|_, _| false)?; // `toast::part(icon)`, `text`, `title`, `time`, `close`
        let now = ui.now();
        let until = (!spec.sticky && spec.timeout > 0.0).then_some(now + spec.timeout);
        let name = |s: &str| (!s.is_empty()).then(|| Arc::from(s));
        self.toasts.list.push(Toast { node, pile, until, left: None, action: None, on_event: name(spec.on_event), closing: None, born: now, time });
        if !spec.action_label.is_empty() {
            self.toast_action(ui, node, spec.action_label, spec.action)?;
        }
        if let Some(p) = pile {
            self.layout_pile(ui, p)?;
        }
        self.pause_toasts(now);
        Ok(node)
    }

    /// The toaster: the `toast-stack` that holds the toasts. The first
    /// one in the markup, else one made at the root. Set its
    /// `placement` to move the toasts ([`Widgets::set_toast_placement`]).
    pub fn toast_stack(&mut self, ui: &mut Ui) -> Result<NodeId, Error> {
        if let Some(s) = self.toasts.stack.filter(|&s| ui.context().node(s).is_some()) {
            return Ok(s);
        }
        let (root, _) = root_rect(ui).ok_or(Error::NO_NODE)?;
        let ty = crate::tree::type_id(ui, "toast-stack")?;
        let mut walk = vec![root];
        let mut found = None;
        while let Some(n) = walk.pop() {
            if crate::tree::is(ui, n, ty) {
                found = Some(n);
                break;
            }
            walk.extend(children(ui, n).iter().rev());
        }
        let stack = match found {
            Some(s) => s,
            None => ui.add(Some(root), "toast-stack", "")?,
        };
        self.toasts.stack = Some(stack);
        self.toasts.placement = ToastPlacement::BottomRight;
        Ok(stack)
    }

    /// Show the toasts at `placement` (sets the toaster's `placement`).
    /// None: the skin's choice (`--rf-toast-placement`, else bottom-right).
    pub fn set_toast_placement(&mut self, ui: &mut Ui, placement: Option<ToastPlacement>) -> Result<(), Error> {
        let stack = self.toast_stack(ui)?;
        ui.set(stack, "placement", placement.map_or("", ToastPlacement::name))?;
        self.place_toasts(ui, stack).map(|_| ())
    }

    /// Where the toasts show now.
    pub fn toast_placement(&self) -> ToastPlacement {
        self.toasts.placement
    }

    /// Give the stack the class of its placement (its `placement`, else
    /// `--rf-toast-placement`), and the toasts the axis of their swipe.
    /// True if it changed.
    fn place_toasts(&mut self, ui: &mut Ui, stack: NodeId) -> Result<bool, Error> {
        let set = crate::tree::string(ui, stack, ui.context().intern("placement"));
        let want = ToastPlacement::parse(&set)
            .or_else(|| {
                let root = ui.context().root();
                let var = ui.css_var(stack, "--rf-toast-placement").or_else(|| root.and_then(|r| ui.css_var(r, "--rf-toast-placement")));
                var.and_then(ToastPlacement::parse)
            })
            .unwrap_or_default();
        let had = self.toasts.placement;
        if want == had {
            return Ok(false);
        }
        for p in ToastPlacement::ALL {
            if let Some(c) = p.class() {
                class(ui, stack, c, p == want)?;
            }
        }
        self.toasts.placement = want;
        if want.swipe().0 != had.swipe().0 {
            let axis = if want.swipe().0 { atoms::X } else { atoms::Y };
            for t in self.toasts.list.iter().filter(|t| t.closing.is_none()) {
                ui.set(t.node, atoms::GESTURE_AXIS, Value::Atom(axis))?;
            }
        }
        Ok(true)
    }

    /// Make a pile for the group `key` at the end of the stack.
    fn add_pile(&mut self, ui: &mut Ui, stack: NodeId, key: &str, title: &str) -> Result<NodeId, Error> {
        let pile = ui.add(Some(stack), "toast-group", "")?;
        ui.set(pile, "group", key)?;
        let shown = if title.is_empty() { key } else { title };
        ui.set(pile, atoms::LABEL, shown)?;
        let count = ui.add(Some(pile), "toast-count", "")?;
        ui.set(count, atoms::TEXT, "1")?;
        let head = ui.add(Some(pile), "toast-group-head", "")?;
        let t = ui.add(Some(head), "toast-group-title", "")?;
        ui.set(t, atoms::TEXT, shown)?;
        let less = ui.add(Some(head), "toast-less", "")?;
        super::lang::set_text(ui, less, "rf.toast.show-less")?;
        let clear = ui.add(Some(head), "toast-clear", "")?;
        super::lang::set_text(ui, clear, "rf.toast.clear-all")?;
        crate::tree::adopt_parts(ui, pile, pile, &|_, _| false)?; // `toast-group::part(count)`, `group-head`, `less`, `clear`
        self.toasts.piles.push(Pile { node: pile, key: key.into(), expanded: false });
        Ok(pile)
    }

    /// The toasts of a pile that do not close, oldest first.
    fn open_in(&self, pile: NodeId) -> Vec<NodeId> {
        self.toasts.list.iter().filter(|t| t.pile == Some(pile) && t.closing.is_none()).map(|t| t.node).collect()
    }

    fn pile_open(&self, pile: NodeId) -> usize {
        self.toasts.list.iter().filter(|t| t.pile == Some(pile) && t.closing.is_none()).count()
    }

    /// A pile with more than one toast that is not open as a list.
    fn pile_stacked(&self, pile: NodeId) -> bool {
        self.toasts.piles.iter().any(|p| p.node == pile && !p.expanded) && self.pile_open(pile) > 1
    }

    /// Give a pile and its toasts the classes of their state: `stacked`
    /// (closed, more than one: the toasts below the newest are `behind`,
    /// `behind-2` and `behind-far`, and peek out below it) or `expanded`.
    /// Its count shows how many it holds.
    fn layout_pile(&mut self, ui: &mut Ui, pile: NodeId) -> Result<(), Error> {
        if ui.context().node(pile).is_none() {
            return Ok(());
        }
        let open = self.open_in(pile);
        let n = open.len();
        let Some(p) = self.toasts.piles.iter_mut().find(|p| p.node == pile) else { return Ok(()) };
        if n <= 1 {
            p.expanded = false;
        }
        let (stacked, expanded) = (!p.expanded && n > 1, p.expanded);
        class(ui, pile, "stacked", stacked)?;
        class(ui, pile, "deep", stacked && n > 2)?;
        class(ui, pile, "expanded", expanded)?;
        class(ui, pile, "closing", n == 0)?;
        if ui.get(pile, atoms::EXPANDED) != Ok(Value::Bool(expanded)) {
            ui.set(pile, atoms::EXPANDED, expanded)?;
        }
        for (i, &t) in open.iter().enumerate() {
            let below = n - 1 - i; // 0: the newest
            class(ui, t, "behind", stacked && below >= 1)?;
            class(ui, t, "behind-2", stacked && below == 2)?;
            class(ui, t, "behind-far", stacked && below > 2)?;
            // the toasts below the newest of a closed pile take no input
            let inert = stacked && below >= 1;
            if ui.get(t, atoms::INERT) != Ok(Value::Bool(inert)) {
                ui.set(t, atoms::INERT, inert)?;
            }
        }
        if let Some(&count) = children(ui, pile).first() {
            let text = n.to_string();
            if ui.get(count, atoms::TEXT).ok().as_ref().and_then(Value::as_str) != Some(text.as_str()) {
                ui.set(count, atoms::TEXT, text)?;
            }
        }
        Ok(())
    }

    /// Open a pile into a list, or close it into a pile again.
    fn set_pile_expanded(&mut self, ui: &mut Ui, pile: NodeId, expanded: bool) {
        let Some(p) = self.toasts.piles.iter_mut().find(|p| p.node == pile) else { return };
        if p.expanded == expanded {
            return;
        }
        p.expanded = expanded;
        self.remember_places(ui);
        let r = self.layout_pile(ui, pile);
        debug_assert!(r.is_ok(), "toast pile: {r:?}");
        self.pause_toasts(ui.now());
    }

    /// Open the pile of the group `key` into a list (or close it into a
    /// pile). False when there is no such pile.
    pub fn expand_toast_group(&mut self, ui: &mut Ui, key: &str, expanded: bool) -> bool {
        let Some(pile) = self.toasts.piles.iter().find(|p| *p.key == *key && self.pile_open(p.node) > 0).map(|p| p.node) else { return false };
        self.set_pile_expanded(ui, pile, expanded);
        true
    }

    /// The pile of a toast (a `toast-group` node), if it lies in one.
    pub fn toast_group_of(&self, toast: NodeId) -> Option<NodeId> {
        self.toasts.list.iter().find(|t| t.node == toast).and_then(|t| t.pile)
    }

    /// Give a toast a button with `label` that sends the action `name`
    /// (event "click") and dismisses the toast.
    pub fn toast_action(&mut self, ui: &mut Ui, toast: NodeId, label: &str, name: &str) -> Result<(), Error> {
        let t = self.toasts.list.iter_mut().find(|t| t.node == toast).ok_or(Error::NO_NODE)?;
        t.action = Some(name.into());
        let b = ui.add(None, "toast-action", "")?;
        ui.set(b, atoms::TEXT, label)?;
        // before the close button
        let at = children(ui, toast).len().saturating_sub(1);
        ui.insert_child(toast, at, b)?;
        mark_part(ui, b, toast, "toast-action", "")
    }

    /// Start closing a toast (it slides out). Its `on_event` gets "close"
    /// with the payload "app".
    pub fn dismiss_toast(&mut self, ui: &mut Ui, toast: NodeId) {
        self.close_toast(ui, toast, "app");
    }

    /// Close every toast of the group `key` (None: every toast). Their
    /// `on_event` gets "close" with the payload "clear".
    pub fn clear_toasts(&mut self, ui: &mut Ui, key: Option<&str>) {
        let all: Vec<NodeId> = match key {
            None => self.toasts.list.iter().filter(|t| t.closing.is_none()).map(|t| t.node).collect(),
            Some(k) => {
                let piles: Vec<NodeId> = self.toasts.piles.iter().filter(|p| *p.key == *k).map(|p| p.node).collect();
                self.toasts.list.iter().filter(|t| t.closing.is_none() && t.pile.is_some_and(|p| piles.contains(&p))).map(|t| t.node).collect()
            }
        };
        for t in all {
            self.close_toast(ui, t, "clear");
        }
    }

    /// Close every toast of a pile.
    /// Close every toast of a pile, the newest first, each a little after
    /// the one before.
    fn clear_pile(&mut self, ui: &mut Ui, pile: NodeId, why: &'static str) {
        for (i, t) in self.open_in(pile).into_iter().rev().enumerate() {
            self.close_toast_after(ui, t, why, i as f64 * CLEAR_STAGGER);
        }
    }

    /// Start closing a toast and tell its `on_event` why. False when it
    /// is not open.
    fn close_toast(&mut self, ui: &mut Ui, toast: NodeId, why: &'static str) -> bool {
        self.close_toast_after(ui, toast, why, 0.0)
    }

    /// [`Widgets::close_toast`], with its slide out `delay` seconds later.
    fn close_toast_after(&mut self, ui: &mut Ui, toast: NodeId, why: &'static str, delay: f64) -> bool {
        let close_time = var_number(ui, toast, "--rf-toast-close-time", TOAST_CLOSE_TIME);
        let now = ui.now();
        if !self.toasts.list.iter().any(|t| t.node == toast && t.closing.is_none()) {
            return false;
        }
        self.remember_places(ui);
        let Some(t) = self.toasts.list.iter_mut().find(|t| t.node == toast && t.closing.is_none()) else { return false };
        let delay = if close_time > 0.0 { delay } else { 0.0 };
        t.closing = Some(now + close_time + delay);
        if delay > 0.0 {
            let r = ui.set(toast, "animation-delay", format!("{}ms", (delay * 1000.0).round()));
            debug_assert!(r.is_ok(), "toast delay: {r:?}");
        }
        let (pile, on_event) = (t.pile, t.on_event.clone());
        let r = ui.add_class(toast, "closing").and_then(|_| ui.set(toast, atoms::INERT, true));
        debug_assert!(r.is_ok(), "close toast: {r:?}");
        if let Some(name) = on_event {
            self.out.push(Action { name, event: "close", node: toast, target: toast, payload: Value::from(why), ..Default::default() });
        }
        if self.toasts.hovered == Some(toast) {
            self.toasts.hovered = None;
        }
        if let Some(p) = pile {
            let r = self.layout_pile(ui, p);
            debug_assert!(r.is_ok(), "toast pile: {r:?}");
        }
        self.pause_toasts(now);
        true
    }

    /// Keep where every toast and pile is drawn now, before a change, for
    /// the slide to the new places (once per frame: the first change wins).
    fn remember_places(&mut self, ui: &Ui) {
        if self.toasts.flip.is_some() {
            return;
        }
        let mut at: Vec<Drawn> = Vec::new();
        for p in &self.toasts.piles {
            if let Some(y) = drawn_top(ui, p.node) {
                at.push(Drawn { node: p.node, pile: None, y });
            }
        }
        for t in &self.toasts.list {
            if let Some(y) = drawn_top(ui, t.node) {
                at.push(Drawn { node: t.node, pile: t.pile, y });
            }
        }
        self.toasts.flip = Some(at);
    }

    /// The toasts that show, oldest first.
    pub fn toasts(&self) -> Vec<NodeId> {
        self.toasts.list.iter().filter(|t| t.closing.is_none()).map(|t| t.node).collect()
    }

    /// Pause the timers while the pointer is over a toast or one is
    /// dragged (all of them), and the timers of an open pile; run them
    /// on otherwise.
    fn pause_toasts(&mut self, now: f64) {
        let all = self.toasts.hovered.is_some() || self.toasts.dragged.is_some();
        let open: Vec<NodeId> = self.toasts.piles.iter().filter(|p| p.expanded).map(|p| p.node).collect();
        for t in self.toasts.list.iter_mut().filter(|t| t.closing.is_none()) {
            let pause = all || t.pile.is_some_and(|p| open.contains(&p));
            if pause && let Some(until) = t.until.take() {
                t.left = Some((until - now).max(0.0));
            }
            if !pause && let Some(left) = t.left.take() {
                t.until = Some(now + left);
            }
        }
    }

    /// The pointer came to or left a toast, a click or a key on it, a
    /// drag of it, or a click on one of its buttons or a pile's buttons.
    pub(crate) fn toast_input(&mut self, ui: &mut Ui, a: &Action) {
        // the buttons of a pile's header
        if matches!(&*a.name, action::TOAST_CLEAR | action::TOAST_LESS) {
            let Some(pile) = crate::tree::ancestors(ui, a.node).find(|&n| self.toasts.piles.iter().any(|p| p.node == n)) else { return };
            if &*a.name == action::TOAST_CLEAR {
                self.clear_pile(ui, pile, "clear");
            } else {
                self.set_pile_expanded(ui, pile, false);
            }
            return;
        }
        let Some(toast) = crate::tree::ancestors(ui, a.node).find(|&n| self.toasts.list.iter().any(|t| t.node == n)) else { return };
        let now = ui.now();
        let Some(t) = self.toasts.list.iter().find(|t| t.node == toast) else { return };
        let (pile, act) = (t.pile, t.action.clone());
        let stacked = pile.is_some_and(|p| self.pile_stacked(p));
        match (&*a.name, a.event) {
            (action::TOAST, "enter") => {
                self.toasts.hovered = Some(toast);
                self.pause_toasts(now);
            }
            (action::TOAST, "leave") => {
                if self.toasts.hovered == Some(toast) {
                    self.toasts.hovered = None;
                }
                self.pause_toasts(now);
            }
            (action::TOAST, "click") => self.toast_click(ui, toast, a),
            (action::TOAST, "key") => match a.key {
                Some(Key::Escape) if stacked => self.clear_pile(ui, pile.unwrap_or(toast), "clear"),
                Some(Key::Escape) => {
                    self.close_toast(ui, toast, "escape");
                }
                Some(Key::Enter | Key::Char(' ')) => self.toast_click(ui, toast, a),
                _ => {}
            },
            (action::TOAST, "pan-start" | "pan" | "pan-end" | "pan-cancel") => {
                let r = self.toast_pan(ui, toast, a);
                debug_assert!(r.is_ok(), "toast pan: {r:?}");
            }
            (action::TOAST_ACTION, "click") => {
                if let Some(name) = act {
                    let (x, y) = (a.x, a.y);
                    self.out.push(Action { name, event: "click", node: toast, target: a.node, x, y, ..Default::default() });
                }
                self.close_toast(ui, toast, "action");
            }
            // the close button of a closed pile clears the pile
            (action::TOAST_CLOSE, "click") if stacked => self.clear_pile(ui, pile.unwrap_or(toast), "clear"),
            (action::TOAST_CLOSE, "click") => {
                self.close_toast(ui, toast, "close");
            }
            _ => {}
        }
    }

    /// A click on a toast (or Enter): a closed pile opens; else its
    /// `on_event` gets "click".
    fn toast_click(&mut self, ui: &mut Ui, toast: NodeId, a: &Action) {
        let Some(t) = self.toasts.list.iter().find(|t| t.node == toast) else { return };
        let (pile, on_event) = (t.pile, t.on_event.clone());
        if let Some(p) = pile.filter(|&p| self.pile_stacked(p)) {
            self.set_pile_expanded(ui, p, true);
            return;
        }
        if let Some(name) = on_event {
            self.out.push(Action { name, event: "click", node: toast, target: a.node, x: a.x, y: a.y, ..Default::default() });
        }
    }

    /// A pan of a toast (a closed pile moves as one): it follows the
    /// pointer towards the edge of its placement; at the end it closes
    /// (far enough, or a fling) or springs back. The moves are motion
    /// values: no style and no layout work per move.
    fn toast_pan(&mut self, ui: &mut Ui, toast: NodeId, a: &Action) -> Result<(), Error> {
        let pile = self.toast_group_of(toast).filter(|&p| self.pile_stacked(p));
        let node = pile.unwrap_or(toast);
        let (horizontal, sign) = self.toasts.placement.swipe();
        let (moved, speed) = if horizontal { (a.dx, a.vx) } else { (a.dy, a.vy) };
        // only towards the edge
        let off = if sign < 0.0 { moved.min(0.0) } else { moved.max(0.0) };
        let channel = if horizontal { MotionChannel::TranslateX } else { MotionChannel::TranslateY };
        let go = |ui: &mut Ui, kind: MotionKind, to: f32| ui.set_motion(&MotionInfo { node, channel, kind, to, ..Default::default() });
        let now = ui.now();
        match a.event {
            "pan-start" => {
                self.toasts.dragged = Some(toast);
                self.pause_toasts(now);
                ui.add_class(node, "dragging")?;
                go(ui, MotionKind::Set, off)?;
            }
            "pan" => go(ui, MotionKind::Set, off)?,
            "pan-end" => {
                self.toasts.dragged = None;
                let size = ui.layout(node).map_or(0.0, |l| if horizontal { l.rect.width } else { l.rect.height });
                let fling = var_number(ui, node, "--rf-toast-fling-speed", FLING_SPEED);
                let far = off.abs() > size * 0.4;
                if far || (f64::from(speed * sign) > fling && off.abs() > 4.0) {
                    // the closing slide starts where the drag left it: the
                    // offset becomes the node's transform
                    let axis = if horizontal { "translateX" } else { "translateY" };
                    ui.set(node, atoms::TRANSFORM, format!("{axis}({off}px)"))?;
                    ui.clear_motion(node);
                    ui.remove_class(node, "dragging")?;
                    ui.add_class(node, "swiped")?;
                    match pile {
                        Some(p) => self.clear_pile(ui, p, "swipe"),
                        None => {
                            self.close_toast(ui, toast, "swipe");
                        }
                    }
                } else {
                    ui.remove_class(node, "dragging")?;
                    go(ui, MotionKind::Spring, 0.0)?;
                }
                self.pause_toasts(now);
            }
            _ => {
                self.toasts.dragged = None;
                ui.remove_class(node, "dragging")?;
                go(ui, MotionKind::Spring, 0.0)?;
                self.pause_toasts(now);
            }
        }
        Ok(())
    }

    /// Close toasts whose time is up, remove those that finished closing
    /// (and piles that are empty), follow the placement (a media query may
    /// change it) and the time stamps. Returns true if something changed.
    pub(crate) fn toasts_frame(&mut self, ui: &mut Ui) -> bool {
        if self.toasts.list.is_empty() {
            self.toasts.flip = None;
            return false;
        }
        let now = ui.now();
        let mut changed = false;
        if let Some(stack) = self.toasts.stack.filter(|&s| ui.context().node(s).is_some()) {
            changed |= self.place_toasts(ui, stack).unwrap_or(false);
        }
        if let Some(before) = self.toasts.flip.take() {
            let leaving: Vec<NodeId> = self.toasts.list.iter().filter(|t| t.closing.is_some()).map(|t| t.node).collect();
            let at = self.toasts.stack.unwrap_or(NodeId::NULL);
            let stiffness = var_number(ui, at, "--rf-toast-spring-stiffness", SPRING.0) as f32;
            let damping = var_number(ui, at, "--rf-toast-spring-damping", SPRING.1) as f32;
            changed |= flip(ui, &before, &leaving, stiffness, damping);
        }
        let due: Vec<NodeId> = self.toasts.list.iter().filter(|t| t.closing.is_none() && t.until.is_some_and(|u| now >= u)).map(|t| t.node).collect();
        for &t in &due {
            self.close_toast(ui, t, "timeout");
        }
        // time stamps
        for t in self.toasts.list.iter_mut().filter(|t| t.closing.is_none()) {
            if let Some((stamp, shown)) = &mut t.time {
                let m = minutes(now - t.born);
                if m != *shown && ui.context().node(*stamp).is_some() {
                    *shown = m;
                    let r = set_time_text(ui, *stamp, m);
                    debug_assert!(r.is_ok(), "toast time: {r:?}");
                    changed = true;
                }
            }
        }
        let before = self.toasts.list.len();
        self.toasts.list.retain(|t| {
            let alive = ui.context().node(t.node).is_some();
            let done = t.closing.is_some_and(|c| now >= c);
            if alive && done {
                let _ = ui.destroy(t.node);
            }
            alive && !done
        });
        let list = &self.toasts.list;
        self.toasts.piles.retain(|p| {
            let alive = ui.context().node(p.node).is_some();
            let used = list.iter().any(|t| t.pile == Some(p.node));
            if alive && !used {
                let _ = ui.destroy(p.node);
            }
            alive && used
        });
        changed || !due.is_empty() || self.toasts.list.len() != before
    }

    /// When the next toast closes or ends closing, or a time stamp moves on.
    pub(crate) fn toasts_wake_at(&self) -> Option<f64> {
        let stamps = self.toasts.list.iter().filter(|t| t.closing.is_none()).filter_map(|t| t.time.map(|(_, m)| t.born + (m + 1) as f64 * 60.0));
        self.toasts.list.iter().filter_map(|t| t.closing.or(t.until)).chain(stamps).reduce(f64::min)
    }
}
