//! `drawer` (also called a sheet): a panel that slides in from an edge
//! of the window or of its parent.
//!
//! ```text
//! <drawer id="nav" side="left" modal title="Navigation" on-open="nav" on-close="nav">
//!   <button><text>Home</text></button>
//! </drawer>
//! ```
//!
//! A drawer is hidden until its `open` property is set. It is a dialog
//! without a title bar or buttons, and it uses the dialog machinery
//! (dialog.rs): the same open and close steps, the closing animation, the
//! backdrop, the focus scope and the stacking with dialogs.
//!
//! - `side`: `left` (the default), `right`, `top` or `bottom`.
//! - `modal`: a backdrop in the top layer covers the window, the rest of
//!   the UI is inert, Tab stays inside, and the focus goes back when it
//!   closes. A press on the backdrop closes it.
//! - Not modal, `mode="overlay"` (the default): it lies over its parent's
//!   content, at the parent's edge (put it in the root for the window's
//!   edge). `mode="push"`: it takes room in its parent's flex row (or
//!   column), so the content next to it gets narrower.
//! - Escape (while the focus is inside) closes it. So does a drag towards
//!   its edge (`swipe`, on by default; not for `push`): past half of its
//!   size, or a fling faster than `--rf-drawer-fling-speed` (px/s). The drag
//!   is a pan recognizer (`on-pan` with `gesture-axis` along its side, so
//!   a list inside it still scrolls the other way); the drawer follows the
//!   pointer and springs back with motion values, which cost no style and
//!   no layout work.
//! - `on-open` is sent with the event "open" when it opens, `on-close`
//!   with the event "close" when it closes; the payload of "close" says
//!   why: "escape", "backdrop", "swipe" or "app" (the app cleared `open`).
//! - Size it with CSS (`width` for a side drawer, `height` for a top or
//!   bottom one, `max-width`, `@media`, `@container`). The widget sets its
//!   `position` and edges while it is open (use margins to keep a gap).
//!   The default look slides it in and out with CSS animations
//!   (`drawer.open`, `drawer.closing`), which stop with reduced motion.
//!   A push drawer keeps its size while it slides: its margin at the edge
//!   it lies at moves (see [`measure_push`]), so its content keeps its
//!   layout and the content next to it moves aside.
//!
//! Parts: `drawer-handle` (a grip, shown with `handle`); the `backdrop`
//! with the class `drawer-backdrop` around a modal drawer
//! (`drawer::backdrop`, also `drawer::part(backdrop)`).
//!
//! Roles: `dialog` when modal, `complementary` when not; named by `title`.

use super::{Names, Widgets, action, parts};
use crate::tree::{add_type, flag, is, mark_part, prop, string, type_id, var_number};
use renderfi::{Action, Atom, Context, Error, Kind, MotionChannel, MotionInfo, MotionKind, NodeId, TypeId, Ui, Value, atoms};

/// Seconds the closing animation of a drawer runs before it goes. A skin
/// changes it with `--rf-drawer-close-time`.
pub const CLOSE_TIME: f64 = 0.2;

/// A fling faster than this (pixels per second, towards the edge) closes
/// the drawer however far it moved. A skin changes it with
/// `--rf-drawer-fling-speed`.
pub const FLING_SPEED: f64 = 500.0;

