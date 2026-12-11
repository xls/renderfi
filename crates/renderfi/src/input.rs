//! Input: hit testing, hover/active/focus state, scrolling, and actions.
//!
//! The UI never calls app code directly. A click on a node with
//! `on-click="save"` returns `Action { name: "save", .. }` from [`Ui::input`];
//! the app decides what to do. This keeps input free of callbacks, the same
//! from every language, and easy to test.

use crate::scroll::{ScrollPhase, ScrollSource};
use crate::{NodeId, Ui, atoms};
use rf_core::{Atom, Value};
use rf_markup::state;
use rf_util::uri::same_mime;
use std::collections::HashMap;
use std::sync::Arc;

/// A button of a pointing device, named by what it does (the primary
/// button is the left one for a right-handed mouse).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerButton {
    #[default]
    Primary,
    /// The wheel button.
    Middle,
    /// The button of context menus (a right click).
    Secondary,
    /// Any other button, with the number the platform gives it (8 is
    /// back and 9 is forward, as on X11).
    Other(u16),
}

impl PointerButton {
    pub const BACK: PointerButton = PointerButton::Other(8);
    pub const FORWARD: PointerButton = PointerButton::Other(9);

    /// The button as a number, as the web's `MouseEvent.button` counts:
    /// 0 primary, 1 middle, 2 secondary, 3 back, 4 forward. Other
    /// buttons are 5 and up. The C API and the bindings use this number
    /// (`RfPointerButton`).
    pub fn index(self) -> u32 {
        match self {
            PointerButton::Primary => 0,
            PointerButton::Middle => 1,
            PointerButton::Secondary => 2,
            PointerButton::Other(8) => 3,
            PointerButton::Other(9) => 4,
            PointerButton::Other(n) => 5 + n as u32,
        }
    }

    /// The button of a number from [`PointerButton::index`].
    pub fn from_index(index: u32) -> PointerButton {
        match index {
            0 => PointerButton::Primary,
            1 => PointerButton::Middle,
            2 => PointerButton::Secondary,
            3 => PointerButton::BACK,
            4 => PointerButton::FORWARD,
            n => PointerButton::Other((n - 5).min(u16::MAX as u32) as u16),
        }
    }
}

/// The device of a pointer ([`Input::Pointer`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerKind {
    /// A mouse or a touchpad (also when not known).
    #[default]
    Mouse,
    /// A pen on a tablet or on the screen. It scrolls and taps like a
    /// finger, and hovers like a mouse.
    Pen,
    /// A finger on a touch screen.
    Touch,
}

/// What a pointer did ([`Input::Pointer`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerPhase {
    /// It moved (a finger only while it is down; a pen also while it hovers).
    #[default]
    Move,
    /// A button went down, or a finger or a pen touched.
    Down,
    /// The button went up, or the finger or the pen left the screen.
    Up,
    /// The system took the pointer (a gesture of the system, a palm).
    Cancel,
    /// It left the window (a pen that went out of range).
    Leave,
}

/// One event of a pointer whose device is known: a finger, a pen or the
/// mouse, with an id that tells the fingers of a multi-touch apart.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerEvent {
    pub phase: PointerPhase,
    /// Logical pixels.
    pub x: f32,
    pub y: f32,
    /// `Down` and `Up`: the button. A finger and a pen tip are
    /// [`PointerButton::Primary`]; the barrel button of a pen is
    /// [`PointerButton::Secondary`].
    pub button: PointerButton,
    pub mods: Modifiers,
    pub kind: PointerKind,
    /// Each pointer has its own id while it is down (the web's
    /// `PointerEvent.pointerId`). The mouse is 0.
    pub id: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// Insert: with Ctrl it copies, with Shift it pastes (Windows, Linux).
    Insert,
    /// A function key: `F(1)` is F1.
    F(u8),
    Other(u32),
}

/// Input events in logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: PointerButton, mods: Modifiers },
    PointerUp { x: f32, y: f32, button: PointerButton },
    PointerLeave,
    /// Scroll by exactly this much, now: positive `dy` scrolls content up
    /// (wheel towards the user). The same as `Scroll` with
    /// [`ScrollSource::Touchpad`].
    Wheel { dx: f32, dy: f32 },
    /// A scroll and what made it. Wheel notches glide to the new place,
    /// touchpads follow exactly and fling on after [`ScrollPhase::Ended`]
    /// (see the `scroll` module docs).
    Scroll { dx: f32, dy: f32, source: ScrollSource },
    /// Fingers touched or left a touchpad or touch screen, or the system's
    /// momentum scroll began or ended.
    ScrollPhase(ScrollPhase),
    Key { key: Key, pressed: bool, mods: Modifiers },
    /// Typed text. While an input method composes in the edited field,
    /// it is the commit of the composition and takes its place.
    Text(String),
    /// An input method's composition (not committed yet). In a text field
    /// it is part of the text, as on the web: the field's `text`, its
    /// `{bind}` signal and `on-change` (with [`Action::composing`]) see it
    /// at once. Each one replaces the one before; empty text takes it away.
    ImePreedit(String),
    /// The input method ends its composition and keeps it as typed text
    /// (Android's `finishComposingText`, iOS's `unmarkText`). Nothing
    /// happens without a composition.
    ImeFinish,
    /// The system put `text` into field `node`: all of the field's text
    /// now, typed by the user in the system's own field for it (iOS's
    /// hidden text fields) or filled in by the system. `selection`: its
    /// caret or selection (byte offsets). See [`Ui::autofill_input`]. As
    /// an `Input` it reaches the app's own input path (rf-app's
    /// `WindowUi::input`) like a typed key.
    Autofill { node: NodeId, text: String, selection: Option<(usize, usize)> },
    /// The clipboard's answer to a paste: plain text, HTML, or both. The
    /// same as [`Ui::paste`]. As an `Input` it reaches the app's own input
    /// path (rf-app's `WindowUi::input`) with the paste's actions (a
    /// field's `on-change`).
    Paste { text: Option<String>, html: Option<String> },
    /// A screen reader's request: press, focus, a new text or value, a
    /// selection, copy and paste... (see the `access_request` module). Its
    /// actions come as those of a click or a key do. Without the
    /// `accessibility` feature it does nothing.
    Access(crate::AccessRequest),
    /// The system took the pointer (an OS drag started, a touch was
    /// cancelled). Ends a press without a click, a text selection drag, a
    /// splitter drag, and a running `on-drag` drag (with "drag-cancel").
    PointerCancel,
    /// A drag from another app or window entered the window. `mimes` are
    /// the MIME types it offers. Nodes with `on-drop` that take one of them
    /// become drop targets as the drag moves over them (see [`Ui::drop_accept`]).
    DropEnter { x: f32, y: f32, mimes: Vec<String> },
    /// The drag moved over the window.
    DropMove { x: f32, y: f32 },
    /// The drag left the window or was cancelled.
    DropLeave,
    /// The user dropped. `data` is in format `mime` (the one the app
    /// accepted; text is `text/plain;charset=utf-8`). The "drop" action's
    /// payload is the file paths (one per line) or the text; for an image
    /// (`image/png`, any `image/*`) it is the name of a new image
    /// (`drop:1`, `drop:2`, ...) that is decoded on a worker thread, so
    /// `<image src={...}>` shows it as soon as it is ready. The app owns
    /// that image: `remove_image(name)` when it is not needed any more.
    Drop { x: f32, y: f32, mime: String, data: Vec<u8> },
    /// A pointer event with its device and id. Fingers on a touch screen
    /// and pens come this way (see the `touch` module docs); for the
    /// mouse it is the same as the plain events above.
    Pointer(PointerEvent),
    /// Two fingers on a touchpad or a touch screen pinch or turn at (x, y).
    /// `scale` is the change of the scale since the last event (multiply
    /// by it: 1.05 is 5 % bigger), `rotation` the change of the angle in
    /// degrees, clockwise. Nodes with `on-pinch` and `on-rotate` get it
    /// (see the gesture module).
    Pinch { x: f32, y: f32, scale: f32, rotation: f32, phase: crate::gesture::PinchPhase },
}

/// The MIME type of UTF-8 text. Platforms give dropped text in it.
pub(crate) const TEXT_MIME: &str = "text/plain;charset=utf-8";

/// What a drop target matched with: tells how to make the payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropKind {
    /// `files`: the file paths of a uri-list.
    Files,
    /// `uri`: the URIs of a uri-list (file URIs as paths).
    Uris,
    /// Text and other types: text if it is text, else no payload.
    Data,
}

/// A drag from outside over the window.
#[derive(Clone, Debug, Default)]
pub(crate) struct DropState {
    /// The offered MIME types.
    pub mimes: Vec<String>,
    /// The drop target: the handler node, its action, and the MIME type it takes.
    pub target: Option<(NodeId, Arc<str>, String)>,
}

/// Something the user did that the app may act on.
/// Widgets that make their own actions should use `..Default::default()`, so
/// new fields do not break them.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Action {
    /// The value of the handler property, e.g. "save" from `on-click="save"`.
    pub name: Arc<str>,
    /// "click", "press", "release", "change", "submit",
    /// "drag-start", "drag", "drag-end"... or "emit" (sent by a native widget).
    /// `on-drop` sends "drop-enter" and "drop-leave" while a drag from
    /// another app or window is over the node, and "drop" (with the
    /// file paths or the text in `payload`) when it is dropped there.
    pub event: &'static str,
    /// The node that has the handler.
    pub node: NodeId,
    /// The deepest node under the pointer (the drop target for "drag-end").
    pub target: NodeId,
    /// Pointer position (logical pixels).
    pub x: f32,
    pub y: f32,
    /// Offset from where the drag started (drag events), else 0.
    pub dx: f32,
    pub dy: f32,
    /// The pointer button of press, release and click
    /// ([`PointerButton::Secondary`] is a right click: context menus).
    /// Other actions have `Primary`.
    pub button: PointerButton,
    /// The key of a "key" action.
    pub key: Option<Key>,
    /// Modifier keys held when it happened (keys, presses, clicks and drags).
    pub mods: Modifiers,
    /// What a native widget sent with `WidgetCx::emit` ("emit" actions), else null.
    pub payload: Value,
    /// The speed of the pointer in px/s: "pan", "pan-end" (the speed when
    /// it went up, for a fling) and "swipe". Else 0.
    pub vx: f32,
    pub vy: f32,
    /// A "change" of a text field while an input method composes in it
    /// (the text holds the composition), like `isComposing` on the web.
    pub composing: bool,
}

