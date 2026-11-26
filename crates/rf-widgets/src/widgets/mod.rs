//! Form and editor widgets: select, menus, checkbox, toggle, slider,
//! number field, color picker, tooltips and plain buttons.
//!
//! # Use
//!
//! ```no_run
//! use renderfi::{Input, Ui};
//! use rf_widgets::Widgets;
//! let mut ui = Ui::new();
//! rf_widgets::register(&mut ui).unwrap();
//! ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap(); // the default look
//! let root = ui.load_markup(r#"<box>
//!     <slider id="volume" max="100" step="5" value="50" on-change="volume"/>
//!     <select value="b" on-change="pick"><option value="a">A</option><option value="b">B</option></select>
//!   </box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! ui.update(800.0, 600.0);
//! let mut widgets = Widgets::new(&mut ui).unwrap();
//! // in the event loop:
//! # let event = Input::PointerLeave;
//! for action in widgets.input(&mut ui, event) {
//!     if &*action.name == "volume" {
//!         println!("volume: {}", rf_widgets::slider::value(&ui, action.node));
//!     }
//! }
//! ui.update(800.0, 600.0);
//! widgets.frame(&mut ui); // after each update: popups, tooltips, new widgets
//! ```
//!
//! # How it works
//!
//! Every widget is a node type that [`register`] adds. Its state lives in
//! its properties (`value`, `checked`, `min`, ...), so markup, data
//! bindings (`value={obj.x}`) and code all set it the same way. The parts a
//! widget shows (a thumb, arrows, a label) are child nodes it adds itself;
//! [`Widgets::frame`] keeps them in sync with the properties.
//!
//! A widget reports a change as an [`Action`] with the name of its
//! `on-change` property and the event "change". Read the new state with
//! the module functions ([`select::value`], [`slider::value`], ...).
//!
//! Popups (select lists, menus, the color picker) are absolutely placed
//! nodes at the end of the root, so they paint on top. They close with
//! `on-dismiss`: a press outside or Escape.
//!
//! # Looks
//!
//! The widgets set only the styles they need to work. [`STYLE`] is a
//! default look that uses theme variables with fallbacks (`--accent`,
//! `--field`, `--line`, `--fg`, `--muted`, `--button`, `--button-hover`,
//! `--header`, `--accent-fg`). Style the types and classes with CSS:
//! `select`, `popup`, `popup-item`, `checkbox`, `slider-thumb`, ...

mod color_popup;
mod list;
mod parts;
mod tooltip;

pub mod check;
pub mod color;
pub mod menu;
pub mod number;
pub mod select;
pub mod slider;

use crate::tree::{add_type, ancestors, inside, prop, root_rect, type_id};
use renderfi::{Action, Atom, Error, Input, Key, Kind, Modifiers, NodeId, Rect, TypeId, Ui, Value, atoms};

/// Action names the widgets put on their nodes. All start with [`ACTION_PREFIX`].
pub(crate) mod action {
    pub const SELECT: &str = "widget:select";
    pub const MENU: &str = "widget:menu";
    pub const ITEM: &str = "widget:item";
    pub const DISMISS: &str = "widget:dismiss";
    pub const CHECK: &str = "widget:check";
    pub const SLIDER: &str = "widget:slider";
    pub const NUMBER: &str = "widget:number";
    pub const NUMBER_STEP: &str = "widget:number-step";
    pub const NUMBER_SUBMIT: &str = "widget:number-submit";
    pub const COLOR: &str = "widget:color";
    pub const COLOR_SV: &str = "widget:color-sv";
    pub const COLOR_HUE: &str = "widget:color-hue";
    pub const COLOR_HEX: &str = "widget:color-hex";
}

/// Every action with this prefix belongs to [`Widgets::handle`].
pub const ACTION_PREFIX: &str = "widget:";

/// The default look. Load it before the app's own stylesheets:
/// `ui.set_stylesheet("widgets", rf_widgets::STYLE)`.
pub const STYLE: &str = include_str!("widgets.css");

/// Seconds the pointer must rest on a node before its tooltip shows.
pub const TOOLTIP_DELAY: f64 = 0.5;