/// The edge a drawer comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    fn horizontal(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }

    /// -1 when closing moves towards smaller x or y, else 1.
    fn sign(self) -> f32 {
        if matches!(self, Side::Left | Side::Top) { -1.0 } else { 1.0 }
    }

    /// The motion channel that moves the drawer towards its edge.
    fn channel(self) -> MotionChannel {
        if self.horizontal() { MotionChannel::TranslateX } else { MotionChannel::TranslateY }
    }
}

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "drawer", "box", "A panel that slides in from an edge (a sheet). Shows while `open` is set; `modal` makes it a focus scope with a backdrop.",
        &[("display", "none"), ("flex-direction", "column"), ("flex-shrink", "0"), ("role", "complementary"), ("on-key", action::KEY), ("on-pan", action::DRAWER_DRAG), ("focusable", "false")],
        vec![
            prop("open", Kind::Bool, false, "The drawer shows. Setting it opens the drawer; closing it clears it."),
            prop("side", Kind::String, "left", "The edge it comes from: left, right, top or bottom."),
            prop("mode", Kind::String, "overlay", "Not modal: overlay (over the parent's content, at its edge) or push (takes room in the parent's flex row or column)."),
            prop("swipe", Kind::Bool, true, "A drag towards its edge closes it (not for push)."),
            prop("handle", Kind::Bool, false, "Show a grip (the part drawer-handle)."),
            s("title", "Its name for screen readers."),
            s("title-key", "Language key of the title."),
            s("on-open", "Action name sent with the event 'open' when it opens."),
            s("on-close", "Action name sent with the event 'close' when it closes. Its payload says why: escape, backdrop, swipe or app."),
        ])?;
    add_type(ctx, "drawer-handle", "box", "The grip of a drawer (shown with `handle`). Made by the widget.", &[("flex-shrink", "0"), ("align-self", "center"), ("role", "none")], vec![])?;
    Ok(())
}

/// Type ids and property atoms of the drawer.
#[derive(Clone, Copy)]
pub(crate) struct DrawerNames {
    pub drawer: TypeId,
    handle_part: TypeId,
    mode: Atom,
    swipe: Atom,
    handle: Atom,
    pub on_open: Atom,
}

impl DrawerNames {
    pub(crate) fn new(ui: &Ui) -> Result<DrawerNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(DrawerNames {
            drawer: type_id(ui, "drawer")?,
            handle_part: type_id(ui, "drawer-handle")?,
            mode: a("mode"),
            swipe: a("swipe"),
            handle: a("handle"),
            on_open: a("on-open"),
        })
    }
}

/// The edge `drawer` comes from.
pub fn side(ui: &Ui, drawer: NodeId) -> Side {
    match string(ui, drawer, ui.context().intern("side")).as_str() {
        "right" => Side::Right,
        "top" => Side::Top,
        "bottom" => Side::Bottom,
        _ => Side::Left,
    }
}

/// True while the drawer shows (also while it plays its closing animation: false).
pub fn is_open(ui: &Ui, drawer: NodeId) -> bool {
    flag(ui, drawer, ui.context().intern("open"))
}

pub(crate) fn is_push(ui: &Ui, d: &DrawerNames, drawer: NodeId) -> bool {
    !flag(ui, drawer, atoms::MODAL) && string(ui, drawer, d.mode) == "push"
}

/// The classes that say at which edge of its parent a push drawer lies.
const EDGES: [(Side, &str); 4] = [(Side::Left, "edge-left"), (Side::Right, "edge-right"), (Side::Top, "edge-top"), (Side::Bottom, "edge-bottom")];

/// Get a push drawer ready to slide: the class `edge-left` (`-right`,
/// `-top`, `-bottom`) names the edge of its parent it lies at, and
/// `--rf-drawer-push` is minus its size along that edge's axis.
///
/// A push drawer keeps its size while it opens and closes. Its outer
/// margin at that edge goes from `--rf-drawer-push` to 0 (the skin's
/// keyframes): it slides in from beyond the edge and the content next to
/// it moves aside. Its own subtree keeps its layout in every frame, so no
/// text wraps again. (A width that grows from 0 would lay the content out
/// again in every frame: the lines of text wrap and squash.)
///
/// The edge comes from the layout, not from `side`: in a right-to-left
/// row the first child lies at the right. True if something changed.
pub(crate) fn measure_push(ui: &mut Ui, drawer: NodeId) -> Result<bool, Error> {
    let Some(r) = ui.layout(drawer).map(|l| l.rect) else { return Ok(false) };
    let Some(p) = crate::tree::parent(ui, drawer).and_then(|p| ui.layout(p)).map(|l| l.rect) else { return Ok(false) };
    let row = side(ui, drawer).horizontal();
    // (compare the middles)
    let edge = match row {
        true if r.x + r.width / 2.0 <= p.x + p.width / 2.0 => Side::Left,
        true => Side::Right,
        false if r.y + r.height / 2.0 <= p.y + p.height / 2.0 => Side::Top,
        false => Side::Bottom,
    };
    let size = if row { r.width } else { r.height };
    let mut changed = false;
    for (e, class) in EDGES {
        let has = ui.has_class(drawer, class);
        if has != (e == edge) {
            changed = true;
            if has { ui.remove_class(drawer, class)? } else { ui.add_class(drawer, class)? }
        }
    }
    let push = format!("{}px", -size);
    if ui.css_var(drawer, "--rf-drawer-push") != Some(push.as_str()) {
        ui.set_css_var(drawer, "--rf-drawer-push", Some(&push))?;
        changed = true;
    }
    Ok(changed)
}