/// A context menu is asked for, as by the web's `contextmenu` event: the
/// secondary button went down (a right click), or a finger or a pen was
/// held still on a node without `on-long-press` (a long press, in
/// [`Ui::update`]). Taken with [`Ui::take_context_menu`]: the menus of
/// rf-widgets (the edit menu of text fields, the property grid's) open
/// from it, so a long press opens them as a right click does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContextMenuRequest {
    /// The node under the pointer.
    pub node: NodeId,
    pub x: f32,
    pub y: f32,
    /// From a long press (else from the secondary button).
    pub long_press: bool,
    /// An `on-press` or `on-release` action went out for it (with
    /// [`PointerButton::Secondary`]): the app or a widget may answer it with
    /// a menu of its own.
    pub answered: bool,
}

#[derive(Default)]
pub(crate) struct InputState {
    /// Counts the input a user means (keys, text, presses; not pointer
    /// moves): see [`Ui::input_serial`].
    pub serial: u64,
    pub pointer: Option<(f32, f32)>,
    pub hovered: Option<NodeId>,
    pub pressed: Option<NodeId>,
    pub focused: Option<NodeId>,
    /// The nodes that have :hover (the hovered node and the nodes above
    /// it when it got the state) and the nodes that have :active. Kept as
    /// lists: a walk up from a node that was destroyed or moved since
    /// does not find the nodes that must lose the state.
    pub hover_chain: Vec<NodeId>,
    pub active_chain: Vec<NodeId>,
    /// The focused node and the nodes above it: they have :focus-within.
    pub focus_chain: Vec<NodeId>,
    /// The node with :focus-visible.
    pub focus_visible: Option<NodeId>,
    /// The nodes that have :focus and :focus-visible: the focused node,
    /// or the widget it is a part of (`Ui::focus_target`). Kept: the
    /// focused part may be destroyed while its widget stays.
    pub focus_states: [Option<NodeId>; 2],
    /// The focus is being moved by a pointer press (no :focus-visible).
    pub focus_by_pointer: bool,
    /// The last input the user made was a pointer press (mouse, finger,
    /// pen), not a key: focus that code gives then shows no
    /// :focus-visible, as in browsers.
    pub pointer_modality: bool,
    /// `rf_markup::state` bits per node (for :hover, :active, :focus).
    pub states: HashMap<NodeId, u32>,
    /// Scroll offset per scroll container. Past the edge (below 0 or above
    /// the largest offset) while a rubber band is pulled.
    pub scroll: HashMap<NodeId, (f32, f32)>,
    /// Glides, flings, bounces and snaps (scroll.rs).
    pub physics: crate::scroll::Physics,
    /// The field (input, textarea) being edited.
    pub edit: Option<crate::edit::EditState>,
    /// Undo history per field.
    pub history: HashMap<NodeId, crate::edit::History>,
    /// A selection of plain text (select.rs).
    pub text_sel: Option<crate::select::TextSelection>,
    /// The edit keys and what the UI asks of the clipboard (clipboard.rs).
    pub clip: crate::clipboard::ClipState,
    /// The last press on a field or on text: (node, click count, time,
    /// position), for double and triple clicks.
    pub text_clicks: Option<(NodeId, u32, f64, (f32, f32))>,
    /// A drag selection is scrolling its field: the time of the last step.
    pub autoscroll: Option<f64>,
    /// How fast a drag selection scrolls (`Ui::set_drag_scroll_speed`).
    pub drag_scroll: DragScroll,
    /// A style chosen at the caret for the next typed text: (caret, style).
    pub typing: Option<(usize, rf_text::Attrs)>,
    /// The input method's composition in the edited field (edit.rs).
    pub composing: Option<crate::edit::Composing>,
    /// The UI ended a composition itself: the input method must drop its
    /// own (see `Ui::take_ime_reset`).
    pub ime_reset: bool,
    /// The composition given to the focused native widget (it gets an
    /// empty one before a commit).
    pub native_preedit: String,
    /// The form the system fills in (autofill.rs).
    pub autofill: crate::autofill::Session,
    /// The IME area of a view that edits text its own way (a terminal),
    /// used while no field is edited: see `Ui::set_ime_area`.
    pub ime_area: Option<crate::Rect>,
    /// A splitter being dragged.
    pub split: Option<SplitDrag>,
    /// Where the primary button went down.
    pub press_pos: Option<(f32, f32)>,
    /// A running `on-drag` drag: the handler node and its action name.
    pub drag: Option<(NodeId, Arc<str>)>,
    /// The last click: (node, time, position), for double-clicks.
    pub last_click: Option<(NodeId, f64, (f32, f32))>,
    /// Actions made outside `input` (hover enter/leave), sent with the next result.
    pub pending: Vec<Action>,
    /// The context menu asked for by the last input event, or by a long
    /// press in `update` ([`Ui::take_context_menu`]).
    pub context_menu: Option<ContextMenuRequest>,
    /// The modifier keys down now (from the last key or press event, or `set_modifiers`).
    pub mods: Modifiers,
    /// The open focus scopes (`modal` nodes), oldest first, each with the
    /// node that had the focus before it opened.
    pub scopes: Vec<(NodeId, Option<NodeId>)>,
    /// The active focus scope: the last one in `scopes`.
    pub scope: Option<NodeId>,
    /// The scope that holds the pointer: the last one in `scopes` that is
    /// not only `aria-modal` (`NodeLayout::aria_modal`). Outside it, no
    /// node takes the pointer.
    pub pointer_scope: Option<NodeId>,
    /// The focus at the end of the last update: what a scope that opens
    /// gives the focus back to (the app may already have moved it inside).
    pub focus_seen: Option<NodeId>,
    /// A drag from another app or window is over the window.
    pub dnd: Option<Box<DropState>>,
    /// The last drop: MIME type and data (until the next drag enters).
    pub last_drop: Option<(String, Vec<u8>)>,
    /// The recognizers of the press (gesture.rs).
    pub gesture: Option<Box<crate::gesture::Arena>>,
    /// A pinch or turn that runs (gesture.rs).
    pub pinch: Option<crate::gesture::PinchState>,
    /// The node that has the pointer capture (gesture.rs).
    pub capture: Option<NodeId>,
    /// The last tap, for double taps.
    pub last_tap: crate::gesture::LastTap,
    /// A drag of a `draggable` node with `drag-data` (dnd.rs).
    pub drag_out: Option<Box<crate::dnd::DragOut>>,
    /// Number of dropped images so far: names them `drop:1`, `drop:2`, ...
    pub dropped_images: u64,
    /// The device of the pointer event that is handled now (touch.rs).
    pub source: PointerKind,
    /// The device of the last press: a finger or a pen scrolls what it
    /// drags and taps instead of selecting text (touch.rs).
    pub press_kind: PointerKind,
    /// The press was taken away from the pressed node (a finger's drag
    /// became a scroll): its `on-release` got "cancel", and no "release"
    /// follows.
    pub press_cancelled: bool,
    /// The fingers and the pen that are down (touch.rs).
    pub touches: crate::touch::Touches,
}

/// The speed of a drag selection's scrolling: pixels per second, and more
/// for each pixel the pointer is outside the field.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DragScroll(pub f32, pub f32);

impl Default for DragScroll {
    fn default() -> DragScroll {
        DragScroll(60.0, 10.0)
    }
}

/// Distance the pointer must move while pressed before a drag starts.
pub(crate) const DRAG_THRESHOLD: f32 = 4.0;
/// The same for a finger or a pen, which are not as steady as a mouse:
/// a press that moves less is still a tap (browsers use about as much).
pub const TOUCH_SLOP: f32 = 10.0;
/// Most time between the two clicks of a double-click (seconds).
pub(crate) const DOUBLE_CLICK_TIME: f64 = 0.4;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SplitDrag {
    /// The splitter: it holds the pointer.
    pub node: NodeId,
    target: NodeId,
    vertical: bool,
    invert: bool,
    start_pointer: f32,
    start_size: f32,
    min: f32,
    max: f32,
}

impl Ui {
    /// Feed one input event. Returns the actions it triggered.
    /// Call [`Ui::update`] (or render) at least once before, so there is a layout to hit.
    /// The UI's hooks ([`Ui::add_hook`]) see the event first and can take it.
    pub fn input(&mut self, event: Input) -> Vec<Action> {
        // fingers and pens become plain pointer events (touch.rs)
        if let Input::Pointer(e) = event {
            return self.pointer_input(e);
        }
        // (a paste goes to the hooks as a paste: `Ui::paste`)
        if self.has_hooks()
            && !matches!(event, Input::Paste { .. })
            && let Some(actions) = self.hook_input(&event)
        {
            return actions;
        }
        let mut out = self.input_event(event);
        // a composition that the event ended (the caret moved) stays as typed text (edit.rs)
        self.check_composition();
        self.sync_two_way(); // `{bind path}`: what the user changed is in the signal before the actions (signals.rs)
        self.route_component_actions(&mut out); // `@name` actions of components (component.rs)
        if self.html_preset() {
            self.rich_filter_actions(&mut out); // links in editable content are not followed (rich/)
            self.html_actions(&mut out); // links, details, dialogs and forms of the HTML preset (html_forms.rs)
        }
        self.autofill_note(&out); // a submit of the form the system fills in (autofill.rs)
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        out
    }