/// Icons the widgets use, registered as `<svg src="rf-...">`.
const ICONS: &[(&str, &str)] = &[
    ("rf-check", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 8.5 L6.5 11.5 L12.5 4.5"/></svg>"#),
    ("rf-down", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6 L8 10 L12 6"/></svg>"#),
    ("rf-left", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 4 L6 8 L10 12"/></svg>"#),
    ("rf-right", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4 L10 8 L6 12"/></svg>"#),
];

/// Register the widget node types and icons. Call it once, before loading
/// markup that uses them.
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    for (name, src) in ICONS {
        ui.add_svg(name, src).map_err(|_| Error::InvalidArgument("widget icon does not parse"))?;
    }
    let ctx = ui.context_mut();
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    let f = |name: &str, v: f64, doc: &str| prop(name, Kind::Float, v, doc);
    // properties most widgets have
    let tip = || vec![s("tooltip", "Text shown after the pointer rests on the node."), s("tooltip-key", "Language key of the tooltip (like text-key).")];
    let change = || s("on-change", "Action name sent when the user changes the value.");
    let label = || vec![s("text", "Text shown next to the widget."), s("text-key", "Language key of the text (like text-key on text).")];
    let with = |mut a: Vec<renderfi::PropDesc>, b: Vec<renderfi::PropDesc>| {
        a.extend(b);
        a
    };
    let row = [("flex-direction", "row"), ("align-items", "center")];
    let part = [("pointer-events", "none"), ("flex-shrink", "0")];
    let hidden = [("display", "none")];

    add_type(ctx, "button", "box", "A clickable box. Like box, plus a tooltip.", &[("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center")], tip())?;

    // select
    add_type(ctx, "select", "box", "A drop-down list: shows the chosen option; a click opens the list.",
        &[("on-click", action::SELECT), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center")],
        with(vec![s("value", "The value of the chosen option."), s("placeholder", "Shown when no option has the value."), change()], tip()))?;
    add_type(ctx, "option", "text", "One choice of a select. Its text is shown; `value` is what the select stores.", &hidden, vec![s("value", "Stored in the select when chosen. Default: the text.")])?;
    add_type(ctx, "select-text", "text", "The chosen option's text inside a select. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1")], vec![])?;

    // menus
    add_type(ctx, "menu-bar", "box", "A row of menus (File, Edit, ...).", &row, vec![])?;
    add_type(ctx, "menu", "box", "A menu title in a menu-bar; a click opens its menu-items.", &[("on-click", action::MENU), ("flex-direction", "row"), ("align-items", "center")],
        vec![s("title", "Text of the menu title."), s("title-key", "Language key of the title.")])?;
    add_type(ctx, "menu-title", "text", "The title text of a menu. Made by the widget.", &[("pointer-events", "none")], vec![])?;
    add_type(ctx, "menu-item", "text", "An entry of a menu or context-menu. Its on-click action is sent when it is chosen.", &hidden,
        vec![s("shortcut", "Shortcut text shown on the right, like 'Ctrl+S'.")])?;
    add_type(ctx, "menu-separator", "box", "A line between menu-items.", &hidden, vec![])?;
    add_type(ctx, "context-menu", "box", "Menu-items the app opens at a point with Widgets::open_context_menu.", &hidden, vec![])?;

    // checkbox and toggle
    let check_props = || with(with(label(), vec![change()]), tip());
    add_type(ctx, "checkbox", "box", "A box with a check mark. `checked` is its state.", &[("on-click", action::CHECK), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center")], check_props())?;
    add_type(ctx, "toggle", "box", "An on/off switch. `checked` is its state.", &[("on-click", action::CHECK), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center")], check_props())?;
    add_type(ctx, "check-box", "box", "The box of a checkbox. Made by the widget.", &[("pointer-events", "none"), ("flex-shrink", "0"), ("justify-content", "center"), ("align-items", "center"), ("width", "14"), ("height", "14")], vec![])?;
    add_type(ctx, "toggle-track", "box", "The track of a toggle. Made by the widget.", &[("pointer-events", "none"), ("flex-shrink", "0"), ("width", "26"), ("height", "14")], vec![])?;
    add_type(ctx, "toggle-knob", "box", "The knob of a toggle; move it with `toggle:checked toggle-knob { left: ... }`. Made by the widget.", &[("position", "absolute"), ("top", "0"), ("left", "0"), ("width", "14"), ("height", "14")], vec![])?;

    // slider
    add_type(ctx, "slider", "box", "A horizontal slider: drag the thumb or click the track.", &[("on-press", action::SLIDER), ("on-drag", action::SLIDER), ("height", "14"), ("flex-direction", "row"), ("align-items", "center"), ("cursor", "pointer")],
        with(vec![f("value", 0.0, "The value, from min to max."), f("min", 0.0, "Smallest value."), f("max", 1.0, "Largest value."), f("step", 0.0, "Values snap to min + n * step. 0: no snapping."), change()], tip()))?;
    add_type(ctx, "slider-track", "box", "The line of a slider. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1"), ("height", "4")], vec![])?;
    add_type(ctx, "slider-fill", "box", "The part of the track left of the thumb. Made by the widget.", &[("position", "absolute"), ("left", "0"), ("top", "0"), ("bottom", "0")], vec![])?;
    add_type(ctx, "slider-rail", "box", "Where the thumb moves: the slider without the thumb's width at the right. Made by the widget.", &[("pointer-events", "none"), ("position", "absolute"), ("left", "0"), ("top", "0"), ("bottom", "0"), ("right", "14")], vec![])?;
    add_type(ctx, "slider-thumb", "box", "The knob of a slider. Made by the widget.", &[("position", "absolute"), ("top", "0"), ("bottom", "0"), ("width", "14")], vec![])?;

    // number field
    add_type(ctx, "number-field", "box", "A number: drag left/right to change it (Shift: fine), click to type, arrows step it.",
        &[("on-click", action::NUMBER), ("on-drag", action::NUMBER), ("cursor", "ew-resize"), ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden")],
        with(with(vec![
            f("value", 0.0, "The value."),
            f("min", -f64::MAX, "Smallest value."),
            f("max", f64::MAX, "Largest value."),
            f("step", 0.1, "Change per arrow click or key press."),
            f("speed", 0.0, "Change per pixel of dragging. 0: step / 4."),
            prop("precision", Kind::Int, 3, "Digits after the point."),
            s("unit", "Text after the number, like '°' or ' m'."),
            change(),
        ], label()), tip()))?;
    add_type(ctx, "number-arrow", "box", "An arrow at one end of a number-field, over the number (it takes no room). Made by the widget.",
        &[("on-click", action::NUMBER_STEP), ("cursor", "pointer"), ("position", "absolute"), ("top", "0"), ("bottom", "0"), ("width", "14"), ("justify-content", "center"), ("align-items", "center")], vec![])?;
    add_type(ctx, "number-label", "text", "The text of a number-field. Made by the widget.", &part, vec![])?;
    add_type(ctx, "number-value", "text", "The shown number. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1"), ("text-align", "center")], vec![])?;
    add_type(ctx, "number-editor", "input", "The text field for typing a number. Made by the widget.", &[("on-submit", action::NUMBER_SUBMIT), ("display", "none"), ("flex-grow", "1"), ("cursor", "text")], vec![])?;

    // color picker
    add_type(ctx, "color-picker", "box", "A color swatch; a click opens a picker (saturation/value square, hue strip, hex field).",
        &[("on-click", action::COLOR), ("cursor", "pointer"), ("flex-direction", "row")],
        with(vec![prop("value", Kind::Color, Value::Color(0xFF80_8080), "The color."), change()], tip()))?;
    add_type(ctx, "color-swatch", "box", "Shows the color of a color-picker. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1")], vec![])?;
    add_type(ctx, "color-sv", "box", "The saturation (x) / value (y) square of the picker. Made by the widget.", &[("on-press", action::COLOR_SV), ("on-drag", action::COLOR_SV), ("flex-direction", "row"), ("overflow", "hidden"), ("cursor", "crosshair"), ("width", "160"), ("height", "120")], vec![])?;
    add_type(ctx, "color-hue", "box", "The hue strip of the picker. Made by the widget.", &[("on-press", action::COLOR_HUE), ("on-drag", action::COLOR_HUE), ("flex-direction", "column"), ("cursor", "crosshair"), ("width", "16")], vec![])?;
    add_type(ctx, "color-cursor", "box", "Marks the picked point. Made by the widget.", &[("position", "absolute"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "color-hex", "input", "The hex field of the picker. Made by the widget.", &[("on-change", action::COLOR_HEX), ("on-submit", action::COLOR_HEX)], vec![])?;

    // popups and tooltips
    add_type(ctx, "popup", "box", "A list or panel on top of everything (select lists, menus, the color picker). Made by the widgets.",
        &[("position", "absolute"), ("flex-direction", "column"), ("on-dismiss", action::DISMISS)], vec![])?;
    add_type(ctx, "popup-item", "box", "One row of a popup list. Made by the widgets.", &[("on-click", action::ITEM), ("flex-direction", "row"), ("align-items", "center"), ("cursor", "pointer")], vec![])?;
    add_type(ctx, "popup-separator", "box", "A line between rows of a popup list. Made by the widgets.", &[("flex-shrink", "0")], vec![])?;
    add_type(ctx, "tooltip", "box", "A tooltip. Made by the widgets.", &[("position", "absolute"), ("pointer-events", "none")], vec![])?;
    Ok(())
}

/// The widget types that take part in input and syncing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidgetKind {
    Button,
    MenuBar,
    Select,
    Menu,
    Check,
    Slider,
    Number,
    Color,
}

/// Type ids and property atoms, looked up once.
#[derive(Clone, Copy)]
pub(crate) struct Names {
    pub button: TypeId,
    pub select: TypeId,
    pub option: TypeId,
    pub select_text: TypeId,
    pub menu_bar: TypeId,
    pub menu: TypeId,
    pub menu_title: TypeId,
    pub menu_item: TypeId,
    pub menu_separator: TypeId,
    pub context_menu: TypeId,
    pub checkbox: TypeId,
    pub toggle: TypeId,
    pub check_box: TypeId,
    pub toggle_track: TypeId,
    pub slider: TypeId,
    pub slider_track: TypeId,
    pub number: TypeId,
    pub number_arrow: TypeId,
    pub color: TypeId,
    pub color_swatch: TypeId,
    pub value: Atom,
    pub min: Atom,
    pub max: Atom,
    pub step: Atom,
    pub speed: Atom,
    pub precision: Atom,
    pub unit: Atom,
    pub placeholder: Atom,
    pub title: Atom,
    pub title_key: Atom,
    pub tooltip: Atom,
    pub tooltip_key: Atom,
    pub shortcut: Atom,
}

impl Names {
    pub(crate) fn new(ui: &Ui) -> Result<Names, Error> {
        let ty = |name| type_id(ui, name);
        let a = |name| ui.context().intern(name);
        Ok(Names {
            button: ty("button")?,
            select: ty("select")?,
            option: ty("option")?,
            select_text: ty("select-text")?,
            menu_bar: ty("menu-bar")?,
            menu: ty("menu")?,
            menu_title: ty("menu-title")?,
            menu_item: ty("menu-item")?,
            menu_separator: ty("menu-separator")?,
            context_menu: ty("context-menu")?,
            checkbox: ty("checkbox")?,
            toggle: ty("toggle")?,
            check_box: ty("check-box")?,
            toggle_track: ty("toggle-track")?,
            slider: ty("slider")?,
            slider_track: ty("slider-track")?,
            number: ty("number-field")?,
            number_arrow: ty("number-arrow")?,
            color: ty("color-picker")?,
            color_swatch: ty("color-swatch")?,
            value: a("value"),
            min: a("min"),
            max: a("max"),
            step: a("step"),
            speed: a("speed"),
            precision: a("precision"),
            unit: a("unit"),
            placeholder: a("placeholder"),
            title: a("title"),
            title_key: a("title-key"),
            tooltip: a("tooltip"),
            tooltip_key: a("tooltip-key"),
            shortcut: a("shortcut"),
        })
    }

    /// Which widget a node of type `ty` is.
    pub(crate) fn kind(&self, ty: TypeId) -> Option<WidgetKind> {
        Some(match ty {
            t if t == self.button => WidgetKind::Button,
            t if t == self.menu_bar => WidgetKind::MenuBar,
            t if t == self.select => WidgetKind::Select,
            t if t == self.menu => WidgetKind::Menu,
            t if t == self.checkbox || t == self.toggle => WidgetKind::Check,
            t if t == self.slider => WidgetKind::Slider,
            t if t == self.number => WidgetKind::Number,
            t if t == self.color => WidgetKind::Color,
            _ => return None,
        })
    }

    /// The nearest widget at or above `node`.
    pub(crate) fn widget_of(&self, ui: &Ui, node: NodeId) -> Option<(NodeId, WidgetKind)> {
        ancestors(ui, node).find_map(|n| Some((n, self.kind(crate::tree::type_of(ui, n)?)?)))
    }
}

/// Where a popup goes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Anchor {
    /// Under this rect (above it if there is no room below).
    Below(Rect),
    /// At a point (moved left / up if there is no room).
    Point(f32, f32),
}

/// What an open popup shows.
pub(crate) enum PopupBody {
    List(list::List),
    Color(color_popup::Picker),
}

/// The open popup. Only one is open at a time.
pub(crate) struct Popup {
    pub node: NodeId,
    /// The select, menu, context-menu or color-picker that opened it.
    pub owner: NodeId,
    pub anchor: Anchor,
    pub placed: bool,
    pub body: PopupBody,
}

/// All widgets of one UI: the open popup, a running drag, the field being
/// typed in, the tooltip, and the actions to give to the app.
pub struct Widgets {
    pub(crate) n: Names,
    pub(crate) popup: Option<Popup>,
    pub(crate) drag: Option<number::Drag>,
    pub(crate) edit: Option<number::Edit>,
    pub(crate) tip: tooltip::Tip,
    /// The widget that gets the keys (the last one pressed).
    pub(crate) focus: Option<NodeId>,
    /// A press that closed the popup of this node: its click must not open it again.
    pub(crate) suppress: Option<NodeId>,
    pub(crate) mods: Modifiers,
    /// Actions for the app (changes, menu items).
    pub(crate) out: Vec<Action>,
    /// `paint_version` after the last sync: no change, no work.
    seen: u64,
}

impl Widgets {
    /// Look up the widget types (call [`register`] first) and build the
    /// parts of every widget already in the tree.
    pub fn new(ui: &mut Ui) -> Result<Widgets, Error> {
        let mut w = Widgets {
            n: Names::new(ui)?,
            popup: None,
            drag: None,
            edit: None,
            tip: tooltip::Tip::default(),
            focus: None,
            suppress: None,
            mods: Modifiers::default(),
            out: Vec::new(),
            seen: u64::MAX,
        };
        w.sync_all(ui);
        Ok(w)
    }

    // ---- events -----------------------------------------------------------

    /// Feed one input event: keys go to the focused widget or the open
    /// popup first, then the event goes to `Ui::input`. Returns the actions
    /// for the app: the ones no widget took, and the widgets' own (value
    /// changes, chosen menu items).
    pub fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let down = matches!(event, Input::PointerDown { .. });
        match &event {
            Input::PointerDown { mods, .. } => {
                self.mods = *mods;
                self.suppress = None;
                self.tooltip_block(ui);
            }
            Input::Key { key, pressed, mods } => {
                self.mods = *mods;
                if *pressed && self.key(ui, key) {
                    return std::mem::take(&mut self.out);
                }
            }
            _ => {}
        }
        let mut rest: Vec<Action> = ui.input(event).into_iter().filter(|a| !self.handle(ui, a)).collect();
        if down {
            self.update_focus(ui);
        }
        rest.append(&mut self.out);
        rest
    }

    /// Tell the widgets which modifier keys are down (Shift makes number
    /// dragging fine). [`Widgets::input`] does this for pointer and key
    /// events; call it when the platform reports a lone modifier key.
    pub fn set_modifiers(&mut self, mods: Modifiers) {
        self.mods = mods;
    }

    /// The actions the widgets made since the last call (only needed when
    /// you call [`Widgets::handle`] yourself instead of [`Widgets::input`]).
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.out)
    }

    /// Handle an action from `Ui::input`. Returns true if it was a widget
    /// action; the app should then ignore it.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        if !a.name.starts_with(ACTION_PREFIX) {
            return false;
        }
        let r = match (&*a.name, a.event) {
            (action::DISMISS, "dismiss") => {
                self.dismiss(ui, a);
                Ok(())
            }
            (action::ITEM, "click") => self.choose_row(ui, a.node),
            (action::SELECT | action::MENU | action::COLOR, "click") if self.suppress.take() == Some(a.node) => Ok(()),
            (action::SELECT, "click") => self.open_select(ui, a.node),
            (action::MENU, "click") => self.open_menu(ui, a.node),
            (action::COLOR, "click") => self.open_color(ui, a.node),
            (action::CHECK, "click") => self.toggle_check(ui, a.node),
            (action::SLIDER, "press") if a.button == 0 => self.slide(ui, a),
            (action::SLIDER, "drag-start" | "drag" | "drag-end") => self.slide(ui, a),
            (action::NUMBER, "click") => self.start_edit(ui, a.node),
            (action::NUMBER, _) => self.number_drag(ui, a),
            (action::NUMBER_STEP, "click") => self.number_arrow(ui, a.node),
            (action::NUMBER_SUBMIT, "submit") => self.commit_edit(ui),
            (action::COLOR_SV | action::COLOR_HUE, "press") if a.button == 0 => self.color_pick(ui, a),
            (action::COLOR_SV | action::COLOR_HUE, "drag-start" | "drag" | "drag-end") => self.color_pick(ui, a),
            (action::COLOR_HEX, "change" | "submit") => self.color_hex(ui, a),
            _ => Ok(()),
        };
        debug_assert!(r.is_ok(), "widget action {}/{}: {r:?}", a.name, a.event);
        true
    }

    /// A key for the open popup, the field being typed in, or the focused
    /// widget. Returns true if a widget used it.
    pub fn key(&mut self, ui: &mut Ui, key: &Key) -> bool {
        if self.popup.is_some() {
            return self.popup_key(ui, key);
        }
        if self.edit.is_some() {
            if *key == Key::Escape {
                self.cancel_edit(ui);
                return true;
            }
            return false;
        }
        let Some((node, kind)) = self.focus.filter(|&f| ui.context().node(f).is_some()).and_then(|f| self.n.widget_of(ui, f)) else { return false };
        let r = match kind {
            WidgetKind::Select => self.select_key(ui, node, key),
            WidgetKind::Menu => match key {
                Key::Enter | Key::Down | Key::Char(' ') => self.open_menu(ui, node).map(|_| true),
                _ => Ok(false),
            },
            WidgetKind::Check => match key {
                Key::Enter | Key::Char(' ') => self.toggle_check(ui, node).map(|_| true),
                _ => Ok(false),
            },
            WidgetKind::Slider => self.slider_key(ui, node, key),
            WidgetKind::Number => self.number_key(ui, node, key),
            WidgetKind::Color => match key {
                Key::Enter | Key::Char(' ') => self.open_color(ui, node).map(|_| true),
                _ => Ok(false),
            },
            WidgetKind::Button | WidgetKind::MenuBar => Ok(false),
        };
        r.unwrap_or(false)
    }

    /// The widget that gets keys follows the last press. A press in a
    /// popup keeps it (the popup's owner).
    fn update_focus(&mut self, ui: &Ui) {
        let Some(f) = ui.focused() else {
            self.focus = None;
            return;
        };
        if let Some(p) = &self.popup
            && inside(ui, f, p.node)
        {
            return;
        }
        self.focus = self.n.widget_of(ui, f).map(|(n, _)| n);
    }

    /// Queue a "change" action with the node's `on-change` name.
    pub(crate) fn emit_change(&mut self, ui: &Ui, node: NodeId) {
        self.emit(ui, node, atoms::ON_CHANGE, "change");
    }

    /// Queue an action named by the handler property `prop` of `node`.
    pub(crate) fn emit(&mut self, ui: &Ui, node: NodeId, prop: Atom, event: &'static str) {
        let name = match ui.context().get_set(node, prop) {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => return,
        };
        let (x, y) = ui.layout(node).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
        self.out.push(Action { name, event, node, target: node, x, y, dx: 0.0, dy: 0.0, button: 0 });
    }

    // ---- frames -----------------------------------------------------------

    /// Call once per frame after `Ui::update` (or the update in a render):
    /// builds the parts of new widgets, follows property changes (data
    /// bindings, `ui.set`), places popups and tooltips, and switches menus
    /// on hover. Returns true if something changed: draw another frame.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        let before = ui.context().paint_version();
        let mut changed = false;
        if before != self.seen {
            self.sync_all(ui);
        }
        self.place_popup(ui);
        self.menu_hover(ui);
        changed |= self.edit_frame(ui);
        self.tooltip_frame(ui);
        self.seen = ui.context().paint_version();
        changed || self.seen != before
    }

    /// When the next frame must run even without input (a tooltip waiting
    /// to show), as a time of `Ui::now`.
    pub fn wake_at(&self) -> Option<f64> {
        self.tip.wake_at()
    }

    /// True while a popup (list, menu, color picker) is open.
    pub fn popup_open(&self) -> bool {
        self.popup.is_some()
    }

    /// The node of the open popup.
    pub fn popup_node(&self) -> Option<NodeId> {
        self.popup.as_ref().map(|p| p.node)
    }

    /// Bring every widget's parts in line with its properties.
    fn sync_all(&mut self, ui: &mut Ui) {
        let widgets: Vec<(NodeId, WidgetKind)> = ui.context().tree().iter().filter_map(|n| Some((n.id, self.n.kind(n.ty)?))).collect();
        for (node, kind) in widgets {
            let r = parts::sync(ui, &self.n, node, kind);
            debug_assert!(r.is_ok(), "sync {kind:?}: {r:?}");
        }
    }

    // ---- popups -----------------------------------------------------------

    /// Make a new popup node at the end of the root.
    pub(crate) fn new_popup(&mut self, ui: &mut Ui, owner: NodeId, class: &str, role: &str, anchor: Anchor) -> Result<NodeId, Error> {
        self.close_popup(ui);
        let (root, _) = root_rect(ui).ok_or(Error::InvalidHandle)?;
        let node = ui.add(Some(root), "popup", "")?;
        ui.set(node, atoms::CLASS, class)?;
        ui.set(node, atoms::ROLE, role)?;
        // a first guess; `place_popup` fixes it once the size is known
        let (x, y) = match anchor {
            Anchor::Below(r) => (r.x, r.y + r.height),
            Anchor::Point(x, y) => (x, y),
        };
        crate::tree::place_at(ui, node, x, y)?;
        ui.add_class(owner, "open")?;
        self.tip.hide(ui);
        Ok(node)
    }

    /// Close the open popup, if any.
    pub fn close_popup(&mut self, ui: &mut Ui) {
        if let Some(p) = self.popup.take() {
            let _ = ui.destroy(p.node);
            let _ = ui.remove_class(p.owner, "open");
        }
    }

    /// A press outside the popup, or Escape.
    fn dismiss(&mut self, ui: &mut Ui, a: &Action) {
        let Some(p) = &self.popup else {
            // a popup we do not know (left from another Widgets): remove it
            let _ = ui.destroy(a.node);
            return;
        };
        if p.node != a.node {
            return;
        }
        // pressing the owner closes the popup; its click must not open it again
        if inside(ui, a.target, p.owner) && a.target != p.node {
            self.suppress = Some(p.owner);
        }
        self.close_popup(ui);
    }

    /// Put the open popup under (or above) its anchor, inside the window.
    fn place_popup(&mut self, ui: &mut Ui) {
        let Some(p) = self.popup.as_mut().filter(|p| !p.placed) else { return };
        if let Some(true) = place(ui, p.node, p.anchor) {
            p.placed = true;
        }
    }

    /// Open `menu` (a context-menu with menu-items) at a point, like on a
    /// right-click.
    pub fn open_context_menu(&mut self, ui: &mut Ui, menu: NodeId, x: f32, y: f32) -> Result<(), Error> {
        if !crate::tree::is(ui, menu, self.n.context_menu) {
            return Err(Error::InvalidArgument("open_context_menu takes a context-menu node"));
        }
        self.open_menu_at(ui, menu, Anchor::Point(x, y))
    }
}