/// Show the grip when `handle` is set; name the drawer by its title; its
/// role follows `modal`.
pub(crate) fn sync(ui: &mut Ui, n: &Names, drawer: NodeId) -> Result<(), Error> {
    let d = &n.dialog.drawer;
    let want = flag(ui, drawer, d.handle);
    if want && !parts::built(ui, drawer, d.handle_part) {
        parts::add(ui, drawer, 0, "drawer-handle", "")?;
    }
    if parts::built(ui, drawer, d.handle_part) {
        let grip = parts::part(ui, drawer, 0)?;
        let shown = ui.get(grip, atoms::DISPLAY) != Ok(Value::Atom(atoms::NONE));
        if shown != want {
            parts::show(ui, grip, want)?;
        }
    }
    let title = ui.context().intern("title");
    let title_key = ui.context().intern("title-key");
    crate::tree::copy_props(ui, drawer, drawer, &[(title, atoms::LABEL), (title_key, atoms::LABEL_KEY)])?;
    // the swipe takes drags along its side only
    let axis = if side(ui, drawer).horizontal() { atoms::X } else { atoms::Y };
    if ui.get(drawer, atoms::GESTURE_AXIS) != Ok(Value::Atom(axis)) {
        ui.set(drawer, atoms::GESTURE_AXIS, Value::Atom(axis))?;
    }
    let role = if flag(ui, drawer, atoms::MODAL) { "dialog" } else { "complementary" };
    if ui.get(drawer, atoms::ROLE) != Ok(Value::Atom(ui.context().intern(role))) {
        ui.set(drawer, atoms::ROLE, role)?;
    }
    Ok(())
}

/// The backdrop of a modal drawer: the class `drawer-backdrop`, and a
/// part of the drawer (`drawer::part(backdrop)`).
pub(crate) fn dress_backdrop(ui: &mut Ui, backdrop: NodeId, drawer: NodeId) -> Result<(), Error> {
    ui.add_class(backdrop, "drawer-backdrop")?;
    mark_part(ui, backdrop, drawer, "backdrop", "drawer-backdrop")
}

/// Put an opening drawer at its edge: absolutely placed in its backdrop
/// (modal) or its parent (overlay). A push drawer stays in the flow.
pub(crate) fn place(ui: &mut Ui, d: &DrawerNames, drawer: NodeId, modal: bool) -> Result<(), Error> {
    if !modal && is_push(ui, d, drawer) {
        return Ok(());
    }
    ui.set(drawer, atoms::POSITION, atoms::ABSOLUTE)?;
    let zero = Value::Float(0.0);
    let (l, t, r, b) = match side(ui, drawer) {
        Side::Left => (zero.clone(), zero.clone(), Value::Null, zero),
        Side::Right => (Value::Null, zero.clone(), zero.clone(), zero),
        Side::Top => (zero.clone(), zero.clone(), zero, Value::Null),
        Side::Bottom => (zero.clone(), Value::Null, zero.clone(), zero),
    };
    for (p, v) in [(atoms::LEFT, l), (atoms::TOP, t), (atoms::RIGHT, r), (atoms::BOTTOM, b)] {
        ui.set(drawer, p, v)?;
    }
    Ok(())
}

/// Take back what [`place`] and a swipe set, when the drawer has gone.
pub(crate) fn unplace(ui: &mut Ui, drawer: NodeId) -> Result<(), Error> {
    for p in [atoms::POSITION, atoms::RIGHT, atoms::BOTTOM, atoms::TRANSFORM] {
        ui.set(drawer, p, Value::Null)?;
    }
    ui.clear_motion(drawer);
    ui.remove_class(drawer, "dragging")
}