    fn input_event(&mut self, event: Input) -> Vec<Action> {
        rf_trace::zone!("ui.input");
        if matches!(event, Input::Key { .. } | Input::Text(_) | Input::PointerDown { .. } | Input::PointerUp { .. } | Input::Wheel { .. } | Input::Drop { .. } | Input::Pinch { .. }) {
            self.input.serial += 1;
        }
        // the modality of the last input, for :focus-visible of focus from code
        match event {
            Input::Key { .. } | Input::Text(_) => self.input.pointer_modality = false,
            Input::PointerDown { .. } => self.input.pointer_modality = true,
            _ => {}
        }
        // (asked for by this event or not at all; a long press asks in `update`)
        self.input.context_menu = None;
        // native widgets (native.rs) get captured moves, the wheel and keys first
        let mut native_after = match self.native_before(&event) {
            Ok(after) => after,
            Err(used) => return used,
        };
        let mut actions = Vec::new();
        // a node holds the pointer (a capture, a drag): its release gives the hover back
        let held = self.pointer_owner().is_some();
        // a held scroll bar (scrollbar.rs) takes the moves and the release
        let bar_held = match event {
            Input::PointerMove { x, y } => {
                self.input.pointer = Some((x, y));
                self.bar_drag(x, y)
            }
            Input::PointerUp { button: PointerButton::Primary, .. } | Input::PointerCancel => self.bar_release(),
            _ => false,
        };
        if bar_held {
            return std::mem::take(&mut self.input.pending);
        }
        if let Input::Key { mods, .. } = event {
            self.input.mods = mods;
        }
        match event {
            Input::PointerMove { x, y } => {
                self.input.pointer = Some((x, y));
                // the recognizers of the press decide first (gesture.rs)
                let panning = self.input.press_pos.is_some() && self.input.gesture.is_some() && self.gesture_move(x, y, &mut actions);
                // a mouse drag in a `scroll-drag: mouse` container (scroll.rs)
                let was = self.drag_scrolling();
                if !panning && self.drag_scroll_move(x, y) && !was {
                    // the drag took the press: nothing looks pressed
                    self.set_state_chain(None, state::ACTIVE);
                    // a finger's or a pen's press ends here, as with the
                    // web's `pointercancel` (the mouse drags only
                    // `scroll-drag: mouse` containers, and keeps its release)
                    if self.input.press_kind != PointerKind::Mouse {
                        self.press_cancel((x, y), &mut actions);
                    }
                }
                // (a pan holds the pointer: no hit test per move. Nor does a
                // drag that scrolls, a finger's above all: the content moves
                // with the pointer, and the hover stays where it is, as on
                // a phone's browser)
                let scrolling = !panning && self.drag_scrolling();
                let hit = if panning || scrolling { None } else { self.hit_test(x, y) };
                self.edit_drag(x, y);
                self.split_drag(x, y);
                // a drag inside the app (dnd.rs), else an `on-drag` drag
                if !panning && !scrolling && !self.drag_out_move(x, y, &mut actions) {
                    self.drag_move(x, y, self.captured_or(hit), &mut actions);
                }
                // (after the drags: a drag that starts with this move holds the pointer)
                if !scrolling {
                    let over = self.hover_target(hit);
                    self.set_hovered(over);
                    self.bar_hover(over, x, y);
                }
            }
            Input::PointerLeave => {
                self.input.pointer = None;
                self.set_hovered(None);
                self.bar_leave();
            }
            Input::PointerDown { x, y, button, mods } => {
                self.input.mods = mods;
                self.input.press_kind = self.input.source;
                self.input.press_cancelled = false;
                self.input.pointer = Some((x, y));
                self.input.capture = None;
                let hit = self.hit_test(x, y);
                self.dismiss_outside(hit, (x, y), &mut actions);
                self.set_hovered(hit);
                // a scroll container's bar is on top of its content: it takes the press
                let bar_took = button == PointerButton::Primary && self.bar_press(hit, x, y, mods.shift);
                if bar_took {
                    native_after = None;
                } else if button == PointerButton::Primary {
                    // (before the text selection: a drag scroll does not select)
                    self.drag_scroll_press(hit, x, y);
                    // (a press that stops a fling presses nothing)
                    let active = hit.filter(|_| !self.drag_scroll_holds());
                    self.set_state_chain(active, state::ACTIVE);
                    if let Some(a) = active {
                        // `--rf-press-x` and `--rf-press-y` for the nodes an `:active` rule styles
                        self.frame.press_point(&self.ctx, &self.input.scroll, a, x, y);
                        // (where the glow of a glass starts)
                        self.frame.last_press = Some(([x, y], self.now()));
                    }
                    self.input.pressed = hit;
                    // a finger or a pen gives the focus when it taps, not when
                    // it touches: a touch that scrolls keeps the focus (touch.rs)
                    if self.input.press_kind == PointerKind::Mouse {
                        self.press_focus(hit, x, y, mods);
                    }
                    self.split_start(hit, x, y);
                    self.input.press_pos = Some((x, y));
                    self.gesture_press(hit, x, y); // the recognizers of the press (gesture.rs)
                } else if button == PointerButton::Middle && self.input.clip.env.primary {
                    // X11 and Wayland: a middle click pastes the primary selection
                    self.paste_primary_at(hit, x, y);
                }
                if let Some(t) = hit.filter(|_| !bar_took) {
                    let before = actions.len();
                    self.bubble(t, atoms::ON_PRESS, "press", (x, y), &mut actions);
                    if let Some(a) = actions.last_mut().filter(|a| a.event == "press") {
                        a.button = button;
                    }
                    if button == PointerButton::Secondary {
                        let answered = actions.len() > before;
                        self.input.context_menu = Some(ContextMenuRequest { node: t, x, y, long_press: false, answered });
                    }
                }
            }
            Input::PointerUp { x, y, button } => {
                self.input.pointer = Some((x, y));
                let hit = self.captured_or(self.hit_test(x, y));
                // (a press that a scroll took got "cancel": no "release")
                let cancelled = button == PointerButton::Primary && std::mem::take(&mut self.input.press_cancelled);
                if let Some(t) = hit.filter(|_| !cancelled) {
                    self.bubble(t, atoms::ON_RELEASE, "release", (x, y), &mut actions);
                    if let Some(a) = actions.last_mut().filter(|a| a.event == "release") {
                        a.button = button;
                    }
                }
                if button == PointerButton::Primary {
                    self.edit_pointer_up();
                    self.input.split = None;
                    let pressed = self.input.pressed.take();
                    self.set_state_chain(None, state::ACTIVE);
                    let start = self.input.press_pos.take();
                    // a drag scroll flings on and is not a click
                    let scrolled = self.drag_scroll_release(true);
                    // (nor a tap: the press may have stopped a fling with no move)
                    if scrolled && let Some(a) = self.input.gesture.as_mut() {
                        a.still = false;
                    }
                    // a pan or a long press is not a click either (gesture.rs)
                    let gestured = self.gesture_release(x, y, hit, &mut actions);
                    self.input.capture = None;
                    // a tap of a finger or a pen gives the focus now, and puts the caret
                    let tapped = !scrolled && !gestured && self.input.drag.is_none() && self.input.drag_out.is_none();
                    if tapped && self.input.press_kind != PointerKind::Mouse && start.is_some() {
                        self.press_focus(hit, x, y, self.input.mods);
                        self.edit_pointer_up();
                    }
                    if self.drag_out_release(x, y, &mut actions) {
                        // a drag inside the app dropped (dnd.rs): not a click
                    } else if let Some((node, name)) = self.input.drag.take() {
                        self.set_state_chain_single(Some(node), None, state::DRAGGING);
                        // a drag ends instead of clicking
                        let (dx, dy) = start.map_or((0.0, 0.0), |(sx, sy)| (x - sx, y - sy));
                        actions.push(Action { name, event: "drag-end", node, target: hit.unwrap_or(node), x, y, dx, dy, button: crate::PointerButton::Primary, key: None, mods: self.input.mods, payload: Value::Null, ..Default::default() });
                    } else if !scrolled
                        && !gestured
                        && let (Some(p), Some(t)) = (pressed, hit)
                        && self.ctx.tree().is_ancestor(p, t)
                    {
                        // a click: released over the pressed node or one of its children
                        self.bubble(p, atoms::ON_CLICK, "click", (x, y), &mut actions);
                        if self.html_preset() {
                            self.html_label_click(t, &mut actions); // a label works its control (html_forms.rs)
                        }
                        let now = self.now();
                        let double = self.input.last_click.is_some_and(|(n, at, (lx, ly))| {
                            n == p && now - at <= DOUBLE_CLICK_TIME && (x - lx).hypot(y - ly) <= DRAG_THRESHOLD
                        });
                        if double {
                            self.bubble(p, atoms::ON_DOUBLE_CLICK, "double-click", (x, y), &mut actions);
                            self.input.last_click = None;
                        } else {
                            self.input.last_click = Some((p, now, (x, y)));
                        }
                    }
                }
            }
            Input::Wheel { dx, dy } => self.scroll_input(dx, dy, ScrollSource::Touchpad),
            Input::Scroll { dx, dy, source } => self.scroll_input(dx, dy, source),
            Input::ScrollPhase(phase) => self.scroll_phase(phase),
            Input::Key { key: Key::Escape, pressed: true, .. } if self.input.drag_out.is_some() => {
                // Escape cancels a drag inside the app (dnd.rs)
                self.drag_out_cancel(&mut actions);
                self.input.press_pos = None;
            }
            Input::Key { key: Key::Escape, pressed: true, .. } if self.gesture_panning() => {
                // Escape cancels a running pan (gesture.rs)
                self.gesture_cancel(&mut actions);
                self.input.press_pos = None;
            }
            Input::Key { key: Key::Escape, pressed: true, .. } if self.input.drag.is_some() => {
                // Escape cancels a running drag
                let (node, name) = self.input.drag.take().unwrap();
                self.set_state_chain_single(Some(node), None, state::DRAGGING);
                let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
                self.input.press_pos = None;
                actions.push(Action { name, event: "drag-cancel", node, target: node, x, y, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: None, mods: self.input.mods, payload: Value::Null, ..Default::default() });
            }
            Input::Key { key: Key::Escape, pressed: true, .. } if self.input.edit.is_none() && self.dismiss_last(&mut actions) => {}
            // a textarea with tab-inserts types the tab
            // editable content (rich/) takes the keys while it has the focus
            Input::Key { key, pressed: true, mods } if self.input.edit.is_none() && self.rich_focused().is_some() => actions.extend(self.rich_key(&key, mods)),
            Input::Key { key: Key::Tab, pressed: true, mods } if !mods.shift && !mods.ctrl && self.tab_inserts() => actions.extend(self.edit_key(&Key::Tab, mods)),
            Input::Key { key: Key::Tab, pressed: true, mods } => self.focus_step(!mods.shift),
            Input::Key { key, pressed: true, mods } if self.input.edit.is_some() => actions.extend(self.edit_key(&key, mods)),
            // copy selected plain text (fields and native widgets copy their own)
            Input::Key { key, pressed: true, mods }
                if self.input.clip.env.clipboard && self.edit_command_of(&key, mods) == Some(crate::EditCommand::Copy) && !self.frame.selected.is_empty() =>
            {
                self.copy_plain_text();
            }
            // the HTML preset: Enter clicks a focused button or link, Space a button (html_forms.rs)
            Input::Key { key, pressed: true, mods } if self.html_preset() && self.html_activates(&key, mods).is_some() => {
                if let Some(f) = self.html_activates(&key, mods) {
                    actions.extend(self.activate(f));
                }
            }
            Input::Key { key, pressed: true, mods } => {
                // keys never reach inert nodes; with no focus they go to the focus scope
                let from = self.input.focused.filter(|&f| self.takes_input(f)).or(self.input.scope);
                let handler = from.and_then(|f| self.find_handler(f, atoms::ON_KEY));
                // scroll keys move the nearest scroll container, unless a key
                // handler is nearer (a tree view, a list that moves a selection);
                // Space on something clickable is not a scroll
                let nearer = |h: NodeId, s: NodeId| h == s || !self.ctx.tree().is_ancestor(h, s);
                if let Some(f) = from.or(self.input.hovered.filter(|&h| self.in_scope(h))).or(self.ctx.root())
                    && let Some(s) = self.nearest_scroller(f)
                    && handler.as_ref().is_none_or(|(h, _)| !nearer(*h, s))
                    && (key != Key::Char(' ') || self.find_handler(f, atoms::ON_CLICK).is_none_or(|(h, _)| !nearer(h, s)))
                {
                    self.scroll_key(s, &key, mods);
                }
                if let (Some(f), Some((node, name))) = (from, handler) {
                    let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
                    actions.push(Action { name, event: "key", node, target: f, x, y, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: Some(key), mods, payload: Value::Null, ..Default::default() });
                }
            }
            Input::Key { .. } => {}
            // (edit.rs: the composition of a field is part of its text)
            Input::Text(t) => actions.extend(self.ime_text(&t)),
            Input::ImePreedit(t) => actions.extend(self.set_preedit(t)),
            Input::ImeFinish => actions.extend(self.finish_composition()),
            // (autofill.rs)
            Input::Autofill { node, text, selection } => actions.extend(self.autofill_edit(node, &text, selection)),
            // (clipboard.rs; the hooks see it there, as a paste)
            Input::Paste { text: None, html: None } => {}
            Input::Paste { text, html } => actions.extend(self.paste(text.as_deref(), html.as_deref())),
            // (access_request.rs; without the `accessibility` feature there
            // is no tree a screen reader could name a node from)
            Input::Access(request) => {
                if cfg!(feature = "accessibility") {
                    actions.extend(self.access_request(request));
                }
            }
            Input::PointerCancel => self.pointer_cancel(&mut actions),
            Input::DropEnter { x, y, mimes } => {
                self.input.last_drop = None;
                self.input.dnd = Some(Box::new(DropState { mimes, target: None }));
                self.drop_update(x, y, &mut actions);
            }
            Input::DropMove { x, y } => self.drop_update(x, y, &mut actions),
            Input::DropLeave => {
                let old = self.drop_target();
                self.drop_retarget(None, None, (0.0, 0.0), &mut actions);
                self.native_dropping(old, None, (0.0, 0.0), None);
                self.input.dnd = None;
            }
            Input::Drop { x, y, mime, data } => self.drop(x, y, mime, data, &mut actions),
            Input::Pinch { x, y, scale, rotation, phase } => self.pinch_input(x, y, scale, rotation, phase, &mut actions),
            // (`input` turned it into plain events)
            Input::Pointer(_) => {}
        }
        if let Some(e) = native_after {
            self.native_after(e); // native widgets (native.rs): pointer events
        }
        // the node that held the pointer let it go (a release, Escape):
        // the node under the pointer gets the hover at once
        if held
            && self.pointer_owner().is_none()
            && let Some((x, y)) = self.input.pointer
        {
            let hit = self.hit_test(x, y);
            self.set_hovered(hit);
            self.bar_hover(hit, x, y);
        }
        let mut out = std::mem::take(&mut self.input.pending);
        out.extend(actions);
        out
    }