/// Move `node` next to `anchor`, inside the root. Returns None while the
/// node has no layout yet, Some(true) when placed.
pub(crate) fn place(ui: &mut Ui, node: NodeId, anchor: Anchor) -> Option<bool> {
    let (_, view) = root_rect(ui)?;
    let size = ui.layout(node)?.rect;
    let (w, h) = (size.width, size.height);
    let (x, y) = match anchor {
        Anchor::Below(r) => {
            let below = r.y + r.height;
            let y = if below + h > view.y + view.height && r.y - h >= view.y { r.y - h } else { below };
            (r.x, y)
        }
        Anchor::Point(x, y) => {
            let x = if x + w > view.x + view.width { x - w } else { x };
            let y = if y + h > view.y + view.height { y - h } else { y };
            (x, y)
        }
    };
    let x = x.min(view.x + view.width - w).max(view.x);
    let y = y.min(view.y + view.height - h).max(view.y);
    crate::tree::place_at(ui, node, x, y).ok()?;
    Some(true)
}

/// `v` snapped to `min + n * step` (no snapping when step is 0) and kept
/// inside `[min, max]`. Tiny float errors are rounded away.
pub fn snap(v: f64, min: f64, max: f64, step: f64) -> f64 {
    let v = if step > 0.0 { min + ((v - min) / step).round() * step } else { v };
    let v = v.clamp(min.min(max), max);
    // 0.1 + 0.2 -> 0.3, not 0.30000000000000004
    let r = (v * 1e9).round() / 1e9;
    if r.is_finite() { r } else { v }
}