impl Widgets {
    /// Open or close a drawer now (as setting its `open` does at the next
    /// frame): the focus moves at once and `on-open` or `on-close`
    /// ("app") is sent. An error when `drawer` is not a drawer.
    pub fn set_drawer_open(&mut self, ui: &mut Ui, drawer: NodeId, open: bool) -> Result<(), Error> {
        if !is(ui, drawer, self.n.dialog.drawer.drawer) {
            return Err(Error::InvalidArgument("set_drawer_open takes a drawer node"));
        }
        ui.set(drawer, "open", open)?;
        self.dialogs_sync(ui, &[drawer]);
        Ok(())
    }

    /// The open drawers, oldest first.
    pub fn open_drawers(&self) -> Vec<NodeId> {
        self.dialogs.iter().filter(|d| d.is_open() && d.is_drawer()).map(|d| d.node()).collect()
    }

    /// A press outside the newest modal drawer (on its backdrop) closes
    /// it. True if it did: the press is used.
    pub(crate) fn drawer_backdrop_press(&mut self, ui: &mut Ui, x: f32, y: f32) -> bool {
        let Some(d) = self.dialogs.iter().rev().find(|d| d.is_open() && d.backdrop().is_some()) else { return false };
        let drawer = d.node();
        if !d.is_drawer() || ui.modal_scope() != Some(drawer) {
            return false;
        }
        // (where it rests, not where its opening slide shows it now)
        let inside = crate::tree::resting_rect(ui, drawer).is_some_and(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);
        if inside {
            return false;
        }
        let r = self.pick(ui, drawer, "backdrop");
        debug_assert!(r.is_ok(), "drawer backdrop: {r:?}");
        true
    }

    /// A pan of a drawer: it follows the pointer towards its edge; at the
    /// end it closes (far enough, or a fling) or springs back. The moves
    /// are motion values: no style and no layout work per move.
    pub(crate) fn drawer_drag(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let names = self.n.dialog.drawer;
        let Some(drawer) = crate::tree::closest(ui, a.node, names.drawer) else { return Ok(()) };
        if !self.dialogs.iter().any(|d| d.node() == drawer && d.is_open()) {
            return Ok(());
        }
        if !flag(ui, drawer, names.swipe) || is_push(ui, &names, drawer) {
            return Ok(());
        }
        let side = side(ui, drawer);
        let (moved, speed) = if side.horizontal() { (a.dx, a.vx) } else { (a.dy, a.vy) };
        // only towards the edge
        let off = if side.sign() < 0.0 { moved.min(0.0) } else { moved.max(0.0) };
        let go = |ui: &mut Ui, kind: MotionKind, to: f32| ui.set_motion(&MotionInfo { node: drawer, channel: side.channel(), kind, to, ..Default::default() });
        match a.event {
            "pan-start" => {
                ui.add_class(drawer, "dragging")?;
                go(ui, MotionKind::Set, off)?;
            }
            "pan" => go(ui, MotionKind::Set, off)?,
            "pan-end" => {
                let size = ui.layout(drawer).map_or(0.0, |l| if side.horizontal() { l.rect.width } else { l.rect.height });
                let fling = var_number(ui, drawer, "--rf-drawer-fling-speed", FLING_SPEED);
                let far = off.abs() > size * 0.5;
                if far || (f64::from(speed * side.sign()) > fling && off.abs() > 4.0) {
                    // the closing animation starts where the drag left it:
                    // the offset becomes the drawer's transform
                    let axis = if side.horizontal() { "translateX" } else { "translateY" };
                    ui.set(drawer, atoms::TRANSFORM, format!("{axis}({off}px)"))?;
                    ui.clear_motion(drawer);
                    self.pick(ui, drawer, "swipe")?;
                } else {
                    ui.remove_class(drawer, "dragging")?;
                    go(ui, MotionKind::Spring, 0.0)?;
                }
            }
            _ => {
                ui.remove_class(drawer, "dragging")?;
                go(ui, MotionKind::Spring, 0.0)?;
            }
        }
        Ok(())
    }
}