    /// The deepest node under (x, y) that takes pointer input. Inert nodes
    /// and, while a `modal` focus scope is open, everything outside it take
    /// none. (A scope made by `aria-modal` alone holds only the keyboard
    /// focus: the pointer still reaches the nodes outside it, as in a
    /// browser.)
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        self.frame.hit_test(&self.ctx, &self.input.scroll, x, y).filter(|&h| self.in_pointer_scope(h))
    }

    /// Like `hit_test`, but walks up from nodes that ignore the pointer, so
    /// scrolling still works over `pointer-events: none` content.
    pub(crate) fn hit_test_any(&self, x: f32, y: f32) -> Option<NodeId> {
        self.hit_test(x, y).or_else(|| self.input.pointer_scope.or(self.ctx.root()))
    }

    // ---- focus scopes -------------------------------------------------------

    /// The active focus scope: the last showing `modal` node in tree order.
    /// Everything outside it is inert. Updated by [`Ui::update`].
    pub fn modal_scope(&self) -> Option<NodeId> {
        self.input.scope
    }

    /// True if `node` is in the top layer (`top-layer`; as of the last
    /// update): drawn above everything, placed against the window.
    pub fn in_top_layer(&self, node: NodeId) -> bool {
        self.frame.in_top_layer(node)
    }

    /// True if `node` is inside the active focus scope (or there is none).
    pub fn in_scope(&self, node: NodeId) -> bool {
        self.input.scope.is_none_or(|s| self.ctx.tree().is_ancestor(s, node))
    }

    /// True if `node` is inside the scope that holds the pointer (or there
    /// is none): see [`Ui::hit_test`].
    pub(crate) fn in_pointer_scope(&self, node: NodeId) -> bool {
        self.input.pointer_scope.is_none_or(|s| self.ctx.tree().is_ancestor(s, node))
    }

    /// True if `node` is `inert` or below an inert node (last update).
    pub fn is_inert(&self, node: NodeId) -> bool {
        self.frame.layout(node).is_some_and(|l| l.inert)
    }

    /// The node is alive, not inert and inside the active focus scope.
    fn takes_input(&self, node: NodeId) -> bool {
        self.ctx.node(node).is_some() && !self.is_inert(node) && self.in_scope(node)
    }

    /// The node and all its ancestors are laid out and not `display: none`.
    fn shows(&self, node: NodeId) -> bool {
        self.chain(Some(node)).into_iter().all(|n| self.frame.layout(n).is_some_and(|l| l.style.layout.display != rf_layout::Display::None))
    }

    /// After styling: open and close focus scopes. A scope that opens takes
    /// the focus (unless it has it already); a scope that closes gives the
    /// focus back to the node that had it before. True when the focus
    /// moved.
    pub(crate) fn sync_scopes(&mut self) -> bool {
        let showing: Vec<NodeId> = self.frame.modals.iter().copied().filter(|&m| !self.is_inert(m) && self.shows(m)).collect();
        let before = self.input.scope;
        let mut back = None;
        let mut scopes = std::mem::take(&mut self.input.scopes);
        scopes.retain(|&(s, saved)| {
            let keep = showing.contains(&s);
            if !keep && Some(s) == before {
                back = Some((s, saved));
            }
            keep
        });
        for &m in &showing {
            if !scopes.iter().any(|&(s, _)| s == m) {
                scopes.push((m, self.input.focus_seen));
            }
        }
        // the active scope is the last in tree order (painted on top)
        let top = showing.last().copied();
        if let Some(t) = top
            && let Some(i) = scopes.iter().position(|&(s, _)| s == t)
        {
            let e = scopes.remove(i);
            scopes.push(e);
        }
        self.input.scopes = scopes;
        self.input.scope = top;
        // (a scope made by `aria-modal` alone does not hold the pointer)
        self.input.pointer_scope = showing.iter().rev().copied().find(|&m| self.frame.layout(m).is_none_or(|l| !l.aria_modal));
        if top == before {
            return false;
        }
        // keep a focus the app (or a new scope) has given already
        let in_closed = |f: NodeId| back.is_some_and(|(s, _)| self.ctx.tree().is_ancestor(s, f));
        if self.input.focused.is_some_and(|f| self.takes_input(f) && !in_closed(f)) {
            return false;
        }
        // give the focus back, else to the scope's own choice
        let saved = back.and_then(|b| b.1).filter(|&n| self.ctx.node(n).is_some() && self.is_focusable(n));
        let target = saved.or_else(|| top.and_then(|t| self.scope_focus(t)));
        if target != self.input.focused {
            self.focus(target);
            return true;
        }
        false
    }

    /// The node a scope that opens gives the focus: the first node with
    /// `autofocus`, else the scope or a child of it with `tabindex="-1"`
    /// (the panel of a dialog: it can have the focus from code, Tab does
    /// not stop at it), else the first focusable node.
    fn scope_focus(&self, scope: NodeId) -> Option<NodeId> {
        let order = self.focus_order(None);
        let auto = self.ctx.intern("autofocus");
        if let Some(&n) = order.iter().find(|&&n| self.ctx.get_set(n, auto).is_some()) {
            return Some(n);
        }
        let tab = self.ctx.intern("tabindex");
        let minus = |n: NodeId| matches!(self.ctx.get_set(n, tab), Some(Value::String(s)) if s.trim() == "-1");
        let kids = self.ctx.node(scope).map(|n| n.children.clone()).unwrap_or_default();
        std::iter::once(scope).chain(kids).find(|&n| minus(n) && self.shows(n) && !self.is_inert(n)).or_else(|| order.first().copied())
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.input.hovered
    }

    /// The context menu the last input event asked for (a right click), or
    /// a long press since (it fires in `update`), taken once. A right click
    /// that is not taken goes with the next input event. See
    /// [`ContextMenuRequest`].
    pub fn take_context_menu(&mut self) -> Option<ContextMenuRequest> {
        self.input.context_menu.take()
    }

    /// The context menu asked for, without taking it ([`Ui::take_context_menu`]).
    pub fn context_menu(&self) -> Option<ContextMenuRequest> {
        self.input.context_menu
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.input.focused
    }

    /// The mouse cursor for the hovered node (`cursor` property, inherited).
    /// `auto` (the default) is the text cursor over a text field and over
    /// text the user can select, else the arrow, as in browsers.
    pub fn cursor(&self) -> Atom {
        // the arrow over a scroll container's bar (scrollbar.rs)
        if self.bar_active() {
            return atoms::DEFAULT;
        }
        // a hand that holds the content of a `scroll-drag: mouse` container (scroll.rs)
        if self.drag_scrolling() {
            return atoms::GRABBING;
        }
        // a native widget (native.rs) may choose the cursor by position
        if let Some(c) = self.native_cursor() {
            return c;
        }
        // a disabled node shows its own cursor (`cursor: not-allowed`),
        // unless a node holds the pointer: then its cursor stays
        if let Some(c) = self.input.pointer.filter(|_| self.pointer_owner().is_none()).and_then(|(x, y)| self.frame.disabled_cursor_at(&self.ctx, &self.input.scroll, x, y)) {
            return c;
        }
        let Some((n, c)) = self.input.hovered.and_then(|n| Some((n, self.frame.layout(n)?.cursor))) else { return atoms::DEFAULT };
        match c {
            // (a native widget that is selected as a whole keeps the arrow, like an image)
            atoms::AUTO if self.is_input(n) || self.rich_host_of(n).is_some() || (self.text_selectable(n) && !self.native_selects_whole(n)) => atoms::TEXT,
            atoms::AUTO => atoms::DEFAULT,
            c => c,
        }
    }

    /// Goes up by one for each input a user means: keys, typed text,
    /// presses, the wheel, drops, `insert_text` (not pointer moves). Screen reader bridges
    /// use it to send the tree at once after input.
    pub fn input_serial(&self) -> u64 {
        self.input.serial
    }

    /// Scroll offset of a scroll container.
    pub fn scroll_offset(&self, node: NodeId) -> (f32, f32) {
        self.input.scroll.get(&node).copied().unwrap_or((0.0, 0.0))
    }

    /// Grows whenever the scroll offset of a scroll container changes:
    /// the document's scroller and every other one, by the user (a wheel,
    /// a finger, a fling, the keys) or by code (`set_scroll_offset`,
    /// `scroll_into_view`, a scroll anchored after a layout). A layout that
    /// moves no offset does not change it. Next to
    /// `Context::structure_version` and `Context::paint_version`: code
    /// that depends on where the content is (a sticky header made by the
    /// app, a lazy list) compares one number per frame.
    pub fn scroll_version(&self) -> u64 {
        self.frame.scroll_version
    }

    /// Set a scroll offset (clamped to the content).
    pub fn set_scroll_offset(&mut self, node: NodeId, x: f32, y: f32) {
        let (mx, my) = self.frame.max_scroll(node);
        let v = (x.clamp(0.0, mx), y.clamp(0.0, my));
        if self.input.scroll.insert(node, v) != Some(v) {
            // (virtual lists check their window after every update)
            self.frame.scrolled(&self.ctx, node);
        }
    }

    /// The nearest scroll container (`overflow: scroll` or `auto`) at or
    /// above `node`, after the last update. `None`: nothing around it
    /// scrolls.
    pub fn scroll_container(&self, node: NodeId) -> Option<NodeId> {
        self.nearest_scroller(node)
    }

    /// The nearest scroll container at or above `node`.
    fn nearest_scroller(&self, node: NodeId) -> Option<NodeId> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.frame.layout(n).is_some_and(|l| l.style.layout.overflow == rf_layout::Overflow::Scroll) {
                return Some(n);
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        None
    }

    pub(crate) fn set_hovered(&mut self, hit: Option<NodeId>) {
        if hit != self.input.hovered {
            self.hover_to(hit);
        }
    }

    /// Give :hover to `hit` and the nodes above it, and take it from the
    /// nodes that had it.
    fn hover_to(&mut self, hit: Option<NodeId>) {
        let new = self.chain(hit);
        // on-hover: leave for nodes the pointer left, enter for nodes it entered
        let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
        let old = self.input.hover_chain.clone();
        for (nodes, other, event) in [(&old, &new, "leave"), (&new, &old, "enter")] {
            for &n in nodes.iter().filter(|n| !other.contains(n)) {
                if let Some(name) = self.handler_of(n, atoms::ON_HOVER) {
                    // (the action waits for `take_actions`: for a node of a sandboxed document the policy decides now)
                    let doc = self.document_for(n);
                    self.queue_action_of(doc, Action { name, event, node: n, target: hit.unwrap_or(n), x, y, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: None, mods: Modifiers::default(), payload: Value::Null, ..Default::default() });
                }
            }
        }
        self.set_state_chain(hit, state::HOVER);
        self.input.hovered = hit;
    }

    /// The tree changed (a node was destroyed, taken out or moved): take
    /// :hover and :active from nodes that are no longer at or above the
    /// hovered or pressed node. When that node is gone, the nearest node
    /// above it that is left takes its place until the pointer moves.
    pub(crate) fn sync_pointer_states(&mut self) {
        if !self.is_chain(&self.input.hover_chain) {
            let hit = self.input.hover_chain.iter().copied().find(|&n| self.ctx.node(n).is_some());
            self.hover_to(hit);
        }
        if !self.is_chain(&self.input.active_chain) {
            let top = self.input.active_chain.iter().copied().find(|&n| self.ctx.node(n).is_some());
            self.set_state_chain(top, state::ACTIVE);
        }
    }

    /// Is `chain` still a node and the nodes above it, in order?
    fn is_chain(&self, chain: &[NodeId]) -> bool {
        let mut cur = chain.first().copied();
        for &n in chain {
            if cur != Some(n) {
                return false;
            }
            let Some(node) = self.ctx.node(n) else { return false };
            cur = node.parent;
        }
        cur.is_none()
    }

    /// Tell the UI which modifier keys are down. Key and press events do this
    /// already; call it when the platform reports a lone modifier key (like
    /// Shift alone), so a running drag sees it in `Action::mods`.
    pub fn set_modifiers(&mut self, mods: Modifiers) {
        self.input.mods = mods;
    }

    /// The modifier keys down now (from the last key or press event, or
    /// [`Ui::set_modifiers`]). Wheel events carry none: read them here.
    pub fn modifiers(&self) -> Modifiers {
        self.input.mods
    }

    /// Where the pointer is (logical px), if over the window.
    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.input.pointer
    }

    /// Tell the UI where the pointer is without a move event: no handler,
    /// hover state or gesture sees it. For a tool that takes the app's
    /// pointer moves (the layout editor, a pick) while the wheel stays the
    /// app's: the wheel then scrolls what is under the pointer now.
    pub fn note_pointer(&mut self, at: Option<(f32, f32)>) {
        self.input.pointer = at;
    }

    /// Give `node` the keyboard focus (None clears it). An input starts
    /// editing with its whole text selected, a textarea with the caret at
    /// its start.
    pub fn focus(&mut self, node: Option<NodeId>) {
        self.set_focus(node);
        match node.filter(|&n| self.is_input(n)) {
            Some(n) => self.start_edit(n),
            None => self.stop_edit(),
        }
    }

    /// Click `node` without a pointer, as screen readers and automation
    /// do: it gets the focus (when it can take it) and its `on-click`
    /// action (or the nearest one above it) is returned, as a real click
    /// would give it.
    pub fn activate(&mut self, node: NodeId) -> Vec<Action> {
        // the action says where the node is on screen, like a real click
        let Some(r) = self.frame.layout(node).map(|l| l.rect) else { return Vec::new() };
        let center = rf_render::map_point(&self.frame.node_to_screen(&self.ctx, &self.input.scroll, node), r.x + r.width / 2.0, r.y + r.height / 2.0);
        if let Some(f) = self.focus_for_press(node) {
            self.focus(Some(f));
        }
        let mut out = std::mem::take(&mut self.input.pending);
        self.bubble(node, atoms::ON_CLICK, "click", center, &mut out);
        if self.html_preset() {
            self.html_actions(&mut out); // (html_forms.rs)
        }
        self.autofill_note(&out); // (autofill.rs)
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        out
    }

    fn set_focus(&mut self, node: Option<NodeId>) {
        let old = self.input.focused;
        if node != old {
            self.input.native_preedit.clear();
        }
        let target = node.map(|n| self.focus_target(n));
        let before = std::mem::replace(&mut self.input.focus_states[0], target);
        let mut changed = self.update_bits(before.into_iter().collect(), target.into_iter().collect(), state::FOCUS);
        // :focus-visible (as browsers do): the node takes text; or the focus
        // came from the keyboard; or it came from code and the last input
        // was a key (or the old focus showed its ring). A press never shows it
        // (but on a text field).
        let input = self.ctx.registry().find(atoms::INPUT);
        let takes_text = |n: NodeId| matches!((self.ctx.node(n), input), (Some(x), Some(t)) if self.ctx.registry().is_a(x.ty, t)) || self.is_contenteditable(n);
        // (focus given again to the focused node, as a widget does after a
        // click, keeps how it shows)
        let visible = if node.is_some() && node == old {
            self.input.focus_visible
        } else {
            let by_code = !self.input.pointer_modality || self.input.focus_visible.is_some();
            node.filter(|&n| takes_text(n) || (!self.input.focus_by_pointer && by_code))
        };
        self.input.focus_visible = visible;
        let target = visible.map(|n| self.focus_target(n));
        if target != self.input.focus_states[1] {
            let before = std::mem::replace(&mut self.input.focus_states[1], target);
            changed.extend(self.update_bits(before.into_iter().collect(), target.into_iter().collect(), state::FOCUS_VISIBLE));
        }
        self.input.focused = node;
        changed.extend(self.sync_focus_within());
        rf_util::sort::sort(&mut changed);
        changed.dedup();
        // (one pass over the rules for the three states)
        self.restyle(&changed, state::FOCUS | state::FOCUS_VISIBLE | state::FOCUS_WITHIN);
        self.native_focus_changed(old, node); // native widgets (native.rs)
        self.rich_focus_changed(old, node); // editable nodes (rich/): the caret
    }

    /// The node that has `:focus` and `:focus-visible` when `n` has the
    /// keyboard focus: `n` itself, or the widget it is a part of when the
    /// widget's type sets the property `focus-host` to true (a date picker
    /// for its field, a time picker for its segments). As with an
    /// `<input type="date">` in a browser, the widget has the focus, so a
    /// page's `.text-input:focus` rule matches it, and the inner part
    /// matches no `:focus` rule. The keys still go to `n` (`Ui::focused`).
    pub(crate) fn focus_target(&self, n: NodeId) -> NodeId {
        let host = self.ctx.lookup_atom("focus-host").and_then(|a| {
            let p = self.ctx.node(n)?.parent?;
            matches!(self.ctx.get_set(p, a).cloned().or_else(|| self.ctx.type_default(p, a)), Some(Value::Bool(true))).then_some(p)
        });
        host.unwrap_or(n)
    }

    /// Give :focus-within to the node with :focus and the nodes above it,
    /// when some rule uses it (else no node has it: nothing is kept).
    /// Returns the nodes whose state changed.
    pub(crate) fn sync_focus_within(&mut self) -> Vec<NodeId> {
        let used = self.style_index.as_ref().is_some_and(|i| i.state_bits() & state::FOCUS_WITHIN != 0);
        let chain = if used { self.chain(self.input.focused.map(|n| self.focus_target(n))) } else { Vec::new() };
        if chain.is_empty() && self.input.focus_chain.is_empty() {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.input.focus_chain, chain.clone());
        self.update_bits(before, chain, state::FOCUS_WITHIN)
    }

    /// Can Tab or a click give `n` the focus?
    pub fn can_focus(&self, n: NodeId) -> bool {
        self.is_focusable(n)
    }

    fn is_focusable(&self, n: NodeId) -> bool {
        // (a piece of text that takes the pointer, a link, can have the focus)
        let visible = self.frame.layout(n).is_some_and(|l| l.style.layout.display != rf_layout::Display::None && !l.style.text.hidden && !l.ignores_pointer) && self.in_scope(n);
        // nodes inside editable content (a link) are part of it: the editable node takes the focus (rich/)
        let in_editable = self.rich_host_of(n).is_some_and(|h| h != n);
        // `focusable` set on the node or by its type wins (false opts out)
        visible
            && !in_editable
            && match self.ctx.get_set(n, atoms::FOCUSABLE).cloned().or_else(|| self.ctx.type_default(n, atoms::FOCUSABLE)) {
                Some(Value::Bool(b)) => b,
                _ => self.is_input(n) || self.is_contenteditable(n) || self.handler_of(n, atoms::ON_CLICK).is_some() || self.handler_of(n, atoms::ON_KEY).is_some(),
            }
    }

    /// The nodes Tab stops at, in order: the focusable, visible nodes at or
    /// below `within` (the active focus scope, else the root, when None), in tree order. For widgets that
    /// move the focus themselves (the rows of a tree-view).
    pub fn focus_order(&self, within: Option<NodeId>) -> Vec<NodeId> {
        let mut list = Vec::new();
        let mut stack: Vec<NodeId> = within.or(self.input.scope).or(self.ctx.root()).into_iter().collect();
        while let Some(n) = stack.pop() {
            let hidden = self.frame.layout(n).is_none_or(|l| l.style.layout.display == rf_layout::Display::None || l.inert);
            if hidden {
                continue;
            }
            if self.is_focusable(n) {
                list.push(n);
            }
            if let Some(node) = self.ctx.node(n) {
                stack.extend(node.children.iter().rev());
            }
        }
        list
    }

    /// The node a press on `n` gives the focus: a text field takes it
    /// itself (the press edits it), also one Tab skips, like the inner
    /// field of a widget; any other node gives it to its Tab stop.
    fn focus_for_press(&self, n: NodeId) -> Option<NodeId> {
        if self.is_input(n) { Some(n) } else { self.tab_stop(n) }
    }

    /// A primary press of the mouse (or a tap of a finger or a pen) on
    /// `hit`: the focus goes there, a text field puts its caret at the
    /// point, plain text starts a selection.
    fn press_focus(&mut self, hit: Option<NodeId>, x: f32, y: f32, mods: Modifiers) {
        // a press on inert content (outside a focus scope that holds the
        // pointer) keeps the focus
        if hit.is_some() || self.input.pointer_scope.is_none() {
            let target = hit.and_then(|h| self.focus_for_press(h)).or(hit);
            self.input.focus_by_pointer = true;
            self.set_focus(target);
            self.input.focus_by_pointer = false;
        }
        self.edit_pointer_down(hit, x, y, mods);
    }

    /// The Tab stop a node belongs to: the node, else the nearest node
    /// above it that Tab stops at. A widget that gives the keyboard to a
    /// part Tab skips (`focusable: false`, like a number-field's text
    /// field) is one Tab stop together with that part.
    pub fn tab_stop(&self, node: NodeId) -> Option<NodeId> {
        self.chain(Some(node)).into_iter().find(|&n| self.is_focusable(n))
    }

    /// Tab / Shift+Tab: the next or previous focusable node in tree order.
    /// Inside a focus scope, the focus goes round inside it. From a node
    /// Tab does not stop at, it goes on from the stop the node belongs to
    /// ([`Ui::tab_stop`]).
    pub(crate) fn focus_step(&mut self, forward: bool) {
        let list = self.focus_order(None);
        if list.is_empty() {
            return;
        }
        let at = self.chain(self.input.focused).into_iter().find_map(|f| list.iter().position(|&n| n == f));
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % list.len(),
            (Some(i), false) => (i + list.len() - 1) % list.len(),
            (None, true) => 0,
            (None, false) => list.len() - 1,
        };
        self.focus(Some(list[next]));
    }

    /// The node CSS `:target` matches (on the web: the element the URL's
    /// `#fragment` names). `None`: no node. The app decides, for example
    /// when a link with `href="#id"` is clicked: `ui.set_target(ui.find("id"))`.
    pub fn set_target(&mut self, node: Option<NodeId>) {
        let old: Vec<NodeId> = self.input.states.iter().filter(|(_, s)| **s & rf_markup::state::TARGET != 0).map(|(n, _)| *n).collect();
        let changed = self.update_bits(old, node.into_iter().collect(), rf_markup::state::TARGET);
        self.restyle(&changed, rf_markup::state::TARGET);
    }

    /// The node `:target` matches ([`Ui::set_target`]).
    pub fn target(&self) -> Option<NodeId> {
        self.input.states.iter().find(|(_, s)| **s & rf_markup::state::TARGET != 0).map(|(n, _)| *n)
    }

    /// Move the :hover or :active bit from the nodes that have it to `new`
    /// and its ancestors (as in CSS).
    pub(crate) fn set_state_chain(&mut self, new: Option<NodeId>, bit: u32) {
        let new = self.chain(new);
        let kept = if bit == state::HOVER { &mut self.input.hover_chain } else { &mut self.input.active_chain };
        let old = std::mem::replace(kept, new.clone());
        let changed = self.update_bits(old, new, bit);
        self.restyle(&changed, bit);
    }

    /// Move a state bit from one node to another (no ancestors, like :focus).
    pub(crate) fn set_state_chain_single(&mut self, old: Option<NodeId>, new: Option<NodeId>, bit: u32) {
        let changed = self.update_bits(old.into_iter().collect(), new.into_iter().collect(), bit);
        self.restyle(&changed, bit);
    }

    fn chain(&self, node: Option<NodeId>) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut cur = node;
        while let Some(n) = cur {
            out.push(n);
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        out
    }

    /// Move `bit` from the `old` nodes to the `new` nodes. Returns the nodes
    /// whose state changed.
    pub(crate) fn update_bits(&mut self, old: Vec<NodeId>, new: Vec<NodeId>, bit: u32) -> Vec<NodeId> {
        let mut changed = Vec::new();
        for n in &old {
            if !new.contains(n)
                && let Some(s) = self.input.states.get_mut(n)
            {
                *s &= !bit;
                if *s == 0 {
                    self.input.states.remove(n);
                }
                changed.push(*n);
            }
        }
        for n in new {
            let s = self.input.states.entry(n).or_insert(0);
            if *s & bit == 0 {
                *s |= bit;
                changed.push(n);
            }
        }
        changed
    }

    /// Only stylesheets react to state (:hover etc.): the next update
    /// restyles what the rules can see the change of the `bit` state of
    /// these nodes from. Pressing gives :active to the whole ancestor
    /// chain, but usually only the pressed button has an :active rule.
    pub(crate) fn restyle(&mut self, changed: &[NodeId], bit: u32) {
        let Some(index) = &self.style_index else { return };
        // (no rule uses the state: nothing to look at)
        if changed.is_empty() || index.state_bits() & bit == 0 {
            return;
        }
        self.frame.invalidate_states(&self.ctx, index, &self.input.states, changed, bit);
    }

    /// `node` is a `splitter`.
    pub(crate) fn is_splitter(&self, node: NodeId) -> bool {
        let ty = self.ctx.registry().find(atoms::SPLITTER);
        matches!((self.ctx.node(node), ty), (Some(n), Some(t)) if self.ctx.registry().is_a(n.ty, t))
    }

    /// Start dragging when the pointer goes down on a splitter.
    fn split_start(&mut self, hit: Option<NodeId>, x: f32, y: f32) {
        self.input.split = None;
        let Some(sp) = hit.filter(|&h| self.is_splitter(h)) else { return };
        let Some(Value::String(id)) = self.ctx.get_set(sp, atoms::RESIZES).cloned() else { return };
        let Some(target) = self.ctx.find_by_id(&id) else { return };
        let Some(l) = self.frame.layout(target) else { return };
        let vertical = matches!(self.ctx.get(sp, atoms::AXIS), Ok(Value::Atom(a)) if a == atoms::VERTICAL);
        let invert = self.ctx.get(sp, atoms::INVERT) == Ok(Value::Bool(true));
        let px = |d: rf_layout::Dimension, other: f32| if let rf_layout::Dimension::Px(v) = d { v } else { other };
        let (size, min, max) = if vertical {
            (l.rect.height, px(l.style.layout.min_size.height, 0.0), px(l.style.layout.max_size.height, f32::MAX))
        } else {
            (l.rect.width, px(l.style.layout.min_size.width, 0.0), px(l.style.layout.max_size.width, f32::MAX))
        };
        self.input.split = Some(SplitDrag { node: sp, target, vertical, invert, start_pointer: if vertical { y } else { x }, start_size: size, min, max });
    }

    fn split_drag(&mut self, x: f32, y: f32) {
        let Some(d) = self.input.split else { return };
        let delta = if d.vertical { y } else { x } - d.start_pointer;
        let size = (d.start_size + if d.invert { -delta } else { delta }).min(d.max).max(d.min).round();
        // a drag is direct: the size follows the pointer in this frame, a
        // `transition` on the width or height of the target does not run
        self.finish_transitions(d.target);
        let _ = self.ctx.set(d.target, if d.vertical { atoms::HEIGHT } else { atoms::WIDTH }, size);
    }

    /// Nodes with an `on-dismiss` handler, in tree order (later = opened
    /// later). Not inert ones, not hidden ones (`display: none` at them
    /// or above: a closed popup is not dismissed and does not take
    /// Escape), and only inside the active focus scope.
    fn dismissable(&self) -> Vec<(NodeId, Arc<str>)> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.input.scope.or(self.ctx.root()).into_iter().collect();
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            if self.is_inert(n) || self.frame.layout(n).is_some_and(|l| l.style.layout.display == rf_layout::Display::None) {
                continue;
            }
            if let Some(name) = self.handler_of(n, atoms::ON_DISMISS) {
                out.push((n, name));
            }
            stack.extend(node.children.iter().rev());
        }
        out
    }

    /// A press outside a dismissable node dismisses it.
    fn dismiss_outside(&mut self, hit: Option<NodeId>, (x, y): (f32, f32), out: &mut Vec<Action>) {
        for (n, name) in self.dismissable() {
            let inside = hit.is_some_and(|h| self.ctx.tree().is_ancestor(n, h));
            if !inside {
                out.push(Action { name, event: "dismiss", node: n, target: hit.unwrap_or(n), x, y, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: None, mods: Modifiers::default(), payload: Value::Null, ..Default::default() });
            }
        }
    }

    /// Escape dismisses the most recent dismissable node. True if there was one.
    fn dismiss_last(&mut self, out: &mut Vec<Action>) -> bool {
        match self.dismissable().pop() {
            Some((n, name)) => {
                // (`key`: the dismiss came from Escape, not from a press outside)
                out.push(Action { name, event: "dismiss", node: n, target: n, x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: Some(Key::Escape), mods: Modifiers::default(), payload: Value::Null, ..Default::default() });
                true
            }
            None => false,
        }
    }

    /// How far the pressed pointer moves before the press is a pan, a drag
    /// scroll or a drag and drop: [`TOUCH_SLOP`] for a finger or a pen.
    pub(crate) fn drag_slop(&self) -> f32 {
        if self.input.press_kind == PointerKind::Mouse { DRAG_THRESHOLD } else { TOUCH_SLOP }
    }

    /// Start or continue an `on-drag` drag.
    fn drag_move(&mut self, x: f32, y: f32, hit: Option<NodeId>, out: &mut Vec<Action>) {
        let Some((sx, sy)) = self.input.press_pos else { return };
        let (dx, dy) = (x - sx, y - sy);
        if let Some((node, name)) = self.input.drag.clone() {
            out.push(Action { name, event: "drag", node, target: hit.unwrap_or(node), x, y, dx, dy, button: crate::PointerButton::Primary, key: None, mods: self.input.mods, payload: Value::Null, ..Default::default() });
            return;
        }
        // text selection, splitters and recognizers (gesture.rs) own their drags
        let busy = self.input.split.is_some() || self.input.edit.is_some_and(|e| e.dragging) || self.input.text_sel.is_some_and(|s| s.dragging) || self.drag_scrolling() || self.gesture_has_pointer();
        if busy || dx.hypot(dy) < DRAG_THRESHOLD {
            return;
        }
        if let Some((node, name)) = self.input.pressed.and_then(|p| self.find_handler(p, atoms::ON_DRAG)) {
            self.input.drag = Some((node, name.clone()));
            self.set_state_chain_single(None, Some(node), state::DRAGGING);
            out.push(Action { name, event: "drag-start", node, target: hit.unwrap_or(node), x, y, dx, dy, button: crate::PointerButton::Primary, key: None, mods: self.input.mods, payload: Value::Null, ..Default::default() });
        }
    }

    /// Is a drag running? (apps use it to draw drop indicators)
    pub fn dragging(&self) -> Option<NodeId> {
        self.input.drag.as_ref().map(|(n, _)| *n)
    }

    /// The press is taken away from the pressed node (a scroll took the
    /// finger, or the system took the pointer): the nearest `on-release`
    /// gets "cancel" in place of "release", once. No click follows.
    fn press_cancel(&mut self, at: (f32, f32), out: &mut Vec<Action>) {
        if self.input.press_cancelled {
            return;
        }
        if let Some(p) = self.input.pressed.filter(|&p| self.ctx.node(p).is_some()) {
            self.input.press_cancelled = true;
            self.bubble(p, atoms::ON_RELEASE, "cancel", at, out);
        }
    }

    /// `Input::PointerCancel`: forget the press and its drags.
    fn pointer_cancel(&mut self, out: &mut Vec<Action>) {
        let at = self.input.pointer.unwrap_or((0.0, 0.0));
        self.press_cancel(at, out);
        self.input.press_cancelled = false;
        self.edit_pointer_up();
        self.drag_scroll_release(false);
        self.input.split = None;
        self.input.pressed = None;
        self.set_state_chain(None, state::ACTIVE);
        self.input.press_pos = None;
        self.input.capture = None;
        self.gesture_cancel(out);
        self.drag_out_cancel(out);
        if self.input.pinch.is_some() {
            let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
            self.pinch_input(x, y, 1.0, 0.0, crate::gesture::PinchPhase::End, out);
        }
        if let Some((node, name)) = self.input.drag.take() {
            self.set_state_chain_single(Some(node), None, state::DRAGGING);
            let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
            out.push(Action { name, event: "drag-cancel", node, target: node, x, y, mods: self.input.mods, ..Default::default() });
        }
        self.input.pointer = None;
        self.set_hovered(None);
    }

    /// The MIME type that the current drop target takes, `None` when the
    /// drag is not over a node that takes it. Pass it to the window
    /// (`rf_platform::Window::accept_drop`) after each `DropEnter` and
    /// `DropMove`. Text is always `text/plain;charset=utf-8`.
    pub fn drop_accept(&self) -> Option<String> {
        self.input.dnd.as_ref()?.target.as_ref().map(|t| t.2.clone())
    }

    /// The node whose `on-drop` takes the drag that is over the window now.
    pub fn drop_target(&self) -> Option<NodeId> {
        self.input.dnd.as_ref()?.target.as_ref().map(|t| t.0)
    }

    /// The MIME type and data of the last drop (until the next drag
    /// enters). For data that is not text, like an image/png (a dropped
    /// image is also decoded into a named image: see [`Input::Drop`]).
    pub fn drop_data(&self) -> Option<(&str, &[u8])> {
        self.input.last_drop.as_ref().map(|(m, d)| (m.as_str(), d.as_slice()))
    }

    /// The nearest node at or above the one under (x, y) whose `on-drop`
    /// takes one of `mimes`: (handler node, action, MIME type, kind, hit).
    fn find_drop_target(&self, x: f32, y: f32, mimes: &[String]) -> Option<(NodeId, Arc<str>, String, DropKind, NodeId)> {
        let hit = self.hit_test(x, y)?;
        let mut cur = Some(hit);
        while let Some(n) = cur {
            if let Some(name) = self.handler_of(n, atoms::ON_DROP) {
                let accept = match self.ctx.get(n, atoms::DROP_ACCEPT) {
                    Ok(Value::String(s)) => s,
                    _ => Arc::from(""),
                };
                if let Some((mime, kind)) = drop_accepts(&accept, mimes) {
                    return Some((n, name, mime, kind, hit));
                }
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        None
    }

    /// `DropEnter` and `DropMove`: find the target under the pointer.
    pub(crate) fn drop_update(&mut self, x: f32, y: f32, out: &mut Vec<Action>) {
        let Some(dnd) = &self.input.dnd else { return };
        let found = self.find_drop_target(x, y, &dnd.mimes);
        let hit = found.as_ref().map(|f| f.4);
        let old = self.drop_target();
        self.drop_retarget(found.map(|(n, name, mime, _, _)| (n, name, mime)), hit, (x, y), out);
        self.native_dropping(old, self.drop_target(), (x, y), None); // native widgets (native.rs)
    }

    /// Move the drop target to `new` (None: no target): leave the old
    /// one, enter the new one, move `:drop-target`.
    pub(crate) fn drop_retarget(&mut self, new: Option<(NodeId, Arc<str>, String)>, hit: Option<NodeId>, (x, y): (f32, f32), out: &mut Vec<Action>) {
        let Some(d) = self.input.dnd.as_mut() else { return };
        let old = std::mem::replace(&mut d.target, new.clone());
        let (old_node, new_node) = (old.as_ref().map(|t| t.0), new.as_ref().map(|t| t.0));
        if old_node == new_node {
            return;
        }
        let mods = self.input.mods;
        for ((node, name, _), event) in [(old, "drop-leave"), (new, "drop-enter")].into_iter().filter_map(|(t, e)| Some((t?, e))) {
            out.push(Action { name, event, node, target: hit.unwrap_or(node), x, y, mods, ..Default::default() });
        }
        self.set_state_chain_single(old_node, new_node, state::DROP_TARGET);
    }

    /// `Drop`: send "drop" to the target under (x, y) that takes `mime`.
    pub(crate) fn drop(&mut self, x: f32, y: f32, mime: String, data: Vec<u8>, out: &mut Vec<Action>) {
        // text dropped on editable content goes in at the drop point (rich/)
        if let Some(actions) = self.rich_drop(x, y, &mime, &data) {
            self.input.dnd = None;
            out.extend(actions);
            return;
        }
        let found = self.find_drop_target(x, y, std::slice::from_ref(&mime));
        let hit = found.as_ref().map(|f| f.4);
        let kind = found.as_ref().map(|f| f.3);
        // leave the old target if the drop lands elsewhere, and clear :drop-target
        let target = found.as_ref().map(|(n, name, m, _, _)| (*n, name.clone(), m.clone()));
        let old = self.input.dnd.take().and_then(|d| d.target);
        let old_node = old.as_ref().map(|t| t.0);
        if let Some((node, name, _)) = old.filter(|o| Some(o.0) != target.as_ref().map(|t| t.0)) {
            out.push(Action { name, event: "drop-leave", node, target: hit.unwrap_or(node), x, y, mods: self.input.mods, ..Default::default() });
        }
        self.set_state_chain_single(old_node, None, state::DROP_TARGET);
        if let (Some((node, name, _)), Some(kind), Some(hit)) = (target, kind, hit) {
            let payload = if is_image_mime(&mime) {
                // decode on a worker into a named image; the payload names it
                self.input.dropped_images += 1;
                let image = format!("drop:{}", self.input.dropped_images);
                self.load_image_async(&image, data.clone());
                Value::String(image.into())
            } else {
                drop_payload(&mime, &data, kind)
            };
            out.push(Action { name, event: "drop", node, target: hit, x, y, mods: self.input.mods, payload, ..Default::default() });
        }
        self.native_dropping(old_node, found.as_ref().map(|f| f.0), (x, y), Some((&mime, &data))); // native widgets (native.rs)
        self.input.last_drop = Some((mime, data));
    }

    /// The handler `prop` of `node`: set on the node, else its type's default
    /// (so a widget type can handle clicks without setting it on every node).
    pub(crate) fn handler_of(&self, node: NodeId, prop: Atom) -> Option<Arc<str>> {
        let v = match self.ctx.get_set(node, prop) {
            Some(v) => v.clone(),
            None => self.ctx.type_info(node)?.property(prop)?.default.clone(),
        };
        match v {
            Value::String(name) if !name.is_empty() => Some(name),
            _ => None,
        }
    }

    /// The first node at or above `node` with a handler `prop`.
    pub(crate) fn find_handler(&self, node: NodeId, prop: Atom) -> Option<(NodeId, Arc<str>)> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(name) = self.handler_of(n, prop) {
                return Some((n, name));
            }
            // from the top layer, an action goes on to the root, not to
            // the nodes the top-layer node lies in (a list does not click
            // the select it belongs to)
            let root = self.ctx.root();
            cur = match self.frame.in_top_layer(n) && root != Some(n) {
                true => root,
                false => self.ctx.node(n).and_then(|x| x.parent),
            };
        }
        None
    }

    /// Send the action of the nearest handler at or above `node`.
    pub(crate) fn bubble(&self, node: NodeId, prop: Atom, event: &'static str, (x, y): (f32, f32), out: &mut Vec<Action>) {
        if let Some((n, name)) = self.find_handler(node, prop) {
            out.push(Action { name, event, node: n, target: node, x, y, dx: 0.0, dy: 0.0, button: crate::PointerButton::Primary, key: None, mods: self.input.mods, payload: Value::Null, ..Default::default() });
        }
    }
}

/// Is `name` one of the names of text? Platforms convert all of them to
/// UTF-8 `text/plain;charset=utf-8`, so that is the type to ask for.
pub(crate) fn is_text_name(name: &str) -> bool {
    [TEXT_MIME, "text/plain", "UTF8_STRING", "STRING", "TEXT"].iter().any(|t| same_mime(t, name))
}

/// True for `image/*` MIME types.
fn is_image_mime(mime: &str) -> bool {
    mime.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("image/"))
}

/// What a node with `drop-accept="accept"` takes from the `offered` MIME
/// types: the MIME type to ask for and how to read it. Tokens are tried in
/// order; empty means "files text".
fn drop_accepts(accept: &str, offered: &[String]) -> Option<(String, DropKind)> {
    let accept = if accept.trim().is_empty() { "files text" } else { accept };
    let find = |want: &str| offered.iter().find(|o| same_mime(o, want)).cloned();
    let any_text = || offered.iter().any(|o| is_text_name(o)).then(|| (TEXT_MIME.to_string(), DropKind::Data));
    accept.split_whitespace().find_map(|token| match token {
        "files" => find("text/uri-list").map(|m| (m, DropKind::Files)),
        "uri" => find("text/uri-list").or_else(|| find("text/x-moz-url")).map(|m| (m, DropKind::Uris)),
        "text" => any_text(),
        "html" => find("text/html").map(|m| (m, DropKind::Data)),
        "image" => find("image/png").or_else(|| offered.iter().find(|o| is_image_mime(o)).cloned())
            .map(|m| (m, DropKind::Data)),
        literal if literal.contains('/') && is_text_name(literal) => any_text(),
        literal if literal.contains('/') => find(literal).map(|m| (m, DropKind::Data)),
        _ => None,
    })
}

/// The payload of a "drop": file paths (one per line) for files, the URIs
/// as well for `uri`, the text for text types, else null. A browser gives
/// a dropped file as a `blob:` URL (the name after the `#`): that is the
/// file's path there, so `files` keeps it too.
fn drop_payload(mime: &str, data: &[u8], kind: DropKind) -> Value {
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let text = String::from_utf8_lossy(&data[..end]);
    let is_list = same_mime(mime, "text/uri-list") || same_mime(mime, "text/x-moz-url");
    match kind {
        DropKind::Files | DropKind::Uris if is_list => {
            let lines: Vec<String> = rf_util::uri::parse_uri_list(&text)
                .into_iter()
                .filter_map(|u| match rf_util::uri::file_uri_to_path(u) {
                    Some(p) => Some(p.to_string_lossy().into_owned()),
                    None => (kind == DropKind::Uris || u.starts_with("blob:")).then(|| u.to_string()),
                })
                .collect();
            Value::String(lines.join("\n").into())
        }
        _ if is_text_name(mime) || mime.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("text/")) => Value::String(text.into()),
        // another type (a drag inside the app: `application/x-card`): the
        // data as text when it is UTF-8
        _ => std::str::from_utf8(&data[..end]).map_or(Value::Null, |s| Value::String(s.into())),
    }
}
